//! Per-process sampling.
use super::nt::*;
use super::util::*;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use windows::core::PWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::System::Threading::*;

pub const PID_INTERRUPTS: u32 = u32::MAX;
pub const PID_TRANSIENT: u32 = u32::MAX - 1;

#[derive(Default, Debug, Clone, PartialEq)]
pub struct FileInfo {
    pub desc: String,
    pub company: String,
}

/// Things about a process that never change while it lives.
pub struct Static {
    pub pid: u32,
    pub create: i64,
    /// Image name, e.g. `chrome.exe`.
    pub image: String,
    /// Set for browsers that name their own processes.
    pub host: Option<super::work::Host>,
    pub path: String,
    pub file: OnceLock<Arc<FileInfo>>,
    /// What this process goes by, see `name`.
    pub app: OnceLock<String>,
    /// The same as of the last run, shown until it is known.
    pub was: OnceLock<String>,
    pub icon: OnceLock<u32>,
    /// The packaged app it is part of, empty for none, and the icon of that.
    pub pack: OnceLock<String>,
    pub logo: OnceLock<u32>,
    /// A Store app of the kind that lives in a sandbox, which goes by the logo everywhere but in Details
    pub tile: OnceLock<bool>,
    /// What Details calls the package it runs under
    pub label: OnceLock<String>,
    pub det: OnceLock<Detail>,
    pub cmd: OnceLock<String>,
    pub pkg: OnceLock<Option<String>>,
    pub ctx: OnceLock<&'static str>,
}
/// A description without what looks like a file extension, whatever follows the dot:
/// Task Manager lists `PowerToys.Run` as "PowerToys".
pub fn stem(s: &str) -> &str {
    let f = s.rfind(['\\', '/']).map_or(0, |i| i + 1);
    // What follows a colon would be a stream of the file.
    let name = s[f..].split(':').next().unwrap_or("");
    match name.rfind('.') {
        Some(i) if i > 0 && name != ".." => &s[..f + i],
        _ => s,
    }
}
impl Static {
    /// Display name used by the Processes page: file description, else image name.
    pub fn title(&self) -> &str {
        match self.file.get() {
            Some(f) if !f.desc.is_empty() => &f.desc,
            _ => &self.image,
        }
    }
    /// Name of the program's rows.
    pub fn app_title(&self) -> &str {
        match self.app.get().or_else(|| self.was.get()) {
            Some(a) if !a.is_empty() => a,
            _ => self.title(),
        }
    }
    /// Icon of its row in Processes and Users
    pub fn face(&self) -> Option<u32> {
        self.logo.get().filter(|_| self.tile.get() == Some(&true)).or_else(|| self.icon.get()).copied()
    }
    /// Whether Windows runs it as such an app.
    pub fn immersive(&self) -> bool {
        #[link(name = "user32", kind = "raw-dylib")]
        unsafe extern "system" {
            fn GetProcessUIContextInformation(p: HANDLE, i: *mut [u32; 2]) -> i32;
        }
        let mut i = [0; 2];
        self.open(PROCESS_QUERY_LIMITED_INFORMATION).is_ok_and(|h| unsafe { GetProcessUIContextInformation(h.0, &mut i) } != 0) && i[0] == 1
    }
    pub fn pack(&self) -> Option<&str> {
        self.pack.get().map(String::as_str).filter(|s| !s.is_empty())
    }
    /// The app the process belongs to names it, then its description, then its file.
    pub fn name(&self, app: &str) -> String {
        // The kernel goes by its file, and what else runs in it by what that says.
        let kernel = || expand("%SystemRoot%\\System32\\ntoskrnl.exe");
        match self.image.as_str() {
            _ if self.pid == 4 => return super::packages::shell_name(&kernel()).unwrap_or_default(),
            "Registry" | "Secure System" => return stem(&file_info(&kernel()).desc).to_string(),
            _ => {}
        }
        // Services and web pages have names of their own.
        if self.pid <= 4 || self.host == Some(super::work::Host::WebView) || self.image.eq_ignore_ascii_case("svchost.exe") {
            return String::new();
        }
        if !app.is_empty() {
            return app.to_string();
        }
        match self.file.get() {
            Some(f) if !f.desc.is_empty() => stem(&f.desc).to_string(),
            _ => super::packages::shell_name(&self.path).unwrap_or_default(),
        }
    }
    pub fn publisher(&self) -> &str {
        self.file.get().map(|f| f.company.as_str()).unwrap_or("")
    }
    pub fn open(&self, a: PROCESS_ACCESS_RIGHTS) -> windows::core::Result<Handle> {
        open_process(self.pid, a)
    }
    pub fn cmdline(&self) -> &str {
        self.cmd.get_or_init(|| read_cmdline(self.pid).unwrap_or_default())
    }
    pub fn package(&self) -> Option<&str> {
        self.pkg
            .get_or_init(|| {
                let h = self.open(PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
                package_name(h.0)
            })
            .as_deref()
    }
    /// Newest OS the image declares support for in its manifest.
    pub fn os_context(&self) -> &'static str {
        self.ctx.get_or_init(|| if self.path.is_empty() || self.pid <= 4 { "" } else { os_context(&self.path) })
    }
    pub fn detail(&self) -> &Detail {
        self.det.get_or_init(|| Detail::read(self))
    }
}

