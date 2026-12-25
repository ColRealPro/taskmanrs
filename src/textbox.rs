//! Single-line edit control.
use crate::gfx::*;
use crate::list::Cx;

#[derive(Default, Clone)]
pub struct TextBox {
    pub text: Vec<char>,
    pub caret: usize,
    pub anchor: usize,
    pub focus: bool,
    pub password: bool,
    pub scroll: f32,
}
pub enum Edit {
    No,
    Moved,
    Changed,
}
impl TextBox {
    pub fn str(&self) -> String {
        self.text.iter().collect()
    }
    pub fn clear(&mut self) {
        self.text.clear();
        (self.caret, self.anchor) = (0, 0);
    }
    fn range(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
    fn cut(&mut self) -> bool {
        let (a, b) = self.range();
        self.text.drain(a..b);
        (self.caret, self.anchor) = (a, a);
        a != b
    }
    pub fn insert(&mut self, s: &str) {
        self.cut();
        for c in s.chars().filter(|c| !c.is_control()) {
            self.text.insert(self.caret, c);
            self.caret += 1;
        }
        self.anchor = self.caret;
    }
    pub fn all(&mut self) {
        (self.anchor, self.caret) = (0, self.text.len());
    }
    fn word(&self, back: bool) -> usize {
        let mut i = self.caret;
        let t = &self.text;
        if back {
            while i > 0 && t[i - 1].is_whitespace() {
                i -= 1;
            }
            while i > 0 && !t[i - 1].is_whitespace() {
                i -= 1;
            }
        } else {
            while i < t.len() && !t[i].is_whitespace() {
                i += 1;
            }
            while i < t.len() && t[i].is_whitespace() {
                i += 1;
            }
        }
        i
    }
    pub fn key(&mut self, vk: u16, ctrl: bool, shift: bool) -> Edit {
        let mv = |s: &mut Self, to: usize| {
            s.caret = to;
            if !shift {
                s.anchor = to;
            }
            Edit::Moved
        };
        match vk {
            0x25 => {
                let (a, b) = self.range();
                let to = if ctrl { self.word(true) } else if a != b && !shift { a } else { self.caret.saturating_sub(1) };
                mv(self, to)
            }
            0x27 => {
                let (a, b) = self.range();
                let to = if ctrl { self.word(false) } else if a != b && !shift { b } else { (self.caret + 1).min(self.text.len()) };
                mv(self, to)
            }
            0x24 => mv(self, 0),
            0x23 => {
                let e = self.text.len();
                mv(self, e)
            }
            0x08 | 0x2E => {
                if self.caret == self.anchor {
                    self.anchor = if vk == 8 { if ctrl { self.word(true) } else { self.caret.saturating_sub(1) } } else if ctrl { self.word(false) } else { (self.caret + 1).min(self.text.len()) };
                }
                if self.cut() { Edit::Changed } else { Edit::Moved }
            }
            0x41 if ctrl => {
                self.all();
                Edit::Moved
            }
            0x43 | 0x58 if ctrl => {
                let (a, b) = self.range();
                if a != b && !self.password {
                    set_clipboard(&self.text[a..b].iter().collect::<String>());
                    if vk == 0x58 {
                        self.cut();
                        return Edit::Changed;
                    }
                }
                Edit::Moved
            }
            0x56 if ctrl => {
                if let Some(s) = clipboard() {
                    self.insert(&s);
                    return Edit::Changed;
                }
                Edit::Moved
            }
            _ => Edit::No,
        }
    }
    fn shown(&self) -> String {
        if self.password { "●".repeat(self.text.len()) } else { self.str() }
    }
    fn x_of(&self, tx: &mut Text, i: usize, f: Font) -> f32 {
        let s: String = self.shown().chars().take(i).collect();
        tx.width(&s, f)
    }
    pub fn click(&mut self, tx: &mut Text, x: f32, f: Font, shift: bool) {
        let x = x + self.scroll;
        let mut best = (f32::MAX, 0);
        for i in 0..=self.text.len() {
            let d = (self.x_of(tx, i, f) - x).abs();
            if d < best.0 {
                best = (d, i);
            }
        }
        self.caret = best.1;
        if !shift {
            self.anchor = self.caret;
        }
    }
    pub fn paint(&mut self, cx: &mut Cx, r: Rect, f: Font, hint: &str, hint_col: Color) {
        let cxp = self.x_of(cx.tx, self.caret, f);
        self.scroll = self.scroll.min(cxp).max(cxp - r.w as f32 + 2.0).max(0.0);
        let (asc, lh) = cx.tx.metrics(f);
        let top = r.y as f32 + (r.h as f32 - lh) / 2.0;
        let (a, b) = self.range();
        let (xa, xb) = (self.x_of(cx.tx, a, f) - self.scroll, self.x_of(cx.tx, b, f) - self.scroll);
        let s = self.shown();
        let (sc, th, foc) = (self.scroll, cx.th, self.focus);
        let tx = &mut *cx.tx;
        cx.cv.with_clip(r, |cv| {
            if s.is_empty() {
                tx.draw(cv, r, hint, f, hint_col, Al::L);
            } else {
                let base = (top + asc).round() as i32;
                tx.run(cv, r.x as f32 - sc, base, &s, f, th.text);
                if a != b && foc {
                    let q = Rect::new(r.x + xa as i32, top as i32, (xb - xa).round() as i32, lh.ceil() as i32);
                    cv.fill(q, th.marked);
                    cv.with_clip(q, |cv| tx.run(cv, r.x as f32 - sc, base, &s, f, Color::rgb(0xffffff)));
                }
            }
            if foc && a == b {
                cv.fill(Rect::new(r.x + (cxp - sc) as i32, top as i32 + 1, (1.0f32 * tx.scale).round().max(1.0) as i32, lh as i32 - 1), th.text);
            }
        });
    }
}

pub fn set_clipboard(s: &str) {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    let w = crate::sys::util::wide(s);
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2) {
            let p = GlobalLock(g) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                let _ = GlobalUnlock(g);
                let _ = SetClipboardData(13, Some(windows::Win32::Foundation::HANDLE(g.0)));
            }
        }
        let _ = CloseClipboard();
    }
}
pub fn clipboard() -> Option<String> {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    unsafe {
        OpenClipboard(None).ok()?;
        let r = GetClipboardData(13).ok().and_then(|h| {
            let g = windows::Win32::Foundation::HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() {
                return None;
            }
            let n = GlobalSize(g) / 2;
            let s = crate::sys::util::from_wide(std::slice::from_raw_parts(p, n));
            let _ = GlobalUnlock(g);
            Some(s)
        });
        let _ = CloseClipboard();
        r
    }
}
