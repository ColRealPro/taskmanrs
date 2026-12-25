//! Motion. Curves and durations are the ones in the WinUI 2 control templates,
//! their animated icons and the theme animation tables that Task Manager uses.
//!
//! Nothing here runs by itself: painting asks where things are at the moment, and
//! the message loop repaints the reported areas until `busy` turns false.
use crate::app::Id;
use crate::dialog::Part;
use crate::gfx::{Color, Rect};
use std::cell::RefCell;
use std::time::Instant;

pub type Bez = [f32; 4];
/// "Fast out, slow in", the key spline of most control animations
pub const OUT: Bez = [0.0, 0.0, 0.0, 1.0];
/// The theme animations' curve, also the second half of the selection indicator
pub const THEME: Bez = [0.1, 0.9, 0.2, 1.0];
pub const LINEAR: Bez = [0.0, 0.0, 1.0, 1.0];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum K {
    Pill,
    /// The hamburger and the gear follow the mouse button
    Icon(Id),
    Card(u8),
    Drop,
    Fly,
    Dialog,
    Smoke,
    Bubble,
    Ghost(u32),
    Bar(u8),
    Id(Id),
    Part(Part),
}
/// Something with a beginning and an end.
struct Run {
    k: K,
    t0: Option<Instant>,
    ms: f32,
    r: Rect,
}
/// A value on its way to another one.
struct Tween {
    k: K,
    from: [f32; 4],
    to: [f32; 4],
    delay: f32,
    ease: Bez,
    run: Run,
}
struct Icon {
    id: Id,
    down: bool,
    /// How far the press had come when it was let go
    at: f32,
    run: Run,
}
struct Anim {
    on: bool,
    now: Instant,
    /// Off-screen renders look at one moment
    frozen: Option<f32>,
    runs: Vec<Run>,
    tweens: Vec<Tween>,
    icons: Vec<Icon>,
    checks: Vec<(K, bool)>,
}
thread_local! {
    static A: RefCell<Anim> = RefCell::new(Anim { on: false, now: Instant::now(), frozen: None, runs: Vec::new(), tweens: Vec::new(), icons: Vec::new(), checks: Vec::new() });
}

/// y of a cubic Bézier curve through (0,0) and (1,1) at x.
pub fn ease(b: Bez, x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if b == LINEAR || x == 0.0 || x == 1.0 {
        return x;
    }
    let f = |a: f32, c: f32, t: f32| 3.0 * a * t * (1.0 - t) * (1.0 - t) + 3.0 * c * t * t * (1.0 - t) + t * t * t;
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..18 {
        let m = (lo + hi) / 2.0;
        if f(b[0], b[2], m) < x { lo = m } else { hi = m }
    }
    f(b[1], b[3], (lo + hi) / 2.0)
}

impl Run {
    fn at(&self, now: Instant, frozen: Option<f32>) -> f32 {
        frozen.unwrap_or_else(|| self.t0.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32() * 1e3))
    }
}
impl Anim {
    fn at(&self, r: &Run) -> f32 {
        r.at(self.now, self.frozen)
    }
    fn all(&mut self) -> impl Iterator<Item = &mut Run> {
        self.runs.iter_mut().chain(self.tweens.iter_mut().map(|t| &mut t.run)).chain(self.icons.iter_mut().map(|i| &mut i.run))
    }
    fn tween(&mut self, k: K, to: [f32; 4], delay: f32, ms: f32, ease_: Bez, r: Rect) -> [f32; 4] {
        if !self.on {
            return to;
        }
        let (now, frozen) = (self.now, self.frozen);
        let Some(t) = self.tweens.iter_mut().find(|t| t.k == k) else {
            // Seen for the first time, there is nothing to come from.
            self.tweens.push(Tween { k, from: to, to, delay: 0.0, ease: LINEAR, run: Run { k, t0: Some(now), ms: 0.0, r } });
            return to;
        };
        let v = |t: &Tween| {
            let x = ease(t.ease, (t.run.at(now, frozen) - t.delay) / (t.run.ms - t.delay).max(0.01));
            std::array::from_fn(|i| t.from[i] + (t.to[i] - t.from[i]) * x)
        };
        let c = v(t);
        if t.to == to {
            return c;
        }
        *t = Tween { k, from: c, to, delay, ease: ease_, run: Run { k, t0: Some(now), ms: delay + ms, r } };
        v(t)
    }
}

