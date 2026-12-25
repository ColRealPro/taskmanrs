//! Service enumeration and control.
use super::util::*;
use std::collections::HashMap;
use windows::core::PCWSTR;
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows::Win32::System::Services::*;

#[derive(Clone, PartialEq)]
pub struct Service {
    pub name: String,
    pub display: String,
    pub pid: u32,
    pub state: u32,
    pub accepts: u32,
    pub group: std::sync::Arc<str>,
}
impl Service {
    pub fn status(&self) -> &'static str {
        match self.state {
            1 => "Stopped", 2 => "Starting", 3 => "Stopping", 4 => "Running", 5 => "Continuing", 6 => "Pausing", 7 => "Paused", _ => "",
        }
    }
}

struct Scm(SC_HANDLE);
impl Drop for Scm {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

#[derive(Default)]
pub struct Services {
    scm: Option<Scm>,
    groups: HashMap<String, std::sync::Arc<str>>,
    buf: Vec<u64>,
}
unsafe impl Send for Services {}

impl Services {
    pub fn list(&mut self) -> Vec<Service> {
        if self.scm.is_none() {
            self.scm = unsafe { OpenSCManagerW(None, None, SC_MANAGER_ENUMERATE_SERVICE | SC_MANAGER_CONNECT).ok().map(Scm) };
        }
        let Some(scm) = &self.scm else { return Vec::new() };
        let mut out = Vec::new();
        let mut resume = 0;
        loop {
            let (mut need, mut n) = (0, 0);
            let e = unsafe {
                let b = std::slice::from_raw_parts_mut(self.buf.as_mut_ptr() as *mut u8, self.buf.len() * 8);
                EnumServicesStatusExW(scm.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, Some(b), &mut need, &mut n, Some(&mut resume), None)
            };
            if e.is_err() && n == 0 {
                if (need as usize) > 0 && self.buf.len() * 8 < 1 << 20 {
                    self.buf = vec![0; self.buf.len() + need as usize / 8 + 1024];
                    resume = 0;
                    continue;
                }
                break;
            }
            let p = self.buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW;
            for i in 0..n as usize {
                let s = unsafe { &*p.add(i) };
                let name = unsafe { from_pw(s.lpServiceName) };
                let group = match self.groups.get(&name) {
                    Some(g) => g.clone(),
                    None => {
                        let g: std::sync::Arc<str> = svc_group(&name).into();
                        self.groups.insert(name.clone(), g.clone());
                        g
                    }
                };
                let st = &s.ServiceStatusProcess;
                out.push(Service { display: unsafe { from_pw(s.lpDisplayName) }, pid: st.dwProcessId, state: st.dwCurrentState.0, accepts: st.dwControlsAccepted, name, group });
            }
            if e.is_ok() {
                break;
            }
        }
        out
    }
}

fn svc_group(name: &str) -> String {
    let Some(k) = Key::open(HKEY_LOCAL_MACHINE, &format!("SYSTEM\\CurrentControlSet\\Services\\{name}")) else { return String::new() };
    let p = k.str("ImagePath").unwrap_or_default();
    let l = p.to_ascii_lowercase();
    if !l.contains("svchost") {
        return String::new();
    }
    l.find(" -k ").map(|i| p[i + 4..].split_whitespace().next().unwrap_or("").trim_matches('"').to_string()).unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ctl {
    Start,
    Stop,
    Restart,
}
/// Blocking; run on a worker thread.
pub fn control(name: &str, c: Ctl) -> Result<(), u32> {
    if crate::sys::util::locked() {
        return Err(5);
    }
    let err = |e: windows::core::Error| (e.code().0 as u32) & 0xffff;
    unsafe {
        let scm = Scm(OpenSCManagerW(None, None, SC_MANAGER_CONNECT).map_err(err)?);
        let n = wide(name);
        let acc = match c {
            Ctl::Start => SERVICE_START | SERVICE_QUERY_STATUS,
            Ctl::Stop => SERVICE_STOP | SERVICE_QUERY_STATUS,
            Ctl::Restart => SERVICE_START | SERVICE_STOP | SERVICE_QUERY_STATUS,
        };
        let s = Scm(OpenServiceW(scm.0, PCWSTR(n.as_ptr()), acc).map_err(err)?);
        let mut st = SERVICE_STATUS::default();
        if c != Ctl::Start {
            ControlService(s.0, SERVICE_CONTROL_STOP, &mut st).map_err(err)?;
            for _ in 0..120 {
                let _ = QueryServiceStatus(s.0, &mut st);
                if st.dwCurrentState == SERVICE_STOPPED {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        }
        if c != Ctl::Stop {
            StartServiceW(s.0, None).map_err(err)?;
        }
    }
    Ok(())
}
