//! Notification-area CPU meter.
use crate::app::Cmd;
use crate::menu::MI;
use crate::sys::icons;
use crate::sys::perf::Perf;
use crate::theme::Theme;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_TRAY: u32 = WM_APP + 10;
/// "Restore" is left out while the window is on screen.
pub fn menu(top: bool) -> Vec<MI> {
    vec![MI::item("&Restore", Cmd::Restore, true), MI::item("&Close", Cmd::Exit, true), MI::Sep, MI::check("&Always on top", Cmd::OnTop, top)]
}
pub struct Tray {
    hwnd: HWND,
    level: i32,
    tip: String,
    /// One per step, made when first shown.
    icons: [HICON; 12],
}
impl Tray {
    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, ..Default::default() }
    }
    pub fn new(hwnd: HWND) -> Tray {
        Tray { hwnd, level: -1, tip: String::new(), icons: [HICON::default(); 12] }
    }
    pub fn update(&mut self, p: &Perf, _th: &Theme) {
        let first = self.level < 0;
        let px = unsafe { GetSystemMetricsForDpi_(self.hwnd) };
        let lvl = ((p.cpu.util / 100.0).clamp(0.0, 1.0) * 11.0).round() as i32;
        let mem = if p.mem.total > 0 { (p.mem.used as f64 / p.mem.total as f64 * 100.0).round() } else { 0.0 };
        let disk = p.disk_active;
        let net = p.nets.iter().filter(|n| n.link > 0).map(|n| (n.send.max(n.recv)) / n.link as f64 * 100.0).fold(0f64, f64::max);
        let tip = format!("CPU {:.0}%\nMemory {mem:.0}%\nDisk {disk:.0}%\nNetwork {net:.0}%", p.cpu.util);
        if !first && lvl == self.level && tip == self.tip {
            return;
        }
        let icon = &mut self.icons[lvl as usize];
        if icon.is_invalid() {
            *icon = Self::draw(px, lvl);
        }
        self.level = lvl;
        self.tip = tip;
        let mut d = self.data();
        d.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE | NIF_SHOWTIP;
        d.uCallbackMessage = WM_TRAY;
        d.hIcon = self.icons[lvl as usize];
        for (a, b) in d.szTip.iter_mut().take(127).zip(self.tip.encode_utf16()) {
            *a = b;
        }
        unsafe {
            if first || !Shell_NotifyIconW(NIM_MODIFY, &d).as_bool() {
                let _ = Shell_NotifyIconW(NIM_ADD, &d);
            }
        }
    }
    /// Task Manager's own 12-step meter icon.
    fn draw(px: i32, lvl: i32) -> HICON {
        icons::extract(&icons::taskmgr(), icons::tm::METER + lvl, px).unwrap_or_default()
    }
}
#[allow(non_snake_case)]
unsafe fn GetSystemMetricsForDpi_(h: HWND) -> i32 {
    unsafe { windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CXSMICON, windows::Win32::UI::HiDpi::GetDpiForWindow(h).max(96)) }
}
impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
            for i in self.icons.iter().filter(|i| !i.is_invalid()) {
                let _ = DestroyIcon(*i);
            }
        }
    }
}
