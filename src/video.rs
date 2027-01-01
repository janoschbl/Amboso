//! Videos, played by libmpv.
//!
//! The library is opened at run time, so Amboso builds and starts without it. mpv decodes, plays the
//! sound and draws every frame into memory, GPUI shows that like any other picture. mpv never sees
//! an address or a token: it asks for bytes, and we get them from the server.

use std::collections::VecDeque;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use futures::channel::mpsc;
use gpui_kit::RenderImage;
use image::{Frame, RgbaImage};

use crate::i18n::t;

/// How much is asked for at once, and how many of these pieces are kept.
const PIECE: u64 = 2 * 1024 * 1024;
const PIECES: usize = 8;

pub use crate::api::Part;

/// Gets the bytes from the first number on, about as many as the second.
pub type Fetch = Arc<dyn Fn(u64, u64) -> Result<Part> + Send + Sync>;

type Handle = *mut c_void;
type OpenStream = unsafe extern "C" fn(*mut c_void, *mut c_char, *mut StreamInfo) -> c_int;

#[repr(C)]
struct StreamInfo {
    cookie: *mut c_void,
    read: Option<unsafe extern "C" fn(*mut c_void, *mut c_char, u64) -> i64>,
    seek: Option<unsafe extern "C" fn(*mut c_void, i64) -> i64>,
    size: Option<unsafe extern "C" fn(*mut c_void) -> i64>,
    close: Option<unsafe extern "C" fn(*mut c_void)>,
    cancel: Option<unsafe extern "C" fn(*mut c_void)>,
}

#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct Property {
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct Param {
    kind: c_int,
    data: *mut c_void,
}

const ERROR_GENERIC: i64 = -20;
const ERROR_LOADING: c_int = -13;
const FORMAT_FLAG: c_int = 3;
const FORMAT_INT: c_int = 4;
const FORMAT_DOUBLE: c_int = 5;
const EVENT_SHUTDOWN: c_int = 1;
const EVENT_END_FILE: c_int = 7;
const EVENT_FILE_LOADED: c_int = 8;
const EVENT_PROPERTY: c_int = 22;
const END_FILE_ERROR: c_int = 4;

macro_rules! library {
    ($($field:ident = $symbol:literal: fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        struct Mpv {
            $($field: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            _library: libloading::Library,
        }

        impl Mpv {
            fn load(library: libloading::Library) -> Result<Self, libloading::Error> {
                // SAFETY: the signatures are those of client.h, render.h and stream_cb.h of libmpv 2.
                unsafe {
                    Ok(Self {
                        $($field: *library.get(concat!($symbol, "\0").as_bytes())?,)*
                        _library: library,
                    })
                }
            }
        }
    };
}

library! {
    create = "mpv_create": fn() -> Handle;
    initialize = "mpv_initialize": fn(Handle) -> c_int;
    destroy = "mpv_terminate_destroy": fn(Handle);
    set_option = "mpv_set_option_string": fn(Handle, *const c_char, *const c_char) -> c_int;
    get_property = "mpv_get_property": fn(Handle, *const c_char, c_int, *mut c_void) -> c_int;
    command = "mpv_command_async": fn(Handle, u64, *const *const c_char) -> c_int;
    observe = "mpv_observe_property": fn(Handle, u64, *const c_char, c_int) -> c_int;
    wait_event = "mpv_wait_event": fn(Handle, f64) -> *const Event;
    wakeup = "mpv_wakeup": fn(Handle);
    error_string = "mpv_error_string": fn(c_int) -> *const c_char;
    add_stream = "mpv_stream_cb_add_ro": fn(Handle, *const c_char, *mut c_void, OpenStream) -> c_int;
    render_create = "mpv_render_context_create": fn(*mut Handle, Handle, *mut Param) -> c_int;
    render_callback = "mpv_render_context_set_update_callback":
        fn(Handle, Option<unsafe extern "C" fn(*mut c_void)>, *mut c_void);
    render_update = "mpv_render_context_update": fn(Handle) -> u64;
    render = "mpv_render_context_render": fn(Handle, *mut Param) -> c_int;
    render_free = "mpv_render_context_free": fn(Handle);
}

fn mpv() -> Result<&'static Mpv> {
    static MPV: OnceLock<Option<Mpv>> = OnceLock::new();
    MPV.get_or_init(|| {
        let names: &[&str] = if cfg!(windows) {
            &["libmpv-2.dll"]
        } else if cfg!(target_os = "macos") {
            &["libmpv.2.dylib", "/opt/homebrew/lib/libmpv.2.dylib", "/usr/local/lib/libmpv.2.dylib"]
        } else {
            &["libmpv.so.2"]
        };
        names.iter().find_map(|name| {
            // SAFETY: loading libmpv runs only its own start code.
            let library = unsafe { libloading::Library::new(name) }.ok()?;
            Mpv::load(library).map_err(|error| eprintln!("amboso: {name}: {error}")).ok()
        })
    })
    .as_ref()
    .context(t("Zum Abspielen fehlt mpv", "mpv is needed to play videos"))
}

/// What the player shows right now.
#[derive(Clone, Default)]
pub struct State {
    pub frame: Option<Arc<RenderImage>>,
    /// Size of the video itself, a frame may be smaller.
    pub size: Option<(u32, u32)>,
    pub time: f64,
    pub duration: f64,
    pub paused: bool,
    pub ended: bool,
    pub muted: bool,
    /// Quarter turns to the right that `size` and `frame` already have.
    turns: u8,
    pub sound_only: bool,
    /// It does not play at all.
    pub error: Option<String>,
    /// It played up to `time`, and the piece after that did not come. Going on from there may work.
    pub stalled: Option<String>,
}

#[derive(Default)]
struct Pending {
    draw: bool,
    quit: bool,
    /// The space there is for a frame, in real pixels.
    room: (u32, u32),
}

/// The handle while it can be used, for commands from other threads.
struct Control {
    handle: Handle,
    quit: bool,
}

// SAFETY: a mpv handle may be used from every thread, and the mutex around it ends that in time.
unsafe impl Send for Control {}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    pending: Mutex<Pending>,
    wake: Condvar,
    control: Mutex<Control>,
    notify: Mutex<mpsc::Sender<()>>,
    /// Why the last piece of the file did not come. mpv tries again by itself, so this only matters
    /// if it gives up.
    missing: Mutex<Option<String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn update(&self, change: impl FnOnce(&mut State)) {
        change(&mut lock(&self.state));
        self.changed.notify_all();
        // Full means that the window has yet to look, and then it sees this as well.
        let _ = lock(&self.notify).try_send(());
    }

    fn fail(&self, error: String) {
        self.update(|state| {
            state.error.get_or_insert(error);
        });
    }

    fn draw(&self) {
        lock(&self.pending).draw = true;
        self.wake.notify_all();
    }
}

