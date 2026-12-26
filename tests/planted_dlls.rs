//! DLLs lying beside the program, as in a Downloads folder, must never be loaded.
use std::{fs, os::windows::process::CommandExt, path::Path, process::Command, thread::sleep, time::Duration};

#[test]
fn only_windows_own_dlls_are_loaded() {
    let dir = std::env::temp_dir().join(format!("taskmanrs-planted-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("taskmanrs.exe");
    fs::copy(env!("CARGO_BIN_EXE_taskmanrs"), &exe).unwrap();
    // Everything this program names somewhere. Real copies, so that they would load.
    let sys = Path::new(&std::env::var("SystemRoot").unwrap()).join("System32");
    // Without its zeros, UTF-16 reads like the rest.
    let text: Vec<u8> = fs::read(&exe).unwrap().into_iter().filter(|b| *b != 0).map(|b| b.to_ascii_lowercase()).collect();
    let mut names = std::collections::BTreeSet::new();
    for at in (0..text.len() - 4).filter(|&i| text[i..].starts_with(b".dll")) {
        let len = text[..at].iter().rev().take(40).take_while(|b| b.is_ascii_alphanumeric() || b"_-".contains(b)).count();
        // What comes before a name may look like a part of it.
        names.extend((at - len..at).map(|from| String::from_utf8_lossy(&text[from..at + 4]).into_owned()));
    }
    let n = names.iter().filter(|n| fs::copy(sys.join(n), dir.join(n)).is_ok()).count();
    assert!(n > 10, "only {n}");
    let mut p = Command::new(&exe).args(["--noactivate", "--exit", "90000"]).current_dir(&dir).creation_flags(0x0800_0000).spawn().unwrap();
    let q = format!("(Get-Process -Id {}).Modules.FileName", p.id());
    let mut all = String::new();
    // A slow computer may need longer than this to get everything loaded.
    for _ in 0..8 {
        sleep(Duration::from_secs(4));
        let out = Command::new("powershell").args(["-NoProfile", "-Command", &q]).creation_flags(0x0800_0000).output().unwrap();
        all = String::from_utf8_lossy(&out.stdout).to_lowercase();
        if all.contains("dwrite.dll") && all.contains("dwmapi.dll") {
            break;
        }
    }
    let _ = p.kill();
    let _ = p.wait();
    let _ = fs::remove_dir_all(&dir);
    let own: Vec<&str> = all.lines().filter(|l| l.contains("taskmanrs-planted-")).collect();
    assert!(all.contains("dwrite.dll") && all.contains("dwmapi.dll"), "{all}");
    assert!(own.len() == 1 && own[0].ends_with("taskmanrs.exe"), "{own:?}");
}
