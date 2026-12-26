#![cfg_attr(not(any(debug_assertions, test)), windows_subsystem = "windows")]
#![allow(clippy::missing_safety_doc)]
mod anim;
mod app;
mod dialog;
mod engine;
mod gfx;
mod history;
mod list;
mod menu;
mod model;
mod perfpage;
mod settings;
mod shot;
mod sys;
#[cfg(test)]
mod tests;
mod textbox;
mod theme;
mod tray;
mod win;

use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Launch timing, printed only when TASKMANRS_TIME is set.
pub fn mark(what: &str) {
    if std::env::var_os("TASKMANRS_TIME").is_none() {
        return;
    }
    use windows::Win32::System::{SystemInformation::*, Threading::*};
    let (mut c, mut e, mut k, mut u) = Default::default();
    let ms = unsafe {
        let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
        let n = GetSystemTimePreciseAsFileTime();
        let f = |t: FILETIME| (t.dwHighDateTime as i64) << 32 | t.dwLowDateTime as i64;
        (f(n) - f(c)) as f64 / 1e4
    };
    println!("{ms:8.1} ms  {what}");
}

fn main() {
    // Only Windows' own copies of its DLLs, never one lying beside this file. The
    // linker does the same for those needed before this line (see build.rs).
    unsafe {
        use windows::Win32::System::LibraryLoader::*;
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
    mark("main");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let val = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let num = |k: &str| val(k).and_then(|v| v.parse::<i64>().ok());
    // The installer making sure this file is allowed to run.
    if args.iter().any(|a| a == "--check") {
        return;
    }
    if let Some(t) = num("--history") {
        return history::helper(t);
    }
    if args.iter().any(|a| a == "--bench") {
        sys::util::lock_to(Vec::new());
        return shot::bench();
    }
    if args.iter().any(|a| a == "--shot") {
        sys::util::lock_to(Vec::new());
        return shot::run(&args);
    }
    // Standing in for taskmgr.exe, we get its command line; Settings uses this one.
    let startup = args.iter().any(|a| a.eq_ignore_ascii_case("/startup")).then_some(3);
    let quiet = args.iter().any(|a| a == "--noactivate");
    // Test runs are always locked; --lock 12,34 names the processes they own.
    if quiet || args.iter().any(|a| a == "--lock") {
        sys::util::lock_to(val("--lock").unwrap_or_default().split(',').filter_map(|p| p.parse().ok()).collect());
    }
    if let Some(act) = sys::replace::Act::parse(&args) {
        sys::replace::tell_to(num("--tell").unwrap_or(0) as isize);
        // The elevated copy must not ask again.
        let r = if args.iter().any(|a| a == "--elevated") { sys::replace::apply(act) } else { sys::replace::set(act) };
        std::process::exit(r.err().unwrap_or(0) as i32);
    }
    unsafe {
        if let Ok(h) = FindWindowW(win::CLASS, None) {
            if args.iter().any(|a| a == "--replace") {
                // Elevated copy taking over: wait for the old one to finish closing.
                for _ in 0..100 {
                    if FindWindowW(win::CLASS, None).is_err() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            } else if !quiet {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                if PostMessageW(Some(h), WM_APP + 20, WPARAM(0), LPARAM(0)).is_ok() {
                    return;
                }
            }
        }
    }
    win::run(settings::Settings::load(), win::Opts { page: num("--page").map(|p| p as usize).or(startup), quiet, exit_ms: num("--exit").unwrap_or(0) as u32 });
}
