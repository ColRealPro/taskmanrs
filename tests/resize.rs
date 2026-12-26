//! Tools that arrange windows resize them from outside, at any moment.
use std::{os::windows::process::CommandExt, process::Command, thread::sleep, time::Duration};
use windows::core::BOOL;
use windows::Win32::{Foundation::*, UI::WindowsAndMessaging::*};

unsafe extern "system" fn find(h: HWND, l: LPARAM) -> BOOL {
    let to = unsafe { &mut *(l.0 as *mut (u32, HWND)) };
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    if pid == to.0 && unsafe { IsWindowVisible(h) }.as_bool() {
        to.1 = h;
    }
    true.into()
}
/// A window that is moving something paints all the time, also between getting a new
/// size and being told. Settings drew past its edge then.
#[test]
fn survives_being_resized_while_painting() {
    let mut p = Command::new(env!("CARGO_BIN_EXE_taskmanrs")).args(["--noactivate", "--exit", "60000", "--page", "7"]).creation_flags(0x0800_0000).spawn().unwrap();
    let mut w = (p.id(), HWND::default());
    for _ in 0..100 {
        sleep(Duration::from_millis(100));
        let _ = unsafe { EnumWindows(Some(find), LPARAM(&raw mut w as isize)) };
        if !w.1.is_invalid() {
            break;
        }
    }
    let (mut n, mut died) = (0, None);
    while n < 200 && died.is_none() {
        // Going over the page buttons keeps their highlights fading.
        for i in 0..6 {
            let y = 100 + (n + i) % 7 * 40;
            let _ = unsafe { PostMessageW(Some(w.1), WM_MOUSEMOVE, WPARAM(0), LPARAM((y << 16 | 25) as isize)) };
            sleep(Duration::from_millis(2));
        }
        let (x, y) = [(500, 440), (1600, 700)][n % 2];
        let _ = unsafe { SetWindowPos(w.1, None, 0, 0, x, y, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE) };
        died = p.try_wait().unwrap();
        n += 1;
    }
    let _ = p.kill();
    let _ = p.wait();
    assert!(!w.1.is_invalid(), "no window");
    assert!(died.is_none(), "ended with {died:?} after {n} sizes");
}
