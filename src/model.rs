//! Turns raw samples into the rows Task Manager shows.
use crate::engine::{AppWin, Snap};
use crate::list::*;
use crate::settings::Settings;
use crate::sys::perf::Perf;
use crate::sys::procs::*;
use crate::sys::util::*;
use crate::theme::Theme;
use std::collections::{HashMap, HashSet};

// ---- columns ----------------------------------------------------------------
pub mod c {
    pub const NAME: u16 = 1;
    pub const TYPE: u16 = 2;
    pub const STATUS: u16 = 3;
    pub const PUBLISHER: u16 = 4;
    pub const PID: u16 = 5;
    pub const PROC: u16 = 6;
    pub const CMD: u16 = 7;
    pub const CPU: u16 = 8;
    pub const MEM: u16 = 9;
    pub const DISK: u16 = 10;
    pub const NET: u16 = 11;
    pub const GPU: u16 = 12;
    pub const ENGINE: u16 = 13;
    pub const POWER: u16 = 14;
    pub const TREND: u16 = 15;
    pub const ID: u16 = 20;
    pub const SESSION: u16 = 21;
    pub const CLIENT: u16 = 22;
}
pub static PROC_COLS: &[ColDef] = &[
    col(c::NAME, "Name", 235, false, true, "Name"),
    col(c::TYPE, "Type", 120, false, false, "Type"),
    col(c::STATUS, "Status", 120, false, true, "Status"),
    col(c::PUBLISHER, "Publisher", 130, false, false, "Publisher"),
    col(c::PID, "PID", 60, true, false, "Process ID"),
    col(c::PROC, "Process name", 120, false, false, "Process name"),
    col(c::CMD, "Command line", 220, false, false, "Full command line specified to create the process"),
    col(c::CPU, "CPU", 73, true, true, "Total processor utilization across all cores"),
    col(c::MEM, "Memory", 73, true, true, "Physical memory in use by active processes"),
    col(c::DISK, "Disk", 73, true, true, "Total utilization across all physical drives"),
    col(c::NET, "Network", 73, true, true, "Network utilization on the current primary network"),
    col(c::GPU, "GPU", 73, true, true, "Highest utilization across all GPU engines"),
    col(c::ENGINE, "GPU engine", 130, false, false, "Most utilized GPU engine"),
    col(c::POWER, "Power usage", 90, false, false, "CPU, Disk, and GPU impact on power consumption"),
    col(c::TREND, "Power usage trend", 110, false, false, "CPU, Disk, and GPU impact on power consumption over time"),
];
pub static USER_COLS: &[ColDef] = &[
    col(c::NAME, "User", 235, false, true, "User"),
    col(c::ID, "ID", 50, true, false, "ID"),
    col(c::SESSION, "Session", 90, false, false, "Session"),
    col(c::CLIENT, "Client name", 110, false, false, "Client name"),
    col(c::STATUS, "Status", 120, false, true, "Status"),
    col(c::CPU, "CPU", 73, true, true, "Total processor utilization across all cores"),
    col(c::MEM, "Memory", 73, true, true, "Physical memory in use by active processes"),
    col(c::DISK, "Disk", 73, true, true, "Total utilization across all physical drives"),
    col(c::NET, "Network", 73, true, true, "Network utilization on the current primary network"),
    col(c::GPU, "GPU", 73, true, true, "Highest utilization across all GPU engines"),
    col(c::ENGINE, "GPU engine", 130, false, false, "Most utilized GPU engine"),
];
pub static STARTUP_COLS: &[ColDef] = &[
    col(1, "Name", 300, false, true, "Name"),
    col(2, "Publisher", 200, false, true, "Publisher"),
    col(3, "Status", 90, false, true, "Status"),
    col(4, "Startup impact", 110, false, true, "Degree of impact from CPU and disk activity, measured during startup and updated with each restart"),
    col(5, "Startup type", 100, false, false, "Startup type"),
    col(6, "Disk I/O at startup", 120, true, false, "Disk activity, measured during startup and updated with each restart"),
    col(7, "CPU at startup", 100, true, false, "CPU activity, measured during startup and updated with each restart"),
    col(8, "Running now", 90, false, false, "Running now"),
    col(9, "Disabled time", 130, false, false, "Disabled time"),
    col(10, "Command line", 300, false, false, "Command line"),
];
pub static HISTORY_COLS: &[ColDef] = &[
    col(1, "Name", 300, false, true, "Name"),
    col(2, "CPU time", 90, true, true, "Amount of time spent by the CPU executing instructions"),
    col(3, "Network", 90, true, true, "Amount of network activity, including downloads and uploads"),
    col(4, "Metered network", 110, true, true, "Network activity over a metered network connection"),
    col(5, "Notifications", 100, true, true, "Total network usage for notifications"),
    col(6, "Non-metered network", 130, true, false, "Amount of network activity over a non-metered connection"),
    col(7, "Downloads", 90, true, false, "Download activity by the application"),
    col(8, "Uploads", 90, true, false, "Upload activity by the application"),
];
pub static SERVICE_COLS: &[ColDef] = &[
    col(1, "Name", 170, false, true, "Service name"),
    col(2, "PID", 60, true, true, "Service process ID"),
    col(3, "Description", 330, false, true, "Description of the service"),
    col(4, "Status", 90, false, true, "Service status"),
    col(5, "Group", 200, false, true, "Service group"),
];
pub static DETAIL_COLS: &[ColDef] = &[
    col(1, "Name", 180, false, true, "Name"),
    col(2, "Package name", 180, false, false, "Package name"),
    col(3, "PID", 60, true, true, "Process ID"),
    col(4, "Status", 90, false, true, "Process execution status"),
    col(5, "User name", 110, false, true, "User name"),
    col(6, "Session ID", 70, true, false, "Session ID"),
    col(7, "Job object ID", 90, true, false, "Job object in which the process is running"),
    col(8, "CPU", 50, true, true, "Total processor utilization across all cores"),
    col(9, "CPU time", 80, true, false, "Total processor time, in seconds, used by a process since it started"),
    col(10, "Cycle", 60, true, false, "Current percent of CPU cycle time consumption by the process"),
    col(11, "Working set (memory)", 130, true, false, "Amount of physical memory currently in use by the process"),
    col(12, "Peak working set (memory)", 150, true, false, "Maximum amount of physical memory used by the process"),
    col(13, "Working set delta (memory)", 150, true, false, "Change in working set usage by the process"),
    col(14, "Memory (active private working set)", 190, true, true, "Amount of physical memory in use by the process that can't be used by other processes (excludes suspended UWP processes)"),
    col(15, "Memory (private working set)", 160, true, false, "Amount of physical memory in use by the process that cannot be used by other processes"),
    col(16, "Memory (shared working set)", 160, true, false, "Amount of physical memory in use by the process that can be shared with other processes"),
    col(17, "Commit size", 90, true, false, "Amount of virtual memory reserved by the operating system for the process"),
    col(18, "Paged pool", 80, true, false, "Amount of pageable kernel memory allocated by the kernel or drivers on behalf of the process"),
    col(19, "NP pool", 70, true, false, "Amount of non-pageable kernel memory allocated by the kernel or drivers on behalf of the process"),
    col(20, "Page faults", 90, true, false, "Number of page faults generated by the process since it was started"),
    col(21, "PF Delta", 70, true, false, "Change in the number of page faults in the process since the last update"),
    col(22, "Base priority", 90, false, false, "Ranking that determines the order in which threads of a process are scheduled"),
    col(23, "Handles", 65, true, false, "Current number of handles open by the process"),
    col(24, "Threads", 60, true, false, "Number of active threads"),
    col(25, "User objects", 85, true, false, "Number of window manager objects (windows, menus, cursors, keyboard layouts, monitors, etc.) used by the process"),
    col(26, "GDI objects", 80, true, false, "Number of GDI objects used by the process"),
    col(27, "I/O reads", 80, true, false, "Number of read I/O operations generated by the process since it was started"),
    col(28, "I/O writes", 80, true, false, "Number of write I/O operations generated by the process since it was started"),
    col(29, "I/O other", 80, true, false, "Number of non-read/non-write I/O operations (for instance, control functions) generated by the process since it was started"),
    col(30, "I/O read bytes", 110, true, false, "Total number of bytes read by the process in I/O operations"),
    col(31, "I/O write bytes", 110, true, false, "Total number of bytes written by the process in I/O operations"),
    col(32, "I/O other bytes", 110, true, false, "Total number of bytes read by the process in I/O operations other than read/write (for instance, control functions)"),
    col(33, "Image path name", 260, false, false, "Path of the executable file"),
    col(34, "Command line", 300, false, false, "Full command line specified to create the process"),
    col(35, "Operating system context", 150, false, false, "Operating system context in which the process is running"),
    col(36, "Platform", 70, false, false, "Platform (32 bit or 64 bit) on which the process is running"),
    col(37, "Architecture", 80, false, true, "Architecture on which the process is running"),
    col(38, "Elevated", 65, false, false, "Specifies whether the process is running elevated or not"),
    col(39, "UAC virtualization", 110, false, false, "Specifies whether User Account Control (UAC) virtualization is enabled, disabled, or not allowed in the process"),
    col(40, "Description", 200, false, true, "Description"),
    col(41, "Data execution prevention", 150, false, false, "Specifies whether Data Execution Prevention (a security feature) enabled or disabled for the process"),
    col(42, "Enterprise context", 120, false, false, "Enterprise context"),
    col(43, "Power throttling", 100, false, false, "Power throttling"),
    col(44, "GPU", 50, true, false, "Highest utilization across all GPU engines"),
    col(45, "GPU engine", 120, false, false, "Most utilized GPU engine"),
    col(46, "Dedicated GPU memory", 140, true, false, "Total amount of GPU dedicated graphics memory in use (across all GPUs) by the process"),
    col(47, "Shared GPU memory", 130, true, false, "Total amount of system memory in use (across all GPUs) by the process"),
    col(48, "Hardware-enforced Stack Protection", 210, false, false, "Specifies the status of Hardware-enforced Stack Protection (a security feature using shadow stacks) for the process"),
    col(49, "Extended Control Flow Guard", 180, false, false, "Specifies the status of Extended Control Flow Guard (XFG, a security feature) for the process"),
    col(50, "DPI Awareness", 130, false, false, "DPI awareness of the process"),
    col(51, "Isolation", 100, false, false, "Isolation technology protecting apps and improving the security of your PC"),
];

