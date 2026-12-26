//! Icon loading without the shell: `PrivateExtractIconsW` for binaries and a
//! small PNG decoder for packaged-app logos.
use super::util::wide;
use windows::core::BOOL;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[link(name = "user32")]
extern "system" {
    fn PrivateExtractIconsW(f: *const u16, i: i32, cx: i32, cy: i32, h: *mut HICON, id: *mut u32, n: u32, fl: u32) -> u32;
}

/// Premultiplied BGRA square bitmap.
pub type Pix = Box<[u32]>;

pub fn from_file(path: &str, index: i32, px: i32) -> Option<Pix> {
    let h = extract(path, index, px)?;
    let p = from_hicon(h, px);
    unsafe {
        let _ = DestroyIcon(h);
    }
    p
}
pub fn extract(path: &str, index: i32, px: i32) -> Option<HICON> {
    if path.is_empty() || path.len() > 255 {
        return None;
    }
    let mut w = wide(path);
    w.resize(260, 0);
    let (mut h, mut id) = (HICON::default(), 0u32);
    let n = unsafe { PrivateExtractIconsW(w.as_ptr(), index, px, px, &mut h, &mut id, 1, 0) };
    (n != 0 && n != u32::MAX && !h.is_invalid()).then_some(h)
}

pub fn from_hicon(h: HICON, px: i32) -> Option<Pix> {
    unsafe {
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: 40, biWidth: px, biHeight: -px, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let n = (px * px) as usize;
        let mut go = |fill: u32| -> Option<Pix> {
            let bmp = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let old = SelectObject(dc, bmp.into());
            std::slice::from_raw_parts_mut(bits as *mut u32, n).fill(fill);
            let _ = DrawIconEx(dc, 0, 0, h, px, px, 0, None, DI_NORMAL);
            let _ = GdiFlush();
            let v: Pix = std::slice::from_raw_parts(bits as *const u32, n).into();
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
            Some(v)
        };
        // Alpha icons drawn on transparent black give premultiplied pixels;
        // mask-only icons never touch alpha and are recovered from two passes.
        let a = go(0);
        let out = match a {
            Some(a) if a.iter().any(|p| p >> 24 != 0) => Some(a),
            Some(a) => go(0x00ff_ffff).map(|b| a.iter().zip(b.iter()).map(|(k, w)| if (k ^ w) & 0xffffff == 0xffffff { 0 } else { k | 0xff00_0000 }).collect()),
            None => None,
        };
        let _ = DeleteDC(dc);
        out
    }
}

/// Icon a window advertises (used by apps whose exe carries none).
pub fn _from_window(w: windows::Win32::Foundation::HWND, px: i32) -> Option<Pix> {
    let h = unsafe { HICON(GetClassLongPtrW(w, GCLP_HICONSM) as _) };
    (!h.is_invalid()).then(|| from_hicon(h, px)).flatten()
}

pub fn from_png(path: &str, px: i32) -> Option<Pix> {
    let (w, h, v) = png(&std::fs::read(path).ok()?)?;
    Some(resample(w, h, &v, px))
}

/// Box filter to `px`×`px` in premultiplied space.
fn resample(w: usize, h: usize, v: &[u32], px: i32) -> Pix {
    let n = px as usize;
    if w == n && h == n {
        return v.into();
    }
    let mut out = vec![0u32; n * n];
    let s = w.max(h) as f32 / n as f32;
    let (ox, oy) = ((n as f32 * s - w as f32) / 2.0, (n as f32 * s - h as f32) / 2.0);
    for y in 0..n {
        for x in 0..n {
            let (x0, x1) = (x as f32 * s - ox, (x + 1) as f32 * s - ox);
            let (y0, y1) = (y as f32 * s - oy, (y + 1) as f32 * s - oy);
            let mut acc = [0f32; 4];
            let mut yy = y0.floor() as i32;
            while (yy as f32) < y1 {
                let wy = (y1.min(yy as f32 + 1.0) - y0.max(yy as f32)).max(0.0);
                let mut xx = x0.floor() as i32;
                while (xx as f32) < x1 {
                    let wx = (x1.min(xx as f32 + 1.0) - x0.max(xx as f32)).max(0.0);
                    if xx >= 0 && yy >= 0 && (xx as usize) < w && (yy as usize) < h {
                        let p = v[yy as usize * w + xx as usize];
                        for (k, a) in acc.iter_mut().enumerate() {
                            *a += (p >> (k * 8) & 255) as f32 * wx * wy;
                        }
                    }
                    xx += 1;
                }
                yy += 1;
            }
            out[y * n + x] = acc.iter().enumerate().fold(0, |o, (k, a)| o | ((a / (s * s) + 0.5).min(255.0) as u32) << (k * 8));
        }
    }
    out.into()
}

