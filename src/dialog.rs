//! ContentDialog lookalike drawn inside the window.
use crate::anim::{self, K};
use crate::app::App;
use crate::gfx::*;
use crate::list::*;
use crate::textbox::TextBox;
use crate::theme::Theme;

#[derive(Default)]
pub struct Check {
    pub label: String,
    pub on: bool,
    pub id: u64,
    /// Depth in a tree
    pub indent: i32,
    /// Its children are hidden
    pub shut: bool,
}
pub type Done = Box<dyn FnOnce(&mut App, &Dialog)>;
#[derive(Default)]
pub struct Dialog {
    pub title: String,
    /// The error symbol beside the title
    pub icon: bool,
    /// Greyed explanation above everything else, and where its "Learn more" goes
    pub hint: Option<(&'static str, &'static str)>,
    pub body: String,
    /// Path behind the copy button next to the text
    pub copy: Option<String>,
    /// Checkboxes (column chooser, affinity, wait chain)
    pub list: Vec<Check>,
    /// `list` is a tree
    pub tree: bool,
    /// Checkbox under the text ("Don't ask me again")
    pub check: Option<(String, bool)>,
    /// The first list entry toggles all others
    pub all: bool,
    pub need_list: bool,
    pub inputs: Vec<(String, TextBox)>,
    /// Header row, then rows of the same length
    pub table: Vec<Vec<String>>,
    pub primary: Option<String>,
    pub close: String,
    pub done: Option<Done>,
    /// Runs when it is closed without the primary button
    pub cancel: Option<Done>,
    pub busy: bool,
    pub scroll: i32,
    pub focus: Part,
    // laid out
    pub rect: Rect,
    /// Scrolling part, and what is in it at which offset
    view: Rect,
    flow: Vec<(i32, i32, El)>,
    tall: i32,
    head: Vec<String>,
    sep: i32,
    cols: Vec<i32>,
    /// Widths of the list's checkboxes, then of the single one
    wide: Vec<i32>,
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
    Arrow(usize),
    Input(usize),
    Link,
    Copy,
}
#[derive(Clone)]
enum El {
    Text(Vec<String>, bool),
    Link,
    List,
    Check,
    Input(usize),
    Table,
    Busy,
}
/// A row of either list: a 32 px checkbox and its spacing.
const ROW: i32 = 44;
const TROW: i32 = 24;