// ---- grouping ---------------------------------------------------------------

#[derive(Clone, Default)]
pub struct Sum {
    pub cpu: f32,
    pub mem: u64,
    pub disk: f64,
    pub net: f64,
    pub gpu: f32,
    pub engine: Option<(u8, u8)>,
}
impl Sum {
    fn add(&mut self, p: &Proc) {
        self.cpu += p.cpu;
        self.mem += p.mem;
        self.disk += p.disk;
        self.net += p.net;
        if p.gpu > self.gpu {
            self.gpu = p.gpu;
            self.engine = p.gpu_engine;
        }
    }
    pub fn of(p: &Proc) -> Sum {
        let mut s = Sum::default();
        s.add(p);
        s
    }
    pub fn power(&self) -> usize {
        let v = self.cpu + self.gpu * 0.6 + (self.disk / 20e6) as f32;
        [0.5, 3.0, 8.0, 20.0].iter().filter(|t| v > **t).count()
    }
}
pub const LEVELS: [&str; 5] = ["Very low", "Low", "Moderate", "High", "Very high"];

pub struct Group {
    pub key: u64,
    pub title: String,
    /// 0 app, 1 background, 2 Windows
    pub kind: u8,
    pub main: usize,
    pub procs: Vec<usize>,
    pub wins: Vec<AppWin>,
    /// (service name, display name)
    pub services: Vec<(String, String)>,
    pub sum: Sum,
    pub trend: f32,
    pub eco: bool,
    pub suspended: bool,
    pub hung: bool,
}
pub const KINDS: [&str; 3] = ["Apps", "Background processes", "Windows processes"];
pub const KIND1: [&str; 3] = ["App", "Background process", "Windows process"];

