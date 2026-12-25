//! The Performance page, laid out after the `*_chart`, `static_*` and
//! `dynamic_*` element trees in Task Manager's DirectUI markup.
use crate::gfx::*;
use crate::list::{bar_thumb, Cx};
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
pub fn gb(v: u64) -> String {
    let g = v as f64 / 1073741824.0;
    digits(g, g < 100.0)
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
/// Chart maximum, its label, and the labelled line inside the chart as a share of the height.
type Scale = (f32, &'static str, f32, &'static str);
const NET: [Scale; 13] = [
    (100e3, "100 Kbps", 0.0, ""),
    (500e3, "500 Kbps", 0.9, "450 Kbps"),
    (1e6, "1 Mbps", 0.8, "800 Kbps"),
    (5e6, "5 Mbps", 0.75, "3.6 Mbps"),
    (11e6, "11 Mbps", 0.7, "7.7 Mbps"),
    (26e6, "26 Mbps", 0.65, "17 Mbps"),
    (54e6, "54 Mbps", 0.6, "32 Mbps"),
    (100e6, "100 Mbps", 0.5, "50 Mbps"),
    (250e6, "250 Mbps", 0.45, "113 Mbps"),
    (500e6, "500 Mbps", 0.4, "200 Mbps"),
    (1e9, "1 Gbps", 0.3, "300 Mbps"),
    (10e9, "10 Gbps", 0.2, "2 Gbps"),
    (100e9, "100 Gbps", 0.1, "10 Gbps"),
];
const K: f32 = 1024.0;
const DISK: [Scale; 10] = [
    (100.0 * K, "100 KB/s", 0.0, ""),
    (500.0 * K, "500 KB/s", 0.9, "450 KB/s"),
    (K * K, "1 MB/s", 0.8, "800 KB/s"),
    (10.0 * K * K, "10 MB/s", 0.7, "7 MB/s"),
    (100.0 * K * K, "100 MB/s", 0.6, "60 MB/s"),
    (250.0 * K * K, "250 MB/s", 0.5, "125 MB/s"),
    (500.0 * K * K, "500 MB/s", 0.4, "200 MB/s"),
    (K * K * K, "1 GB/s", 0.3, "300 MB/s"),
    (10.0 * K * K * K, "10 GB/s", 0.2, "2 GB/s"),
    (100.0 * K * K * K, "100 GB/s", 0.1, "10 GB/s"),
];
fn pick(t: &[Scale], m: f32) -> &Scale {
    t.iter().find(|s| m <= s.0).unwrap_or(&t[t.len() - 1])
}
pub fn net_scale(m: f32) -> (f32, String) {
    let s = pick(&NET, m);
    (s.0, s.1.into())
}
pub fn disk_scale(m: f32) -> (f32, String) {
    let s = pick(&DISK, m);
    (s.0, s.1.into())
}
/// The labelled line of the chart `net_scale`/`disk_scale` chose for the same `m`.
#[allow(dead_code)]
pub fn net_mark(m: f32) -> Option<(f32, &'static str)> {
    let s = pick(&NET, m);
    (s.2 > 0.0).then_some((s.2, s.3))
}
#[allow(dead_code)]
pub fn disk_mark(m: f32) -> Option<(f32, &'static str)> {
    let s = pick(&DISK, m);
    (s.2 > 0.0).then_some((s.2, s.3))
}
/// Tooltip of "Slots used".
#[allow(dead_code)]
pub fn slots_tip(m: &Mem) -> String {
    let mut t: Vec<String> = m.slot_info.iter().take(9).enumerate().map(|(i, s)| if s.0 == 0 { format!("Slot {}: empty", i + 1) } else { format!("Slot {}: {}, {} {}", i + 1, size(s.0), s.1, m.speed_unit) }).collect();
    if m.slot_info.len() > 9 {
        t.push("...".into());
    }
    t.join("\n")
}
/// Tooltip of the "In use" part of the memory composition.
#[allow(dead_code)]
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

fn chart(cx: &mut Cx, r: Rect, series: &[Series], max: f32, col: Chart, ticks: u32, small: bool) {
    if r.w < 4 || r.h < 4 || !cx.cv.visible(r) {
        return;
    }
    let th = cx.th;
    let l = cx.d(1).max(1);
    cx.cv.fill(r, th.bg);
    let inner = r.inset(l, l, l, l);
    let step = inner.w as f32 / (HIST - 1) as f32;
    if !small {
        for i in 1..10 {
            cx.cv.fill(Rect::new(inner.x, inner.y + inner.h * i / 10, inner.w, l), th.grid);
        }
        let off = (ticks % 3) as f32;
        for i in 0..=20 {
            let x = inner.r() as f32 - (i as f32 * 3.0 + off) * step;
            if x >= inner.x as f32 {
                cx.cv.fill(Rect::new(x as i32, inner.y, l, inner.h), th.grid);
            }
        }
    }
    cx.cv.with_clip(inner, |cv| {
        for s in series {
            let y = |v: f32| inner.b() as f32 - (v / max).clamp(0.0, 1.0) * (inner.h as f32 - 1.0) - 0.5;
            let at = |px: f32| -> Option<f32> {
                let a = ((inner.r() as f32 - px) / step).max(0.0);
                let i = a as usize;
                let v0 = s.0.ago(i)?;
                let v1 = s.0.ago(i + 1).unwrap_or(v0);
                if i + 1 > s.0.len {
                    return None;
                }
                Some(v0 + (v1 - v0) * a.fract())
            };
            let half = if small { 0.5 } else { 0.62 } * l as f32;
            let mut prev: Option<f32> = None;
            for x in inner.x..inner.r() {
                let Some(v) = at(x as f32 + 0.5) else {
                    prev = None;
                    continue;
                };
                let yy = y(v);
                if s.2 {
                    cv.vspan(x, yy, inner.b() as f32, col.fill.alpha(if small { 0.55 } else { 0.5 }));
                }
                let (mut lo, mut hi) = (yy, yy);
                if let Some(p) = prev {
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
                prev = Some(yy);
                if !s.1 || ((x - inner.x) / (3 * l)) % 2 == 0 {
                    cv.vspan(x, lo - half, hi + half, col.line);
                }
            }
        }
    });
    cx.cv.frame(r, l, if small { col.line } else { th.border });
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
        PerfUi { sel: Res::Cpu, side_w: 250, side_scroll: 0, scroll: 0, summary: 0, hover: PHit::None, engines: [0; 4], engines_for: 0, zones: Vec::new(), tips: Vec::new(), rect: Rect::default(), content_h: 0 }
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
            self.side_scroll = (self.side_scroll - dy).min(tot - self.rect.h).max(0);
        } else {
            self.scroll = (self.scroll - dy).min(self.content_h - self.rect.h).max(0);
        }
    }
    fn item_h(r: &Res) -> i32 {
        match r {
            Res::Cpu | Res::Mem | Res::Net(_) => 65,
            Res::Disk(_) | Res::Gpu(_) => 72,
        }
    }
    fn side_total(&self, p: &Perf, s: f32) -> i32 {
        resources(p).iter().map(|r| (Self::item_h(r) as f32 * s).round() as i32).sum()
    }
    pub fn step(&mut self, p: &Perf, d: i32) {
        let v = resources(p);
        let i = v.iter().position(|r| *r == self.sel).unwrap_or(0) as i32;
        self.sel = v[(i + d).clamp(0, v.len() as i32 - 1) as usize];
        self.scroll = 0;
    }

    pub fn paint(&mut self, cx: &mut Cx, r: Rect, p: &Perf, st: &Settings) {
        self.rect = r;
        self.zones.clear();
        self.tips.clear();
        cx.cv.fill(r, cx.th.bg);
        if !resources(p).contains(&self.sel) {
            self.sel = Res::Cpu;
        }
        let sw = cx.d(self.side_w);
        match self.summary {
            1 => self.pane(cx, r, p, st, true),
            2 => self.side(cx, r, p, st),
            _ => {
                let side = Rect::new(r.x, r.y, sw, r.h);
                self.side(cx, side, p, st);
                let pane = Rect::new(r.x + sw, r.y, r.w - sw, r.h);
                self.pane(cx, pane, p, st, false);
                self.zones.push((Rect::new(r.x + sw - cx.d(3), r.y, cx.d(7), r.h), PHit::Splitter));
            }
        }
    }

    fn side(&mut self, cx: &mut Cx, r: Rect, p: &Perf, st: &Settings) {
        let th = cx.th;
        self.zones.push((r, PHit::SideBg));
        let mut y = r.y - self.side_scroll;
        for (i, res) in resources(p).iter().enumerate() {
            let h = cx.d(Self::item_h(res));
            let q = Rect::new(r.x, y, r.w, h);
            y += h;
            if q.b() <= r.y || q.y >= r.b() {
                continue;
            }
            self.zones.push((q.inter(&r), PHit::Side(i)));
            if !cx.cv.visible(q) {
                continue;
            }
            let (sel, hov) = (self.sel == *res && self.summary != 2, self.hover == PHit::Side(i));
            cx.cv.with_clip(r, |cv| {
                let mut c = Cx { cv, tx: cx.tx, th, s: cx.s, icons: cx.icons, ipx: cx.ipx };
                let cx = &mut c;
                if sel || hov {
                    let bg = q.inset(cx.d(5), cx.d(2), cx.d(5), cx.d(2));
                    cx.cv.round(bg, 4.0 * cx.s, if sel && hov { th.sel_hover } else if sel { th.sel } else { th.hover });
                }
                let (col, mut series, max): (Chart, Vec<Series>, f32) = match res {
                    Res::Cpu => (th.cpu, vec![Series(&p.cpu.hist, false, true)], 100.0),
                    Res::Mem => (th.mem, vec![Series(&p.mem.hist, false, true)], p.mem.total as f32),
                    Res::Disk(d) => (th.disk, p.disks.iter().filter(|x| x.index == *d).map(|d| Series(&d.h_active, false, true)).collect(), 100.0),
                    Res::Net(l) => {
                        let n = p.nets.iter().find(|n| n.luid == *l);
                        let m = n.map_or(1.0, |n| net_scale(n.h_send.max().max(n.h_recv.max())).0);
                        (th.net, n.iter().flat_map(|n| [Series(&n.h_recv, false, true), Series(&n.h_send, true, false)]).collect(), m)
                    }
                    Res::Gpu(l) => (th.gpu, p.gpus.iter().filter(|g| g.luid == *l).map(|g| Series(&g.hist, false, true)).collect(), 100.0),
                };
                let mut x = q.x + cx.d(20);
                if st.side_graphs != 0 {
                    let g = Rect::new(x, q.y + cx.d(10), cx.d(60), cx.d(45));
                    chart(cx, g, &series, max, col, p.ticks, true);
                    x += cx.d(70);
                } else {
                    let v = series.first().map_or(0.0, |s| s.0.last() / max).clamp(0.0, 1.0);
                    let g = Rect::new(x, q.y + (q.h - cx.d(32)) / 2, cx.d(16), cx.d(32));
                    cx.cv.circle(g.x as f32 + 8.0 * cx.s, q.y as f32 + 22.0 * cx.s, (3.0 + 4.0 * v) * cx.s, col.line);
                    x += cx.d(26);
                }
                series.clear();
                let w = q.r() - x - cx.d(10);
                let (title, lines) = side_text(p, res);
                let mut ty = q.y + cx.d(8);
                cx.tx.draw(cx.cv, Rect::new(x, ty, w, cx.d(21)), &title, font::UI16, th.text, Al::L);
                ty += cx.d(21);
                for l in lines {
                    cx.tx.draw(cx.cv, Rect::new(x, ty, w, cx.d(16)), &l, font::UI, th.dim, Al::L);
                    ty += cx.d(16);
                }
            });
        }
        let tot = self.side_total(p, cx.s);
        if tot > r.h {
            let h = (r.h * r.h / tot).max(cx.d(30));
            let ty = r.y + (r.h - h) * self.side_scroll / (tot - r.h).max(1);
            bar_thumb(cx, Rect::new(r.r() - cx.d(8), ty, cx.d(6), h), false, false);
        }
    }

    fn pick_engines(&mut self, g: &Gpu) {
        if self.engines_for == g.luid {
            return;
        }
        self.engines_for = g.luid;
        let mut used = Vec::new();
        for (k, want) in ["3D", "Copy", "Video Encode", "Video Decode"].iter().enumerate() {
            let i = g.engines.iter().position(|e| e.name == *want).filter(|i| !used.contains(i)).or_else(|| (0..g.engines.len()).find(|i| !used.contains(i))).unwrap_or(0);
            used.push(i);
            self.engines[k] = i;
        }
    }

    fn pane(&mut self, cx: &mut Cx, r: Rect, p: &Perf, st: &Settings, graph_only: bool) {
        let th = cx.th;
        self.zones.push((r, PHit::Pane));
        let inf = info(p, &self.sel, st);
        let ml = if graph_only { cx.d(10) } else { cx.d(17) };
        let x = r.x + ml;
        let w = (r.w - ml - cx.d(if graph_only { 10 } else { 24 })).max(cx.d(402));
        // ---- measure the info block ----
        let mut dyn_w = 0;
        for row in &inf.dynamic {
            let mut rw = 0;
            for (k, (l, v, lg)) in row.iter().enumerate() {
                rw += (cx.tx.width(l, font::UI).max(cx.tx.width(v, font::UI_DATA))).ceil() as i32 + if *lg > 0 { cx.d(8) } else { 0 } + if k > 0 { cx.d(20) } else { 0 };
            }
            dyn_w = dyn_w.max(rw);
        }
        let dyn_h = inf.dynamic.len() as i32 * cx.d(45) + (inf.dynamic.len() as i32 - 1).max(0) * cx.d(8);
        let stat_h = inf.stat.len() as i32 * cx.d(19);
        let info_h = if graph_only { 0 } else { dyn_h.max(stat_h) };
        let title_h = if graph_only { 0 } else { cx.d(40) };
        let min_chart = match self.sel {
            Res::Mem => 240,
            Res::Disk(_) => 260,
            Res::Gpu(_) => 400,
            _ => 180,
        };
        let pad = if graph_only { cx.d(16) } else { cx.d(10) + cx.d(20) + cx.d(15) };
        let room = r.h - pad - title_h - info_h;
        let ch = room.max(if graph_only { cx.d(40) } else { cx.d(min_chart) });
        self.content_h = pad + title_h + info_h + ch;
        self.scroll = self.scroll.min(self.content_h - r.h).max(0);
        let mut y = r.y + if graph_only { cx.d(8) } else { cx.d(10) } - self.scroll;
        let scroll_needed = self.content_h > r.h;
        cx.cv.with_clip(r, |cv| {
            let mut c = Cx { cv, tx: cx.tx, th, s: cx.s, icons: cx.icons, ipx: cx.ipx };
            let cx = &mut c;
            if !graph_only {
                let (asc, _) = cx.tx.metrics(font::UI_TITLE);
                let base = y + asc.round() as i32;
                let tw = cx.tx.width(&inf.title, font::UI_TITLE).ceil() as i32;
                cx.tx.draw_at(cx.cv, Rect::new(x, y, w, cx.d(38)), base, &inf.title, font::UI_TITLE, th.text, Al::L);
                cx.tx.draw_at(cx.cv, Rect::new(x + tw + cx.d(16), y, w - tw - cx.d(16), cx.d(38)), base, &inf.name, font::UI16, th.text, Al::R);
                y += title_h;
            }
            let cr = Rect::new(x + cx.d(2), y + cx.d(5), w - cx.d(2), ch - cx.d(5));
            self.charts(cx, cr, p, st);
            y += ch + cx.d(10);
            if !graph_only {
                let mut dy = y;
                for row in &inf.dynamic {
                    let mut dx = x + cx.d(2);
                    for (l, v, lg) in row {
                        if *lg > 0 {
                            let col = match self.sel { Res::Disk(_) => th.disk, Res::Net(_) => th.net, _ => th.cpu };
                            let b = Rect::new(dx, dy + cx.d(6), cx.d(2).max(2), cx.d(32));
                            if *lg == 2 {
                                let seg = cx.d(4);
                                let mut yy = b.y;
                                while yy < b.b() {
                                    cx.cv.fill(Rect::new(b.x, yy, b.w, seg.min(b.b() - yy)), col.line);
                                    yy += seg * 2 - cx.d(1);
                                }
                            } else {
                                cx.cv.fill(b, col.line);
                            }
                            dx += cx.d(8);
                        }
                        let cw = cx.tx.width(l, font::UI).max(cx.tx.width(v, font::UI_DATA)).ceil() as i32;
                        cx.tx.draw(cx.cv, Rect::new(dx, dy, cw + 2, cx.d(16)), l, font::UI, th.label, Al::L);
                        cx.tx.draw(cx.cv, Rect::new(dx, dy + cx.d(16), cw + 2, cx.d(28)), v, font::UI_DATA, th.text, Al::L);
                        dx += cw + cx.d(20);
                    }
                    dy += cx.d(53);
                }
                let sx = x + cx.d(2) + dyn_w + cx.d(26);
                let lw = inf.stat.iter().map(|s| cx.tx.width(s.0, font::UI).ceil() as i32).max().unwrap_or(0) + cx.d(10);
                let mut sy = y;
                for (l, v) in &inf.stat {
                    cx.tx.draw(cx.cv, Rect::new(sx, sy, lw, cx.d(16)), l, font::UI, th.label, Al::L);
                    cx.tx.draw(cx.cv, Rect::new(sx + lw, sy, (x + w - sx - lw).max(0), cx.d(16)), v, font::UI, th.text, Al::L);
                    if *l == "Slots used:" && !p.mem.slot_info.is_empty() {
                        let t: Vec<String> = p.mem.slot_info.iter().enumerate().map(|(i, s)| if s.0 == 0 { format!("Slot {}: empty", i + 1) } else { format!("Slot {}: {}, {} MT/s", i + 1, size(s.0), s.1) }).collect();
                        self.tips.push((Rect::new(sx, sy, lw + cx.d(80), cx.d(16)), t.join("\n")));
                    }
                    sy += cx.d(19);
                }
            }
        });
        if scroll_needed {
            let h = (r.h * r.h / self.content_h).max(cx.d(30));
            let ty = r.y + (r.h - h) * self.scroll / (self.content_h - r.h).max(1);
            let t = Rect::new(r.r() - cx.d(14), ty, cx.d(12), h);
            self.zones.push((Rect::new(t.x, r.y, t.w, r.h), PHit::Bar));
            bar_thumb(cx, t, false, self.hover == PHit::Bar);
        }
    }

    /// header row / chart / footer row
    fn framed(&mut self, cx: &mut Cx, r: Rect, head: (&str, &str), foot: Option<(&str, &str)>, series: &[Series], max: f32, col: Chart, ticks: u32) {
        let th = cx.th;
        let hh = cx.d(18);
        cx.tx.draw(cx.cv, Rect::new(r.x, r.y, r.w, cx.d(15)), head.0, font::UI_SMALL, th.label, Al::L);
        cx.tx.draw(cx.cv, Rect::new(r.x, r.y, r.w, cx.d(15)), head.1, font::UI_SMALL, th.label, Al::R);
        let fh = if foot.is_some() { cx.d(17) } else { 0 };
        let c = Rect::new(r.x, r.y + hh, r.w, r.h - hh - fh);
        chart(cx, c, series, max, col, ticks, false);
        self.zones.push((c, PHit::Chart));
        if let Some(f) = foot {
            let fr = Rect::new(r.x, r.b() - cx.d(15), r.w, cx.d(15));
            cx.tx.draw(cx.cv, fr, f.0, font::UI_SMALL, th.label, Al::L);
            cx.tx.draw(cx.cv, fr, f.1, font::UI_SMALL, th.label, Al::R);
        }
    }

    fn charts(&mut self, cx: &mut Cx, r: Rect, p: &Perf, st: &Settings) {
        let th = cx.th;
        let sp = span(st);
        let t = p.ticks;
        match self.sel {
            Res::Cpu => {
                let c = &p.cpu;
                if st.cpu_graph == 0 || c.per.is_empty() {
                    let mut s = vec![Series(&c.hist, false, true)];
                    if st.kernel != 0 {
                        s.push(Series(&c.khist, false, true));
                    }
                    self.framed(cx, r, ("% Utilization", "100%"), Some((sp, "0")), &s, 100.0, th.cpu, t);
                    return;
                }
                let over = ["% Utilization over 30 seconds", "% Utilization over 60 seconds", "% Utilization over 4 minutes", "% Utilization (Paused)"][st.speed.min(3) as usize];
                let numa = st.cpu_graph == 2;
                let cells: Vec<(Hist, Hist, String)> = if numa {
                    let n = c.nodes.len().max(1);
                    (0..n as u32)
                        .map(|k| {
                            let m: Vec<usize> = (0..c.per.len()).filter(|&i| c.node_of.get(i).copied().unwrap_or(0) == k).collect();
                            (avg(c, &m, false), avg(c, &m, true), format!("NUMA node {k}"))
                        })
                        .collect()
                } else {
                    c.per.iter().enumerate().map(|(i, h)| (h.0.clone(), h.1.clone(), if c.nodes.len() > 1 { format!("CPU {i} (Node {})", c.node_of.get(i).unwrap_or(&0)) } else { format!("CPU {i}") })).collect()
                };
                cx.tx.draw(cx.cv, Rect::new(r.x, r.y, r.w, cx.d(15)), over, font::UI_SMALL, th.label, Al::L);
                cx.tx.draw(cx.cv, Rect::new(r.x, r.y, r.w, cx.d(15)), "100%", font::UI_SMALL, th.label, Al::R);
                let g = Rect::new(r.x, r.y + cx.d(18), r.w, r.h - cx.d(18));
                let n = cells.len() as i32;
                let heat = n > 64;
                let cols = grid_cols(n, g.w as f32 / g.h.max(1) as f32);
                let rows = (n + cols - 1) / cols;
                let m = if heat { 0 } else { cx.d(2) };
                for (i, (h, k, name)) in cells.iter().enumerate() {
                    let (cxi, cy) = (i as i32 % cols, i as i32 / cols);
                    let (x0, x1) = (g.x + g.w * cxi / cols, g.x + g.w * (cxi + 1) / cols);
                    let (y0, y1) = (g.y + g.h * cy / rows, g.y + g.h * (cy + 1) / rows);
                    let q = Rect::new(x0 + m, y0 + m, x1 - x0 - 2 * m, y1 - y0 - 2 * m);
                    if heat {
                        cx.cv.fill(q, th.cpu.fill.alpha(0.08 + 0.92 * h.last() / 100.0));
                        cx.cv.frame(q, cx.d(1), th.grid);
                        cx.tx.draw(cx.cv, q.inset(0, 0, cx.d(5), 0), &format!("{:.0}%", h.last()), font::UI, th.text, Al::R);
                    } else {
                        let mut s = vec![Series(h, false, true)];
                        if st.kernel != 0 {
                            s.push(Series(k, false, true));
                        }
                        chart(cx, q, &s, 100.0, th.cpu, t, false);
                    }
                    self.tips.push((q, format!("{name}\n{:.0}%", h.last())));
                }
                self.zones.push((g, PHit::Chart));
            }
            Res::Mem => {
                let m = &p.mem;
                let bar_h = cx.d(91);
                let c = Rect::new(r.x, r.y, r.w, r.h - bar_h);
                self.framed(cx, c, ("Memory usage", &format!("{} GB", gb(m.total))), Some((sp, "0")), &[Series(&m.hist, false, true)], m.total as f32, th.mem, t);
                let y = c.b() + cx.d(6);
                cx.tx.draw(cx.cv, Rect::new(r.x, y, r.w, cx.d(15)), "Memory composition", font::UI_SMALL, th.label, Al::L);
                let b = Rect::new(r.x, y + cx.d(20), r.w, cx.d(52));
                let tot = (m.in_use + m.modified + m.standby + m.free).max(1) as f64;
                let mut x = b.x as f64;
                let l = cx.d(1).max(1);
                let mb = |v: u64| commas(v >> 20);
                let segs = [
                    (m.in_use, 0.5, format!("In use ({} MB)\nMemory used by processes, drivers, or the operating system\n\nIn use compressed ({} MB)\nCompressed memory stores pages that would otherwise be written to disk", mb(m.in_use), mb(m.compressed))),
                    (m.modified, 0.85, format!("Modified ({} MB)\nMemory whose contents must be written to disk before it can be used for another purpose", mb(m.modified))),
                    (m.standby, 0.16, format!("Standby ({} MB)\nMemory that contains cached data and code that is not actively in use", mb(m.standby))),
                    (m.free, 0.0, format!("Free ({} MB)\nMemory that is not currently in use, and that will be repurposed first when processes, drivers, or the operating system need more memory", mb(m.free))),
                ];
                for (v, a, tip) in segs {
                    let nx = x + b.w as f64 * v as f64 / tot;
                    let q = Rect::new(x as i32, b.y, (nx as i32 - x as i32).max(0), b.h);
                    cx.cv.fill(q, th.mem.fill.alpha(a));
                    if v > 0 {
                        cx.cv.fill(Rect::new(q.r() - l, b.y, l, b.h), th.mem.line);
                    }
                    self.tips.push((q, tip));
                    x = nx;
                }
                cx.cv.frame(b, l, th.mem.line);
            }
            Res::Disk(i) => {
                let Some(d) = p.disks.iter().find(|d| d.index == i) else { return };
                let h2 = cx.d(67 + 35 + 6);
                let c = Rect::new(r.x, r.y, r.w, r.h - h2);
                self.framed(cx, c, ("Active time", "100%"), Some((sp, "0")), &[Series(&d.h_active, false, true)], 100.0, th.disk, t);
                let (m, l) = disk_scale(d.h_read.max().max(d.h_write.max()));
                let c2 = Rect::new(r.x, c.b() + cx.d(6), r.w, h2 - cx.d(6));
                self.framed(cx, c2, ("Disk transfer rate", &l), Some((sp, "0")), &[Series(&d.h_read, false, true), Series(&d.h_write, true, false)], m, th.disk, t);
            }
            Res::Net(l) => {
                let Some(n) = p.nets.iter().find(|n| n.luid == l) else { return };
                let (m, lb) = net_scale(n.h_send.max().max(n.h_recv.max()));
                self.framed(cx, r, ("Throughput", &lb), Some((sp, "0")), &[Series(&n.h_recv, false, true), Series(&n.h_send, true, false)], m, th.net, t);
            }
            Res::Gpu(l) => {
                let Some(g) = p.gpus.iter().find(|g| g.luid == l) else { return };
                self.pick_engines(g);
                let memn = if g.ded_total > 0 { 2 } else { 1 };
                let mh = cx.d(67 + 18 + 6);
                let top = Rect::new(r.x, r.y, r.w, r.h - memn * mh - cx.d(10));
                let n = if st.gpu_single != 0 { 1 } else { g.engines.len().clamp(1, 4) };
                let (cols, rows) = if n == 1 { (1, 1) } else { (2, (n as i32 + 1) / 2) };
                for k in 0..n {
                    let (a, b) = (k as i32 % cols, k as i32 / cols);
                    let q = Rect::new(top.x + top.w * a / cols, top.y + top.h * b / rows, top.w / cols, top.h / rows).inset(cx.d(2), cx.d(2), cx.d(2), cx.d(2));
                    let Some(e) = g.engines.get(self.engines[k]) else { continue };
                    let tr = Rect::new(q.x, q.y, q.w, cx.d(18));
                    let hot = self.hover == PHit::Engine(k);
                    let ew = cx.tx.width(&e.name, font::UI).ceil() as i32 + cx.d(20);
                    if hot {
                        cx.cv.round(Rect::new(q.x - cx.d(2), q.y - cx.d(1), ew + cx.d(4), cx.d(18)), 3.0 * cx.s, th.hover);
                    }
                    cx.tx.draw(cx.cv, Rect::new(q.x, q.y, cx.d(12), cx.d(16)), "\u{E70D}", font::I8, th.dim, Al::C);
                    cx.tx.draw(cx.cv, Rect::new(q.x + cx.d(16), q.y, q.w, cx.d(16)), &e.name, font::UI, th.dim, Al::L);
                    cx.tx.draw(cx.cv, tr, &format!("{:.0}%", e.util), font::UI, th.dim, Al::R);
                    let c = Rect::new(q.x, q.y + cx.d(18), q.w, q.h - cx.d(18));
                    chart(cx, c, &[Series(&e.hist, false, true)], 100.0, th.gpu, t, false);
                    self.zones.push((c, PHit::Chart));
                    self.zones.push((Rect::new(q.x, q.y, ew, cx.d(18)), PHit::Engine(k)));
                }
                let mut y = top.b() + cx.d(5);
                let mut mem = |s: &mut Self, cx: &mut Cx, name: &str, h: &Hist, tot: u64| {
                    let q = Rect::new(r.x, y, r.w, mh).inset(cx.d(2), cx.d(2), cx.d(2), cx.d(4));
                    s.framed(cx, q, (name, &format!("{} GB", gb(tot))), None, &[Series(h, false, true)], tot.max(1) as f32, th.gpu, t);
                    y += mh;
                };
                let (a, b) = if g.npu { ("Dedicated memory usage", "Shared memory usage") } else { ("Dedicated GPU memory usage", "Shared GPU memory usage") };
                if memn == 2 {
                    mem(self, cx, a, &g.h_ded, g.ded_total);
                }
                mem(self, cx, b, &g.h_shared, g.shared_total);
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
fn grid_cols(n: i32, aspect: f32) -> i32 {
    let mut best = (f32::MAX, 1);
    for c in 1..=n {
        let r = (n + c - 1) / c;
        let a = aspect * r as f32 / c as f32;
        let waste = (c * r - n) as f32 / n as f32;
        let score = (a / 1.3).ln().abs() + waste * 6.0;
        if score < best.0 {
            best = (score, c);
        }
    }
    best.1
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
