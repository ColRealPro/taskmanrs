//! Software canvas + DirectWrite glyph rasteriser.
//!
//! No GPU device is ever created: `D3D11CreateDevice` alone costs hundreds of
//! milliseconds and tens of megabytes of commit, which is most of the launch
//! and memory budget of the entire app. Everything is composited into one
//! premultiplied BGRA surface that is blitted into the window's DWM surface,
//! so alpha 0 lets the Mica backdrop shine through.

use std::collections::HashMap;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub fn r(&self) -> i32 {
        self.x + self.w
    }
    pub fn b(&self) -> i32 {
        self.y + self.h
    }
    pub fn has(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.r() && y < self.b()
    }
    pub fn inter(&self, o: &Rect) -> Rect {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        Rect::new(x, y, (self.r().min(o.r()) - x).max(0), (self.b().min(o.b()) - y).max(0))
    }
    pub fn empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    pub fn inset(&self, l: i32, t: i32, r: i32, b: i32) -> Rect {
        Rect::new(self.x + l, self.y + t, self.w - l - r, self.h - t - b)
    }
    pub fn win(&self) -> RECT {
        RECT { left: self.x, top: self.y, right: self.r(), bottom: self.b() }
    }
}

/// Straight-alpha ARGB.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct Color(pub u32);
impl Color {
    pub const CLEAR: Color = Color(0);
    pub const fn rgb(v: u32) -> Self {
        Color(0xff00_0000 | v)
    }
    pub const fn a(self) -> u32 {
        self.0 >> 24
    }
    pub const fn r(self) -> u32 {
        self.0 >> 16 & 255
    }
    pub const fn g(self) -> u32 {
        self.0 >> 8 & 255
    }
    pub const fn b(self) -> u32 {
        self.0 & 255
    }
    pub fn alpha(self, a: f32) -> Self {
        Color((self.0 & 0xff_ffff) | ((self.a() as f32 * a + 0.5) as u32) << 24)
    }
    /// Lay `self` (with alpha) over an opaque colour.
    pub fn over(self, bg: Color) -> Color {
        let a = self.a();
        let m = |f: u32, b: u32| (f * a + b * (255 - a) + 127) / 255;
        Color::rgb(m(self.r(), bg.r()) << 16 | m(self.g(), bg.g()) << 8 | m(self.b(), bg.b()))
    }
    fn premul(self) -> u32 {
        let a = self.a();
        if a == 255 {
            return self.0;
        }
        let m = |c: u32| (c * a + 127) / 255;
        a << 24 | m(self.r()) << 16 | m(self.g()) << 8 | m(self.b())
    }
}

#[inline(always)]
fn div255(v: u32) -> u32 {
    (v + 128 + ((v + 128) >> 8)) >> 8
}
/// `src` premultiplied over `dst` premultiplied.
#[inline(always)]
fn over(dst: u32, src: u32) -> u32 {
    let ia = 255 - (src >> 24);
    let rb = (dst & 0xff00ff) * ia + 0x800080;
    let ag = (dst >> 8 & 0xff00ff) * ia + 0x800080;
    let rb = (rb + (rb >> 8 & 0xff00ff)) >> 8 & 0xff00ff;
    let ag = (ag + (ag >> 8 & 0xff00ff)) & 0xff00ff00;
    src.wrapping_add(rb | ag)
}
#[inline(always)]
fn scale_px(c: u32, cov: u32) -> u32 {
    let rb = (c & 0xff00ff) * cov + 0x800080;
    let ag = (c >> 8 & 0xff00ff) * cov + 0x800080;
    ((rb + (rb >> 8 & 0xff00ff)) >> 8 & 0xff00ff) | ((ag + (ag >> 8 & 0xff00ff)) & 0xff00ff00)
}

pub struct Canvas {
    /// `w` times `h` pixels
    pub buf: *mut u32,
    pub w: i32,
    pub h: i32,
    /// Window-space y of the first buffer row (used when painting in bands).
    pub oy: i32,
    pub clip: Rect,
}

