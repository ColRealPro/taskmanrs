//! App history, read from the System Resource Usage Monitor.
//!
//! A month of SRUM is ~80k records and srumapi keeps hundreds of megabytes alive
//! while decoding them, so the query runs in a short-lived copy of this program
//! that sends per-app totals back.
//! Daily totals are kept, so that later only the time since has to be read.
use crate::app::App;
use crate::engine::{spread, Engine};
use crate::list::Cell;
use crate::sys::cache::{self, Entry, Files};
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
    let mut files = Files::open("history.bin", px);
    // raw SRUM name -> the app without its numbers
    let mut known: HashMap<(bool, String), HistItem> = HashMap::new();
    let mut sums: HashMap<(bool, String), [u64; 5]> = HashMap::new();
    // The helper sends full sets of totals, each a better one than the last.
    for l in BufReader::new(out).lines().map_while(Result::ok) {
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() == 7 {
            let v = sums.entry((f[0] == "2", f[1].to_string())).or_default();
            (0..5).for_each(|k| v[k] += f[k + 2].parse::<u64>().unwrap_or(0));
            continue;
        }
        let new: Vec<_> = sums.keys().filter(|k| !known.contains_key(k)).cloned().collect();
        let paths: Vec<String> = new.iter().map(|k| if k.0 { String::new() } else { dos_path(&k.1, &devs) }).collect();
        let got = files.fetch(&paths, |p| if p.contains('\\') && std::path::Path::new(p).exists() { Entry { info: procs::file_info(p), icon: icons::from_file(p, 0, px), ..Default::default() } } else { Entry::default() });
        let todo: Vec<_> = new.iter().zip(paths).zip(got).collect();
        let items = spread(&todo, |((k, p), f)| resolve(k.0, &k.1, p, f, e, px));
        known.extend(new.iter().cloned().zip(items));
        let mut items: HashMap<&str, HistItem> = HashMap::new();
        for (k, v) in &sums {
            let it = items.entry(&known[k].id).or_insert_with(|| known[k].clone());
            (0..5).for_each(|k| it.v[k] += v[k]);
        }
        let (v, end): (Vec<HistItem>, bool) = (items.into_values().collect(), l == "end");
        e.post_ui(move |a: &mut App| a.history(gen, v, end));
        sums.clear();
    }
    files.save(|p| known.values().any(|i| i.path == p));
    let _ = ch.wait();
}
/// \Device\HarddiskVolume3\... with its drive letter.
fn dos_path(raw: &str, devs: &[(String, String)]) -> String {
    let low = raw.to_lowercase();
    devs.iter().find(|(d, _)| low.starts_with(&format!("{}\\", d.to_lowercase()))).map_or(raw.to_string(), |(d, l)| format!("{l}{}", &raw[d.len()..]))
}
fn resolve(packaged: bool, raw: &str, path: &str, file: &Entry, e: &Engine, px: i32) -> HistItem {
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
    if !path.contains('\\') {
        return HistItem { id: low, name: raw.into(), ..Default::default() };
    }
    // Only files that are there have a stamp.
    if file.stamp == 0 {
        return gone();
    }
    let icon = file.icon.clone().map_or(0, |i| e.add_icon(i));
    let name = if file.info.desc.is_empty() { path.rsplit('\\').next().unwrap_or("").to_string() } else { file.info.desc.clone() };
    HistItem { id: path.to_lowercase(), name, icon, path: path.into(), ..Default::default() }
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
    let days = start / DAY;
    // Every query costs the service a second whatever its length, one after the
    // other, so past days are kept and only the time since is asked for.
    let mut old = Past::read(reset);
    old.sums.retain(|k, _| k.0 >= days);
    if old.have != 0 {
        send(&old.sums, "part");
    }
    // Usage is written down hourly.
    let last = (old.until - DAY / 12) / DAY;
    let all = std::sync::Mutex::new((old.sums, 0u32));
    std::thread::scope(|t| {
        for prov in [1u32, 0, 2] {
            let (all, have) = (&all, old.have);
            t.spawn(move || {
                unsafe {
                    let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
                }
                let ask = |from: i64| {
                    let mut set = std::ptr::null_mut();
                    let r = unsafe { q(prov, &systime(from), &systime(end), 1, &mut set) };
                    (r == 0 && !set.is_null()).then_some(set)
                };
                let cols = match prov { 1 => 0..1, 0 => 1..4, _ => 4..5 };
                let from = if have >> prov & 1 == 1 { start.max(last * DAY) } else { start };
                let whole = from;
                // The very first time, the last day alone gives something to look at.
                let steps = if have == 0 && prov == 1 && end - DAY > whole { vec![end - DAY, whole] } else { vec![whole] };
                for from in steps {
                    let Some(set) = ask(from) else { return };
                    let mut new: Sums = HashMap::new();
                    // SAFETY: layout recovered from srumapi; counts come from the API.
                    let recs = unsafe { if (*set).p.is_null() { &[] } else { std::slice::from_raw_parts((*set).p, (*set).n as usize) } };
                    for r in recs {
                        if r.name.is_null() || r.vals.is_null() || r.kind > 2 {
                            continue;
                        }
                        let name = unsafe { PCWSTR(r.name).to_string().unwrap_or_default() }.replace(['\t', '\n', '\r'], " ");
                        let vals = unsafe { std::slice::from_raw_parts(r.vals, r.n as usize) };
                        let g = |id: u32| vals.iter().find(|v| v.id == id && v.ty < 2).map_or(0, |v| if v.ty == 0 { v.v as u32 as u64 } else { v.v });
                        // Around midnight a record may carry the next day's date.
                        let s = new.entry((filetime(&r.time).clamp(from, end) / DAY, r.kind, name)).or_default();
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
                    let mut a = all.lock().unwrap();
                    for (_, v) in a.0.iter_mut().filter(|x| x.0 .0 >= from / DAY) {
                        v[cols.clone()].fill(0);
                    }
                    for (k, v) in new {
                        let s = a.0.entry(k).or_default();
                        cols.clone().for_each(|c| s[c] = v[c]);
                    }
                    if from == whole {
                        a.1 |= 1 << prov;
                    }
                    if have == 0 {
                        send(&a.0, "part");
                    }
                }
            });
        }
    });
    let (sums, done) = all.into_inner().unwrap();
    send(&sums, "end");
    // A part that failed now is only as good as before; ask for all of it next time.
    Past { have: done, until: end, sums }.write(reset);
}

/// (day, kind, SRUM name) -> CPU 100 ns, sent, received, metered, notifications
type Sums = HashMap<(i64, u32, String), [u64; 5]>;
#[derive(Default)]
struct Past {
    /// Bit per SRUM provider that is complete up to `until`.
    have: u32,
    until: i64,
    sums: Sums,
}
const PAST: &str = "usage.txt";
/// Nothing of a deleted history stays behind.
pub fn forget() {
    let _ = std::fs::remove_file(cache::path(PAST));
}
impl Past {
    fn read(reset: i64) -> Past {
        std::fs::read_to_string(cache::path(PAST)).ok().and_then(|s| Past::parse(&s, reset)).unwrap_or_default()
    }
    fn parse(s: &str, reset: i64) -> Option<Past> {
        let mut l = s.lines();
        let h: Vec<i64> = l.next()?.split('\t').map_while(|v| v.parse().ok()).collect();
        let &[2, r, have, until] = &h[..] else { return None };
        if r != reset || until > now() {
            return None;
        }
        let mut p = Past { have: have as u32, until, sums: HashMap::new() };
        for l in l {
            let mut f = l.split('\t');
            let (kind, name) = (f.next()?.parse().ok()?, f.next()?);
            for d in f {
                let v: Vec<i64> = d.split(' ').map_while(|v| v.parse().ok()).collect();
                let &[day, a, b, c, d, e] = &v[..] else { return None };
                p.sums.insert((day, kind, name.into()), [a, b, c, d, e].map(|v| v as u64));
            }
        }
        Some(p)
    }
    fn text(&self, reset: i64) -> String {
        let mut o = format!("2\t{reset}\t{}\t{}\n", self.have, self.until);
        let mut apps: HashMap<(u32, &str), String> = HashMap::new();
        for ((d, k, n), v) in self.sums.iter().filter(|x| x.1.iter().any(|v| *v != 0)) {
            *apps.entry((*k, n)).or_default() += &format!("\t{d} {} {} {} {} {}", v[0], v[1], v[2], v[3], v[4]);
        }
        for ((k, n), days) in apps {
            o += &format!("{k}\t{n}{days}\n");
        }
        o
    }
    fn write(&self, reset: i64) {
        cache::write(PAST, self.text(reset).as_bytes());
    }
}
/// Totals over all days, for the window.
fn send(sums: &Sums, end: &str) {
    let mut t: HashMap<(u32, &str), [u64; 5]> = HashMap::new();
    for ((_, k, n), v) in sums {
        let s = t.entry((*k, n)).or_default();
        (0..5).for_each(|i| s[i] += v[i]);
    }
    let mut o = String::new();
    for ((k, n), v) in t.into_iter().filter(|x| x.1.iter().any(|v| *v != 0)) {
        o += &format!("{k}\t{n}\t{}\t{}\t{}\t{}\t{}\n", v[0], v[1], v[2], v[3], v[4]);
    }
    o += &format!("{end}\n");
    let mut so = std::io::stdout().lock();
    // The window went away: stop working.
    if so.write_all(o.as_bytes()).and_then(|_| so.flush()).is_err() {
        std::process::exit(0);
    }
}
fn filetime(t: &[u16; 8]) -> i64 {
    let s = SYSTEMTIME { wYear: t[0], wMonth: t[1], wDayOfWeek: t[2], wDay: t[3], wHour: t[4], wMinute: t[5], wSecond: t[6], wMilliseconds: t[7] };
    let mut f = FILETIME::default();
    unsafe {
        let _ = windows::Win32::System::Time::SystemTimeToFileTime(&s, &mut f);
    }
    (f.dwHighDateTime as i64) << 32 | f.dwLowDateTime as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn past_days_survive_a_round_trip() {
        let p = Past { have: 3, until: 5, sums: [((9, 2, "a b_c".to_string()), [1, 2, 3, 4, 5]), ((8, 0, "x".into()), [0; 5])].into() };
        let q = Past::parse(&p.text(7), 7).unwrap();
        assert_eq!((q.have, q.until, q.sums.len(), q.sums[&(9, 2, "a b_c".to_string())]), (3, 5, 1, [1, 2, 3, 4, 5]));
        // Another reset time, and a cut file.
        assert!(Past::parse(&p.text(7), 8).is_none() && Past::parse(p.text(7).trim_end().trim_end_matches(" 5"), 7).is_none());
    }
    #[test]
    fn times_convert_both_ways() {
        let t = 133_800_000_000_000_000;
        let s = systime(t);
        assert_eq!(filetime(&[s.wYear, s.wMonth, s.wDayOfWeek, s.wDay, s.wHour, s.wMinute, s.wSecond, s.wMilliseconds]), t);
    }
}
