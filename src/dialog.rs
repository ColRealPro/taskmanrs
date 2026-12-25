//! ContentDialog lookalike drawn inside the window.
use crate::app::App;
use crate::gfx::*;
use crate::list::*;
use crate::textbox::TextBox;

pub struct Check {
    pub label: String,
    pub on: bool,
    pub id: u64,
    pub indent: i32,
}
pub type Done = Box<dyn FnOnce(&mut App, &Dialog)>;
#[derive(Default)]
pub struct Dialog {
    pub title: String,
    pub body: Vec<String>,
    /// Scrolling checkbox list (column chooser, affinity, wait chain)
    pub list: Vec<Check>,
    /// Checkbox under the text ("Don't ask me again")
    pub check: Option<(String, bool)>,
    /// Primary stays disabled until `check` is ticked
    pub need_check: bool,
    pub need_list: bool,
    /// The first list entry toggles all others
    pub all: bool,
    pub inputs: Vec<(String, TextBox)>,
    /// Scrolling read-only text rows
    pub lines: Vec<String>,
    pub primary: Option<String>,
    pub close: String,
    pub done: Option<Done>,
    pub busy: bool,
    pub width: i32,
    pub scroll: i32,
    pub focus: i32,
    // laid out
    pub rect: Rect,
    list_r: Rect,
    check_r: Rect,
    in_r: Vec<Rect>,
    b1: Rect,
    b2: Rect,
    pub hot: Part,
    pub down: Part,
}
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Part {
    #[default]
    None,
    Primary,
    Close,
    Check,
    List(usize),
    Input(usize),
}
const ROW: i32 = 32;