/// Follows the "Animation effects" setting of Windows.
pub fn enable(on: bool) {
    A.with_borrow_mut(|a| {
        a.on = on;
        a.runs.clear();
        a.tweens.clear();
        a.icons.clear();
    });
}
pub fn freeze(ms: f32) {
    A.with_borrow_mut(|a| (a.on, a.frozen) = (true, Some(ms)));
}
/// A frame begins: everything in it sees the same moment, new animations start now.
pub fn clock() {
    A.with_borrow_mut(|a| {
        a.now = Instant::now();
        let n = a.now;
        a.all().filter(|r| r.t0.is_none()).for_each(|r| r.t0 = Some(n));
    });
}
pub fn busy() -> bool {
    A.with_borrow(|a| a.on && a.frozen.is_none() && (!a.runs.is_empty() || a.tweens.iter().map(|t| &t.run).chain(a.icons.iter().map(|i| &i.run)).any(|r| r.ms > 0.0)))
}
/// Areas to repaint for the next frame. What has reached its end is listed once more.
pub fn step() -> Vec<Rect> {
    A.with_borrow_mut(|a| {
        a.now = Instant::now();
        let (now, frozen) = (a.now, a.frozen);
        let mut v = Vec::new();
        for t in &mut a.tweens {
            if t.run.at(now, frozen) < t.delay {
                continue;
            }
            if t.run.ms > 0.0 {
                v.push(t.run.r);
                if t.run.at(now, frozen) >= t.run.ms {
                    (t.from, t.run.ms) = (t.to, 0.0);
                }
            }
        }
        for i in a.icons.iter_mut().filter(|i| i.run.ms > 0.0) {
            v.push(i.run.r);
            if i.run.at(now, frozen) >= i.run.ms {
                i.run.ms = 0.0;
            }
        }
        a.icons.retain(|i| i.down || i.run.ms > 0.0);
        a.runs.retain(|r| {
            v.push(r.r);
            r.at(now, frozen) < r.ms
        });
        v
    })
}
pub fn start(k: K, ms: f32, r: Rect) -> bool {
    A.with_borrow_mut(|a| {
        a.runs.retain(|r| r.k != k);
        if a.on {
            a.runs.push(Run { k, t0: None, ms, r });
        }
        a.on
    })
}
pub fn stop(k: K) {
    A.with_borrow_mut(|a| a.runs.retain(|r| r.k != k));
}
/// Milliseconds since this began, None when it is over or never ran.
pub fn ms(k: K) -> Option<f32> {
    A.with_borrow(|a| a.runs.iter().find(|r| r.k == k).map(|r| (a.at(r), r.ms)).filter(|t| t.0 < t.1).map(|t| t.0))
}
/// Forgets what buttons and check boxes looked like, when others take their place.
pub fn forget() {
    A.with_borrow_mut(|a| {
        a.tweens.clear();
        a.checks.clear();
    });
}

