//! The virtual list used by every table page.
use crate::anim;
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
    /// Paints aside. The layer holds whatever `f` draws inside `r`.
    pub fn layer(&mut self, r: Rect, f: impl FnOnce(&mut Cx)) -> Layer {
        let r = r.inter(&Rect::new(0, 0, i32::MAX / 2, i32::MAX / 2));
        let w = if r.empty() { 0 } else { r.r() };
        let mut px = vec![0u32; (w * r.h.max(0)) as usize];
        let mut cv = Canvas { buf: px.as_mut_ptr(), w, h: r.h, oy: r.y, clip: r };
        if w > 0 {
            f(&mut Cx { cv: &mut cv, tx: self.tx, th: self.th, s: self.s, icons: self.icons, ipx: self.ipx });
        }
        Layer { r, w, px }
    }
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
    /// Narrowest width a drag can reach.
    pub min: i32,
    /// First click sorts descending.
    pub desc: bool,
    /// Expanded children follow this column's order too.
    pub kids: bool,
}
pub const fn col(id: u16, title: &'static str, w: i32, right: bool, on: bool, tip: &'static str) -> ColDef {
    ColDef { id, title, w, right, on, tip, min: 8, desc: false, kids: false }
}
impl ColDef {
    pub const fn desc(mut self) -> ColDef {
        self.desc = true;
        self
    }
    pub const fn min(mut self, w: i32) -> ColDef {
        self.min = w;
        self
    }
    pub const fn kids(mut self) -> ColDef {
        self.kids = true;
        self
    }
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
/// What a column sorts by. Empty text comes first.
#[derive(PartialEq, Debug)]
pub enum V {
    N(f64),
    S(Vec<u8>),
}
impl V {
    pub fn cmp(&self, o: &V) -> std::cmp::Ordering {
        match (self, o) {
            (V::N(a), V::N(b)) => a.total_cmp(b),
            (V::S(a), V::S(b)) => a.cmp(b),
            _ => std::cmp::Ordering::Equal,
        }
    }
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
    /// A DirectUI table. The others, Details and Services, are common-control list views.
    pub big: bool,
    /// Resource columns show their totals in the header.
    tall: bool,
    pub rows: Vec<Row>,
    /// Where every row last stood, filtered-out ones included.
    order: std::collections::HashMap<u64, u32>,
    ys: Vec<i32>,
    pub scroll: i32,
    pub hscroll: i32,
    pub sel: Vec<u64>,
    pub focus: Option<u64>,
    pub anchor: Option<u64>,
    pub hover: Option<usize>,
    /// The border around the focused row, or the open group it heads, is showing.
    pub ring: bool,
    /// Goes around one cell of that row instead, once the arrow keys went into it.
    pub cell: Option<u16>,
    /// The row whose arrow the mouse is over.
    pub hot: Option<usize>,
    pub hover_col: Option<u16>,
    pub hover_bar: bool,
    /// Column header holding the keyboard focus, instead of a row.
    pub head: Option<u16>,
    /// The table has the input focus. List views grey out their selection without it.
    pub lit: bool,
    pub rect: Rect,
    s: f32,
    pub drag_col: Option<(u16, i32)>,
}

const BAR: i32 = 17;

/// Colours of a list view in the Explorer theme, read back from a control painted
/// by the system. They do not follow the accent colour.
struct Nat {
    /// The two pixels of a column rule: plain, hovered, selected, selected without focus.
    rules: [[u32; 2]; 4],
    /// Fill and border: hovered, selected, selected without focus.
    rows: [[u32; 2]; 3],
    head: u32,
    head_hot: u32,
}
static DARK: Nat = Nat {
    rules: [[0x3b3b3b, 0x17202a], [0x35434f, 0x152b40], [0x2f4b62, 0x123655], [0x323232, 0x141b24]],
    rows: [[0x162430, 0x162430], [0x143047, 0x0078d4], [0x151515, 0x0f0f0f]],
    head: 0x636363,
    head_hot: 0x434343,
};
static LIGHT: Nat = Nat {
    rules: [[0xffffff, 0xebf4fe], [0xe5f3ff, 0xd3e9fe], [0xcce8ff, 0xbcdffe], [0xd9d9d9, 0xc8d0d8]],
    rows: [[0xe5f3ff, 0xe5f3ff], [0xcce8ff, 0x0078d4], [0xd9d9d9, 0x949494]],
    head: 0xe5e5e5,
    head_hot: 0xd9ebf9,
};
impl Nat {
    /// The rule of the column ending at `x`.
    fn rule(&self, cx: &mut Cx, x: i32, y: i32, h: i32, state: usize) {
        let l = cx.d(1).max(1);
        for (k, c) in self.rules[state].iter().enumerate() {
            cx.cv.fill(Rect::new(x - l * (2 - k as i32), y, l, h), Color::rgb(*c));
        }
    }
    fn row(&self, cx: &mut Cx, r: Rect, cols: &[(u16, i32, i32)], sel: bool, hot: bool, lit: bool, foc: bool) {
        let l = cx.d(1).max(1);
        let k = match (sel, hot) {
            (false, false) => 0,
            (false, true) => 1,
            (true, false) if !lit => 3,
            _ => 2,
        };
        if k > 0 {
            let [fill, edge] = self.rows[k - 1];
            cx.cv.fill(r, Color::rgb(fill));
            for c in cols {
                self.rule(cx, c.1 + c.2, r.y, r.h, k);
            }
            if k > 1 {
                frame(cx.cv, r, l, Color::rgb(if hot { 0 } else { edge }));
            }
        }
        if foc {
            dots(cx.cv, r.inset(l, l, l, l), l, if k > 1 { Color::rgb(self.rows[k - 1][0] ^ 0xffffff) } else { cx.th.cell });
        }
    }
}
fn frame(cv: &mut Canvas, r: Rect, l: i32, c: Color) {
    cv.fill(Rect::new(r.x, r.y, r.w, l), c);
    cv.fill(Rect::new(r.x, r.b() - l, r.w, l), c);
    cv.fill(Rect::new(r.x, r.y + l, l, r.h - 2 * l), c);
    cv.fill(Rect::new(r.r() - l, r.y + l, l, r.h - 2 * l), c);
}
/// The sort arrow of the common header, as opacities of 0 to 9 out of 14.
fn arrow(cx: &mut Cx, x: i32, y: i32, desc: bool) {
    const UP: [&[u8; 11]; 5] = [b"00001710000", b"00019581000", b"00194028100", b"01940002810", b"13000000220"];
    const DOWN: [&[u8; 11]; 5] = [b"00000000000", b"00620002600", b"00072027000", b"00007470000", b"00000400000"];
    for (j, l) in (if desc { DOWN } else { UP }).iter().enumerate() {
        for (i, a) in l.iter().enumerate().filter(|(_, a)| **a > b'0') {
            cx.cv.fill(Rect::new(x - 5 + i as i32, y + j as i32, 1, 1), cx.th.cell.alpha((a - b'0') as f32 / 14.0));
        }
    }
}
/// The sort arrow of the big headers, as ClearType coverage in sixths per subpixel.
fn arrow_ct(cx: &mut Cx, x: i32, y: i32, desc: bool, c: Color, bg: Color) {
    const UP: [&[u8; 33]; 5] = [
        b"000000000000001111100000000000000",
        b"000000000001345565543100000000000",
        b"000000001344443111344443100000000",
        b"000001344443100000001344443100000",
        b"001344443100000000000001344443100",
    ];
    const DOWN: [&[u8; 33]; 5] = [
        b"000000000000000000000000000000000",
        b"001235555310000000000013555532100",
        b"000000234555310000013555432000000",
        b"000000000234555444555432000000000",
        b"000000000000235565532000000000000",
    ];
    for (j, l) in (if desc { DOWN } else { UP }).iter().enumerate() {
        for (i, a) in l.chunks(3).enumerate().filter(|(_, a)| *a != b"000") {
            let m = |k: usize, c: u32, b: u32| (b * (6 - (a[k] - b'0') as u32) + c * (a[k] - b'0') as u32) / 6;
            let v = m(0, c.r(), bg.r()) << 16 | m(1, c.g(), bg.g()) << 8 | m(2, c.b(), bg.b());
            cx.cv.fill(Rect::new(x - 5 + i as i32, y + j as i32, 1, 1), Color::rgb(v));
        }
    }
}
/// The dotted focus rectangle of the common controls.
fn dots(cv: &mut Canvas, r: Rect, l: i32, c: Color) {
    for x in (r.x..r.r()).step_by(2 * l as usize) {
        for y in [r.y, r.b() - l] {
            cv.fill(Rect::new(x, y, l, l), c);
        }
    }
    for y in (r.y..r.b()).step_by(2 * l as usize) {
        for x in [r.x, r.r() - l] {
            cv.fill(Rect::new(x, y, l, l), c);
        }
    }
}

impl List {
    pub fn new(name: &'static str, defs: &'static [ColDef], big: bool, sort: u16, desc: bool, st: &Settings) -> List {
        let mut l = List {
            name,
            defs,
            cols: defs.iter().map(|d| Col { id: d.id, w: d.w, on: d.on }).collect(),
            sort,
            desc,
            big,
            tall: big && !matches!(name, "history" | "startup"),
            rows: Vec::new(),
            order: Default::default(),
            ys: vec![0],
            scroll: 0,
            hscroll: 0,
            sel: Vec::new(),
            focus: None,
            anchor: None,
            hover: None,
            hot: None,
            ring: false,
            cell: None,
            hover_col: None,
            hover_bar: false,
            head: None,
            lit: true,
            rect: Rect::default(),
            s: 1.0,
            drag_col: None,
        };
        if let Some(v) = st.get_cols(name) {
            l.restore(v);
        }
        l
    }
    /// Header click: the same column flips, another starts in its own direction.
    pub fn click(&mut self, id: u16) {
        self.desc = if self.sort == id { !self.desc } else { self.def(id).desc };
        self.sort = id;
    }
    /// Sorts by the current column. Equal rows keep the order they were last shown
    /// in, whichever way the column points; rows never shown before go last.
    pub fn arrange(&self, o: &mut [usize], key: impl Fn(usize) -> u64, val: impl Fn(usize) -> V) {
        let mut k: Vec<(V, u32, usize)> = o.iter().map(|&i| (val(i), self.order.get(&key(i)).copied().unwrap_or(u32::MAX), i)).collect();
        k.sort_by(|a, b| if self.desc { b.0.cmp(&a.0) } else { a.0.cmp(&b.0) }.then(a.1.cmp(&b.1)));
        o.iter_mut().zip(k).for_each(|(d, s)| *d = s.2);
    }
    /// `seen` is the order of all rows, shown or filtered out.
    pub fn set_rows(&mut self, rows: Vec<Row>, seen: Vec<u64>) {
        self.order = seen.into_iter().zip(0..).collect();
        self.rows = rows;
        self.relayout();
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
                    out.push(Col { id: id as u16, w: w.clamp(self.def(id as u16).min, 2000), on: on != 0 });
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
        self.d(if self.tall { 49 } else if self.big { 38 } else { 24 })
    }
    fn row_h(&self, k: Kind) -> i32 {
        self.d(match k {
            Kind::Group => 38,
            _ if self.big => 28,
            _ => 19,
        })
    }
    /// Recompute row offsets after `rows` changed.
    pub fn relayout(&mut self) {
        self.ys.clear();
        let mut y = 0;
        self.ys.push(0);
        let (ring, line) = (self.ringed(), self.d(1).max(1));
        for i in 0..self.rows.len() {
            y += self.row_h(self.rows[i].kind);
            // The focus border adds to the rows at its ends.
            if let Some((a, b)) = ring {
                y += line * ((i == a) as i32 + (i == b) as i32);
            }
            self.ys.push(y);
        }
        self.clamp();
    }
    pub fn place(&mut self, r: Rect, s: f32) {
        let re = self.s != s;
        self.rect = r;
        self.s = s;
        // An automatic column takes the rest of the first real layout.
        if r.w > 0 && self.cols.iter().any(|c| c.on && c.w == 0) {
            let left = r.w - self.d(BAR) - self.total_w();
            for c in self.cols.iter_mut().filter(|c| c.w == 0) {
                c.w = ((left as f32 / s) as i32).max(200);
            }
        }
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
    /// The first and last row inside the focus border.
    fn ringed(&self) -> Option<(usize, usize)> {
        let i = self.row_of(self.focus.filter(|_| self.big && self.ring && self.head.is_none() && self.cell.is_none())?)?;
        Some(if self.rows[i].kind == Kind::Child { (i, i) } else { (i, *self.family(i).end()) })
    }
    /// The cell the keyboard is on, when it left the row as a whole.
    fn boxed(&self) -> Option<(usize, u16)> {
        Some((self.row_of(self.focus.filter(|_| self.big && self.ring && self.head.is_none())?)?, self.cell?))
    }
    /// Moves the focus one cell along the row, the first being the row itself. Returns
    /// whether it could.
    pub fn cell_step(&mut self, right: bool) -> bool {
        let v = self.col_rects();
        let i = self.cell.and_then(|c| v.iter().position(|r| r.0 == c)).unwrap_or(0);
        let to = if right { i + 1 } else { i.wrapping_sub(1) };
        let Some(&(id, x, w)) = v.get(to) else { return false };
        self.cell = Some(id).filter(|_| to > 0);
        let (x, vis) = (x - self.rect.x, self.rect.w - self.d(BAR));
        if x < 0 {
            self.hscroll += x;
        } else if x + w > vis {
            self.hscroll += x + w - vis;
        }
        self.clamp();
        true
    }
    /// The group row `i` is listed under.
    pub fn parent(&self, i: usize) -> Option<usize> {
        Some(*self.family(i).start()).filter(|p| *p != i)
    }
    /// Shows or hides the focus border. Returns whether that changed anything.
    pub fn set_ring(&mut self, on: bool) -> bool {
        let was = std::mem::replace(&mut self.ring, on);
        self.relayout();
        was != on
    }
    /// Row `i` with the rows it belongs to: a group and everything listed under it.
    fn family(&self, i: usize) -> std::ops::RangeInclusive<usize> {
        let kid = |j: usize| self.rows.get(j).is_some_and(|r| r.kind == Kind::Child);
        let (mut a, mut b) = (i, i);
        while a > 0 && kid(a) {
            a -= 1;
        }
        while kid(b + 1) {
            b += 1;
        }
        a..=b
    }
    pub fn span_rect(&self, i: usize) -> Rect {
        let s = self.family(i);
        let (a, b) = (self.row_rect(*s.start()), self.row_rect(*s.end()));
        Rect::new(a.x, a.y, a.w, b.b() - a.y)
    }
    /// Moves the header focus by `n` columns; 0 only makes sure there is one.
    pub fn head_step(&mut self, n: i32) {
        let v: Vec<u16> = self.cols.iter().filter(|c| c.on).map(|c| c.id).collect();
        let i = self.head.and_then(|h| v.iter().position(|c| *c == h)).unwrap_or(0) as i32;
        self.head = v.get((i + n).clamp(0, v.len() as i32 - 1) as usize).copied();
        let vis = self.rect.w - self.d(BAR);
        if let Some(c) = self.col_rects().into_iter().find(|c| Some(c.0) == self.head) {
            let x = c.1 - self.rect.x;
            if x < 0 || c.2 > vis {
                self.hscroll += x;
            } else if x + c.2 > vis {
                self.hscroll += x + c.2 - vis;
            }
        }
        self.clamp();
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
        // The space left of the rows in a group belongs to the group.
        let i = if self.big && self.rows[i].kind == Kind::Child && x < self.rect.x - self.hscroll + self.d(30) { *self.family(i).start() } else { i };
        if self.rows[i].expand.is_some() {
            if let Some(c) = cols.iter().find(|c| c.0 == self.defs[0].id) {
                if ly < self.ys[i + 1] && x >= c.1 + self.d(11) && x < c.1 + self.d(32) {
                    return Hit::Expander(i);
                }
            }
        }
        match cols.iter().find(|c| x >= c.1 && x < c.1 + c.2) {
            Some(c) => Hit::Row(i, c.0),
            // The big lists end with their columns.
            None if self.big => Hit::Empty,
            None => Hit::Row(i, u16::MAX),
        }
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
        let (s, min) = (self.s, self.def(id).min);
        if let Some(c) = self.cols.iter_mut().find(|c| c.id == id) {
            c.w = (c.w + (dx as f32 / s).round() as i32).clamp(min, 1600);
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

    /// A click on row `i` of a big list. The first one inside an open group takes the
    /// group as a whole; from then on each of its rows can be picked. `exact` (a right
    /// click, or the second of a double click) goes for the row right away, and `stuck`
    /// never gets past the group.
    pub fn press(&mut self, i: usize, exact: bool, stuck: bool) {
        if self.rows.get(i).is_none_or(|r| self.sel.contains(&r.key)) {
            self.cell = None;
            return;
        }
        let top = *self.family(i).start();
        let y = self.scroll;
        if i != top && (stuck || !exact && !self.picked(i)) {
            self.select(top, false, false);
            // Its first row may be far up; what was clicked stays where it is.
            self.scroll = y;
            self.clamp();
        } else {
            self.select(i, false, false);
        }
    }
    /// Whether anything in the group of row `i` is selected.
    fn picked(&self, i: usize) -> bool {
        self.family(i).any(|j| self.sel.contains(&self.rows[j].key))
    }
    /// How row `i` of the big lists is lit: with its whole group, and on top of that by
    /// itself, which only happens to the rows inside a group, and under the mouse only once
    /// a click would pick them.
    pub fn glow(&self, i: usize) -> (bool, bool) {
        let at = |j: usize| self.sel.contains(&self.rows[j].key);
        let hover = self.hover;
        let top = *self.family(i).start();
        (at(top) || hover.is_some_and(|h| self.family(i).contains(&h)), i != top && (at(i) || hover == Some(i) && self.picked(i)))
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
        self.cell = None;
        self.relayout();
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

    pub fn paint(&mut self, cx: &mut Cx, totals: &mut dyn FnMut(u16) -> (String, bool), cell: &mut dyn FnMut(&Row, u16) -> Cell) {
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
            let wide = self.total_w();
            let x0 = self.rect.x - self.hscroll;
            let (ring, boxed) = (self.ringed(), self.boxed());
            // The border makes room for itself: around a whole group on both sides, and
            // around a row inside one on the right.
            let kid = ring.is_some_and(|(a, _)| self.rows[a].kind == Kind::Child);
            let extra = if ring.is_none() { 0 } else if kid { line } else { 2 * line };
            let focus = FOCUS.with(|f| f.get()) && self.head.is_none();
            let nat = if th.dark { &DARK } else { &LIGHT };
            if !self.big && !self.rows.is_empty() {
                // A list view rules its columns all the way down.
                for &(_, x, w) in &cols {
                    nat.rule(cx, x + w, b.y, b.h, 0);
                }
            }
            for i in first..self.rows.len() {
                let r = self.row_rect(i);
                if r.y >= b.b() {
                    break;
                }
                if !cx.cv.visible(r) {
                    continue;
                }
                let row = self.rows[i];
                if row.kind == Kind::Group {
                    let c = cell(&row, self.defs[0].id);
                    cx.tx.draw(cx.cv, r.inset(self.d(16) - self.hscroll, self.d(4), 0, 0), &c.text, font::UI16, th.cell, Al::L);
                    // Column rules continue through group headers on the big list.
                    for (_, x, w) in &cols {
                        cx.cv.fill(Rect::new(x + w - line, r.y, line, r.h), th.rule);
                    }
                    continue;
                }
                let (head, tail) = (ring.is_some_and(|g| g.0 == i), ring.is_some_and(|g| g.1 == i));
                // Inside the border all of a row moves over, but where it starts only the name.
                let f = if head { line } else { 0 };
                let dx = if !head && ring.is_some_and(|(a, b)| (a..=b).contains(&i)) { line } else { 0 };
                // Only the columns light up, not the space after them.
                let fr = Rect::new(x0, r.y, wide + extra, r.h);
                let mut on = 0;
                if self.big {
                    let (all, own) = self.glow(i);
                    on = all as i32 + own as i32;
                    if all {
                        cx.cv.fill(fr, th.hover);
                    }
                    if own {
                        cx.cv.fill(fr.inset(self.d(30) + dx, 0, 0, 0), if all { th.lift } else { th.hover });
                    }
                } else {
                    let sel = self.sel.contains(&row.key);
                    nat.row(cx, fr, &cols, sel, self.hover == Some(i), self.lit, focus && self.focus == Some(row.key));
                }
                let r = r.inset(0, f, 0, if tail { line } else { 0 });
                for &(id, x, w) in &cols {
                    let x = x + dx;
                    let cr = Rect::new(x, r.y, w, r.h);
                    if !cx.cv.visible(cr) {
                        continue;
                    }
                    let c = cell(&row, id);
                    // The border around a cell also moves what is in it, on every side.
                    let m = if boxed == Some((i, id)) { line } else { 0 };
                    if c.heat > 0 {
                        let k = (c.heat - 1).min(4) as usize;
                        cx.cv.fill(cr, th.heat[k]);
                        let rule = Rect::new(x + w - line - m, r.y, line, r.h);
                        cx.cv.fill(rule, th.heat_line[k]);
                        for _ in 0..if th.dark { on } else { 0 } {
                            cx.cv.fill(rule, th.cell.alpha(0.028));
                        }
                    } else if self.big {
                        cx.cv.fill(Rect::new(x + w - line - m, r.y, line, r.h), th.rule);
                    }
                    let def = self.def(id);
                    let col = if c.dim { th.label } else { th.cell };
                    let mut l = x + self.d(6) + m;
                    if id == self.defs[0].id {
                        l = x + self.d(4);
                        if self.big {
                            if let Some(e) = row.expand {
                                let n = self.d(16);
                                match crate::sys::icons::arrow(th.dark, e, self.hot == Some(i), n) {
                                    Some(p) => cx.cv.image(x + self.d(14) + f, r.y + self.d(5), n, n, &p, 1.0),
                                    None => {
                                        let gr = Rect::new(x + self.d(11) + f, r.y, self.d(20), r.h);
                                        cx.tx.draw(cx.cv, gr, if e { "\u{E70D}" } else { "\u{E76C}" }, font::I12, th.chev, Al::C);
                                    }
                                }
                            }
                            // Processes indents children past the group's own icon.
                            l = x + f + self.d(if row.kind == Kind::Child && self.name != "users" { 60 } else { 36 });
                        }
                        if let Some(ic) = c.icon {
                            if l + cx.ipx <= x + w {
                                cx.icon(ic, l, r.y + (r.h - cx.ipx) / 2, 1.0);
                            }
                            l += cx.ipx + self.d(if self.big { 6 } else { 2 });
                        }
                    }
                    let mut rr = x + w - self.d(if self.big { 7 } else { 8 }) - m;
                    if let Some((g, gc)) = c.glyph {
                        let gr = Rect::new(rr - self.d(24), r.y, self.d(24), r.h);
                        cx.tx.draw(cx.cv, gr, g.encode_utf8(&mut [0; 4]), font::I16, gc, Al::C);
                        rr -= self.d(46);
                    }
                    if !c.text.is_empty() {
                        let y = if self.big { r.y } else { r.y + line };
                        cx.tx.draw(cx.cv, Rect::new(l, y, rr - l, r.h), &c.text, font::UI, col, if def.right { Al::R } else { Al::L });
                    }
                    if m > 0 {
                        frame(cx.cv, cr, line, th.cell);
                    }
                }
            }
            if let Some((a, b)) = ring {
                let (l, y) = (if kid { self.d(30) } else { 0 }, self.row_rect(a).y);
                frame(cx.cv, Rect::new(x0 + l, y, wide + extra - l, self.row_rect(b).b() - y), line, th.cell);
            }
        });
        // ---- header ----
        let hr = Rect::new(area.x, area.y, self.rect.w, hh);
        if cx.cv.visible(hr) {
            cx.cv.with_clip(hr, |cv| {
                let mut cx = Cx { cv, tx: cx.tx, th, s: cx.s, icons: cx.icons, ipx: cx.ipx };
                let cx = &mut cx;
                let nat = if th.dark { &DARK } else { &LIGHT };
                for &(id, x, w) in &cols {
                    let r = Rect::new(x, hr.y, w, hh);
                    if !cx.cv.visible(r) {
                        continue;
                    }
                    let hov = self.hover_col == Some(id) || self.drag_col.is_some_and(|c| c.0 == id);
                    let foc = self.head == Some(id) && FOCUS.with(|f| f.get());
                    let def = self.def(id);
                    let al = if def.right { Al::R } else { Al::L };
                    let g = if self.desc { "\u{E70D}" } else { "\u{E70E}" };
                    if !self.big {
                        cx.cv.fill(Rect::new(x + w - line, r.y, line, r.h), Color::rgb(nat.head));
                        if hov {
                            cx.cv.fill(r, Color::rgb(nat.head_hot));
                        }
                        if self.sort == id {
                            if cx.s == 1.0 {
                                arrow(cx, r.x + r.w / 2, r.y, self.desc);
                            } else {
                                cx.tx.draw(cx.cv, Rect::new(r.x, r.y - self.d(2), r.w, self.d(9)), g, font::I8, th.dim, Al::C);
                            }
                        }
                        cx.tx.draw(cx.cv, r.inset(self.d(6), 0, self.d(6), 0), def.title, font::UI, th.cell, al);
                        if foc {
                            dots(cx.cv, r, line, th.cell);
                        }
                        continue;
                    }
                    if hov {
                        cx.cv.fill(r, th.hover);
                    }
                    // A contended resource (over 95%) gets a brighter label.
                    let (tot, busy) = if self.tall { totals(id) } else { (String::new(), false) };
                    // The focus border pushes everything in by its width.
                    let f = if foc { line } else { 0 };
                    let name = id == self.defs[0].id;
                    if self.sort == id {
                        // Resource columns keep the arrow in a 17 px gutter on the left,
                        // the others centre it in what their margins leave over.
                        let a = if self.tall && def.right && def.min > 30 {
                            Rect::new(r.x + self.d(6), r.y + self.d(5) + f, self.d(17), self.d(9))
                        } else {
                            let e = self.d(if name { 14 } else { 11 });
                            Rect::new(r.x + self.d(4), r.y + self.d(5) + f, r.w - self.d(4) - e, self.d(9))
                        };
                        // The original leaves the descending arrow black in dark mode, a bug not worth keeping.
                        let c = th.dim;
                        if cx.s == 1.0 {
                            let bg = if hov { th.hover.over(th.bg) } else { th.bg };
                            arrow_ct(cx, a.x + (a.w - 1) / 2, a.y + 1, self.desc, c, bg);
                        } else {
                            cx.tx.draw(cx.cv, a, g, font::I8, c, Al::C);
                        }
                    }
                    let (p, q) = (self.d(if name { 15 } else { 6 }) + f, self.d(7) + f);
                    if !tot.is_empty() {
                        cx.tx.draw(cx.cv, Rect::new(r.x + p, r.y + self.d(5) + f, r.w - p - q, self.d(22)), &tot, font::UI16, th.cell, Al::R);
                    }
                    let t = Rect::new(r.x + p, r.b() - self.d(21) - f, r.w - p - q, self.d(18));
                    cx.tx.draw(cx.cv, t, def.title, font::UI, if busy { th.cell } else { th.dim }, al);
                    cx.cv.fill(Rect::new(x + w - line, r.y, line, r.h), th.line);
                    if foc {
                        frame(cx.cv, Rect::new(r.x, r.y, r.w, r.h - line), line, th.cell);
                    }
                }
                if self.big {
                    cx.cv.fill(Rect::new(hr.x, hr.b() - line, hr.w, line), th.line);
                }
            });
        }
        // ---- scrollbars ----
        let track = Rect::new(self.rect.r() - bar, b.y, bar, self.rect.b() - b.y);
        if cx.cv.visible(track) {
            cx.cv.fill(track, th.scroll_track);
            if let Some(t) = self.thumb() {
                bar_thumb(cx, t, false, self.hover_bar, 0);
            }
        }
        if let Some(t) = self.hthumb() {
            cx.cv.fill(Rect::new(self.rect.x, self.rect.b() - bar, self.rect.w, bar), th.scroll_track);
            bar_thumb(cx, t, true, self.hover_bar, 1);
        }
    }
}

thread_local! {
    /// Keyboard focus visuals only appear after keyboard navigation.
    pub static FOCUS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn bar_thumb(cx: &mut Cx, t: Rect, horiz: bool, wide: bool, id: u8) {
    let w = if wide { cx.d(6) } else { cx.d(2).max(2) };
    // XAML's scroll bars take their time, 2 is the one on the settings page.
    let wait = if id != 2 { 0.0 } else if wide { 400.0 } else { 500.0 };
    let v = anim::width(anim::K::Bar(id), w as f32, wait, t);
    if v != w as f32 {
        let c = cx.th.scroll;
        return if horiz { cx.cv.roundf(t.x as f32, t.y as f32 + (t.h as f32 - v) / 2.0, t.w as f32, v, v / 2.0, c) } else { cx.cv.roundf(t.x as f32 + (t.w as f32 - v) / 2.0, t.y as f32, v, t.h as f32, v / 2.0, c) };
    }
    let r = if horiz { Rect::new(t.x, t.y + (t.h - w) / 2, t.w, w) } else { Rect::new(t.x + (t.w - w) / 2, t.y, w, t.h) };
    cx.cv.round(r, w as f32 / 2.0, cx.th.scroll);
}
