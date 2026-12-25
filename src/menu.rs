//! Native popup menus.
use crate::app::Cmd;
use crate::sys::util::wide;
use std::cell::{Cell, RefCell};
use windows::core::{w, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum MI {
    Sep,
    /// label, command, enabled, checked
    Item(String, Cmd, bool, bool),
    /// Like `Item`, marked with a bullet
    Radio(String, Cmd, bool, bool),
    Sub(String, Vec<MI>, bool),
}
impl MI {
    pub fn item(l: &str, c: Cmd, on: bool) -> MI {
        MI::Item(l.into(), c, on, false)
    }
    pub fn check(l: &str, c: Cmd, v: bool) -> MI {
        MI::Item(l.into(), c, true, v)
    }
    pub fn radio(l: &str, c: Cmd, v: bool) -> MI {
        MI::Radio(l.into(), c, true, v)
    }
    pub fn sub(l: &str, v: Vec<MI>) -> MI {
        MI::Sub(l.into(), v, true)
    }
    pub fn enable(mut self, on: bool) -> MI {
        if let MI::Item(_, _, e, _) | MI::Radio(_, _, e, _) | MI::Sub(_, _, e) = &mut self {
            *e = on;
        }
        self
    }
}

/// What the owner-drawn items need besides their state.
#[derive(Default)]
struct Look {
    text: String,
    first: bool,
    last: bool,
    radio: bool,
    sub: bool,
}
thread_local! {
    static LOOK: RefCell<Vec<Look>> = const { RefCell::new(Vec::new()) };
    static DARK: Cell<bool> = const { Cell::new(false) };
}
pub struct Menu(pub Vec<MI>);
impl Menu {
    fn build(v: &[MI], ids: &mut Vec<Cmd>, look: &mut Vec<Look>) -> HMENU {
        unsafe {
            let m = CreatePopupMenu().unwrap_or_default();
            // No separator at either end or next to another one
            let keep: Vec<&MI> = v.iter().enumerate().filter(|(i, x)| !matches!(x, MI::Sep) || (v[..*i].iter().any(|y| !matches!(y, MI::Sep)) && v.get(i + 1).is_some_and(|y| !matches!(y, MI::Sep)))).map(|x| x.1).collect();
            let mut bold = false;
            for (n, i) in keep.iter().enumerate() {
                let mut w = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_FTYPE | MIIM_DATA | MIIM_STATE | MIIM_ID, fType: MFT_OWNERDRAW, dwItemData: look.len(), ..Default::default() };
                let mut k = Look { first: n == 0, last: n + 1 == keep.len(), ..Default::default() };
                match i {
                    MI::Sep => w.fType |= MFT_SEPARATOR,
                    MI::Item(l, c, on, chk) | MI::Radio(l, c, on, chk) => {
                        ids.push(*c);
                        w.wID = ids.len() as u32;
                        k.text = l.clone();
                        k.radio = matches!(i, MI::Radio(..));
                        w.fState = if *on { MFS_ENABLED } else { MFS_GRAYED } | if *chk { MFS_CHECKED } else { MFS_UNCHECKED };
                        if k.radio {
                            w.fType |= MFT_RADIOCHECK;
                        }
                        if !bold && *on && matches!(c, Cmd::Expand | Cmd::Collapse | Cmd::SwitchTo | Cmd::Restore) {
                            bold = true;
                            w.fState |= MFS_DEFAULT;
                        }
                    }
                    MI::Sub(l, _, on) => {
                        k.text = l.clone();
                        k.sub = true;
                        w.fState = if *on { MFS_ENABLED } else { MFS_GRAYED };
                    }
                }
                // The text stays on the item for screen readers.
                let mut t = wide(&k.text);
                look.push(k);
                if let MI::Sub(_, s, _) = i {
                    w.fMask |= MIIM_SUBMENU;
                    w.hSubMenu = Self::build(s, ids, look);
                }
                if !matches!(i, MI::Sep) {
                    w.fMask |= MIIM_STRING;
                    w.dwTypeData = PWSTR(t.as_mut_ptr());
                }
                let _ = InsertMenuItemW(m, n as u32, true, &w);
            }
            m
        }
    }
    /// Blocks in the menu's own message loop. `at` is in client pixels; None = at the cursor.
    pub fn show(&self, h: HWND, at: Option<(i32, i32)>) -> Option<Cmd> {
        let (mut ids, mut look) = (Vec::new(), Vec::new());
        let m = Self::build(&self.0, &mut ids, &mut look);
        LOOK.set(look);
        unsafe {
            let mut p = POINT::default();
            if let Some((x, y)) = at {
                p = POINT { x, y };
                let _ = ClientToScreen(h, &mut p);
            } else {
                let _ = GetCursorPos(&mut p);
            }
            let br = CreateSolidBrush(back());
            let _ = SetMenuInfo(m, &MENUINFO { cbSize: size_of::<MENUINFO>() as u32, fMask: MIM_BACKGROUND | MIM_APPLYTOSUBMENUS, hbrBack: br, ..Default::default() });
            let r = TrackPopupMenuEx(m, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, p.x, p.y, h, None).0;
            let _ = DestroyMenu(m);
            let _ = DeleteObject(br.into());
            ids.get((r as usize).wrapping_sub(1)).copied()
        }
    }
    /// One line per item, for `--shot`.
    pub fn text(&self) -> String {
        fn go(v: &[MI], ind: usize, o: &mut String) {
            for i in v {
                let (l, on, m) = match i {
                    MI::Sep => ("---", true, ""),
                    MI::Item(l, _, on, c) => (l.as_str(), *on, if *c { " [x]" } else { "" }),
                    MI::Radio(l, _, on, c) => (l.as_str(), *on, if *c { " (o)" } else { "" }),
                    MI::Sub(l, _, on) => (l.as_str(), *on, " >"),
                };
                *o += &format!("{}{l}{m}{}\n", "    ".repeat(ind), if on { "" } else { " (off)" });
                if let MI::Sub(_, s, _) = i {
                    go(s, ind + 1, o);
                }
            }
        }
        let mut o = String::new();
        go(&self.0, 0, &mut o);
        o
    }
    /// Every item drawn below the other, the `hot`th one selected: what `show` puts on screen.
    #[cfg(test)]
    pub fn picture(&self, hot: usize, dark: bool) -> (i32, i32, Vec<u32>) {
        DARK.set(dark);
        let mut look = Vec::new();
        let m = Self::build(&self.0, &mut Vec::new(), &mut look);
        LOOK.set(look);
        unsafe {
            let n = GetMenuItemCount(Some(m));
            let (mut w, mut h, mut v) = (0, 0, Vec::new());
            for i in 0..n {
                let mut q = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_DATA | MIIM_STATE, ..Default::default() };
                let _ = GetMenuItemInfoW(m, i as u32, true, &mut q);
                let mut z = MEASUREITEMSTRUCT { itemData: q.dwItemData, ..Default::default() };
                measure(HWND::default(), &mut z);
                w = w.max(z.itemWidth as i32);
                v.push((q, h, z.itemHeight as i32));
                h += z.itemHeight as i32;
            }
            let dc = CreateCompatibleDC(None);
            let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut p = std::ptr::null_mut();
            let b = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut p, None, 0).unwrap();
            SelectObject(dc, b.into());
            for (i, (q, y, ih)) in v.iter().enumerate() {
                let has = |f: MENU_ITEM_STATE, o: ODS_FLAGS| if q.fState.0 & f.0 != 0 { o.0 } else { 0 };
                let st = has(MFS_GRAYED, ODS_DISABLED) | has(MFS_CHECKED, ODS_CHECKED) | has(MFS_DEFAULT, ODS_DEFAULT) | if i == hot { ODS_SELECTED.0 } else { ODS_NOACCEL.0 };
                draw(HWND::default(), &DRAWITEMSTRUCT { hDC: dc, itemData: q.dwItemData, itemState: ODS_FLAGS(st), rcItem: RECT { left: 0, top: *y, right: w, bottom: y + ih }, ..Default::default() });
            }
            let _ = GdiFlush();
            let px = std::slice::from_raw_parts(p as *const u32, (w * h) as usize).to_vec();
            let _ = DestroyMenu(m);
            let _ = DeleteDC(dc);
            let _ = DeleteObject(b.into());
            (w, h, px)
        }
    }
}

