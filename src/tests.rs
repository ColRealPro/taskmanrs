//! Exercises the real system calls against processes these tests start themselves.
use crate::sys::procs::*;
use crate::sys::*;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use windows::Win32::System::Threading::*;

struct Sleeper(Child);
impl Sleeper {
    fn new() -> Sleeper {
        Sleeper(Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).creation_flags(0x0800_0000 | NORMAL_PRIORITY_CLASS.0).spawn().unwrap())
    }
    fn pid(&self) -> u32 {
        self.0.id()
    }
}
impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn find(pid: u32) -> Option<Proc> {
    Sampler::new().sample(0.0, 0.0).into_iter().find(|p| p.pid == pid)
}

#[test]
fn sees_and_kills_a_process() {
    let mut s = Sleeper::new();
    let p = find(s.pid()).expect("child is listed");
    assert_eq!(p.st.image.to_lowercase(), "ping.exe");
    assert_eq!(p.ppid, std::process::id());
    assert!(p.st.path.to_lowercase().ends_with("\\ping.exe") && p.st.path.as_bytes()[1] == b':', "{}", p.st.path);
    assert!(p.st.cmdline().contains("127.0.0.1"));
    assert!(!actions::critical(s.pid()));
    actions::kill(s.pid()).unwrap();
    assert!(!s.0.wait().unwrap().success());
    assert!(find(s.pid()).is_none());
}
#[test]
fn priority_and_efficiency_mode() {
    let s = Sleeper::new();
    assert_eq!(actions::priority(s.pid()), NORMAL_PRIORITY_CLASS.0);
    actions::set_priority(s.pid(), BELOW_NORMAL_PRIORITY_CLASS).unwrap();
    assert_eq!(actions::priority(s.pid()), BELOW_NORMAL_PRIORITY_CLASS.0);
    actions::set_eco(s.pid(), true).unwrap();
    assert!(find(s.pid()).unwrap().eco);
    assert_eq!(actions::priority(s.pid()), IDLE_PRIORITY_CLASS.0);
    actions::set_eco(s.pid(), false).unwrap();
    assert!(!find(s.pid()).unwrap().eco);
}
#[test]
fn affinity() {
    let s = Sleeper::new();
    let (_, m, sys) = actions::affinity(s.pid()).unwrap();
    assert_eq!(m, sys);
    actions::set_affinity(s.pid(), 1).unwrap();
    assert_eq!(actions::affinity(s.pid()).unwrap().1, 1);
}
#[test]
fn memory_dump_is_a_minidump() {
    let s = Sleeper::new();
    let p = actions::dump(s.pid(), "taskmanrs-test-ping.exe").unwrap();
    let b = std::fs::read(&p).unwrap();
    std::fs::remove_file(&p).unwrap();
    assert_eq!(&b[..4], b"MDMP");
}
#[test]
fn wait_chain_finds_the_mutex_owner() {
    unsafe {
        let m = CreateMutexW(None, true, None).unwrap();
        let (raw, owner, me) = (m.0 as isize, GetCurrentThreadId(), std::process::id());
        let t = std::thread::spawn(move || {
            let m = windows::Win32::Foundation::HANDLE(raw as _);
            WaitForSingleObject(m, 10_000);
            let _ = ReleaseMutex(m);
        });
        std::thread::sleep(std::time::Duration::from_millis(200));
        let v = actions::wait_chain(me);
        ReleaseMutex(m).unwrap();
        t.join().unwrap();
        assert!(v.iter().any(|n| n.chain.contains(&(me, owner))));
    }
    // An idle process has nothing to report.
    assert!(actions::wait_chain(Sleeper::new().pid()).is_empty());
}
#[test]
fn startup_entry_round_trip() {
    use util::*;
    use windows::Win32::System::Registry::*;
    const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const OK: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
    const NAME: &str = "taskmanrs-selftest";
    struct Clean;
    impl Drop for Clean {
        fn drop(&mut self) {
            for k in [RUN, OK] {
                let (k, n) = (wide(k), wide(NAME));
                unsafe {
                    let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, windows::core::PCWSTR(k.as_ptr()), windows::core::PCWSTR(n.as_ptr()));
                }
            }
        }
    }
    let _c = Clean;
    let cmd: Vec<u8> = wide("\"C:\\Windows\\System32\\PING.EXE\" 127.0.0.1").iter().flat_map(|c| c.to_le_bytes()).collect();
    Key::create(HKEY_CURRENT_USER, RUN).unwrap().set(NAME, REG_SZ, &cmd).unwrap();
    let get = || startup::list().into_iter().find(|i| i.command.contains("PING.EXE\" 127.0.0.1")).expect("listed");
    assert!(get().enabled);
    startup::set_enabled(&get(), false).unwrap();
    assert!(!get().enabled && get().disabled_time > 0);
    startup::set_enabled(&get(), true).unwrap();
    assert!(get().enabled);
}
#[test]
fn services_sessions_and_performance() {
    let v = services::Services::default().list();
    let rpc = v.iter().find(|s| s.name.eq_ignore_ascii_case("RpcSs")).unwrap();
    assert!(rpc.state == 4 && rpc.pid != 0 && !rpc.display.is_empty());
    assert!(users::list().iter().any(|u| u.id == users::current()));
    let mut p = perf::Perf::default();
    perf::statics(&mut p);
    let mut s = perf::PerfSampler::new();
    for _ in 0..3 {
        s.cpu(&mut p);
        s.mem(&mut p);
        s.rest(&mut p);
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    assert!(p.cpu.util >= 0.0 && p.cpu.util <= 100.0 && p.cpu.procs > 10);
    assert!(p.mem.in_use > 0 && p.mem.in_use < p.mem.total);
    assert!(!p.disks.is_empty());
}
/// The lock is process-wide, so it runs in a child copy of this test binary.
#[test]
fn lock_refuses_other_processes() {
    if std::env::var_os("TASKMANRS_LOCK_CHILD").is_none() {
        let s = Command::new(std::env::current_exe().unwrap()).args(["--exact", "tests::lock_refuses_other_processes"]).env("TASKMANRS_LOCK_CHILD", "1").creation_flags(0x0800_0000).status().unwrap();
        assert!(s.success());
        return;
    }
    let (mine, other) = (Sleeper::new(), Sleeper::new());
    util::lock_to(vec![mine.pid()]);
    assert_eq!(actions::kill(other.pid()), Err(5));
    assert_eq!(actions::set_eco(other.pid(), true), Err(5));
    assert_eq!(actions::set_priority(other.pid(), BELOW_NORMAL_PRIORITY_CLASS), Err(5));
    assert_eq!(actions::set_affinity(other.pid(), 1), Err(5));
    assert_eq!(actions::spawn("ping.exe"), Err(5));
    assert!(find(other.pid()).is_some());
    actions::kill(mine.pid()).unwrap();
}
/// Same code as the real thing, against scratch keys and a scratch folder.
#[test]
fn replace_and_restore() {
    use replace::*;
    use util::*;
    use windows::Win32::System::Registry::*;
    let id = format!("taskmanrs-selftest-{}", std::process::id());
    let tmp = std::env::temp_dir().join(&id);
    let mut p = Place { root: HKEY_CURRENT_USER, key: format!("Software\\{id}\\taskmgr.exe"), app: format!("Software\\{id}\\app"), dir: tmp.to_string_lossy().into(), check: |_| Ok(()) };
    let me = std::env::current_exe().unwrap().to_string_lossy().to_string();
    let key = p.key.clone();
    let raw = || Key::open(HKEY_CURRENT_USER, &key).and_then(|k| k.str("Debugger"));
    let app = p.app.clone();
    let clean = |p: &Place| raw().is_none() && Key::open(HKEY_CURRENT_USER, &app).is_none() && !std::path::Path::new(&p.dir).exists();

    // A file the antivirus rejects never becomes the redirect.
    p.check = |_| Err(ERROR_VIRUS_INFECTED);
    assert_eq!(p.install(&me), Err(ERROR_VIRUS_INFECTED));
    assert!(clean(&p));
    // Nor does one that vanishes after passing.
    p.check = |f| std::fs::remove_file(f).map_err(|_| 1);
    assert!(p.install(&me).is_err() && clean(&p));

    p.check = |_| Ok(());
    p.install(&me).unwrap();
    assert_eq!((p.state(), raw()), (State::On, Some(format!("\"{}\"", p.exe()))));
    assert_eq!(std::fs::read(p.exe()).unwrap(), std::fs::read(&me).unwrap());
    // Updating in place, and from the installed copy itself.
    p.install(&me).unwrap();
    p.install(&p.exe()).unwrap();
    // A rejected update keeps the working copy.
    p.check = |_| Err(ERROR_VIRUS_INFECTED);
    assert!(p.install(&me).is_err());
    assert!(p.state() == State::On && std::path::Path::new(&p.exe()).exists());
    // If the copy is gone by then, the redirect goes too.
    std::fs::remove_file(p.exe()).unwrap();
    assert!(p.install(&me).is_err() && clean(&p));

    // The .reg file alone is enough to undo it.
    p.check = |_| Ok(());
    p.install(&me).unwrap();
    std::fs::remove_file(p.exe()).unwrap();
    assert!(std::process::Command::new("reg").args(["import", &p.undo_file()]).output().unwrap().status.success());
    assert_eq!(p.state(), State::Off);
    p.install(&me).unwrap();
    p.restore().unwrap();
    assert!(raw().is_none() && std::path::Path::new(&p.exe()).exists());
    p.remove().unwrap();
    assert!(clean(&p));

    // Another tool's redirect survives a round trip, by either way back.
    let other = r#""C:\Other Tool\x.exe" /t"#;
    let v: Vec<u8> = wide(other).iter().flat_map(|c| c.to_le_bytes()).collect();
    Key::create(p.root, &p.key).unwrap().set("Debugger", REG_SZ, &v).unwrap();
    assert_eq!(p.state(), State::Other(other.into()));
    p.install(&me).unwrap();
    assert_eq!(p.state(), State::On);
    assert!(std::process::Command::new("reg").args(["import", &p.undo_file()]).output().unwrap().status.success());
    assert_eq!(raw().as_deref(), Some(other));
    p.install(&me).unwrap();
    p.remove().unwrap();
    assert_eq!(raw().as_deref(), Some(other));
    // Removing when it is not ours changes nothing.
    p.remove().unwrap();
    assert_eq!(raw().as_deref(), Some(other));
    let k = wide(&format!("Software\\{id}"));
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, windows::core::PCWSTR(k.as_ptr()));
    }
}
/// A Windows file passes the real scan; also shows that the scan can run here.
#[test]
fn defender_scan_accepts_a_system_file() {
    assert_eq!(replace::scan("C:\\Windows\\System32\\whoami.exe"), Ok(()));
}