pub fn key(p: &Proc) -> u64 {
    (p.pid as u64) << 32 | (p.st.create >> 16) as u32 as u64
}

/// Images Windows itself owns: listed under "Windows processes" and never
/// treated as the launcher of an app group.
fn is_windows(p: &Proc) -> bool {
    if p.pid <= 4 || p.pid >= PID_TRANSIENT || p.ppid == 4 {
        return true;
    }
    const L: [&str; 18] = [
        "csrss.exe", "dwm.exe", "explorer.exe", "lsaiso.exe", "lsass.exe", "lsm.exe", "ntoskrnl.exe", "registry", "secure system", "services.exe", "sihost.exe", "smss.exe", "svchost.exe",
        "wininit.exe", "winlogon.exe", "userinit.exe", "logonui.exe", "system",
    ];
    let n = p.st.image.to_ascii_lowercase();
    L.contains(&n.as_str()) && (p.st.path.is_empty() || p.st.path.to_ascii_lowercase().contains("\\windows\\"))
}

fn svc_group_name(g: &str) -> String {
    let l = g.to_ascii_lowercase();
    match l.as_str() {
        "axinstsvgroup" => "ActiveX Installer",
        "bthappgroup" => "Bluetooth Support",
        "dcomlaunch" => "DCOM Server Process Launcher",
        "defragsvc" => "Disk Defragmenter",
        "imgsvc" => "Windows Image Acquisition (WIA)",
        "localservice" => "Local Service",
        "localserviceandnoimpersonation" => "Local Service (No Impersonation)",
        "localservicenetworkrestricted" => "Local Service (Network Restricted)",
        "localservicenonetwork" | "localservicenonetworkfirewall" => "Local Service (No Network)",
        "localservicepeernet" => "Local Service (Peer Networking)",
        "localsystemnetworkrestricted" => "Local System (Network Restricted)",
        "netsvcs" => "Local System",
        "networkservice" => "Network Service",
        "networkserviceandnoimpersonation" => "Network Service (No Impersonation)",
        "networkservicenetworkrestricted" => "Network Service (Network Restricted)",
        "peerdist" => "BranchCache",
        "regsvc" => "Remote Registry",
        "rpcss" => "Remote Procedure Call",
        "sdrsvc" => "Windows Backup",
        "secsvcs" => "Windows Defender",
        "swprv" => "Microsoft Software Shadow Copy Provider",
        "wbiosvcgroup" => "Windows Biometric",
        "wcssvc" => "Windows Color System",
        "wersvcgroup" => "Windows Error Reporting",
        "icservice" => "Virtual Machine Heartbeat",
        "apphost" => "IIS Application Host Helper Service",
        "iissvcs" => "Internet Information Service",
        "print" => "Printer Services",
        "srmsvcs" => "File Server Resource Manager",
        "gpsvcgroup" => "Group Policy",
        "unistacksvcgroup" => "Unistack Service Group",
        "utcsvc" => "UtcSvc",
        _ => return g.to_string(),
    }
    .to_string()
}

/// Role of a Chromium-based child process, read off its command line.
fn chromium_role(p: &Proc) -> Option<String> {
    let i = p.st.image.to_ascii_lowercase();
    if i != "msedge.exe" && i != "msedgewebview2.exe" {
        return None;
    }
    let cmd = p.st.cmdline();
    let arg = |k: &str| cmd.split(k).nth(1).map(|s| s.split([' ', '"']).next().unwrap_or(""));
    Some(match arg("--type=") {
        None => "Browser".into(),
        Some("gpu-process") => "GPU Process".into(),
        Some("crashpad-handler") => "Crashpad".into(),
        Some("renderer") if cmd.contains("--extension-process") => "Extension".into(),
        Some("renderer") => "Renderer".into(),
        Some("utility") => {
            let s = arg("--utility-sub-type=").and_then(|s| s.rsplit('.').next()).unwrap_or("");
            let mut o = String::new();
            for ch in s.chars() {
                if ch.is_uppercase() && !o.is_empty() {
                    o.push(' ');
                }
                o.push(ch);
            }
            if o.is_empty() { "Utility".into() } else { format!("Utility: {o}") }
        }
        Some(_) => "Utility".into(),
    })
}
pub fn proc_title(p: &Proc) -> String {
    chromium_role(p).unwrap_or_else(|| nice(p))
}
/// A lone executable without a description shows its bare file name.
fn nice(p: &Proc) -> String {
    let t = p.st.title();
    if p.pid == 4 {
        return "ntoskrnl".into();
    }
    if p.st.file.get().is_some_and(|f| f.desc.is_empty()) { t.strip_suffix(".exe").unwrap_or(t).to_string() } else { t.to_string() }
}

#[derive(Default)]
pub struct Model {
    pub groups: Vec<Group>,
    pub open: HashSet<u64>,
    trends: HashMap<u64, f32>,
}

