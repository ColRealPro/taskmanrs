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
    pub const ISOLATION: u16 = 16;
    pub const ID: u16 = 20;
    pub const SESSION: u16 = 21;
    pub const CLIENT: u16 = 22;
}
pub static PROC_COLS: &[ColDef] = &[
    col(c::NAME, "Name", 234, false, true, "Name").min(30).kids(),
    col(c::TYPE, "Type", 150, false, false, "Type"),
    col(c::STATUS, "Status", 120, false, true, "Status").desc(),
    col(c::PUBLISHER, "Publisher", 150, false, false, "Publisher"),
    col(c::PID, "PID", 50, true, false, "Process ID"),
    col(c::PROC, "Process name", 200, false, false, "Process name"),
    col(c::CMD, "Command line", 260, false, false, "Full command line specified to create the process"),
    col(c::CPU, "CPU", 73, true, true, "Total processor utilization across all cores").min(73).desc(),
    col(c::MEM, "Memory", 73, true, true, "Physical memory in use by active processes").min(73).desc(),
    col(c::DISK, "Disk", 73, true, true, "Total utilization across all physical drives").min(73).desc(),
    col(c::NET, "Network", 73, true, true, "Network utilization on the current primary network").min(73).desc(),
    col(c::GPU, "GPU", 73, true, true, "Highest utilization across all GPU engines").min(73).desc(),
    col(c::ENGINE, "GPU engine", 200, false, false, "Most utilized GPU engine"),
    col(c::POWER, "Power usage", 100, false, false, "CPU, Disk, and GPU impact on power consumption").desc(),
    col(c::TREND, "Power usage trend", 100, false, false, "CPU, Disk, and GPU impact on power consumption over time").desc(),
    col(c::ISOLATION, "Isolation", 120, false, false, "Isolation technology protecting apps and improving the security of your PC"),
];
pub static USER_COLS: &[ColDef] = &[
    col(c::NAME, "User", 215, false, true, "User").kids(),
    col(c::ID, "ID", 45, true, false, "ID").desc(),
    col(c::SESSION, "Session", 100, false, false, "Session"),
    col(c::CLIENT, "Client name", 100, false, false, "Client name"),
    col(c::STATUS, "Status", 120, false, true, "Status").desc(),
    col(c::CPU, "CPU", 73, true, true, "Total processor utilization across all cores").min(73).desc().kids(),
    col(c::MEM, "Memory", 73, true, true, "Physical memory in use by active processes").min(73).desc().kids(),
    col(c::DISK, "Disk", 73, true, true, "Total utilization across all physical drives").min(73).desc().kids(),
    col(c::NET, "Network", 73, true, true, "Network utilization on the current primary network").min(73).desc().kids(),
    col(c::GPU, "GPU", 73, true, true, "Highest utilization across all GPU engines").min(73).desc().kids(),
    col(c::ENGINE, "GPU engine", 100, false, false, "Most utilized GPU engine").kids(),
];
pub static STARTUP_COLS: &[ColDef] = &[
    col(1, "Name", 215, false, true, "Name").kids(),
    col(2, "Publisher", 150, false, true, "Publisher").kids(),
    col(3, "Status", 100, false, true, "Status").desc(),
    col(4, "Startup impact", 100, false, true, "Degree of impact from CPU and disk activity, measured during startup and updated with each restart").desc().kids(),
    col(5, "Startup type", 100, false, false, "Startup type"),
    col(6, "Disk I/O at startup", 50, true, false, "Disk activity, measured during startup and updated with each restart").desc().kids(),
    col(7, "CPU at startup", 50, true, false, "CPU activity, measured during startup and updated with each restart").desc().kids(),
    col(8, "Running now", 70, false, false, "Running now").kids(),
    col(9, "Disabled time", 100, false, false, "Disabled time"),
    col(10, "Command line", 260, false, false, "Command line").kids(),
];
pub static HISTORY_COLS: &[ColDef] = &[
    col(1, "Name", 198, false, true, "Name").kids(),
    col(2, "CPU time", 107, true, true, "Amount of time spent by the CPU executing instructions").desc(),
    col(3, "Network", 107, true, true, "Amount of network activity, including downloads and uploads").desc(),
    col(4, "Metered network", 107, true, false, "Network activity over a metered network connection").desc(),
    col(5, "Notifications", 107, true, true, "Total network usage for notifications").desc(),
    col(6, "Non-metered network", 160, true, false, "Amount of network activity over a non-metered connection").desc(),
    col(7, "Downloads", 125, true, false, "Download activity by the application").desc(),
    col(8, "Uploads", 125, true, false, "Upload activity by the application").desc(),
];
pub static SERVICE_COLS: &[ColDef] = &[
    col(1, "Name", 180, false, true, "Service name"),
    col(2, "PID", 50, true, true, "Service process ID"),
    col(3, "Description", 397, false, true, "Description of the service"),
    col(4, "Status", 100, false, true, "Service status"),
    col(5, "Group", 100, false, true, "Service group"),
];
/// A width of 0 means "whatever is left over".
pub static DETAIL_COLS: &[ColDef] = &[
    col(1, "Name", 145, false, true, "Name"),
    col(2, "Package name", 180, false, false, "Package name"),
    col(3, "PID", 50, true, true, "Process ID"),
    col(4, "Status", 100, false, true, "Process execution status"),
    col(5, "User name", 80, false, true, "User name"),
    col(6, "Session ID", 100, true, false, "Session ID"),
    col(7, "Job object ID", 100, true, false, "Job object in which the process is running").desc(),
    col(8, "CPU", 40, true, true, "Total processor utilization across all cores").desc(),
    col(52, "CPU utility", 100, true, false, "Total processor utility across all cores").desc(),
    col(9, "CPU time", 100, true, false, "Total processor time, in seconds, used by a process since it started").desc(),
    col(10, "Cycle", 60, true, false, "Current percent of CPU cycle time consumption by the process").desc(),
    col(11, "Working set (memory)", 80, true, false, "Amount of physical memory currently in use by the process").desc(),
    col(12, "Peak working set (memory)", 100, true, false, "Maximum amount of physical memory used by the process").desc(),
    col(13, "Working set delta (memory)", 50, true, false, "Change in working set usage by the process").desc(),
    col(14, "Memory (active private working set)", 80, true, true, "Amount of physical memory in use by the process that can't be used by other processes (excludes suspended UWP processes)").desc(),
    col(15, "Memory (private working set)", 80, true, false, "Amount of physical memory in use by the process that cannot be used by other processes").desc(),
    col(16, "Memory (shared working set)", 100, true, false, "Amount of physical memory in use by the process that can be shared with other processes").desc(),
    col(17, "Commit size", 100, true, false, "Amount of virtual memory reserved by the operating system for the process").desc(),
    col(18, "Paged pool", 100, true, false, "Amount of pageable kernel memory allocated by the kernel or drivers on behalf of the process").desc(),
    col(19, "NP pool", 100, true, false, "Amount of non-pageable kernel memory allocated by the kernel or drivers on behalf of the process").desc(),
    col(20, "Page faults", 100, true, false, "Number of page faults generated by the process since it was started").desc(),
    col(21, "PF Delta", 40, true, false, "Change in the number of page faults in the process since the last update").desc(),
    col(22, "Base priority", 100, false, false, "Ranking that determines the order in which threads of a process are scheduled").desc(),
    col(23, "Handles", 35, true, false, "Current number of handles open by the process").desc(),
    col(24, "Threads", 35, true, false, "Number of active threads").desc(),
    col(25, "User objects", 35, true, false, "Number of window manager objects (windows, menus, cursors, keyboard layouts, monitors, etc.) used by the process").desc(),
    col(26, "GDI objects", 35, true, false, "Number of GDI objects used by the process").desc(),
    col(27, "I/O reads", 100, true, false, "Number of read I/O operations generated by the process since it was started").desc(),
    col(28, "I/O writes", 100, true, false, "Number of write I/O operations generated by the process since it was started").desc(),
    col(29, "I/O other", 100, true, false, "Number of non-read/non-write I/O operations (for instance, control functions) generated by the process since it was started").desc(),
    col(30, "I/O read bytes", 50, true, false, "Total number of bytes read by the process in I/O operations").desc(),
    col(31, "I/O write bytes", 50, true, false, "Total number of bytes written by the process in I/O operations").desc(),
    col(32, "I/O other bytes", 50, true, false, "Total number of bytes read by the process in I/O operations other than read/write (for instance, control functions)"),
    col(33, "Image path name", 100, false, false, "Path of the executable file"),
    col(34, "Command line", 100, false, false, "Full command line specified to create the process"),
    col(35, "Operating system context", 100, false, false, "Operating system context in which the process is running"),
    col(36, "Platform", 60, false, false, "Platform (32 bit or 64 bit) on which the process is running"),
    col(37, "Architecture", 60, false, true, "Architecture on which the process is running"),
    col(38, "Elevated", 100, false, false, "Specifies whether the process is running elevated or not"),
    col(39, "UAC virtualization", 100, false, false, "Specifies whether User Account Control (UAC) virtualization is enabled, disabled, or not allowed in the process"),
    col(40, "Description", 0, false, true, "Description"),
    col(41, "Data execution prevention", 50, false, false, "Specifies whether Data Execution Prevention (a security feature) enabled or disabled for the process"),
    col(42, "Enterprise context", 120, false, false, "Enterprise context").desc(),
    col(50, "DPI Awareness", 100, false, false, "DPI awareness of the process").desc(),
    col(43, "Power throttling", 50, false, false, "Power throttling").desc(),
    col(44, "GPU", 40, true, false, "Highest utilization across all GPU engines"),
    col(45, "GPU engine", 145, false, false, "Most utilized GPU engine"),
    col(46, "Dedicated GPU memory", 80, true, false, "Total amount of GPU dedicated graphics memory in use (across all GPUs) by the process"),
    col(47, "Shared GPU memory", 80, true, false, "Total amount of system memory in use (across all GPUs) by the process"),
    col(48, "Hardware-enforced Stack Protection", 100, false, false, "Specifies the status of Hardware-enforced Stack Protection (a security feature using shadow stacks) for the process"),
    col(49, "Extended Control Flow Guard", 100, false, false, "Specifies the status of Extended Control Flow Guard (XFG, a security feature) for the process"),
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
    /// This row's share of a machine-wide percentage, which is how Task Manager
    /// turns memory, disk and network amounts into something it can shade.
    pub fn pct(&self, id: u16, p: &Perf) -> f64 {
        let share = |v: f64, all: f64, pct: f32| if all > 0.0 { (v / all).min(1.0) * pct as f64 } else { 0.0 };
        match id {
            c::CPU => self.cpu as f64,
            c::MEM => share(self.mem as f64, p.all.0, p.mem.used as f32 / p.mem.total.max(1) as f32 * 100.0),
            c::DISK => share(self.disk, p.all.1, p.disk_active),
            c::NET => share(self.net, p.all.2, p.net_util),
            c::GPU => self.gpu as f64,
            _ => 0.0,
        }
    }
    /// Power usage score, 0 to 100. The processor counts per core.
    pub fn power(&self, p: &Perf) -> f64 {
        (p.cpu.logical as f64 * self.cpu as f64 + 0.1 * self.pct(c::DISK, p) + 0.1 * self.gpu as f64).clamp(0.0, 100.0)
    }
    fn drain(&self, p: &Perf) -> f64 {
        (self.cpu as f64 + 0.1 * self.pct(c::DISK, p) + 0.1 * self.gpu as f64).clamp(0.0, 100.0)
    }
}
/// Index into `LEVELS` for a power score.
pub fn level(v: f64) -> usize {
    [10.0, 30.0, 60.0, 90.0].iter().filter(|t| v >= **t).count()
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
    pub trend: f64,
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
    let t = p.st.app_title();
    if p.pid == 4 {
        return "ntoskrnl".into();
    }
    if p.st.file.get().is_some_and(|f| f.desc.is_empty()) { t.strip_suffix(".exe").unwrap_or(t).to_string() } else { t.to_string() }
}

