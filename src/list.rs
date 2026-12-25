//! The virtual list used by every table page.
use crate::gfx::*;
use crate::settings::Settings;
use crate::theme::Theme;
use std::borrow::Cow;

pub struct Cx<'a> {
    pub cv: &'a mut Canvas,
    pub tx: &'a mut Text,
    pub th: &'a Theme,
    pub s: f32,
    pub icons: &'a [crate::sys::icons::Pix],
    pub ipx: i32,
}
impl Cx<'_> {
    pub fn d(&self, v: i32) -> i32 {
        (v as f32 * self.s).round() as i32
    }
    pub fn icon(&mut self, id: u32, x: i32, y: i32, o: f32) {
        if let Some(p) = self.icons.get(id as usize) {
            self.cv.image(x, y, self.ipx, self.ipx, p, o);
        }
    }
}

pub struct ColDef {
    pub id: u16,
    pub title: &'static str,
    pub w: i32,
    pub right: bool,
    pub on: bool,
    pub tip: &'static str,
}
pub const fn col(id: u16, title: &'static str, w: i32, right: bool, on: bool, tip: &'static str) -> ColDef {
    ColDef { id, title, w, right, on, tip }
}
#[derive(Clone, Copy, PartialEq)]
pub struct Col {
    pub id: u16,
    pub w: i32,
    pub on: bool,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Group,
    Item,
    Child,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Row {
    pub key: u64,
    pub kind: Kind,
    pub expand: Option<bool>,
    pub idx: u32,
    pub sub: u32,
}
#[derive(Default, Clone)]
pub struct Cell {
    pub text: Cow<'static, str>,
    pub heat: u8,
    pub icon: Option<u32>,
    pub glyph: Option<(char, Color)>,
    pub dim: bool,
}
impl<T: Into<Cow<'static, str>>> From<T> for Cell {
    fn from(t: T) -> Cell {
        Cell { text: t.into(), ..Default::default() }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    None,
    Header(u16),
    Edge(u16),
    Row(usize, u16),
    Expander(usize),
    VBar,
    HBar,
    Empty,
}

pub struct List {
    pub name: &'static str,
    pub defs: &'static [ColDef],
    pub cols: Vec<Col>,
    pub sort: u16,
    pub desc: bool,
    /// Processes-style rows with heat cells and totals in the header.
    pub big: bool,
    pub rows: Vec<Row>,
    ys: Vec<i32>,
    pub scroll: i32,
    pub hscroll: i32,
    pub sel: Vec<u64>,
    pub focus: Option<u64>,
    pub anchor: Option<u64>,
    pub hover: Option<usize>,
    pub hover_col: Option<u16>,
    pub hover_bar: bool,
    pub rect: Rect,
    s: f32,
    pub drag_col: Option<(u16, i32)>,
}

const BAR: i32 = 17;

impl List {
    pub fn new(name: &'static str, defs: &'static [ColDef], big: bool, sort: u16, desc: bool, st: &Settings) -> List {
        let mut l = List {
            name,
            defs,
            cols: defs.iter().map(|d| Col { id: d.id, w: d.w, on: d.on }).collect(),
            sort,
            desc,
            big,
            rows: Vec::new(),
            ys: vec![0],
            scroll: 0,
            hscroll: 0,
            sel: Vec::new(),
            focus: None,
            anchor: None,
            hover: None,
            hover_col: None,
            hover_bar: false,
            rect: Rect::default(),
            s: 1.0,
            drag_col: None,
        };
        if let Some(v) = st.get_cols(name) {
            l.restore(v);
        }
        l
    }
    pub fn serialize(&self) -> String {
        let mut s = format!("{},{}", self.sort, self.desc as u8);
        for c in &self.cols {
            s += &format!(";{},{},{}", c.id, c.w, c.on as u8);
        }
        s
    }
    fn restore(&mut self, v: &str) {
        let mut it = v.split(';').map(|p| p.split(',').filter_map(|x| x.parse::<i32>().ok()).collect::<Vec<_>>());
        let Some(h) = it.next().filter(|h| h.len() == 2) else { return };
        let mut out: Vec<Col> = Vec::new();
        for p in it {
            if let [id, w, on] = p[..] {
                if self.defs.iter().any(|d| d.id as i32 == id) && !out.iter().any(|c| c.id as i32 == id) {
                    out.push(Col { id: id as u16, w: w.clamp(20, 2000), on: on != 0 });
                }
            }
        }
        for c in &self.cols {
            if !out.iter().any(|o| o.id == c.id) {
                out.push(*c);
            }
        }
        if out.iter().any(|c| c.on) {
            self.cols = out;
            self.sort = h[0] as u16;
            self.desc = h[1] != 0;
        }
    }
    pub fn def(&self, id: u16) -> &'static ColDef {
        self.defs.iter().find(|d| d.id == id).unwrap_or(&self.defs[0])
    }
    fn d(&self, v: i32) -> i32 {
        (v as f32 * self.s).round() as i32
    }
    pub fn header_h(&self) -> i32 {
        self.d(if self.big { 49 } else { 25 })
    }
    fn row_h(&self, k: Kind) -> i32 {
        self.d(match k {
            Kind::Group => 38,
            _ if self.big => 28,
            _ => 22,
        })
    }
    /// Recompute row offsets after `rows` changed.
    pub fn relayout(&mut self) {
        self.ys.clear();
        let mut y = 0;
        self.ys.push(0);
        for i in 0..self.rows.len() {
            y += self.row_h(self.rows[i].kind);
            self.ys.push(y);
        }
        self.clamp();
    }
    pub fn place(&mut self, r: Rect, s: f32) {
        let re = self.s != s;
        self.rect = r;
        self.s = s;
        if re {
            self.relayout();
        }
        self.clamp();
    }
    fn total_w(&self) -> i32 {
        self.cols.iter().filter(|c| c.on).map(|c| self.d(c.w)).sum()
    }
    fn hbar(&self) -> bool {
        self.total_w() > self.rect.w - self.d(BAR)
    }
    pub fn body(&self) -> Rect {
        let h = self.header_h();
        let b = if self.hbar() { self.d(BAR) } else { 0 };
        Rect::new(self.rect.x, self.rect.y + h, self.rect.w, (self.rect.h - h - b).max(0))
    }
    pub fn clamp(&mut self) {
        let vis = self.body().h;
        self.scroll = self.scroll.min(self.ys.last().copied().unwrap_or(0) - vis).max(0);
        self.hscroll = self.hscroll.min(self.total_w() - (self.rect.w - self.d(BAR))).max(0);
    }
    fn first(&self) -> usize {
        self.ys.partition_point(|&y| y <= self.scroll).saturating_sub(1)
    }
    pub fn row_rect(&self, i: usize) -> Rect {
        let b = self.body();
        Rect::new(b.x, b.y + self.ys[i] - self.scroll, b.w - self.d(BAR), self.ys[i + 1] - self.ys[i])
    }
    pub fn col_rects(&self) -> Vec<(u16, i32, i32)> {
        let mut x = self.rect.x - self.hscroll;
        self.cols
            .iter()
            .filter(|c| c.on)
            .map(|c| {
                let w = self.d(c.w);
                x += w;
                (c.id, x - w, w)
            })
            .collect()
    }
    pub fn row_of(&self, key: u64) -> Option<usize> {
        self.rows.iter().position(|r| r.key == key)
    }
    pub fn reveal(&mut self, i: usize) {
        if i + 1 >= self.ys.len() {
            return;
        }
        let vis = self.body().h;
        if self.ys[i] < self.scroll {
            self.scroll = self.ys[i];
        } else if self.ys[i + 1] > self.scroll + vis {
            self.scroll = self.ys[i + 1] - vis;
        }
        self.clamp();
    }