impl Model {
    pub fn build(&mut self, s: &Snap) {
        let ps = &s.procs;
        let by: HashMap<u32, usize> = ps.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
        let mut wins: HashMap<usize, Vec<&AppWin>> = HashMap::new();
        for w in &s.wins {
            if let Some(i) = by.get(&w.pid) {
                wins.entry(*i).or_default().push(w);
            }
        }
        let mut svcs: HashMap<u32, Vec<&crate::sys::services::Service>> = HashMap::new();
        for v in s.services.iter().filter(|v| v.pid != 0) {
            svcs.entry(v.pid).or_default().push(v);
        }
        let win: Vec<bool> = ps.iter().map(is_windows).collect();
        let parent: Vec<Option<usize>> = ps.iter().map(|p| by.get(&p.ppid).copied().filter(|&q| p.ppid != 0 && ps[q].st.create <= p.st.create && ps[q].pid != p.pid)).collect();
        // Pass 1: chains of the same image collapse into their topmost process.
        let mut root: Vec<usize> = (0..ps.len()).collect();
        for i in 0..ps.len() {
            let mut r = i;
            let mut guard = 0;
            while let Some(q) = parent[r].filter(|&q| !win[r] && !win[q] && ps[q].st.path == ps[r].st.path && !ps[r].st.path.is_empty() && guard < 64) {
                r = q;
                guard += 1;
            }
            root[i] = r;
        }
        let mut app = vec![false; ps.len()];
        for i in wins.keys() {
            app[root[*i]] = true;
        }
        // Pass 2: windowless helpers join whatever launched them.
        let mut dest: Vec<usize> = (0..ps.len()).collect();
        for i in 0..ps.len() {
            let mut r = i;
            for _ in 0..64 {
                if root[r] != r || app[r] || win[r] {
                    break;
                }
                let Some(q) = parent[r].filter(|&q| !win[q]) else { break };
                r = root[q];
            }
            dest[i] = r;
        }
        let mut idx: HashMap<usize, usize> = HashMap::new();
        let mut out: Vec<Group> = Vec::with_capacity(ps.len());
        for i in 0..ps.len() {
            if ps[i].pid == 0 || ps[i].st.image == "Memory Compression" || ps[i].st.image == "MemCompression" {
                continue;
            }
            let r = dest[root[i]];
            let g = *idx.entry(r).or_insert_with(|| {
                out.push(Group {
                    key: key(&ps[r]), title: String::new(), kind: if app[r] || win[r] && wins.contains_key(&r) { 0 } else if win[r] { 2 } else { 1 }, main: r, procs: Vec::new(), wins: Vec::new(), services: Vec::new(),
                    sum: Sum::default(), trend: 0.0, eco: false, suspended: false, hung: false,
                });
                out.len() - 1
            });
            let g = &mut out[g];
            g.procs.push(i);
            g.sum.add(&ps[i]);
            g.eco |= ps[i].eco;
            g.suspended |= ps[i].suspended && ps[i].pid > 4 && !ps[i].pseudo();
            for w in wins.get(&i).into_iter().flatten() {
                g.hung |= w.hung;
                g.wins.push((*w).clone());
            }
        }
        let mut tr = HashMap::with_capacity(out.len());
        for g in &mut out {
            let m = &ps[g.main];
            g.procs.sort_by_key(|&i| (i != g.main, ps[i].st.create));
            let sv = svcs.get(&m.pid);
            if m.st.image.eq_ignore_ascii_case("svchost.exe") {
                if let Some(v) = sv {
                    g.title = if v.len() == 1 { format!("Service Host: {}", v[0].display) } else { format!("Service Host: {} ({})", svc_group_name(&v[0].group), v.len()) };
                } else {
                    g.title = proc_title(m);
                }
            } else {
                g.title = if g.procs.len() > 1 { format!("{} ({})", m.st.title(), g.procs.len()) } else { nice(m) };
            }
            if let Some(v) = sv {
                g.services = v.iter().map(|v| (v.name.clone(), v.display.clone())).collect();
            }
            let now = g.sum.cpu + g.sum.gpu * 0.6;
            let old = self.trends.get(&g.key).copied().unwrap_or(now);
            g.trend = old * 0.9 + now * 0.1;
            tr.insert(g.key, g.trend);
        }
        self.trends = tr;
        self.groups = out;
    }