#[derive(Default)]
pub struct Model {
    pub groups: Vec<Group>,
    pub open: HashSet<u64>,
    trends: HashMap<u64, f64>,
}

impl Model {
    pub fn build(&mut self, s: &Snap) {
        let ps = &s.procs;
        let by: HashMap<u32, usize> = ps.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
        let mut wins: HashMap<usize, Vec<&AppWin>> = HashMap::new();
        for w in s.wins.iter() {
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
                // Explorer goes by its app name only while a folder is open.
                let shell = g.wins.is_empty() && m.st.image.eq_ignore_ascii_case("explorer.exe");
                g.title = match g.procs.len() {
                    1 if shell => m.st.title().to_string(),
                    1 => nice(m),
                    n => format!("{} ({n})", if shell { m.st.title() } else { m.st.app_title() }),
                };
            }
            if let Some(v) = sv {
                g.services = v.iter().map(|v| (v.name.clone(), v.display.clone())).collect();
            }
            let now = g.sum.drain(&s.perf);
            let old = self.trends.get(&g.key).copied().unwrap_or(now);
            g.trend = old * 0.9 + now * 0.1;
            tr.insert(g.key, g.trend);
        }
        self.trends = tr;
        self.groups = out;
    }

    /// Row keys: group/process = key(p); window rows hash the hwnd; services the index.
    pub fn rows(&mut self, s: &Snap, l: &mut List, grouped: bool, filter: &str) {
        let f = filter.trim().to_lowercase();
        let ps = &s.procs;
        // Until something else decides, rows stand in group order.
        let mut order: Vec<usize> = (0..self.groups.len()).collect();
        order.sort_by_key(|&i| self.groups[i].kind);
        l.arrange(&mut order, |i| self.groups[i].key, |i| self.sort_key(i, s, l.sort));
        if grouped {
            order.sort_by_key(|&i| self.groups[i].kind);
        }
        let mut seen: Vec<u64> = order.iter().map(|&i| self.groups[i].key).collect();
        order.retain(|&i| f.is_empty() || self.matches(&self.groups[i], ps, &f));
        let kids = l.def(l.sort).kids;
        let mut rows = Vec::with_capacity(order.len() + 8);
        let mut last = u8::MAX;
        for &i in &order {
            let g = &self.groups[i];
            if grouped && g.kind != last {
                last = g.kind;
                let n = order.iter().filter(|&&i| self.groups[i].kind == last).count();
                rows.push(Row { key: u64::MAX - last as u64, kind: Kind::Group, expand: None, idx: last as u32, sub: n as u32 });
            }
            let can = g.procs.len() > 1 || !g.wins.is_empty() || !g.services.is_empty();
            let open = can && self.open.contains(&g.key);
            rows.push(Row { key: g.key, kind: Kind::Item, expand: can.then_some(open), idx: i as u32, sub: 0 });
            if !open {
                continue;
            }
            let mut n = 1;
            if g.procs.len() > 1 {
                let mut o = g.procs.clone();
                let k = |p: usize| key(&ps[p]) ^ 1 << 63;
                l.arrange(&mut o, k, |p| if kids { V::S(sort_key(&proc_title(&ps[p]))) } else { V::N(0.0) });
                for p in o {
                    seen.push(k(p));
                    rows.push(Row { key: k(p), kind: Kind::Child, expand: None, idx: i as u32, sub: p as u32 | 1 << 30 });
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
        l.set_rows(rows, seen);
    }
    fn matches(&self, g: &Group, ps: &[Proc], f: &str) -> bool {
        g.title.to_lowercase().contains(f)
            || g.wins.iter().any(|w| w.title.to_lowercase().contains(f))
            || g.procs.iter().any(|&i| {
                let p = &ps[i];
                !p.pseudo() && p.pid.to_string().contains(f) || p.st.title().to_lowercase().contains(f) || p.st.publisher().to_lowercase().contains(f) || p.st.image.to_lowercase().contains(f)
            })
    }
    fn sort_key(&self, i: usize, s: &Snap, by: u16) -> V {
        let g = &self.groups[i];
        let m = &s.procs[g.main];
        V::N(match by {
            c::CPU => g.sum.cpu as f64,
            c::MEM => g.sum.mem as f64,
            c::DISK => g.sum.disk,
            c::NET => g.sum.net,
            c::GPU => g.sum.gpu as f64,
            c::PID => if m.pseudo() { -1.0 } else { m.pid as f64 },
            c::POWER => g.sum.power(&s.perf),
            c::TREND => g.trend,
            _ => {
                let t = match by {
                    c::TYPE => KIND1[g.kind as usize],
                    c::STATUS => status(g).0,
                    c::PUBLISHER => m.st.publisher(),
                    c::PROC => &m.st.image,
                    c::CMD => m.st.cmdline(),
                    c::ENGINE => &engine_name(g.sum.engine, &s.perf),
                    c::ISOLATION => m.st.det.get().map_or("", |d| d.isolation),
                    _ => &g.title,
                };
                return V::S(sort_key(t));
            }
        })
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
                proc_cell(p, id, &Sum::of(p), &proc_title(p), g.kind, s, st, th, (p.eco, p.suspended, false), Sum::of(p).drain(&s.perf))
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
/// "0.1" is the smallest amount shown; only a true zero reads as zero.
fn one(v: f64) -> String {
    if v > 0.0 { commas1(v.max(0.1)) } else { "0".into() }
}
pub fn pct1(v: f64) -> String {
    format!("{}%", one(v))
}
/// Shade 1 to 5 from a percentage; memory keeps the lightest one up to 2%.
pub fn heat(id: u16, v: f64) -> u8 {
    let first = if id == c::MEM { 2.0 } else { 1.0 };
    1 + [first, 40.0, 60.0, 80.0].iter().filter(|t| v > **t).count() as u8
}
pub fn sum_cell(id: u16, s: &Sum, p: &Perf, st: &Settings) -> Option<Cell> {
    const M: f64 = 1048576.0;
    let v = s.pct(id, p);
    let t = match id {
        c::CPU | c::GPU => pct1(v),
        c::MEM if st.mem_pct != 0 => pct1(v),
        c::MEM => format!("{} MB", one(s.mem as f64 / M)),
        c::DISK if st.disk_pct != 0 => pct1(v),
        c::DISK => format!("{} MB/s", one(s.disk / M)),
        c::NET if st.net_pct != 0 => pct1(v),
        c::NET => format!("{} Mbps", one(s.net / M)),
        c::ENGINE => return Some(engine_name(s.engine, p).into()),
        c::POWER => return Some(power_cell(s.power(p))),
        _ => return None,
    };
    Some(Cell { text: t.into(), heat: heat(id, v), ..Default::default() })
}
fn power_cell(v: f64) -> Cell {
    Cell { text: LEVELS[level(v)].into(), heat: 1 + level(v) as u8, ..Default::default() }
}
pub fn engine_name(e: Option<(u8, u8)>, p: &Perf) -> String {
    e.and_then(|(g, n)| p.gpus.iter().find(|x| x.index as u8 == g && !x.npu).and_then(|x| x.engines.get(n as usize)).map(|e| format!("GPU {g} - {}", e.name))).unwrap_or_default()
}
#[allow(clippy::too_many_arguments)]
/// Service hosts get Task Manager's gear instead of the exe icon.
fn row_icon(p: &Proc) -> u32 {
    if p.st.image.eq_ignore_ascii_case("svchost.exe") { 1 } else { p.st.icon.get().copied().unwrap_or(0) }
}
fn proc_cell(p: &Proc, id: u16, sum: &Sum, title: &str, kind: u8, s: &Snap, st: &Settings, th: &Theme, f: (bool, bool, bool), trend: f64) -> Cell {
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
        c::TREND => power_cell(trend),
        c::ISOLATION => p.st.det.get().map_or("", |d| d.isolation).into(),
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
        52 => format!("{:02}", (utility(p, &s.perf) + 0.5) as u32),
        _ => String::new(),
    };
    t.into()
}
/// Processor time weighted by how fast the processor is actually running.
fn utility(p: &Proc, f: &Perf) -> f32 {
    if f.cpu.base_ghz > 0.0 && f.cpu.ghz > 0.0 { p.cpu * f.cpu.ghz / f.cpu.base_ghz } else { p.cpu }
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
        14 if p.suspended && p.st.package().is_some() => 0.0,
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
        52 => utility(p, &s.perf) as f64,
        _ => return V::S(sort_key(&detail_cell(p, id, s, st).text)),
    })
}
pub fn detail_rows(s: &Snap, l: &mut List, st: &Settings, filter: &str) {
    let f = filter.trim().to_lowercase();
    let mut v: Vec<usize> = (0..s.procs.len()).collect();
    l.arrange(&mut v, |i| key(&s.procs[i]), |i| detail_key(&s.procs[i], l.sort, s, st));
    let seen = v.iter().map(|&i| key(&s.procs[i])).collect();
    v.retain(|&i| {
        let p = &s.procs[i];
        f.is_empty() || !p.pseudo() && p.pid.to_string().contains(&f) || p.st.image.to_lowercase().contains(&f) || p.st.title().to_lowercase().contains(&f) || p.st.publisher().to_lowercase().contains(&f)
    });
    l.set_rows(v.into_iter().map(|i| Row { key: key(&s.procs[i]), kind: Kind::Item, expand: None, idx: i as u32, sub: 0 }).collect(), seen);
}

// ---- Services ----------------------------------------------------------------

pub fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}
pub fn service_rows(s: &Snap, l: &mut List, filter: &str) {
    let f = filter.trim().to_lowercase();
    let mut v: Vec<usize> = (0..s.services.len()).collect();
    l.arrange(&mut v, |i| hash(&s.services[i].name), |i| {
        let x = &s.services[i];
        match l.sort {
            2 => V::N(x.pid as f64),
            3 => V::S(sort_key(&x.display)),
            4 => V::S(sort_key(x.status())),
            5 => V::S(sort_key(&x.group)),
            _ => V::S(sort_key(&x.name)),
        }
    });
    let seen = v.iter().map(|&i| hash(&s.services[i].name)).collect();
    v.retain(|&i| {
        let x = &s.services[i];
        f.is_empty() || x.name.to_lowercase().contains(&f) || x.display.to_lowercase().contains(&f) || x.group.to_lowercase().contains(&f) || x.pid != 0 && x.pid.to_string().contains(&f)
    });
    l.set_rows(v.into_iter().map(|i| Row { key: hash(&s.services[i].name), kind: Kind::Item, expand: None, idx: i as u32, sub: 0 }).collect(), seen);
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
    let k = |i: usize| 1 << 60 | s.sessions[i].id as u64;
    let mut o: Vec<usize> = (0..s.sessions.len()).collect();
    l.arrange(&mut o, k, |i| {
        let (x, u) = (&s.sessions[i], user_sum(s, s.sessions[i].id));
        match l.sort {
            c::CPU => V::N(u.cpu as f64),
            c::MEM => V::N(u.mem as f64),
            c::DISK => V::N(u.disk),
            c::NET => V::N(u.net),
            c::GPU => V::N(u.gpu as f64),
            c::ID => V::N(x.id as f64),
            c::SESSION => V::S(sort_key(&x.name)),
            c::CLIENT => V::S(sort_key(&x.client)),
            c::STATUS => V::S(sort_key(if x.active { "" } else { "Disconnected" })),
            c::ENGINE => V::S(sort_key(&engine_name(u.engine, &s.perf))),
            _ => V::S(sort_key(&x.user)),
        }
    });
    let mut seen: Vec<u64> = o.iter().map(|&i| k(i)).collect();
    o.retain(|&i| f.is_empty() || s.sessions[i].user.to_lowercase().contains(&f));
    let kids = l.def(l.sort).kids;
    let mut rows = Vec::new();
    for i in o {
        let op = open.contains(&k(i));
        rows.push(Row { key: k(i), kind: Kind::Item, expand: Some(op), idx: i as u32, sub: 0 });
        if op {
            let mut g: Vec<usize> = (0..m.groups.len()).filter(|&g| s.procs.get(m.groups[g].main).is_some_and(|p| p.session == s.sessions[i].id && !p.pseudo())).collect();
            l.arrange(&mut g, |g| m.groups[g].key, |g| if kids { m.sort_key(g, s, l.sort) } else { V::N(0.0) });
            for g in g {
                seen.push(m.groups[g].key);
                rows.push(Row { key: m.groups[g].key, kind: Kind::Child, expand: None, idx: i as u32, sub: g as u32 | 1 << 30 });
            }
        }
    }
    l.set_rows(rows, seen);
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
/// Header totals for the resource columns, and whether the column is the one
/// being fought over: the first of these to pass 95%.
pub fn totals(id: u16, p: &Perf, rates: bool) -> (String, bool) {
    let pct = |id: u16| match id {
        c::CPU => p.cpu.util,
        c::MEM => p.mem.used as f32 / p.mem.total.max(1) as f32 * 100.0,
        c::DISK => p.disk_active,
        c::NET => p.net_util,
        _ => p.gpu_util,
    };
    if !matches!(id, c::CPU | c::MEM | c::DISK | c::NET | c::GPU) || !rates && id != c::MEM {
        return (String::new(), false);
    }
    let busy = [c::CPU, c::MEM, c::DISK, c::NET].into_iter().find(|&c| (rates || c == c::MEM) && pct(c) > 95.0);
    (format!("{:.0}%", pct(id)), busy == Some(id))
}
/// Processes Task Manager will not put into Efficiency mode.
pub fn eco_denied(p: &Proc) -> bool {
    const L: [&str; 34] = [
        "searchhost.exe", "explorer.exe", "sihost.exe", "system", "logonui.exe", "svchost.exe", "csrss.exe", "systemsettings.exe", "lsass.exe", "consent.exe", "startmenuexperiencehost.exe", "dwm.exe",
        "ctfmon.exe", "taskmgr.exe", "shellexperiencehost.exe", "fontdrvhost.exe", "services.exe", "wudfhost.exe", "winlogon.exe", "lockapp.exe", "textinputhost.exe", "applicationframehost.exe", "userinit.exe",
        "wininit.exe", "tabtip.exe", "smss.exe", "memcompression", "msedgewebview2.exe", "spoolsv.exe", "ism.exe", "msmpeng.exe", "msmpengcp.exe", "nissrv.exe", "sgrmbroker.exe",
    ];
    const BROKERS: [&str; 4] = ["microsoftwindows.client.cbs", "microsoft.lockapp", "microsoft.windows.shellexperiencehost", "microsoft.windows.startmenuexperiencehost"];
    let n = p.st.image.to_ascii_lowercase();
    L.contains(&n.as_str())
        || n == "securityhealthservice.exe"
        || n == "runtimebroker.exe" && p.st.package().is_some_and(|k| BROKERS.iter().any(|b| k.to_ascii_lowercase().starts_with(b)))
}
