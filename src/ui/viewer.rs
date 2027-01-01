use std::sync::Arc;

use futures::StreamExt as _;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::icon;
use super::press::{Area, Press};
use crate::api::Client;
use crate::i18n::t;
use crate::theme::{c, p};
use crate::video::{Player, State};

pub enum Picture {
    Remote(Resource),
    Preview(Arc<RenderImage>),
    Video(Video),
}

pub struct Video {
    player: Player,
    /// For the browser, if it does not play here.
    url: String,
    /// The frame on the screen. It has to be taken from the graphics card again.
    shown: Option<Arc<RenderImage>>,
    /// Where the bar is held while it is dragged, from 0 to 1.
    seeking: Option<f32>,
    _changes: Task<()>,
}

/// Bar below a video: its height, distance to the edges and the parts next to the timeline.
const BAR: f32 = 44.;
const BAR_EDGE: f32 = 16.;
const TIMELINE_LEFT: f32 = 162.;
const TIMELINE_RIGHT: f32 = 48.;

/// Left edge and width of the timeline.
fn timeline(viewport: Pixels) -> (Pixels, Pixels) {
    let bar = bar_width(viewport);
    ((viewport - bar) / 2. + px(TIMELINE_LEFT), bar - px(TIMELINE_LEFT + TIMELINE_RIGHT))
}

fn bar_width(viewport: Pixels) -> Pixels {
    (viewport - px(2. * BAR_EDGE)).min(px(760.))
}

fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.) as u64;
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, minutes, seconds) => format!("{minutes}:{seconds:02}"),
        (hours, minutes, seconds) => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}

pub struct Viewer {
    resource: Picture,
    area: Area,
    previous: Option<FocusHandle>,
    zoom: f32,
    offset: Point<Pixels>,
    drag: Option<Point<Pixels>>,
    /// A click that has not turned into a drag.
    pressed: bool,
}

impl EventEmitter<DismissEvent> for Viewer {}

impl Viewer {
    pub fn new(url: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::from_picture(Picture::Remote(Resource::Uri(url.to_owned().into())), window, cx)
    }

    pub fn from_picture(resource: Picture, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let previous = window.focused(cx);
        let area = Area::new(cx);
        area.focus(window, cx);
        Self { resource, area, previous, zoom: 1., offset: Point::default(), drag: None, pressed: false }
    }