    /// Row keys: group/process = key(p); window rows hash the hwnd; services the index.
    pub fn rows(&mut self, s: &Snap, l: &mut List, st: &Settings, filter: &str) {
        let f = filter.trim().to_lowercase();
        let ps = &s.procs;
        let mut order: Vec<usize> = (0..self.groups.len()).filter(|&i| f.is_empty() || self.matches(&self.groups[i], ps, &f)).collect();
        self.sort(&mut order, ps, l.sort, l.desc);
        let grouped = st.group != 0;
        let mut rows = Vec::with_capacity(order.len() + 8);
        for k in 0..if grouped { 3u8 } else { 1 } {
            let mine: Vec<usize> = order.iter().copied().filter(|&i| !grouped || self.groups[i].kind == k).collect();
            if grouped && !mine.is_empty() {
                rows.push(Row { key: u64::MAX - k as u64, kind: Kind::Group, expand: None, idx: k as u32, sub: mine.len() as u32 });
            }
            for i in mine {
                let g = &self.groups[i];
                let can = g.procs.len() > 1 || !g.wins.is_empty() || !g.services.is_empty();
                let open = can && self.open.contains(&g.key);
                rows.push(Row { key: g.key, kind: Kind::Item, expand: can.then_some(open), idx: i as u32, sub: 0 });
                if !open {
                    continue;
                }
                let mut n = 1;
                if g.procs.len() > 1 {
                    let mut o = g.procs.clone();
                    sort_procs(&mut o, ps, l.sort, l.desc);
                    for p in o {
                        rows.push(Row { key: key(&ps[p]) ^ 1 << 63, kind: Kind::Child, expand: None, idx: i as u32, sub: p as u32 | 1 << 30 });
                    }
                }
                for (w, a) in g.wins.iter().enumerate() {
                    rows.push(Row { key: 1 << 62 | a.hwnd as u64, kind: Kind::Child, expand: None, idx: i as u32, sub: w as u32 | 2 << 30 });
                    n += 1;
                }
                if g.procs.len() == 1 {
                    for w in 0..g.services.len() {
                        rows.push(Row { key: g.key ^ (n + w as u64) << 56 ^ 1 << 61, kind: Kind::Child, expand: None, idx: i as u32, sub: w as u32 | 3 << 30 });
                    }
                }
            }
        }
        l.rows = rows;
        l.relayout();
    }
    fn matches(&self, g: &Group, ps: &[Proc], f: &str) -> bool {
        g.title.to_lowercase().contains(f)
            || g.wins.iter().any(|w| w.title.to_lowercase().contains(f))
            || g.procs.iter().any(|&i| {
                let p = &ps[i];
                !p.pseudo() && p.pid.to_string().contains(f) || p.st.title().to_lowercase().contains(f) || p.st.publisher().to_lowercase().contains(f) || p.st.image.to_lowercase().contains(f)
            })
    }
    fn sort(&self, o: &mut [usize], ps: &[Proc], by: u16, desc: bool) {
        let g = &self.groups;
        let name = |i: usize| g[i].title.to_lowercase();
        match by {
            c::CPU | c::MEM | c::DISK | c::NET | c::GPU | c::PID | c::POWER | c::TREND => {
                let v = |i: usize| -> f64 {
                    let s = &g[i].sum;
                    match by {
                        c::CPU => s.cpu as f64,
                        c::MEM => s.mem as f64,
                        c::DISK => s.disk,
                        c::NET => s.net,
                        c::GPU => s.gpu as f64,
                        c::PID => ps[g[i].main].pid as f64,
                        c::TREND => g[i].trend as f64,
                        _ => s.power() as f64 * 1e6 + s.cpu as f64,
                    }
                };
                let mut k: Vec<(f64, String, usize)> = o.iter().map(|&i| (v(i), name(i), i)).collect();
                k.sort_by(|a, b| if desc { b.0.total_cmp(&a.0) } else { a.0.total_cmp(&b.0) }.then_with(|| a.1.cmp(&b.1)));
                o.iter_mut().zip(k).for_each(|(d, s)| *d = s.2);
            }
            _ => {
                let v = |i: usize| -> String {
                    let m = &ps[g[i].main];
                    match by {
                        c::TYPE => KIND1[g[i].kind as usize].into(),
                        c::STATUS => status(&g[i]).0.into(),
                        c::PUBLISHER => m.st.publisher().to_lowercase(),
                        c::PROC => m.st.image.to_lowercase(),
                        c::CMD => m.st.cmdline().to_lowercase(),
                        c::ENGINE => g[i].sum.engine.map(|e| format!("{e:?}")).unwrap_or_default(),
                        _ => String::new(),
                    }
                };
                o.sort_by_cached_key(|&i| (v(i), name(i), ps[g[i].main].pid));
                if desc {
                    o.reverse();
                }
            }
        }
    }
    pub fn cell(&self, r: &Row, id: u16, s: &Snap, st: &Settings, th: &Theme) -> Cell {
        let ps = &s.procs;
        if r.kind == Kind::Group {
            return if id == c::NAME { format!("{} ({})", KINDS[r.idx as usize], r.sub).into() } else { Cell::default() };
        }
        let Some(g) = self.groups.get(r.idx as usize) else { return Cell::default() };
        let sub = (r.sub & 0x3fff_ffff) as usize;
        match r.sub >> 30 {
            2 | 3 => {
                let mut c0: Cell = match id {
                    c::NAME if r.sub >> 30 == 2 => g.wins.get(sub).map(|w| w.title.clone()).unwrap_or_default().into(),
                    c::NAME => g.services.get(sub).map(|w| w.1.clone()).unwrap_or_default().into(),
                    _ => Cell::default(),
                };
                if id == c::NAME {
                    c0.icon = ps.get(g.main).map(row_icon);
                }
                if heat_col(id) {
                    c0.heat = 1;
                }
                c0
            }
            1 => {
                let Some(p) = ps.get(sub) else { return Cell::default() };
                proc_cell(p, id, &Sum::of(p), &proc_title(p), g.kind, s, st, th, (p.eco, p.suspended, false), Sum::of(p).cpu)
            }
            _ => match ps.get(g.main) {
                Some(p) => proc_cell(p, id, &g.sum, &g.title, g.kind, s, st, th, (g.eco, g.suspended, g.hung), g.trend),
                None => Cell::default(),
            },
        }
    }
}

fn status(g: &Group) -> (&'static str, char) {
    if g.hung {
        ("Not responding", ' ')
    } else if g.suspended {
        ("Suspended", '\u{E769}')
    } else if g.eco {
        ("Efficiency mode", '\u{EC0A}')
    } else {
        ("", ' ')
    }
}
fn heat_col(id: u16) -> bool {
    matches!(id, c::CPU | c::MEM | c::DISK | c::NET | c::GPU | c::POWER | c::TREND)
}
fn sort_procs(o: &mut [usize], ps: &[Proc], by: u16, desc: bool) {
    let v = |i: usize| -> f64 {
        let p = &ps[i];
        match by {
            c::MEM => p.mem as f64,
            c::DISK => p.disk,
            c::NET => p.net,
            c::GPU => p.gpu as f64,
            c::PID => p.pid as f64,
            c::CPU => p.cpu as f64,
            _ => 0.0,
        }
    };
    o.sort_by(|&a, &b| if desc { v(b).total_cmp(&v(a)) } else { v(a).total_cmp(&v(b)) }.then(ps[a].pid.cmp(&ps[b].pid)));
}