/// Expensive per-process facts for the Details page; read once, on demand.
#[derive(Default, Clone)]
pub struct Detail {
    pub user: String,
    pub domain: String,
    pub elevated: Option<bool>,
    pub virt: Option<Virt>,
    pub arch: &'static str,
    pub bits: &'static str,
    pub dep: Option<bool>,
    pub shadow: &'static str,
    pub xfg: &'static str,
    pub dpi: &'static str,
    pub isolation: &'static str,
    /// Windows stops with it.
    pub vital: bool,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Virt {
    Disabled,
    Enabled,
    NotAllowed,
}

fn token_info<T: Copy>(t: HANDLE, c: TOKEN_INFORMATION_CLASS) -> Option<T> {
    unsafe {
        let mut v = std::mem::zeroed::<T>();
        let mut l = 0;
        GetTokenInformation(t, c, Some(&mut v as *mut _ as _), size_of::<T>() as u32, &mut l).ok().map(|_| v)
    }
}
pub fn sid_name(sid: PSID) -> Option<(String, String)> {
    let (mut n, mut d) = ([0u16; 256], [0u16; 256]);
    let (mut nl, mut dl, mut u) = (256, 256, SID_NAME_USE::default());
    unsafe { LookupAccountSidW(None, sid, Some(PWSTR(n.as_mut_ptr())), &mut nl, Some(PWSTR(d.as_mut_ptr())), &mut dl, &mut u).ok()? };
    Some((from_wide(&n), from_wide(&d)))
}
pub fn package_name(h: HANDLE) -> Option<String> {
    use windows::Win32::Storage::Packaging::Appx::GetPackageFullName;
    let mut b = [0u16; 256];
    let mut l = 256;
    unsafe { (GetPackageFullName(h, &mut l, Some(PWSTR(b.as_mut_ptr()))) == ERROR_SUCCESS).then(|| from_wide(&b)) }
}
pub fn read_cmdline(pid: u32) -> Option<String> {
    unsafe {
        let h = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut b = vec![0u64; 9000];
        let mut l = 0;
        if NtQueryInformationProcess(h.0, 60, b.as_mut_ptr() as _, 72000, &mut l) < 0 {
            return None;
        }
        Some((*(b.as_ptr() as *const UniStr)).get())
    }
}

impl Detail {
    fn read(p: &Static) -> Detail {
        let mut d = Detail { arch: "", bits: "", shadow: "", xfg: ""  , dpi: "", isolation: "", ..Default::default() };
        let Ok(h) = p.open(PROCESS_QUERY_LIMITED_INFORMATION) else { return d };
        d.vital = proc_info::<u32>(h.0, 29).unwrap_or(0) != 0;
        unsafe {
            let mut t = HANDLE::default();
            if OpenProcessToken(h.0, TOKEN_QUERY, &mut t).is_ok() {
                let t = Handle(t);
                let mut b = [0u64; 32];
                let mut l = 0;
                if GetTokenInformation(t.0, TokenUser, Some(b.as_mut_ptr() as _), 256, &mut l).is_ok() {
                    let u = &*(b.as_ptr() as *const TOKEN_USER);
                    if let Some((n, dm)) = sid_name(u.User.Sid) {
                        d.user = n;
                        d.domain = dm;
                    }
                }
                d.elevated = token_info::<u32>(t.0, TokenElevation).map(|v| v != 0);
                let allowed = token_info::<u32>(t.0, TokenVirtualizationAllowed).unwrap_or(0) != 0;
                let on = token_info::<u32>(t.0, TokenVirtualizationEnabled).unwrap_or(0) != 0;
                d.virt = Some(if !allowed { Virt::NotAllowed } else if on { Virt::Enabled } else { Virt::Disabled });
                if token_info::<u32>(t.0, TokenIsAppContainer).unwrap_or(0) != 0 {
                    d.isolation = "AppContainer";
                }
            }
            use windows::Win32::System::SystemInformation::*;
            let (mut pm, mut nm) = (IMAGE_FILE_MACHINE::default(), IMAGE_FILE_MACHINE::default());
            if IsWow64Process2(h.0, &mut pm, Some(&mut nm)).is_ok() {
                let m = if pm == IMAGE_FILE_MACHINE_UNKNOWN { nm } else { pm };
                (d.arch, d.bits) = match m {
                    IMAGE_FILE_MACHINE_I386 => ("x86", "32 bit"),
                    IMAGE_FILE_MACHINE_ARMNT => ("ARM", "32 bit"),
                    IMAGE_FILE_MACHINE_ARM64 => ("ARM64", "64 bit"),
                    _ => ("x64", "64 bit"),
                };
            }
            if d.bits == "64 bit" {
                d.dep = Some(true);
            } else {
                let mut f = [0u32; 2];
                if GetProcessMitigationPolicy(h.0, ProcessDEPPolicy, &mut f as *mut _ as _, size_of_val(&f)).is_ok() {
                    d.dep = Some(f[0] & 1 != 0);
                }
            }
            let mut s = 0u32;
            d.shadow = "Disabled";
            if GetProcessMitigationPolicy(h.0, ProcessUserShadowStackPolicy, &mut s as *mut _ as _, 4).is_ok() {
                d.shadow = match (s & 1 != 0, s & 2 != 0, s & 16 != 0) {
                    (true, false, false) => "Compatible modules only",
                    (true, false, true) => "All modules",
                    (_, true, false) => "Compatible modules only (audit mode)",
                    (_, true, true) => "All modules (audit mode)",
                    _ => "Disabled",
                };
            }
            let mut c = 0u32;
            d.xfg = "Disabled";
            if GetProcessMitigationPolicy(h.0, ProcessControlFlowGuardPolicy, &mut c as *mut _ as _, 4).is_ok() {
                d.xfg = if c & 16 != 0 { "Enabled (audit mode)" } else if c & 8 != 0 { "Enabled" } else { "Disabled" };
            }
            use windows::Win32::UI::HiDpi::*;
            let cx = GetDpiAwarenessContextForProcess(h.0);
            d.dpi = if cx.0.is_null() {
                "Unavailable"
            } else if AreDpiAwarenessContextsEqual(cx, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).as_bool() {
                "Per-Monitor (v2)"
            } else if AreDpiAwarenessContextsEqual(cx, DPI_AWARENESS_CONTEXT_UNAWARE_GDISCALED).as_bool() {
                "Unaware (GDI Scaled)"
            } else {
                match GetAwarenessFromDpiAwarenessContext(cx) {
                    DPI_AWARENESS_UNAWARE => "Unaware",
                    DPI_AWARENESS_SYSTEM_AWARE => "System",
                    DPI_AWARENESS_PER_MONITOR_AWARE => "Per-Monitor",
                    _ => "Unavailable",
                }
            };
        }
        if p.package().is_some() {
            d.isolation = if d.isolation.is_empty() { "" } else { "UWP" };
        }
        d
    }
    pub fn full_user(&self) -> String {
        if self.domain.is_empty() { self.user.clone() } else { format!("{}\\{}", self.domain, self.user) }
    }
}

/// One process, one sample.
#[derive(Clone)]
pub struct Proc {
    pub st: Arc<Static>,
    pub pid: u32,
    pub ppid: u32,
    pub session: u32,
    pub cpu: f32,
    pub cpu_time: i64,
    pub cycles: u64,
    pub mem: u64,
    pub ws: u64,
    pub peak_ws: u64,
    pub ws_delta: i64,
    pub commit: u64,
    pub paged: u64,
    pub nonpaged: u64,
    pub faults: u32,
    pub fault_delta: u32,
    pub base_prio: i32,
    pub handles: u32,
    pub threads: u32,
    pub io: [i64; 6],
    /// bytes per second
    pub disk: f64,
    /// bits per second
    pub net: f64,
    pub gpu: f32,
    pub gpu_engine: Option<(u8, u8)>,
    pub gpu_ded: u64,
    pub gpu_sys: u64,
    pub suspended: bool,
    pub hung: bool,
    pub eco: bool,
    pub throttled: Option<bool>,
    pub job: u32,
    /// What a browser says this process of its own is for.
    pub unit: Option<Arc<super::work::Unit>>,
}
impl Proc {
    pub fn pseudo(&self) -> bool {
        self.pid >= PID_TRANSIENT || self.pid == 0
    }
}

struct Entry {
    st: Arc<Static>,
    h: Option<Handle>,
    cpu: i64,
    cycles: u64,
    disk: u64,
    net: u64,
    ws: u64,
    faults: u32,
    seen: u32,
    throttled: Option<bool>,
}

fn open_process(pid: u32, a: PROCESS_ACCESS_RIGHTS) -> windows::core::Result<Handle> {
    unsafe { OpenProcess(a, false, pid).map(Handle) }
}
struct Sent(Handle);
// SAFETY: a kernel handle belongs to the process, not to a thread.
unsafe impl Send for Sent {}

pub struct Sampler {
    buf: SysBuf,
    entries: HashMap<u32, Entry>,
    devs: Vec<(String, String)>,
    tick: u32,
    last: std::time::Instant,
    pub full: bool,
    special: [Arc<Static>; 2],
    ncpu: f64,
}

pub fn mk_static(pid: u32, create: i64, image: String, path: String) -> Arc<Static> {
    Arc::new(Static { pid, create, host: super::work::host(&image), image, path, file: OnceLock::new(), pack: OnceLock::new(), logo: OnceLock::new(), label: OnceLock::new(), tile: OnceLock::new(), app: OnceLock::new(), was: OnceLock::new(), icon: OnceLock::new(), det: OnceLock::new(), cmd: OnceLock::new(), pkg: OnceLock::new(), ctx: OnceLock::new() })
}

/// `\Device\HarddiskVolumeN` -> drive letter map.
pub fn dos_devices() -> Vec<(String, String)> {
    use windows::Win32::Storage::FileSystem::*;
    let mut v = Vec::new();
    let m = unsafe { GetLogicalDrives() };
    for i in 0..26 {
        if m >> i & 1 == 1 {
            let d = format!("{}:", (b'A' + i as u8) as char);
            let mut b = [0u16; 512];
            let w = wide(&d);
            if unsafe { QueryDosDeviceW(windows::core::PCWSTR(w.as_ptr()), Some(&mut b)) } > 0 {
                v.push((from_wide(&b), d));
            }
        }
    }
    v
}

impl Sampler {
    pub fn new() -> Self {
        let sp = |pid, name: &str| {
            let s = mk_static(pid, 0, name.into(), String::new());
            let _ = s.file.set(Arc::new(FileInfo { desc: name.into(), company: String::new() }));
            s
        };
        let ncpu = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1) as f64;
        Sampler {
            buf: SysBuf::new(),
            entries: HashMap::new(),
            devs: dos_devices(),
            tick: 0,
            last: std::time::Instant::now(),
            full: false,
            special: [sp(PID_INTERRUPTS, "System interrupts"), sp(PID_TRANSIENT, "Transient processes")],
            ncpu,
        }
    }
    fn dos_path(&mut self, p: String) -> String {
        for _ in 0..2 {
            for (d, l) in &self.devs {
                if p.len() > d.len() && p.as_bytes()[d.len()] == b'\\' && p.starts_with(d.as_str()) {
                    return format!("{}{}", l, &p[d.len()..]);
                }
            }
            if !p.starts_with("\\Device\\HarddiskVolume") {
                break;
            }
            self.devs = dos_devices();
        }
        p
    }

