//! Small Win32 helpers: strings, registry, formatting.
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;

/// Test lock. While set, the program refuses to end, change or start anything
/// except the listed processes, whatever the UI asks for.
static LOCK: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
pub fn lock_to(pids: Vec<u32>) {
    let _ = LOCK.set(pids);
}
pub fn locked() -> bool {
    LOCK.get().is_some()
}
pub fn may_touch(pid: u32) -> bool {
    LOCK.get().is_none_or(|l| l.contains(&pid))
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn from_wide(b: &[u16]) -> String {
    String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())])
}
pub unsafe fn from_pw(p: PWSTR) -> String {
    if p.is_null() { String::new() } else { unsafe { p.to_string().unwrap_or_default() } }
}

pub struct Key(pub HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}
impl Key {
    pub fn open(root: HKEY, path: &str) -> Option<Key> {
        Self::open_sam(root, path, KEY_READ)
    }
    pub fn open_sam(root: HKEY, path: &str, sam: REG_SAM_FLAGS) -> Option<Key> {
        let p = wide(path);
        let mut h = HKEY::default();
        unsafe { (RegOpenKeyExW(root, PCWSTR(p.as_ptr()), None, sam, &mut h) == ERROR_SUCCESS).then_some(Key(h)) }
    }
    pub fn create(root: HKEY, path: &str) -> Result<Key, WIN32_ERROR> {
        let p = wide(path);
        let mut h = HKEY::default();
        let e = unsafe { RegCreateKeyExW(root, PCWSTR(p.as_ptr()), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_READ | KEY_WRITE, None, &mut h, None) };
        if e == ERROR_SUCCESS { Ok(Key(h)) } else { Err(e) }
    }
    pub fn bytes(&self, name: &str) -> Option<(REG_VALUE_TYPE, Vec<u8>)> {
        let n = wide(name);
        let (mut t, mut l) = (REG_VALUE_TYPE::default(), 0u32);
        unsafe {
            if RegQueryValueExW(self.0, PCWSTR(n.as_ptr()), None, Some(&mut t), None, Some(&mut l)) != ERROR_SUCCESS {
                return None;
            }
            let mut b = vec![0u8; l as usize];
            (RegQueryValueExW(self.0, PCWSTR(n.as_ptr()), None, Some(&mut t), Some(b.as_mut_ptr()), Some(&mut l)) == ERROR_SUCCESS).then(|| {
                b.truncate(l as usize);
                (t, b)
            })
        }
    }
    pub fn str(&self, name: &str) -> Option<String> {
        let (_, b) = self.bytes(name)?;
        let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        Some(from_wide(&w))
    }
    pub fn multi(&self, name: &str) -> Vec<String> {
        self.bytes(name)
            .map(|(_, b)| {
                let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                w.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
            })
            .unwrap_or_default()
    }
    pub fn u32(&self, name: &str) -> Option<u32> {
        self.bytes(name).and_then(|(_, b)| Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?)))
    }
    pub fn u64(&self, name: &str) -> Option<u64> {
        let (_, b) = self.bytes(name)?;
        match b.len() {
            8.. => Some(u64::from_le_bytes(b[..8].try_into().unwrap())),
            4..=7 => Some(u32::from_le_bytes(b[..4].try_into().unwrap()) as u64),
            _ => None,
        }
    }
    pub fn set(&self, name: &str, t: REG_VALUE_TYPE, b: &[u8]) -> Result<(), WIN32_ERROR> {
        let n = wide(name);
        let e = unsafe { RegSetValueExW(self.0, PCWSTR(n.as_ptr()), None, t, Some(b)) };
        if e == ERROR_SUCCESS { Ok(()) } else { Err(e) }
    }
    pub fn unset(&self, name: &str) -> Result<(), WIN32_ERROR> {
        let n = wide(name);
        let e = unsafe { RegDeleteValueW(self.0, PCWSTR(n.as_ptr())) };
        if e == ERROR_SUCCESS { Ok(()) } else { Err(e) }
    }
    pub fn subkeys(&self) -> Vec<String> {
        let mut v = Vec::new();
        let mut b = [0u16; 256];
        loop {
            let mut l = 256;
            let e = unsafe { RegEnumKeyExW(self.0, v.len() as u32, Some(PWSTR(b.as_mut_ptr())), &mut l, None, None, None, None) };
            if e != ERROR_SUCCESS {
                return v;
            }
            v.push(String::from_utf16_lossy(&b[..l as usize]));
        }
    }
    pub fn values(&self) -> Vec<String> {
        let mut v = Vec::new();
        let mut b = vec![0u16; 16384];
        loop {
            let mut l = b.len() as u32;
            let e = unsafe { RegEnumValueW(self.0, v.len() as u32, Some(PWSTR(b.as_mut_ptr())), &mut l, None, None, None, None) };
            if e != ERROR_SUCCESS {
                return v;
            }
            v.push(String::from_utf16_lossy(&b[..l as usize]));
        }
    }
}