pub fn pct1(v: f32) -> String {
    let t = (v * 10.0).round() / 10.0;
    if t <= 0.0 { "0%".into() } else { format!("{t:.1}%") }
}
pub fn heat(id: u16, s: &Sum, p: &Perf) -> u8 {
    let hi = match id {
        c::CPU => s.cpu >= 1.05,
        c::MEM => s.mem as f64 >= p.mem.total as f64 / 64.0,
        c::DISK => s.disk >= 12e6,
        c::NET => s.net >= 5e6,
        c::GPU => s.gpu >= 1.05,
        c::POWER | c::TREND => s.power() >= 3,
        _ => return 0,
    };
    1 + hi as u8
}
pub fn sum_cell(id: u16, s: &Sum, p: &Perf, st: &Settings) -> Option<Cell> {
    let t = match id {
        c::CPU => pct1(s.cpu),
        c::MEM if st.mem_pct != 0 => pct1((s.mem as f64 / p.mem.total.max(1) as f64 * 100.0) as f32),
        c::MEM => format!("{} MB", commas1(s.mem as f64 / 1048576.0)),
        c::DISK if st.disk_pct != 0 => {
            let tot: f64 = p.disks.iter().map(|d| d.read + d.write).sum();
            pct1(if tot > 0.0 { (s.disk / tot).min(1.0) as f32 * p.disk_active } else { 0.0 })
        }
        c::DISK => {
            let v = s.disk / 1e6;
            if v < 0.05 { "0 MB/s".into() } else { format!("{} MB/s", commas1(v)) }
        }
        c::NET if st.net_pct != 0 => pct1((s.net / p.nets.iter().map(|n| n.link).max().unwrap_or(1).max(1) as f64 * 100.0) as f32),
        c::NET => {
            let v = s.net / 1e6;
            if v < 0.05 { "0 Mbps".into() } else { format!("{} Mbps", commas1(v)) }
        }
        c::GPU => pct1(s.gpu),
        c::ENGINE => engine_name(s.engine, p),
        c::POWER => LEVELS[s.power()].into(),
        _ => return None,
    };
    Some(Cell { text: t.into(), heat: heat(id, s, p), ..Default::default() })
}
pub fn engine_name(e: Option<(u8, u8)>, p: &Perf) -> String {
    e.and_then(|(g, n)| p.gpus.iter().find(|x| x.index as u8 == g && !x.npu).and_then(|x| x.engines.get(n as usize)).map(|e| format!("GPU {g} - {}", e.name))).unwrap_or_default()
}
#[allow(clippy::too_many_arguments)]
/// Service hosts get Task Manager's gear instead of the exe icon.
fn row_icon(p: &Proc) -> u32 {
    if p.st.image.eq_ignore_ascii_case("svchost.exe") { 1 } else { p.st.icon.get().copied().unwrap_or(0) }
}
fn proc_cell(p: &Proc, id: u16, sum: &Sum, title: &str, kind: u8, s: &Snap, st: &Settings, th: &Theme, f: (bool, bool, bool), trend: f32) -> Cell {
    if let Some(mut c0) = sum_cell(id, sum, &s.perf, st) {
        if !s.rates && id != c::MEM {
            c0.text = "".into();
            c0.heat = c0.heat.min(1);
        }
        return c0;
    }
    match id {
        c::NAME => Cell { text: title.to_string().into(), icon: Some(row_icon(p)), ..Default::default() },
        c::TYPE => KIND1[kind as usize].into(),
        c::STATUS => {
            let (eco, susp, hung) = f;
            if hung {
                "Not responding".into()
            } else if susp && !p.pseudo() && p.pid > 4 {
                Cell { glyph: Some(('\u{E769}', th.dim)), ..Default::default() }
            } else if eco {
                Cell { glyph: Some(('\u{EC0A}', th.leaf)), ..Default::default() }
            } else {
                Cell::default()
            }
        }
        c::PUBLISHER => p.st.publisher().to_string().into(),
        c::PID if !p.pseudo() => p.pid.to_string().into(),
        c::PROC if !p.pseudo() => p.st.image.clone().into(),
        c::CMD if !p.pseudo() => p.st.cmdline().to_string().into(),
        c::TREND => {
            let t = Sum { cpu: trend, ..Default::default() };
            Cell { text: LEVELS[t.power()].into(), heat: heat(c::POWER, &t, &s.perf), ..Default::default() }
        }
        _ => Cell::default(),
    }
}

// ---- Details -----------------------------------------------------------------