pub struct Player {
    shared: Arc<Shared>,
}

impl Player {
    /// Starts to play. The receiver gets a word whenever `state` has changed.
    pub fn open(fetch: Fetch, room: (u32, u32)) -> (Self, mpsc::Receiver<()>) {
        Self::start(fetch, room, false)
    }

    fn start(fetch: Fetch, room: (u32, u32), still: bool) -> (Self, mpsc::Receiver<()>) {
        let (notify, changes) = mpsc::channel(0);
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            changed: Condvar::new(),
            pending: Mutex::new(Pending { room, ..Pending::default() }),
            wake: Condvar::new(),
            control: Mutex::new(Control { handle: null_mut(), quit: false }),
            notify: Mutex::new(notify),
            missing: Mutex::default(),
        });
        let run = shared.clone();
        std::thread::spawn(move || {
            if let Err(error) = play(&run, fetch, still) {
                run.fail(format!("{error:#}"));
            }
        });
        (Self { shared }, changes)
    }

    pub fn state(&self) -> State {
        lock(&self.shared.state).clone()
    }

    /// How large a frame can be shown. Larger ones would only be work.
    pub fn set_room(&self, room: (u32, u32)) {
        let mut pending = lock(&self.shared.pending);
        if pending.room != room {
            pending.room = room;
            pending.draw = true;
            self.shared.wake.notify_all();
        }
    }

    pub fn toggle(&self) {
        let state = self.state();
        if state.ended {
            self.seek(if state.stalled.is_some() { state.time } else { 0. });
            self.command(&["set", "pause", "no"]);
        } else {
            self.command(&["cycle", "pause"]);
        }
    }

    pub fn toggle_sound(&self) {
        self.command(&["cycle", "mute"]);
    }

    pub fn seek(&self, seconds: f64) {
        // What came last before the missing piece is cut off in the middle. mpv would keep it and show
        // a broken picture from there on.
        if self.state().stalled.is_some() {
            self.command(&["drop-buffers"]);
        }
        self.command(&["seek", &format!("{:.3}", seconds.max(0.)), "absolute+exact"]);
    }

    pub fn skip(&self, seconds: f64) {
        let state = self.state();
        if state.stalled.is_some() {
            // Without its buffers mpv no longer knows where it was.
            return self.seek(state.time + seconds);
        }
        self.command(&["seek", &format!("{seconds:.3}"), "relative+exact"]);
    }

    fn command(&self, words: &[&str]) {
        let control = lock(&self.shared.control);
        if let (false, Ok(mpv)) = (control.handle.is_null(), mpv()) {
            command(mpv, control.handle, words);
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // Under the lock, because the thread frees the handle as soon as it sees `quit`.
        let mut control = lock(&self.shared.control);
        control.quit = true;
        if let (false, Ok(mpv)) = (control.handle.is_null(), mpv()) {
            // SAFETY: the handle is there until the thread got this lock.
            unsafe { (mpv.wakeup)(control.handle) };
        }
    }
}

fn command(mpv: &Mpv, handle: Handle, words: &[&str]) {
    let words: Vec<CString> = words.iter().filter_map(|word| CString::new(*word).ok()).collect();
    let mut list: Vec<*const c_char> = words.iter().map(|word| word.as_ptr()).collect();
    list.push(null());
    // SAFETY: a list of strings that ends with null, copied by mpv before it returns.
    unsafe { (mpv.command)(handle, 0, list.as_ptr()) };
}

/// Only containers that hold the video themselves. A playlist could make mpv open other addresses
/// or files of this computer, and comments are written by other people.
const CONTAINERS: &str = "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,ogg,avi,mpegts,mpeg,flv,gif";

