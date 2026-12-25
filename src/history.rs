//! App history, read from the System Resource Usage Monitor.
//!
//! A month of SRUM is ~80k records and srumapi keeps hundreds of megabytes alive
//! while decoding them, so the query runs in a short-lived copy of this program
//! that streams per-app totals back, newest days first.
use crate::app::App;
use crate::engine::Engine;
use crate::list::Cell;
use crate::sys::packages::{self, Package};
use crate::sys::util::*;
use crate::sys::{icons, procs};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::sync::Arc;
use windows::core::{s, w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::*;

const DAY: i64 = 864_000_000_000;
const DAYS: i64 = 30;

#[derive(Clone, Default)]
pub struct HistItem {
    pub id: String,
    pub name: String,
    pub icon: u32,
    pub packaged: bool,
    pub path: String,
    aumid: String,
    /// CPU 100 ns, sent, received, metered, notifications
    pub v: [u64; 5],
}
fn mb(v: u64) -> Cell {
    if v == 0 { "0 MB".into() } else { format!("{} MB", commas1((v as f64 / 1048576.0).max(0.1))).into() }
}
impl HistItem {
    pub fn value(&self, col: u16) -> u64 {
        let v = &self.v;
        match col {
            2 => v[0],
            3 => v[1] + v[2],
            4 => v[3],
            5 => v[4],
            6 => (v[1] + v[2]).saturating_sub(v[3]),
            7 => v[2],
            8 => v[1],
            _ => 0,
        }
    }
    /// `all` is the column's total over every app. A cell is shaded by its share of
    /// that, the darker shades only once the total itself is worth noticing.
    pub fn cell(&self, col: u16, all: u64) -> Cell {
        let mut c = self.text(col);
        if (2..=5).contains(&col) {
            const M: u64 = 1 << 20;
            let min = if col == 2 { [10, 20, 30, 40].map(|s| s * 10_000_000) } else { [7 * M, 12 * M, 19 * M, 26 * M] };
            let share = self.value(col) as f64 / all.max(1) as f64;
            c.heat = 1 + (0..4).rev().find(|&i| all > min[i] && share > [0.0, 0.1, 0.3, 0.5][i]).map_or(0, |i| i as u8 + 1);
        }
        c
    }
    fn text(&self, col: u16) -> Cell {
        match col {
            1 => Cell { text: self.name.clone().into(), icon: Some(self.icon), ..Default::default() },
            2 => {
                let s = (self.v[0] / 10_000_000).max((self.v[0] > 0) as u64);
                format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60).into()
            }
            _ => mb(self.value(col)),
        }
    }
    pub fn launch(&self) -> String {
        if self.aumid.is_empty() { self.path.clone() } else { format!("shell:AppsFolder\\{}", self.aumid) }
    }
}
fn now() -> i64 {
    let t = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    (t.dwHighDateTime as i64) << 32 | t.dwLowDateTime as i64
}
/// Start of the reported period.
pub fn since(reset: i64) -> i64 {
    reset.max(now() - DAYS * DAY)
}

// ---- parent side ------------------------------------------------------------
pub fn load(gen: u32, reset: i64, e: &Arc<Engine>, px: i32) {
    use std::os::windows::process::CommandExt;
    let Ok(exe) = std::env::current_exe() else { return };
    let Ok(mut ch) = std::process::Command::new(exe).args(["--history", &reset.to_string()]).stdout(std::process::Stdio::piped()).creation_flags(0x0800_0000 | 0x4000).spawn() else { return };
    let Some(out) = ch.stdout.take() else { return };
    let devs = procs::dos_devices();
    let mut items: HashMap<String, HistItem> = HashMap::new();
    // raw SRUM name -> item id
    let mut names: HashMap<String, String> = HashMap::new();
    let mut last = std::time::Instant::now();
    let mut lines = BufReader::new(out).lines().map_while(Result::ok);
    loop {
        let l = lines.next();
        let end = l.is_none();
        if let Some(l) = &l {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() == 7 {
                let id = match names.get(f[1]) {
                    Some(i) => i.clone(),
                    None => {
                        let it = resolve(f[0] == "2", f[1], &devs, e, px);
                        let id = it.id.clone();
                        items.entry(id.clone()).or_insert(it);
                        names.insert(f[1].into(), id.clone());
                        id
                    }
                };
                if let Some(it) = items.get_mut(&id) {
                    for k in 0..5 {
                        it.v[k] += f[k + 2].parse::<u64>().unwrap_or(0);
                    }
                }
            }
        }
        if end || last.elapsed().as_millis() > 700 {
            last = std::time::Instant::now();
            let v: Vec<HistItem> = items.values().cloned().collect();
            e.post_ui(move |a: &mut App| a.history(gen, v, end));
        }
        if end {
            break;
        }
    }
    let _ = ch.wait();
}
fn resolve(packaged: bool, raw: &str, devs: &[(String, String)], e: &Engine, px: i32) -> HistItem {
    let gone = || HistItem { id: "?".into(), name: "Uninstalled processes".into(), ..Default::default() };
    if packaged {
        let p: Vec<&str> = raw.split('_').collect();
        let fam = format!("{}_{}", p[0], p[p.len() - 1]);
        let Some(k) = Package::open(raw).or_else(|| packages::by_family(&fam)) else { return HistItem { packaged: true, ..gone() } };
        let icon = k.logo("", px, true).and_then(|f| icons::from_png(&f, px)).map_or(0, |i| e.add_icon(i));
        let name = Some(k.app_name("")).filter(|n| !n.is_empty()).unwrap_or_else(|| p[0].to_string());
        return HistItem { id: fam.clone(), name, icon, packaged: true, aumid: k.app_id("").map(|a| format!("{fam}!{a}")).unwrap_or_default(), ..Default::default() };
    }
    let low = raw.to_lowercase();
    if low == "system" {
        return HistItem { id: low, name: "System".into(), ..Default::default() };
    }
    let path = devs.iter().find(|(d, _)| low.starts_with(&format!("{}\\", d.to_lowercase()))).map_or(raw.to_string(), |(d, l)| format!("{l}{}", &raw[d.len()..]));
    if !path.contains('\\') {
        return HistItem { id: low, name: raw.into(), ..Default::default() };
    }
    if !std::path::Path::new(&path).exists() {
        return gone();
    }
    let d = procs::file_info(&path).desc;
    let icon = icons::from_file(&path, 0, px).map_or(0, |i| e.add_icon(i));
    let name = if d.is_empty() { path.rsplit('\\').next().unwrap_or("").to_string() } else { d };
    HistItem { id: path.to_lowercase(), name, icon, path, ..Default::default() }
}

