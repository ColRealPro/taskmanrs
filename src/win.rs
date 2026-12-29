//! The window itself: creation, message pump, DWM integration.
use crate::app::*;
use crate::engine::*;
use crate::gfx::Rect;
use crate::settings::*;
use crate::sys::util::*;
use crate::theme::Theme;
use crate::tray::{Tray, WM_TRAY};
use std::cell::{Cell, RefCell};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const CLASS: PCWSTR = w!("TaskManRsWindow");
const T_TIP: usize = 1;
const T_SAVE: usize = 2;
const T_ANIM: usize = 3;
const T_LATE: usize = 4;
const T_SWAP: usize = 5;

thread_local! {
    static APP: Cell<*mut App> = const { Cell::new(std::ptr::null_mut()) };
    static BUSY: Cell<bool> = const { Cell::new(false) };
    // State that can change while the app is borrowed, reconciled afterwards.
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static SIZE: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
    static SHOWN: Cell<bool> = const { Cell::new(true) };
    static RELEASING: Cell<bool> = const { Cell::new(false) };
    static TRACK: Cell<bool> = const { Cell::new(false) };
    static TIP: RefCell<(HWND, Vec<u16>)> = const { RefCell::new((HWND(std::ptr::null_mut()), Vec::new())) };
    static HIGH: Cell<u16> = const { Cell::new(0) };
}

/// Keeps the progress of a replacement moving on screen.
pub fn swap_timer(h: HWND) {
    unsafe { SetTimer(Some(h), T_SWAP, 100, None) };
}
/// Run `f` on the app unless it is already borrowed further up the stack, then
/// run anything modal it queued with the borrow released.
pub fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    let p = APP.get();
    if p.is_null() || BUSY.replace(true) {
        return None;
    }
    // SAFETY: single thread, BUSY excludes a second borrow, APP outlives the pump.
    let a = unsafe { &mut *p };
    let r = f(a);
    if a.active != ACTIVE.get() {
        a.active = ACTIVE.get();
        a.inv();
    }
    a.settle();
    if a.visible != SHOWN.get() {
        a.visible = SHOWN.get();
        if a.visible {
            a.rebuild();
            a.inv();
        }
    }
    let (w, h) = SIZE.get();
    if a.visible && w > 0 && (w, h) != (a.w, a.h) {
        a.resize(w, h);
        a.inv();
    }
    a.watch();
    let modal = std::mem::take(&mut a.modal);
    let h = a.hwnd;
    // The timer keeps things moving inside menus and window drags, which run their own loops.
    let ms = if crate::anim::busy() { 15 } else if a.needs_tick() || a.text_focus() { 40 } else { 0 };
    BUSY.set(false);
    if ms > 0 {
        unsafe { SetTimer(Some(h), T_ANIM, ms, None) };
    }
    for m in modal {
        m(h);
    }
    Some(r)
}