/// Owns mpv from start to end, on a thread of its own.
fn play(shared: &Arc<Shared>, fetch: Fetch, still: bool) -> Result<()> {
    let mpv = mpv()?;
    let check = |code: c_int| {
        // SAFETY: mpv has a constant text for every number.
        let text = || unsafe { CStr::from_ptr((mpv.error_string)(code)) }.to_string_lossy();
        if code < 0 { Err(anyhow!("mpv: {}", text())) } else { Ok(()) }
    };
    let opener = Opener { fetch, shared: shared.clone() };
    // SAFETY: every pointer handed over outlives the handle, which is destroyed before this returns.
    unsafe {
        let handle = (mpv.create)();
        if handle.is_null() {
            bail!("mpv could not start");
        }
        let prepared = (|| {
            let containers = format!("format_whitelist=%{}%{CONTAINERS}", CONTAINERS.len());
            let options = [
                ("vo", "libmpv"),
                ("osd-level", "0"),
                ("keep-open", "yes"),
                ("ytdl", "no"),
                ("load-scripts", "no"),
                ("autoload-files", "no"),
                ("access-references", "no"),
                ("demuxer", "lavf"),
                ("demuxer-lavf-o", &containers),
                ("cache", "yes"),
                ("demuxer-readahead-secs", "10"),
                ("video-timing-offset", "0"),
                // Drawing into memory cannot turn a frame, mpv aborts the whole program there.
                ("video-rotate", "no"),
                ("audio-client-name", "Amboso"),
                ("force-media-title", "Video"),
                ("pause", if still { "yes" } else { "no" }),
                ("aid", if still { "no" } else { "auto" }),
                // Nobody wants to hear the tests.
                ("ao", if cfg!(test) { "null" } else { "" }),
            ];
            for (name, value) in options {
                let (key, value) = (CString::new(name)?, CString::new(value)?);
                check((mpv.set_option)(handle, key.as_ptr(), value.as_ptr())).context(name)?;
            }
            check((mpv.initialize)(handle))?;
            let opener = (&raw const opener).cast_mut().cast();
            check((mpv.add_stream)(handle, c"amboso".as_ptr(), opener, open_stream))?;
            for (id, (name, format)) in (1..).zip(PROPERTIES) {
                check((mpv.observe)(handle, id, name.as_ptr(), format))?;
            }
            let mut context = null_mut();
            let mut params = [
                Param { kind: 1, data: c"sw".as_ptr().cast_mut().cast() },
                Param { kind: 0, data: null_mut() },
            ];
            check((mpv.render_create)(&mut context, handle, params.as_mut_ptr()))?;
            Ok(context)
        })();
        let context = match prepared {
            Ok(context) => context,
            Err(error) => {
                (mpv.destroy)(handle);
                return Err(error);
            }
        };
        (mpv.render_callback)(context, Some(frame_ready), Arc::as_ptr(shared).cast_mut().cast());
        let quit = {
            let mut control = lock(&shared.control);
            control.handle = handle;
            control.quit
        };
        let renderer = std::thread::spawn({
            let (shared, context) = (shared.clone(), Context(context));
            move || draw_frames(mpv, context, &shared)
        });
        if !quit {
            command(mpv, handle, &["loadfile", "amboso://video"]);
            listen(mpv, handle, shared);
        }
        lock(&shared.control).handle = null_mut();
        lock(&shared.pending).quit = true;
        shared.wake.notify_all();
        let _ = renderer.join();
        (mpv.destroy)(handle);
    }
    Ok(())
}

const PROPERTIES: [(&CStr, c_int); 8] = [
    (c"time-pos", FORMAT_DOUBLE),
    (c"duration", FORMAT_DOUBLE),
    (c"pause", FORMAT_FLAG),
    (c"eof-reached", FORMAT_FLAG),
    (c"mute", FORMAT_FLAG),
    (c"dwidth", FORMAT_INT),
    (c"dheight", FORMAT_INT),
    (c"current-tracks/video/demux-rotation", FORMAT_INT),
];