    pub fn hit(&self, x: i32, y: i32) -> Hit {
        if !self.rect.has(x, y) {
            return Hit::None;
        }
        let bar = self.d(BAR);
        let b = self.body();
        if x >= self.rect.r() - bar && y >= b.y {
            return if y < b.b() { Hit::VBar } else { Hit::Empty };
        }
        if y >= b.b() {
            return Hit::HBar;
        }
        let cols = self.col_rects();
        if y < b.y {
            let g = self.d(4);
            for (id, cx, w) in cols.iter().rev() {
                if (x - (cx + w)).abs() <= g {
                    return Hit::Edge(*id);
                }
            }
            return cols.iter().find(|c| x >= c.1 && x < c.1 + c.2).map_or(Hit::Empty, |c| Hit::Header(c.0));
        }
        let ly = y - b.y + self.scroll;
        let i = self.ys.partition_point(|&v| v <= ly).saturating_sub(1);
        if i >= self.rows.len() {
            return Hit::Empty;
        }
        if self.rows[i].expand.is_some() {
            if let Some(c) = cols.iter().find(|c| c.0 == self.defs[0].id) {
                if x >= c.1 + self.d(12) && x < c.1 + self.d(33) {
                    return Hit::Expander(i);
                }
            }
        }
        Hit::Row(i, cols.iter().find(|c| x >= c.1 && x < c.1 + c.2).map_or(u16::MAX, |c| c.0))
    }