    /// `busy`/`intr`: fraction (0..1) of total CPU that was non-idle / DPC+ISR.
    /// `keep` the big buffer for the next call.
    pub fn sample(&mut self, busy: f64, intr: f64, keep: bool) -> Vec<Proc> {
        self.tick = self.tick.wrapping_add(1);
        let now = std::time::Instant::now();
        let dt = (now - self.last).as_secs_f64().max(0.001);
        self.last = now;
        let first = self.tick == 1;
        let cap = dt * 1e7 * self.ncpu;
        let (base, full) = match self.buf.query(148) {
            Ok(p) => (p, true),
            Err(_) => match self.buf.query(5) {
                Ok(p) => (p, false),
                Err(_) => return Vec::new(),
            },
        };
        self.full = full;
        // At launch hundreds of processes are new at once.
        let mut opened: HashMap<u32, (Option<String>, Option<Handle>)> = HashMap::new();
        if first {
            crate::mark("    list from the kernel");
            let (mut pids, mut p) = (Vec::new(), base);
            loop {
                let i = unsafe { &(p as *const ProcInfo).read_unaligned() };
                if i.pid as u32 > 4 {
                    pids.push(i.pid as u32);
                }
                if i.next == 0 {
                    break;
                }
                p = unsafe { p.add(i.next as usize) };
            }
            let got = crate::engine::spread(&pids, |&pid| (image_path(pid), open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok().map(Sent)));
            opened.extend(pids.into_iter().zip(got.into_iter().map(|(p, h)| (p, h.map(|h| h.0)))));
            crate::mark("    processes opened");
        }
        let mut out = Vec::with_capacity(self.entries.len() + 32);
        let mut p = base;
        let mut sum = 0.0;
        loop {
            // SAFETY: the kernel fills a chain of ProcInfo records linked by `next`.
            // The full class packs them, so they need not be aligned.
            let i = unsafe { &(p as *const ProcInfo).read_unaligned() };
            let pid = i.pid as u32;
            let stale = self.entries.get(&pid).is_some_and(|e| e.st.create != i.create);
            if stale {
                self.entries.remove(&pid);
            }
            let fresh = !self.entries.contains_key(&pid);
            if fresh {
                let mut image = unsafe { i.name.get() };
                // The full class gives the whole path.
                if let Some(n) = image.rfind('\\') {
                    image.drain(..=n);
                }
                let mut path = String::new();
                let early = opened.remove(&pid);
                match pid {
                    0 => image = "System Idle Process".into(),
                    4 => path = expand("%SystemRoot%\\System32\\ntoskrnl.exe"),
                    _ => {
                        if let Some(n) = early.as_ref().map_or_else(|| image_path(pid), |e| e.0.clone()) {
                            path = self.dos_path(n);
                        }
                    }
                }
                let st = mk_static(pid, i.create, image, path);
                if pid == 0 {
                    let _ = st.file.set(Arc::new(FileInfo::default()));
                }
                let h = match early {
                    Some(e) => e.1,
                    None if pid > 4 => st.open(PROCESS_QUERY_LIMITED_INFORMATION).ok(),
                    None => None,
                };
                self.entries.insert(pid, Entry { st, h, cpu: 0, cycles: 0, disk: 0, net: 0, ws: 0, faults: 0, seen: 0, throttled: None });
            }
            let e = self.entries.get_mut(&pid).unwrap();
            e.seen = self.tick;
            let th = size_of::<ProcInfo>();
            let tsz = if full { EXT_THREAD } else { size_of::<ThreadInfo>() };
            let (mut waiting, n) = (i.threads > 0, i.threads as usize);
            for k in 0..n {
                let t = unsafe { &(p.add(th + k * tsz) as *const ThreadInfo).read_unaligned() };
                if t.state != 5 || t.reason != 5 {
                    waiting = false;
                    break;
                }
            }
            let disk = if full {
                let d = unsafe { (p.add(th + n * tsz) as *const [u64; 2]).read_unaligned() };
                d[0] + d[1]
            } else {
                (i.io[3] + i.io[4]) as u64
            };
            let (mut net, mut throttled) = (e.net, e.throttled);
            // What has not run since has no traffic either; others may throttle it, though.
            let ran = fresh || i.cycles != e.cycles;
            if let Some(h) = e.h.as_ref().filter(|_| ran || (pid / 4 + self.tick) % 4 == 0) {
                if let Some(v) = proc_info::<EnergyValues>(h.0, 76) {
                    net = v.net_bytes + v.mbb_bytes;
                }
                #[repr(C)]
                #[derive(Clone, Copy)]
                struct Pt(u32, u32, u32);
                let mut pt = Pt(1, 1, 0);
                let mut l = 0;
                if unsafe { NtQueryInformationProcess(h.0, 77, &mut pt as *mut _ as _, 12, &mut l) } >= 0 {
                    throttled = Some(pt.1 & 1 != 0 && pt.2 & 1 != 0);
                }
            }
            let cpu = i.user + i.kernel;
            // A process seen for the first time after start-up gets its whole life
            // attributed to this interval, matching how short-lived work shows up.
            let d = |new: u64, old: u64| if first { 0 } else if fresh { new } else { new.saturating_sub(old) };
            let dcpu = d(cpu as u64, e.cpu as u64) as f64;
            let pct = (dcpu / cap * 100.0).min(100.0);
            if pid != 0 {
                sum += pct;
            }
            let ws = i.ws as u64;
            out.push(Proc {
                pid,
                ppid: i.ppid as u32,
                session: i.session,
                cpu: pct as f32,
                cpu_time: cpu,
                cycles: d(i.cycles, e.cycles),
                mem: i.ws_private.max(0) as u64,
                ws,
                peak_ws: i.peak_ws as u64,
                ws_delta: if fresh { 0 } else { ws as i64 - e.ws as i64 },
                commit: i.pagefile as u64,
                paged: i.paged as u64,
                nonpaged: i.nonpaged as u64,
                faults: i.faults,
                fault_delta: if fresh { 0 } else { i.faults.wrapping_sub(e.faults) },
                base_prio: i.base_prio,
                handles: i.handles,
                threads: i.threads,
                io: i.io,
                disk: if fresh { 0.0 } else { d(disk, e.disk) as f64 / dt },
                net: if fresh { 0.0 } else { d(net, e.net) as f64 * 8.0 / dt },
                gpu: 0.0,
                gpu_engine: None,
                gpu_ded: 0,
                gpu_sys: 0,
                suspended: waiting,
                hung: false,
                eco: throttled == Some(true) && i.base_prio <= 4,
                throttled,
                job: if full && (i.next as usize) >= th + n * tsz + 356 { unsafe { (p.add(th + n * tsz + 352) as *const u32).read_unaligned() } } else { 0 },
                unit: None,
                st: e.st.clone(),
            });
            (e.cpu, e.cycles, e.disk, e.net, e.ws, e.faults, e.throttled) = (cpu, i.cycles, disk, net, ws, i.faults, throttled);
            if i.next == 0 {
                break;
            }
            p = unsafe { p.add(i.next as usize) };
        }
        if !keep {
            self.buf = SysBuf::new();
        }
        let t = self.tick;
        self.entries.retain(|_, e| e.seen == t);
        let mk = |st: &Arc<Static>, cpu: f64| Proc {
            pid: st.pid, ppid: 0, session: 0, cpu: cpu as f32, cpu_time: 0, cycles: 0, mem: 0, ws: 0, peak_ws: 0, ws_delta: 0, commit: 0, paged: 0, nonpaged: 0,
            faults: 0, fault_delta: 0, base_prio: 0, handles: 0, threads: 0, io: [0; 6], disk: 0.0, net: 0.0, gpu: 0.0, gpu_engine: None, gpu_ded: 0, gpu_sys: 0,
            suspended: false, hung: false, eco: false, throttled: None, job: 0, unit: None, st: st.clone(),
        };
        out.push(mk(&self.special[0], intr * 100.0));
        let transient = (busy - intr) * 100.0 - sum;
        if !first && transient >= 0.1 {
            out.push(mk(&self.special[1], transient));
        }
        out
    }
}