/// What follows the folder `dir` in `path`, from the backslash on. Compares without
/// changing case first, which can change how long a text is.
pub fn below<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    let (head, rest) = path.split_at_checked(dir.len())?;
    (head.eq_ignore_ascii_case(dir) && rest.starts_with('\\')).then_some(rest)
}

pub fn expand(s: &str) -> String {
    use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
    if !s.contains('%') {
        return s.to_string();
    }
    let w = wide(s);
    let mut b = vec![0u16; 4096];
    unsafe { ExpandEnvironmentStringsW(PCWSTR(w.as_ptr()), Some(&mut b)) };
    from_wide(&b)
}

/// Resolve `@dll,-id` / ms-resource indirect strings.
pub fn indirect(s: &str) -> String {
    use windows::Win32::UI::Shell::SHLoadIndirectString;
    if !s.starts_with('@') && !s.starts_with("ms-resource") {
        return s.to_string();
    }
    let w = wide(s);
    let mut b = [0u16; 1024];
    unsafe {
        if SHLoadIndirectString(PCWSTR(w.as_ptr()), &mut b, None).is_ok() { from_wide(&b) } else { s.to_string() }
    }
}

/// Bytes that compare the way the user's locale orders text, numbers by value.
pub fn sort_key(s: &str) -> Vec<u8> {
    use windows::Win32::Globalization::*;
    if s.is_empty() {
        return Vec::new();
    }
    let w: Vec<u16> = s.encode_utf16().take(1024).collect();
    let f = LCMAP_SORTKEY | SORT_DIGITSASNUMBERS.0;
    unsafe {
        let n = LCMapStringEx(None, f, &w, None, None, None, Default::default());
        // The destination is typed as text but filled with (and sized in) bytes.
        let mut b = vec![0u16; n.max(0) as usize];
        let n = LCMapStringEx(None, f, &w, Some(&mut b), None, None, Default::default()).max(0) as usize;
        std::slice::from_raw_parts(b.as_ptr() as *const u8, n.min(b.len() * 2)).to_vec()
    }
}
/// 1234567 -> "1,234,567"
pub fn commas(v: u64) -> String {
    let s = v.to_string();
    let mut o = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            o.push(',');
        }
        o.push(c);
    }
    o
}
/// "1,234.5"
pub fn commas1(v: f64) -> String {
    let t = (v.max(0.0) * 10.0).round() as u64;
    format!("{}.{}", commas(t / 10), t % 10)
}

pub fn local_time(ft: i64) -> windows::Win32::Foundation::SYSTEMTIME {
    use windows::Win32::System::Time::*;
    let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let (mut u, mut l) = (Default::default(), Default::default());
    unsafe {
        let _ = FileTimeToSystemTime(&f, &mut u);
        let _ = SystemTimeToTzSpecificLocalTime(None, &u, &mut l);
    }
    l
}
pub fn short_date(t: &SYSTEMTIME) -> String {
    use windows::Win32::Globalization::*;
    let mut b = [0u16; 80];
    unsafe { GetDateFormatEx(PCWSTR::null(), DATE_SHORTDATE, Some(t), PCWSTR::null(), Some(&mut b), PCWSTR::null()) };
    from_wide(&b)
}
pub fn win_err(code: u32) -> String {
    windows::core::Error::from_hresult(windows::core::HRESULT::from_win32(code)).message()
}