    fn thumb(&self) -> Option<Rect> {
        let b = self.body();
        let tot = *self.ys.last()?;
        if tot <= b.h || b.h <= 0 {
            return None;
        }
        let m = self.d(4);
        let track = b.h - 2 * m;
        let h = ((b.h as i64 * track as i64 / tot as i64) as i32).max(self.d(30));
        let y = b.y + m + ((track - h) as i64 * self.scroll as i64 / (tot - b.h).max(1) as i64) as i32;
        Some(Rect::new(self.rect.r() - self.d(BAR), y, self.d(BAR), h))
    }
    fn hthumb(&self) -> Option<Rect> {
        if !self.hbar() {
            return None;
        }
        let vis = self.rect.w - self.d(BAR);
        let tot = self.total_w();
        let m = self.d(4);
        let track = vis - 2 * m;
        let w = ((vis as i64 * track as i64 / tot as i64) as i32).max(self.d(30));
        let x = self.rect.x + m + ((track - w) as i64 * self.hscroll as i64 / (tot - vis).max(1) as i64) as i32;
        Some(Rect::new(x, self.rect.b() - self.d(BAR), w, self.d(BAR)))
    }
    /// Begin a scrollbar drag. Returns the grab offset, or pages when outside the thumb.
    pub fn grab(&mut self, x: i32, y: i32, horiz: bool) -> Option<i32> {
        if horiz {
            let t = self.hthumb()?;
            if x >= t.x && x < t.r() {
                return Some(x - t.x);
            }
            self.hscroll += if x < t.x { -self.rect.w } else { self.rect.w } * 3 / 4;
        } else {
            let t = self.thumb()?;
            if y >= t.y && y < t.b() {
                return Some(y - t.y);
            }
            let h = self.body().h;
            self.scroll += if y < t.y { -h } else { h };
        }
        self.clamp();
        None
    }
    pub fn drag_to(&mut self, x: i32, y: i32, off: i32, horiz: bool) {
        let m = self.d(4);
        if horiz {
            let Some(t) = self.hthumb() else { return };
            let vis = self.rect.w - self.d(BAR);
            let span = vis - 2 * m - t.w;
            self.hscroll = ((x - off - self.rect.x - m) as i64 * (self.total_w() - vis) as i64 / span.max(1) as i64) as i32;
        } else {
            let Some(t) = self.thumb() else { return };
            let b = self.body();
            let span = b.h - 2 * m - t.h;
            self.scroll = ((y - off - b.y - m) as i64 * (self.ys.last().unwrap() - b.h) as i64 / span.max(1) as i64) as i32;
        }
        self.clamp();
    }
    pub fn resize(&mut self, id: u16, dx: i32) {
        let s = self.s;
        if let Some(c) = self.cols.iter_mut().find(|c| c.id == id) {
            c.w = (c.w + (dx as f32 / s).round() as i32).clamp(24, 1600);
        }
        self.clamp();
    }
    /// Move column `id` in front of whichever column is under `x`.
    pub fn move_col(&mut self, id: u16, x: i32) {
        let r = self.col_rects();
        let to = r.iter().find(|c| x < c.1 + c.2 / 2).map(|c| c.0);
        if to == Some(id) || to == Some(self.defs[0].id) {
            return;
        }
        let Some(i) = self.cols.iter().position(|c| c.id == id) else { return };
        let c = self.cols.remove(i);
        let at = to.and_then(|t| self.cols.iter().position(|c| c.id == t)).unwrap_or(self.cols.len());
        self.cols.insert(at, c);
    }