pub fn png(b: &[u8]) -> Option<(usize, usize, Vec<u32>)> {
    if b.get(..8)? != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let be = |o: usize| b.get(o..o + 4).map(|x| u32::from_be_bytes(x.try_into().unwrap()) as usize);
    let (mut o, mut z, mut pal, mut trns) = (8, Vec::new(), &[][..], &[][..]);
    let (mut w, mut h, mut depth, mut ct) = (0, 0, 0u8, 0u8);
    while let Some(l) = be(o) {
        let d = b.get(o + 8..o + 8 + l)?;
        match &b[o + 4..o + 8] {
            b"IHDR" => {
                (w, h, depth, ct) = (be(o + 8)?, be(o + 12)?, *d.get(8)?, *d.get(9)?);
                let known = match ct { 0 => matches!(depth, 1 | 2 | 4 | 8 | 16), 3 => matches!(depth, 1 | 2 | 4 | 8), 2 | 4 | 6 => matches!(depth, 8 | 16), _ => false };
                if !known || *d.get(12)? != 0 || w == 0 || h == 0 || w > 2048 || h > 2048 {
                    return None;
                }
            }
            b"PLTE" => pal = d,
            b"tRNS" => trns = d,
            b"IDAT" => z.extend_from_slice(d),
            b"IEND" => break,
            _ => {}
        }
        o += 12 + l;
    }
    if w == 0 {
        return None;
    }
    let ch = match ct { 0 | 3 => 1, 2 => 3, 4 => 2, 6 => 4, _ => return None };
    let bpp = (ch * depth as usize).div_ceil(8);
    let stride = (w * ch * depth as usize).div_ceil(8);
    let mut raw = inflate(z.get(2..)?, (stride + 1) * h)?;
    if raw.len() < (stride + 1) * h {
        return None;
    }
    let mut out = Vec::with_capacity(w * h);
    let mut prev = vec![0u8; stride];
    for y in 0..h {
        let f = raw[y * (stride + 1)];
        let row = &mut raw[y * (stride + 1) + 1..(y + 1) * (stride + 1)];
        for i in 0..stride {
            let a = if i >= bpp { row[i - bpp] } else { 0 } as i32;
            let c = if i >= bpp { prev[i - bpp] } else { 0 } as i32;
            let u = prev[i] as i32;
            let p = match f {
                1 => a,
                2 => u,
                3 => (a + u) / 2,
                4 => {
                    let p = a + u - c;
                    let (pa, pb, pc) = ((p - a).abs(), (p - u).abs(), (p - c).abs());
                    if pa <= pb && pa <= pc { a } else if pb <= pc { u } else { c }
                }
                _ => 0,
            };
            row[i] = row[i].wrapping_add(p as u8);
        }
        prev.copy_from_slice(row);
        for x in 0..w {
            let s = |k: usize| -> u32 {
                match depth {
                    8 => row[x * ch + k] as u32,
                    16 => row[(x * ch + k) * 2] as u32,
                    d => {
                        let d = d as usize;
                        (row[x * d / 8] >> (8 - d - x * d % 8)) as u32 & ((1 << d) - 1)
                    }
                }
            };
            let (r, g, bl, a) = match ct {
                0 => {
                    let v = if depth < 8 { s(0) * 255 / ((1 << depth) - 1) } else { s(0) };
                    (v, v, v, 255)
                }
                2 => (s(0), s(1), s(2), 255),
                3 => {
                    let i = s(0) as usize;
                    let p = pal.get(i * 3..i * 3 + 3)?;
                    (p[0] as u32, p[1] as u32, p[2] as u32, trns.get(i).copied().unwrap_or(255) as u32)
                }
                4 => (s(0), s(0), s(0), s(1)),
                _ => (s(0), s(1), s(2), s(3)),
            };
            let m = |v: u32| (v * a + 127) / 255;
            out.push(a << 24 | m(r) << 16 | m(g) << 8 | m(bl));
        }
    }
    Some((w, h, out))
}

