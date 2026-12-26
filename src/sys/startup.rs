//! Startup apps: Run keys, Startup folders and packaged startup tasks.
use super::cache::{Entry, Files};
use super::icons::Pix;
use super::util::*;
use crate::engine::spread;
use std::collections::HashMap;
use windows::Win32::System::Registry::*;

#[derive(Clone, Debug)]
pub enum Source {
    /// machine-wide?, StartupApproved subkey, value name
    Approved(bool, &'static str, String),
    /// Packaged startup task registry path under HKCU
    Task(String),
}
#[derive(Clone)]
pub struct Item {
    pub name: String,
    pub publisher: String,
    pub path: String,
    pub command: String,
    pub enabled: bool,
    pub disabled_time: i64,
    pub src: Source,
    pub kind: &'static str,
    /// cpu ms, disk bytes
    pub cost: Option<(u64, u64)>,
    pub icon: u32,
}
impl Item {
    pub fn impact(&self) -> &'static str {
        if !self.enabled {
            return "None";
        }
        match self.cost {
            None => "Not measured",
            Some((c, d)) if c > 1000 || d > 3 << 20 => "High",
            Some((c, d)) if c >= 300 || d >= 300 << 10 => "Medium",
            _ => "Low",
        }
    }
}

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN32: &str = "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run";
const APPROVED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\";
const TASKS: &str = "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\SystemAppData";

/// First token of a command line, resolved to an existing file when possible.
pub fn exe_of(cmd: &str) -> String {
    let c = expand(cmd.trim());
    if let Some(r) = c.strip_prefix('"') {
        return r.split('"').next().unwrap_or("").to_string();
    }
    let l = c.to_ascii_lowercase();
    if let Some(i) = l.find(".exe") {
        return c[..i + 4].to_string();
    }
    c.split_whitespace().next().unwrap_or("").to_string()
}

fn approved(machine: bool, sub: &str, name: &str) -> (bool, i64) {
    let root = if machine { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER };
    let b = Key::open(root, &format!("{APPROVED}{sub}")).and_then(|k| k.bytes(name)).map(|b| b.1);
    match b {
        Some(b) if !b.is_empty() => (b[0] & 1 == 0, b.get(4..12).map_or(0, |x| i64::from_le_bytes(x.try_into().unwrap()))),
        _ => (true, 0),
    }
}

/// The entries, `icon` counting the pictures that come with them from 1.
pub fn list(px: i32) -> (Vec<Item>, Vec<Pix>) {
    let mut out: Vec<Item> = Vec::new();
    let costs = costs();
    let add = |name: String, cmd: String, path: String, machine: bool, sub: &'static str, val: String, kind: &'static str, out: &mut Vec<Item>| {
        let (enabled, t) = approved(machine, sub, &val);
        let file = path.rsplit('\\').next().unwrap_or("").to_string();
        out.push(Item {
            name,
            publisher: String::new(),
            cost: costs.get(&file.to_ascii_lowercase()).copied(),
            path,
            command: cmd,
            enabled,
            disabled_time: if enabled { 0 } else { t },
            src: Source::Approved(machine, sub, val),
            kind,
            icon: 0,
        });
    };
    for (root, key, machine, sub) in [(HKEY_CURRENT_USER, RUN, false, "Run"), (HKEY_LOCAL_MACHINE, RUN, true, "Run"), (HKEY_LOCAL_MACHINE, RUN32, true, "Run32")] {
        if let Some(k) = Key::open(root, key) {
            for v in k.values() {
                if v.is_empty() {
                    continue;
                }
                let cmd = k.str(&v).unwrap_or_default();
                if !cmd.trim().is_empty() {
                    add(v.clone(), cmd.clone(), exe_of(&cmd), machine, sub, v, "Registry", &mut out);
                }
            }
        }
    }
    for (dir, machine) in [("%APPDATA%\\Microsoft\\Windows\\Start Menu\\Programs\\Startup", false), ("%ProgramData%\\Microsoft\\Windows\\Start Menu\\Programs\\Startup", true)] {
        for f in std::fs::read_dir(expand(dir)).into_iter().flatten().flatten() {
            let n = f.file_name().to_string_lossy().into_owned();
            if n.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let full = f.path().to_string_lossy().into_owned();
            let target = if n.to_ascii_lowercase().ends_with(".lnk") { resolve_lnk(&full).unwrap_or(full.clone()) } else { full.clone() };
            let base = n.rsplit_once('.').map_or(n.clone(), |x| x.0.to_string());
            add(base, full, target, machine, "StartupFolder", n, "Folder", &mut out);
        }
    }
    if let Some(k) = Key::open(HKEY_CURRENT_USER, TASKS) {
        let packs = k.subkeys();
        out.extend(spread(&packs, |pfn| {
            let mut out = Vec::new();
            let Some(pk) = Key::open(HKEY_CURRENT_USER, &format!("{TASKS}\\{pfn}")) else { return out };
            for t in pk.subkeys() {
                let Some(tk) = Key::open(pk.0, &t) else { continue };
                let Some(st) = tk.u32("State") else { continue };
                let Some(app) = super::packages::by_family(pfn) else { continue };
                let Some(task) = app.startup_task(&t) else { continue };
                let enabled = st == 2 || st == 4;
                let file = task.1.rsplit('\\').next().unwrap_or("").to_ascii_lowercase();
                out.push(Item {
                    name: task.0,
                    publisher: app.publisher.clone(),
                    path: task.1.clone(),
                    command: task.1,
                    enabled,
                    disabled_time: if enabled { 0 } else { tk.u64("LastDisabledTime").map_or(0, |s| (s as i64 + 11644473600) * 10_000_000) },
                    src: Source::Task(format!("{TASKS}\\{pfn}\\{t}")),
                    kind: "App",
                    icon: 0,
                    cost: costs.get(&file).copied(),
                });
            }
            out
        }).into_iter().flatten());
    }
    let paths: Vec<String> = out.iter().map(|i| i.path.clone()).collect();
    let mut files = Files::open("startup.bin", px);
    let got = files.fetch(&paths, |p| Entry { info: super::procs::file_info(p), icon: super::icons::from_file(p, 0, px), ..Default::default() });
    files.save(|p| paths.iter().any(|q| q == p));
    let mut pics = Vec::new();
    for (i, e) in out.iter_mut().zip(got) {
        if !matches!(i.src, Source::Task(_)) {
            if !e.info.desc.is_empty() {
                i.name = e.info.desc;
            }
            i.publisher = e.info.company;
        }
        if let Some(p) = e.icon {
            pics.push(p);
            i.icon = pics.len() as u32;
        }
    }
    (out, pics)
}