/// Follows what mpv tells until the player is dropped.
unsafe fn listen(mpv: &Mpv, handle: Handle, shared: &Shared) {
    let (mut width, mut height, mut turns) = (0, 0, 0_u8);
    while !lock(&shared.control).quit {
        // SAFETY: an event and its data are valid until the next call. The types belong to the ids.
        unsafe {
            let event = &*(mpv.wait_event)(handle, -1.);
            match event.id {
                EVENT_SHUTDOWN => return,
                EVENT_END_FILE => {
                    let end = event.data.cast::<c_int>();
                    if *end == END_FILE_ERROR {
                        let text = CStr::from_ptr((mpv.error_string)(*end.add(1))).to_string_lossy();
                        let why = lock(&shared.missing).take();
                        shared.fail(why.unwrap_or_else(|| format!("mpv: {text}")));
                    }
                }
                EVENT_FILE_LOADED => {
                    let mut track = 0_i64;
                    let result = (mpv.get_property)(
                        handle,
                        c"current-tracks/video/id".as_ptr(),
                        FORMAT_INT,
                        (&raw mut track).cast(),
                    );
                    if result < 0 {
                        shared.update(|state| state.sound_only = true);
                    }
                }
                EVENT_PROPERTY => {
                    let property = &*event.data.cast::<Property>();
                    let known = property.format != 0;
                    let number = || if known { *property.data.cast::<f64>() } else { 0. };
                    let flag = || known && *property.data.cast::<c_int>() != 0;
                    let pixels = || if known { *property.data.cast::<i64>() as u32 } else { 0 };
                    match event.userdata {
                        // Unknown for a moment while it seeks, the bar should not jump then.
                        1 if known => shared.update(|state| state.time = number()),
                        2 => shared.update(|state| state.duration = number()),
                        3 => shared.update(|state| state.paused = flag()),
                        // Without the next piece it looks like the end of the file to mpv.
                        4 => {
                            let why = lock(&shared.missing).clone().filter(|_| flag());
                            shared.update(|state| {
                                // The end itself may be there, after somebody went past the gap.
                                let early = state.duration <= 0. || state.time + 1. < state.duration;
                                (state.ended, state.stalled) = (flag(), why.filter(|_| early));
                            });
                        }
                        5 => shared.update(|state| state.muted = flag()),
                        id @ 6..=8 => {
                            match id {
                                6 => width = pixels(),
                                7 => height = pixels(),
                                _ => turns = (pixels() / 90 % 4) as u8,
                            }
                            if width > 0 && height > 0 {
                                let size = if turns % 2 == 0 { (width, height) } else { (height, width) };
                                shared.update(|state| (state.size, state.turns) = (Some(size), turns));
                                shared.draw();
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
}

struct Context(Handle);

// SAFETY: only the thread that draws uses it after it was made.
unsafe impl Send for Context {}

unsafe extern "C" fn frame_ready(shared: *mut c_void) {
    // SAFETY: the pointer of the `Arc` that `play` holds until mpv is gone.
    unsafe { &*shared.cast::<Shared>() }.draw();
}

/// mpv must not be asked for anything else on this thread, it waits for its frames to be taken.
fn draw_frames(mpv: &Mpv, context: Context, shared: &Shared) {
    let context = context.0;
    loop {
        let room = {
            let mut pending = lock(&shared.pending);
            while !pending.draw && !pending.quit {
                pending = shared.wake.wait(pending).unwrap_or_else(PoisonError::into_inner);
            }
            if pending.quit {
                break;
            }
            pending.draw = false;
            pending.room
        };
        let (size, turns) = {
            let state = lock(&shared.state);
            (state.size, state.turns)
        };
        // Without a size the frame is taken into a tiny one, and drawn again when the size is known.
        let shape = size.map_or((16, 16), |size| fit(size, room));
        let (width, height) = if turns % 2 == 0 { shape } else { (shape.1, shape.0) };
        let mut stride = width as usize * 4;
        let mut pixels = vec![0_u8; stride * height as usize];
        let mut extent = [width as c_int, height as c_int];
        let mut params = [
            Param { kind: 17, data: extent.as_mut_ptr().cast() },
            Param { kind: 18, data: c"bgr0".as_ptr().cast_mut().cast() },
            Param { kind: 19, data: (&raw mut stride).cast() },
            Param { kind: 20, data: pixels.as_mut_ptr().cast() },
            Param { kind: 0, data: null_mut() },
        ];
        // SAFETY: the buffer has `height` lines of `stride` bytes.
        let drawn = unsafe {
            (mpv.render_update)(context);
            (mpv.render)(context, params.as_mut_ptr())
        };
        if drawn < 0 || size.is_none() {
            continue;
        }
        for pixel in pixels.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
        if let Some(buffer) = RgbaImage::from_raw(width, height, pixels) {
            let buffer = match turns {
                1 => image::imageops::rotate90(&buffer),
                2 => image::imageops::rotate180(&buffer),
                3 => image::imageops::rotate270(&buffer),
                _ => buffer,
            };
            let frame = Arc::new(RenderImage::new(vec![Frame::new(buffer)]));
            shared.update(|state| state.frame = Some(frame));
        }
    }
    // SAFETY: made by `play`, and freed before the handle it belongs to.
    unsafe {
        (mpv.render_callback)(context, None, null_mut());
        (mpv.render_free)(context);
    }
}

/// The largest size with the same shape that is neither larger than the video nor than the room.
fn fit((width, height): (u32, u32), room: (u32, u32)) -> (u32, u32) {
    let scale = (f64::from(room.0) / f64::from(width)).min(f64::from(room.1) / f64::from(height)).min(1.);
    let side = |length: u32| ((f64::from(length) * scale).round() as u32).max(1);
    (side(width), side(height))
}

/// How long to wait before a piece is asked for again. More tries are up to mpv and the user.
const PAUSES: [Duration; 2] = [Duration::from_millis(300), Duration::from_millis(1200)];

const PATIENCE: Duration = Duration::from_secs(10);

struct Opener {
    fetch: Fetch,
    shared: Arc<Shared>,
}

/// The file as mpv reads it. mpv seeks back and forth, so a few pieces are kept.
struct Stream {
    fetch: Fetch,
    shared: Arc<Shared>,
    total: u64,
    inner: Mutex<(u64, VecDeque<Part>)>,
    cancelled: AtomicBool,
}

impl Stream {
    fn read(&self, out: &mut [u8]) -> Result<usize> {
        let mut inner = lock(&self.inner);
        let (at, pieces) = &mut *inner;
        if *at >= self.total || out.is_empty() {
            return Ok(0);
        }
        // Without a sum, because the server may claim any start.
        let holds = |part: &Part| at.checked_sub(part.start).is_some_and(|gap| gap < part.bytes.len() as u64);
        if !pieces.iter().any(holds) {
            if self.cancelled.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            let part = self.fetch_again(*at / PIECE * PIECE)?;
            anyhow::ensure!(holds(&part), "the server sent other bytes");
            if pieces.len() == PIECES {
                pieces.pop_front();
            }
            pieces.push_back(part);
        }
        let part = pieces.iter().find(|part| holds(part)).context("no bytes")?;
        let rest = &part.bytes[(*at - part.start) as usize..];
        // A part may be longer than the file is said to be.
        let left = usize::try_from(self.total - *at).unwrap_or(usize::MAX);
        let count = rest.len().min(out.len()).min(left);
        out[..count].copy_from_slice(&rest[..count]);
        *at += count as u64;
        Ok(count)
    }

    /// One lost connection is no reason to stop. But a server that lets everybody wait gets no more
    /// tries, or the video would stand still for minutes without a word.
    fn fetch_again(&self, start: u64) -> Result<Part> {
        let give_up = Instant::now() + PATIENCE;
        let mut pauses = PAUSES.iter().take_while(|_| Instant::now() < give_up);
        loop {
            let error = match (self.fetch)(start, PIECE) {
                Ok(part) => {
                    *lock(&self.shared.missing) = None;
                    return Ok(part);
                }
                Err(error) => error,
            };
            let Some(pause) = pauses.next() else {
                *lock(&self.shared.missing) = Some(format!("{error:#}"));
                return Err(error);
            };
            let end = Instant::now() + *pause;
            while Instant::now() < end {
                if self.cancelled.load(Ordering::Relaxed) {
                    bail!("cancelled");
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

unsafe extern "C" fn open_stream(opener: *mut c_void, _: *mut c_char, info: *mut StreamInfo) -> c_int {
    // SAFETY: `play` keeps the opener until mpv is gone, `info` is there for this call.
    let (opener, info) = unsafe { (&*opener.cast::<Opener>(), &mut *info) };
    let first = match (opener.fetch)(0, PIECE) {
        Ok(part) if part.total > 0 => part,
        Ok(_) => {
            opener.shared.fail(t("Die Datei ist leer", "The file is empty").into());
            return ERROR_LOADING;
        }
        Err(error) => {
            opener.shared.fail(format!("{error:#}"));
            return ERROR_LOADING;
        }
    };
    let stream = Stream {
        fetch: opener.fetch.clone(),
        shared: opener.shared.clone(),
        total: first.total,
        inner: Mutex::new((0, VecDeque::from([first]))),
        cancelled: AtomicBool::new(false),
    };
    info.cookie = Box::into_raw(Box::new(stream)).cast();
    info.read = Some(read_stream);
    info.seek = Some(seek_stream);
    info.size = Some(size_stream);
    info.close = Some(close_stream);
    info.cancel = Some(cancel_stream);
    0
}

// SAFETY for all of these: the cookie is the `Stream` from above, and `close` is the last call.
unsafe extern "C" fn read_stream(cookie: *mut c_void, out: *mut c_char, length: u64) -> i64 {
    let (stream, out) = unsafe {
        (&*cookie.cast::<Stream>(), std::slice::from_raw_parts_mut(out.cast::<u8>(), length as usize))
    };
    match stream.read(out) {
        Ok(count) => count as i64,
        Err(error) => {
            if !stream.cancelled.load(Ordering::Relaxed) {
                lock(&stream.shared.missing).get_or_insert_with(|| format!("{error:#}"));
            }
            -1
        }
    }
}

unsafe extern "C" fn seek_stream(cookie: *mut c_void, to: i64) -> i64 {
    let stream = unsafe { &*cookie.cast::<Stream>() };
    match u64::try_from(to) {
        Ok(at) if at <= stream.total => {
            lock(&stream.inner).0 = at;
            to
        }
        _ => ERROR_GENERIC,
    }
}

unsafe extern "C" fn size_stream(cookie: *mut c_void) -> i64 {
    unsafe { &*cookie.cast::<Stream>() }.total as i64
}

unsafe extern "C" fn cancel_stream(cookie: *mut c_void) {
    unsafe { &*cookie.cast::<Stream>() }.cancelled.store(true, Ordering::Relaxed);
}

unsafe extern "C" fn close_stream(cookie: *mut c_void) {
    drop(unsafe { Box::from_raw(cookie.cast::<Stream>()) });
}

/// The first frame with a play sign as a PNG, for the place of the video in a comment. Where there
/// is no frame to get, the sign alone still says that a click opens something.
pub fn poster(fetch: Fetch) -> Vec<u8> {
    let mut picture = first_frame(fetch).unwrap_or_else(|error| {
        eprintln!("amboso: no preview of a video: {error:#}");
        RgbaImage::from_pixel(640, 360, image::Rgba([32, 35, 43, 255]))
    });
    draw_sign(&mut picture);
    let mut png = std::io::Cursor::new(Vec::new());
    if let Err(error) = picture.write_to(&mut png, image::ImageFormat::Png) {
        eprintln!("amboso: {error}");
    }
    png.into_inner()
}

fn first_frame(fetch: Fetch) -> Result<RgbaImage> {
    // A long conversation may have many videos, and each one takes a decoder and a connection.
    static RUNNING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());
    struct Turn;
    impl Drop for Turn {
        fn drop(&mut self) {
            *lock(&RUNNING.0) -= 1;
            RUNNING.1.notify_one();
        }
    }
    let mut running = lock(&RUNNING.0);
    while *running >= 3 {
        running = RUNNING.1.wait(running).unwrap_or_else(PoisonError::into_inner);
    }
    *running += 1;
    drop(running);
    let _turn = Turn;

    let (player, _changes) = Player::start(fetch, (1600, 1600), true);
    let end = Instant::now() + Duration::from_secs(30);
    let mut state = lock(&player.shared.state);
    loop {
        if let Some(frame) = &state.frame {
            let size = frame.size(0);
            let mut pixels = frame.as_bytes(0).context("no pixels")?.to_vec();
            for pixel in pixels.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            return RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, pixels)
                .context("no picture");
        }
        if let Some(error) = &state.error {
            bail!("{error}");
        }
        if let Some(why) = &state.stalled {
            bail!("{why}");
        }
        if state.sound_only {
            bail!("only sound");
        }
        let left = end.saturating_duration_since(Instant::now());
        anyhow::ensure!(!left.is_zero(), "it took too long");
        state = player.shared.changed.wait_timeout(state, left).unwrap_or_else(PoisonError::into_inner).0;
    }
}

/// A white triangle in a dark circle, in the middle.
fn draw_sign(picture: &mut RgbaImage) {
    let (width, height) = (picture.width() as f32, picture.height() as f32);
    let radius = (width.min(height) * 0.13).clamp(12., 80.);
    let (left, top) = (width / 2., height / 2.);
    for (x, y, pixel) in picture.enumerate_pixels_mut() {
        let (x, y) = ((x as f32 + 0.5 - left) / radius, (y as f32 + 0.5 - top) / radius);
        // Distances to the edges, one pixel wide soft.
        let inside = |distance: f32| (distance * radius + 0.5).clamp(0., 1.);
        let circle = inside(1. - x.hypot(y)) * 0.72;
        // Corners at (-0.3, ±0.45) and (0.5, 0).
        let slope = (0.8 * 0.45 - 0.45 * (x + 0.3) - 0.8 * y.abs()) / 0.45_f32.hypot(0.8);
        let triangle = inside((x + 0.3).min(slope));
        for channel in &mut pixel.0[..3] {
            let dark = f32::from(*channel) * (1. - circle) + 12. * circle;
            *channel = (dark * (1. - triangle) + 255. * triangle).round() as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(bytes: Vec<u8>, parts: bool) -> Fetch {
        Arc::new(move |start, length| {
            let total = bytes.len() as u64;
            if !parts {
                return Ok(Part { start: 0, total, bytes: bytes.clone() });
            }
            anyhow::ensure!(start < total.max(1), "416");
            let end = (start + length).min(total);
            Ok(Part { start, total, bytes: bytes[start as usize..end as usize].to_vec() })
        })
    }

    fn wait(player: &Player, what: &str, done: impl Fn(&State) -> bool) -> State {
        let end = Instant::now() + Duration::from_secs(20);
        let mut state = lock(&player.shared.state);
        while !done(&state) {
            let left = end.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "{what}: error {:?}, time {}", state.error, state.time);
            state = player.shared.changed.wait_timeout(state, left).unwrap().0;
        }
        state.clone()
    }

    /// Two seconds, 160 × 90, red and then blue, with sound.
    const CLIP: &[u8] = include_bytes!("../assets/tests/clip.mp4");

    fn colour(state: &State) -> [u8; 3] {
        let frame = state.frame.as_ref().unwrap();
        let size = frame.size(0);
        let middle = (size.height.0 / 2 * size.width.0 + size.width.0 / 2) as usize * 4;
        let pixel = &frame.as_bytes(0).unwrap()[middle..];
        assert_eq!(pixel[3], 255);
        [pixel[2], pixel[1], pixel[0]]
    }

    #[test]
    fn plays_pauses_seeks_and_starts_again() {
        if mpv().is_err() {
            return eprintln!("skipped, there is no libmpv");
        }
        for parts in [true, false] {
            let (player, _changes) = Player::start(file(CLIP.to_vec(), parts), (4000, 4000), false);
            let state = wait(&player, "first frame", |state| state.frame.is_some() && state.duration > 0.);
            assert_eq!(state.size, Some((160, 90)));
            assert!((1.9..2.2).contains(&state.duration), "{}", state.duration);
            player.command(&["set", "mute", "yes"]);
            wait(&player, "muted", |state| state.muted);
            player.toggle();
            wait(&player, "paused", |state| state.paused);
            player.seek(1.5);
            let is_blue = |state: &State| state.frame.is_some() && colour(state)[2] > 180;
            let state = wait(&player, "blue", is_blue);
            assert!(colour(&state)[0] < 80);
            player.seek(0.2);
            let state = wait(&player, "red", |state| colour(state)[0] > 180);
            assert!(colour(&state)[2] < 80);
            player.set_room((80, 80));
            let state = wait(&player, "small", |state| state.frame.as_ref().unwrap().size(0).width.0 == 80);
            assert_eq!(state.frame.unwrap().size(0).height.0, 45);
            player.toggle();
            wait(&player, "end", |state| state.ended);
            player.toggle();
            wait(&player, "again", |state| !state.ended && !state.paused && state.time < 1.);
        }
    }

    #[test]
    fn a_preview_is_the_first_frame_with_a_sign() {
        if mpv().is_err() {
            return;
        }
        let picture = image::load_from_memory(&poster(file(CLIP.to_vec(), true))).unwrap().to_rgba8();
        assert_eq!(picture.dimensions(), (160, 90));
        assert!(picture.get_pixel(5, 5).0[0] > 180);
        assert!(picture.get_pixel(80, 45).0.iter().all(|channel| *channel > 240));
        // Something to click stays there without a frame as well.
        let picture = image::load_from_memory(&poster(Arc::new(|_, _| bail!("404")))).unwrap();
        assert_eq!((picture.width(), picture.height()), (640, 360));
    }

    #[test]
    fn says_why_it_does_not_play() {
        if mpv().is_err() {
            return;
        }
        let open = |fetch| Player::start(fetch, (100, 100), false).0;
        let error = |player: Player| wait(&player, "error", |state| state.error.is_some()).error.unwrap();
        assert!(error(open(Arc::new(|_, _| bail!("error 404")))).contains("404"));
        assert!(!error(open(file(Vec::new(), true))).is_empty());
        assert!(!error(open(file(b"<html>Sign in</html>".repeat(500), true))).is_empty());
        // A playlist must not get mpv to open a file of this computer.
        let clip = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/tests/clip.mp4");
        for list in [
            format!("#EXTM3U\n#EXTINF:2,\n{clip}\n"),
            format!("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\nfile://{clip}\n#EXT-X-ENDLIST\n"),
            format!("ffconcat version 1.0\nfile '{clip}'\n"),
            format!("# mpv EDL v0\n{clip}\n"),
            format!("[playlist]\nFile1={clip}\nNumberOfEntries=1\n"),
        ] {
            let player = open(file(list.clone().into_bytes(), true));
            let state = wait(&player, &list, |state| state.error.is_some());
            assert!(state.frame.is_none(), "{list}");
        }
    }

    #[test]
    fn closing_at_any_moment_is_safe() {
        if mpv().is_err() {
            return;
        }
        for delay in [0, 1, 3, 8, 15, 25, 40, 60, 90, 150] {
            let (player, _changes) = Player::start(file(CLIP.to_vec(), true), (300, 300), true);
            std::thread::sleep(Duration::from_millis(delay));
            player.seek(1.);
            let shared = Arc::downgrade(&player.shared);
            drop(player);
            let end = Instant::now() + Duration::from_secs(10);
            while shared.upgrade().is_some() {
                assert!(Instant::now() < end, "still there after {delay} ms");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    #[test]
    fn frames_keep_their_shape() {
        assert_eq!(fit((1920, 1080), (960, 960)), (960, 540));
        assert_eq!(fit((160, 90), (4000, 4000)), (160, 90));
        assert_eq!(fit((10_000, 1), (100, 100)), (100, 1));
        assert_eq!(fit((160, 90), (0, 0)), (1, 1));
    }

    /// An error is fine, but mpv must not take the whole program with it.
    /// `AMBOSO_VIDEOS=<folder> AMBOSO_FUZZ=<seconds> cargo test damaged_files -- --nocapture`
    #[test]
    fn damaged_files() {
        let (Some(folder), Ok(seconds)) = (std::env::var_os("AMBOSO_VIDEOS"), std::env::var("AMBOSO_FUZZ"))
        else {
            return;
        };
        let files: Vec<Vec<u8>> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| std::fs::read(entry.unwrap().path()).unwrap())
            .filter(|bytes| bytes.len() < 3_000_000)
            .collect();
        let end = Instant::now() + Duration::from_secs(seconds.parse().unwrap());
        let count = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..6 {
                scope.spawn(|| {
                    while Instant::now() < end {
                        let random = |below: usize| getrandom::u64().unwrap() as usize % below;
                        let mut bytes = files[random(files.len())].clone();
                        // Mostly in the headers at both ends, where the sizes and rotations are.
                        for _ in 0..=random(12) {
                            let at = random(2000.min(bytes.len()));
                            let at = if random(2) == 0 { at } else { bytes.len() - 1 - at };
                            bytes[at] = random(256) as u8;
                        }
                        let (player, _changes) = Player::start(file(bytes, true), (300, 300), false);
                        let until = Instant::now() + Duration::from_millis(250);
                        while Instant::now() < until && player.state().error.is_none() {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        count.fetch_add(1, Ordering::Relaxed);
                    }
                });
            }
        });
        println!("{} damaged files", count.into_inner());
    }

    /// `AMBOSO_VIDEOS=<folder> cargo test --release these_files -- --nocapture`
    #[test]
    fn these_files() {
        let Some(folder) = std::env::var_os("AMBOSO_VIDEOS") else { return };
        let mut paths: Vec<_> =
            std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()).collect();
        paths.sort();
        for path in paths {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let bytes = std::fs::read(&path).unwrap();
            let megabytes = bytes.len() as f64 / 1e6;
            let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let (inner, count) = (file(bytes, true), asked.clone());
            let fetch: Fetch = Arc::new(move |start, length| {
                count.fetch_add(1, Ordering::Relaxed);
                inner(start, length)
            });
            let start = Instant::now();
            let (player, _changes) = Player::start(fetch, (1920, 1080), false);
            player.command(&["set", "mute", "yes"]);
            let state = wait(&player, &name, |s| s.frame.is_some() || s.error.is_some() || s.sound_only);
            let first = start.elapsed().as_millis();
            let (mut frames, mut last) = (0, state.frame.as_ref().map(|frame| frame.id));
            let end = Instant::now() + Duration::from_secs(3);
            while state.frame.is_some() && Instant::now() < end {
                let state = player.state();
                let id = state.frame.map(|frame| frame.id);
                frames += usize::from(id != last);
                last = id;
                if state.ended {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let after = player.state();
            println!(
                "{name:24} {megabytes:6.1} MB size {:?} first {first} ms, {frames} frames to {:.2} s of {:.2} s, asked {} times, sound only {}, error {:?}",
                after.size,
                after.time,
                after.duration,
                asked.load(Ordering::Relaxed),
                after.sound_only,
                after.error
            );
        }
    }

    /// Nothing that a server claims about a part is trusted, and no sum of it may overflow.
    #[test]
    fn a_server_may_claim_any_place() {
        let read = |start: u64, total: u64, at: u64| {
            let part = move || Part { start, total, bytes: vec![7; 4] };
            let stream = Stream {
                fetch: Arc::new(move |_, _| Ok(part())),
                shared: Player::start(Arc::new(|_, _| bail!("none")), (1, 1), true).0.shared.clone(),
                total,
                inner: Mutex::new((at, VecDeque::from([part()]))),
                cancelled: AtomicBool::new(false),
            };
            stream.read(&mut [0; 9]).ok()
        };
        assert_eq!(read(u64::MAX - 1, 10, 0), None);
        assert_eq!(read(u64::MAX - 3, u64::MAX, u64::MAX - 2), Some(2));
        assert_eq!(read(0, 3, 1), Some(2));
        assert_eq!(read(0, 9, 1), Some(3));
    }

    /// Reads a file of four pieces from start to end, while `refused` says which requests fail.
    fn read_all(refused: impl Fn(usize) -> bool + Send + Sync + 'static) -> (Result<usize>, Stream) {
        let (bytes, asked) = (vec![7; 3 * PIECE as usize + 5], std::sync::atomic::AtomicUsize::new(0));
        let inner = file(bytes, true);
        let fetch: Fetch = Arc::new(move |start, length| {
            anyhow::ensure!(!refused(asked.fetch_add(1, Ordering::Relaxed)), "connection lost");
            inner(start, length)
        });
        let (player, _changes) = Player::start(Arc::new(|_, _| bail!("none")), (1, 1), true);
        let first = Part { start: 0, total: 3 * PIECE + 5, bytes: vec![7; PIECE as usize] };
        let stream = Stream {
            fetch,
            shared: player.shared.clone(),
            total: first.total,
            inner: Mutex::new((0, VecDeque::from([first]))),
            cancelled: AtomicBool::new(false),
        };
        let (mut out, mut all) = (vec![0; 1_000_000], 0);
        let result = loop {
            match stream.read(&mut out) {
                Ok(0) => break Ok(all),
                Ok(count) => all += count,
                Err(error) => break Err(error),
            }
        };
        (result, stream)
    }

    #[test]
    fn a_piece_that_does_not_come_is_asked_for_again() {
        // The first request fails, then two in a row.
        for refused in [(|n| n == 0) as fn(usize) -> bool, |n| n == 1 || n == 2] {
            let (read, stream) = read_all(refused);
            assert_eq!(read.unwrap(), 3 * PIECE as usize + 5);
            assert!(lock(&stream.shared.missing).is_none());
        }
        let (read, stream) = read_all(|n| (1..4).contains(&n));
        assert!(read.is_err());
        assert!(lock(&stream.shared.missing).as_ref().unwrap().contains("connection lost"));
        // It works again, and nobody complains any more.
        assert!(stream.read(&mut [0; 10]).unwrap() > 0);
        assert!(lock(&stream.shared.missing).is_none());
    }

    /// `AMBOSO_VIDEO=<file of more than 4 MB> cargo test goes_on -- --nocapture`
    #[test]
    fn goes_on_after_the_connection_was_lost() {
        let Some(path) = std::env::var_os("AMBOSO_VIDEO") else { return };
        let bytes = std::fs::read(path).unwrap();
        let (inner, up) = (file(bytes.clone(), true), Arc::new(AtomicBool::new(false)));
        let now = up.clone();
        let fetch: Fetch = Arc::new(move |start, length| {
            anyhow::ensure!(start == 0 || now.load(Ordering::Relaxed), "connection lost");
            inner(start, length)
        });
        let (player, _changes) = Player::start(fetch, (320, 180), false);
        player.command(&["set", "mute", "yes"]);
        let state = wait(&player, "stalled", |state| state.stalled.is_some());
        assert!(state.error.is_none() && state.frame.is_some() && state.time + 1. < state.duration);
        up.store(true, Ordering::Relaxed);
        player.toggle();
        let from = state.time;
        let state = wait(&player, "goes on", |state| state.stalled.is_none() && state.time > from + 1.);
        println!("stalled at {from:.2}, now at {:.2} of {:.2}", state.time, state.duration);

        // And it looks like one that never lost anything.
        let (whole, _changes) = Player::start(file(bytes, true), (320, 180), false);
        wait(&whole, "whole", |state| state.frame.is_some());
        for player in [&player, &whole] {
            player.command(&["set", "mute", "yes"]);
            player.command(&["set", "pause", "yes"]);
            player.seek(from + 1.);
            wait(player, "paused", |state| state.paused && (state.time - from - 1.).abs() < 0.05);
        }
        // The picture comes a moment after the time. A broken one stays as it is.
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let [a, b] = [&player, &whole].map(|player| player.state().frame.unwrap());
            let (a, b) = (a.as_bytes(0).unwrap(), b.as_bytes(0).unwrap());
            let far = a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 8).count();
            if far * 1000 < b.len() {
                break;
            }
            assert!(Instant::now() < end, "{far} of {} bytes differ", b.len());
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