    pub fn select(&mut self, i: usize, ctrl: bool, shift: bool) {
        let Some(r) = self.rows.get(i).copied() else { return };
        if r.kind == Kind::Group {
            return;
        }
        if shift && self.anchor.is_some() {
            let a = self.anchor.and_then(|k| self.row_of(k)).unwrap_or(i);
            let (lo, hi) = (a.min(i), a.max(i));
            self.sel = self.rows[lo..=hi].iter().filter(|r| r.kind != Kind::Group).map(|r| r.key).collect();
        } else if ctrl {
            match self.sel.iter().position(|k| *k == r.key) {
                Some(p) => {
                    self.sel.remove(p);
                }
                None => self.sel.push(r.key),
            }
            self.anchor = Some(r.key);
        } else {
            self.sel = vec![r.key];
            self.anchor = Some(r.key);
        }
        self.focus = Some(r.key);
        self.reveal(i);
    }
    /// Keyboard movement by `delta` selectable rows.
    pub fn step(&mut self, delta: i32, shift: bool, multi: bool) {
        if self.rows.is_empty() {
            return;
        }
        let n = self.rows.len() as i32;
        let cur = self.focus.and_then(|k| self.row_of(k)).map(|i| i as i32);
        let mut i = match cur {
            Some(c) => (c + delta).clamp(0, n - 1),
            None => if delta >= 0 { 0 } else { n - 1 },
        };
        let dir = if delta >= 0 { 1 } else { -1 };
        while (0..n).contains(&i) && self.rows[i as usize].kind == Kind::Group {
            i += dir;
        }
        if i < 0 {
            self.scroll = 0;
            return;
        }
        if i < n {
            self.select(i as usize, false, shift && multi);
        }
    }
    pub fn page_rows(&self) -> i32 {
        (self.body().h / self.row_h(Kind::Item)).max(1) - 1
    }