pub fn apply_theme(h: HWND, th: &Theme) {
    crate::menu::set_dark(th.dark);
    if h.is_invalid() {
        return;
    }
    unsafe {
        let d = BOOL::from(th.dark);
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &d as *const _ as _, 4);
        let b = if th.mica { DWMSBT_MAINWINDOW } else { DWMSBT_NONE };
        let _ = DwmSetWindowAttribute(h, DWMWA_SYSTEMBACKDROP_TYPE, &b as *const _ as _, 4);
        caption_color(h, th, ACTIVE.get());
    }
}
/// Inactive windows lose Mica to a solid colour, but DWM fills the caption strip
/// with a different one; match them so the top does not show a band. Active ones
/// get no fill, which also keeps the "accent colour on title bars" option out.
fn caption_color(h: HWND, th: &Theme, active: bool) {
    let c = th.base.0;
    let col = if th.mica && active { 0xFFFF_FFFEu32 } else { (c & 0xFF) << 16 | c & 0xFF00 | c >> 16 & 0xFF };
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_CAPTION_COLOR, &col as *const _ as _, 4);
    }
}
pub fn set_topmost(h: HWND, on: bool) {
    unsafe {
        let _ = SetWindowPos(h, Some(if on { HWND_TOPMOST } else { HWND_NOTOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}
pub fn restore(h: HWND) {
    unsafe {
        let _ = ShowWindow(h, if IsIconic(h).as_bool() { SW_RESTORE } else { SW_SHOW });
        let _ = SetForegroundWindow(h);
    }
}

// ---- tooltips ----------------------------------------------------------------
fn tool(h: HWND) -> TTTOOLINFOW {
    // Size without the trailing reserved pointer works with every comctl32.
    TTTOOLINFOW { cbSize: (size_of::<TTTOOLINFOW>() - size_of::<usize>()) as u32, uFlags: TTF_TRACK | TTF_ABSOLUTE, hwnd: h, uId: 1, ..Default::default() }
}
pub fn tip(h: HWND, t: String, xaml: bool) {
    TIP.with_borrow_mut(|v| {
        if !v.0.is_invalid() {
            unsafe { SendMessageW(v.0, TTM_TRACKACTIVATE, Some(WPARAM(0)), Some(LPARAM(&tool(h) as *const _ as isize))) };
        }
        v.1 = wide(&t);
    });
    unsafe {
        if t.is_empty() {
            let _ = KillTimer(Some(h), T_TIP);
        } else if !h.is_invalid() {
            SetTimer(Some(h), T_TIP, if xaml { 800 } else { 600 }, None);
        }
    }
}
fn show_tip(h: HWND, dark: bool) {
    TIP.with_borrow_mut(|v| unsafe {
        if v.1.len() < 2 {
            return;
        }
        if v.0.is_invalid() {
            let ic = INITCOMMONCONTROLSEX { dwSize: 8, dwICC: ICC_WIN95_CLASSES };
            let _ = InitCommonControlsEx(&ic);
            let Ok(t) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TRANSPARENT, w!("tooltips_class32"), None, WINDOW_STYLE(WS_POPUP.0 | TTS_NOPREFIX | TTS_ALWAYSTIP), 0, 0, 0, 0, Some(h), None, None, None) else { return };
            SendMessageW(t, TTM_SETMAXTIPWIDTH, None, Some(LPARAM(420)));
            v.0 = t;
            SendMessageW(t, TTM_ADDTOOLW, None, Some(LPARAM(&tool(h) as *const _ as isize)));
        }
        let _ = SetWindowTheme(v.0, if dark { w!("DarkMode_Explorer") } else { w!("Explorer") }, None);
        let mut i = tool(h);
        i.lpszText = PWSTR(v.1.as_mut_ptr());
        let l = Some(LPARAM(&i as *const _ as isize));
        SendMessageW(v.0, TTM_UPDATETIPTEXTW, None, l);
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        SendMessageW(v.0, TTM_TRACKPOSITION, None, Some(LPARAM(((p.y + 20) as u16 as isize) << 16 | p.x as u16 as isize)));
        SendMessageW(v.0, TTM_TRACKACTIVATE, Some(WPARAM(1)), l);
    });
}

// ---- creation -----------------------------------------------------------------
pub struct Opts {
    pub page: Option<usize>,
    /// Open behind other windows without taking focus
    pub quiet: bool,
    pub exit_ms: u32,
}
pub fn run(mut st: Settings, o: Opts) {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let sys = GetDpiForSystem() as f32 / 96.0;
        // Sampling starts before there is a window to show it in.
        let eng = start(st.interval(), (16.0 * sys).round() as i32);
        let page = o.page.map_or(st.page(), |p| PAGES.get(p).copied().unwrap_or(Page::Settings));
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            hIcon: LoadIconW(Some(inst.into()), PCWSTR(1 as _)).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let mut r = RECT { left: st.win[0], top: st.win[1], right: st.win[2], bottom: st.win[3] };
        let ok = st.win[0] != i32::MIN && !MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_invalid() && r.right - r.left > 100 && r.bottom - r.top > 100;
        if !ok {
            let (w, h) = ((983.0 * sys) as i32, (753.0 * sys) as i32);
            let mut wa = RECT::default();
            let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as _), Default::default());
            r = RECT { left: (wa.left + wa.right - w) / 2, top: (wa.top + wa.bottom - h) / 2, right: 0, bottom: 0 };
            (r.right, r.bottom) = (r.left + w, r.top + h);
        }
        let Ok(h) = CreateWindowExW(
            if o.quiet { WS_EX_NOACTIVATE } else { WINDOW_EX_STYLE(0) },
            CLASS,
            w!("Task Manager"),
            WS_OVERLAPPEDWINDOW,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            None,
            None,
            Some(inst.into()),
            None,
        ) else {
            return;
        };
        crate::mark("window created");
        // Lets a normal second launch raise an elevated window.
        let _ = ChangeWindowMessageFilterEx(h, WM_APP + 20, MSGFLT_ALLOW, None);
        let s = GetDpiForWindow(h) as f32 / 96.0;
        st.start_page = st.start_page.min(6);
        let (top, maxi) = (st.on_top != 0, st.maximized != 0);
        let mut a = Box::new(App::new(eng.clone(), st, Page::Processes, s));
        a.hwnd = h;
        a.load_app_icon();
        crate::mark("app built");
        apply_theme(h, &a.th);
        let m = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        let _ = DwmExtendFrameIntoClientArea(h, &m);
        let cloak = BOOL(1);
        let _ = DwmSetWindowAttribute(h, DWMWA_CLOAK, &cloak as *const _ as _, 4);
        a.go(page);
        APP.set(Box::into_raw(a));
        // Recalculate the frame now that WM_NCCALCSIZE removes the caption.
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        eng.attach(h);
        // The first snapshot is normally ready by now, so the first frame has rows.
        let t0 = std::time::Instant::now();
        // Known names take a few milliseconds more and would otherwise change under the eye.
        let wait = |ms| t0.elapsed().as_millis() < ms;
        while wait(60) && !eng.ready() || wait(25) && !eng.named.load(std::sync::atomic::Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        crate::mark("first snapshot");
        with(|a| a.on_snap());
        if o.quiet {
            let _ = SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        } else {
            let _ = ShowWindow(h, if maxi { SW_SHOWMAXIMIZED } else { SW_SHOW });
            if top {
                set_topmost(h, true);
            }
            let _ = SetForegroundWindow(h);
        }
        let _ = UpdateWindow(h);
        let cloak = BOOL(0);
        let _ = DwmSetWindowAttribute(h, DWMWA_CLOAK, &cloak as *const _ as _, 4);
        crate::mark("window visible");
        SetTimer(Some(h), T_SAVE, 3000, None);
        SetTimer(Some(h), T_LATE, 400, None);
        if o.exit_ms > 0 {
            SetTimer(Some(h), 9, o.exit_ms, None);
        }
        follow_effects();
        let mut m = MSG::default();
        let mut moved = None;
        loop {
            if crate::anim::busy() {
                let c = moved.get_or_insert((std::time::Instant::now(), 0, 0));
                c.1 += 1;
                // One picture per screen refresh, for as long as something moves.
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    if m.message == WM_QUIT {
                        break;
                    }
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                if m.message == WM_QUIT {
                    break;
                }
                let t = std::time::Instant::now();
                with(|a| a.frame());
                let _ = UpdateWindow(h);
                c.2 += t.elapsed().as_micros();
                if DwmFlush().is_err() {
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
                continue;
            }
            if let Some((t, n, us)) = moved.take() {
                crate::mark(&format!("{n} frames in {} ms, {} us each", t.elapsed().as_millis(), us / n));
            }
            if !GetMessageW(&mut m, None, 0, 0).as_bool() {
                break;
            }
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        let p = APP.replace(std::ptr::null_mut());
        if !p.is_null() {
            drop(Box::from_raw(p));
        }
    }
}

/// Nothing moves while "Animation effects" are off in Windows' settings.
fn follow_effects() {
    let mut on = BOOL(1);
    let _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as _), Default::default()) };
    crate::anim::enable(on.as_bool());
}
fn frame(h: HWND) -> i32 {
    unsafe {
        let d = GetDpiForWindow(h).max(96);
        GetSystemMetricsForDpi(SM_CYSIZEFRAME, d) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, d)
    }
}
fn xy(l: LPARAM) -> (i32, i32) {
    (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32)
}
fn down(k: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(k.0 as i32) < 0 }
}
fn save_place(h: HWND) {
    let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    unsafe {
        if GetWindowPlacement(h, &mut p).is_err() {
            return;
        }
        // Placement is in workspace coordinates; convert back to screen ones.
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut r = p.rcNormalPosition;
        let _ = GetMonitorInfoW(MonitorFromRect(&r, MONITOR_DEFAULTTOPRIMARY), &mut mi);
        let (dx, dy) = (mi.rcWork.left - mi.rcMonitor.left, mi.rcWork.top - mi.rcMonitor.top);
        r = RECT { left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy };
        let maxi = p.showCmd == SW_SHOWMAXIMIZED.0 as u32 || (p.flags & WPF_RESTORETOMAXIMIZED).0 != 0;
        with(|a| {
            a.st.win = [r.left, r.top, r.right, r.bottom];
            a.st.maximized = maxi as u32;
            a.save();
        });
    }
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let def = || DefWindowProcW(h, m, wp, lp);
        if matches!(m, WM_NCHITTEST | WM_NCMOUSELEAVE | WM_NCMOUSEMOVE | WM_NCLBUTTONDOWN | WM_NCLBUTTONUP) {
            let mut r = LRESULT(0);
            if DwmDefWindowProc(h, m, wp, lp, &mut r).as_bool() {
                return r;
            }
        }
        match m {
            WM_NCCALCSIZE if wp.0 != 0 => {
                let p = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
                let top = p.rgrc[0].top;
                let r = def();
                if r.0 != 0 {
                    return r;
                }
                p.rgrc[0].top = top + if IsZoomed(h).as_bool() { frame(h) } else { 0 };
                return LRESULT(0);
            }
            WM_NCHITTEST => {
                let r = def();
                if r.0 != HTCLIENT as isize {
                    return r;
                }
                let (x, y) = xy(lp);
                let mut p = POINT { x, y };
                let _ = ScreenToClient(h, &mut p);
                if p.y < frame(h) - 1 && !IsZoomed(h).as_bool() {
                    let mut c = RECT::default();
                    let _ = GetClientRect(h, &mut c);
                    let e = frame(h) * 2;
                    return LRESULT(if p.x < e { HTTOPLEFT } else if p.x > c.right - e { HTTOPRIGHT } else { HTTOP } as isize);
                }
                return LRESULT(with(|a| a.caption(p.x, p.y)).unwrap_or(HTCLIENT) as isize);
            }
            WM_NCACTIVATE => {
                with(|a| caption_color(h, &a.th, wp.0 != 0));
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                let r = ps.rcPaint;
                // Resized by another program, a window has to paint before its WM_SIZE arrives.
                let mut c = RECT::default();
                let _ = GetClientRect(h, &mut c);
                with(|a| {
                    if c.right > 0 && c.bottom > 0 && (c.right, c.bottom) != (a.w, a.h) {
                        SIZE.set((c.right, c.bottom));
                        a.resize(c.right, c.bottom);
                        a.inv();
                    }
                    a.paint(dc, Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top));
                });
                let _ = EndPaint(h, &ps);
                return LRESULT(0);
            }
            WM_SIZE => {
                let min = wp.0 == SIZE_MINIMIZED as usize;
                SHOWN.set(!min);
                if !min {
                    SIZE.set((lp.0 as u16 as i32, (lp.0 >> 16) as u16 as i32));
                    with(|a| {
                        let (w, h) = SIZE.get();
                        a.resize(w, h);
                        a.inv();
                    });
                    // Repaint inside the resize so content tracks the frame.
                    let _ = UpdateWindow(h);
                } else {
                    with(|a| a.free_buf());
                }
                return LRESULT(0);
            }
            WM_SHOWWINDOW => {
                SHOWN.set(wp.0 != 0);
                with(|_| ());
            }
            WM_GETMINMAXINFO => {
                let i = &mut *(lp.0 as *mut MINMAXINFO);
                let d = GetDpiForWindow(h).max(96) as i32;
                i.ptMinTrackSize = POINT { x: 500 * d / 96, y: 440 * d / 96 };
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                let r = &*(lp.0 as *const RECT);
                with(|a| a.set_scale((wp.0 & 0xFFFF) as f32 / 96.0));
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                return LRESULT(0);
            }
            WM_ACTIVATE => {
                ACTIVE.set(wp.0 & 0xFFFF != 0);
                if wp.0 & 0xFFFF == 0 {
                    tip(h, String::new(), false);
                }
                let on = ACTIVE.get();
                with(|a| if !on { a.fly_close() });
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
                follow_effects();
                with(|a| a.reload_theme());
            }
            WM_SNAP => {
                with(|a| a.on_snap());
                return LRESULT(0);
            }
            WM_META => {
                with(|a| a.on_meta());
                return LRESULT(0);
            }
            WM_JOB => {
                with(|a| {
                    for j in a.eng.take_jobs() {
                        j(a);
                    }
                });
                return LRESULT(0);
            }
            WM_TIMER => {
                match wp.0 {
                    T_TIP => {
                        let _ = KillTimer(Some(h), T_TIP);
                        match with(|a| (a.tip_due(), a.th.dark)) {
                            Some((None, d)) => show_tip(h, d),
                            Some((Some(true), _)) => {
                                SetTimer(Some(h), T_TIP, 5000, None);
                            }
                            _ => {}
                        }
                    }
                    T_SAVE => {
                        with(|a| a.autosave());
                    }
                    T_ANIM => {
                        if with(|a| a.tick()) == Some(false) {
                            let _ = KillTimer(Some(h), T_ANIM);
                        }
                    }
                    T_SWAP => {
                        if with(|a| a.swap_tick()) == Some(false) {
                            let _ = KillTimer(Some(h), T_SWAP);
                        }
                    }
                    T_LATE => {
                        let _ = KillTimer(Some(h), T_LATE);
                        with(|a| {
                            let mut t = Tray::new(h);
                            if let Some(s) = &a.snap {
                                t.update(&s.perf, &a.th);
                            }
                            a.tray = Some(t);
                        });
                    }
                    _ => {
                        let _ = DestroyWindow(h);
                    }
                }
                return LRESULT(0);
            }
            WM_SETCURSOR if lp.0 as u16 as u32 == HTCLIENT => {
                if let Some(c) = with(|a| a.cursor()) {
                    SetCursor(LoadCursorW(None, c).ok());
                }
                return LRESULT(1);
            }
            WM_MOUSEMOVE => {
                if !TRACK.replace(true) {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
                let (x, y) = xy(lp);
                with(|a| a.mouse_move(x, y));
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                TRACK.set(false);
                with(|a| a.mouse_leave());
                return LRESULT(0);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                SetCapture(h);
                tip(h, String::new(), false);
                let (x, y) = xy(lp);
                with(|a| a.mouse_down(x, y, m == WM_LBUTTONDBLCLK, down(VK_SHIFT), down(VK_CONTROL)));
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                RELEASING.set(true);
                let _ = ReleaseCapture();
                RELEASING.set(false);
                let (x, y) = xy(lp);
                with(|a| a.mouse_up(x, y));
                return LRESULT(0);
            }
            WM_CAPTURECHANGED => {
                if !RELEASING.get() {
                    with(|a| a.cancel_drag());
                }
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                let (x, y) = xy(lp);
                with(|a| {
                    a.mouse = (x, y);
                    a.context(Some((x, y)));
                });
                return LRESULT(0);
            }
            WM_CONTEXTMENU => return LRESULT(0),
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let (x, y) = xy(lp);
                let mut p = POINT { x, y };
                let _ = ScreenToClient(h, &mut p);
                let d = (wp.0 >> 16) as i16 as i32;
                with(|a| a.wheel(p.x, p.y, d, m == WM_MOUSEHWHEEL || down(VK_SHIFT)));
                return LRESULT(0);
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let alt = m == WM_SYSKEYDOWN && down(VK_MENU);
                if with(|a| a.key(wp.0 as u16, down(VK_CONTROL), down(VK_SHIFT), alt)) == Some(true) {
                    return LRESULT(0);
                }
            }
            WM_KEYUP => {
                with(|a| a.key_up(wp.0 as u16, down(VK_SHIFT)));
            }
            WM_SYSCHAR if matches!(wp.0 as u8 | 32, b'e' | b'n' | b'v') => return LRESULT(0),
            WM_CHAR => {
                let c = wp.0 as u16;
                let ch = if (0xD800..0xDC00).contains(&c) {
                    HIGH.set(c);
                    None
                } else if (0xDC00..0xE000).contains(&c) {
                    char::decode_utf16([HIGH.get(), c]).next().and_then(|r| r.ok())
                } else {
                    char::from_u32(c as u32)
                };
                if let Some(c) = ch {
                    with(|a| a.char(c));
                }
                return LRESULT(0);
            }
            WM_SYSCOMMAND if wp.0 & 0xFFF0 == SC_MINIMIZE as usize => {
                if with(|a| a.st.hide_min != 0) == Some(true) {
                    let _ = ShowWindow(h, SW_HIDE);
                    return LRESULT(0);
                }
            }
            WM_MEASUREITEM => {
                crate::menu::measure(h, &mut *(lp.0 as *mut MEASUREITEMSTRUCT));
                return LRESULT(1);
            }
            WM_DRAWITEM => {
                crate::menu::draw(h, &*(lp.0 as *const DRAWITEMSTRUCT));
                return LRESULT(1);
            }
            WM_MENUCHAR => return crate::menu::letter(wp.0 as u16, HMENU(lp.0 as _)),
            WM_TRAY => {
                match lp.0 as u32 {
                    WM_LBUTTONDBLCLK => restore(h),
                    WM_RBUTTONUP => {
                        let _ = SetForegroundWindow(h);
                        let top = with(|a| a.st.on_top != 0).unwrap_or(false);
                        let mut v = crate::tray::menu(top);
                        if IsWindowVisible(h).as_bool() {
                            v.remove(0);
                        }
                        match crate::menu::Menu(v).show(h, None) {
                            Some(Cmd::Restore) => restore(h),
                            Some(c) => {
                                with(|a| a.cmd(c));
                            }
                            None => {}
                        }
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            // Second launch: come back to the front.
            m if m == WM_APP + 20 => {
                restore(h);
                return LRESULT(0);
            }
            crate::sys::replace::WM_STEP => {
                with(|a| a.swap_step(wp.0, lp.0));
                return LRESULT(0);
            }
            WM_CLOSE => {
                save_place(h);
                let _ = DestroyWindow(h);
                return LRESULT(0);
            }
            WM_ENDSESSION if wp.0 != 0 => save_place(h),
            WM_DESTROY => {
                with(|a| {
                    a.tray = None;
                    a.free_buf();
                });
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {}
        }
        def()
    }
}
