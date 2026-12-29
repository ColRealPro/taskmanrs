//! What is known about files from earlier runs, kept in %LOCALAPPDATA%\taskmanrs,
//! so names and icons are there before anything has to be read from the files.
use super::icons::Pix;
use super::procs::FileInfo;
use super::util::*;
use crate::engine::spread;
use std::collections::HashMap;
use std::path::PathBuf;
use windows::Win32::Storage::FileSystem::*;

const VERSION: u32 = 4;
const MAX: usize = 1500;

#[derive(Clone, Default, PartialEq)]
pub struct Entry {
    /// Filled in by `put`
    pub stamp: u64,
    pub info: FileInfo,
    /// What the program goes by
    pub app: String,
    pub icon: Option<Pix>,
}
pub struct Files {
    name: &'static str,
    head: [u32; 3],
    map: HashMap<String, Entry>,
    dirty: bool,
}

pub fn path(name: &str) -> PathBuf {
    PathBuf::from(expand("%LOCALAPPDATA%\\taskmanrs")).join(name)
}
/// Replaces the file in one step; a reader sees the old or the new one.
pub fn write(name: &str, b: &[u8]) {
    let p = path(name);
    let t = path(&format!("{name}.{}", std::process::id()));
    let _ = p.parent().map(std::fs::create_dir_all);
    if std::fs::write(&t, b).and_then(|_| std::fs::rename(&t, &p)).is_err() {
        let _ = std::fs::remove_file(&t);
    }
}

/// Changes whenever the file does; 0 when there is none.
pub fn stamp(path: &str) -> u64 {
    let w = wide(path);
    let mut d = WIN32_FILE_ATTRIBUTE_DATA::default();
    if path.is_empty() || unsafe { GetFileAttributesExW(windows::core::PCWSTR(w.as_ptr()), GetFileExInfoStandard, &mut d as *mut _ as _) }.is_err() {
        return 0;
    }
    let t = (d.ftLastWriteTime.dwHighDateTime as u64) << 32 | d.ftLastWriteTime.dwLowDateTime as u64;
    let n = (d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64;
    (t ^ n.rotate_left(40)).max(1)
}

impl Files {
    pub fn open(name: &'static str, px: i32) -> Files {
        let lang = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } as u32;
        let mut f = Files { name, head: [VERSION, px as u32, lang], map: HashMap::new(), dirty: false };
        if let Ok(b) = std::fs::read(path(name)) {
            f.map = parse(&b, f.head).unwrap_or_default();
        }
        f
    }
    pub fn get(&self, path: &str) -> Option<&Entry> {
        self.map.get(path).filter(|e| e.stamp == stamp(path))
    }
    pub fn put(&mut self, path: &str, mut e: Entry) {
        e.stamp = stamp(path);
        if e.stamp != 0 {
            self.dirty |= self.map.get(path) != Some(&e);
            self.map.insert(path.to_string(), e);
        }
    }
    /// One entry per path; those not known yet are made on a few threads.
    pub fn fetch(&mut self, paths: &[String], make: impl Fn(&str) -> Entry + Sync) -> Vec<Entry> {
        let this = &*self;
        let got = spread(paths, |p| match this.get(p) {
            Some(e) => (e.clone(), false),
            None => (Entry { stamp: stamp(p), ..make(p) }, true),
        });
        paths
            .iter()
            .zip(got)
            .map(|(p, (e, new))| {
                if new {
                    self.put(p, e.clone());
                }
                e
            })
            .collect()
    }
    /// Keeps the entries of `used` and, while there is room, the others.
    pub fn save(self, used: impl Fn(&str) -> bool) {
        if !self.dirty {
            return;
        }
        let mut v: Vec<_> = self.map.iter().collect();
        v.sort_by_key(|e| !used(e.0));
        let mut b = Vec::new();
        self.head.iter().for_each(|h| b.extend(h.to_le_bytes()));
        for (p, e) in v.into_iter().take(MAX) {
            b.extend(e.stamp.to_le_bytes());
            for s in [p, &e.info.desc, &e.info.company, &e.app] {
                b.extend((s.len() as u32).to_le_bytes());
                b.extend(s.as_bytes());
            }
            b.push(e.icon.is_some() as u8);
            e.icon.iter().flat_map(|i| i.iter()).for_each(|p| b.extend(p.to_le_bytes()));
        }
        write(self.name, &b);
    }
}
/// None for anything that is not exactly what `save` writes.
fn parse(b: &[u8], head: [u32; 3]) -> Option<HashMap<String, Entry>> {
    fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (x, y) = b.split_at_checked(n)?;
        *b = y;
        Some(x)
    }
    fn num(b: &mut &[u8]) -> Option<u32> {
        Some(u32::from_le_bytes(take(b, 4)?.try_into().ok()?))
    }
    fn text(b: &mut &[u8]) -> Option<String> {
        let n = num(b)? as usize;
        String::from_utf8(take(b, n)?.to_vec()).ok()
    }
    let b = &mut &*b;
    if [num(b)?, num(b)?, num(b)?] != head {
        return None;
    }
    let n = (head[1] * head[1]) as usize * 4;
    let mut m = HashMap::new();
    while !b.is_empty() {
        let stamp = num(b)? as u64 | (num(b)? as u64) << 32;
        let p = text(b)?;
        let mut e = Entry { stamp, info: FileInfo { desc: text(b)?, company: text(b)? }, app: text(b)?, icon: None };
        if take(b, 1)?[0] != 0 {
            e.icon = Some(take(b, n)?.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect());
        }
        m.insert(p, e);
    }
    Some(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn entries_survive_a_round_trip_and_damage_is_refused() {
        const N: &str = "taskmanrs-selftest.bin";
        let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let e = Entry { info: FileInfo { desc: "Größe".into(), company: "".into() }, app: "x".into(), icon: Some(vec![7u32; 256].into()), ..Default::default() };
        let mut f = Files::open(N, 16);
        f.put(&exe, e.clone());
        f.put("C:\\missing.exe", e);
        f.save(|_| true);
        let f = Files::open(N, 16);
        let g = f.get(&exe).unwrap();
        assert_eq!((g.info.desc.as_str(), g.app.as_str(), g.icon.as_ref().unwrap()[255]), ("Größe", "x", 7));
        assert_eq!(f.map.len(), 1);
        assert!(Files::open(N, 20).map.is_empty());
        let mut b = std::fs::read(path(N)).unwrap();
        b.pop();
        assert!(parse(&b, f.head).is_none());
        std::fs::remove_file(path(N)).unwrap();
    }
}
