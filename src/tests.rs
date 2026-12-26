//! Exercises the real system calls against processes these tests start themselves.
use std::sync::Arc;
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
    fn who(&self) -> actions::Who {
        actions::Who::of(&find(self.pid()).unwrap())
    }
}
impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn find(pid: u32) -> Option<Proc> {
    Sampler::new().sample(0.0, 0.0, false).into_iter().find(|p| p.pid == pid)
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
    actions::kill(s.who()).unwrap();
    assert!(!s.0.wait().unwrap().success());
    assert!(find(s.pid()).is_none());
}
#[test]
fn priority_and_efficiency_mode() {
    let s = Sleeper::new();
    assert_eq!(actions::priority(s.pid()), NORMAL_PRIORITY_CLASS.0);
    actions::set_priority(s.who(), BELOW_NORMAL_PRIORITY_CLASS).unwrap();
    assert_eq!(actions::priority(s.pid()), BELOW_NORMAL_PRIORITY_CLASS.0);
    actions::set_eco(s.who(), true).unwrap();
    assert!(find(s.pid()).unwrap().eco);
    assert_eq!(actions::priority(s.pid()), IDLE_PRIORITY_CLASS.0);
    actions::set_eco(s.who(), false).unwrap();
    assert!(!find(s.pid()).unwrap().eco);
}
#[test]
fn affinity() {
    let s = Sleeper::new();
    let (_, m, sys) = actions::affinity(s.pid()).unwrap();
    assert_eq!(m, sys);
    actions::set_affinity(s.who(), 1).unwrap();
    assert_eq!(actions::affinity(s.pid()).unwrap().1, 1);
}
#[test]
fn memory_dump_is_a_minidump() {
    let s = Sleeper::new();
    let p = actions::dump(s.who(), "taskmanrs-test-ping.exe").unwrap();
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
    let get = || startup::list(16).0.into_iter().find(|i| i.command.contains("PING.EXE\" 127.0.0.1")).expect("listed");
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
        s.cpu(&mut p, true);
        s.mem(&mut p);
        s.rest(&mut p, true);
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
    assert_eq!(actions::kill(other.who()), Err(5));
    assert_eq!(actions::set_eco(other.who(), true), Err(5));
    assert_eq!(actions::set_priority(other.who(), BELOW_NORMAL_PRIORITY_CLASS), Err(5));
    assert_eq!(actions::set_affinity(other.who(), 1), Err(5));
    assert_eq!(actions::spawn("ping.exe"), Err(5));
    assert!(find(other.pid()).is_some());
    actions::kill(mine.who()).unwrap();
}
/// Windows reuses the numbers of processes that ended.
#[test]
fn a_reused_number_is_left_alone() {
    let s = Sleeper::new();
    let now = s.who();
    let gone = actions::Who { born: now.born - 1, ..now };
    assert_eq!(actions::kill(gone), Err(87));
    assert_eq!(actions::set_eco(gone, true), Err(87));
    assert_eq!(actions::set_priority(gone, IDLE_PRIORITY_CLASS), Err(87));
    assert_eq!(actions::set_affinity(gone, 1), Err(87));
    assert_eq!(actions::set_virtualization(gone, true), Err(87));
    assert_eq!(actions::dump(gone, "taskmanrs-test-gone.exe"), Err(87));
    assert!(find(s.pid()).is_some_and(|p| !p.eco));
    assert_eq!(actions::priority(s.pid()), NORMAL_PRIORITY_CLASS.0);
}
#[test]
fn a_process_tree_is_only_its_own() {
    let mut top = Sleeper(Command::new("cmd").args(["/c", "ping -n 60 127.0.0.1"]).stdout(std::process::Stdio::null()).creation_flags(0x0800_0000).spawn().unwrap());
    let other = Sleeper::new();
    let t = std::time::Instant::now();
    let (all, me, ping) = loop {
        let v = Sampler::new().sample(0.0, 0.0, false);
        let ping = v.iter().find(|p| p.ppid == top.pid() && p.st.image.eq_ignore_ascii_case("ping.exe")).map(actions::Who::of);
        if let Some(ping) = ping {
            break (v, top.who(), ping);
        }
        assert!(t.elapsed().as_secs() < 10);
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let f = actions::family(&all, &[me]);
    assert!(f[0] == me && f.contains(&ping) && !f.iter().any(|w| w.pid == other.pid()));
    // Children of whatever has the number now are not those of the one that ended.
    let gone = actions::Who { born: me.born - 1, ..me };
    assert_eq!(actions::family(&all, &[gone]), [gone]);
    // This program ends itself last.
    let own = actions::Who::of(all.iter().find(|p| p.pid == std::process::id()).unwrap());
    let f2 = actions::family(&all, &[own]);
    assert!(f2.len() > 3 && *f2.last().unwrap() == own);
    for w in f {
        let r = actions::kill(w);
        // Its console window may have closed by itself by now, the two that matter have not.
        assert!(r.is_ok() || w != me && w != ping && matches!(r, Err(87 | 5)), "{r:?}");
    }
    let _ = top.0.wait();
    // Windows only starts ending a process when asked to; it is listed until that is done.
    let t = std::time::Instant::now();
    while find(ping.pid).is_some_and(|p| actions::Who::of(&p) == ping) {
        assert!(t.elapsed().as_secs() < 10, "still there");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(find(other.pid()).is_some());
}
/// Shortcuts and pictures come from other programs and may be damaged; that must
/// never end this one.
#[test]
fn damaged_files_are_refused() {
    // A link with its target at 0x4c + 0x1c.
    let mut lnk = vec![0u8; 0x4c];
    lnk[0] = 0x4c;
    lnk[0x14] = 2;
    for v in [0x1c + 9u32, 0x1c, 1, 0, 0x1c, 0, 0] {
        lnk.extend(v.to_le_bytes());
    }
    lnk.extend(b"C:\\a.exe\0");
    assert_eq!(startup::lnk_target(&lnk).as_deref(), Some("C:\\a.exe"));
    let mut far = lnk.clone();
    far[0x4c + 0x10..0x4c + 0x14].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(startup::lnk_target(&far), None);

    let part = |n: &[u8], d: &[u8]| [&(d.len() as u32).to_be_bytes()[..], n, d, &[0; 4]].concat();
    let of = |wide: u8, depth: u8, kind: u8, z: &[u8]| [&b"\x89PNG\r\n\x1a\n"[..], &part(b"IHDR", &[0, 0, 0, wide, 0, 0, 0, wide, depth, kind, 0, 0, 0]), &part(b"PLTE", &[9; 48]), &part(b"IDAT", z), &part(b"IEND", &[])].concat();
    let png = |depth, kind, z: &[u8]| of(4, depth, kind, z);
    let raw = [[4u8, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]; 4].concat();
    let stored = [&[0x78, 1, 1, raw.len() as u8, 0, !(raw.len() as u8), 255][..], &raw].concat();
    // From zlib: the first with its built-in codes, the second (16 x 16) with codes of its own.
    let fixed = b"\x78\x01\x63\x60\xa0\x1c\0\0\0\x44\0\x01";
    let own = b"\x78\x01\x05\xc1\xb1\x01\0\0\x08\xc3\x20\x36\xdf\xee\xe7\x11\xd0\x71\x71\x37\x18\xa4\xdb\x76\x82\xd3\xda\x9a\x44\x14\x77\x32\xb2\x61\x45\xc0\x8a\xca\x76\xd3\x68\x95\x65\x74\xa9\x43\x5d\x49\xa9\x21\xc9\x48\x8e\x5c\x90\x24\xab\x6b\x6d\x06\x37\xae\x08\x18\x47\x8c\xe4\x04\xc4\x4d\x34\x17\xe0\x70\x49\x5b\xa5\xf1\x2a\x59\x5d\x5e";
    let good = [png(8, 6, &stored), png(8, 6, fixed), of(16, 8, 0, own), png(4, 3, &stored), png(1, 0, &stored), png(16, 0, &stored)];
    for g in &good {
        let (w, h, px) = crate::sys::icons::png(g).unwrap();
        assert_eq!(px.len(), w * h);
    }
    // Cut off anywhere, with a short header, and in ways no picture is stored.
    for g in &good {
        (0..g.len()).for_each(|n| drop(crate::sys::icons::png(&g[..n])));
    }
    assert!(crate::sys::icons::png(&[&good[0][..8], &part(b"IHDR", &[0, 0, 0, 4, 0, 0, 0, 4])].concat()).is_none());
    for d in 0..=255 {
        for k in 0..8 {
            crate::sys::icons::png(&png(d, k, &stored));
        }
    }
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    let mut rnd = move |n: usize| {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s as usize % n
    };
    for i in 0..60_000 {
        let mut b = if i % 3 == 0 { lnk.clone() } else { good[i % good.len()].clone() };
        for _ in 0..1 + rnd(4) {
            let at = rnd(b.len());
            b[at] = [0, 1, 255, rnd(256) as u8][rnd(4)];
        }
        if i % 3 == 0 { drop(startup::lnk_target(&b)) } else { drop(crate::sys::icons::png(&b)) }
    }
}
#[test]
fn paths_are_split_where_the_folder_ends() {
    use util::below;
    assert_eq!(below("c:\\WINDOWS\\x\\\u{130}.exe", "C:\\Windows"), Some("\\x\\\u{130}.exe"));
    assert_eq!((below("C:\\Windows2\\x", "C:\\Windows"), below("C:\\W", "C:\\Windows"), below("C:\\Window\u{130}\\x", "C:\\Windows")), (None, None, None));
    // Its lower case is longer.
    let p = format!("{}\\\u{130}\u{1e9e}\u{1e9e}\u{1e9e}\\none.exe", expand_windows());
    let _ = packages::start_name(&p);
}
fn expand_windows() -> String {
    util::expand("%SystemRoot%")
}
/// Same code as the real thing, against scratch keys and a scratch folder.
#[test]
fn replace_and_restore() {
    use replace::*;
    use util::*;
    use windows::Win32::System::Registry::*;
    let id = format!("taskmanrs-selftest-{}", std::process::id());
    let tmp = std::env::temp_dir().join(&id);
    let mut p = Place { root: HKEY_CURRENT_USER, key: format!("Software\\{id}\\taskmgr.exe"), app: format!("Software\\{id}\\app"), dir: tmp.to_string_lossy().into(), check: |_| Ok(()), prove: |_| Ok(()) };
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

    // Nor does one that is blocked, or removed, once the redirect is in use.
    p.check = |_| Ok(());
    p.prove = |_| Err(ERROR_VIRUS_INFECTED);
    assert_eq!(p.install(&me), Err(ERROR_VIRUS_INFECTED));
    assert!(clean(&p));
    p.prove = |f| std::fs::remove_file(f).map_err(|_| 1);
    assert_eq!(p.install(&me), Err(ERROR_VIRUS_INFECTED));
    assert!(clean(&p));

    p.prove = |_| Ok(());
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

    // What the installer put there is its own to list and remove.
    std::fs::create_dir_all(&p.dir).unwrap();
    std::fs::copy(&me, p.exe()).unwrap();
    let setup = std::path::Path::new(&p.dir).join("unins000.exe");
    std::fs::copy("C:\\Windows\\System32\\whoami.exe", &setup).unwrap();
    p.install(&p.exe()).unwrap();
    assert!(p.state() == State::On && Key::open(HKEY_CURRENT_USER, &app).is_none());
    p.prove = |_| Err(ERROR_VIRUS_INFECTED);
    assert!(p.install(&p.exe()).is_err());
    assert!(raw().is_none() && std::path::Path::new(&p.exe()).exists());
    p.prove = |_| Ok(());
    std::fs::remove_file(setup).unwrap();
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
/// The bar follows the installer, holds when a step takes longer, and never goes back.
#[test]
fn replacing_shows_how_far_it_is() {
    use crate::app::Swap;
    let ago = |ms| std::time::Instant::now() - std::time::Duration::from_millis(ms);
    let w = Swap { from: 0.02, to: 0.22, ms: 8000.0, since: ago(4000), ..Swap::new(true) };
    assert!((w.at() - 0.12).abs() < 0.002);
    assert_eq!(Swap { since: ago(60_000), ..w }.at(), 0.22);
    let end = Swap { from: 0.24, to: 1.0, ms: 30_300.0, since: ago(40_000), ..w };
    assert_eq!(end.at(), 1.0);
    assert_eq!(Swap::new(true).at(), 0.0);
}
/// A Windows file passes the real scan; also shows that the scan can run here.
#[test]
fn defender_scan_accepts_a_system_file() {
    assert_eq!(replace::scan("C:\\Windows\\System32\\whoami.exe"), Ok(()));
    // A scan that cannot be done is not a threat.
    assert_eq!(replace::scan("C:\\taskmanrs-selftest\\none.exe"), Ok(()));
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
/// Expected texts follow the ladders in Taskmgr.exe build 26300.
#[test]
fn performance_texts() {
    use crate::perfpage::*;
    const M: u64 = 1 << 20;
    const G: u64 = 1 << 30;
    for (v, s) in [
        (0, "0 MB"),
        (M / 20, "0 MB"),
        (M / 2, "0.5 MB"),
        (75 * M, "75.0 MB"),
        (100 * M, "100 MB"),
        (1023 * M, "1,023 MB"),
        (1023 * M + M / 2, "1.0 GB"),
        (24 * G, "24.0 GB"),
        (128 * G, "128 GB"),
        (1863 * G, "1.8 TB"),
        (100 << 40, "100 TB"),
        (2 << 50, "2.0 PB"),
    ] {
        assert_eq!(size(v), s, "{v}");
    }
    assert_eq!(pair(24 * G, 32 * G), "24.0/32.0 GB");
    assert_eq!(pair(96 * G, 128 * G), "96/128 GB");
    assert_eq!(pair(G / 2, 128 * G), "0.5/128 GB");
    assert_eq!((cache(512 << 10), cache(M), cache(8 * M), cache(128 * M)), ("512 KB".into(), "1.0 MB".into(), "8.0 MB".into(), "128 MB".into()));

    for (v, s) in [(0.0, "0 KB/s"), (49.0, "0 KB/s"), (51.0, "0.1 KB/s"), (99_900.0, "99.9 KB/s"), (301_000.0, "301 KB/s"), (999_999.0, "1,000 KB/s"), (1e6, "1.0 MB/s"), (25e6, "25.0 MB/s"), (3.5e9, "3.5 GB/s")] {
        assert_eq!(rate(v), s, "{v}");
    }
    assert_eq!((bits(0.0), bits(152e3), bits(5.7e6), bits(2.5e9)), ("0 Kbps".into(), "152 Kbps".into(), "5.7 Mbps".into(), "2.5 Gbps".into()));
    assert_eq!((ms(0.0), ms(0.04), ms(1.44), ms(99.94), ms(99.96), ms(1234.0)), ("0 ms".into(), "0 ms".into(), "1.4 ms".into(), "99.9 ms".into(), "100 ms".into(), "1,234 ms".into()));

    let scale = |t: &'static [Scale], v: f32| (pick(t, v).1, pick(t, v).3);
    assert_eq!([0.0, 450e3, 2e6, 27e6, 5e11].map(|v| scale(&NET, v)), [("100 Kbps", ""), ("500 Kbps", "450 Kbps"), ("5 Mbps", "3.6 Mbps"), ("54 Mbps", "32 Mbps"), ("100 Gbps", "10 Gbps")]);
    assert_eq!([102_400.0, 102_401.0, 5.0 * M as f32, 150.0 * M as f32].map(|v| scale(&DISK, v)), [("100 KB/s", ""), ("500 KB/s", "450 KB/s"), ("10 MB/s", "7 MB/s"), ("250 MB/s", "125 MB/s")]);

    let mut m = perf::Mem { speed_unit: "MHz", slot_info: vec![(0, 0), (16 * G, 3200)], in_use: 24 * G, compressed: G, squeezed: (3 * G, G), ..Default::default() };
    assert_eq!(slots_tip(&m), "Slot 1: empty\nSlot 2: 16.0 GB, 3200 MHz");
    m.slot_info = vec![(0, 0); 12];
    assert!(slots_tip(&m).ends_with("Slot 9: empty\n..."));
    assert!(in_use_tip(&m).starts_with("In use (24,576 MB)") && in_use_tip(&m).ends_with("an estimated 3,072 MB of data, saving the system 2,048 MB of memory"));
}
#[test]
fn performance_values() {
    use perf::*;
    // Writes add time but not operations.
    assert_eq!((response(4, 80_000), response(0, 80_000), response(0, 0)), (2.0, 8.0, 0.0));
    assert_eq!((degrees(490), degrees(49_000)), (49, 49));
    assert_eq!((vram_gap(8024 << 20), vram_gap(0)), (168 << 20, 0));
    let r = |s: &str, p, x| v6_rank(&s.parse().unwrap(), p, x);
    // Router prefix with hardware suffix, then other fixed addresses, then link-local; never temporary ones.
    assert!(r("2001:db8::1", 4, 4) > r("2001:db8::1", 1, 1) && r("2001:db8::1", 1, 1) > r("fe80::1", 2, 4) && r("fe80::1", 2, 4) > r("fe80::1", 1, 1));
    assert_eq!(r("2001:db8::1", 4, 5), 0);
    let mut p = Perf::default();
    statics(&mut p);
    let mut s = PerfSampler::new();
    s.mem(&mut p);
    assert!(p.cpu.base_ghz > 0.1 && p.cpu.ghz > 0.1 && p.cpu.uptime > 0);
    let m = &p.mem;
    assert!(m.used == m.total - m.avail && m.commit < m.commit_limit && m.total <= m.installed.max(m.total));
}
/// MENU_BMP=<dir> also keeps the pictures.
#[test]
fn menus_draw_in_both_themes() {
    use crate::app::Cmd;
    use crate::menu::{Menu, MI};
    let m = Menu(vec![
        MI::Sep,
        MI::item("Ex&pand", Cmd::Expand, true),
        MI::item("Switch &to", Cmd::SwitchTo, false),
        MI::item("&End task", Cmd::EndTask, true),
        MI::sub("Resource &values", vec![MI::radio("Percents", Cmd::MemPct(true), true)]),
        MI::Sep,
        MI::Sep,
        MI::check("Efficiency &mode", Cmd::Eco, true),
        MI::radio("&Normal", Cmd::Prio(0x20), true),
        MI::check("UAC &virtualization", Cmd::Virt, true).enable(false),
        MI::item("&Copy \tCtrl+C", Cmd::Copy, true),
        MI::Sep,
    ]);
    for dark in [false, true] {
        let (w, h, px) = m.picture(2, dark);
        assert_eq!(px.len(), (w * h) as usize);
        let back = px[0] & 0xFF_FFFF;
        assert_eq!(back & 255 < 128, dark, "{back:06x}");
        // Expand, hot End task and its neighbours all leave ink; the doubled and outer separators are gone.
        let rows: Vec<bool> = px.chunks(w as usize).map(|r| r.iter().any(|p| p & 0xFF_FFFF != back)).collect();
        assert!(rows.iter().filter(|r| **r).count() > 60);
        if let Ok(d) = std::env::var("MENU_BMP") {
            let mut b = b"BM".to_vec();
            for v in [54 + px.len() as u32 * 4, 0, 54, 40, w as u32, -h as u32, 32 << 16 | 1, 0, 0, 0, 0, 0, 0] {
                b.extend(v.to_le_bytes());
            }
            b.extend(px.iter().flat_map(|p| p.to_le_bytes()));
            std::fs::write(format!("{d}/menu_{}.bmp", if dark { "dark" } else { "light" }), b).unwrap();
        }
    }
}
/// Leaving the lists stops the listing; coming back lists at once and leaves the graphs alone.
#[test]
fn lists_rest_while_unseen() {
    use std::sync::atomic::Ordering::Relaxed;
    use std::time::{Duration, Instant};
    let e = crate::engine::start(1000, 16);
    let next = |ms: u64| {
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(ms) {
            if let Some(s) = e.snap.lock().unwrap().take() {
                return Some(s);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    };
    while next(3000).expect("samples").perf.ticks < 3 {}
    e.need_procs.store(false, Relaxed);
    let a = next(3000).unwrap();
    let b = next(3000).unwrap();
    assert!(Arc::ptr_eq(&a.procs, &b.procs) && b.perf.ticks == a.perf.ticks + 1);
    e.need_procs.store(true, Relaxed);
    e.peek();
    let c = next(600).expect("at once");
    assert!(!Arc::ptr_eq(&b.procs, &c.procs) && c.perf.ticks == b.perf.ticks);
}

#[test]
fn motion_follows_the_winui_definitions() {
    use crate::anim::*;
    use crate::app::Id;
    use crate::gfx::{Color, Rect};
    let near = |a: f32, b: f32| assert!((a - b).abs() < 0.05, "{a} is not {b}");
    // CSS calls this curve cubic-bezier(.25,.1,.25,1); its middle is well known.
    near(ease([0.25, 0.1, 0.25, 1.0], 0.5), 0.802);
    // Down: the lower edge leaves first, the upper one follows. Up: the other way round.
    assert_eq!(pill(100.0, 180.0, 16.0, 0.0), (100.0, 116.0));
    let (a, b) = pill(100.0, 180.0, 16.0, 120.0);
    assert!(a == 100.0 && b > 116.0 && b < 196.0);
    let (a, b) = pill(100.0, 180.0, 16.0, 200.0);
    near(b, 196.0);
    assert!((100.0..102.0).contains(&a));
    let (a, b) = pill(100.0, 180.0, 16.0, 600.0);
    (near(a, 180.0), near(b, 196.0));
    let (a, b) = pill(180.0, 100.0, 16.0, 200.0);
    near(a, 100.0);
    assert!((194.0..196.1).contains(&b));
    // A list opens around its chosen item and ends up whole.
    let (a, b) = split(200.0, -80.0, 0.0);
    assert!(a < 20.0 && b > 20.0 && b < 120.0);
    let (a, b) = split(200.0, -80.0, 250.0);
    assert!(a <= 0.0 && b >= 199.9);
    // Its shadow waits for that.
    assert!(drop_shadow(249.0) == 0.0 && (0.6..0.7).contains(&drop_shadow(350.0)) && drop_shadow(750.0) > 0.99);

    // Off: everything is where it belongs at once.
    let (k, r, on) = (K::Id(Id::More), Rect::new(0, 0, 9, 9), Color(0x80ffffff));
    assert_eq!(fill(k, on, r), on);
    assert!(!start(K::Pill, 600.0, r) && ms(K::Pill).is_none() && !busy());

    enable(true);
    let frame = || {
        std::thread::sleep(std::time::Duration::from_millis(5));
        clock();
    };
    assert_eq!(fill(k, Color::CLEAR, r), Color::CLEAR);
    assert!(!busy());
    assert_eq!(fill(k, on, r).a(), 0);
    let (mut last, mut n) = (0, 0);
    loop {
        frame();
        let c = fill(k, on, r);
        assert!(c.a() >= last);
        n += (c.a() > last && c.a() < on.a()) as u32;
        last = c.a();
        if step().is_empty() {
            break;
        }
    }
    assert!(n > 2, "faded in {n} steps");
    assert!(fill(k, on, r) == on && !busy());

    // Held icons rest in their pressed look without asking for frames.
    let g = Id::Nav(crate::settings::Page::Settings);
    press(g, true, r);
    frame();
    while !step().is_empty() {
        frame();
    }
    near(gear(g), -20.0);
    assert!(!busy());
    press(g, false, r);
    frame();
    // The first picture still shows the pressed look.
    near(gear(g), -20.0);
    frame();
    assert!(gear(g) > -20.0 && busy());
    while !step().is_empty() {
        frame();
    }
    assert!(gear(g) == 0.0 && !busy());
}