impl Canvas {
    #[inline(always)]
    fn row(&mut self, y: i32) -> &mut [u32] {
        // Everything drawn goes through here, so nothing can reach past the buffer.
        assert!(y >= self.oy && y - self.oy < self.h && self.w >= 0 && !self.buf.is_null());
        unsafe { std::slice::from_raw_parts_mut(self.buf.offset((y - self.oy) as isize * self.w as isize), self.w as usize) }
    }
    pub fn with_clip<R>(&mut self, r: Rect, f: impl FnOnce(&mut Self) -> R) -> R {
        let old = self.clip;
        self.clip = old.inter(&r);
        let v = f(self);
        self.clip = old;
        v
    }
    pub fn visible(&self, r: Rect) -> bool {
        !self.clip.inter(&r).empty()
    }
    /// Overwrite pixels (including alpha).
    pub fn set(&mut self, r: Rect, c: Color) {
        let r = r.inter(&self.clip);
        if r.empty() {
            return;
        }
        let p = c.premul();
        for y in r.y..r.b() {
            self.row(y)[r.x as usize..r.r() as usize].fill(p);
        }
    }
    pub fn fill(&mut self, r: Rect, c: Color) {
        if c.a() == 255 {
            return self.set(r, c);
        }
        let r = r.inter(&self.clip);
        if r.empty() || c.a() == 0 {
            return;
        }
        let p = c.premul();
        for y in r.y..r.b() {
            for d in &mut self.row(y)[r.x as usize..r.r() as usize] {
                *d = over(*d, p);
            }
        }
    }
    #[inline(always)]
    pub fn px(&mut self, x: i32, y: i32, c: Color, cov: f32) {
        if self.clip.has(x, y) && cov > 0.0 {
            let s = scale_px(c.premul(), (cov.min(1.0) * 255.0 + 0.5) as u32);
            let d = &mut self.row(y)[x as usize];
            *d = over(*d, s);
        }
    }
    pub fn frame(&mut self, r: Rect, t: i32, c: Color) {
        self.fill(Rect::new(r.x, r.y, r.w, t), c);
        self.fill(Rect::new(r.x, r.b() - t, r.w, t), c);
        self.fill(Rect::new(r.x, r.y + t, t, r.h - 2 * t), c);
        self.fill(Rect::new(r.r() - t, r.y + t, t, r.h - 2 * t), c);
    }
    /// Per-corner rounded fill: radii are tl, tr, br, bl.
    pub fn round4(&mut self, r: Rect, rad: [f32; 4], c: Color) {
        if !self.visible(r) || c.a() == 0 {
            return;
        }
        let m = rad.iter().fold(0f32, |a, &b| a.max(b)).ceil() as i32;
        let m = m.min(r.h / 2 + 1).min(r.w / 2 + 1).max(0);
        self.fill(Rect::new(r.x, r.y + m, r.w, r.h - 2 * m), c);
        for band in 0..2 {
            let y0 = if band == 0 { r.y } else { (r.b() - m).max(r.y + m) };
            let y1 = if band == 0 { (r.y + m).min(r.b()) } else { r.b() };
            for y in y0..y1 {
                if y < self.clip.y || y >= self.clip.b() {
                    continue;
                }
                self.fill(Rect::new(r.x + m, y, r.w - 2 * m, 1), c);
                for i in 0..m {
                    for side in 0..2 {
                        let x = if side == 0 { r.x + i } else { r.r() - 1 - i };
                        if side == 1 && x < r.x + m {
                            continue;
                        }
                        let k = match (band, side) {
                            (0, 0) => 0,
                            (0, _) => 1,
                            (_, 1) => 2,
                            _ => 3,
                        };
                        let q = rad[k];
                        let dx = q - (i as f32 + 0.5);
                        let dyp = if band == 0 { (y - r.y) as f32 + 0.5 } else { (r.b() - 1 - y) as f32 + 0.5 };
                        let dy = q - dyp;
                        let cov = if dx > 0.0 && dy > 0.0 { q - (dx * dx + dy * dy).sqrt() + 0.5 } else { 1.0 };
                        self.px(x, y, c, cov);
                    }
                }
            }
        }
    }
    pub fn round(&mut self, r: Rect, rad: f32, c: Color) {
        self.round4(r, [rad; 4], c)
    }
    /// As `round` for edges between pixels, used by things in motion.
    pub fn roundf(&mut self, x: f32, y: f32, w: f32, h: f32, rad: f32, c: Color) {
        let r = Rect::new(x.floor() as i32, y.floor() as i32, w.ceil() as i32 + 1, h.ceil() as i32 + 1).inter(&self.clip);
        let rad = rad.min(w / 2.0).min(h / 2.0);
        for py in r.y..r.b() {
            for px in r.x..r.r() {
                let dx = (px as f32 + 0.5 - x - w / 2.0).abs() - w / 2.0 + rad;
                let dy = (py as f32 + 0.5 - y - h / 2.0).abs() - h / 2.0 + rad;
                let d = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - rad;
                self.px(px, py, c, 0.5 - d);
            }
        }
    }
    /// 1-device-pixel-class stroke along the inside of a rounded rect.
    pub fn round_stroke(&mut self, r: Rect, rad: f32, t: f32, c: Color) {
        if !self.visible(r) || c.a() == 0 {
            return;
        }
        let m = (rad.ceil() as i32).max(t.ceil() as i32).min(r.h / 2).min(r.w / 2);
        let ti = t.round().max(1.0) as i32;
        self.fill(Rect::new(r.x + m, r.y, r.w - 2 * m, ti), c);
        self.fill(Rect::new(r.x + m, r.b() - ti, r.w - 2 * m, ti), c);
        self.fill(Rect::new(r.x, r.y + m, ti, r.h - 2 * m), c);
        self.fill(Rect::new(r.r() - ti, r.y + m, ti, r.h - 2 * m), c);
        for j in 0..m {
            for i in 0..m {
                let dx = rad - (i as f32 + 0.5);
                let dy = rad - (j as f32 + 0.5);
                let cov = if dx > 0.0 && dy > 0.0 {
                    let d = (dx * dx + dy * dy).sqrt();
                    (rad - d + 0.5).clamp(0.0, 1.0) * (d - (rad - ti as f32) + 0.5).clamp(0.0, 1.0)
                } else if i < ti || j < ti {
                    1.0
                } else {
                    0.0
                };
                if cov > 0.0 {
                    self.px(r.x + i, r.y + j, c, cov);
                    self.px(r.r() - 1 - i, r.y + j, c, cov);
                    self.px(r.x + i, r.b() - 1 - j, c, cov);
                    self.px(r.r() - 1 - i, r.b() - 1 - j, c, cov);
                }
            }
        }
    }
    pub fn circle(&mut self, cx: f32, cy: f32, rad: f32, c: Color) {
        let (x0, x1) = ((cx - rad - 1.0) as i32, (cx + rad + 1.0) as i32);
        for y in (cy - rad - 1.0) as i32..=(cy + rad + 1.0) as i32 {
            for x in x0..=x1 {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                self.px(x, y, c, rad - (dx * dx + dy * dy).sqrt() + 0.5);
            }
        }
    }
    /// Blit premultiplied BGRA pixels.
    pub fn image(&mut self, x: i32, y: i32, w: i32, h: i32, px: &[u32], opacity: f32) {
        let r = Rect::new(x, y, w, h).inter(&self.clip);
        if r.empty() || px.len() < (w * h) as usize {
            return;
        }
        let o = (opacity * 255.0) as u32;
        for yy in r.y..r.b() {
            let row = self.row(yy);
            for xx in r.x..r.r() {
                let mut s = px[((yy - y) * w + xx - x) as usize];
                if o < 255 {
                    s = scale_px(s, o);
                }
                row[xx as usize] = over(row[xx as usize], s);
            }
        }
    }
}