fn os_context(path: &str) -> &'static str {
    use windows::core::PCWSTR;
    use windows::Win32::System::LibraryLoader::*;
    let w = wide(path);
    unsafe {
        let Ok(m) = LoadLibraryExW(PCWSTR(w.as_ptr()), None, LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE) else { return "" };
        let r = FindResourceW(Some(m), PCWSTR(1 as _), PCWSTR(24 as _));
        let mut v = "Windows Vista";
        if !r.is_invalid() {
            if let Ok(g) = LoadResource(Some(m), r) {
                let b = std::slice::from_raw_parts(LockResource(g) as *const u8, SizeofResource(Some(m), r) as usize);
                let t = String::from_utf8_lossy(b).to_ascii_lowercase();
                for (id, n) in [("8e0f7a12", "Windows 10"), ("1f676c76", "Windows 8.1"), ("4a2f28e3", "Windows 8"), ("35138b9a", "Windows 7")] {
                    if t.contains(id) {
                        v = n;
                        break;
                    }
                }
            }
        }
        let _ = FreeLibrary(m);
        v
    }
}

/// Description + company from the version resource.
pub fn file_info(path: &str) -> FileInfo {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::*;
    let mut fi = FileInfo::default();
    let w = wide(path);
    unsafe {
        let n = GetFileVersionInfoSizeW(PCWSTR(w.as_ptr()), None);
        if n == 0 {
            return fi;
        }
        let mut b = vec![0u64; n as usize / 8 + 1];
        if GetFileVersionInfoW(PCWSTR(w.as_ptr()), None, n, b.as_mut_ptr() as _).is_err() {
            return fi;
        }
        let q = |s: &str| -> Option<(*const u16, u32)> {
            let s = wide(s);
            let (mut p, mut l) = (std::ptr::null_mut(), 0u32);
            (VerQueryValueW(b.as_ptr() as _, PCWSTR(s.as_ptr()), &mut p, &mut l).as_bool() && l > 0).then_some((p as *const u16, l))
        };
        let mut langs: Vec<(u16, u16)> = Vec::new();
        if let Some((p, l)) = q("\\VarFileInfo\\Translation") {
            for i in 0..(l / 4) as usize {
                langs.push((*p.add(i * 2), *p.add(i * 2 + 1)));
            }
        }
        langs.extend([(0x409, 1200), (0x409, 1252), (0x409, 0)]);
        let get = |k: &str| {
            langs.iter().find_map(|(a, c)| {
                let (p, l) = q(&format!("\\StringFileInfo\\{a:04x}{c:04x}\\{k}"))?;
                let s = from_wide(std::slice::from_raw_parts(p, l as usize)).trim().to_string();
                (!s.is_empty()).then_some(s)
            })
        };
        fi.desc = get("FileDescription").unwrap_or_default();
        fi.company = get("CompanyName").unwrap_or_default();
    }
    fi
}