fn kb(v: u64) -> String {
    format!("{} K", commas(v / 1024))
}
fn prio(p: &Proc) -> &'static str {
    match p.base_prio {
        0 => "N/A",
        1..=4 => "Low",
        5..=6 => "Below normal",
        7..=8 => "Normal",
        9..=11 => "Above normal",
        12..=15 => "High",
        _ => "Realtime",
    }
}
pub enum V {
    N(f64),
    S(String),
}
pub fn detail_cell(p: &Proc, id: u16, s: &Snap, st: &Settings) -> Cell {
    let d = p.st.det.get();
    let real = !p.pseudo();
    let yn = |b: Option<bool>, y: &'static str, n: &'static str| b.map_or("", |b| if b { y } else { n });
    if p.pid >= PID_TRANSIENT && !matches!(id, 1 | 8 | 40) {
        return Cell { text: if id == 3 { "-".into() } else { "".into() }, ..Default::default() };
    }
    let t: String = match id {
        1 => return Cell { text: p.st.image.clone().into(), icon: Some(p.st.icon.get().copied().unwrap_or(0)), ..Default::default() },
        2 => p.st.package().unwrap_or("").into(),
        3 => p.pid.to_string(),
        4 => (if p.hung { "Not responding" } else if p.suspended && p.pid > 4 { "Suspended" } else { "Running" }).into(),
        5 => match (d, p.pid) {
            (_, 0 | 4) => "SYSTEM".into(),
            (Some(d), _) if d.user.is_empty() => if p.session == 0 { "SYSTEM".into() } else { String::new() },
            (Some(d), _) => if st.full_name != 0 { d.full_user() } else { d.user.clone() },
            _ => String::new(),
        },
        6 => p.session.to_string(),
        7 => if p.job != 0 { p.job.to_string() } else { "N/A".into() },
        8 => format!("{:02}", if s.rates { (p.cpu + 0.5) as u32 } else { 0 }.min(99)),
        9 => {
            let t = p.cpu_time / 10_000_000;
            format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
        }
        10 => {
            let tot: u64 = s.procs.iter().map(|p| p.cycles).sum();
            format!("{:02}", (p.cycles as f64 / tot.max(1) as f64 * 100.0 + 0.5) as u32)
        }
        11 => kb(p.ws),
        12 => kb(p.peak_ws),
        13 => if p.ws_delta < 0 { format!("-{}", kb(-p.ws_delta as u64)) } else { kb(p.ws_delta as u64) },
        14 => kb(if p.suspended && p.st.package().is_some() { 0 } else { p.mem }),
        15 => kb(p.mem),
        16 => kb(p.ws.saturating_sub(p.mem)),
        17 => kb(p.commit),
        18 => kb(p.paged),
        19 => kb(p.nonpaged),
        20 => commas(p.faults as u64),
        21 => commas(p.fault_delta as u64),
        22 => prio(p).into(),
        23 => commas(p.handles as u64),
        24 => commas(p.threads as u64),
        25 | 26 => crate::sys::actions::user_handles(p.pid).map(|h| commas(if id == 25 { h.0 } else { h.1 } as u64)).unwrap_or_else(|| "0".into()),
        27..=32 => commas(p.io[id as usize - 27].max(0) as u64),
        33 if real => p.st.path.clone(),
        34 if real => p.st.cmdline().into(),
        35 => p.st.os_context().into(),
        36 => d.map_or("", |d| d.bits).into(),
        37 => d.map_or("", |d| d.arch).into(),
        38 => yn(d.and_then(|d| d.elevated), "Yes", "No").into(),
        39 => match d.and_then(|d| d.virt) {
            Some(Virt::NotAllowed) => "Not allowed",
            Some(Virt::Enabled) => "Enabled",
            Some(Virt::Disabled) => "Disabled",
            None => "",
        }
        .into(),
        40 => match p.pid {
            0 => "Percentage of time the processor is idle".into(),
            4 => "NT Kernel & System".into(),
            PID_INTERRUPTS => "Deferred procedure calls and interrupt service routines".into(),
            PID_TRANSIENT => "CPU usage attributed to short-lived processes".into(),
            _ => p.st.title().into(),
        },
        41 => yn(d.and_then(|d| d.dep), "Enabled", "Disabled").into(),
        42 => "N/A".into(),
        43 => yn(p.throttled, "Enabled", "Disabled").into(),
        44 => format!("{:02}", (p.gpu + 0.5) as u32),
        45 => engine_name(p.gpu_engine, &s.perf),
        46 => kb(p.gpu_ded),
        47 => kb(p.gpu_sys),
        48 => d.map_or("", |d| d.shadow).into(),
        49 => d.map_or("", |d| d.xfg).into(),
        50 => d.map_or("", |d| d.dpi).into(),
        51 => d.map_or("", |d| d.isolation).into(),
        _ => String::new(),
    };
    t.into()
}
fn detail_key(p: &Proc, id: u16, s: &Snap, st: &Settings) -> V {
    V::N(match id {
        3 => p.pid as f64,
        6 => p.session as f64,
        7 => p.job as f64,
        8 => p.cpu as f64,
        9 => p.cpu_time as f64,
        10 => p.cycles as f64,
        11 => p.ws as f64,
        12 => p.peak_ws as f64,
        13 => p.ws_delta as f64,
        14 | 15 => p.mem as f64,
        16 => p.ws.saturating_sub(p.mem) as f64,
        17 => p.commit as f64,
        18 => p.paged as f64,
        19 => p.nonpaged as f64,
        20 => p.faults as f64,
        21 => p.fault_delta as f64,
        22 => p.base_prio as f64,
        23 => p.handles as f64,
        24 => p.threads as f64,
        25 | 26 => crate::sys::actions::user_handles(p.pid).map_or(0, |h| if id == 25 { h.0 } else { h.1 }) as f64,
        27..=32 => p.io[id as usize - 27] as f64,
        44 => p.gpu as f64,
        46 => p.gpu_ded as f64,
        47 => p.gpu_sys as f64,
        _ => return V::S(detail_cell(p, id, s, st).text.to_lowercase()),
    })
}
pub fn detail_rows(s: &Snap, l: &mut List, st: &Settings, filter: &str) {
    let f = filter.trim().to_lowercase();
    let mut v: Vec<(V, String, usize)> = s
        .procs
        .iter()
        .enumerate()
        .filter(|(_, p)| f.is_empty() || !p.pseudo() && p.pid.to_string().contains(&f) || p.st.image.to_lowercase().contains(&f) || p.st.title().to_lowercase().contains(&f) || p.st.publisher().to_lowercase().contains(&f))
        .map(|(i, p)| (detail_key(p, l.sort, s, st), p.st.image.to_lowercase(), i))
        .collect();
    v.sort_by(|a, b| {
        let o = match (&a.0, &b.0) {
            (V::N(x), V::N(y)) => x.total_cmp(y),
            (V::S(x), V::S(y)) => x.cmp(y),
            _ => std::cmp::Ordering::Equal,
        };
        if l.desc { o.reverse() } else { o }.then_with(|| a.1.cmp(&b.1)).then_with(|| s.procs[a.2].pid.cmp(&s.procs[b.2].pid))
    });
    l.rows = v.into_iter().map(|x| Row { key: key(&s.procs[x.2]), kind: Kind::Item, expand: None, idx: x.2 as u32, sub: 0 }).collect();
    l.relayout();
}

