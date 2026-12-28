//! Guesses from the movement of the mouse what is about to be clicked, so that it can be loaded
//! before the click. A hand slows down towards its target, and how it slows down tells where it
//! stops. Rows and tabs say where they are with `target`, and what to do when they are aimed at.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::*;

use super::Prepare;
use crate::api::Subject;

/// Only the last bit of a movement says how it ends.
const MEMORY: f32 = 0.05;
/// While a frame is drawn, movements wait and then arrive all at once. What comes this close
/// together counts as one, because the time between them says nothing.
const BURST: f32 = 0.004;
/// With slow frames the memory is longer, up to this, so that there is something to compare.
const LONG_MEMORY: f32 = 0.2;
/// In pixels per second. Slower than this, the pointer is where it wants to be.
const RESTING: f32 = 80.;
/// In seconds. A stop further away than this is a guess about nothing.
const FAR: f32 = 0.3;
/// A pointer that stands still sends nothing, so this long after the last move it counts as resting.
const SETTLE: Duration = Duration::from_millis(40);

/// In seconds. A guess that changes faster than this is noise.
const STEADY: f32 = 0.015;

type Act = Rc<dyn Fn(&mut Window, &mut App)>;

struct Target {
    bounds: Bounds<Pixels>,
    key: SharedString,
    act: Act,
}

#[derive(Default)]
struct Aim {
    /// What the last frame showed, in the order it was painted.
    targets: Vec<Target>,
    path: Path,
    start: Option<Instant>,
    guess: Guess<SharedString>,
    settle: Option<Task<()>>,
}

thread_local! {
    static AIM: RefCell<Aim> = RefCell::default();
}

/// What the pointer seems to go for, since when, and whether that was acted on.
#[derive(Default)]
struct Guess<T>(Option<(T, f32, bool)>);

impl<T: PartialEq> Guess<T> {
    /// True once for every target that stays the guess for a moment.
    fn holds(&mut self, target: Option<T>, time: f32) -> bool {
        match (&mut self.0, target) {
            (Some((old, since, done)), Some(target)) if *old == target => {
                !std::mem::replace(done, *done || time - *since >= STEADY) && *done
            }
            (guess, target) => {
                *guess = target.map(|target| (target, time, false));
                false
            }
        }
    }
}

/// The way of the pointer: x, y, and the time in seconds.
#[derive(Default)]
struct Path {
    points: VecDeque<(f32, f32, f32)>,
    /// When the newest point began, if it is made of several.
    began: f32,
}

impl Path {
    fn push(&mut self, x: f32, y: f32, time: f32) {
        if !self.points.is_empty() && time - self.began < BURST {
            self.points.pop_back();
        } else {
            self.began = time;
        }
        self.points.push_back((x, y, time));
        let old = |path: &Self| {
            let age = path.points.front().map_or(0., |first| time - first.2);
            age > LONG_MEMORY || age > MEMORY && path.points.len() > 4
        };
        while old(self) {
            self.points.pop_front();
        }
    }

    /// Where the pointer will stop, once it is slowing down.
    fn landing(&self) -> Option<(f32, f32)> {
        let count = self.points.len();
        if count < 3 {
            return None;
        }
        let (first, middle, last) = (self.points[0], self.points[count / 2], self.points[count - 1]);
        let speed = |a: (f32, f32, f32), b: (f32, f32, f32)| {
            let time = b.2 - a.2;
            ((b.0 - a.0) / time, (b.1 - a.1) / time)
        };
        let (before, now) = (speed(first, middle), speed(middle, last));
        let (fast, slow) = (before.0.hypot(before.1), now.0.hypot(now.1));
        if slow < RESTING {
            return Some((last.0, last.1));
        }
        // Both speeds are averages, true in the middle of their stretch.
        let braking = (fast - slow) / ((last.2 - first.2) / 2.);
        if braking <= 0. {
            return None;
        }
        // The averages are true for the middle of their stretch, the stop is counted from its end.
        let past = (last.2 - middle.2) / 2.;
        let left = (slow / braking - past).max(0.);
        if left > FAR {
            return None;
        }
        // From the speed at the end evenly down to nothing.
        let reach = left / (left + past) * left / 2.;
        Some((last.0 + now.0 * reach, last.1 + now.1 * reach))
    }
}

fn hit(at: Point<Pixels>) -> Option<(SharedString, Act)> {
    AIM.with_borrow(|aim| {
        let target = aim.targets.iter().rev().find(|target| target.bounds.contains(&at))?;
        Some((target.key.clone(), target.act.clone()))
    })
}

/// Forget what the last frame showed. Also for something that covers the window: what is below it
/// cannot be clicked.
pub fn clear() {
    AIM.with_borrow_mut(|aim| aim.targets.clear());
}

pub fn cover() -> impl IntoElement {
    canvas(|_, _, _| clear(), |_, _, _, _| {}).absolute().size_0()
}