// ---- table rules -------------------------------------------------------------
use crate::list::*;
use crate::model::{c, heat, level, pct1, PROC_COLS};
use crate::settings::Settings;

fn list() -> List {
    List::new("test", PROC_COLS, true, c::NAME, false, &Settings::default())
}
fn show(l: &mut List, v: &[f64]) -> Vec<usize> {
    let mut o: Vec<usize> = (0..v.len()).collect();
    l.arrange(&mut o, |i| i as u64, |i| V::N(v[i]));
    l.set_rows(Vec::new(), o.iter().map(|&i| i as u64).collect());
    o
}
#[test]
fn ties_keep_their_place_in_both_directions() {
    let mut l = list();
    l.click(c::CPU);
    assert!(l.desc, "resource columns start with the largest");
    assert_eq!(show(&mut l, &[0.0, 5.0, 0.0, 9.0]), [3, 1, 0, 2]);
    // 3 and 1 drop to zero: they stay above the zeros they were above.
    assert_eq!(show(&mut l, &[0.0, 0.0, 0.0, 0.0]), [3, 1, 0, 2]);
    l.click(c::CPU);
    assert!(!l.desc);
    assert_eq!(show(&mut l, &[0.0, 0.0, 0.0, 0.0]), [3, 1, 0, 2]);
    // A row never seen before goes after its equals.
    assert_eq!(show(&mut l, &[0.0, 0.0, 0.0, 1.0, 0.0]), [1, 0, 2, 4, 3]);
}
#[test]
fn columns_start_in_their_own_direction() {
    let mut l = list();
    l.click(c::CPU);
    l.click(c::CPU);
    l.click(c::PUBLISHER);
    assert!(!l.desc);
    l.click(c::CPU);
    assert!(l.desc, "the earlier flip is not remembered");
}
#[test]
fn text_sorts_like_the_shell() {
    let mut v = ["Zoom", "app 10", "", "App 9", "Éclair", "echo"];
    v.sort_by_key(|s| util::sort_key(s));
    assert_eq!(v, ["", "App 9", "app 10", "echo", "Éclair", "Zoom"]);
}
#[test]
fn small_amounts_never_read_as_zero() {
    assert_eq!([pct1(0.0), pct1(0.0001), pct1(0.16), pct1(12.34)], ["0%", "0.1%", "0.2%", "12.3%"]);
}
#[test]
fn shades() {
    assert_eq!([0.0, 1.0, 1.1, 40.0, 41.0, 61.0, 81.0].map(|v| heat(c::CPU, v)), [1, 1, 2, 2, 3, 4, 5]);
    assert_eq!([1.9, 2.1].map(|v| heat(c::MEM, v)), [1, 2]);
    assert_eq!([0.0, 10.0, 30.0, 60.0, 90.0].map(level), [0, 1, 2, 3, 4]);
}