impl Dialog {
    pub fn new(title: &str, body: &[&str], primary: &str, close: &str, done: impl FnOnce(&mut App, &Dialog) + 'static) -> Dialog {
        Dialog { title: title.into(), body: body.iter().map(|s| s.to_string()).collect(), primary: Some(primary.into()), close: close.into(), done: Some(Box::new(done)), width: 440, ..Default::default() }
    }
    pub fn info(title: &str, body: &[&str]) -> Dialog {
        Dialog { title: title.into(), body: body.iter().map(|s| s.to_string()).collect(), close: "OK".into(), width: 440, ..Default::default() }
    }
    pub fn enabled(&self) -> bool {
        (!self.need_check || self.check.as_ref().is_some_and(|c| c.1)) && (!self.need_list || self.list.iter().any(|c| c.on))
    }
    pub fn layout(&mut self, tx: &mut Text, win: Rect, s: f32) {
        let d = |v: i32| (v as f32 * s).round() as i32;
        let w = d(self.width).min(win.w - d(32));
        let iw = w - d(48);
        let mut h = d(24);
        for l in tx.wrap_lines(&self.title, font::X20S, iw) {
            let _ = l;
            h += d(28);
        }
        h += d(12);
        for b in &self.body {
            h += tx.wrap_lines(b, font::X14, iw).len() as i32 * d(20) + d(8);
        }
        let foot = d(80);
        let mut y = h;
        self.in_r.clear();
        for _ in &self.inputs {
            self.in_r.push(Rect::new(d(24), y + d(22), iw, d(32)));
            y += d(66);
        }
        let rows = self.list.len().max(self.lines.len()) as i32;
        let list_h = if rows == 0 { 0 } else { (rows * d(ROW)).min((win.h - y - foot - d(24) - d(40)).max(d(96))).min(d(ROW * 11)) };
        self.list_r = Rect::new(d(24), y, iw, list_h);
        y += list_h;
        if self.check.is_some() {
            self.check_r = Rect::new(d(24), y + d(4), iw, d(32));
            y += d(36);
        }
        y += d(20);
        let r = Rect::new(win.x + (win.w - w) / 2, win.y + ((win.h - y - foot) / 2).max(d(8)), w, y + foot);
        self.rect = r;
        let mv = |q: Rect| Rect::new(q.x + r.x, q.y + r.y, q.w, q.h);
        self.list_r = mv(self.list_r);
        self.check_r = mv(self.check_r);
        for q in &mut self.in_r {
            *q = mv(*q);
        }
        let by = r.b() - d(56);
        let half = (iw - d(8)) / 2;
        self.b2 = Rect::new(r.x + d(24) + half + d(8), by, half, d(32));
        self.b1 = if self.primary.is_some() { Rect::new(r.x + d(24), by, half, d(32)) } else { Rect::default() };
        let max = rows * d(ROW) - self.list_r.h;
        self.scroll = self.scroll.min(max).max(0);
    }
    pub fn hit(&self, x: i32, y: i32, s: f32) -> Part {
        if self.b1.has(x, y) {
            return Part::Primary;
        }
        if self.b2.has(x, y) && !self.close.is_empty() {
            return Part::Close;
        }
        if self.check.is_some() && self.check_r.has(x, y) {
            return Part::Check;
        }
        if let Some(i) = self.in_r.iter().position(|r| r.has(x, y)) {
            return Part::Input(i);
        }
        if self.list_r.has(x, y) {
            let i = ((y - self.list_r.y + self.scroll) as f32 / (ROW as f32 * s)) as usize;
            if i < self.list.len() {
                return Part::List(i);
            }
        }
        Part::None
    }
    pub fn input_rect(&self, i: usize) -> Rect {
        self.in_r.get(i).copied().unwrap_or_default()
    }
    pub fn wheel(&mut self, dy: i32, s: f32) {
        let max = (self.list.len().max(self.lines.len()) as f32 * ROW as f32 * s) as i32 - self.list_r.h;
        self.scroll = (self.scroll - dy).min(max).max(0);
    }
    pub fn toggle(&mut self, p: Part) {
        match p {
            Part::Check => {
                if let Some(c) = &mut self.check {
                    c.1 = !c.1;
                }
            }
            Part::List(i) => {
                self.list[i].on = !self.list[i].on;
                if self.all {
                    if i == 0 {
                        let v = self.list[0].on;
                        self.list.iter_mut().for_each(|c| c.on = v);
                    } else {
                        self.list[0].on = self.list[1..].iter().all(|c| c.on);
                    }
                }
            }
            _ => {}
        }
    }
    pub fn paint(&mut self, cx: &mut Cx, win: Rect) {
        let th = cx.th;
        cx.cv.fill(win, Color::rgb(0).alpha(0.30));
        let r = self.rect;
        let rad = 8.0 * cx.s;
        let (top, bot) = if th.dark { (Color::rgb(0x2b2b2b), Color::rgb(0x202020)) } else { (Color::rgb(0xffffff), Color::rgb(0xf3f3f3)) };
        // Shadow
        for i in 0..6 {
            let g = cx.d(3 * (6 - i));
            cx.cv.round(Rect::new(r.x - g, r.y - g + cx.d(6), r.w + 2 * g, r.h + 2 * g), rad + g as f32, Color::rgb(0).alpha(0.045));
        }
        cx.cv.round(r, rad, bot);
        let foot = cx.d(80);
        cx.cv.round4(Rect::new(r.x, r.y, r.w, r.h - foot), [rad, rad, 0.0, 0.0], top);
        cx.cv.fill(Rect::new(r.x, r.b() - foot, r.w, cx.d(1)), th.line);
        cx.cv.round_stroke(r, rad, cx.s, if th.dark { Color::rgb(0x454545) } else { Color::rgb(0xd0d0d0) });
        let iw = r.w - cx.d(48);
        let x = r.x + cx.d(24);
        let mut y = r.y + cx.d(24);
        for l in cx.tx.wrap_lines(&self.title, font::X20S, iw) {
            cx.tx.draw(cx.cv, Rect::new(x, y, iw, cx.d(28)), &l, font::X20S, th.text, Al::L);
            y += cx.d(28);
        }
        y += cx.d(12);
        for b in &self.body {
            for l in cx.tx.wrap_lines(b, font::X14, iw) {
                cx.tx.draw(cx.cv, Rect::new(x, y, iw, cx.d(20)), &l, font::X14, th.text, Al::L);
                y += cx.d(20);
            }
            y += cx.d(8);
        }
        for (i, (l, t)) in self.inputs.iter_mut().enumerate() {
            let q = self.in_r[i];
            cx.tx.draw(cx.cv, Rect::new(q.x, q.y - cx.d(22), q.w, cx.d(20)), l, font::X14, th.text, Al::L);
            input_box(cx, q, t.focus, self.hot == Part::Input(i));
            t.paint(cx, q.inset(cx.d(11), 0, cx.d(11), 0), font::X14, "", th.dim);
        }
        let lr = self.list_r;
        let rh = cx.d(ROW);
        let (scroll, hot) = (self.scroll, self.hot);
        cx.cv.with_clip(lr, |cv| {
            let mut c2 = Cx { cv, tx: cx.tx, th, s: cx.s, icons: cx.icons, ipx: cx.ipx };
            for (i, c) in self.list.iter().enumerate() {
                let q = Rect::new(lr.x, lr.y + i as i32 * rh - scroll, lr.w - c2.d(12), rh);
                if q.b() <= lr.y || q.y >= lr.b() {
                    continue;
                }
                let ind = c2.d(c.indent * 24);
                checkbox(&mut c2, q.inset(ind, 0, 0, 0), &c.label, c.on, hot == Part::List(i), true);
            }
        });
        cx.cv.with_clip(lr, |cv| {
            for (i, l) in self.lines.iter().enumerate() {
                let q = Rect::new(lr.x, lr.y + i as i32 * rh - scroll, lr.w - 12, rh);
                cx.tx.draw(cv, q, l, if l.starts_with(' ') { font::X14 } else { font::X14S }, th.text, Al::L);
            }
        });
        let tot = self.list.len().max(self.lines.len()) as i32 * rh;
        if tot > lr.h && lr.h > 0 {
            let h = (lr.h * lr.h / tot).max(cx.d(24));
            let ty = lr.y + (lr.h - h) * self.scroll / (tot - lr.h);
            cx.cv.round(Rect::new(lr.r() - cx.d(4), ty, cx.d(3), h), 1.5 * cx.s, th.scroll);
        }
        if let Some((l, on)) = &self.check {
            checkbox(cx, self.check_r, l, *on, self.hot == Part::Check, true);
        }
        if let Some(p) = &self.primary {
            button(cx, self.b1, p, true, self.enabled(), self.hot == Part::Primary, self.down == Part::Primary, self.focus == 0);
        }
        if !self.close.is_empty() {
            button(cx, self.b2, &self.close, self.primary.is_none(), true, self.hot == Part::Close, self.down == Part::Close, self.focus == 1);
        }
        if self.busy {
            let q = Rect::new(x, r.b() - foot - cx.d(16), iw, cx.d(3));
            cx.cv.round(q, 1.5 * cx.s, th.ctl);
            let t = (unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } % 1600) as f32 / 1600.0;
            let w = q.w * 2 / 5;
            let bx = q.x - w + ((q.w + w) as f32 * t) as i32;
            cx.cv.with_clip(q, |cv| cv.round(Rect::new(bx, q.y, w, q.h), 1.5, th.accent));
        }
    }
}