/// Something painted aside, to be moved, turned or faded as a whole.
pub struct Layer {
    pub r: Rect,
    /// Pixels per row; rows start at the window's left edge
    pub w: i32,
    pub px: Vec<u32>,
}
/// How a layer is put back: offset, size and angle around a point, opacity.
#[derive(Clone, Copy)]
pub struct Put {
    pub dx: f32,
    pub dy: f32,
    pub scale: f32,
    pub deg: f32,
    pub at: (f32, f32),
    pub o: f32,
    /// Move by parts of a pixel
    pub fine: bool,
}
impl Default for Put {
    fn default() -> Self {
        Put { dx: 0.0, dy: 0.0, scale: 1.0, deg: 0.0, at: (0.0, 0.0), o: 1.0, fine: false }
    }
}
impl Layer {
    /// The middle of what is drawn on it.
    pub fn center(&self) -> (f32, f32) {
        let (mut x, mut y, mut n) = (0.0, 0.0, 0.0f32);
        for (i, p) in self.px.iter().enumerate().filter(|p| *p.1 != 0) {
            let a = (p >> 24) as f32;
            x += a * ((i as i32 % self.w) as f32 + 0.5);
            y += a * ((i as i32 / self.w + self.r.y) as f32 + 0.5);
            n += a;
        }
        (x / n.max(1.0), y / n.max(1.0))
    }
}
impl Canvas {
    pub fn put(&mut self, l: &Layer, t: Put) {
        let o = (t.o.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        if o == 0 {
            return;
        }
        let px = |x: i32, y: i32| if l.r.has(x, y) { l.px[((y - l.r.y) * l.w + x) as usize] } else { 0 };
        if t.scale == 1.0 && t.deg == 0.0 && !t.fine {
            // Text stays sharp on whole pixels.
            let dy = t.dy.round() as i32;
            let r = Rect { y: l.r.y + dy, ..l.r }.inter(&self.clip);
            for y in r.y..r.b() {
                let row = self.row(y);
                for x in r.x..r.r() {
                    let s = px(x, y - dy);
                    if s != 0 {
                        row[x as usize] = over(row[x as usize], if o < 255 { scale_px(s, o) } else { s });
                    }
                }
            }
            return;
        }
        let (sin, cos) = t.deg.to_radians().sin_cos();
        let far = (l.r.w as f32).hypot(l.r.h as f32) * t.scale;
        let b = if t.deg == 0.0 {
            let f = |v: i32, c: f32| c + (v as f32 - c) * t.scale;
            let (x0, y0) = ((f(l.r.x, t.at.0) + t.dx).floor() as i32 - 1, (f(l.r.y, t.at.1) + t.dy).floor() as i32 - 1);
            Rect::new(x0, y0, (l.r.w as f32 * t.scale) as i32 + 3, (l.r.h as f32 * t.scale) as i32 + 3)
        } else {
            Rect::new((t.at.0 + t.dx - far) as i32, (t.at.1 + t.dy - far) as i32, 2 * far as i32, 2 * far as i32)
        };
        let r = b.inter(&self.clip);
        for y in r.y..r.b() {
            for x in r.x..r.r() {
                let (dx, dy) = ((x as f32 + 0.5 - t.dx - t.at.0) / t.scale, (y as f32 + 0.5 - t.dy - t.at.1) / t.scale);
                let (sx, sy) = (t.at.0 + dx * cos + dy * sin - 0.5, t.at.1 - dx * sin + dy * cos - 0.5);
                let (ix, iy) = (sx.floor(), sy.floor());
                let (fx, fy) = (((sx - ix) * 255.0) as u32, ((sy - iy) * 255.0) as u32);
                let (ix, iy) = (ix as i32, iy as i32);
                let c = [px(ix, iy), px(ix + 1, iy), px(ix, iy + 1), px(ix + 1, iy + 1)];
                if c == [0; 4] {
                    continue;
                }
                let mix = |a: u32, b: u32, f: u32| scale_px(a, 255 - f).wrapping_add(scale_px(b, f));
                let s = mix(mix(c[0], c[1], fx), mix(c[2], c[3], fx), fy);
                let row = self.row(y);
                row[x as usize] = over(row[x as usize], if o < 255 { scale_px(s, o) } else { s });
            }
        }
    }
}

// ---------------------------------------------------------------- text ----

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub enum Face {
    /// Segoe UI, what DirectUI content uses (theme font of TASKMANAGER parts).
    Ui,
    /// Segoe UI Variable, what the XAML islands use.
    Var,
    VarSemi,
    /// Segoe UI Variable widens as it gets smaller; one face per size used.
    VarSmall,
    VarSemi20,
    #[allow(dead_code)]
    VarSemi28,
    Fluent,
    #[allow(dead_code)]
    Mdl2,
}
const N_FACES: usize = 8;

/// A font at 96-dpi pixel size; `ct` selects GDI-style ClearType.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Font {
    pub face: Face,
    pub px: f32,
    pub ct: bool,
}
const fn dui(px: f32) -> Font {
    Font { face: Face::Ui, px, ct: true }
}
const fn xaml(face: Face, px: f32) -> Font {
    Font { face, px, ct: false }
}
pub mod font {
    use super::*;
    /// Sizes come from the TASKMANAGER theme class: parts 17/18, 16, 14, 19, 25/44.
    pub const UI: Font = dui(12.0);
    pub const UI16: Font = dui(16.0);
    pub const UI_TITLE: Font = dui(28.0);
    pub const UI_DATA: Font = dui(20.0);
    pub const UI_SMALL: Font = dui(11.0);
    pub const X12: Font = xaml(Face::VarSmall, 12.0);
    pub const X14: Font = xaml(Face::Var, 14.0);
    pub const X14S: Font = xaml(Face::VarSemi, 14.0);
    pub const X20S: Font = xaml(Face::VarSemi20, 20.0);
    #[allow(dead_code)]
    pub const X28S: Font = xaml(Face::VarSemi28, 28.0);
    pub const I16: Font = xaml(Face::Fluent, 16.0);
    pub const I15: Font = xaml(Face::Fluent, 14.5);
    pub const I12: Font = xaml(Face::Fluent, 12.0);
    pub const I20: Font = xaml(Face::Fluent, 20.0);
    pub const I10: Font = xaml(Face::Fluent, 10.0);
    pub const I8: Font = xaml(Face::Fluent, 8.0);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Al {
    L,
    C,
    R,
}

struct FaceData {
    face: IDWriteFontFace,
    upem: f32,
    ascent: f32,
    descent: f32,
    gap: f32,
    map: HashMap<u32, (u16, i32)>,
    gdi_adv: HashMap<(u16, u16), f32>,
}

#[derive(Clone, Copy)]
struct Glyph {
    off: u32,
    x: i16,
    y: i16,
    w: u16,
    h: u16,
}

pub struct Text {
    f: IDWriteFactory2,
    fallback: Option<IDWriteFontFallback>,
    faces: Vec<FaceData>,
    fb_cache: HashMap<(u32, bool), usize>,
    /// (letter pair, semibold) -> em
    kerns: HashMap<(char, char, bool), f32>,
    glyphs: HashMap<u64, Glyph>,
    bits: Vec<u8>,
    luts: HashMap<(u32, bool), Box<[[u8; 256]; 3]>>,
    pub scale: f32,
}

const GAMMA: [f32; 4] = [0.1469 / 4.0, -0.8911 / 4.0, 1.4644 / 4.0, -0.3234 / 4.0];

fn build_lut(c: Color, ct: bool) -> Box<[[u8; 256]; 3]> {
    let ch = [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0];
    let light = ch[0] * 0.30 + ch[1] * 0.59 + ch[2] * 0.11;
    let contrast = if ct { 0.5 } else { 1.0 } * (4.0 * (0.75 - light)).clamp(0.0, 1.0);
    let intensity = ch[0] * 0.25 + ch[1] * 0.5 + ch[2] * 0.25;
    let mut t = Box::new([[0u8; 256]; 3]);
    for k in 0..3 {
        let f = if ct { ch[k] } else { intensity };
        for i in 0..256 {
            let a = i as f32 / 255.0;
            let a = a * (contrast + 1.0) / (a * contrast + 1.0);
            let a = a + a * (1.0 - a) * ((GAMMA[0] * f + GAMMA[1]) * a + (GAMMA[2] * f + GAMMA[3]));
            t[k][i] = (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
    }
    t
}

/// Scripts whose glyphs need real shaping rather than a 1:1 char map.
fn complex(c: u32) -> bool {
    matches!(c, 0x0300..=0x036f | 0x0590..=0x0fff | 0x1000..=0x109f | 0x1780..=0x18af | 0x200c..=0x200f | 0x202a..=0x202e | 0xfb1d..=0xfdff | 0xfe70..=0xfeff)
}

impl Text {
    pub fn new(scale: f32) -> windows::core::Result<Text> {
        unsafe {
            let f: IDWriteFactory2 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut coll = None;
            f.GetSystemFontCollection(&mut coll, false)?;
            let coll = coll.unwrap();
            let find = |names: &[&str], w: i32| -> windows::core::Result<FaceData> {
                for n in names {
                    let h = windows::core::HSTRING::from(*n);
                    let (mut i, mut ok) = (0, Default::default());
                    coll.FindFamilyName(PCWSTR(h.as_ptr()), &mut i, &mut ok)?;
                    if ok.as_bool() {
                        let face = coll
                            .GetFontFamily(i)?
                            .GetFirstMatchingFont(DWRITE_FONT_WEIGHT(w), DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL)?
                            .CreateFontFace()?;
                        return Ok(Self::wrap(face));
                    }
                }
                Err(windows::core::Error::from_hresult(windows::core::HRESULT(0x80004005u32 as i32)))
            };
            // XAML sets the optical size axis to the size in points.
            let sized = |px: f32, w: i32| -> windows::core::Result<FaceData> {
                let base = find(&["Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI"], w)?;
                let made = base.face.cast::<IDWriteFontFace5>().and_then(|f| f.GetFontResource()).and_then(|r| {
                    let ax = |t: &[u8; 4], v: f32| DWRITE_FONT_AXIS_VALUE { axisTag: DWRITE_FONT_AXIS_TAG(u32::from_le_bytes(*t)), value: v };
                    r.CreateFontFace(DWRITE_FONT_SIMULATIONS_NONE, &[ax(b"wght", w as f32), ax(b"opsz", px * 0.75)])
                });
                Ok(match made {
                    Ok(f) => Self::wrap(f.cast()?),
                    Err(_) => base,
                })
            };
            let faces = vec![
                find(&["Segoe UI", "Arial"], 400)?,
                find(&["Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI"], 400)?,
                find(&["Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI"], 600)?,
                sized(12.0, 400)?,
                sized(20.0, 600)?,
                sized(28.0, 600)?,
                find(&["Segoe Fluent Icons", "Segoe MDL2 Assets", "Segoe UI"], 400)?,
                find(&["Segoe MDL2 Assets", "Segoe Fluent Icons", "Segoe UI"], 400)?,
            ];
            debug_assert_eq!(faces.len(), N_FACES);
            let fallback = f.GetSystemFontFallback().ok();
            Ok(Text { f, fallback, faces, fb_cache: HashMap::new(), kerns: HashMap::new(), glyphs: HashMap::new(), bits: Vec::new(), luts: HashMap::new(), scale })
        }
    }
    fn wrap(face: IDWriteFontFace) -> FaceData {
        let mut m = DWRITE_FONT_METRICS::default();
        unsafe { face.GetMetrics(&mut m) };
        FaceData {
            face,
            upem: m.designUnitsPerEm as f32,
            ascent: m.ascent as f32,
            descent: m.descent as f32,
            gap: m.lineGap as f32,
            map: HashMap::new(),
            gdi_adv: HashMap::new(),
        }
    }
    pub fn set_scale(&mut self, s: f32) {
        if s != self.scale {
            self.scale = s;
            self.trim();
        }
    }
    /// Letters stay drawn between frames unless very many have come together.
    pub fn tidy(&mut self) {
        if self.bits.len() > 768 << 10 {
            self.trim();
        }
    }
    pub fn trim(&mut self) {
        self.glyphs = HashMap::new();
        self.bits = Vec::new();
        self.luts = HashMap::new();
    }
    fn fallback_face(&mut self, c: u32, semi: bool) -> usize {
        if let Some(&i) = self.fb_cache.get(&(c, semi)) {
            return i;
        }
        let mut idx = 0;
        if let Some(fb) = &self.fallback {
            let mut b = [0u16; 2];
            let u: Vec<u16> = char::from_u32(c).unwrap_or(' ').encode_utf16(&mut b).to_vec();
            let n = u.len() as u32;
            let src: IDWriteTextAnalysisSource = OneRun { text: u }.into();
            unsafe {
                let (mut len, mut font, mut sc) = (0, None, 0.0);
                let r = fb.MapCharacters(&src, 0, n, None, windows::core::w!("Segoe UI"), DWRITE_FONT_WEIGHT(if semi { 600 } else { 400 }), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, &mut len, &mut font, &mut sc);
                if let (Ok(()), Some(ft)) = (r, font) {
                    if let Ok(face) = ft.CreateFontFace() {
                        let raw = face.as_raw();
                        idx = self.faces.iter().position(|f| f.face.as_raw() == raw).unwrap_or_else(|| {
                            self.faces.push(Self::wrap(face));
                            self.faces.len() - 1
                        });
                    }
                }
            }
        }
        self.fb_cache.insert((c, semi), idx);
        idx
    }
    /// char -> (face index, glyph, advance in device px)
    fn resolve(&mut self, c: char, font: Font) -> (usize, u16, f32) {
        let mut fi = font.face as usize;
        let (mut g, mut adv) = self.lookup(fi, c as u32);
        if g == 0 && c as u32 > 0x7f {
            fi = self.fallback_face(c as u32, font.face == Face::VarSemi);
            (g, adv) = self.lookup(fi, c as u32);
        }
        let em = font.px * self.scale;
        if font.ct {
            let key = (g, em.round() as u16);
            let fd = &mut self.faces[fi];
            let a = *fd.gdi_adv.entry(key).or_insert_with(|| unsafe {
                let mut m = DWRITE_GLYPH_METRICS::default();
                if fd.face.GetGdiCompatibleGlyphMetrics(em.round(), 1.0, None, false, &g, 1, &mut m, false).is_ok() {
                    (m.advanceWidth as f32 * em.round() / fd.upem).round()
                } else {
                    (adv as f32 * em / fd.upem).round()
                }
            });
            (fi, g, a)
        } else {
            (fi, g, adv as f32 * em / self.faces[fi].upem)
        }
    }
    fn lookup(&mut self, fi: usize, c: u32) -> (u16, i32) {
        let fd = &mut self.faces[fi];
        *fd.map.entry(c).or_insert_with(|| unsafe {
            let mut g = 0u16;
            let _ = fd.face.GetGlyphIndices(&c, 1, &mut g);
            let mut m = DWRITE_GLYPH_METRICS::default();
            let _ = fd.face.GetDesignGlyphMetrics(&g, 1, &mut m, false);
            (g, m.advanceWidth as i32)
        })
    }
    pub fn width(&mut self, s: &str, font: Font) -> f32 {
        let mut prev = ' ';
        s.chars().map(|c| self.resolve(c, font).2 + self.kern(std::mem::replace(&mut prev, c), c, font)).sum()
    }
    /// XAML text is kerned ("Ta" sits closer than its advances), DirectUI text is not.
    fn kern(&mut self, a: char, b: char, font: Font) -> f32 {
        if font.ct || font.face == Face::Fluent || !a.is_ascii_alphabetic() || !b.is_ascii_alphabetic() {
            return 0.0;
        }
        let semi = font.face != Face::Var && font.face != Face::VarSmall;
        let f = &self.f;
        font.px * self.scale * *self.kerns.entry((a, b, semi)).or_insert_with(|| unsafe {
            let w = |s: &[u16]| -> windows::core::Result<f32> {
                let wt = if semi { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
                let tf = f.CreateTextFormat(windows::core::w!("Segoe UI Variable Text"), None, wt, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 100.0, windows::core::w!("en-US"))?;
                let mut m = DWRITE_TEXT_METRICS::default();
                f.CreateTextLayout(s, &tf, 10000.0, 1000.0)?.GetMetrics(&mut m)?;
                Ok(m.width)
            };
            let (a, b) = (a as u16, b as u16);
            (|| Ok::<f32, windows::core::Error>((w(&[a, b])? - w(&[a])? - w(&[b])?) / 100.0))().unwrap_or(0.0)
        })
    }
    /// (ascent, line height) in device px.
    pub fn metrics(&self, font: Font) -> (f32, f32) {
        let fd = &self.faces[font.face as usize];
        let em = font.px * self.scale;
        let em = if font.ct { em.round() } else { em };
        let k = em / fd.upem;
        if font.ct {
            ((fd.ascent * k).round(), (fd.ascent * k).round() + (fd.descent * k).round())
        } else {
            (fd.ascent * k, (fd.ascent + fd.descent + fd.gap) * k)
        }
    }
    fn glyph(&mut self, fi: usize, g: u16, em: f32, sub: u32, ct: bool) -> Glyph {
        let key = (fi as u64) << 48 | (g as u64) << 32 | ((em * 16.0) as u64) << 8 | (sub as u64) << 1 | ct as u64;
        if let Some(v) = self.glyphs.get(&key) {
            return *v;
        }
        let v = unsafe { self.raster(fi, g, em, sub, ct) }.unwrap_or(Glyph { off: 0, x: 0, y: 0, w: 0, h: 0 });
        self.glyphs.insert(key, v);
        v
    }
    /// From 20 px on GDI also smooths vertically, which none of DirectWrite's modes
    /// reproduce, so GDI draws those glyphs itself.
    unsafe fn raster_gdi(&mut self, g: u16, em: i32) -> Option<Glyph> {
        let (w, h, ox, base) = (em * 3, em * 2, em, em * 3 / 2);
        let mut px = vec![0u32; (w * h) as usize];
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            let bm = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0);
            let f = CreateFontW(-em, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, windows::core::w!("Segoe UI"));
            if let Ok(bm) = bm {
                let old = (SelectObject(dc, bm.into()), SelectObject(dc, f.into()));
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, COLORREF(0xffffff));
                SetTextAlign(dc, TA_BASELINE);
                let _ = ExtTextOutW(dc, ox, base, ETO_GLYPH_INDEX, None, PCWSTR(&g), 1, None);
                let _ = GdiFlush();
                std::ptr::copy_nonoverlapping(bits as *const u32, px.as_mut_ptr(), px.len());
                SelectObject(dc, old.1);
                SelectObject(dc, old.0);
                let _ = DeleteObject(bm.into());
            }
            let _ = DeleteObject(f.into());
            let _ = DeleteDC(dc);
        }
        let hit = |i: usize| px[i] & 0xff_ffff != 0;
        let xs = |i: usize| (i as i32 % w, i as i32 / w);
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        for (x, y) in (0..px.len()).filter(|i| hit(*i)).map(xs) {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
        }
        if x0 >= x1 {
            return None;
        }
        // Undo GDI's gamma for white text; `blit` applies the one for the final colour.
        let lut = build_lut(Color::rgb(0xffffff), true);
        let inv: [Vec<u8>; 3] = std::array::from_fn(|k| (0..256i32).map(|v| (0..256usize).min_by_key(|i| (lut[k][*i] as i32 - v).abs()).unwrap() as u8).collect());
        let raw = |k: usize, v: u32| inv[k][v as usize];
        let off = self.bits.len() as u32;
        for y in y0..y1 {
            for x in x0..x1 {
                let c = Color(px[(y * w + x) as usize]);
                self.bits.extend([raw(0, c.r()), raw(1, c.g()), raw(2, c.b())]);
            }
        }
        Some(Glyph { off, x: (x0 - ox) as i16, y: (y0 - base) as i16, w: (x1 - x0) as u16, h: (y1 - y0) as u16 })
    }
    unsafe fn raster(&mut self, fi: usize, g: u16, em: f32, sub: u32, ct: bool) -> windows::core::Result<Glyph> {
        if ct && em >= 20.0 && fi == Face::Ui as usize {
            if let Some(v) = unsafe { self.raster_gdi(g, em.round() as i32) } {
                return Ok(v);
            }
        }
        let adv = 0f32;
        let off = DWRITE_GLYPH_OFFSET::default();
        let run = DWRITE_GLYPH_RUN {
            fontFace: std::mem::ManuallyDrop::new(Some(self.faces[fi].face.clone())),
            fontEmSize: em,
            glyphCount: 1,
            glyphIndices: &g,
            glyphAdvances: &adv,
            glyphOffsets: &off,
            isSideways: false.into(),
            bidiLevel: 0,
        };
        let x = sub as f32 / 4.0;
        let an: windows::core::Result<IDWriteGlyphRunAnalysis> = if ct {
            unsafe { self.f.cast::<IDWriteFactory>()?.CreateGlyphRunAnalysis(&run, 1.0, None, DWRITE_RENDERING_MODE_GDI_CLASSIC, DWRITE_MEASURING_MODE_GDI_CLASSIC, x, 0.0) }
        } else {
            unsafe { self.f.CreateGlyphRunAnalysis(&run, None, DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC, DWRITE_MEASURING_MODE_NATURAL, DWRITE_GRID_FIT_MODE_DEFAULT, DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE, x, 0.0) }
        };
        drop(std::mem::ManuallyDrop::into_inner(run.fontFace));
        let an = an?;
        let ty = if ct { DWRITE_TEXTURE_CLEARTYPE_3x1 } else { DWRITE_TEXTURE_ALIASED_1x1 };
        let r = unsafe { an.GetAlphaTextureBounds(ty)? };
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return Ok(Glyph { off: 0, x: 0, y: 0, w: 0, h: 0 });
        }
        let n = (w * h) as usize * if ct { 3 } else { 1 };
        let o = self.bits.len();
        self.bits.resize(o + n, 0);
        unsafe { an.CreateAlphaTexture(ty, &r, &mut self.bits[o..])? };
        Ok(Glyph { off: o as u32, x: r.left as i16, y: r.top as i16, w: w as u16, h: h as u16 })
    }

