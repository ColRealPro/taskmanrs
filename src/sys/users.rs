//! Terminal-services sessions.
use super::util::*;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::RemoteDesktop::*;

#[derive(Clone, Default, PartialEq)]
pub struct Session {
    pub id: u32,
    pub user: String,
    pub domain: String,
    pub name: String,
    pub client: String,
    pub active: bool,
}
impl Session {
    /// The picture of the account, `px` pixels wide. For a thread of its own.
    pub fn picture(&self, px: i32) -> Option<super::icons::Pix> {
        use windows::Win32::Security::{Authorization::ConvertSidToStringSidW, LookupAccountNameW, PSID, SID_NAME_USE};
        let name = wide(&self.title(true));
        let (mut sid, mut dom) = ([0u64; 9], [0u16; 256]);
        let (mut n, mut d, mut kind) = (72, 256, SID_NAME_USE::default());
        let mut text = PWSTR::null();
        let sid = unsafe {
            let p = PSID(sid.as_mut_ptr() as _);
            LookupAccountNameW(None, PCWSTR(name.as_ptr()), Some(p), &mut n, Some(PWSTR(dom.as_mut_ptr())), &mut d, &mut kind).ok()?;
            ConvertSidToStringSidW(p, &mut text).ok()?;
            let s = from_pw(text);
            let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(text.0 as _)));
            s
        };
        let k = Key::open(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, &format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AccountPicture\\Users\\{sid}"))?;
        // The smallest one that does not have to grow
        let size = [32, 40, 48, 64].into_iter().find(|s| *s >= px).unwrap_or(96);
        super::icons::from_photo(&k.str(&format!("Image{size}"))?, px)
    }
    pub fn title(&self, full: bool) -> String {
        if full && !self.domain.is_empty() { format!("{}\\{}", self.domain, self.user) } else { self.user.clone() }
    }
}

fn info(id: u32, c: WTS_INFO_CLASS) -> String {
    let (mut p, mut n) = (PWSTR::null(), 0);
    unsafe {
        if WTSQuerySessionInformationW(None, id, c, &mut p, &mut n).is_err() {
            return String::new();
        }
        let s = from_pw(p);
        WTSFreeMemory(p.0 as _);
        s
    }
}

pub fn list() -> Vec<Session> {
    let (mut p, mut n) = (std::ptr::null_mut(), 0);
    let mut out = Vec::new();
    unsafe {
        if WTSEnumerateSessionsW(None, 0, 1, &mut p, &mut n).is_err() {
            return out;
        }
        for s in std::slice::from_raw_parts(p, n as usize) {
            let user = info(s.SessionId, WTSUserName);
            if user.is_empty() {
                continue;
            }
            out.push(Session { id: s.SessionId, user, domain: info(s.SessionId, WTSDomainName), name: from_pw(s.pWinStationName), client: info(s.SessionId, WTSClientName), active: s.State == WTSActive });
        }
        WTSFreeMemory(p as _);
    }
    out
}

pub fn current() -> u32 {
    let mut s = 0;
    unsafe {
        let _ = ProcessIdToSessionId(std::process::id(), &mut s);
    }
    s
}
#[link(name = "kernel32")]
extern "system" {
    fn ProcessIdToSessionId(pid: u32, s: *mut u32) -> windows::core::BOOL;
}

fn code(e: windows::core::Error) -> u32 {
    e.code().0 as u32 & 0xffff
}
pub fn disconnect(id: u32) -> Result<(), u32> {
    if crate::sys::util::locked() {
        return Err(5);
    }
    unsafe { WTSDisconnectSession(None, id, false).map_err(code) }
}
pub fn logoff(id: u32) -> Result<(), u32> {
    if crate::sys::util::locked() {
        return Err(5);
    }
    unsafe { WTSLogoffSession(None, id, false).map_err(code) }
}
pub fn connect(id: u32, password: &str) -> Result<(), u32> {
    if crate::sys::util::locked() {
        return Err(5);
    }
    let w = wide(password);
    unsafe { WTSConnectSessionW(id, u32::MAX, windows::core::PCWSTR(w.as_ptr()), false).map_err(code) }
}
/// Fast user switching: the lock screen of that session comes up.
pub fn switch_to(id: u32) -> Result<(), u32> {
    use windows::Win32::System::LibraryLoader::*;
    if crate::sys::util::locked() {
        return Err(5);
    }
    unsafe {
        let m = LoadLibraryW(windows::core::w!("winsta.dll")).map_err(code)?;
        let p = GetProcAddress(m, windows::core::s!("WinStationConnectAndLockDesktop")).ok_or(127u32)?;
        let f: unsafe extern "system" fn(isize, u32) -> u8 = std::mem::transmute(p);
        if f(0, id) != 0 { Ok(()) } else { Err(code(windows::core::Error::from_thread())) }
    }
}
pub fn message(id: u32, title: &str, body: &str) -> Result<(), u32> {
    if crate::sys::util::locked() {
        return Err(5);
    }
    let (t, b) = (wide(title), wide(body));
    let mut r = Default::default();
    unsafe {
        WTSSendMessageW(None, id, windows::core::PCWSTR(t.as_ptr()), (t.len() as u32 - 1) * 2, windows::core::PCWSTR(b.as_ptr()), (b.len() as u32 - 1) * 2, Default::default(), 0, &mut r, false).map_err(code)
    }
}