// ---- drawing: the shell's immersive context menu, which Task Manager uses for every popup ---------
const POPUP: i32 = 9;
const BORDERS: i32 = 10;
const SEPARATOR: i32 = 15;
const ITEM: i32 = 27;
fn theme() -> HTHEME {
    unsafe { OpenThemeData(None, if DARK.get() { w!("DarkMode_ImmersiveStart::Menu") } else { w!("ImmersiveStart::Menu") }) }
}
fn back() -> COLORREF {
    unsafe {
        let t = theme();
        let c = GetThemeColor(t, POPUP, 0, TMT_FILLCOLOR).unwrap_or(if DARK.get() { COLORREF(0x2B2B2B) } else { COLORREF(0xF3F3F3) });
        let _ = CloseThemeData(t);
        c
    }
}
fn font(t: HTHEME, dpi: i32, bold: bool) -> HFONT {
    unsafe {
        let mut n = NONCLIENTMETRICSW { cbSize: size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default() };
        let _ = SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS.0, n.cbSize, Some(&mut n as *mut _ as _), 0, dpi as u32);
        let mut f = LOGFONTW::default();
        if GetThemeFont(t, None, ITEM, 0, TMT_FONT.0 as i32, &mut f).is_err() {
            f = n.lfMenuFont;
        }
        f.lfHeight = n.lfMenuFont.lfHeight;
        if bold {
            f.lfWeight = 700;
        }
        CreateFontIndirectW(&f)
    }
}
fn text_size(dc: HDC, s: &str) -> (i32, i32) {
    let mut r = RECT::default();
    unsafe { DrawTextW(dc, &mut s.encode_utf16().collect::<Vec<_>>(), &mut r, DT_SINGLELINE | DT_CALCRECT) };
    (r.right, r.bottom)
}
/// The theme selects a regular font for the system's scale; `want` has the right height and weight.
unsafe extern "system" fn scaled(dc: HDC, s: PWSTR, n: i32, r: *mut RECT, fl: u32, want: LPARAM) -> i32 {
    unsafe {
        let mut l = LOGFONTW::default();
        GetObjectW(GetCurrentObject(dc, OBJ_FONT), size_of::<LOGFONTW>() as i32, Some(&mut l as *mut _ as _));
        let want = &*(want.0 as *const LOGFONTW);
        (l.lfHeight, l.lfWeight) = (want.lfHeight, want.lfWeight);
        let f = CreateFontIndirectW(&l);
        let old = SelectObject(dc, f.into());
        let h = DrawTextW(dc, std::slice::from_raw_parts_mut(s.0, n.max(0) as usize), r, DRAW_TEXT_FORMAT(fl));
        SelectObject(dc, old);
        let _ = DeleteObject(f.into());
        h
    }
}
/// Composited text, so grey anti-aliasing like the rest of the shell.
fn say(t: HTHEME, to: HDC, f: HFONT, st: i32, s: &str, fl: DRAW_TEXT_FORMAT, r: &RECT) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    unsafe {
        let dc = CreateCompatibleDC(Some(to));
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut p = std::ptr::null_mut();
        if let Ok(b) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut p, None, 0) {
            let ob = SelectObject(dc, b.into());
            let mut l = LOGFONTW::default();
            GetObjectW(f.into(), size_of::<LOGFONTW>() as i32, Some(&mut l as *mut _ as _));
            let o = DTTOPTS { dwSize: size_of::<DTTOPTS>() as u32, dwFlags: DTTOPTS_FLAGS(DTT_COMPOSITED.0 | DTT_CALLBACK.0), pfnDrawTextCallback: Some(scaled), lParam: LPARAM(&l as *const _ as isize), ..Default::default() };

            let _ = DrawThemeTextEx(t, dc, ITEM, st, &s.encode_utf16().collect::<Vec<_>>(), fl, &mut RECT { left: 0, top: 0, right: w, bottom: h }, Some(&o));
            let _ = AlphaBlend(to, r.left, r.top, w, h, dc, 0, 0, w, h, BLENDFUNCTION { SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() });
            SelectObject(dc, ob);
            let _ = DeleteObject(b.into());
        }
        let _ = DeleteDC(dc);
    }
}
/// Gives the popup that shows `m` its small round corners and quiet border. An
/// owner-drawn menu gets neither from Windows, so this is done with its first item.
fn shape(m: HMENU, t: HTHEME) {
    const MN_GETHMENU: u32 = 0x1E1;
    const DONE: windows::core::PCWSTR = w!("TaskManRsMenuShape");
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::core::BOOL {
        unsafe {
            let (m, c) = *(l.0 as *const (HMENU, Option<COLORREF>));
            let mut n = [0u16; 8];
            let k = GetClassNameW(h, &mut n) as usize;
            if n[..k] != *w!("#32768").as_wide() || SendMessageW(h, MN_GETHMENU, None, None).0 != m.0 as isize {
                return true.into();
            }
            if GetPropW(h, DONE).is_invalid() {
                if let Some(c) = c {
                    let _ = DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR, &c as *const _ as _, 4);
                }
                let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUNDSMALL as *const _ as _, 4);
                let _ = SetPropW(h, DONE, Some(HANDLE(1 as _)));
            }
            false.into()
        }
    }
    unsafe {
        let a = (m, GetThemeColor(t, BORDERS, 0, TMT_FILLCOLORHINT).ok());
        let _ = EnumThreadWindows(windows::Win32::System::Threading::GetCurrentThreadId(), Some(each), LPARAM(&a as *const _ as isize));
    }
}
pub fn measure(h: HWND, m: &mut MEASUREITEMSTRUCT) {
    let dpi = unsafe { GetDpiForWindow(h) }.max(96) as i32;
    let d = |v: i32| (v * dpi + 48) / 96;
    LOOK.with_borrow(|v| unsafe {
        let Some(k) = v.get(m.itemData) else { return };
        if k.text.is_empty() {
            m.itemHeight = d(7) as u32;
            return;
        }
        let t = theme();
        let dc = GetDC(None);
        let f = font(t, dpi, false);
        let o = SelectObject(dc, f.into());
        let (w, hh) = text_size(dc, &k.text);
        SelectObject(dc, o);
        let _ = DeleteObject(f.into());
        ReleaseDC(None, dc);
        let _ = CloseThemeData(t);
        m.itemWidth = (w + d(93)) as u32;
        // The original measures vertically centred text in an empty box, which gives the lower half.
        let hh = (hh + 1) / 2;
        m.itemHeight = (if hh == 13 { 12 } else { hh } + d(16) + if k.first { d(2) } else { 0 } + if k.last { d(2) } else { 0 }) as u32;
    });
}
pub fn draw(h: HWND, i: &DRAWITEMSTRUCT) {
    let dpi = unsafe { GetDpiForWindow(h) }.max(96) as i32;
    let d = |v: i32| (v * dpi + 48) / 96;
    LOOK.with_borrow(|v| unsafe {
        let Some(k) = v.get(i.itemData) else { return };
        let (dc, on) = (i.hDC, |f: ODS_FLAGS| i.itemState.0 & f.0 != 0);
        let br = CreateSolidBrush(back());
        FillRect(dc, &i.rcItem, br);
        let _ = DeleteObject(br.into());
        let t = theme();
        shape(HMENU(i.hwndItem.0), t);
        let mut r = i.rcItem;
        r.top += if k.first { d(2) } else { 0 };
        r.bottom -= if k.last { d(2) } else { 0 };
        if let Ok(m) = GetThemeMargins(t, Some(dc), ITEM, 1, TMT_CONTENTMARGINS, None) {
            r.left += d(m.cxLeftWidth);
            r.right -= d(m.cxRightWidth);
        }
        if k.text.is_empty() {
            r.top += d(1);
            r.bottom -= 1;
            let _ = DrawThemeBackground(t, dc, SEPARATOR, 1, &r, None);
        } else {
            let hot = on(ODS_SELECTED);
            let st = if on(ODS_DISABLED) || on(ODS_GRAYED) { 3 + hot as i32 } else { 1 + hot as i32 };
            let _ = DrawThemeBackground(t, dc, ITEM, st, &r, None);
            SetBkMode(dc, TRANSPARENT);
            let f = font(t, dpi, on(ODS_DEFAULT));
            let fl = DT_SINGLELINE | DT_VCENTER | if on(ODS_NOACCEL) { DT_HIDEPREFIX } else { DRAW_TEXT_FORMAT(0) };
            let mut c = RECT { left: r.left + d(32), right: r.right - d(17), ..r };
            let (a, b) = k.text.split_once('\t').unwrap_or((&k.text, ""));
            say(t, dc, f, st, a, fl, &c);
            if !b.is_empty() {
                let o = SelectObject(dc, f.into());
                c.left = c.right - text_size(dc, b).0;
                SelectObject(dc, o);
                say(t, dc, f, st, b, fl, &c);
            }
            let _ = DeleteObject(f.into());
            let glyph = |g: u16, size: i32, x: i32| {
                let mut lf = LOGFONTW { lfHeight: size, lfWeight: 400, lfCharSet: DEFAULT_CHARSET, lfQuality: CLEARTYPE_QUALITY, ..Default::default() };
                lf.lfFaceName[..18].copy_from_slice(&wide("Segoe Fluent Icons")[..18]);
                let f = CreateFontIndirectW(&lf);
                let old = SelectObject(dc, f.into());
                let bg = back().0;
                let lum = 2 * (bg & 255) + 5 * (bg >> 8 & 255) + (bg >> 16 & 255);
                SetTextColor(dc, if hot { GetThemeColor(t, ITEM, st, TMT_TEXTCOLOR).unwrap_or_default() } else { COLORREF(if lum > 0x400 { 0 } else { 0xFF_FFFF }) });
                let y = r.top + (r.bottom - r.top - d(16)) / 2;
                DrawTextW(dc, &mut [g], &mut RECT { left: x, top: y, right: x + d(16), bottom: y + d(16) }, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                SelectObject(dc, old);
                let _ = DeleteObject(f.into());
            };
            if on(ODS_CHECKED) {
                if k.radio { glyph(0xE915, -d(16), d(8)) } else { glyph(0xF78C, -d(10), d(8)) }
            }
            if k.sub {
                // An odd size keeps the arrow symmetric.
                let s = -d(10);
                glyph(0xE974, if s & 1 == 0 { s - 1 } else { s }, r.right - d(20));
            }
        }
        let _ = CloseThemeData(t);
        // Or the system adds its own arrow
        ExcludeClipRect(dc, i.rcItem.left, i.rcItem.top, i.rcItem.right, i.rcItem.bottom);
    });
}
/// WM_MENUCHAR: the item this letter picks.
pub fn letter(c: u16, m: HMENU) -> LRESULT {
    let want = char::from_u32(c as u32).map(|c| c.to_lowercase().next().unwrap_or(c));
    LOOK.with_borrow(|v| unsafe {
        for p in 0..GetMenuItemCount(Some(m)).max(0) {
            let mut w = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_DATA, ..Default::default() };
            let _ = GetMenuItemInfoW(m, p as u32, true, &mut w);
            let k = v.get(w.dwItemData).and_then(|k| k.text.replace("&&", "").split_once('&').and_then(|x| x.1.chars().next()));
            if k.is_some() && k.map(|c| c.to_lowercase().next().unwrap_or(c)) == want {
                return LRESULT((2 << 16 | p) as isize);
            }
        }
        LRESULT(0)
    })
}
/// uxtheme's app-mode switch, the same one Explorer and Task Manager use.
pub fn set_dark(dark: bool) {
    DARK.set(dark);
    use windows::Win32::System::LibraryLoader::*;
    unsafe {
        let Ok(m) = LoadLibraryW(windows::core::w!("uxtheme.dll")) else { return };
        let f = |o: usize| GetProcAddress(m, windows::core::PCSTR(o as _));
        if let Some(p) = f(135) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(p);
            set(if dark { 2 } else { 3 });
        }
        if let Some(p) = f(136) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(p);
            flush();
        }
    }
}