    fn blit(&mut self, cv: &mut Canvas, gl: Glyph, x: i32, y: i32, c: Color, ct: bool) {
        let r = Rect::new(x + gl.x as i32, y + gl.y as i32, gl.w as i32, gl.h as i32);
        let v = r.inter(&cv.clip);
        if v.empty() {
            return;
        }
        let key = (c.0 & 0xff_ffff, ct);
        let lut = self.luts.entry(key).or_insert_with(|| build_lut(c, ct));
        let a = c.a();
        let (cr, cg, cb) = (c.r(), c.g(), c.b());
        for yy in v.y..v.b() {
            let row = cv.row(yy);
            let so = gl.off as usize + (yy - r.y) as usize * gl.w as usize * if ct { 3 } else { 1 };
            for xx in v.x..v.r() {
                let i = (xx - r.x) as usize;
                if ct {
                    let t = &self.bits[so + i * 3..so + i * 3 + 3];
                    if t[0] | t[1] | t[2] == 0 {
                        continue;
                    }
                    let (ar, ag, ab) = (div255(lut[0][t[0] as usize] as u32 * a), div255(lut[1][t[1] as usize] as u32 * a), div255(lut[2][t[2] as usize] as u32 * a));
                    let d = row[xx as usize];
                    let m = |bg: u32, fg: u32, a: u32| div255(bg * (255 - a) + fg * a);
                    row[xx as usize] = (d & 0xff000000) | m(d >> 16 & 255, cr, ar) << 16 | m(d >> 8 & 255, cg, ag) << 8 | m(d & 255, cb, ab);
                } else {
                    let t = self.bits[so + i];
                    if t == 0 {
                        continue;
                    }
                    let al = div255(lut[0][t as usize] as u32 * a);
                    let s = al << 24 | div255(cr * al) << 16 | div255(cg * al) << 8 | div255(cb * al);
                    row[xx as usize] = over(row[xx as usize], s);
                }
            }
        }
    }