impl Dialog {
    pub fn new(title: &str, body: &str, primary: &str, close: &str, done: impl FnOnce(&mut App, &Dialog) + 'static) -> Dialog {
        Dialog { primary: Some(primary.into()), done: Some(Box::new(done)), ..Dialog::info(title, body, close) }
    }
    pub fn info(title: &str, body: &str, close: &str) -> Dialog {
        Dialog { title: title.into(), body: body.into(), close: close.into(), ..Default::default() }
    }
    pub fn error(title: &str, body: &str) -> Dialog {
        Dialog { icon: true, ..Dialog::info(title, body, "OK") }
    }
    pub fn enabled(&self) -> bool {
        !self.need_list || self.list.iter().any(|c| c.on)
    }
    /// List entries whose parents are all open.
    fn rows(&self) -> Vec<usize> {
        let mut under = i32::MAX;
        let mut v = Vec::with_capacity(self.list.len());
        for (i, c) in self.list.iter().enumerate() {
            if c.indent > under {
                continue;
            }
            under = if c.shut { c.indent } else { i32::MAX };
            v.push(i);
        }
        v
    }
    fn parent(&self, i: usize) -> bool {
        self.list.get(i + 1).is_some_and(|c| c.indent > self.list[i].indent)
    }
    pub fn layout(&mut self, tx: &mut Text, win: Rect, s: f32) {
        let d = |v: i32| (v as f32 * s).round() as i32;
        let wide = |tx: &mut Text, l: &[String], f: Font| l.iter().map(|l| tx.width(l, f).ceil() as i32).max().unwrap_or(0);
        // Text wraps at the maximum width, then the box closes in on what that took.
        let max = (if self.table.is_empty() { d(548) } else { d(900) }).min(win.w) - d(50);
        let extra = if self.icon { d(44) } else { 0 };
        self.head = tx.wrap_lines(&self.title, font::X20S, max - extra);
        let mut w = wide(tx, &self.head, font::X20S) + extra;
        let side = if self.copy.is_some() { d(42) } else { 0 };
        let mut flow: Vec<(i32, El)> = Vec::new();
        self.wide.clear();
        let lines = |tx: &mut Text, n: usize| (n as f32 * tx.metrics(font::X14).1).ceil() as i32;
        if let Some((t, _)) = self.hint {
            let l = tx.wrap_lines(t, font::X14, max);
            w = w.max(wide(tx, &l, font::X14));
            flow.push((lines(tx, l.len()), El::Text(l, true)));
            flow.push((d(21), El::Link));
        }
        if !self.body.is_empty() {
            let l = tx.wrap_lines(&self.body, font::X14, max - side);
            w = w.max(wide(tx, &l, font::X14) + side);
            flow.push((lines(tx, l.len()), El::Text(l, false)));
        }
        if !self.list.is_empty() {
            for c in &self.list {
                let k = (tx.width(&c.label, font::X14).ceil() as i32 + d(28)).max(d(120));
                self.wide.push(k);
                w = w.max(k + if self.tree { d(44 + 16 * c.indent) } else { 0 });
            }
            flow.push((d(ROW) * self.rows().len() as i32, El::List));
        }
        if let Some((t, _)) = &self.check {
            let k = (tx.width(t, font::X14).ceil() as i32 + d(28)).max(d(120));
            self.wide.push(k);
            w = w.max(k);
            flow.push((d(32), El::Check));
        }
        for i in 0..self.inputs.len() {
            w = d(400);
            flow.push((d(56), El::Input(i)));
        }
        if let Some(n) = self.table.first().map(|r| r.len()) {
            self.cols = (0..n).map(|c| self.table.iter().map(|r| tx.width(&r[c], font::X12).ceil() as i32).max().unwrap_or(0) + d(24)).collect();
            // Too many adapters: the widest columns give way first.
            while self.cols.iter().sum::<i32>() > max {
                let Some(m) = self.cols.iter_mut().skip(1).max().filter(|m| **m > d(40)) else { break };
                *m -= d(4);
            }
            w = w.max(self.cols.iter().sum::<i32>());
            flow.push((d(TROW) * self.table.len() as i32, El::Table));
        }
        if self.busy {
            flow.push((d(3), El::Busy));
        }
        let btn = |tx: &mut Text, t: &str| tx.width(t, font::X14).ceil() as i32 + d(24);
        let bw = self.primary.as_ref().map_or(0, |p| btn(tx, p)).max(btn(tx, &self.close));
        w = (w.max(2 * bw + d(8)) + d(50)).clamp(d(320), max + d(50)).min(win.w);
        let gap = if self.check.is_some() || self.hint.is_some() { d(13) } else if self.inputs.is_empty() { 0 } else { d(12) };
        let mut y = 0;
        self.flow.clear();
        for (i, (h, e)) in flow.into_iter().enumerate() {
            y += if i == 0 { 0 } else if matches!(e, El::Busy) { d(18) } else { gap };
            self.flow.push((y, h, e));
            y += h;
        }
        self.tall = y;
        let mut th = (self.head.len() as f32 * tx.metrics(font::X20S).1).ceil() as i32;
        if self.icon {
            th = th.max(d(32));
        }
        let rest = 2 * d(1) + d(24) + th + d(12) + d(24) + d(1) + d(80);
        let vh = y.min(if self.table.is_empty() { d(290) } else { win.h }).min(win.h - rest).max(0);
        let h = (rest + vh).max(d(184));
        let r = Rect::new(win.x + (win.w - w + 1) / 2, win.y + ((win.h - h + 1) / 2).max(0), w, h);
        self.rect = r;
        self.sep = r.b() - d(1) - d(80) - d(1);
        self.view = Rect::new(r.x + d(25), r.y + d(25) + th + d(12), w - d(50), vh);
        let (by, half) = (r.b() - d(57), (w - d(50) - d(8)) / 2);
        self.b2 = Rect::new(r.r() - d(25) - half, by, half, d(32));
        self.b1 = if self.primary.is_some() { Rect::new(r.x + d(25), by, w - d(58) - half, d(32)) } else { Rect::default() };
        self.scroll = self.scroll.min(self.tall - vh).max(0);
    }
    /// Where a clickable part is on screen.
    fn part_rect(&self, p: Part, s: f32) -> Rect {
        let d = |v: i32| (v as f32 * s).round() as i32;
        let v = self.view;
        let at = |f: fn(&El, usize) -> bool, i: usize| self.flow.iter().find(|x| f(&x.2, i)).map_or(Rect::default(), |x| Rect::new(v.x, v.y + x.0 - self.scroll, v.w, x.1));
        let list = |i: usize| {
            let r = at(|e, _| matches!(e, El::List), 0);
            let n = self.rows().iter().position(|k| *k == i).unwrap_or(0) as i32;
            Rect::new(r.x + if self.tree { d(44 + 16 * self.list[i].indent) } else { 0 }, r.y + d(ROW) * n + d(if self.tree { 6 } else { 12 }), self.wide[i], d(32))
        };
        match p {
            Part::Primary => self.b1,
            Part::Close => self.b2,
            Part::Check => Rect { w: self.wide.last().copied().unwrap_or(0), ..at(|e, _| matches!(e, El::Check), 0) },
            Part::Link => Rect { w: d(73), ..at(|e, _| matches!(e, El::Link), 0) },
            Part::Copy => {
                let r = at(|e, _| matches!(e, El::Text(_, false)), 0);
                Rect::new(r.r() - d(30), r.y, d(30), r.h)
            }
            Part::Input(i) => at(|e, i| matches!(e, El::Input(k) if *k == i), i).inset(0, d(24), 0, 0),
            Part::List(i) => list(i),
            Part::Arrow(i) => {
                let r = list(i);
                Rect::new(r.x - d(32), r.y, d(26), r.h)
            }
            Part::None => Rect::default(),
        }
    }
    fn parts(&self) -> Vec<Part> {
        let mut v = Vec::new();
        if self.hint.is_some() {
            v.push(Part::Link);
        }
        if self.copy.is_some() {
            v.push(Part::Copy);
        }
        v.extend(self.rows().into_iter().map(Part::List));
        v.extend((0..self.inputs.len()).map(Part::Input));
        if self.check.is_some() {
            v.push(Part::Check);
        }
        if self.primary.is_some() && self.enabled() {
            v.push(Part::Primary);
        }
        if !self.close.is_empty() {
            v.push(Part::Close);
        }
        v
    }
    pub fn hit(&self, x: i32, y: i32, s: f32) -> Part {
        for p in [Part::Primary, Part::Close] {
            if self.part_rect(p, s).has(x, y) && (p == Part::Primary || !self.close.is_empty()) {
                return p;
            }
        }
        if !self.view.has(x, y) {
            return Part::None;
        }
        let arrows = if self.tree { self.rows().into_iter().filter(|&i| self.parent(i)).map(Part::Arrow).collect() } else { Vec::new() };
        self.parts().into_iter().chain(arrows).find(|p| self.part_rect(*p, s).has(x, y)).unwrap_or(Part::None)
    }
    pub fn tip(&self, p: Part) -> &str {
        match p {
            Part::Copy => "Copy path",
            Part::Check => self.check.as_ref().map_or("", |c| &c.0),
            _ => "",
        }
    }
    pub fn input_rect(&self, i: usize, s: f32) -> Rect {
        self.part_rect(Part::Input(i), s)
    }
    pub fn wheel(&mut self, dy: i32) {
        self.scroll = (self.scroll - dy).min(self.tall - self.view.h).max(0);
    }
    /// Tab: on to the next stop, scrolling it into view.
    pub fn step(&mut self, back: bool, s: f32) {
        let v = self.parts();
        let n = v.len() as i32;
        let i = v.iter().position(|p| *p == self.focus).map_or(if back { n - 1 } else { 0 }, |i| (i as i32 + if back { -1 } else { 1 }).rem_euclid(n.max(1)));
        self.focus = v.get(i as usize).copied().unwrap_or_default();
        for (i, t) in self.inputs.iter_mut().enumerate() {
            t.1.focus = self.focus == Part::Input(i);
        }
        if !matches!(self.focus, Part::Primary | Part::Close) {
            let r = self.part_rect(self.focus, s);
            let m = (4.0 * s) as i32;
            self.wheel((self.view.y - r.y + m).max(0).max(self.view.b() - r.b() - m).min((self.view.y - r.y + m).max(0)));
        }
    }
    pub fn toggle(&mut self, p: Part) {
        match p {
            Part::Check => {
                if let Some(c) = &mut self.check {
                    c.1 = !c.1;
                }
            }
            Part::Arrow(i) => self.list[i].shut ^= true,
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
    pub fn paint(&mut self, cx: &mut Cx) {
        let th = cx.th;
        let (r, l) = (self.rect, cx.d(1).max(1));
        let rad = 8.0 * cx.s;
        shadow(cx, r, rad, 8);
        let base = Color::rgb(if th.dark { 0x202020 } else { 0xf3f3f3 });
        cx.cv.round(r, rad, base);
        let inner = rad - l as f32;
        cx.cv.round4(Rect::new(r.x + l, r.y + l, r.w - 2 * l, self.sep - r.y - l), [inner, inner, 0.0, 0.0], Color(if th.dark { 0x0dffffff } else { 0xffffffff }));
        cx.cv.fill(Rect::new(r.x + l, self.sep, r.w - 2 * l, l), Color(if th.dark { 0x0dffffff } else { 0xffffffff }));
        cx.cv.fill(Rect::new(r.x + l, self.sep, r.w - 2 * l, l), Color(if th.dark { 0x19000000 } else { 0x0f000000 }));
        cx.cv.round_stroke(r, rad, cx.s, Color(0x66757575));
        let (mut x, y) = (r.x + cx.d(25), r.y + cx.d(25));
        if self.icon {
            error_icon(cx, Rect::new(x, y, cx.d(32), cx.d(32)));
            x += cx.d(44);
        }
        let ph = cx.tx.metrics(font::X20S).1;
        for (i, t) in self.head.iter().enumerate() {
            cx.tx.draw_top(cx.cv, Rect::new(x, y + (i as f32 * ph).round() as i32, r.w, ph as i32), t, font::X20S, th.text, Al::L);
        }
        let v = self.view;
        let (s, hot, down) = (cx.s, self.hot, self.down);
        // Focus rings and the scroll bar may reach into the margin.
        cx.cv.with_clip(Rect::new(r.x + l, v.y, r.w - 2 * l, v.h), |cv| {
            let mut c2 = Cx { cv, tx: cx.tx, th, s, icons: cx.icons, ipx: cx.ipx };
            let cx = &mut c2;
            for (y, h, e) in self.flow.clone() {
                let q = Rect::new(v.x, v.y + y - self.scroll, v.w, h);
                if q.b() <= v.y || q.y >= v.b() {
                    continue;
                }
                match e {
                    El::Text(t, dim) => {
                        let ph = cx.tx.metrics(font::X14).1;
                        for (i, t) in t.iter().enumerate() {
                            cx.tx.draw_top(cx.cv, Rect::new(q.x, q.y + (i as f32 * ph).round() as i32, r.w, ph as i32), t, font::X14, ink(th, if dim { 2 } else { 0 }), Al::L);
                        }
                        if self.copy.is_some() && !dim {
                            let b = self.part_rect(Part::Copy, s);
                            let st = state(true, hot == Part::Copy, down == Part::Copy);
                            let c = anim::fill(K::Part(Part::Copy), neutral(th, st).fill, b);
                            cx.cv.round(b, 4.0 * s, c);
                            cx.tx.draw(cx.cv, b, "\u{E8C8}", font::I20, ink(th, st), Al::C);
                        }
                    }
                    El::Link => {
                        let b = self.part_rect(Part::Link, s);
                        let (h, d) = (hot == Part::Link, down == Part::Link);
                        link(cx, b.inset(-cx.d(1), 0, 0, 0), "Learn more", font::X14, h, d);
                    }
                    El::List => {
                        for i in self.rows() {
                            // The text may be cut short but not wrapped.
                            let b = self.part_rect(Part::List(i), s).inter(&Rect::new(q.x, i32::MIN / 2, q.w, i32::MAX));
                            if b.b() <= v.y || b.y >= v.b() {
                                continue;
                            }
                            if self.tree && self.parent(i) {
                                let a = self.part_rect(Part::Arrow(i), s);
                                cx.tx.draw(cx.cv, a, if self.list[i].shut { "\u{E76C}" } else { "\u{E70D}" }, font::I8, ink(th, if hot == Part::Arrow(i) { 0 } else { 2 }), Al::C);
                            }
                            let c = &self.list[i];
                            checkbox(cx, K::Part(Part::List(i)), b, &c.label, c.on, hot == Part::List(i), down == Part::List(i), true);
                        }
                    }
                    El::Check => {
                        if let Some((t, on)) = &self.check {
                            checkbox(cx, K::Part(Part::Check), q, t, *on, hot == Part::Check, down == Part::Check, true);
                        }
                    }
                    El::Input(i) => {
                        let b = self.part_rect(Part::Input(i), s);
                        let (t, input) = &mut self.inputs[i];
                        cx.tx.draw_top(cx.cv, q, t, font::X14, th.text, Al::L);
                        input_box(cx, b, input.focus, hot == Part::Input(i));
                        input.paint(cx, b.inset(cx.d(11), 0, cx.d(11), 0), font::X14, "", th.dim);
                    }
                    El::Table => {
                        for (i, row) in self.table.iter().enumerate() {
                            let (mut x, y) = (q.x, q.y + i as i32 * cx.d(TROW));
                            for (k, t) in row.iter().enumerate() {
                                let c = Rect::new(x, y, self.cols[k] - cx.d(8), cx.d(TROW));
                                cx.tx.draw(cx.cv, c, t, font::X12, ink(th, if i == 0 || k == 0 { 2 } else { 0 }), Al::L);
                                x += self.cols[k];
                            }
                            if i == 0 {
                                cx.cv.fill(Rect::new(q.x, y + cx.d(TROW) - l, q.w, l), th.line);
                            }
                        }
                    }
                    El::Busy => {
                        // Two bars chase each other through a two second loop.
                        let t = (unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } % 2000) as f32 / 1000.0;
                        let ease = |a: f32, b: f32| {
                            let k = ((t - a) / (b - a)).clamp(0.0, 1.0);
                            k * k * (3.0 - 2.0 * k)
                        };
                        for (w, k) in [(0.4, ease(0.0, 1.5)), (0.6, ease(0.75, 2.0))] {
                            let w = q.w as f32 * w;
                            let b = Rect::new(q.x + ((q.w as f32 + w) * k - w) as i32, q.y, w as i32, q.h);
                            cx.cv.with_clip(q, |cv| cv.round(b, 1.5 * s, th.accent));
                        }
                    }
                }
            }
            if self.tall > v.h && v.h > 0 {
                let h = (v.h * v.h / self.tall).max(cx.d(30));
                let t = Rect::new(r.r() - cx.d(8), v.y + (v.h - h) * self.scroll / (self.tall - v.h), cx.d(2).max(2), h);
                cx.cv.round(t, s, th.scroll);
            }
            if FOCUS.with(|f| f.get()) && !matches!(self.focus, Part::None | Part::Primary | Part::Close | Part::Input(_)) {
                let b = self.part_rect(self.focus, s);
                focus_ring(cx, b);
            }
        });
        if let Some(p) = &self.primary {
            button(cx, K::Part(Part::Primary), self.b1, p, true, self.enabled(), hot == Part::Primary, down == Part::Primary, self.focus == Part::Primary);
        }
        if !self.close.is_empty() {
            button(cx, K::Part(Part::Close), self.b2, &self.close, false, true, hot == Part::Close, down == Part::Close, self.focus == Part::Close);
        }
    }
}

/// The orange disc with a cross, as in ErrorDialogIcon.ico.
fn error_icon(cx: &mut Cx, r: Rect) {
    let k = r.w as f32 / 32.0;
    for y in 0..r.h {
        let row = Rect::new(r.x, r.y + y, r.w, 1);
        let t = y as f32 / r.h as f32;
        let m = |a: f32, b: f32| (a + (b - a) * t) as u32;
        let c = Color::rgb(m(235.0, 218.0) << 16 | m(101.0, 63.0) << 8 | m(34.0, 5.0));
        cx.cv.with_clip(row, |cv| cv.circle(r.x as f32 + 16.0 * k, r.y as f32 + 16.0 * k, 16.0 * k, c));
        for x in 0..r.w {
            let (a, b) = (((x as f32 + 0.5) / k - 16.0).abs(), ((y as f32 + 0.5) / k - 16.0).abs());
            if a.max(b) < 6.0 {
                cx.cv.px(r.x + x, r.y + y, Color::rgb(0xffffff), (1.6 - (a - b).abs() * 0.707 * k).clamp(0.0, 1.0) * 0.95);
            }
        }
    }
}

/// A WinUI control's look for one state: fill, outline, the outline's emphasised edge.
struct Skin {
    fill: Color,
    line: Color,
    edge: Color,
    /// The edge is a highlight at the top, not a shadow at the bottom
    top: bool,
    /// Accent fills run under their outline, others stop inside it
    under: bool,
}
/// 0 normal, 1 pointer over, 2 pressed, 3 disabled
fn state(on: bool, hot: bool, down: bool) -> usize {
    if !on { 3 } else if hot && down { 2 } else { hot as usize }
}
/// Text on neutral controls; state 2 doubles as the secondary text colour.
pub fn ink(th: &Theme, st: usize) -> Color {
    Color(if th.dark { [0xffffffff, 0xffffffff, 0xc5ffffff, 0x5dffffff][st] } else { [0xe4000000, 0xe4000000, 0x9e000000, 0x5c000000][st] })
}
fn accent_ink(th: &Theme, st: usize) -> Color {
    Color(if th.dark { [0xff000000, 0xff000000, 0x80000000, 0x87ffffff][st] } else { [0xffffffff, 0xffffffff, 0xb3ffffff, 0xffffffff][st] })
}
fn neutral(th: &Theme, st: usize) -> Skin {
    let (fill, line, edge) = if th.dark {
        ([0x0fffffff, 0x15ffffff, 0x08ffffff, 0x0bffffff][st], 0x12ffffff, 0x18ffffff)
    } else {
        ([0xb3ffffff, 0x80f9f9f9, 0x4df9f9f9, 0x4df9f9f9][st], 0x0f000000, 0x29000000)
    };
    Skin { fill: Color(fill), line: Color(line), edge: Color(if st < 2 { edge } else { line }), top: th.dark, under: false }
}
fn accent(th: &Theme, st: usize) -> Skin {
    let off = Color(if th.dark { 0x28ffffff } else { 0x37000000 });
    let fill = [th.accent, th.accent.alpha(0.9), th.accent.alpha(0.8), off][st];
    let (line, edge) = if st > 1 { (Color::CLEAR, Color::CLEAR) } else { (Color(0x14ffffff), Color(if th.dark { 0x23000000 } else { 0x66000000 })) };
    Skin { fill, line, edge, top: false, under: true }
}
fn skin(cx: &mut Cx, r: Rect, k: &Skin) {
    let (l, rad) = (cx.d(1).max(1), 4.0 * cx.s);
    if k.under { cx.cv.round(r, rad, k.fill) } else { cx.cv.round(r.inset(l, l, l, l), rad - l as f32, k.fill) }
    let e = if k.top { Rect::new(r.x, r.y, r.w, l) } else { Rect::new(r.x, r.b() - l, r.w, l) };
    let rest = if k.top { r.inset(0, l, 0, 0) } else { r.inset(0, 0, 0, l) };
    cx.cv.with_clip(rest, |cv| cv.round_stroke(r, rad, l as f32, k.line));
    cx.cv.with_clip(e, |cv| cv.round_stroke(r, rad, l as f32, k.edge));
}
fn focus_ring(cx: &mut Cx, r: Rect) {
    let (o, i) = (cx.d(3), cx.d(1));
    let (a, b) = if cx.th.dark { (0xffffffff, 0xb3000000) } else { (0xe4000000, 0xffffffff) };
    cx.cv.round_stroke(r.inset(-i, -i, -i, -i), 5.0 * cx.s, cx.s, Color(b));
    cx.cv.round_stroke(r.inset(-o, -o, -o, -o), 7.0 * cx.s, 2.0 * cx.s, Color(a));
}
pub fn button(cx: &mut Cx, id: K, r: Rect, label: &str, primary: bool, on: bool, hot: bool, down: bool, focus: bool) {
    let (th, st) = (cx.th, state(on, hot, down));
    let (mut k, c) = if primary { (accent(th, st), accent_ink(th, st)) } else { (neutral(th, st), ink(th, st)) };
    k.fill = anim::fill(id, k.fill, r);
    skin(cx, r, &k);
    // Layout rounding puts centred text on a whole pixel.
    let x = (r.w - cx.tx.width(label, font::X14).ceil() as i32 + 1) / 2;
    cx.tx.draw_top(cx.cv, Rect::new(r.x + x, r.y + (r.h - cx.d(20)) / 2, r.w - x, r.h), label, font::X14, c, Al::L);
    if focus && FOCUS.with(|f| f.get()) {
        focus_ring(cx, r);
    }
}
pub fn combo(cx: &mut Cx, r: Rect, label: &str, hot: bool, down: bool, dip: f32) {
    let (th, st) = (cx.th, state(true, hot, down));
    skin(cx, r, &neutral(th, st));
    cx.tx.draw_top(cx.cv, Rect::new(r.x + cx.d(12), r.y + cx.d(6), r.w, cx.d(20)), label, font::X14, ink(th, st), Al::L);
    let q = Rect::new(r.r() - cx.d(26), r.y, cx.d(12), r.h);
    if dip == 0.0 {
        return cx.tx.draw(cx.cv, q, "\u{E70D}", font::I10, ink(th, 2), Al::C);
    }
    let l = cx.layer(q, |cx| cx.tx.draw(cx.cv, q, "\u{E70D}", font::I10, ink(th, 2), Al::C));
    cx.cv.put(&l, Put { dy: dip * cx.s, fine: true, ..Put::default() });
}
/// The thin bar of a job whose length is known, `at` of the way along.
pub fn progress(cx: &mut Cx, r: Rect, at: f32) {
    let (x, y, w) = (r.x as f32, r.y as f32 + r.h as f32 / 2.0, r.w as f32);
    let (thin, thick) = (cx.s.round().max(1.0), (3.0 * cx.s).round());
    cx.cv.roundf(x, (y - thin / 2.0).floor(), w, thin, thin / 2.0, Color(if cx.th.dark { 0x8bffffff } else { 0x72000000 }));
    if at > 0.0 {
        cx.cv.roundf(x, (y - thick / 2.0).floor(), (w * at).max(thick), thick, thick / 2.0, cx.th.accent);
    }
}
/// The square button that opens and closes an expander.
pub fn chevron(cx: &mut Cx, id: K, r: Rect, open: bool, hot: bool, down: bool) {
    let (th, st) = (cx.th, state(true, hot, down));
    let c = anim::fill(id, if hot { neutral(th, st).fill } else { Color::CLEAR }, r);
    cx.cv.round(r, 4.0 * cx.s, c);
    cx.tx.draw(cx.cv, r, if open { "\u{E70E}" } else { "\u{E70D}" }, Font { px: 14.0, ..font::I12 }, ink(th, st), Al::C);
}
pub fn link(cx: &mut Cx, r: Rect, label: &str, f: Font, hot: bool, down: bool) {
    let th = cx.th;
    let c = [th.link, th.link_hover, th.accent][state(true, hot, down)];
    if hot {
        let k = if th.dark { if down { 0x0affffff } else { 0x0fffffff } } else if down { 0x06000000 } else { 0x09000000 };
        cx.cv.round(r, 4.0 * cx.s, Color(k));
    }
    let h = cx.tx.metrics(f).1.ceil() as i32;
    cx.tx.draw_top(cx.cv, Rect::new(r.x + cx.d(2), r.y + (r.h - h) / 2, r.w, h), label, f, c, Al::L);
}
/// Popup surface of the command bar's menus.
pub fn flyout(cx: &mut Cx, r: Rect) {
    shadow(cx, r, 8.0 * cx.s, 4);
    panel(cx, r);
}
/// The shadow of a combo box list, `o` of it. Size and strength as measured in WinUI 3.
pub fn drop_shadow(cx: &mut Cx, r: Rect, o: f32) {
    let (g, dy) = (cx.d(18), cx.d(8));
    let q = r.inset(-g, -g, -g, -g);
    let q = Rect { y: q.y + dy, ..q };
    if o <= 0.0 || !cx.cv.visible(q) {
        return;
    }
    let c = Color::rgb(0).alpha(if cx.th.dark { 0.226 } else { 0.122 } * o);
    // A blurred edge is the logistic curve to within a level of grey.
    let side = |d: f32| 1.0 / (1.0 + (-d * 1.7 / (5.0 * cx.s)).exp());
    let along = |n: i32| (0..n).map(|i| side((i - g) as f32 + 0.5) * side((n - g - i) as f32 - 0.5)).collect::<Vec<_>>();
    let (h, v, m) = (along(q.w), along(q.h), cx.d(8));
    let inner = r.inset(m, m, m, m);
    for (y, b) in (q.y..).zip(&v) {
        for (x, a) in (q.x..).zip(&h) {
            if !inner.has(x, y) {
                cx.cv.px(x, y, c, a * b);
            }
        }
    }
}
pub fn panel(cx: &mut Cx, r: Rect) {
    let rad = 8.0 * cx.s;
    cx.cv.round(r, rad, cx.th.flyout);
    cx.cv.round_stroke(r, rad, cx.s, Color(if cx.th.dark { 0x33000000 } else { 0x0f000000 }));
}
/// The body of a tooltip.
pub fn bubble(cx: &mut Cx, r: Rect) {
    let rad = 4.0 * cx.s;
    shadow(cx, r, rad, 2);
    cx.cv.round(r, rad, Color::rgb(if cx.th.dark { 0x2b2b2b } else { 0xf2f2f2 }));
    cx.cv.round_stroke(r, rad, cx.s, Color(if cx.th.dark { 0x33000000 } else { 0x0f000000 }));
}
fn shadow(cx: &mut Cx, r: Rect, rad: f32, n: i32) {
    for i in 0..n {
        let g = cx.d(3 * (n - i));
        cx.cv.round(Rect::new(r.x - g, r.y - g + cx.d(n), r.w + 2 * g, r.h + 2 * g), rad + g as f32, Color::rgb(0).alpha(if cx.th.dark { 0.045 } else { 0.025 }));
    }
}
pub fn checkbox(cx: &mut Cx, id: K, r: Rect, label: &str, on: bool, hot: bool, down: bool, enabled: bool) {
    let (th, st) = (cx.th, state(enabled, hot, down));
    let n = cx.d(20);
    let b = Rect::new(r.x, r.y + (r.h - n) / 2, n, n);
    let rad = 4.0 * cx.s;
    let drawn = anim::check(id, on, b);
    if on {
        cx.cv.round(b, rad, accent(th, st).fill);
        // A new check mark is drawn from left to right: the short stroke is a third of its way.
        let x = if drawn < 0.3325 { drawn / 0.3325 * 0.333 } else { 0.333 + (drawn - 0.3325) / 0.6675 * 0.667 };
        let part = if drawn < 1.0 { Rect { w: cx.d(3) + (x * 14.0 * cx.s).round() as i32, ..b } } else { b };
        // The animated check mark is a little bolder than its font glyph.
        for a in [1.0, 0.7] {
            let tx = &mut *cx.tx;
            cx.cv.with_clip(part, |cv| tx.draw(cv, b, "\u{E73E}", font::I12, accent_ink(th, st).alpha(a), Al::C));
        }
    } else {
        let (f, l) = if th.dark {
            ([0x19000000, 0x0bffffff, 0x12ffffff, 0][st], [0x8bffffff, 0x8bffffff, 0x28ffffff, 0x28ffffff][st])
        } else {
            ([0x06000000, 0x0f000000, 0x18000000, 0][st], [0x72000000, 0x72000000, 0x37000000, 0x37000000][st])
        };
        cx.cv.round(b, rad, Color(f));
        cx.cv.round_stroke(b, rad, cx.s, Color(l));
    }
    cx.tx.draw_top(cx.cv, Rect::new(b.r() + cx.d(8), b.y - cx.d(1), r.w - n - cx.d(8), cx.d(20)), label, font::X14, ink(th, if enabled { 0 } else { 3 }), Al::L);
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
