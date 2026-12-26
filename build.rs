//! Resources and link options.
use std::path::Path;

fn main() {
    for f in ["build.rs", "assets/app.rc", "assets/app.manifest"] {
        println!("cargo:rerun-if-changed={f}");
    }
    let root = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let out = std::env::var("OUT_DIR").unwrap();
    // Task Manager's own icon, taken from the Windows this is built on, so the
    // repository does not carry a copy of it.
    let ico = format!("{out}/app.ico");
    std::fs::write(&ico, task_manager_icon().expect("this Windows has no Task Manager to take the icon from")).unwrap();
    for_installer(Path::new(&out), &std::fs::read(&ico).unwrap());
    let fix = |p: String| p.replace('\\', "/");
    let ver = std::env::var("CARGO_PKG_VERSION").unwrap();
    let num = ["MAJOR", "MINOR", "PATCH"].map(|n| std::env::var(format!("CARGO_PKG_VERSION_{n}")).unwrap()).join(",");
    let rc = std::fs::read_to_string("assets/app.rc").unwrap().replace("\"app.ico\"", &format!("\"{}\"", fix(ico))).replace("\"app.manifest\"", &format!("\"{}\"", fix(format!("{root}/assets/app.manifest")))).replace("0,0,0", &num).replace("\"0.0.0\"", &format!("\"{ver}\""));
    let rc_path = Path::new(&out).join("app.rc");
    std::fs::write(&rc_path, rc).unwrap();
    embed_resource::compile(&rc_path, embed_resource::NONE).manifest_required().unwrap();

    // Everything the first frame does not need is mapped on first use instead.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for d in ["shell32", "ole32", "oleaut32", "version", "wtsapi32", "shlwapi", "iphlpapi", "wlanapi", "comctl32", "uxtheme", "combase", "psapi"] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{d}.dll");
        }
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
        // DLLs come from System32 only (LOAD_LIBRARY_SEARCH_SYSTEM32), not from the
        // folder the program is in, which may be Downloads.
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
}

/// Puts the icon next to the exe, and its largest picture as a .png.
fn for_installer(out: &Path, ico: &[u8]) {
    let Some(dir) = out.ancestors().find(|p| p.ends_with("build")).and_then(Path::parent) else { return };
    std::fs::write(dir.join("app.ico"), ico).unwrap();
    let u32_at = |i: usize| u32::from_le_bytes(ico[i..i + 4].try_into().unwrap()) as usize;
    // A width of 0 stands for 256, which is always stored as a PNG.
    if let Some(e) = (6..).step_by(16).take(ico[4] as usize).find(|&e| ico[e] == 0) {
        std::fs::write(dir.join("app.png"), &ico[u32_at(e + 12)..][..u32_at(e + 8)]).unwrap();
    }
}

#[cfg(not(windows))]
fn task_manager_icon() -> Option<Vec<u8>> {
    None
}
/// Rebuilds a .ico file from the first icon group in Taskmgr.exe.
#[cfg(windows)]
fn task_manager_icon() -> Option<Vec<u8>> {
    use std::ffi::c_void;
    type H = *mut c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(n: *const u16, f: H, fl: u32) -> H;
        fn FindResourceW(m: H, n: *const u16, t: *const u16) -> H;
        fn LoadResource(m: H, r: H) -> H;
        fn LockResource(r: H) -> *const u8;
        fn SizeofResource(m: H, r: H) -> u32;
        fn EnumResourceNamesW(m: H, t: *const u16, f: unsafe extern "system" fn(H, *const u16, *const u16, isize) -> i32, l: isize) -> i32;
    }
    unsafe extern "system" fn first(_: H, _: *const u16, n: *const u16, l: isize) -> i32 {
        // Names are integers or strings owned by the module, which stays loaded.
        unsafe { *(l as *mut *const u16) = n };
        0
    }
    let win = std::env::var("SystemRoot").ok()?;
    // Current Windows versions keep the icons in a separate resource file.
    for f in [format!("{win}\\SystemResources\\Taskmgr.exe.mun"), format!("{win}\\System32\\Taskmgr.exe")] {
        let w: Vec<u16> = f.encode_utf16().chain([0]).collect();
        unsafe {
            let m = LoadLibraryExW(w.as_ptr(), std::ptr::null_mut(), 0x22);
            if m.is_null() {
                continue;
            }
            let res = |n: *const u16, t: usize| -> Option<&'static [u8]> {
                let r = FindResourceW(m, n, t as _);
                if r.is_null() {
                    return None;
                }
                let p = LockResource(LoadResource(m, r));
                (!p.is_null()).then(|| std::slice::from_raw_parts(p, SizeofResource(m, r) as usize))
            };
            let mut name: *const u16 = std::ptr::null();
            EnumResourceNamesW(m, 14 as _, first, &mut name as *mut _ as isize);
            if name.is_null() {
                continue;
            }
            let Some(g) = res(name, 14) else { continue };
            let n = u16::from_le_bytes([g[4], g[5]]) as usize;
            let mut head = g[..6].to_vec();
            let mut body: Vec<u8> = Vec::new();
            for e in g[6..].chunks_exact(14).take(n) {
                let img = res(u16::from_le_bytes([e[12], e[13]]) as usize as _, 3)?;
                head.extend(&e[..8]);
                head.extend((img.len() as u32).to_le_bytes());
                head.extend(((6 + n * 16 + body.len()) as u32).to_le_bytes());
                body.extend(img);
            }
            head.extend(body);
            return Some(head);
        }
    }
    None
}