    /// Draw at a baseline-left position. Returns the end x.
    pub fn run(&mut self, cv: &mut Canvas, x: f32, base: i32, s: &str, font: Font, c: Color) -> f32 {
        if s.chars().any(|c| complex(c as u32)) {
            if let Some(e) = self.shaped(cv, x, base, s, font, c) {
                return e;
            }
        }
        let em = if font.ct { (font.px * self.scale).round() } else { font.px * self.scale };
        let (mut pen, mut prev) = (x, ' ');
        for ch in s.chars() {
            pen += self.kern(std::mem::replace(&mut prev, ch), ch, font);
            let (fi, g, adv) = self.resolve(ch, font);
            if pen + adv + em >= cv.clip.x as f32 && pen - em <= cv.clip.r() as f32 && g != 0 {
                let (ix, sub) = if font.ct {
                    (pen.round() as i32, 0)
                } else {
                    let q = (pen * 4.0).round() as i32;
                    (q >> 2, (q & 3) as u32)
                };
                let gl = self.glyph(fi, g, em, sub, font.ct);
                if gl.w > 0 {
                    self.blit(cv, gl, ix, base, c, font.ct);
                }
            }
            pen += adv;
        }
        pen
    }
    /// Full DirectWrite layout for scripts that need shaping / bidi.
    fn shaped(&mut self, cv: &mut Canvas, x: f32, base: i32, s: &str, font: Font, c: Color) -> Option<f32> {
        let u: Vec<u16> = s.encode_utf16().collect();
        let em = font.px * self.scale;
        let sink = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let w = unsafe {
            let tf = self.f.CreateTextFormat(windows::core::w!("Segoe UI"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, em, windows::core::w!("en-US")).ok()?;
            tf.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP).ok()?;
            let l = self.f.CreateTextLayout(&u, &tf, 10000.0, 100.0).ok()?;
            let r: IDWriteTextRenderer = RunSink { out: sink.clone() }.into();
            l.Draw(None, &r, 0.0, 0.0).ok()?;
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m).ok()?;
            m.width
        };
        for (face, gem, rx, glyphs) in sink.borrow().iter() {
            let raw = face.as_raw();
            let fi = self.faces.iter().position(|f| f.face.as_raw() == raw).unwrap_or_else(|| {
                self.faces.push(Self::wrap(face.clone()));
                self.faces.len() - 1
            });
            for (g, gx, gy) in glyphs {
                let gl = self.glyph(fi, *g, *gem, 0, font.ct);
                if gl.w > 0 {
                    self.blit(cv, gl, (x + rx + gx).round() as i32, base - gy.round() as i32, c, font.ct);
                }
            }
        }
        Some(x + w)
    }

    /// Vertically centred, single line, end-ellipsis text.
    pub fn draw(&mut self, cv: &mut Canvas, r: Rect, s: &str, font: Font, c: Color, al: Al) {
        if s.is_empty() || !cv.visible(r) {
            return;
        }
        let (asc, lh) = self.metrics(font);
        // The 12 px list face sits one pixel high in DirectUI's integer metrics.
        let base = r.y as f32 + (r.h as f32 - lh) / 2.0 + asc - if font.ct && font.px <= 12.0 { 1.0 } else { 0.0 };
        self.draw_at(cv, r, base.floor() as i32, s, font, c, al)
    }
    /// As `draw` but top aligned.
    pub fn draw_top(&mut self, cv: &mut Canvas, r: Rect, s: &str, font: Font, c: Color, al: Al) {
        let (asc, _) = self.metrics(font);
        self.draw_at(cv, r, r.y + asc.round() as i32, s, font, c, al)
    }
    pub fn draw_at(&mut self, cv: &mut Canvas, r: Rect, base: i32, s: &str, font: Font, c: Color, al: Al) {
        if r.w <= 0 {
            return;
        }
        let w = self.width(s, font);
        if w <= r.w as f32 + 0.5 {
            let x = match al {
                Al::L => r.x as f32,
                Al::C => r.x as f32 + (r.w as f32 - w) / 2.0,
                Al::R => r.r() as f32 - w,
            };
            self.run(cv, if font.ct { x.round() } else { x }, base, s, font, c);
        } else {
            let dots = if font.ct { "..." } else { "…" };
            let room = r.w as f32 - self.width(dots, font);
            let (mut acc, mut end) = (0.0, 0);
            for (i, ch) in s.char_indices() {
                acc += self.resolve(ch, font).2;
                if acc > room {
                    break;
                }
                end = i + ch.len_utf8();
            }
            let t = format!("{}{}", if font.ct { &s[..end] } else { s[..end].trim_end() }, dots);
            cv.with_clip(r, |cv| self.run(cv, r.x as f32, base, &t, font, c));
        }
    }
    /// Greedy word wrap. Returns lines.
    pub fn wrap_lines(&mut self, s: &str, font: Font, w: i32) -> Vec<String> {
        let mut out = Vec::new();
        for para in s.split('\n') {
            let para = para.trim_end_matches('\r');
            let (mut line, mut lw) = (String::new(), 0.0);
            for word in para.split_inclusive(' ') {
                let ww = self.width(word, font);
                if lw + self.width(word.trim_end(), font) > w as f32 && !line.is_empty() {
                    out.push(std::mem::take(&mut line).trim_end().to_string());
                    lw = 0.0;
                }
                if ww > w as f32 {
                    for ch in word.chars() {
                        let cw = self.resolve(ch, font).2;
                        if lw + cw > w as f32 && !line.is_empty() {
                            out.push(std::mem::take(&mut line));
                            lw = 0.0;
                        }
                        line.push(ch);
                        lw += cw;
                    }
                    continue;
                }
                line.push_str(word);
                lw += ww;
            }
            out.push(line);
        }
        out
    }
}