/// A button background; these cross-fade (BrushTransition).
pub fn fill(k: K, c: Color, r: Rect) -> Color {
    let f = |c: Color| [c.a() as f32, c.r() as f32, c.g() as f32, c.b() as f32].map(|v| v / 255.0);
    let p = |c: [f32; 4]| [c[0], c[1] * c[0], c[2] * c[0], c[3] * c[0]];
    let v = A.with_borrow_mut(|a| if a.on { Some(a.tween(k, p(f(c)), 0.0, 83.0, LINEAR, r)) } else { None });
    let Some(v) = v.filter(|v| *v != p(f(c))) else { return c };
    let b = |i: usize| ((v[i] / v[0].max(0.001)).clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    Color(((v[0] * 255.0 + 0.5) as u32) << 24 | b(1) << 16 | b(2) << 8 | b(3))
}
/// Scroll bar thickness. It waits a little before changing.
pub fn width(k: K, to: f32, delay: f32, r: Rect) -> f32 {
    A.with_borrow_mut(|a| a.tween(k, [to, 0.0, 0.0, 0.0], delay, 167.0, OUT, r))[0]
}
/// How much of a check mark is drawn yet, along its stroke.
pub fn check(k: K, on: bool, r: Rect) -> f32 {
    let new = A.with_borrow_mut(|a| match a.checks.iter_mut().find(|c| c.0 == k) {
        Some(c) => std::mem::replace(&mut c.1, on) != on,
        None => {
            a.checks.push((k, on));
            false
        }
    });
    if new {
        if on { start(k, 317.0, r); } else { stop(k) }
        clock();
    }
    ms(k).map_or(1.0, |t| ease([0.55, 0.0, 0.0, 1.0], t / 317.0))
}

/// Tells an animated icon whether it is held down.
pub fn press(id: Id, down: bool, r: Rect) {
    A.with_borrow_mut(|a| {
        if !a.on {
            return;
        }
        let i = a.icons.iter().position(|i| i.id == id);
        match (i, down) {
            (Some(i), _) if a.icons[i].down == down => {}
            (None, false) => {}
            (i, _) => {
                let at = i.map_or(0.0, |i| a.at(&a.icons[i].run)).min(PRESS);
                a.icons.retain(|i| i.id != id);
                let ms = if down { PRESS } else { (PRESS - at) / HURRY + if matches!(id, Id::Nav(_)) { 650.0 } else { 317.0 } };
                a.icons.push(Icon { id, down, at, run: Run { k: K::Icon(id), t0: None, ms, r } });
            }
        }
    });
}
const PRESS: f32 = 150.0;
/// A press cut short plays its rest this much faster before the release begins.
const HURRY: f32 = 7.0;
/// Where an icon is: milliseconds into the press, or into the release after it.
pub fn icon(id: Id) -> Option<(bool, f32)> {
    A.with_borrow(|a| {
        let i = a.icons.iter().find(|i| i.id == id)?;
        if i.down {
            return Some((true, if i.run.ms > 0.0 { a.at(&i.run).min(PRESS) } else { PRESS }));
        }
        let (t, lead) = (a.at(&i.run), (PRESS - i.at) / HURRY);
        if i.run.ms == 0.0 || t >= i.run.ms {
            None
        } else if t < lead {
            Some((true, i.at + t * HURRY))
        } else {
            Some((false, t - lead))
        }
    })
}
/// The hamburger's bars draw in at both ends, by this many pixels.
pub fn burger() -> f32 {
    let u = 1.0 / 3.0; // the icon is drawn on 48 units and shown at 16 px
    match icon(Id::Burger) {
        None => 0.0,
        Some((true, t)) => 10.0 * u * ease([0.167, 0.167, 0.0, 1.0], t / PRESS),
        Some((false, t)) if t < 133.0 => u * (10.0 - 11.0 * ease([0.85, 0.0, 0.75, 1.0], t / 133.0)),
        Some((false, t)) => -u * (1.0 - ease([0.35, 0.0, 0.0, 1.0], (t - 133.0) / 184.0)),
    }
}
/// The arrow of a combo box dips while it is held and jumps a little when let go.
pub fn chevron(id: Id) -> f32 {
    let u = 0.25; // 48 units at 12 px
    match icon(id) {
        None => 0.0,
        Some((true, t)) => 7.5 * u * ease([0.167, 0.167, 0.65, 1.0], t / PRESS),
        Some((false, t)) if t < 83.0 => u * (7.5 - 10.5 * ease([0.55, 0.0, 0.75, 1.0], t / 83.0)),
        Some((false, t)) => -3.0 * u * (1.0 - ease([0.35, 0.0, 0.0, 1.0], (t - 83.0) / 233.0)),
    }
}
/// The gear winds back a little and then goes round once. Degrees.
pub fn gear(id: Id) -> f32 {
    match icon(id) {
        None => 0.0,
        Some((true, t)) => -20.0 * ease([0.167, 0.167, 1.0, 1.0], t / PRESS),
        Some((false, t)) => -20.0 + 380.0 * ease(OUT, t / 650.0),
    }
}
/// Top and bottom of the selection indicator on its way from a to b: it stretches
/// until it reaches the new item, then lets go of the old one.
pub fn pill(a: f32, b: f32, h: f32, t: f32) -> (f32, f32) {
    let (d, p) = ((b - a).abs(), t / 600.0);
    let (near, far) = if p < 0.333 {
        (0.0, d * ease([0.9, 0.1, 1.0, 0.2], p / 0.333))
    } else {
        (d * ease(THEME, (p - 0.333) / 0.667), d)
    };
    if b > a { (a + near, a + far + h) } else { (a - far, a - near + h) }
}
/// How long a combo box list takes to open, and then its shadow to come up.
pub const DROP: f32 = 250.0;
pub const DROP_SHADOW: f32 = 500.0;
/// Which part of an opening combo box list shows, as (top, bottom). It opens around
/// the chosen item, which is `off` from the middle.
pub fn split(h: f32, off: f32, t: f32) -> (f32, f32) {
    let off_ = off.abs();
    let from = if off_ > h / 4.0 { 0.5 + 2.0 * (off_ / h - 0.25) } else { 0.5 };
    let full = 1.0 + 2.0 * off_ / h;
    let k = from + (full - from) * ease(OUT, t / DROP);
    (h / 2.0 + off - k * h / 2.0, h / 2.0 + off + k * h / 2.0)
}
/// Strength of the list's shadow: none until the list is open, then it settles in.
/// WinUI 3 apps do it this way (measured), Task Manager's older WinUI does not.
pub fn drop_shadow(t: f32) -> f32 {
    if t < DROP { 0.0 } else { 1.0 - (-(t - DROP) / 97.0).exp() }
}