// ---- helper process ----------------------------------------------------------
#[repr(C)]
struct RecordSet {
    n: u32,
    p: *const Record,
}
#[repr(C)]
struct Record {
    time: [u16; 8],
    kind: u32,
    _a: u32,
    name: *const u16,
    sid_len: u32,
    sid: *const u8,
    n: u16,
    vals: *const Value,
}
#[repr(C)]
struct Value {
    id: u32,
    ty: u32,
    v: u64,
    _x: u64,
}
fn systime(ft: i64) -> SYSTEMTIME {
    let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let mut s = SYSTEMTIME::default();
    unsafe {
        let _ = windows::Win32::System::Time::FileTimeToSystemTime(&f, &mut s);
    }
    s
}
pub fn helper(reset: i64) {
    type Query = unsafe extern "system" fn(u32, *const SYSTEMTIME, *const SYSTEMTIME, u32, *mut *mut RecordSet) -> u32;
    type Free = unsafe extern "system" fn(*mut RecordSet);
    let (q, fr): (Query, Free) = unsafe {
        let Ok(m) = LoadLibraryExW(w!("srumapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return };
        let (Some(a), Some(b)) = (GetProcAddress(m, s!("SruQueryStats")), GetProcAddress(m, s!("SruFreeRecordSet"))) else { return };
        (std::mem::transmute(a), std::mem::transmute(b))
    };
    let hz = Key::open(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0").and_then(|k| k.u32("~MHz")).unwrap_or(3000).max(1) as u64;
    let (end, start) = (now(), since(reset));
    let ths: Vec<_> = [1u32, 0, 2]
        .into_iter()
        .map(|prov| {
            std::thread::spawn(move || {
                unsafe {
                    let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
                }
                let mut hi = end;
                let mut step = DAY;
                while hi > start {
                    let lo = (hi - step).max(start);
                    let mut set = std::ptr::null_mut();
                    let r = unsafe { q(prov, &systime(lo), &systime(hi), 1, &mut set) };
                    let mut sum: HashMap<(u32, String), [u64; 5]> = HashMap::new();
                    if r == 0 && !set.is_null() {
                        // SAFETY: layout recovered from srumapi; counts come from the API.
                        let recs = unsafe { if (*set).p.is_null() { &[] } else { std::slice::from_raw_parts((*set).p, (*set).n as usize) } };
                        for r in recs {
                            if r.name.is_null() || r.vals.is_null() || r.kind > 2 {
                                continue;
                            }
                            let name = unsafe { PCWSTR(r.name).to_string().unwrap_or_default() };
                            let vals = unsafe { std::slice::from_raw_parts(r.vals, r.n as usize) };
                            let g = |id: u32| vals.iter().find(|v| v.id == id && v.ty < 2).map_or(0, |v| if v.ty == 0 { v.v as u32 as u64 } else { v.v });
                            let s = sum.entry((r.kind, name)).or_default();
                            match prov {
                                1 => s[0] += (g(0) + g(1)) / hz * 10,
                                0 => {
                                    s[1] += g(3);
                                    s[2] += g(4);
                                    if g(2) != 0 {
                                        s[3] += g(3) + g(4);
                                    }
                                }
                                _ => s[4] += g(1),
                            }
                        }
                        unsafe { fr(set) };
                    }
                    let mut o = String::new();
                    for ((k, n), v) in sum {
                        if v.iter().any(|x| *x != 0) {
                            o += &format!("{k}\t{}\t{}\t{}\t{}\t{}\t{}\n", n.replace(['\t', '\n'], " "), v[0], v[1], v[2], v[3], v[4]);
                        }
                    }
                    let mut so = std::io::stdout().lock();
                    // The window went away: stop working.
                    if so.write_all(o.as_bytes()).and_then(|_| so.flush()).is_err() {
                        std::process::exit(0);
                    }
                    hi = lo;
                    step = 6 * DAY;
                }
            })
        })
        .collect();
    for t in ths {
        let _ = t.join();
    }
}