// ---- COM callbacks ----

#[windows::core::implement(IDWriteTextAnalysisSource)]
struct OneRun {
    text: Vec<u16>,
}
impl IDWriteTextAnalysisSource_Impl for OneRun_Impl {
    fn GetTextAtPosition(&self, p: u32, t: *mut *mut u16, l: *mut u32) -> windows::core::Result<()> {
        unsafe {
            if (p as usize) < self.text.len() {
                *t = self.text.as_ptr().add(p as usize) as *mut u16;
                *l = self.text.len() as u32 - p;
            } else {
                *t = std::ptr::null_mut();
                *l = 0;
            }
        }
        Ok(())
    }
    fn GetTextBeforePosition(&self, _: u32, t: *mut *mut u16, l: *mut u32) -> windows::core::Result<()> {
        unsafe {
            *t = std::ptr::null_mut();
            *l = 0;
        }
        Ok(())
    }
    fn GetParagraphReadingDirection(&self) -> DWRITE_READING_DIRECTION {
        DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
    }
    fn GetLocaleName(&self, _: u32, l: *mut u32, n: *mut *mut u16) -> windows::core::Result<()> {
        unsafe {
            *l = self.text.len() as u32;
            *n = windows::core::w!("en-US").as_ptr() as *mut u16;
        }
        Ok(())
    }
    fn GetNumberSubstitution(&self, _: u32, l: *mut u32, n: windows::core::OutRef<'_, IDWriteNumberSubstitution>) -> windows::core::Result<()> {
        unsafe { *l = self.text.len() as u32 };
        n.write(None)
    }
}