    pub fn video(client: Arc<Client>, url: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let source = url.to_owned();
        let fetch = Arc::new(move |start, length| client.fetch_part(&source, start, length));
        let size = window.viewport_size().map(|side| (f32::from(side) * window.scale_factor()) as u32);
        let (player, mut changes) = Player::open(fetch, (size.width, size.height));
        let changes = cx.spawn(async move |this, cx| {
            while changes.next().await.is_some() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        cx.on_release(|this, cx| {
            if let Picture::Video(Video { shown: Some(frame), .. }) = &this.resource {
                cx.drop_image(frame.clone(), None);
            }
        })
        .detach();
        let video = Video { player, url: url.to_owned(), shown: None, seeking: None, _changes: changes };
        Self::from_picture(Picture::Video(video), window, cx)
    }

    fn player(&self) -> Option<&Player> {
        match &self.resource {
            Picture::Video(video) => Some(&video.player),
            _ => None,
        }
    }

    /// Moves the timeline to the pointer.
    fn scrub(&mut self, x: Pixels, viewport: Pixels, cx: &mut Context<Self>) {
        let Picture::Video(video) = &mut self.resource else { return };
        let (left, width) = timeline(viewport);
        let part = ((x - left) / width).clamp(0., 1.);
        video.seeking = Some(part);
        // Exactly at the end there is no frame to show.
        let length = video.player.state().duration;
        video.player.seek((f64::from(part) * length).min(length - 0.05));
        cx.notify();
    }

    fn end_scrub(&mut self, cx: &mut Context<Self>) {
        if let Picture::Video(video) = &mut self.resource
            && video.seeking.take().is_some()
        {
            cx.notify();
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = &self.previous {
            focus.focus(window, cx);
        }
        if let Picture::Video(video) = &mut self.resource
            && let Some(frame) = video.shown.take()
        {
            cx.drop_image(frame, Some(window));
        }
        cx.emit(DismissEvent);
    }

    fn scale(&mut self, factor: f32, anchor: Point<Pixels>) {
        let zoom = (self.zoom * factor).clamp(1., 16.);
        self.offset = anchor + (self.offset - anchor) * (zoom / self.zoom);
        self.zoom = zoom;
        if zoom == 1. {
            self.offset = Point::default();
        }
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let center = point(viewport.width / 2., viewport.height / 2.);
        // A video stays clear of the bar below it.
        let mut space = viewport.map(|side| f32::from(side) * 0.8775);
        let mut native = None;
        let mut playing = None;
        let loaded = match &mut self.resource {
            Picture::Remote(resource) => window.use_asset::<ImgResourceLoader>(resource, cx).map(|image| {
                image.map_err(|_| t("Bild konnte nicht geladen werden", "Could not load image"))
            }),
            Picture::Preview(image) => Some(Ok(image.clone())),
            Picture::Video(video) => {
                let state = video.player.state();
                space.height =
                    space.height.min(f32::from(viewport.height) - 2. * (BAR + 2. * BAR_EDGE)).max(1.);
                native = state.size.map(|(width, height)| size(width as f32, height as f32));
                let frame = state.frame.clone();
                if let Some(frame) = &frame
                    && video.shown.as_ref().is_none_or(|shown| shown.id != frame.id)
                    && let Some(old) = video.shown.replace(frame.clone())
                {
                    let _ = window.drop_image(old);
                }
                let loaded = match &state.error {
                    Some(_) => Some(Err(t("Video lässt sich nicht abspielen", "Could not play the video"))),
                    None if state.sound_only => Some(Err(t("Nur Ton", "Sound only"))),
                    None => frame.map(Ok),
                };
                playing = Some((state, video.seeking, video.url.clone()));
                loaded
            }
        };
        let is_video = playing.is_some();
        let content = match loaded {
            Some(Ok(image)) => {
                let native = native.unwrap_or_else(|| image.size(0).map(|v| v.0 as f32));
                let fit = (space.width / native.width).min(space.height / native.height);
                let size = native.map(|v| px(v * fit * self.zoom));
                let limit = point(
                    ((size.width - viewport.width) / 2.).max(px(0.)),
                    ((size.height - viewport.height) / 2.).max(px(0.)),
                );
                self.offset.x = self.offset.x.clamp(-limit.x, limit.x);
                self.offset.y = self.offset.y.clamp(-limit.y, limit.y);
                if let Some(player) = self.player() {
                    let room = size.map(|side| (f32::from(side) * window.scale_factor()).ceil() as u32);
                    player.set_room((room.width, room.height));
                }
                div()
                    .id("picture")
                    .absolute()
                    .left(center.x + self.offset.x - size.width / 2.)
                    .top(center.y + self.offset.y - size.height / 2.)
                    .w(size.width)
                    .h(size.height)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if e.click_count == 2 {
                                this.scale(if this.zoom == 1. { 2. } else { 0. }, Point::default());
                                cx.notify();
                            }
                            this.drag = Some(e.position);
                            this.pressed = true;
                        }),
                    )
                    .child(img(image).size_full().rounded(px(if is_video { 8. } else { 14. })))
                    .into_any_element()
            }
            Some(Err(message)) => {
                let failed =
                    playing.as_ref().and_then(|(state, _, url)| Some((state.error.clone()?, url.clone())));
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.))
                    .child(message)
                    .when_some(failed, |this, (reason, url)| {
                        this.child(div().max_w(px(560.)).text_size(px(12.)).opacity(0.7).child(reason)).child(
                            Press::new("video-browser", t("Im Browser öffnen", "Open in browser"))
                                .px(px(12.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .bg(rgba(0x20232bdf))
                                .child(t("Im Browser öffnen", "Open in browser"))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                    })
                    .into_any_element()
            }
            None => div().child(t("Lädt…", "Loading…")).into_any_element(),
        };
        let stalled = playing.as_ref().and_then(|(state, ..)| state.stalled.clone());
        let bar = playing
            .filter(|(state, ..)| state.error.is_none())
            .map(|(state, seeking, _)| self.bar(&state, seeking, viewport.width, cx));
        let close = Press::icon("close-picture", "x", t("Schließen", "Close"))
            .rounded_full()
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let viewer = div()
            .id("viewer")
            .role(Role::Dialog)
            .aria_label(if is_video { "Video" } else { t("Bild", "Picture") })
            .absolute()
            .inset_0()
            .occlude()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x080a0ec9))
            .text_color(white())
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => return this.close(window, cx),
                    "+" | "=" => this.scale(1.25, Point::default()),
                    "-" => this.scale(0.8, Point::default()),
                    "0" => this.scale(0., Point::default()),
                    key @ ("left" | "right" | "up" | "down") if this.player().is_none() => {
                        if this.zoom <= 1. {
                            return;
                        }
                        // Like the scroll bars of a page: down shows what is further down.
                        this.offset += match key {
                            "left" => point(px(80.), px(0.)),
                            "right" => point(px(-80.), px(0.)),
                            "up" => point(px(0.), px(80.)),
                            _ => point(px(0.), px(-80.)),
                        };
                    }
                    key => {
                        let Some(player) = this.player() else { return };
                        match key {
                            // On a button it presses that button.
                            "space" if this.area.is_focused(window) => player.toggle(),
                            "k" => player.toggle(),
                            "left" => player.skip(-5.),
                            "right" => player.skip(5.),
                            "home" => player.seek(0.),
                            "m" => player.toggle_sound(),
                            _ => return,
                        }
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close(window, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.drag = None;
                    this.end_scrub(cx);
                    if std::mem::take(&mut this.pressed)
                        && let Some(player) = this.player()
                    {
                        player.toggle();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                if matches!(&this.resource, Picture::Video(video) if video.seeking.is_some()) {
                    if e.dragging() {
                        this.scrub(e.position.x, window.viewport_size().width, cx);
                    } else {
                        this.end_scrub(cx);
                    }
                    return;
                }
                if e.dragging()
                    && this.zoom > 1.
                    && let Some(last) = this.drag.replace(e.position)
                {
                    this.offset += e.position - last;
                    this.pressed = false;
                    cx.notify();
                }
            }))
            .on_scroll_wheel(cx.listener(move |this, e: &ScrollWheelEvent, _, cx| {
                cx.stop_propagation();
                let delta = f32::from(e.delta.pixel_delta(px(36.)).y);
                this.scale((delta * 0.005).exp(), e.position - center);
                cx.notify();
            }))
            .child(content)
            .children(stalled.map(|why| {
                div()
                    .absolute()
                    .bottom(px(2. * BAR_EDGE + BAR + 24.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        h_flex()
                            .id("stalled")
                            .max_w(bar_width(viewport.width))
                            .px(px(14.))
                            .py(px(8.))
                            .gap(px(12.))
                            .rounded(px(10.))
                            .bg(rgba(0x20232bf2))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(div().min_w_0().truncate().child(format!(
                                "{} {why}",
                                t(
                                    "Weiter ließ sich das Video nicht laden.",
                                    "The rest of the video could not be loaded."
                                )
                            )))
                            .child(
                                Press::new("go-on", t("Nochmal versuchen", "Try again"))
                                    .flex_none()
                                    .px(px(12.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .bg(rgba(0xffffff1f))
                                    .child(t("Nochmal versuchen", "Try again"))
                                    .on_click(cx.listener(|this, _, _, _| {
                                        if let Some(player) = this.player() {
                                            player.toggle();
                                        }
                                    })),
                            ),
                    )
            }))
            .children(bar)
            .child(
                div()
                    .absolute()
                    .top(px(10.))
                    .right(px(12.))
                    .rounded_full()
                    .bg(rgba(0x20232bdf))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(close),
            );
        self.area.trap(viewer)
    }
}

impl Viewer {
    fn bar(
        &self,
        state: &State,
        seeking: Option<f32>,
        viewport: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let length = state.duration;
        let part =
            seeking.unwrap_or(if length > 0. { (state.time / length) as f32 } else { 0. }).clamp(0., 1.);
        let time = seeking.map_or(state.time, |part| f64::from(part) * length);
        let waiting = state.paused || state.ended;
        let (play, play_tip) =
            if waiting { ("play", t("Abspielen", "Play")) } else { ("pause", t("Anhalten", "Pause")) };
        let (sound, sound_tip) =
            if state.muted { ("mute", t("Ton an", "Unmute")) } else { ("unmute", t("Ton aus", "Mute")) };
        let width = bar_width(viewport);
        let button = |id: &'static str, name: &str, tip| {
            Press::icon_box(id, tip).child(icon(name).text_color(white()))
        };
        h_flex()
            .id("video-bar")
            .absolute()
            .bottom(px(BAR_EDGE))
            .left((viewport - width) / 2.)
            .w(width)
            .h(px(BAR))
            .items_center()
            .rounded(px(10.))
            .bg(rgba(0x20232bf2))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w(px(TIMELINE_LEFT))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pl(px(8.))
                    .child(button("video-play", play, play_tip).on_click(cx.listener(|this, _, _, _| {
                        if let Some(player) = this.player() {
                            player.toggle();
                        }
                    })))
                    .child(div().text_size(px(12.)).whitespace_nowrap().child(format!(
                        "{} / {}",
                        clock(time),
                        clock(length)
                    ))),
            )
            .child(
                div()
                    .id("video-timeline")
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.scrub(e.position.x, viewport, cx);
                        }),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgba(0xffffff38))
                            .child(div().w(relative(part)).h_full().rounded_full().bg(c(p().accent))),
                    ),
            )
            .child(div().w(px(TIMELINE_RIGHT)).flex().justify_end().pr(px(8.)).child(
                button("video-sound", sound, sound_tip).on_click(cx.listener(|this, _, _, _| {
                    if let Some(player) = this.player() {
                        player.toggle_sound();
                    }
                })),
            ))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::text::{TextView, TextViewState};
    use gpui_kit::{
        AppContext, Context, Entity, IntoElement, Modifiers, ParentElement, Render, SharedString, Styled,
        TestAppContext, Window, div, http_client, point, px,
    };
    use std::sync::{Arc, Mutex};

    struct Table {
        text: Entity<TextViewState>,
        clicked: Arc<Mutex<Option<SharedString>>>,
    }

    impl Render for Table {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let clicked = self.clicked.clone();
            div().w(px(700.)).child(TextView::new(&self.text).selectable(true).on_link_click(
                move |url, _, _, _| {
                    *clicked.lock().unwrap() = Some(url.clone());
                },
            ))
        }
    }

    fn setup(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_http_client(http_client::FakeHttpClient::create(|_| async {
                Ok(http_client::Response::builder()
                    .header("Content-Type", "image/svg+xml")
                    .body(http_client::AsyncBody::from(include_bytes!("../../assets/app.svg").to_vec()))?)
            }));
        });
    }

    #[gpui_kit::test]
    fn zoom_and_dismiss(cx: &mut TestAppContext) {
        use super::Viewer;
        use gpui_kit::{DismissEvent, ScrollDelta, ScrollWheelEvent};
        setup(cx);
        let (viewer, cx) =
            cx.add_window_view(|window, cx| Viewer::new("https://g/attachments/a", window, cx));
        let closed = Arc::new(Mutex::new(0));
        let count = closed.clone();
        let center = cx.update(|window, cx| {
            cx.subscribe(&viewer, move |_, _: &DismissEvent, _| *count.lock().unwrap() += 1).detach();
            let _ = window.draw(cx);
            let size = window.viewport_size();
            point(size.width / 2., size.height / 2.)
        });
        cx.run_until_parked();
        // The square fixture should cover about 88% of the shorter axis.
        let near_edge = point(center.x, center.y - center.x.min(center.y) * 0.87);
        cx.simulate_click(near_edge, Modifiers::default());
        assert_eq!(*closed.lock().unwrap(), 0);
        cx.simulate_event(ScrollWheelEvent {
            position: center,
            delta: ScrollDelta::Lines(point(0., 2.)),
            ..Default::default()
        });
        assert!(viewer.read_with(cx, |viewer, _| viewer.zoom > 1.));
        cx.simulate_keystrokes("0");
        assert_eq!(viewer.read_with(cx, |viewer, _| viewer.zoom), 1.);
        cx.simulate_click(point(px(5.), px(5.)), Modifiers::default());
        assert_eq!(*closed.lock().unwrap(), 1);
        cx.simulate_keystrokes("escape");
        assert_eq!(*closed.lock().unwrap(), 2);
    }

    /// The player answers from a thread of its own, so this waits for it.
    #[gpui_kit::test]
    fn control_a_video(cx: &mut TestAppContext) {
        use super::{BAR, BAR_EDGE, Picture, Video, Viewer, bar_width, timeline};
        use crate::video::{Part, Player};
        setup(cx);
        let clip = include_bytes!("../../assets/tests/clip.mp4");
        let fetch = Arc::new(|_, _| Ok(Part { start: 0, total: clip.len() as u64, bytes: clip.to_vec() }));
        let (viewer, cx) = cx.add_window_view(move |window, cx| {
            let player = Player::open(fetch, (800, 800)).0;
            let _changes = gpui_kit::Task::ready(());
            let video = Video { player, url: String::new(), shown: None, seeking: None, _changes };
            Viewer::from_picture(Picture::Video(video), window, cx)
        });
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let wait = |cx: &mut gpui_kit::VisualTestContext, done: &dyn Fn(&crate::video::State) -> bool| {
            loop {
                viewer.update(cx, |_, cx| cx.notify());
                cx.run_until_parked();
                cx.update(|window, cx| {
                    let _ = window.draw(cx);
                });
                let state = viewer.read_with(cx, |viewer, _| viewer.player().unwrap().state());
                if done(&state) || state.error.is_some() {
                    return state;
                }
                assert!(std::time::Instant::now() < end, "time {}", state.time);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        if wait(cx, &|state| state.frame.is_some() && state.duration > 0.).error.is_some() {
            return eprintln!("skipped, there is no libmpv");
        }
        let viewport = cx.update(|window, _| window.viewport_size());
        let center = point(viewport.width / 2., viewport.height / 2.);
        cx.simulate_keystrokes("space");
        wait(cx, &|state| state.paused);
        cx.simulate_click(center, Modifiers::default());
        wait(cx, &|state| !state.paused);
        cx.simulate_click(center, Modifiers::default());
        wait(cx, &|state| state.paused);
        let (left, width) = timeline(viewport.width);
        let line = viewport.height - px(BAR_EDGE + BAR / 2.);
        cx.simulate_click(point(left + width * 0.75, line), Modifiers::default());
        let state = wait(cx, &|state| state.time > 1.);
        assert!((state.time - state.duration * 0.75).abs() < 0.1, "{}", state.time);
        let bar = (viewport.width - bar_width(viewport.width)) / 2.;
        cx.simulate_click(point(bar + px(22.), line), Modifiers::default());
        wait(cx, &|state| !state.paused);
        cx.simulate_keystrokes("m");
        wait(cx, &|state| state.muted);
        wait(cx, &|state| state.ended);
    }

    #[test]
    fn times() {
        for (seconds, text) in [(0., "0:00"), (-1., "0:00"), (65.9, "1:05"), (3725., "1:02:05")] {
            assert_eq!(super::clock(seconds), text);
        }
    }

    #[gpui_kit::test]
    fn preview_pasted_png_before_upload(cx: &mut TestAppContext) {
        use gpui_kit::{Image, ImageFormat};
        setup(cx);
        let image =
            Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../../assets/app.png").to_vec()));
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let decoded = image.to_image_data(cx.svg_renderer()).unwrap();
            super::Viewer::from_picture(super::Picture::Preview(decoded), window, cx)
        });
        cx.run_until_parked();
        let center = cx.update(|window, cx| {
            let _ = window.draw(cx);
            let size = window.viewport_size();
            point(size.width / 2., size.height / 2.)
        });
        cx.simulate_click(center, Modifiers::default());
        cx.simulate_keystrokes("escape");
    }

    #[gpui_kit::test]
    fn click_html_screenshot_in_table(cx: &mut TestAppContext) {
        setup(cx);
        let clicked = Arc::new(Mutex::new(None));
        let result = clicked.clone();
        let source = crate::markdown::prepare(
            "| Before | After |\n| --- | --- |\n| <img src=\"https://g/attachments/a\" width=\"300\" alt=\"Before\"> | After |",
            "https://g",
            "o/r",
        );
        let (_, cx) = cx.add_window_view(move |_, cx| Table {
            text: cx.new(|cx| TextViewState::markdown(&source, cx)),
            clicked,
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        cx.simulate_click(point(px(60.), px(85.)), Modifiers::default());
        cx.run_until_parked();
        assert_eq!(result.lock().unwrap().as_deref(), Some("amboso-image:https://g/attachments/a"));
    }
}
