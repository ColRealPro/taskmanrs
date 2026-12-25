//! The Performance page, laid out after the `*_chart`, `static_*` and
//! `dynamic_*` element trees in Task Manager's DirectUI markup.
use crate::gfx::*;
use crate::list::{bar_thumb, Cx, FOCUS};
use crate::settings::Settings;
use crate::sys::perf::*;
use crate::sys::util::*;
use crate::theme::Chart;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Res {
    Cpu,
    Mem,
    Disk(u32),
    Net(u64),
    Gpu(u64),
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PHit {
    None,
    Side(usize),
    SideBg,
    Splitter,
    Chart,
    Pane,
    Engine(usize),
    Bar,
}
pub struct PerfUi {
    pub sel: Res,
    pub side_w: i32,
    pub side_scroll: i32,
    pub scroll: i32,
    /// 0 normal, 1 graph only, 2 sidebar only
    pub summary: u8,
    pub hover: PHit,
    pub engines: [usize; 4],
    pub engines_for: u64,
    pub zones: Vec<(Rect, PHit)>,
    pub tips: Vec<(Rect, String)>,
    pub rect: Rect,
    content_h: i32,
    /// Scale of each rate chart drawn so far, and the update it was chosen at.
    level: Vec<(Res, usize, u32)>,
    /// Row with the keyboard focus, which Enter selects.
    focus: Option<Res>,
    /// "Hide graphs" as last painted, and the scale
    dots: bool,
    scale: f32,
}
struct Info {
    title: String,
    name: String,
    dynamic: Vec<Vec<(&'static str, String, u8)>>,
    stat: Vec<(&'static str, String)>,
}

/// Like Task Manager, rounds to one decimal first and then, without decimals, again.
fn digits(v: f64, one: bool) -> String {
    let t = format!("{:.1}", v.max(0.0));
    let (n, d) = t.split_once('.').unwrap();
    let n: u64 = n.parse().unwrap_or(0);
    if one { format!("{}.{d}", commas(n)) } else { commas(n + (d >= "5") as u64) }
}
/// Megabytes -> megabytes in the unit, unit, one decimal?
fn mem_unit(m: f64) -> (f64, &'static str, bool) {
    let (n, u) = match (m + 0.5) as u64 {
        0..1024 => return (1.0, "MB", m > 0.1 && m < 100.0),
        1024..0x10_0000 => (1024.0, "GB"),
        0x10_0000..0x4000_0000 => (1048576.0, "TB"),
        _ => (1073741824.0, "PB"),
    };
    (n, u, m / n < 100.0)
}
pub fn size(v: u64) -> String {
    let m = v as f64 / 1048576.0;
    let (n, u, one) = mem_unit(m);
    format!("{} {u}", digits(m / n, one))
}
/// "24.0/31.9 GB"
pub fn pair(a: u64, b: u64) -> String {
    let (a, b) = (a as f64 / 1048576.0, b as f64 / 1048576.0);
    let (n, u, one) = mem_unit(b);
    format!("{}/{} {u}", digits(a / n, one || a / n < 1.0), digits(b / n, one))
}
pub fn cache(v: u64) -> String {
    if v >> 10 < 1024 { format!("{} KB", v >> 10) } else { size(v >> 10 << 10) }
}
fn num(v: f64) -> String {
    digits(v, (0.05..100.0).contains(&v))
}
pub fn ms(v: f64) -> String {
    format!("{} ms", digits(v, (0.05..99.95).contains(&v)))
}
pub fn bits(v: f64) -> String {
    let (n, u) = bit_unit(v);
    format!("{} {}", num(v / n), u)
}
fn bit_unit(v: f64) -> (f64, &'static str) {
    if v > 999_999_999.0 { (1e9, "Gbps") } else if v > 999_999.0 { (1e6, "Mbps") } else { (1e3, "Kbps") }
}
/// Disk speeds count in thousands, unlike the chart scale next to them.
pub fn rate(v: f64) -> String {
    let (n, u) = if v > 999_999_999.0 { (1e9, "GB/s") } else if v > 999_999.0 { (1e6, "MB/s") } else { (1e3, "KB/s") };
    format!("{} {u}", num(v / n))
}
/// Tooltip of "Slots used".
pub fn slots_tip(m: &Mem) -> String {
    let mut t: Vec<String> = m.slot_info.iter().take(9).enumerate().map(|(i, s)| if s.0 == 0 { format!("Slot {}: empty", i + 1) } else { format!("Slot {}: {}, {} {}", i + 1, size(s.0), s.1, m.speed_unit) }).collect();
    if m.slot_info.len() > 9 {
        t.push("...".into());
    }
    t.join("\n")
}
/// Tooltip of the "In use" part of the memory composition.
pub fn in_use_tip(m: &Mem) -> String {
    let mb = |v: f64| digits(v / 1048576.0, false);
    let (raw, packed) = (m.squeezed.0 as f64, m.squeezed.1 as f64);
    let c = m.compressed as f64;
    let held = if raw > packed && packed > 0.0 { c * raw / packed } else { c };
    format!(
        "In use ({} MB)\nMemory used by processes, drivers, or the operating system\n\nIn use compressed ({} MB)\nCompressed memory stores an estimated {} MB of data, saving the system {} MB of memory",
        mb(m.in_use as f64),
        mb(c),
        mb(held),
        mb(held - c)
    )
}
pub fn span(st: &Settings) -> &'static str {
    ["30 seconds", "60 seconds", "4 minutes", "Paused"][st.speed.min(3) as usize]
}

/// One data series: history, dashed?, filled?
struct Series<'a>(&'a Hist, bool, bool);

/// Points in a graph; the oldest sits on the left edge, the newest on the right.
const PTS: i32 = 60;
/// Sample points of a pixel that a line's round join covers: |x| + |y| < 0.5.
const JOIN: u32 = {
    let (mut m, mut k) = (0, 0);
    while k < 32 {
        let (x, y) = (k % 8 - 4, (k / 8 - 2) * 2);
        if (if x < 0 { -x } else { x }) + (if y < 0 { -y } else { y }) < 4 {
            m |= 1 << k;
        }
        k += 1;
    }
    m
};

/// Draws the way the system's chart control (chartv.dll, GDI+) does: whole-pixel
/// points, 8 x 4 samples per pixel, series over the frame's left and top edges.
/// `mark` is the reference line: its height in percent and its label.
fn graph(cx: &mut Cx, r: Rect, series: &[Series], max: f32, mark: Option<(i32, &str)>, col: Chart, ticks: u32, small: bool) {
    let (w, h) = (r.w, r.h);
    if w < 4 || h < 4 || !cx.cv.visible(r) {
        return;
    }
    let th = cx.th;
    let l = cx.d(1).max(1);
    cx.cv.fill(r, th.bg);
    let at = |i: i32| ((i * (w - 1)) as f32 / (PTS - 1) as f32 + 0.5) as i32;
    if !small {
        let step = if w > cx.d(420) { 3 } else { 10 };
        for i in (0..PTS).rev().filter(|i| (i + ticks as i32 % step) % step == 0) {
            cx.cv.fill(Rect::new(r.x + at(i), r.y, l, h).inter(&r), th.grid);
        }
        let n = if h > cx.d(60) { 10 } else { 5 };
        for i in 1..n {
            cx.cv.fill(Rect::new(r.x, r.b() - 1 - i * (h - 1) / n, w, l), th.grid);
        }
    }
    if let Some((pct, s)) = mark {
        let y = r.y + (h - 1) * (100 - pct) / 100;
        cx.cv.fill(Rect::new(r.x + 2, y, w - 4, l), col.line);
        cx.cv.fill(Rect::new(r.x + 1, y, 1, l), col.line.alpha(0.75));
        cx.cv.fill(Rect::new(r.r() - 2, y, 1, l), col.line.alpha(0.75));
        cx.tx.draw_at(cx.cv, Rect::new(r.x, y - cx.d(16), w - cx.d(5), cx.d(16)), y - cx.d(5), s, font::UI_SMALL, th.label, Al::R);
    }
    if !small {
        cx.cv.frame(r, l, th.border);
        let c = if th.dark { [0x828282, 0x7a7a7a] } else { [0x8d8d8d, 0x7e7e7e] }.map(Color::rgb);
        for x in [r.x, r.r() - 1] {
            cx.cv.fill(Rect::new(x, r.y, 1, 1), c[0]);
            cx.cv.fill(Rect::new(x, r.b() - 1, 1, 1), c[1]);
        }
    }
    let fill = col.fill.alpha(if small { 0.55 } else if th.dark { 0.4 } else { 77.0 / 255.0 });
    cx.cv.with_clip(Rect::new(r.x, r.y, w - 1, h - 1), |cv| {
        let mut m = vec![0u32; h as usize];
        for s in series {
            let y = |i: i32| h - 1 - ((s.0.ago((PTS - 1 - i) as usize).unwrap_or(0.0) as f64 / max as f64).clamp(0.0, 1.0) * (h - 1) as f64) as i32;
            let p: Vec<(f32, f32)> = (0..PTS).map(|i| (at(i) as f32, y(i) as f32)).collect();
            // An outline starts in the corner below the first point, and so do its dashes.
            let path: Vec<_> = s.2.then_some((0.0, (h - 1) as f32)).into_iter().chain(p.iter().copied()).collect();
            let lf = l as f32;
            let d = if s.1 { dashes(&path, if small { lf } else { 3.0 * lf }, lf, lf) } else { vec![] };
            let (mut i, mut j) = (0, 0);
            for x in 0..w - 1 {
                let fx = x as f32;
                while i + 2 < p.len() && p[i + 1].0 < fx - 2.0 {
                    i += 1;
                }
                if s.2 {
                    area(cv, r, x, &p[i..], fill);
                }
                if s.1 {
                    while j < d.len() && d[j][1].0 < fx - 3.0 * lf {
                        j += 1;
                    }
                    for q in d[j..].iter().take_while(|q| q[0].0 < fx + 3.0 * lf) {
                        piece(&mut m, x, q);
                    }
                } else {
                    for q in p[i..].windows(2).take_while(|q| q[0].0 < fx + 2.0 * lf) {
                        stroke(&mut m, x, q[0], q[1], lf);
                    }
                    for q in p[1..p.len() - 1].iter().filter(|q| q.0 == fx) {
                        m[q.1 as usize] |= JOIN;
                    }
                    if x == 0 && s.2 {
                        m[p[0].1 as usize..].fill(u32::MAX);
                    }
                }
                for (y, k) in m.iter_mut().enumerate().filter(|k| *k.1 != 0) {
                    cv.px(r.x + x, r.y + y as i32, col.line, k.count_ones() as f32 / 32.0);
                    *k = 0;
                }
            }
        }
    });
    if small {
        cx.cv.frame(r, l, col.line);
    }
}
/// Fills column `x` from the line down to the bottom.
fn area(cv: &mut Canvas, r: Rect, x: i32, p: &[(f32, f32)], c: Color) {
    let mut t = [i32::MAX; 8];
    for (k, t) in t.iter_mut().enumerate() {
        let sx = x as f32 - 0.5 + k as f32 / 8.0;
        if let Some(q) = p.windows(2).find(|q| sx >= q[0].0 && sx < q[1].0) {
            let y = q[0].1 + (sx - q[0].0) * (q[1].1 - q[0].1) / (q[1].0 - q[0].0);
            *t = ((y + 0.5) * 4.0).ceil() as i32;
        }
    }
    let n = t.iter().filter(|t| **t != i32::MAX).count() as f32;
    if n == 0.0 {
        return;
    }
    let (a, b) = (t.iter().min().unwrap() / 4, t.iter().filter(|t| **t != i32::MAX).max().unwrap() / 4);
    for y in a..=b {
        let k: i32 = t.iter().map(|t| (y * 4 + 4).saturating_sub(*t).clamp(0, 4)).sum();
        cv.px(r.x + x, r.y + y, c, k as f32 / 32.0);
    }
    cv.fill(Rect::new(r.x + x, r.y + b + 1, 1, r.h - b - 1), c.alpha(n / 8.0));
}
/// Marks the samples of column `x` within a solid line, `l` wide along the minor axis.
fn stroke(m: &mut [u32], x: i32, (ax, ay): (f32, f32), (bx, by): (f32, f32), l: f32) {
    let (dx, dy) = (bx - ax, by - ay);
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    let mut set = |j: i32, bits: u32| {
        if j >= 0 && (j as usize) < m.len() * 4 {
            m[j as usize / 4] |= bits << (j % 4 * 8);
        }
    };
    let left = x as f32 - 0.5;
    if dx.abs() >= dy.abs() {
        for k in 0..8 {
            let sx = left + k as f32 / 8.0;
            if sx >= ax && sx < bx {
                let y = ay + (sx - ax) * dy / dx + 0.5;
                for j in ((y - l / 2.0) * 4.0).ceil() as i32..((y + l / 2.0) * 4.0).ceil() as i32 {
                    set(j, 1 << k);
                }
            }
        }
    } else {
        for j in ((ay.min(by) + 0.5) * 4.0).ceil() as i32..((ay.max(by) + 0.5) * 4.0).ceil() as i32 {
            let c = ax + (j as f32 / 4.0 - 0.5 - ay) * dx / dy - left;
            let e = |v: f32| (v * 8.0).ceil().clamp(0.0, 8.0) as u32;
            set(j, (1 << e(c + l / 2.0)) - (1 << e(c - l / 2.0)));
        }
    }
}
/// A piece of a dashed line or of a join in one: a convex outline, points may repeat.
type Piece = [(f32, f32); 5];
/// The same as `stroke` for such a piece.
fn piece(m: &mut [u32], x: i32, p: &Piece) {
    let (lo, hi) = p.iter().fold((f32::MAX, f32::MIN), |a, q| (a.0.min(q.1), a.1.max(q.1)));
    for y in (lo.floor() as i32).max(0)..=(hi.ceil() as i32).min(m.len() as i32 - 1) {
        for k in 0..32 {
            let (u, v) = (x as f32 - 0.499 + (k % 8) as f32 / 8.0, y as f32 - 0.499 + (k / 8) as f32 / 4.0);
            let side = |i: usize| {
                let (a, b) = (p[i], p[(i + 1) % 5]);
                (b.0 - a.0) * (v - a.1) - (b.1 - a.1) * (u - a.0)
            };
            if (0..5).all(|i| side(i) >= 0.0) || (0..5).all(|i| side(i) <= 0.0) {
                m[y as usize] |= 1 << k;
            }
        }
    }
}
/// Cuts a polyline into dashes `on` long, `off` apart and `l` wide, with mitred
/// corners cut off 5 widths from the point.
fn dashes(p: &[(f32, f32)], on: f32, off: f32, l: f32) -> Vec<Piece> {
    let (mut o, mut t) = (Vec::new(), 0.0);
    let mut prev = (0.0, 0.0);
    for q in p.windows(2) {
        let (dx, dy) = (q[1].0 - q[0].0, q[1].1 - q[0].1);
        let n = dx.hypot(dy);
        if n == 0.0 {
            continue;
        }
        let (dx, dy) = (dx / n, dy / n);
        if t > 0.0 && t < on && prev != (0.0, 0.0) {
            let k = if prev.0 * dy - prev.1 * dx > 0.0 { -l / 2.0 } else { l / 2.0 };
            let v = q[0];
            let (a, b) = ((-prev.1 * k, prev.0 * k), (-dy * k, dx * k));
            let (mx, my) = (a.0 + b.0, a.1 + b.1);
            let h = mx.hypot(my);
            if h > 1e-4 {
                let tip = l * l / 2.0 / h;
                // Where the outer edges meet the point, or the cut across it.
                let cut = |e: (f32, f32)| {
                    let e0 = (e.0 * mx + e.1 * my) / h;
                    let s = if tip > 5.0 * l { (5.0 * l - e0) / (tip - e0) } else { 1.0 };
                    let r = (tip * mx / h - e.0, tip * my / h - e.1);
                    (v.0 + e.0 + r.0 * s, v.1 + e.1 + r.1 * s)
                };
                o.push([v, (v.0 + a.0, v.1 + a.1), cut(a), cut(b), (v.0 + b.0, v.1 + b.1)]);
            }
        }
        prev = (dx, dy);
        let (nx, ny) = (-dy * l / 2.0, dx * l / 2.0);
        let mut a = 0.0;
        while a < n {
            let b = if t < on { (a + on - t).min(n) } else { (a + on + off - t).min(n) };
            if t < on && b > a {
                let f = |v: f32, s: f32| (q[0].0 + dx * v + nx * s, q[0].1 + dy * v + ny * s);
                o.push([f(a, 1.0), f(b, 1.0), f(b, -1.0), f(a, -1.0), f(a, -1.0)]);
            }
            t += b - a;
            if t >= on + off - 1e-4 {
                t = 0.0;
            }
            a = if b > a { b } else { n };
        }
    }
    o
}

/// Chart scale: maximum, its label, height of the reference line in percent and its label.
pub type Scale = (f32, &'static str, i32, &'static str);
const KB: f32 = 1024.0;
pub const DISK: [Scale; 10] = [
    (100.0 * KB, "100 KB/s", 0, ""),
    (500.0 * KB, "500 KB/s", 90, "450 KB/s"),
    (KB * KB, "1 MB/s", 80, "800 KB/s"),
    (10.0 * KB * KB, "10 MB/s", 70, "7 MB/s"),
    (100.0 * KB * KB, "100 MB/s", 60, "60 MB/s"),
    (250.0 * KB * KB, "250 MB/s", 50, "125 MB/s"),
    (500.0 * KB * KB, "500 MB/s", 40, "200 MB/s"),
    (KB * KB * KB, "1 GB/s", 30, "300 MB/s"),
    (10.0 * KB * KB * KB, "10 GB/s", 20, "2 GB/s"),
    (100.0 * KB * KB * KB, "100 GB/s", 10, "10 GB/s"),
];
pub const NET: [Scale; 13] = [
    (100e3, "100 Kbps", 0, ""),
    (500e3, "500 Kbps", 90, "450 Kbps"),
    (1e6, "1 Mbps", 80, "800 Kbps"),
    (5e6, "5 Mbps", 75, "3.6 Mbps"),
    (11e6, "11 Mbps", 70, "7.7 Mbps"),
    (26e6, "26 Mbps", 65, "17 Mbps"),
    (54e6, "54 Mbps", 60, "32 Mbps"),
    (100e6, "100 Mbps", 50, "50 Mbps"),
    (250e6, "250 Mbps", 45, "113 Mbps"),
    (500e6, "500 Mbps", 40, "200 Mbps"),
    (1e9, "1 Gbps", 30, "300 Mbps"),
    (10e9, "10 Gbps", 20, "2 Gbps"),
    (100e9, "100 Gbps", 10, "10 Gbps"),
];

/// Smallest scale holding `m`.
pub fn pick(t: &[Scale], m: f32) -> &Scale {
    t.iter().find(|v| m <= v.0).unwrap_or(&t[t.len() - 1])
}

type P2 = (f32, f32);
/// Coverage the way GDI+ antialiases: 8x4 samples per pixel, one bit each.
struct Ras {
    w: i32,
    h: i32,
    m: Vec<u32>,
}
impl Ras {
    fn new(w: i32, h: i32) -> Ras {
        Ras { w, h, m: vec![0; (w * h) as usize] }
    }
    fn poly(&mut self, p: &[P2]) {
        const E: f32 = 1e-4;
        let (lo, hi) = p.iter().fold((f32::MAX, f32::MIN), |a, q| (a.0.min(q.1), a.1.max(q.1)));
        let mut xs = Vec::new();
        for y in ((lo * 4.0 - E).ceil() as i32).max(-2)..((hi * 4.0 - E).ceil() as i32).min(self.h * 4 - 2) {
            let f = y as f32;
            xs.clear();
            for (i, &(x0, y0)) in p.iter().enumerate() {
                let (x1, y1) = p[(i + 1) % p.len()];
                if (y0 * 4.0 <= f + E) != (y1 * 4.0 <= f + E) {
                    xs.push((x0 + (x1 - x0) * (f / 4.0 - y0) / (y1 - y0)) * 8.0);
                }
            }
            xs.sort_by(f32::total_cmp);
            for s in xs.chunks_exact(2) {
                for x in ((s[0] - E).ceil() as i32).max(-4)..((s[1] - E).ceil() as i32).min(self.w * 8 - 4) {
                    self.m[((y + 2) / 4 * self.w + (x + 4) / 8) as usize] |= 1 << ((y + 2) % 4 * 8 + (x + 4) % 8);
                }
            }
        }
    }
    /// One segment of a solid hairline: a diamond swept from a to b.
    fn line(&mut self, a: P2, b: P2) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        if dy.abs() >= dx.abs() {
            let s = 0.5f32.copysign(dy);
            self.poly(&[(a.0 - 0.5, a.1), (a.0, a.1 - s), (a.0 + 0.5, a.1), (b.0 + 0.5, b.1), (b.0, b.1 + s), (b.0 - 0.5, b.1)]);
        } else {
            let s = 0.5f32.copysign(dx);
            self.poly(&[(a.0, a.1 - 0.5), (a.0 - s, a.1), (a.0, a.1 + 0.5), (b.0, b.1 + 0.5), (b.0 + s, b.1), (b.0, b.1 - 0.5)]);
        }
    }
    /// A dotted hairline, one unit on and one off along the path, with mitred bends.
    fn dots(&mut self, p: &[P2]) {
        let (mut on, mut left) = (true, 1.0);
        let mut last: Option<P2> = None;
        for s in p.windows(2) {
            let (a, b) = (s[0], s[1]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l = dx.hypot(dy);
            if l == 0.0 {
                continue;
            }
            let (ux, uy) = (dx / l, dy / l);
            let mut t = 0.0;
            while t < l {
                let e = l.min(t + left);
                if on {
                    if let Some(v) = last.filter(|_| t == 0.0) {
                        self.miter(a, v, (ux, uy));
                    }
                    let (nx, ny) = (-uy / 2.0, ux / 2.0);
                    let at = |k: f32, s: f32| (a.0 + ux * k + nx * s, a.1 + uy * k + ny * s);
                    self.poly(&[at(t, 1.0), at(e, 1.0), at(e, -1.0), at(t, -1.0)]);
                }
                left -= e - t;
                last = None;
                if left < 1e-5 {
                    (on, left) = (!on, 1.0);
                } else if on {
                    last = Some((ux, uy));
                }
                t = e;
            }
        }
    }
    /// The outer wedge where direction u turns into v at b, cut at ten half widths.
    fn miter(&mut self, b: P2, u: P2, v: P2) {
        let cr = u.0 * v.1 - u.1 * v.0;
        let k = 1.0 + u.0 * v.0 + u.1 * v.1;
        if cr.abs() < 1e-6 || k < 1e-6 {
            return;
        }
        let s = -0.5f32.copysign(cr);
        let (p, q) = ((-u.1 * s, u.0 * s), (-v.1 * s, v.0 * s));
        let n = ((p.0 + q.0) / k, (p.1 + q.1) / k);
        let l = n.0.hypot(n.1);
        let j = (p.0 * n.0 + p.1 * n.1) / l;
        let f = if l > 5.0 { (5.0 - j) / (l - j) } else { 1.0 };
        let c = |e: P2| (b.0 + e.0 + (n.0 - e.0) * f, b.1 + e.1 + (n.1 - e.1) * f);
        self.poly(&[b, (b.0 + p.0, b.1 + p.1), c(p), c(q), (b.0 + q.0, b.1 + q.1)]);
    }
    fn paint(&self, cv: &mut Canvas, x: i32, y: i32, c: Color) {
        for (i, m) in self.m.iter().enumerate().filter(|m| *m.1 != 0) {
            cv.px(x + i as i32 % self.w, y + i as i32 / self.w, c, m.count_ones() as f32 / 32.0);
        }
    }
}

/// The sidebar's graph: 60 whole-pixel points, no grid. Missing history counts
/// as zero, and the last row and column are left to the frame.
fn mini_chart(cx: &mut Cx, r: Rect, series: &[Series], max: f32, col: Chart, mark: i32) {
    if r.w < 4 || r.h < 4 || !cx.cv.visible(r) {
        return;
    }
    let th = cx.th;
    let (w, h) = (r.w - 1, r.h - 1);
    cx.cv.fill(r, th.side_chart);
    cx.cv.frame(r, 1, th.border);
    for (x, y, a) in [(r.x, r.y, 0.094), (r.x + w, r.y, 0.094), (r.x, r.y + h, 0.036), (r.x + w, r.y + h, 0.036)] {
        cx.cv.fill(Rect::new(x, y, 1, 1), Color::rgb(0xffffff).alpha(a));
    }
    if mark > 0 {
        let y = (h - (mark as f32 * h as f32 / 100.0 + 0.5) as i32) as f32;
        let mut g = Ras::new(w, h);
        g.line((1.0, y), ((w - 1) as f32, y));
        g.paint(cx.cv, r.x, r.y, col.line);
    }
    for s in series {
        let mut p: Vec<P2> = (0..60).map(|i| {
            let v = (s.0.ago(59 - i).unwrap_or(0.0) / max).clamp(0.0, 1.0);
            ((i as f32 * w as f32 / 59.0 + 0.5).floor(), (h - (v * h as f32) as i32) as f32)
        }).collect();
        let mut g = Ras::new(w, h);
        if s.1 {
            g.dots(&p);
        } else {
            p.extend([(w as f32, h as f32), (0.0, h as f32)]);
            g.poly(&p);
            g.paint(cx.cv, r.x, r.y, col.fill.alpha(if th.dark { 0.4 } else { 0.302 }));
            g = Ras::new(w, h);
            for i in 0..p.len() {
                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                if a != b {
                    g.line(a, b);
                }
            }
        }
        g.paint(cx.cv, r.x, r.y, col.line);
    }
}

/// A sidebar line is several text elements, each with its own left padding.
fn pieces(l: &str) -> Vec<(i32, &str)> {
    if let Some(i) = l.find("R: ").filter(|_| l.starts_with("S: ")) {
        return vec![(1, &l[..3]), (1, &l[3..i]), (1, &l[i..i + 3]), (1, &l[i + 3..])];
    }
    match l.split_once("% ") {
        Some((a, b)) => vec![(1, &l[..a.len() + 1]), (5, b)],
        None => vec![(1, l)],
    }
}

/// "Hide graphs" icon: a ringed disc from a 16 px picture squeezed into 11 rows.
fn dot(cx: &mut Cx, x: i32, y: i32, c: Color, fill: f32) {
    let (w, h) = (cx.d(16), cx.d(11));
    for j in 0..h {
        for i in 0..w {
            let d = ((i * 16 / w) as f32 - 7.5).hypot((j * 16 / h) as f32 - 6.5);
            let disc = (6.5 - d).clamp(0.0, 1.0);
            cx.cv.px(x + i, y + j, c, (7.5 - d).clamp(0.0, 1.0) - disc * (1.0 - fill));
        }
    }
}

pub fn resources(p: &Perf) -> Vec<Res> {
    let mut v = vec![Res::Cpu, Res::Mem];
    v.extend(p.disks.iter().map(|d| Res::Disk(d.index)));
    v.extend(p.nets.iter().map(|n| Res::Net(n.luid)));
    v.extend(p.gpus.iter().map(|g| Res::Gpu(g.luid)));
    v
}

impl PerfUi {
    pub fn new() -> PerfUi {
        PerfUi { sel: Res::Cpu, side_w: 218, side_scroll: 0, scroll: 0, summary: 0, hover: PHit::None, engines: [0; 4], engines_for: 0, zones: Vec::new(), tips: Vec::new(), rect: Rect::default(), content_h: 0, focus: None, dots: false, scale: 1.0, level: Vec::new() }
    }
    pub fn hit(&self, x: i32, y: i32) -> PHit {
        self.zones.iter().rev().find(|z| z.0.has(x, y)).map_or(PHit::None, |z| z.1)
    }
    pub fn tip(&self, x: i32, y: i32) -> Option<&str> {
        self.tips.iter().rev().find(|z| z.0.has(x, y)).map(|z| z.1.as_str())
    }
    pub fn wheel(&mut self, x: i32, dy: i32, s: f32, p: &Perf) {
        if self.summary == 2 || x < self.rect.x + (self.side_w as f32 * s) as i32 && self.summary == 0 {
            let tot = self.side_total(p, s);
            self.side_scroll = (self.side_scroll - dy).min(tot - self.side_view(s)).max(0);
        } else {
            self.scroll = (self.scroll - dy).min(self.content_h - self.rect.h).max(0);
        }
    }
    /// The rows on show with their index in `resources`. Graphs leave no room for
    /// adapters that are not connected.
    fn rows(&self, p: &Perf) -> Vec<(usize, Res)> {
        let off = |r: &Res| !self.dots && p.nets.iter().any(|n| !n.up && *r == Res::Net(n.luid));
        resources(p).into_iter().enumerate().filter(|(_, r)| !off(r)).collect()
    }
    fn item_h(&self, r: &Res) -> i32 {
        match r {
            Res::Cpu | Res::Mem if self.dots => 51,
            Res::Cpu | Res::Mem => 60,
            _ => 66,
        }
    }
    fn side_total(&self, p: &Perf, s: f32) -> i32 {
        self.rows(p).iter().map(|r| (self.item_h(&r.1) as f32 * s).round() as i32).sum()
    }
    /// The list starts 7 px down the page.
    fn side_view(&self, s: f32) -> i32 {
        self.rect.h - (7.0 * s).round() as i32
    }
    /// Arrows move the focus; Enter selects.
    pub fn step(&mut self, p: &Perf, d: i32) {
        let v = self.rows(p);
        let from = self.focus.filter(|_| FOCUS.with(|f| f.get())).unwrap_or(self.sel);
        let i = v.iter().position(|r| r.1 == from).unwrap_or(0) as i32;
        let i = (i + d).clamp(0, v.len() as i32 - 1) as usize;
        self.focus = Some(v[i].1);
        FOCUS.with(|f| f.set(true));
        let s = self.scale;
        let h = |r: &(usize, Res)| (self.item_h(&r.1) as f32 * s).round() as i32;
        let top: i32 = v[..i].iter().map(h).sum();
        self.side_scroll = self.side_scroll.min(top).max(top + h(&v[i]) - self.side_view(s));
    }
    pub fn enter(&mut self) {
        if let Some(r) = self.focus.filter(|_| FOCUS.with(|f| f.get())) {
            self.sel = r;
            self.scroll = 0;
        }
    }

    pub fn paint(&mut self, cx: &mut Cx, r: Rect, p: &Perf, st: &Settings) {
        self.rect = r;
        self.zones.clear();
        self.tips.clear();
        cx.cv.fill(r, cx.th.bg);
        if !resources(p).contains(&self.sel) {
            self.sel = Res::Cpu;
        }
        (self.dots, self.scale) = (st.side_graphs == 0, cx.s);
        if let Some(n) = p.nets.iter().find(|n| n.up).filter(|_| !self.rows(p).iter().any(|r| r.1 == self.sel)) {
            self.sel = Res::Net(n.luid);
        }
        let sw = cx.d(self.side_w);
        match self.summary {
            1 => self.pane(cx, r, p, st, true),
            2 => self.side(cx, r, p),
            _ => {
                let side = Rect::new(r.x, r.y, sw, r.h);
                self.side(cx, side, p);
                let pane = Rect::new(r.x + sw, r.y, r.w - sw, r.h);
                self.pane(cx, pane, p, st, false);
                self.zones.push((Rect::new(r.x + sw - cx.d(8), r.y, cx.d(8), r.h), PHit::Splitter));
            }
        }
    }

    fn side(&mut self, cx: &mut Cx, r: Rect, p: &Perf) {
        let th = cx.th;
        self.zones.push((r, PHit::SideBg));
        let r = Rect::new(r.x, r.y + cx.d(7), r.w - if self.summary == 2 { 0 } else { cx.d(8) }, self.side_view(cx.s));
        let tot = self.side_total(p, cx.s);
        let bar = if tot > r.h { cx.d(17) } else { 0 };
        self.side_scroll = self.side_scroll.min(tot - r.h).max(0);
        let mut y = r.y - self.side_scroll;
        for (i, res) in self.rows(p) {
            let h = cx.d(self.item_h(&res));
            let q = Rect::new(r.x + cx.d(3), y, r.w - cx.d(5) - bar, h);
            y += h;
            if q.b() <= r.y || q.y >= r.b() {
                continue;
            }
            self.zones.push((q.inter(&r), PHit::Side(i)));
            if !cx.cv.visible(q) {
                continue;
            }
            let key = self.focus == Some(res) && FOCUS.with(|f| f.get());
            let lit = key || self.hover == PHit::Side(i) || self.sel == res;
            cx.cv.with_clip(r, |cv| {
                let mut c = Cx { cv, tx: cx.tx, th, s: cx.s, icons: cx.icons, ipx: cx.ipx };
                let cx = &mut c;
                if lit {
                    cx.cv.fill(q, th.side_sel);
                }
                if key {
                    cx.cv.frame(q, 1, th.rule);
                }
                let mut x = q.x + cx.d(10);
                let y = q.y + cx.d(10);
                if self.dots {
                    let i = match res {
                        Res::Cpu => 0,
                        Res::Mem => 1,
                        Res::Disk(_) => 2,
                        Res::Net(l) if p.nets.iter().any(|n| n.luid == l && !n.up) => 5,
                        Res::Net(_) => 3,
                        Res::Gpu(_) => 4,
                    };
                    dot(cx, x, y, th.dots[i], [0.4, 0.3, 0.3, 0.3, 0.4, 0.0][i]);
                    x += cx.d(32);
                } else {
                    let g = Rect::new(x, y, cx.d(60), q.h - cx.d(20));
                    match res {
                        Res::Cpu => mini_chart(cx, g, &[Series(&p.cpu.hist, false, true)], 100.0, th.cpu, 0),
                        Res::Mem => mini_chart(cx, g, &[Series(&p.mem.hist, false, true)], p.mem.total as f32, th.mem, 0),
                        Res::Disk(d) => {
                            if let Some(d) = p.disks.iter().find(|x| x.index == d) {
                                mini_chart(cx, g, &[Series(&d.h_active, false, true)], 100.0, th.disk, 0);
                            }
                        }
                        Res::Net(l) => {
                            if let Some(n) = p.nets.iter().find(|n| n.luid == l) {
                                let &(m, _, mark, _) = pick(&NET, n.h_send.max().max(n.h_recv.max()));
                                mini_chart(cx, g, &[Series(&n.h_recv, false, true), Series(&n.h_send, true, false)], m, th.net, mark);
                            }
                        }
                        Res::Gpu(l) => {
                            if let Some(d) = p.gpus.iter().find(|x| x.luid == l) {
                                mini_chart(cx, g, &[Series(&d.hist, false, true)], 100.0, th.gpu, 0);
                            }
                        }
                    }
                    x += cx.d(70);
                }
                let (title, lines) = side_text(p, &res);
                let w = q.r() - x;
                let mut ty = q.y + cx.d(5);
                cx.tx.draw(cx.cv, Rect::new(x, ty, w, cx.d(21)), &title, font::UI16, th.cell, Al::L);
                ty += cx.d(21);
                for l in lines {
                    let mut tx = x;
                    for (gap, s) in pieces(&l) {
                        tx += cx.d(gap);
                        cx.tx.draw(cx.cv, Rect::new(tx, ty + cx.d(1), x + w - tx, cx.d(15)), s, font::UI, th.dim, Al::L);
                        tx += cx.tx.width(s, font::UI).ceil() as i32;
                    }
                    ty += cx.d(15);
                }
            });
        }
        if bar > 0 {
            let t = Rect::new(r.r() - bar, r.y, bar, r.h);
            cx.cv.fill(t, th.scroll_track);
            let room = r.h - 2 * bar;
            let h = (room as i64 * r.h as i64 / tot as i64) as i32;
            let y = t.y + bar + ((room - h) as i64 * self.side_scroll as i64 / (tot - r.h) as i64) as i32;
            bar_thumb(cx, Rect::new(t.x, y, bar + 1, h), false, false, 3);
        }
    }

    fn pick_engines(&mut self, g: &Gpu) {
        if self.engines_for != g.luid {
            self.engines_for = g.luid;
            self.engines = [0, 1, 2, 3];
        }
    }
    /// Least height of the resource's graphs with their captions, in dp.
    fn chart_min(&self, p: &Perf, st: &Settings) -> i32 {
        match self.sel {
            Res::Cpu if st.cpu_graph != 0 => {
                let n = if st.cpu_graph == 2 { p.cpu.nodes.len() } else { p.cpu.per.len() }.max(1);
                if n >= HEAT { 180 } else { 27 + 80 * grid(n as i32).0 }
            }
            Res::Cpu | Res::Net(_) => 111,
            Res::Mem => 201,
            Res::Disk(_) => 215,
            Res::Gpu(l) => p.gpus.iter().find(|g| g.luid == l).map_or(111, |g| {
                let top = if st.gpu_single != 0 || g.engines.len() < 2 { 96 } else if g.engines.len() < 4 { 100 } else { 200 };
                top + 10 + if g.ded_total > 0 { 174 } else { 87 }
            }),
        }
    }

    fn pane(&mut self, cx: &mut Cx, r: Rect, p: &Perf, st: &Settings, graph_only: bool) {
        let th = cx.th;
        self.zones.push((r, PHit::Pane));
        let mut inf = info(p, &self.sel, st);
        // The markup stacks a GPU's figures in two columns, everything else in rows.
        let gpu = matches!(self.sel, Res::Gpu(_));
        if gpu {
            let mut left = vec![];
            let mut right = vec![];
            for row in inf.dynamic.drain(..) {
                let mut row = row.into_iter();
                left.extend(row.next().filter(|f| !f.0.is_empty()));
                right.extend(row);
            }
            inf.dynamic = vec![left, right];
        }
        let mut figs = vec![];
        let (mut dyn_w, mut rows) = (0, 0);
        for (i, line) in inf.dynamic.iter().enumerate() {
            let mut at = if gpu { dyn_w } else { 0 };
            let from = at;
            for (k, (l, v, lg)) in line.iter().enumerate() {
                let w = cx.tx.width(l, font::UI).max(cx.tx.width(v, font::UI_DATA)).ceil() as i32;
                let lead = if *lg > 0 { cx.d(8) } else { 0 };
                if gpu {
                    at = from + if i > 0 { cx.d(20) } else { 0 };
                } else if k > 0 {
                    at += cx.d(20);
                }
                figs.push((at, if gpu { k } else { i } as i32, l, v, *lg));
                at += lead + w;
                dyn_w = dyn_w.max(at);
                rows = rows.max(if gpu { k } else { i } as i32 + 1);
            }
        }
        // Labels the markup keeps in the column even while they are hidden set its width too.
        let hidden: &[&str] = match self.sel {
            Res::Cpu => &["Host logical processors:"],
            Res::Mem => &["Maximum memory:"],
            Res::Net(_) => &["Connection type:", "Signal strength:"],
            Res::Gpu(_) => &["Hardware reserved memory:"],
            _ => &[],
        };
        let lw = inf.stat.iter().map(|s| s.0).chain(hidden.iter().copied()).map(|s| cx.tx.width(s, font::UI).ceil() as i32).max().unwrap_or(0) + cx.d(10);
        let info_h = if graph_only { 0 } else { (rows * cx.d(51) - cx.d(8)).max(inf.stat.len() as i32 * cx.d(18)) };
        // The real client area ends a pixel short of the window's right and bottom edges.
        let edge = cx.d(1);
        let fixed = cx.d(10 + 38 + 5 + 10 + 20) + edge + info_h;
        let ch = (r.h - fixed).max(cx.d(self.chart_min(p, st)));
        self.content_h = fixed + ch;
        self.scroll = self.scroll.min(self.content_h - r.h).max(0);
        let bar = if self.content_h > r.h { cx.d(17) } else { 0 };
        let x = r.x + cx.d(17);
        // Below 402 the real one scrolls sideways; here the graphs just get narrower.
        let w = (r.w - cx.d(17 + 24) - edge - bar).max(cx.d(160));
        let mut y = r.y + cx.d(10) - self.scroll;
        cx.cv.with_clip(r, |cv| {
            let mut c = Cx { cv, tx: cx.tx, th, s: cx.s, icons: cx.icons, ipx: cx.ipx };
            let cx = &mut c;
            let base = y + cx.d(31);
            let tw = cx.tx.width(&inf.title, font::UI_TITLE).ceil() as i32 + cx.d(15);
            cx.tx.draw_at(cx.cv, Rect::new(x, y, w, cx.d(38)), base, &inf.title, font::UI_TITLE, th.cell, Al::L);
            cx.tx.draw_at(cx.cv, Rect::new(x + tw, y, w - tw, cx.d(38)), base, &inf.name, font::UI16, th.cell, Al::R);
            y += cx.d(38 + 5);
            let x = x + cx.d(2);
            self.charts(cx, Rect::new(x, y, w - cx.d(2), ch), p, st);
            if graph_only {
                return;
            }
            y += ch + cx.d(10);
            for (dx, row, l, v, lg) in figs {
                let (mut dx, dy) = (x + dx, y + row * cx.d(51));
                if lg > 0 {
                    let col = match self.sel { Res::Disk(_) => th.disk, Res::Net(_) => th.net, _ => th.cpu };
                    let b = Rect::new(dx, dy + cx.d(3), cx.d(2), cx.d(39));
                    if lg == 1 {
                        cx.cv.fill(b, col.line);
                    } else {
                        let n = cx.d(3);
                        for k in (0..b.h).step_by(2 * n as usize) {
                            cx.cv.fill(Rect::new(b.x, b.y + k, b.w, n.min(b.h - k)), col.line);
                        }
                    }
                    dx += cx.d(8);
                }
                text(cx, Rect::new(dx, dy, r.r() - dx, cx.d(15)), l, font::UI, th.label, Al::L);
                text(cx, Rect::new(dx, dy + cx.d(15), r.r() - dx, cx.d(28)), v, font::UI_DATA, th.cell, Al::L);
            }
            let sx = x + dyn_w + cx.d(12);
            let mut sy = y;
            for (l, v) in &inf.stat {
                text(cx, Rect::new(sx, sy, lw, cx.d(15)), l, font::UI, th.label, Al::L);
                text(cx, Rect::new(sx + lw, sy, r.r() - bar - sx - lw, cx.d(15)), v, font::UI, th.cell, Al::L);
                if *l == "Slots used:" && !p.mem.slot_info.is_empty() {
                    self.tips.push((Rect::new(sx, sy, lw + cx.d(80), cx.d(15)), slots_tip(&p.mem)));
                }
                sy += cx.d(18);
            }
        });
        if bar > 0 {
            let track = Rect::new(r.r() - bar, r.y, bar, r.h);
            let m = cx.d(4);
            let h = (r.h * (r.h - 2 * m) / self.content_h).max(cx.d(30));
            let ty = r.y + m + (r.h - 2 * m - h) * self.scroll / (self.content_h - r.h).max(1);
            cx.cv.fill(track, th.scroll_track);
            self.zones.push((track, PHit::Bar));
            bar_thumb(cx, Rect::new(track.x, ty, track.w, h), false, self.hover == PHit::Bar, 4);
        }
    }

    /// header row / chart / footer row
    fn framed(&mut self, cx: &mut Cx, r: Rect, head: (&str, &str), foot: Option<(&str, &str)>, series: &[Series], max: f32, mark: Option<(i32, &str)>, col: Chart, ticks: u32) {
        caption(cx, r, r.y, head);
        let (hh, fh) = (cx.d(16), if foot.is_some() { cx.d(15) } else { 0 });
        let c = Rect::new(r.x, r.y + hh, r.w, r.h - hh - fh);
        graph(cx, c, series, max, mark, col, ticks, false);
        self.zones.push((c, PHit::Chart));
        if let Some(f) = foot {
            caption(cx, r, c.b() + cx.d(2), f);
        }
    }
    /// Chart of two transfer rates on the system's ladder of scales.
    fn rates(&mut self, cx: &mut Cx, r: Rect, name: &str, foot: (&str, &str), a: &Hist, b: &Hist, list: &[Scale], col: Chart, ticks: u32, st: &Settings) {
        let i = self.level.iter().position(|l| l.0 == self.sel);
        let k = scale(list, i.map(|i| (self.level[i].1, self.level[i].2)), a.max().max(b.max()), ticks, st);
        match i {
            Some(i) => self.level[i] = (self.sel, k, ticks),
            None => self.level.push((self.sel, k, ticks)),
        }
        let (max, top, pct, s) = list[k];
        self.framed(cx, r, (name, top), Some(foot), &[Series(a, false, true), Series(b, true, false)], max, (pct > 0).then_some((pct, s)), col, ticks);
    }

    fn charts(&mut self, cx: &mut Cx, r: Rect, p: &Perf, st: &Settings) {
        let th = cx.th;
        let foot = (span(st), "0");
        let t = p.ticks;
        match self.sel {
            Res::Cpu => {
                let c = &p.cpu;
                let k = st.kernel != 0;
                if st.cpu_graph == 0 || c.per.is_empty() {
                    let s = [Series(&c.hist, false, true), Series(&c.khist, true, true)];
                    self.framed(cx, r, ("% Utilization", "100%"), Some(foot), &s[..1 + k as usize], 100.0, None, th.cpu, t);
                    return;
                }
                let over = ["% Utilization over 30 seconds", "% Utilization over 60 seconds", "% Utilization over 4 minutes", "% Utilization (Paused)"][st.speed.min(3) as usize];
                let numa = st.cpu_graph == 2;
                let cells: Vec<(Hist, Hist)> = if numa {
                    (0..c.nodes.len().max(1) as u32)
                        .map(|k| {
                            let m: Vec<usize> = (0..c.per.len()).filter(|&i| c.node_of.get(i).copied().unwrap_or(0) == k).collect();
                            (avg(c, &m, false), avg(c, &m, true))
                        })
                        .collect()
                } else {
                    c.per.iter().map(|h| (h.0.clone(), h.1.clone())).collect()
                };
                let n = cells.len() as i32;
                if !numa && cells.len() >= HEAT {
                    caption(cx, r, r.y, ("Logical processors", ""));
                    let b = Rect::new(r.x, r.y + cx.d(16), r.w, r.h - cx.d(16));
                    heat(cx, b, &cells, k);
                    self.zones.push((b, PHit::Chart));
                    return;
                }
                caption(cx, r.inset(cx.d(2), 0, cx.d(2), 0), r.y, (over, "100%"));
                let g = r.inset(0, cx.d(14), 0, cx.d(13));
                let (rows, cols) = grid(n);
                for (i, (h, kh)) in cells.iter().enumerate() {
                    let q = cell(g, i as i32, rows, cols, cx.d(2));
                    let s = [Series(h, false, true), Series(kh, true, true)];
                    graph(cx, q, &s[..1 + k as usize], 100.0, None, th.cpu, t, false);
                }
                self.zones.push((g, PHit::Chart));
            }
            Res::Mem => {
                let m = &p.mem;
                let c = Rect::new(r.x, r.y, r.w, r.h - cx.d(90));
                self.framed(cx, c, ("Memory usage", &size(m.total)), Some(foot), &[Series(&m.hist, false, true)], m.total as f32, None, th.mem, t);
                caption(cx, r, c.b() + cx.d(6), ("Memory composition", ""));
                let b = Rect::new(r.x, c.b() + cx.d(24), r.w, cx.d(52));
                let l = cx.d(1).max(1);
                let tot = (m.in_use + m.modified + m.standby + m.free).max(1) as f64;
                let mb = |v: u64| commas(v >> 20);
                let segs = [
                    (m.in_use, true, in_use_tip(m)),
                    (m.modified, true, format!("Modified ({} MB)\nMemory whose contents must be written to disk before it can be used for another purpose", mb(m.modified))),
                    (m.standby, false, format!("Standby ({} MB)\nMemory that contains cached data and code that is not actively in use", mb(m.standby))),
                    (m.free, false, format!("Free ({} MB)\nMemory that is not currently in use, and that will be repurposed first when processes, drivers, or the operating system need more memory", mb(m.free))),
                ];
                let inner = b.inset(l, l, l, l);
                let mut sum = 0;
                for (i, (v, tint, tip)) in segs.into_iter().enumerate() {
                    let at = |v: u64| inner.x + (inner.w as f64 * v as f64 / tot) as i32;
                    let q = Rect::new(at(sum), inner.y, at(sum + v) - at(sum), inner.h);
                    sum += v;
                    if q.w < 1 {
                        continue;
                    }
                    if tint {
                        cx.cv.fill(q, th.mem.fill.alpha(if th.dark { 0.4 } else { 77.0 / 255.0 }));
                    }
                    if i > 0 {
                        cx.cv.fill(Rect::new(q.x, q.y, l, q.h), th.mem.line);
                    }
                    self.tips.push((q, tip));
                }
                cx.cv.frame(b, l, th.mem.line);
            }
            Res::Disk(i) => {
                let Some(d) = p.disks.iter().find(|d| d.index == i) else { return };
                let h = cx.d(16 + 67 + 15);
                let c = Rect::new(r.x, r.y, r.w, r.h - h - cx.d(6));
                self.framed(cx, c, ("Active time", "100%"), Some(foot), &[Series(&d.h_active, false, true)], 100.0, None, th.disk, t);
                self.rates(cx, Rect::new(r.x, r.b() - h, r.w, h), "Disk transfer rate", foot, &d.h_read, &d.h_write, &DISK, th.disk, t, st);
            }
            Res::Net(l) => {
                let Some(n) = p.nets.iter().find(|n| n.luid == l) else { return };
                self.rates(cx, r, "Throughput", foot, &n.h_recv, &n.h_send, &NET, th.net, t, st);
            }
            Res::Gpu(l) => {
                let Some(g) = p.gpus.iter().find(|g| g.luid == l) else { return };
                self.pick_engines(g);
                let memn = if g.ded_total > 0 { 2 } else { 1 };
                let two = cx.d(2);
                let mh = cx.d(2 + 16 + 67 + 2);
                let top = Rect::new(r.x, r.y, r.w, r.h - memn * mh - cx.d(10));
                let single = st.gpu_single != 0;
                let (rows, cols) = if single || g.engines.len() < 2 { (1, 1) } else if g.engines.len() < 4 { (1, 2) } else { (2, 2) };
                for k in 0..(rows * cols) as usize {
                    let q = cell(top, k as i32, rows, cols, if single { 0 } else { two });
                    let Some(e) = g.engines.get(self.engines[k]) else { continue };
                    let ew = cx.d(13) + cx.tx.width(&e.name, font::UI_SMALL).ceil() as i32;
                    caption(cx, q.inset(cx.d(13), 0, 0, 0), q.y, (&e.name, &format!("{:.0}%", e.util)));
                    chevron(cx, q.x + cx.d(3), q.y + cx.d(5));
                    let c = q.inset(two, cx.d(16) + two, two, two);
                    graph(cx, c, &[Series(&e.hist, false, true)], 100.0, None, th.gpu, t, false);
                    self.zones.push((c, PHit::Chart));
                    self.zones.push((Rect::new(q.x, q.y, ew, cx.d(16)), PHit::Engine(k)));
                }
                let mut y = top.b() + cx.d(5);
                let mut mem = |s: &mut Self, name: &str, h: &Hist, tot: u64| {
                    let q = Rect::new(r.x, y, r.w, mh).inset(two, two, two, two);
                    s.framed(cx, q, (name, &size(tot)), None, &[Series(h, false, true)], tot.max(1) as f32, None, th.gpu, t);
                    y += mh;
                };
                let (a, b) = if g.npu { ("Dedicated memory usage", "Shared memory usage") } else { ("Dedicated GPU memory usage", "Shared GPU memory usage") };
                if memn == 2 {
                    mem(self, a, &g.h_ded, g.ded_total);
                }
                mem(self, b, &g.h_shared, g.shared_total);
            }
        }
    }
    /// Text put on the clipboard by Copy.
    pub fn report(&self, p: &Perf, st: &Settings) -> String {
        let i = info(p, &self.sel, st);
        let mut s = format!("{}\r\n\r\n", i.title);
        if !i.name.is_empty() {
            s += &format!("\t{}\r\n\r\n", i.name);
        }
        for (l, v) in i.stat.iter().filter(|x| x.0 != "Signal strength:") {
            let base = p.disks.iter().find(|d| self.sel == Res::Disk(d.index) && *l == "Type:");
            s += &format!("\t{l}\t{}\r\n", base.map_or(v.as_str(), |d| d.base));
        }
        if !matches!(self.sel, Res::Net(_)) {
            s += "\r\n";
        }
        // Not the order on screen
        let order: &[&str] = match self.sel {
            Res::Cpu => &["Utilization", "Speed", "Up time", "Processes", "Threads", "Handles"],
            Res::Mem => &["Available", "Cached", "Committed", "Paged pool", "Non-paged pool", "In use (Compressed)"],
            Res::Disk(_) => &["Read speed", "Write speed", "Active time", "Average response time"],
            Res::Net(_) => &["Receive", "Send"],
            Res::Gpu(_) => &["Utilization", "Dedicated GPU memory", "Dedicated memory", "Shared GPU memory", "Shared memory", "GPU Memory", "Total memory"],
        };
        for (l, v, _) in order.iter().filter_map(|o| i.dynamic.iter().flatten().find(|d| d.0 == *o)) {
            s += &format!("\t{l}\t{v}\r\n");
        }
        s
    }
}

fn avg(c: &Cpu, m: &[usize], k: bool) -> Hist {
    let mut h = Hist::default();
    let n = m.iter().map(|&i| c.per[i].0.len).min().unwrap_or(0);
    for a in (0..n).rev() {
        let s: f32 = m.iter().filter_map(|&i| if k { c.per[i].1.ago(a) } else { c.per[i].0.ago(a) }).sum();
        h.push(s / m.len().max(1) as f32);
    }
    h
}
/// From this many logical processors on the graphs become a heat map.
const HEAT: usize = 64;

/// Single line, top aligned with the font's integer GDI ascent.
fn text(cx: &mut Cx, r: Rect, s: &str, f: Font, c: Color, al: Al) {
    let asc = match f.px as i32 { 20 => 23, v => v };
    cx.tx.draw_at(cx.cv, r, r.y + cx.d(asc), s, f, c, al);
}
/// The small texts over the left and right end of a chart, or under them.
fn caption(cx: &mut Cx, r: Rect, y: i32, (a, b): (&str, &str)) {
    let c = cx.th.label;
    let w = if b.is_empty() { 0 } else { cx.tx.width(b, font::UI_SMALL).ceil() as i32 };
    text(cx, Rect::new(r.x, y, r.w - w, cx.d(13)), a, font::UI_SMALL, c, Al::L);
    text(cx, Rect::new(r.x, y, r.w, cx.d(13)), b, font::UI_SMALL, c, Al::R);
}
fn cell(r: Rect, i: i32, rows: i32, cols: i32, pad: i32) -> Rect {
    let (a, b) = (i % cols, i / cols);
    let (x, y) = (r.w * a / cols, r.h * b / rows);
    Rect::new(r.x + x, r.y + y, r.w * (a + 1) / cols - x, r.h * (b + 1) / rows - y).inset(pad, pad, pad, pad)
}
/// The drop-down arrow of the ItemsView::Header theme class.
fn chevron(cx: &mut Cx, x: i32, y: i32) {
    const A: [[u8; 7]; 4] = [[42, 16, 0, 0, 0, 16, 42], [0, 47, 16, 0, 16, 47, 0], [0, 0, 47, 26, 47, 0, 0], [0, 0, 0, 32, 0, 0, 0]];
    let c = Color::rgb(if cx.th.dark { 0xffffff } else { 0 });
    let k = cx.d(1).max(1);
    for (j, r) in A.iter().enumerate() {
        for (i, a) in r.iter().enumerate() {
            cx.cv.fill(Rect::new(x + i as i32 * k, y + j as i32 * k, k, k), c.alpha(*a as f32 / 100.0));
        }
    }
}
/// One block per logical processor, shaded by utilization in steps of 20%.
fn heat(cx: &mut Cx, r: Rect, cells: &[(Hist, Hist)], kernel: bool) {
    let th = cx.th;
    let l = cx.d(1).max(1);
    cx.cv.frame(r, l, th.cpu.line);
    let r = r.inset(l, l, l, l);
    let cols = (r.w / cx.d(if kernel { 75 } else { 40 })).max(1);
    let (h, pad) = (cx.d(18), cx.d(5));
    let tx = &mut *cx.tx;
    cx.cv.with_clip(r, |cv| {
        for (i, (a, k)) in cells.iter().enumerate() {
            let (x, y) = (i as i32 % cols, r.y + i as i32 / cols * h);
            let q = Rect::new(r.x + r.w * x / cols, y, r.w * (x + 1) / cols - r.w * x / cols, h);
            let v = a.last().round() as i32;
            let step = [1, 21, 41, 61, 81].iter().filter(|s| v >= **s).count();
            if step > 0 {
                // The list's levels are for cells painted twice; these are painted once.
                let c = th.heat[step - 1];
                cv.fill(q, Color::rgb(c.0 & 0xffffff).alpha(1.0 - (1.0 - c.a() as f32 / 255.0).sqrt()));
            }
            cv.fill(Rect::new(q.r() - l, q.y, l, q.h), th.grid);
            cv.fill(Rect::new(q.x, q.b() - l, q.w, l), th.grid);
            let s = if kernel { format!("{v}% ({:.0}%)", k.last()) } else { format!("{v}%") };
            tx.draw(cv, q.inset(0, 0, pad, l), &s, font::UI_SMALL, th.cell, Al::R);
        }
    });
}

/// Rows and columns of the per-processor graphs: near square, wider than tall.
fn grid(n: i32) -> (i32, i32) {
    match n {
        32 => return (4, 8),
        40 => return (5, 8),
        60 => return (6, 10),
        _ => {}
    }
    let mut a = ((n as f32).sqrt() as i32).max(1);
    let mut b = n / a;
    if n % a != 0 {
        if (a + 1) * b < (b + 1) * a { a += 1 } else { b += 1 }
    }
    (a.min(b), a.max(b))
}
/// The scale moves one step per update at normal speed and jumps at the others.
fn scale(list: &[Scale], old: Option<(usize, u32)>, m: f32, ticks: u32, st: &Settings) -> usize {
    let want = list.iter().position(|s| m <= s.0).unwrap_or(list.len() - 1);
    match old {
        Some((v, t)) if st.speed == 1 || st.speed == 3 => {
            let n = ticks.wrapping_sub(t).min(20) as usize;
            if want > v { (v + n).min(want) } else { v.saturating_sub(n).max(want) }
        }
        _ => want,
    }
}
fn side_text(p: &Perf, r: &Res) -> (String, Vec<String>) {
    match r {
        Res::Cpu => ("CPU".into(), vec![format!("{:.0}% {:.2} GHz", p.cpu.util, p.cpu.ghz)]),
        Res::Mem => ("Memory".into(), {
            let gb = |v: u64| (v as f64 / 1073741824.0 * 10.0).round();
            vec![format!("{} ({:.0}%)", pair(p.mem.used, p.mem.total), gb(p.mem.used) / gb(p.mem.total).max(1.0) * 100.0)]
        }),
        Res::Disk(i) => p.disks.iter().find(|d| d.index == *i).map_or(Default::default(), |d| (d.title(), vec![d.kind.clone(), format!("{:.0}%", d.active)])),
        Res::Net(l) => p.nets.iter().find(|n| n.luid == *l).map_or(Default::default(), |n| {
            let (u, s) = bit_unit(n.send.max(n.recv));
            (n.title.clone(), vec![n.alias.clone(), if n.up { format!("S: {} R: {} {}", num(n.send / u), num(n.recv / u), s) } else { "Not connected".into() }])
        }),
        Res::Gpu(l) => p.gpus.iter().find(|g| g.luid == *l).map_or(Default::default(), |g| {
            (format!("{} {}", if g.npu { "NPU" } else { "GPU" }, g.index), vec![g.name.clone(), format!("{:.0}%{}", g.util, g.temp.map_or(String::new(), |t| format!(" ({t} °C)")))])
        }),
    }
}

fn info(p: &Perf, r: &Res, _st: &Settings) -> Info {
    match r {
        Res::Cpu => {
            let c = &p.cpu;
            let t = c.uptime;
            Info {
                title: "CPU".into(),
                name: c.name.clone(),
                dynamic: vec![
                    vec![("Utilization", format!("{:.0}%", c.util), 0), ("Speed", format!("{:.2} GHz", c.ghz), 0)],
                    vec![("Processes", c.procs.to_string(), 0), ("Threads", c.threads.to_string(), 0), ("Handles", c.handles.to_string(), 0)],
                    vec![("Up time", format!("{}:{:02}:{:02}:{:02}", t / 86400, t / 3600 % 24, t / 60 % 60, t % 60), 0)],
                ],
                stat: {
                    let guest = c.virt == 1;
                    let mut v = vec![("Base speed:", format!("{:.2} GHz", c.base_ghz)), ("Sockets:", c.sockets.to_string())];
                    if guest {
                        v.push(("Virtual processors:", c.logical.to_string()));
                        v.push(("Virtual machine:", "Yes".into()));
                        v.push(("L1 cache:", "N/A".into()));
                    } else {
                        let (logical, cores) = c.host.unwrap_or((c.logical, c.cores));
                        v.push(("Cores:", cores.to_string()));
                        v.push(("Logical processors:", logical.to_string()));
                        if logical > c.logical {
                            v.push(("Host logical processors:", c.logical.to_string()));
                        }
                        v.push(("Virtualization:", ["Not capable", "", "Enabled", "Enabled", "Disabled", "Disabled", "Disabled"][c.virt.min(6) as usize].into()));
                        if c.virt >= 5 {
                            v.push(("Hyper-V support:", if c.virt == 5 { "Yes" } else { "No" }.into()));
                        }
                        v.extend([("L1 cache:", c.l1), ("L2 cache:", c.l2), ("L3 cache:", c.l3)].into_iter().filter(|x| x.0 == "L1 cache:" || x.1 > 0).map(|x| (x.0, cache(x.1))));
                    }
                    v
                },
            }
        }
        Res::Mem => {
            let m = &p.mem;
            let mut stat = vec![];
            if m.speed > 0 {
                stat.push(("Speed:", format!("{} {}", m.speed, m.speed_unit)));
            }
            if m.used_slots > 0 {
                stat.push(("Slots used:", format!("{} of {}", m.used_slots, m.slots)));
            }
            if !m.form.is_empty() {
                stat.push(("Form factor:", m.form.clone()));
            }
            stat.push(("Hardware reserved:", size(m.installed.saturating_sub(m.total))));
            Info {
                title: "Memory".into(),
                name: format!("{} {}", size(m.installed.max(m.total)), m.kind).trim().into(),
                dynamic: vec![
                    vec![("In use (Compressed)", format!("{} ({})", size(m.in_use), size(m.compressed)), 0), ("Available", size(m.avail), 0)],
                    vec![("Committed", pair(m.commit, m.commit_limit), 0), ("Cached", size(m.standby + m.modified), 0)],
                    vec![("Paged pool", size(m.paged), 0), ("Non-paged pool", size(m.nonpaged), 0)],
                ],
                stat,
            }
        }
        Res::Disk(i) => {
            let d = p.disks.iter().find(|d| d.index == *i).cloned().unwrap_or_default();
            let yn = |b: bool| if b { "Yes" } else { "No" }.to_string();
            Info {
                title: d.title(),
                name: d.model.clone(),
                dynamic: vec![
                    vec![("Active time", format!("{:.0}%", d.active), 0), ("Average response time", ms(d.resp as f64), 0)],
                    vec![("Read speed", rate(d.read), 1), ("Write speed", rate(d.write), 2)],
                ],
                stat: vec![("Capacity:", whole(d.capacity)), ("Formatted:", whole(d.formatted)), ("System disk:", yn(d.system)), ("Page file:", yn(d.pagefile)), ("Type:", d.kind.clone())],
            }
        }
        Res::Net(l) => {
            let n = p.nets.iter().find(|n| n.luid == *l).cloned().unwrap_or_default();
            let mut stat = vec![("Adapter name:", n.alias.clone())];
            if !n.ssid.is_empty() {
                stat.push(("SSID:", n.ssid.clone()));
            }
            if n.title == "Bluetooth" {
                stat.push(("Device name:", "Generic Bluetooth Adapter".into()));
            } else if !n.dns.is_empty() {
                stat.push(("DNS name:", n.dns.clone()));
            }
            stat.push(("Connection type:", n.ctype.clone()));
            for (l, v) in [("IPv4 address:", &n.ipv4), ("IPv6 address:", &n.ipv6)] {
                if !v.is_empty() {
                    stat.push((l, v.clone()));
                }
            }
            if let Some(s) = n.signal {
                stat.push(("Signal strength:", format!("{s}%")));
            }
            Info { title: n.title.clone(), name: n.adapter.clone(), dynamic: vec![vec![("Send", bits(n.send), 2)], vec![("Receive", bits(n.recv), 1)]], stat }
        }
        Res::Gpu(l) => {
            let g = p.gpus.iter().find(|g| g.luid == *l).cloned().unwrap_or_default();
            // Two columns: utilization over all memory, then the kinds of memory over the temperature.
            let mut right = Vec::new();
            if g.ded_total > 0 {
                right.push((if g.npu { "Dedicated memory" } else { "Dedicated GPU memory" }, pair(g.ded, g.ded_total), 0));
            }
            if g.shared_total > 0 {
                right.push((if g.npu { "Shared memory" } else { "Shared GPU memory" }, pair(g.shared, g.shared_total), 0));
            }
            if let Some(t) = g.temp {
                right.push(("Temperature", format!("{t} °C"), 0));
            }
            let mut left = vec![("Utilization", format!("{:.0}%", g.util), 0)];
            if g.ded_total + g.shared_total > 0 {
                left.push((if g.npu { "Total memory" } else { "GPU Memory" }, pair(g.ded + g.shared, g.ded_total + g.shared_total), 0));
            }
            let d = (0..left.len().max(right.len())).map(|i| [left.get(i).cloned().unwrap_or(("", String::new(), 0))].into_iter().chain(right.get(i).cloned()).collect()).collect();
            let mut stat = vec![("Driver version:", g.driver.clone()), ("Driver date:", g.date.clone()), ("DirectX version:", g.dx.clone()), ("Physical location:", g.location.clone())];
            if g.reserved > 0 {
                stat.push(("Hardware reserved memory:", size(g.reserved)));
            }
            Info { title: format!("{} {}", if g.npu { "NPU" } else { "GPU" }, g.index), name: g.name.clone(), dynamic: d, stat }
        }
    }
}
/// Disks lose the part megabyte first.
fn whole(v: u64) -> String {
    size(v >> 20 << 20)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sidebar_lines_split_into_elements() {
        assert_eq!(pieces("S: 1.2 R: 0 Kbps"), [(1, "S: "), (1, "1.2 "), (1, "R: "), (1, "0 Kbps")]);
        assert_eq!(pieces("42% 3.40 GHz"), [(1, "42%"), (5, "3.40 GHz")]);
        assert_eq!(pieces("7% (49 °C)"), [(1, "7%"), (5, "(49 °C)")]);
        assert_eq!(pieces("SSD (NVMe)"), [(1, "SSD (NVMe)")]);
        assert_eq!([0.0, 100_001.0, 3e6, 9e11].map(|v| (pick(&NET, v).0, pick(&NET, v).2)), [(100e3, 0), (500e3, 90), (5e6, 75), (100e9, 10)]);
    }
    #[test]
    fn hairlines_cover_what_gdiplus_covers() {
        let mut g = Ras::new(6, 3);
        g.line((0.0, 1.0), (4.0, 1.0));
        assert_eq!(g.m[6..12].iter().map(|m| m.count_ones()).collect::<Vec<_>>(), [24, 32, 32, 32, 24, 0]);
        let mut g = Ras::new(6, 3);
        g.dots(&[(0.0, 1.0), (5.0, 1.0)]);
        assert_eq!(g.m[6..12].iter().map(|m| m.count_ones()).collect::<Vec<_>>(), [16; 6]);
    }
}