type Captured = Vec<(IDWriteFontFace, f32, f32, Vec<(u16, f32, f32)>)>;
#[windows::core::implement(IDWriteTextRenderer)]
struct RunSink {
    out: std::rc::Rc<std::cell::RefCell<Captured>>,
}
impl IDWritePixelSnapping_Impl for RunSink_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const core::ffi::c_void) -> windows::core::Result<windows::core::BOOL> {
        Ok(false.into())
    }
    fn GetCurrentTransform(&self, _: *const core::ffi::c_void, t: *mut DWRITE_MATRIX) -> windows::core::Result<()> {
        unsafe { *t = DWRITE_MATRIX { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, dx: 0.0, dy: 0.0 } };
        Ok(())
    }
    fn GetPixelsPerDip(&self, _: *const core::ffi::c_void) -> windows::core::Result<f32> {
        Ok(1.0)
    }
}
impl IDWriteTextRenderer_Impl for RunSink_Impl {
    fn DrawGlyphRun(&self, _: *const core::ffi::c_void, x: f32, _: f32, _: DWRITE_MEASURING_MODE, run: *const DWRITE_GLYPH_RUN, _: *const DWRITE_GLYPH_RUN_DESCRIPTION, _: windows::core::Ref<'_, windows::core::IUnknown>) -> windows::core::Result<()> {
        unsafe {
            let r = &*run;
            let Some(face) = (*r.fontFace).clone() else { return Ok(()) };
            let n = r.glyphCount as usize;
            let (mut pen, mut v) = (0.0, Vec::with_capacity(n));
            let rtl = r.bidiLevel & 1 == 1;
            for i in 0..n {
                let a = if r.glyphAdvances.is_null() { 0.0 } else { *r.glyphAdvances.add(i) };
                let o = if r.glyphOffsets.is_null() { DWRITE_GLYPH_OFFSET::default() } else { *r.glyphOffsets.add(i) };
                if rtl {
                    pen -= a;
                    v.push((*r.glyphIndices.add(i), pen - o.advanceOffset, o.ascenderOffset));
                } else {
                    v.push((*r.glyphIndices.add(i), pen + o.advanceOffset, o.ascenderOffset));
                    pen += a;
                }
            }
            self.out.borrow_mut().push((face, r.fontEmSize, x, v));
        }
        Ok(())
    }
    fn DrawUnderline(&self, _: *const core::ffi::c_void, _: f32, _: f32, _: *const DWRITE_UNDERLINE, _: windows::core::Ref<'_, windows::core::IUnknown>) -> windows::core::Result<()> {
        Ok(())
    }
    fn DrawStrikethrough(&self, _: *const core::ffi::c_void, _: f32, _: f32, _: *const DWRITE_STRIKETHROUGH, _: windows::core::Ref<'_, windows::core::IUnknown>) -> windows::core::Result<()> {
        Ok(())
    }
    fn DrawInlineObject(&self, _: *const core::ffi::c_void, _: f32, _: f32, _: windows::core::Ref<'_, IDWriteInlineObject>, _: windows::core::BOOL, _: windows::core::BOOL, _: windows::core::Ref<'_, windows::core::IUnknown>) -> windows::core::Result<()> {
        Ok(())
    }
}