/// Minimal DEFLATE decoder. Stops at `cap` bytes, however much more there is.
fn inflate(b: &[u8], cap: usize) -> Option<Vec<u8>> {
    struct Bits<'a>(&'a [u8], usize, u32, u32);
    impl Bits<'_> {
        fn get(&mut self, n: u32) -> Option<u32> {
            while self.3 < n {
                self.2 |= (*self.0.get(self.1)? as u32) << self.3;
                self.1 += 1;
                self.3 += 8;
            }
            let v = self.2 & ((1u32 << n) - 1);
            self.2 >>= n;
            self.3 -= n;
            Some(v)
        }
    }
    struct Huff([u16; 16], Vec<u16>);
    impl Huff {
        fn new(l: &[u8]) -> Huff {
            let mut c = [0u16; 16];
            l.iter().for_each(|&x| c[x as usize] += 1);
            c[0] = 0;
            let mut o = [0u16; 16];
            for i in 1..16 {
                o[i] = o[i - 1] + c[i - 1];
            }
            let mut s = vec![0u16; l.len()];
            for (i, &x) in l.iter().enumerate() {
                if x != 0 {
                    s[o[x as usize] as usize] = i as u16;
                    o[x as usize] += 1;
                }
            }
            Huff(c, s)
        }
        fn dec(&self, b: &mut Bits) -> Option<u16> {
            let (mut code, mut first, mut idx) = (0i32, 0i32, 0i32);
            for l in 1..16 {
                code |= b.get(1)? as i32;
                let c = self.0[l] as i32;
                if code - c < first {
                    return self.1.get((idx + code - first) as usize).copied();
                }
                idx += c;
                first = (first + c) << 1;
                code <<= 1;
            }
            None
        }
    }
    const LB: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
    const LE: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
    const DB: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
    let mut s = Bits(b, 0, 0, 0);
    let mut out: Vec<u8> = Vec::with_capacity(cap);
    loop {
        if out.len() >= cap {
            return Some(out);
        }
        let last = s.get(1)?;
        let (lit, dist) = match s.get(2)? {
            0 => {
                (s.2, s.3) = (0, 0);
                let n = u16::from_le_bytes([*b.get(s.1)?, *b.get(s.1 + 1)?]) as usize;
                out.extend_from_slice(b.get(s.1 + 4..s.1 + 4 + n)?);
                s.1 += 4 + n;
                if last == 1 {
                    return Some(out);
                }
                continue;
            }
            1 => {
                let mut l = [8u8; 288];
                l[144..256].fill(9);
                l[256..280].fill(7);
                (Huff::new(&l), Huff::new(&[5; 30]))
            }
            2 => {
                let (hl, hd, hc) = (s.get(5)? as usize + 257, s.get(5)? as usize + 1, s.get(4)? as usize + 4);
                let mut cl = [0u8; 19];
                for &i in [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15].iter().take(hc) {
                    cl[i] = s.get(3)? as u8;
                }
                let ch = Huff::new(&cl);
                let mut l = Vec::with_capacity(320);
                while l.len() < hl + hd {
                    match ch.dec(&mut s)? {
                        16 => {
                            let p = *l.last()?;
                            for _ in 0..3 + s.get(2)? {
                                l.push(p)
                            }
                        }
                        17 => {
                            for _ in 0..3 + s.get(3)? {
                                l.push(0)
                            }
                        }
                        18 => {
                            for _ in 0..11 + s.get(7)? {
                                l.push(0)
                            }
                        }
                        v => l.push(v as u8),
                    }
                }
                (Huff::new(&l[..hl]), Huff::new(&l[hl..hl + hd]))
            }
            _ => return None,
        };
        while out.len() < cap {
            let c = lit.dec(&mut s)? as usize;
            if c < 256 {
                out.push(c as u8);
            } else if c == 256 {
                break;
            } else {
                let n = *LB.get(c - 257)? as usize + s.get(LE[c - 257] as u32)? as usize;
                let d = dist.dec(&mut s)? as usize;
                let d = *DB.get(d)? as usize + s.get(if d < 2 { 0 } else { d as u32 / 2 - 1 })? as usize;
                let at = out.len().checked_sub(d)?;
                for i in 0..n {
                    out.push(out[at + i]);
                }
            }
        }
        if last == 1 {
            return Some(out);
        }
    }
}

/// Resize a loaded icon for another monitor scale.
pub fn rescale(src: &[u32], n: i32, m: i32) -> Pix {
    if n <= 0 || src.len() != (n * n) as usize {
        return vec![0; (m * m) as usize].into();
    }
    resample(n as usize, n as usize, src, m)
}
/// Icons embedded in the installed Task Manager.
pub mod tm {
    pub const APP: i32 = 0;
    pub const EXE: i32 = 1;
    pub const SERVICE: i32 = 2;
    pub const HOST: i32 = 3;
    pub const USER: i32 = 5;
    /// First of the 12 notification-area CPU levels
    pub const METER: i32 = 36;
}
pub fn taskmgr() -> String {
    super::util::expand("%SystemRoot%\\System32\\Taskmgr.exe")
}
pub fn own(i: i32, px: i32) -> Option<Pix> {
    from_file(&taskmgr(), i, px)
}
/// Used when an app has no icon at all.
pub fn generic(px: i32) -> Option<Pix> {
    own(tm::EXE, px).or_else(|| from_file(&super::util::expand("%SystemRoot%\\System32\\imageres.dll"), 11, px))
}
#[allow(dead_code)]
const _: Option<BOOL> = None;
