//! Native popup menus, themed dark/light by the system.
use crate::app::Cmd;
use crate::sys::util::wide;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum MI {
    Sep,
    /// label, command, enabled, checked
    Item(String, Cmd, bool, bool),
    Sub(String, Vec<MI>),
}
impl MI {
    pub fn item(l: &str, c: Cmd, on: bool) -> MI {
        MI::Item(l.into(), c, on, false)
    }
    pub fn check(l: &str, c: Cmd, v: bool) -> MI {
        MI::Item(l.into(), c, true, v)
    }
    pub fn sub(l: &str, v: Vec<MI>) -> MI {
        MI::Sub(l.into(), v)
    }
    pub fn enable(mut self, on: bool) -> MI {
        if let MI::Item(_, _, e, _) = &mut self {
            *e = on;
        }
        self
    }
}
pub struct Menu(pub Vec<MI>);
impl Menu {
    fn build(v: &[MI], ids: &mut Vec<Cmd>) -> HMENU {
        unsafe {
            let m = CreatePopupMenu().unwrap_or_default();
            for i in v {
                let _ = match i {
                    MI::Sep => AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null()),
                    MI::Item(l, c, on, chk) => {
                        ids.push(*c);
                        let w = wide(l);
                        let f = if *on { MF_ENABLED } else { MF_GRAYED } | if *chk { MF_CHECKED } else { MF_UNCHECKED };
                        AppendMenuW(m, MF_STRING | f, ids.len(), PCWSTR(w.as_ptr()))
                    }
                    MI::Sub(l, s) => {
                        let w = wide(l);
                        let h = Self::build(s, ids);
                        AppendMenuW(m, MF_POPUP, h.0 as usize, PCWSTR(w.as_ptr()))
                    }
                };
            }
            m
        }
    }
    /// Blocks in the menu's own message loop. `at` is in client pixels; None = at the cursor.
    pub fn show(&self, h: HWND, at: Option<(i32, i32)>) -> Option<Cmd> {
        let mut ids = Vec::new();
        let m = Self::build(&self.0, &mut ids);
        unsafe {
            let mut p = POINT::default();
            if let Some((x, y)) = at {
                p = POINT { x, y };
                let _ = ClientToScreen(h, &mut p);
            } else {
                let _ = GetCursorPos(&mut p);
            }
            let r = TrackPopupMenuEx(m, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, p.x, p.y, h, None).0;
            let _ = DestroyMenu(m);
            ids.get((r as usize).wrapping_sub(1)).copied()
        }
    }
}
/// uxtheme's app-mode switch, the same one Explorer and Task Manager use.
pub fn set_dark(dark: bool) {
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