    pub fn paint(&mut self, cx: &mut Cx, totals: &mut dyn FnMut(u16) -> (String, u8), cell: &mut dyn FnMut(&Row, u16) -> Cell) {
        let th = cx.th;
        cx.cv.fill(self.rect, th.bg);
        let cols = self.col_rects();
        let b = self.body();
        let hh = self.header_h();
        let bar = self.d(BAR);
        let area = Rect::new(self.rect.x, self.rect.y, self.rect.w - bar, self.rect.h);
        // ---- rows ----
        let clip = Rect::new(b.x, b.y, b.w - bar, b.h);
        let first = self.first();
        let line = cx.d(1).max(1);
        cx.cv.with_clip(clip, |cv| {
            let mut cx = Cx { cv, tx: cx.tx, th, s: cx.s, icons: cx.icons, ipx: cx.ipx };
            let cx = &mut cx;
            for i in first..self.rows.len() {
                let r = self.row_rect(i);
                if r.y >= b.b() {
                    break;
                }
                if !cx.cv.visible(r) {
                    continue;
                }
                let row = self.rows[i];
                let hov = self.hover == Some(i);
                let sel = self.sel.contains(&row.key);
                if row.kind == Kind::Group {
                    let c = cell(&row, self.defs[0].id);
                    cx.tx.draw(cx.cv, r.inset(self.d(17) - self.hscroll, self.d(4), 0, 0), &c.text, font::UI16, th.text, Al::L);
                    if let Some(r) = Some(r) {
                        // Column rules continue through group headers on the big list.
                        for (id, x, w) in &cols {
                            let t = cell(&row, *id);
                            if t.heat > 0 {
                                cx.cv.fill(Rect::new(*x, r.y, *w, r.h), th.heat[(t.heat - 1).min(1) as usize]);
                                cx.cv.fill(Rect::new(x + w - line, r.y, line, r.h), th.heat_line[(t.heat - 1).min(1) as usize]);
                            } else {
                                cx.cv.fill(Rect::new(x + w - line, r.y, line, r.h), th.rule);
                            }
                        }
                    }
                    continue;
                }
                let bg = match (sel, hov) {
                    (true, true) => th.sel_hover,
                    (true, false) => th.sel,
                    (false, true) => th.hover,
                    _ => th.bg,
                };
                if sel || hov {
                    cx.cv.fill(r, bg);
                }
                for (ci, &(id, x, w)) in cols.iter().enumerate() {
                    let cr = Rect::new(x, r.y, w, r.h);
                    if !cx.cv.visible(cr) {
                        continue;
                    }
                    let c = cell(&row, id);
                    if c.heat > 0 {
                        let k = (c.heat - 1).min(1) as usize;
                        cx.cv.fill(cr, if sel || hov { th.heat_hover[k] } else { th.heat[k] });
                        cx.cv.fill(Rect::new(x + w - line, r.y, line, r.h), if sel || hov { th.heat_line_hover[k] } else { th.heat_line[k] });
                    } else if self.big {
                        cx.cv.fill(Rect::new(x + w - line, r.y, line, r.h), th.rule);
                    }
                    let def = self.def(id);
                    let col = if c.dim { th.label } else { th.cell };
                    let mut l = x + if self.big { self.d(6) } else { self.d(5) };
                    if id == self.defs[0].id {
                        let ind = if row.kind == Kind::Child { self.d(16) } else { 0 };
                        if self.big {
                            if let Some(e) = row.expand {
                                let gr = Rect::new(x + self.d(12), r.y, self.d(20), r.h);
                                // DirectUI strokes this chevron heavier than the font does.
                                for _ in 0..2 {
                                    cx.tx.draw(cx.cv, gr, if e { "\u{E70D}" } else { "\u{E76C}" }, font::I12, th.chev, Al::C);
                                }
                            }
                            l = x + ind + self.d(37);
                        }
                        if let Some(ic) = c.icon {
                            if l + cx.ipx <= x + w {
                                cx.icon(ic, l, r.y + (r.h - cx.ipx) / 2, 1.0);
                            }
                            l += cx.ipx + if self.big { self.d(6) } else { self.d(4) };
                        }
                    } else if ci == 0 && !self.big {
                        l += self.d(2);
                    }
                    let mut rr = x + w - self.d(7);
                    if let Some((g, gc)) = c.glyph {
                        let gr = Rect::new(rr - self.d(24), r.y, self.d(24), r.h);
                        cx.tx.draw(cx.cv, gr, g.encode_utf8(&mut [0; 4]), font::I16, gc, Al::C);
                        rr -= self.d(26);
                    }
                    if !c.text.is_empty() {
                        cx.tx.draw(cx.cv, Rect::new(l, r.y, rr - l, r.h), &c.text, font::UI, col, if def.right { Al::R } else { Al::L });
                    }
                }
                if self.focus == Some(row.key) && FOCUS.with(|f| f.get()) {
                    cx.cv.round_stroke(r.inset(line, line, line, line), cx.s * 3.0, cx.s * 2.0, th.text);
                }
            }
            if self.big {
                for &(_, x, w) in &cols {
                    let top = b.y;
                    let e = (b.y + self.ys.last().unwrap() - self.scroll).min(b.b());
                    let _ = (x, w, top, e);
                }
            }
        });
        // ---- header ----
        let hr = Rect::new(area.x, area.y, self.rect.w, hh);
        if cx.cv.visible(hr) {
            cx.cv.with_clip(hr, |cv| {
                let mut cx = Cx { cv, tx: cx.tx, th, s: cx.s, icons: cx.icons, ipx: cx.ipx };
                let cx = &mut cx;
                for &(id, x, w) in &cols {
                    let r = Rect::new(x, hr.y, w, hh);
                    if !cx.cv.visible(r) {
                        continue;
                    }
                    let (tot, heat) = if self.big { totals(id) } else { (String::new(), 0) };
                    let hov = self.hover_col == Some(id) || self.drag_col.is_some_and(|c| c.0 == id);
                    if heat > 0 {
                        cx.cv.fill(r, if hov { th.heat_hover[(heat - 1) as usize] } else { th.heat[(heat - 1) as usize] });
                    } else if hov {
                        cx.cv.fill(r, th.hover);
                    }
                    let def = self.def(id);
                    if self.sort == id {
                        let g = if self.desc { "\u{E70D}" } else { "\u{E70E}" };
                        let y = if self.big { self.d(4) } else { self.d(-1) };
                        cx.tx.draw(cx.cv, Rect::new(r.x, r.y + y, r.w, self.d(9)), g, font::I8, th.label, Al::C);
                    }
                    let (p, q) = (if id == self.defs[0].id && self.big { self.d(16) } else if self.big { self.d(6) } else { self.d(7) }, self.d(7));
                    if self.big {
                        if !tot.is_empty() {
                            cx.tx.draw(cx.cv, Rect::new(r.x + p, r.y + self.d(5), r.w - p - q, self.d(22)), &tot, font::UI16, th.text, Al::R);
                        }
                        let t = Rect::new(r.x + p, r.y + self.d(28), r.w - p - q, self.d(18));
                        cx.tx.draw(cx.cv, t, def.title, font::UI, th.dim, if def.right { Al::R } else { Al::L });
                    } else {
                        let t = Rect::new(r.x + p, r.y, r.w - p - q, r.h);
                        cx.tx.draw(cx.cv, t, def.title, font::UI, th.dim, if def.right { Al::R } else { Al::L });
                    }
                    cx.cv.fill(Rect::new(x + w - line, r.y, line, r.h), if heat > 0 { th.heat_line[(heat - 1) as usize] } else { th.line });
                }
                cx.cv.fill(Rect::new(hr.x, hr.b() - line, hr.w, line), th.line);
            });
        }
        // ---- scrollbars ----
        let track = Rect::new(self.rect.r() - bar, b.y, bar, self.rect.b() - b.y);
        if cx.cv.visible(track) {
            cx.cv.fill(track, th.scroll_track);
            if let Some(t) = self.thumb() {
                bar_thumb(cx, t, false, self.hover_bar);
            }
        }
        if let Some(t) = self.hthumb() {
            cx.cv.fill(Rect::new(self.rect.x, self.rect.b() - bar, self.rect.w, bar), th.scroll_track);
            bar_thumb(cx, t, true, self.hover_bar);
        }
    }
}

thread_local! {
    /// Keyboard focus visuals only appear after keyboard navigation.
    pub static FOCUS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn bar_thumb(cx: &mut Cx, t: Rect, horiz: bool, wide: bool) {
    let w = if wide { cx.d(6) } else { cx.d(2).max(2) };
    let r = if horiz { Rect::new(t.x, t.y + (t.h - w) / 2, t.w, w) } else { Rect::new(t.x + (t.w - w) / 2, t.y, w, t.h) };
    cx.cv.round(r, w as f32 / 2.0, cx.th.scroll);
}