pub fn button(cx: &mut Cx, r: Rect, label: &str, accent: bool, on: bool, hot: bool, down: bool, focus: bool) {
    let th = cx.th;
    let rad = 4.0 * cx.s;
    if accent && on {
        let c = th.accent.alpha(if down { 0.8 } else if hot { 0.9 } else { 1.0 });
        cx.cv.round(r, rad, c);
        cx.tx.draw(cx.cv, r, label, font::X14, th.on_accent, Al::C);
    } else {
        cx.cv.round(r, rad, if hot && on && !down { th.ctl_hover } else { th.ctl });
        cx.cv.round_stroke(r, rad, cx.s, th.ctl_line);
        cx.tx.draw(cx.cv, r, label, font::X14, if on { th.text } else { th.disabled }, Al::C);
    }
    if focus && FOCUS.with(|f| f.get()) {
        cx.cv.round_stroke(r.inset(-cx.d(3), -cx.d(3), -cx.d(3), -cx.d(3)), rad + 3.0, 2.0 * cx.s, th.text);
    }
}
pub fn checkbox(cx: &mut Cx, r: Rect, label: &str, on: bool, hot: bool, enabled: bool) {
    let th = cx.th;
    let n = cx.d(20);
    let b = Rect::new(r.x, r.y + (r.h - n) / 2, n, n);
    let rad = 4.0 * cx.s;
    if on {
        cx.cv.round(b, rad, if !enabled { th.disabled } else if hot { th.accent.alpha(0.9) } else { th.accent });
        cx.tx.draw(cx.cv, b, "\u{E73E}", font::I12, th.on_accent, Al::C);
    } else {
        if hot {
            cx.cv.round(b, rad, th.ctl);
        }
        cx.cv.round_stroke(b, rad, cx.s, if th.dark { Color::rgb(0xffffff).alpha(0.545) } else { Color::rgb(0).alpha(0.4458) });
    }
    cx.tx.draw(cx.cv, Rect::new(b.r() + cx.d(8), r.y, r.w - n - cx.d(8), r.h), label, font::X14, if enabled { th.text } else { th.disabled }, Al::L);
}
pub fn input_box(cx: &mut Cx, r: Rect, focus: bool, hot: bool) {
    let th = cx.th;
    let rad = 4.0 * cx.s;
    let bg = if focus { if th.dark { Color::rgb(0x1e1e1e).alpha(0.7) } else { Color::rgb(0xffffff) } } else if hot { th.ctl_hover } else { th.ctl };
    cx.cv.round(r, rad, bg);
    cx.cv.round_stroke(r, rad, cx.s, th.ctl_line);
    let t = if focus { cx.d(2) } else { cx.d(1) };
    let c = if focus { th.accent } else if th.dark { Color::rgb(0xffffff).alpha(0.545) } else { Color::rgb(0).alpha(0.4458) };
    cx.cv.with_clip(Rect::new(r.x, r.b() - t, r.w, t), |cv| cv.round_stroke(r, rad, t as f32, c));
}