/// Goes into the element that can be clicked and takes its size.
pub fn target(
    key: impl Into<SharedString>,
    act: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let target = (key.into(), Rc::new(act) as Act);
    canvas(
        move |bounds, window, _| {
            let bounds = bounds.intersect(&window.content_mask().bounds);
            if bounds.size.width > px(0.) && bounds.size.height > px(0.) {
                let (key, act) = target;
                AIM.with_borrow_mut(|aim| aim.targets.push(Target { bounds, key, act }));
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// For everything that opens a pull request, issue or repository.
pub fn subject(subject: &Subject) -> impl IntoElement + use<> {
    let subject = subject.clone();
    target(subject.path(), move |window, cx| {
        window.dispatch_action(Box::new(Prepare(subject.clone())), cx);
    })
}

/// Watches the mouse for the whole window.
pub fn watch() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |_, _, window, _| {
            window.on_mouse_event(|event: &MouseMoveEvent, phase, window, cx| {
                // Whoever holds a button drags or marks something.
                if phase == DispatchPhase::Capture && event.pressed_button.is_none() {
                    moved(event.position, window, cx);
                }
            });
            window.on_mouse_event(|_: &ScrollWheelEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    settle(window, cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

fn moved(at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let (landing, time) = AIM.with_borrow_mut(|aim| {
        let time = aim.start.get_or_insert_with(Instant::now).elapsed().as_secs_f32();
        aim.path.push(at.x.into(), at.y.into(), time);
        (aim.path.landing(), time)
    });
    settle(window, cx);
    let (key, act) = landing.and_then(|(x, y)| hit(point(px(x), px(y)))).unzip();
    let holds = AIM.with_borrow_mut(|aim| aim.guess.holds(key, time));
    if let Some(act) = act.filter(|_| holds) {
        act(window, cx);
    }
}

/// Once nothing moves any more there is nothing to guess.
fn settle(window: &mut Window, cx: &mut App) {
    let task = window.spawn(cx, async move |cx| {
        cx.background_executor().timer(SETTLE).await;
        let _ = cx.update(|window, cx| {
            // Again, even if it was guessed before: what was loaded then may be gone by now.
            if let Some((_, act)) = hit(window.mouse_position()) {
                act(window, cx);
            }
        });
    });
    AIM.with_borrow_mut(|aim| aim.settle = Some(task));
}

#[cfg(test)]
mod tests {
    use super::{Guess, Path};

    /// Movements as hands make them (minimum jerk, with jitter) towards rows of a list. The guess
    /// has to be there well before the click, and must not load half of the list on the way.
    #[test]
    fn the_target_is_known_before_the_click() {
        let mut seed = 7_u32;
        let mut random = |from: f32, to: f32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            from + (to - from) * ((seed >> 8) as f32 / (1 << 24) as f32)
        };
        // How often the mouse reports, how often the app gets to read that, and the height of a row.
        for (rate, frames, row) in [
            (60., 60., 64.),
            (144., 144., 64.),
            (1000., 1000., 64.),
            (144., 144., 36.),
            (144., 25., 64.),
            (1000., 60., 64.),
            (1000., 144., 36.),
        ] {
            let runs = 2000;
            let (mut known, mut lead, mut wrong, mut hover) = (0, 0., 0, 0.);
            for _ in 0..runs {
                let from = (random(0., 1300.), random(0., 800.));
                let to = (random(70., 350.), random(100., 800.));
                let far = (to.0 - from.0).hypot(to.1 - from.1);
                // Fitts: further and smaller takes longer.
                let time = (0.1 + 0.12 * (far / row + 1.).log2()) * random(0.8, 1.3);
                let goal = (to.1 / row).floor();
                let mut path = Path::default();
                let mut guess = Guess::default();
                let (mut since, mut over) = (None, None);
                for step in 0..=(time * rate) as usize {
                    let at = step as f32 / rate;
                    let t = at / time;
                    let done = t * t * t * (10. - 15. * t + 6. * t * t);
                    let x = from.0 + (to.0 - from.0) * done + random(-0.5, 0.5);
                    let y = from.1 + (to.1 - from.1) * done + random(-0.5, 0.5);
                    // Everything since the last frame arrives with the next one.
                    let at = if rate == frames { at } else { (at * frames).ceil() / frames + at * 1e-4 };
                    path.push(x, y, at);
                    let row_at = |x: f32, y: f32| (60. ..360.).contains(&x).then(|| (y / row).floor());
                    // For comparison: when the pointer is over the row for good.
                    match row_at(x, y) == Some(goal) {
                        true => _ = over.get_or_insert(at),
                        false => over = None,
                    }
                    let landing = path.landing().and_then(|(x, y)| row_at(x, y));
                    if guess.holds(landing, at) {
                        if landing == Some(goal) {
                            since.get_or_insert(at);
                        } else {
                            wrong += 1;
                        }
                    }
                }
                hover += time - over.unwrap_or(time);
                if let Some(since) = since {
                    known += 1;
                    lead += time - since;
                }
            }
            let share = known as f32 / runs as f32;
            let (lead, wrong) = (lead / known as f32, wrong as f32 / runs as f32);
            println!(
                "{rate} Hz, {frames} frames, {row} px: known {share:.3}, {:.0} ms before the stop (over it for {:.0} ms), {wrong:.2} wrong",
                lead * 1000.,
                hover / runs as f32 * 1000.,
            );
            assert!(share > 0.9 && lead > 0.04 && wrong < 2.5);
        }
    }
}