// ---- Services ----------------------------------------------------------------

pub fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}
pub fn service_rows(s: &Snap, l: &mut List, filter: &str) {
    let f = filter.trim().to_lowercase();
    let mut v: Vec<usize> = (0..s.services.len())
        .filter(|&i| {
            let x = &s.services[i];
            f.is_empty() || x.name.to_lowercase().contains(&f) || x.display.to_lowercase().contains(&f) || x.group.to_lowercase().contains(&f) || x.pid != 0 && x.pid.to_string().contains(&f)
        })
        .collect();
    let by = l.sort;
    v.sort_by_cached_key(|&i| {
        let x = &s.services[i];
        let k = match by { 3 => x.display.to_lowercase(), 4 => x.status().into(), 5 => x.group.to_lowercase(), _ => String::new() };
        (if by == 2 { x.pid } else { 0 }, k, x.name.to_lowercase())
    });
    if l.desc {
        v.reverse();
    }
    l.rows = v.into_iter().map(|i| Row { key: hash(&s.services[i].name), kind: Kind::Item, expand: None, idx: i as u32, sub: 0 }).collect();
    l.relayout();
}
pub fn service_cell(s: &Snap, r: &Row, id: u16, icon: Option<u32>) -> Cell {
    let Some(x) = s.services.get(r.idx as usize) else { return Cell::default() };
    match id {
        1 => Cell { text: x.name.clone().into(), icon, ..Default::default() },
        2 if x.pid != 0 => x.pid.to_string().into(),
        3 => x.display.clone().into(),
        4 => x.status().into(),
        5 => x.group.to_string().into(),
        _ => Cell::default(),
    }
}

// ---- Users -------------------------------------------------------------------

pub fn user_rows(s: &Snap, l: &mut List, open: &HashSet<u64>, filter: &str, m: &Model) {
    let f = filter.trim().to_lowercase();
    let mut rows = Vec::new();
    let mut o: Vec<usize> = (0..s.sessions.len()).filter(|&i| f.is_empty() || s.sessions[i].user.to_lowercase().contains(&f)).collect();
    let sums: Vec<Sum> = s.sessions.iter().map(|x| user_sum(s, x.id)).collect();
    let v = |i: usize| match l.sort { c::CPU => sums[i].cpu as f64, c::MEM => sums[i].mem as f64, c::DISK => sums[i].disk, c::NET => sums[i].net, c::GPU => sums[i].gpu as f64, c::ID => s.sessions[i].id as f64, _ => 0.0 };
    o.sort_by(|&a, &b| v(a).total_cmp(&v(b)).then_with(|| s.sessions[a].user.to_lowercase().cmp(&s.sessions[b].user.to_lowercase())));
    if l.desc {
        o.reverse();
    }
    for i in o {
        let k = 1 << 60 | s.sessions[i].id as u64;
        let op = open.contains(&k);
        rows.push(Row { key: k, kind: Kind::Item, expand: Some(op), idx: i as u32, sub: 0 });
        if op {
            let mut g: Vec<usize> = (0..m.groups.len()).filter(|&g| s.procs.get(m.groups[g].main).is_some_and(|p| p.session == s.sessions[i].id && !p.pseudo())).collect();
            m.sort(&mut g, &s.procs, l.sort, l.desc);
            rows.extend(g.into_iter().map(|g| Row { key: m.groups[g].key, kind: Kind::Child, expand: None, idx: i as u32, sub: g as u32 | 1 << 30 }));
        }
    }
    l.rows = rows;
    l.relayout();
}
pub fn user_sum(s: &Snap, id: u32) -> Sum {
    let mut u = Sum::default();
    s.procs.iter().filter(|p| p.session == id && !p.pseudo()).for_each(|p| u.add(p));
    u
}
pub fn user_cell(s: &Snap, m: &Model, r: &Row, id: u16, st: &Settings, th: &Theme, icon: Option<u32>) -> Cell {
    let Some(u) = s.sessions.get(r.idx as usize) else { return Cell::default() };
    if r.sub >> 30 == 1 {
        return m.cell(&Row { idx: r.sub & 0x3fff_ffff, sub: 0, ..*r }, id, s, st, th);
    }
    if let Some(c0) = sum_cell(id, &user_sum(s, u.id), &s.perf, st) {
        return c0;
    }
    match id {
        c::NAME => {
            let n = m.groups.iter().filter(|g| s.procs.get(g.main).is_some_and(|p| p.session == u.id && !p.pseudo())).count();
            Cell { text: format!("{} ({n})", u.title(st.full_name != 0)).into(), icon, ..Default::default() }
        }
        c::ID => u.id.to_string().into(),
        c::SESSION => u.name.clone().into(),
        c::CLIENT => u.client.clone().into(),
        c::STATUS => if u.active { "" } else { "Disconnected" }.into(),
        _ => Cell::default(),
    }
}
/// Header totals for the resource columns.
pub fn totals(id: u16, p: &Perf, rates: bool) -> (String, u8) {
    let v = match id {
        c::CPU => p.cpu.util,
        c::MEM => p.mem.in_use as f32 / p.mem.total.max(1) as f32 * 100.0,
        c::DISK => p.disk_active,
        c::NET => p.net_util,
        c::GPU => p.gpu_util,
        _ => return (String::new(), 0),
    };
    if !rates && id != c::MEM {
        return (String::new(), 0);
    }
    (format!("{:.0}%", v), if v >= 90.0 { 2 } else { 0 })
}