pub fn set_enabled(i: &Item, on: bool) -> Result<(), u32> {
    if crate::sys::util::locked() {
        return Err(5);
    }
    match &i.src {
        Source::Approved(m, sub, name) => {
            let k = Key::create(if *m { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER }, &format!("{APPROVED}{sub}")).map_err(|e| e.0)?;
            let mut b = [0u8; 12];
            b[0] = if on { 2 } else { 3 };
            if !on {
                let t = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
                b[4..8].copy_from_slice(&t.dwLowDateTime.to_le_bytes());
                b[8..].copy_from_slice(&t.dwHighDateTime.to_le_bytes());
            }
            k.set(name, REG_BINARY, &b).map_err(|e| e.0)
        }
        Source::Task(p) => {
            let k = Key::create(HKEY_CURRENT_USER, p).map_err(|e| e.0)?;
            k.set("State", REG_DWORD, &(if on { 2u32 } else { 1 }).to_le_bytes()).map_err(|e| e.0)?;
            if on {
                k.set("UserEnabledStartupOnce", REG_DWORD, &1u32.to_le_bytes()).map_err(|e| e.0)
            } else {
                let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                k.set("LastDisabledTime", REG_QWORD, &t.to_le_bytes()).map_err(|e| e.0)
            }
        }
    }
}

pub fn bios_seconds() -> Option<f32> {
    Key::open(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Power")?.u32("FwPOSTTime").filter(|v| *v > 0).map(|v| v as f32 / 1000.0)
}

/// Per-image cost of the last logon, recorded by the diagnostics service.
/// The folder is only readable by administrators.
fn costs() -> HashMap<String, (u64, u64)> {
    let mut m = HashMap::new();
    let mut files: Vec<_> = std::fs::read_dir(expand("%SystemRoot%\\System32\\WDI\\LogFiles\\StartupInfo"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
        .filter(|f| f.1.extension().is_some_and(|e| e.eq_ignore_ascii_case("xml")))
        .collect();
    files.sort();
    let Some(b) = files.last().and_then(|f| std::fs::read(&f.1).ok()) else { return m };
    let s = if b.starts_with(&[0xff, 0xfe]) {
        String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    } else {
        String::from_utf8_lossy(&b).into_owned()
    };
    for p in s.split("<Process ").skip(1) {
        let attr = |k: &str| p.split(&format!("{k}=\"")).nth(1).and_then(|x| x.split('"').next()).map(str::to_string);
        let num = |t: &str| -> u64 {
            let Some(x) = p.split(&format!("<{t}")).nth(1) else { return 0 };
            let v: u64 = x.split('>').nth(1).and_then(|x| x.split('<').next()).and_then(|x| x.trim().parse().ok()).unwrap_or(0);
            if x.split('>').next().unwrap_or("").contains("\"us\"") { v / 1000 } else { v }
        };
        if let Some(n) = attr("Name") {
            let f = n.rsplit('\\').next().unwrap_or("").to_ascii_lowercase();
            let e = m.entry(f).or_insert((0, 0));
            e.0 += num("CpuUsage");
            e.1 += num("DiskUsage");
        }
    }
    m
}

/// Pull the local target out of a shell link without instantiating COM.
fn resolve_lnk(p: &str) -> Option<String> {
    lnk_target(&std::fs::read(p).ok()?)
}
/// None for anything that is not a whole link to a local file.
pub fn lnk_target(b: &[u8]) -> Option<String> {
    let u32_ = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()) as usize);
    let u16_ = |o: usize| b.get(o..o + 2).map(|x| u16::from_le_bytes(x.try_into().unwrap()) as usize);
    if u32_(0)? != 0x4c {
        return None;
    }
    let f = u32_(0x14)?;
    let mut o = 0x4c;
    if f & 1 != 0 {
        o += 2 + u16_(o)?;
    }
    if f & 2 != 0 {
        let hdr = u32_(o + 4)?;
        let flags = u32_(o + 8)?;
        if flags & 1 != 0 {
            if hdr >= 0x24 {
                let s = o + u32_(o + 0x1c)?;
                let w: Vec<u16> = b.get(s..)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
                if !w.is_empty() {
                    return Some(String::from_utf16_lossy(&w));
                }
            }
            let s = o + u32_(o + 0x10)?;
            let t = b.get(s..)?.split(|c| *c == 0).next()?;
            return Some(String::from_utf8_lossy(t).into_owned());
        }
    }
    None
}
