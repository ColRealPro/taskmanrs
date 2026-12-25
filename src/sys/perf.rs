//! System-wide performance: CPU, memory, disks, networks, GPUs.
use super::nt::*;
use super::util::*;
use std::collections::HashMap;
use std::time::Instant;
use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::*;

pub const HIST: usize = 61;

/// Fixed ring of the last 61 samples (60 intervals across a chart).
#[derive(Clone)]
pub struct Hist {
    v: [f32; HIST],
    head: usize,
    pub len: usize,
}
impl Default for Hist {
    fn default() -> Self {
        Hist { v: [0.0; HIST], head: 0, len: 0 }
    }
}
impl Hist {
    pub fn push(&mut self, x: f32) {
        self.head = (self.head + 1) % HIST;
        self.v[self.head] = x;
        self.len = (self.len + 1).min(HIST);
    }
    /// `ago(0)` is the newest sample.
    pub fn ago(&self, i: usize) -> Option<f32> {
        (i < self.len).then(|| self.v[(self.head + HIST - i) % HIST])
    }
    pub fn last(&self) -> f32 {
        self.ago(0).unwrap_or(0.0)
    }
    pub fn max(&self) -> f32 {
        (0..self.len).filter_map(|i| self.ago(i)).fold(0.0, f32::max)
    }
    pub fn clear(&mut self) {
        self.len = 0;
    }
}

// ---- perflib v2 -----------------------------------------------------------
// The GPU and frequency counters come straight from the kernel providers via
// the consumer API that PDH itself sits on, without loading PDH.

#[link(name = "advapi32")]
extern "system" {
    fn PerfOpenQueryHandle(m: *const u16, h: *mut isize) -> u32;
    fn PerfCloseQueryHandle(h: isize) -> u32;
    fn PerfAddCounters(h: isize, ids: *mut u8, cb: u32) -> u32;
    fn PerfQueryCounterData(h: isize, buf: *mut u8, cb: u32, need: *mut u32) -> u32;
}

pub struct Counter {
    h: isize,
    buf: Vec<u64>,
}
impl Drop for Counter {
    fn drop(&mut self) {
        unsafe {
            PerfCloseQueryHandle(self.h);
        }
    }
}
const GPU_ENGINE: GUID = GUID::from_u128(0x978c167d_4764_4d9c_9824_14747351dc81);
const GPU_PROC_MEM: GUID = GUID::from_u128(0xf802502b_77b4_4713_81b3_3be05759da5d);
const CPU_INFO: GUID = GUID::from_u128(0xb4fc721a_0378_476f_89ba_a5a79f810b36);

impl Counter {
    pub fn new(set: GUID, id: u32, inst: &str) -> Option<Counter> {
        #[repr(C)]
        struct Ident {
            set: GUID,
            status: u32,
            size: u32,
            id: u32,
            inst: u32,
            index: u32,
            res: u32,
            name: [u16; 16],
        }
        let mut name = [0u16; 16];
        for (d, s) in name.iter_mut().zip(inst.encode_utf16()) {
            *d = s;
        }
        let n = (inst.len() + 1) * 2;
        let size = 40 + n.div_ceil(8) * 8;
        let mut i = Ident { set, status: 0, size: size as u32, id, inst: u32::MAX, index: 0, res: 0, name };
        unsafe {
            let mut h = 0;
            if PerfOpenQueryHandle(std::ptr::null(), &mut h) != 0 {
                return None;
            }
            let c = Counter { h, buf: vec![0; 64] };
            (PerfAddCounters(h, &mut i as *mut _ as _, size as u32) == 0 && i.status == 0).then_some(c)
        }
    }
    fn query(&mut self) -> Option<&[u8]> {
        for _ in 0..4 {
            let mut need = 0;
            match unsafe { PerfQueryCounterData(self.h, self.buf.as_mut_ptr() as _, (self.buf.len() * 8) as u32, &mut need) } {
                0 => return Some(unsafe { std::slice::from_raw_parts(self.buf.as_ptr() as _, need as usize) }),
                8 => {
                    self.buf = Vec::new();
                    self.buf.resize((need as usize + need as usize / 4) / 8 + 512, 0);
                }
                _ => return None,
            }
        }
        None
    }
    fn one(&mut self) -> Option<u64> {
        let b = self.query()?;
        let u = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
        if u(48)? != 0 {
            return None;
        }
        let n = u(64)?;
        Some(if n == 8 { u(72)? as u64 | (u(76)? as u64) << 32 } else { u(72)? as u64 })
    }
    /// Visit (instance name as UTF-16, value).
    fn each(&mut self, mut f: impl FnMut(&[u16], u64)) -> Option<()> {
        let b = self.query()?;
        let u = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
        if u(48)? != 0 || u(52)? != 4 {
            return None;
        }
        let n = u(68)?;
        let mut o = 72;
        for _ in 0..n {
            let sz = u(o)? as usize;
            if sz < 8 {
                return None;
            }
            let nb = b.get(o + 8..o + sz)?;
            let name = unsafe { std::slice::from_raw_parts(nb.as_ptr() as *const u16, nb.len() / 2) };
            let name = &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())];
            let d = o + sz;
            let (ds, cs) = (u(d)?, u(d + 4)? as usize);
            let v = if ds == 8 { u(d + 8)? as u64 | (u(d + 12)? as u64) << 32 } else { u(d + 8)? as u64 };
            f(name, v);
            o = d + cs.max(8);
        }
        Some(())
    }
}

// ---- model ------------------------------------------------------------------

#[derive(Default, Clone)]
pub struct Cpu {
    pub name: String,
    pub base_ghz: f32,
    pub sockets: u32,
    pub cores: u32,
    pub logical: u32,
    pub virt: bool,
    pub hypervisor: bool,
    pub l1: u64,
    pub l2: u64,
    pub l3: u64,
    pub nodes: Vec<(u32, u16, u64)>,
    pub util: f32,
    pub kernel: f32,
    pub ghz: f32,
    pub procs: u32,
    pub threads: u32,
    pub handles: u32,
    pub uptime: u64,
    pub hist: Hist,
    pub khist: Hist,
    pub per: Vec<(Hist, Hist)>,
    pub parked: Vec<bool>,
    /// logical processor -> NUMA node
    pub node_of: Vec<u32>,
}
#[derive(Default, Clone)]
pub struct Mem {
    pub total: u64,
    pub installed: u64,
    pub avail: u64,
    pub in_use: u64,
    pub compressed: u64,
    pub modified: u64,
    pub standby: u64,
    pub free: u64,
    pub commit: u64,
    pub commit_limit: u64,
    pub paged: u64,
    pub nonpaged: u64,
    pub speed: u32,
    pub used_slots: u32,
    pub slots: u32,
    pub form: String,
    pub kind: String,
    pub slot_info: Vec<(u64, u32)>,
    pub hist: Hist,
}
#[derive(Default, Clone)]
pub struct Disk {
    pub index: u32,
    pub letters: Vec<String>,
    pub model: String,
    pub kind: String,
    pub capacity: u64,
    pub formatted: u64,
    pub system: bool,
    pub pagefile: bool,
    pub active: f32,
    pub resp: f32,
    pub read: f64,
    pub write: f64,
    pub h_active: Hist,
    pub h_read: Hist,
    pub h_write: Hist,
}
impl Disk {
    pub fn title(&self) -> String {
        if self.letters.is_empty() { format!("Disk {}", self.index) } else { format!("Disk {} ({})", self.index, self.letters.join(" ")) }
    }
}
#[derive(Default, Clone)]
pub struct Net {
    pub luid: u64,
    pub title: String,
    pub alias: String,
    pub adapter: String,
    pub ctype: String,
    pub dns: String,
    pub ssid: String,
    pub signal: Option<u32>,
    pub ipv4: String,
    pub ipv6: String,
    pub link: u64,
    pub up: bool,
    pub bytes: (u64, u64),
    pub pkts: (u64, u64),
    pub nuc: (u64, u64),
    pub interval: [u64; 6],
    pub send: f64,
    pub recv: f64,
    pub h_send: Hist,
    pub h_recv: Hist,
}
#[derive(Default, Clone)]
pub struct Engine {
    pub name: String,
    pub util: f32,
    pub hist: Hist,
    last: i64,
}
#[derive(Default, Clone)]
pub struct Gpu {
    pub luid: u64,
    pub handle: u32,
    pub name: String,
    pub npu: bool,
    pub index: u32,
    pub driver: String,
    pub date: String,
    pub dx: String,
    pub location: String,
    pub reserved: u64,
    pub ded_total: u64,
    pub shared_total: u64,
    pub ded: u64,
    pub shared: u64,
    pub temp: Option<u32>,
    pub util: f32,
    pub engines: Vec<Engine>,
    pub hist: Hist,
    pub h_ded: Hist,
    pub h_shared: Hist,
    segs: Vec<bool>,
}
#[derive(Default, Clone)]
pub struct Perf {
    pub cpu: Cpu,
    pub mem: Mem,
    pub disks: Vec<Disk>,
    pub nets: Vec<Net>,
    pub gpus: Vec<Gpu>,
    /// Total samples taken; drives grid scrolling.
    pub ticks: u32,
    /// memory, disk and network of all processes together
    pub all: (f64, f64, f64),
    pub intr: f32,
    pub disk_active: f32,
    pub net_util: f32,
    pub gpu_util: f32,
}

/// Per-process GPU usage for one sample.
#[derive(Default, Clone, Copy)]
pub struct ProcGpu {
    pub util: f32,
    pub engine: Option<(u8, u8)>,
    pub ded: u64,
    pub shared: u64,
}

struct DiskIo {
    h: Handle,
    prev: Option<DiskPerf>,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct DiskPerf {
    read: i64,
    written: i64,
    read_t: i64,
    write_t: i64,
    idle_t: i64,
    reads: u32,
    writes: u32,
    queue: u32,
    splits: u32,
    query_t: i64,
    dev: u32,
    name: [u16; 8],
}

pub struct PerfSampler {
    prev: Vec<CpuTimes>,
    last: Instant,
    freq: Option<(Counter, Counter)>,
    freq_prev: (u64, u32),
    disks: HashMap<u32, DiskIo>,
    engines: Option<Counter>,
    gmem: Option<(Counter, Counter)>,
    eng_prev: HashMap<(u32, u64, u32), u64>,
    n: u32,
    groups: Vec<u32>,
    mem_total: u64,
}

fn ioctl(h: HANDLE, code: u32, inp: &[u8], out: *mut u8, n: usize) -> Option<u32> {
    use windows::Win32::System::IO::DeviceIoControl;
    let mut r = 0;
    unsafe {
        DeviceIoControl(h, code, (!inp.is_empty()).then_some(inp.as_ptr() as _), inp.len() as u32, Some(out as _), n as u32, Some(&mut r), None).ok().map(|_| r)
    }
}
fn open_dev(p: &str) -> Option<Handle> {
    use windows::Win32::Storage::FileSystem::*;
    let w = wide(p);
    unsafe { CreateFileW(PCWSTR(w.as_ptr()), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok().map(Handle) }
}

impl PerfSampler {
    pub fn new() -> Self {
        use windows::Win32::System::Threading::*;
        let g = unsafe { GetActiveProcessorGroupCount() };
        PerfSampler {
            prev: Vec::new(),
            last: Instant::now(),
            freq: None,
            freq_prev: (0, 0),
            disks: HashMap::new(),
            engines: None,
            gmem: None,
            eng_prev: HashMap::new(),
            n: 0,
            groups: (0..g).map(|i| unsafe { GetActiveProcessorCount(i) }).collect(),
            mem_total: 0,
        }
    }

    fn cpu_times(&self) -> Vec<CpuTimes> {
        let mut out = Vec::new();
        for (g, &n) in self.groups.iter().enumerate() {
            let g = g as u16;
            let at = out.len();
            out.resize(at + n as usize, CpuTimes::default());
            let mut l = 0;
            unsafe {
                NtQuerySystemInformationEx(8, &g as *const _ as _, 2, out[at..].as_mut_ptr() as _, n * size_of::<CpuTimes>() as u32, &mut l);
            }
        }
        out
    }

    /// Fast part: CPU utilisation. Returns (busy, interrupt) as 0..1 of all CPUs.
    pub fn cpu(&mut self, p: &mut Perf) -> (f64, f64) {
        let now = self.cpu_times();
        let first = self.prev.len() != now.len();
        if first {
            self.prev = now.clone();
        }
        let n = now.len().max(1) as f64;
        let c = &mut p.cpu;
        if c.per.len() != now.len() {
            c.per = vec![Default::default(); now.len()];
        }
        let (mut busy, mut kern, mut intr) = (0.0, 0.0, 0.0);
        for (i, (a, b)) in self.prev.iter().zip(&now).enumerate() {
            let tot = ((b.kernel - a.kernel) + (b.user - a.user)) as f64;
            if tot <= 0.0 {
                if !first {
                    c.per[i].0.push(0.0);
                    c.per[i].1.push(0.0);
                }
                continue;
            }
            let idle = (b.idle - a.idle) as f64;
            let bu = ((tot - idle) / tot).clamp(0.0, 1.0);
            let ke = (((b.kernel - a.kernel) as f64 - idle) / tot).clamp(0.0, 1.0);
            busy += bu / n;
            kern += ke / n;
            intr += ((b.dpc - a.dpc + b.isr - a.isr) as f64 / tot).clamp(0.0, 1.0) / n;
            c.per[i].0.push(bu as f32 * 100.0);
            c.per[i].1.push(ke as f32 * 100.0);
        }
        self.prev = now;
        if !first {
            c.util = busy as f32 * 100.0;
            c.kernel = kern as f32 * 100.0;
            c.hist.push(c.util);
            c.khist.push(c.kernel);
        }
        p.intr = intr as f32 * 100.0;
        (busy, intr)
    }

    pub fn mem(&mut self, p: &mut Perf) {
        use windows::Win32::System::ProcessStatus::*;
        use windows::Win32::System::SystemInformation::*;
        let m = &mut p.mem;
        let mut pi = PERFORMANCE_INFORMATION { cb: size_of::<PERFORMANCE_INFORMATION>() as u32, ..Default::default() };
        unsafe {
            let _ = GetPerformanceInfo(&mut pi, pi.cb);
            p.cpu.uptime = GetTickCount64() / 1000;
        }
        let pg = pi.PageSize as u64;
        p.cpu.procs = pi.ProcessCount;
        p.cpu.threads = pi.ThreadCount;
        p.cpu.handles = pi.HandleCount;
        m.total = pi.PhysicalTotal as u64 * pg;
        self.mem_total = m.total;
        m.avail = pi.PhysicalAvailable as u64 * pg;
        m.commit = pi.CommitTotal as u64 * pg;
        m.commit_limit = pi.CommitLimit as u64 * pg;
        m.paged = pi.KernelPaged as u64 * pg;
        m.nonpaged = pi.KernelNonpaged as u64 * pg;
        if let Some(l) = sys::<MemoryList>(80) {
            m.modified = (l.modified + l.modified_nowrite) as u64 * pg;
            m.standby = l.standby.iter().sum::<usize>() as u64 * pg;
            m.free = (l.zero + l.free) as u64 * pg;
        } else {
            m.standby = m.avail;
        }
        m.in_use = m.total.saturating_sub(m.modified + m.standby + m.free);
        m.hist.push(m.in_use as f32);
    }

    pub fn rest(&mut self, p: &mut Perf) -> HashMap<u32, ProcGpu> {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f64().max(0.001);
        self.last = now;
        self.n += 1;
        self.speed(p);
        self.disk(p);
        self.net(p, dt);
        self.gpu(p, dt)
    }

    fn speed(&mut self, p: &mut Perf) {
        if self.freq.is_none() && self.n == 1 {
            self.freq = Counter::new(CPU_INFO, 24, "_Total").zip(Counter::new(CPU_INFO, 25, "_Total"));
        }
        let c = &mut p.cpu;
        if let Some((a, b)) = &mut self.freq {
            if let (Some(x), Some(y)) = (a.one(), b.one()) {
                let y = y as u32;
                let (dx, dy) = (x.wrapping_sub(self.freq_prev.0), y.wrapping_sub(self.freq_prev.1));
                if self.freq_prev.0 != 0 && dy > 0 {
                    let r = dx as f64 / dy as f64 / 100.0;
                    if r < 10.0 {
                        c.ghz = (c.base_ghz as f64 * r) as f32;
                    }
                }
                self.freq_prev = (x, y);
            }
        }
        if c.ghz == 0.0 {
            c.ghz = c.base_ghz;
        }
    }

    // ---- disks ------------------------------------------------------------

    fn enum_disks(&mut self, p: &mut Perf) {
        use windows::Win32::Storage::FileSystem::*;
        const VOL_EXTENTS: u32 = 0x0056_0000;
        let mut vols: Vec<(String, u32, u64)> = Vec::new();
        let mask = unsafe { GetLogicalDrives() };
        for i in 0..26u32 {
            if mask >> i & 1 == 0 {
                continue;
            }
            let l = format!("{}:", (b'A' + i as u8) as char);
            let root = wide(&format!("{l}\\"));
            let t = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
            if t != 3 && t != 2 {
                continue;
            }
            let Some(h) = open_dev(&format!("\\\\.\\{l}")) else { continue };
            let mut b = [0u64; 32];
            if ioctl(h.0, VOL_EXTENTS, &[], b.as_mut_ptr() as _, 256).is_none() {
                continue;
            }
            let n = b[0] as u32 as usize;
            let mut size = 0u64;
            let _ = unsafe { GetDiskFreeSpaceExW(PCWSTR(root.as_ptr()), None, Some(&mut size), None) };
            for k in 0..n.min(8) {
                vols.push((l.clone(), b[1 + k * 3] as u32, if k == 0 { size } else { 0 }));
            }
        }
        let sysdrive = expand("%SystemDrive%");
        let pagefiles: Vec<String> = Key::open(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Memory Management")
            .map(|k| k.multi("ExistingPageFiles"))
            .unwrap_or_default()
            .iter()
            .filter_map(|s| s.trim_start_matches("\\??\\").get(..2).map(|s| s.to_uppercase()))
            .collect();
        let mut out: Vec<Disk> = Vec::new();
        for i in 0..64u32 {
            let Some(h) = open_dev(&format!("\\\\.\\PhysicalDrive{i}")) else {
                self.disks.remove(&i);
                if i > 32 && !vols.iter().any(|v| v.1 >= i) {
                    break;
                }
                continue;
            };
            let mut d = p.disks.iter().find(|d| d.index == i).cloned().unwrap_or_default();
            d.index = i;
            let mut g = [0u64; 32];
            if ioctl(h.0, 0x0007_00A0, &[], g.as_mut_ptr() as _, 256).is_some() {
                d.capacity = g[3];
            }
            if d.model.is_empty() {
                (d.model, d.kind) = disk_ident(&h);
            }
            d.letters = vols.iter().filter(|v| v.1 == i).map(|v| v.0.clone()).collect();
            d.formatted = vols.iter().filter(|v| v.1 == i).map(|v| v.2).sum();
            d.system = d.letters.iter().any(|l| l.eq_ignore_ascii_case(&sysdrive));
            d.pagefile = d.letters.iter().any(|l| pagefiles.contains(l));
            self.disks.entry(i).or_insert(DiskIo { h, prev: None });
            out.push(d);
        }
        p.disks = out;
    }

    fn disk(&mut self, p: &mut Perf) {
        if self.n % 8 == 1 {
            self.enum_disks(p);
        }
        let mut max = 0f32;
        for d in &mut p.disks {
            let Some(io) = self.disks.get_mut(&d.index) else { continue };
            let mut c: DiskPerf = unsafe { std::mem::zeroed() };
            if ioctl(io.h.0, 0x0007_0020, &[], &mut c as *mut _ as _, size_of::<DiskPerf>()).is_none() {
                io.prev = None;
                continue;
            }
            if let Some(o) = &io.prev {
                let q = (c.query_t - o.query_t).max(1) as f64;
                d.active = ((1.0 - (c.idle_t - o.idle_t) as f64 / q) * 100.0).clamp(0.0, 100.0) as f32;
                let n = c.reads.wrapping_sub(o.reads) + c.writes.wrapping_sub(o.writes);
                let t = (c.read_t - o.read_t) + (c.write_t - o.write_t);
                d.resp = if n > 0 { (t as f64 / 1e4 / n as f64) as f32 } else { 0.0 };
                d.read = (c.read - o.read).max(0) as f64 / (q / 1e7);
                d.write = (c.written - o.written).max(0) as f64 / (q / 1e7);
                d.h_active.push(d.active);
                d.h_read.push(d.read as f32);
                d.h_write.push(d.write as f32);
                max = max.max(d.active);
            }
            io.prev = Some(c);
        }
        p.disk_active = max;
    }

    // ---- network ------------------------------------------------------------

    fn net(&mut self, p: &mut Perf, dt: f64) {
        use windows::Win32::NetworkManagement::IpHelper::*;
        use windows::Win32::NetworkManagement::Ndis::*;
        if self.n % 5 == 1 {
            enum_nets(p);
        }
        let mut util = 0f32;
        for n in &mut p.nets {
            let mut r = MIB_IF_ROW2 { InterfaceLuid: NET_LUID_LH { Value: n.luid }, ..Default::default() };
            if unsafe { GetIfEntry2(&mut r) } != NO_ERROR {
                n.up = false;
                continue;
            }
            n.up = r.OperStatus == IfOperStatusUp;
            let now = (r.OutOctets, r.InOctets);
            let pk = (r.OutUcastPkts, r.InUcastPkts);
            let nu = (r.OutNUcastPkts, r.InNUcastPkts);
            if n.bytes != (0, 0) || n.link != 0 {
                let d = |a: u64, b: u64| a.saturating_sub(b);
                n.interval = [d(now.0, n.bytes.0), d(now.1, n.bytes.1), d(pk.0, n.pkts.0), d(pk.1, n.pkts.1), d(nu.0, n.nuc.0), d(nu.1, n.nuc.1)];
                n.send = n.interval[0] as f64 * 8.0 / dt;
                n.recv = n.interval[1] as f64 * 8.0 / dt;
                n.h_send.push(n.send as f32);
                n.h_recv.push(n.recv as f32);
            }
            (n.bytes, n.pkts, n.nuc) = (now, pk, nu);
            n.link = r.TransmitLinkSpeed.max(1);
            if n.link < u64::MAX / 2 {
                util = util.max(((n.send.max(n.recv)) / n.link as f64 * 100.0) as f32);
            }
        }
        p.net_util = util.min(100.0);
    }

    // ---- gpu ------------------------------------------------------------------

    fn gpu(&mut self, p: &mut Perf, dt: f64) -> HashMap<u32, ProcGpu> {
        use windows::Wdk::Graphics::Direct3D::*;
        if self.n == 1 {
            p.gpus = enum_gpus();
            self.engines = Counter::new(GPU_ENGINE, 1, "*");
            self.gmem = Counter::new(GPU_PROC_MEM, 4, "*").zip(Counter::new(GPU_PROC_MEM, 5, "*"));
        }
        let mut best = 0f32;
        for g in &mut p.gpus {
            let luid = LUID { LowPart: g.luid as u32, HighPart: (g.luid >> 32) as i32 };
            let mut top = 0f32;
            for (i, e) in g.engines.iter_mut().enumerate() {
                let mut q = D3DKMT_QUERYSTATISTICS { Type: D3DKMT_QUERYSTATISTICS_NODE, AdapterLuid: luid, ..Default::default() };
                q.Anonymous.QueryNode.NodeId = i as u32;
                unsafe {
                    if D3DKMTQueryStatistics(&q) != STATUS_SUCCESS {
                        continue;
                    }
                    let n = &q.QueryResult.NodeInformation;
                    let t = n.GlobalInformation.RunningTime + n.SystemInformation.RunningTime;
                    if e.last != 0 {
                        e.util = ((t - e.last) as f64 / (dt * 1e7) * 100.0).clamp(0.0, 100.0) as f32;
                        e.hist.push(e.util);
                    }
                    e.last = t.max(1);
                }
                top = top.max(e.util);
            }
            let (mut ded, mut sh) = (0, 0);
            for (i, ap) in g.segs.iter().enumerate() {
                let mut q = D3DKMT_QUERYSTATISTICS { Type: D3DKMT_QUERYSTATISTICS_SEGMENT, AdapterLuid: luid, ..Default::default() };
                q.Anonymous.QuerySegment.SegmentId = i as u32;
                unsafe {
                    if D3DKMTQueryStatistics(&q) == STATUS_SUCCESS {
                        let r = q.QueryResult.SegmentInformation.BytesResident;
                        if *ap { sh += r } else { ded += r }
                    }
                }
            }
            (g.ded, g.shared) = (ded, sh);
            unsafe {
                let mut t = D3DKMT_ADAPTER_PERFDATA::default();
                let mut q = D3DKMT_QUERYADAPTERINFO { hAdapter: g.handle, Type: KMTQUERYADAPTERINFOTYPE(62), pPrivateDriverData: &mut t as *mut _ as _, PrivateDriverDataSize: size_of_val(&t) as u32 };
                g.temp = (D3DKMTQueryAdapterInfo(&mut q) == STATUS_SUCCESS && t.Temperature > 0).then_some(t.Temperature / 10);
            }
            g.util = top;
            g.hist.push(top);
            g.h_ded.push(ded as f32);
            g.h_shared.push(sh as f32);
            if !g.npu {
                best = best.max(top);
            }
        }
        p.gpu_util = best;

        let mut out: HashMap<u32, ProcGpu> = HashMap::new();
        let mut cur = HashMap::with_capacity(self.eng_prev.len() + 16);
        let idx = |luid: u64| p.gpus.iter().find(|g| g.luid == luid).map(|g| g.index as u8);
        if let Some(c) = &mut self.engines {
            let prev = &self.eng_prev;
            c.each(|name, v| {
                let Some((pid, luid, eng)) = parse_inst(name) else { return };
                if v == 0 {
                    return;
                }
                let k = (pid, luid, eng.unwrap_or(0));
                cur.insert(k, v);
                let Some(o) = prev.get(&k) else { return };
                let u = (v.saturating_sub(*o) as f64 / (dt * 1e7) * 100.0).min(100.0) as f32;
                if u > 0.0 {
                    let e = out.entry(pid).or_default();
                    if u > e.util {
                        e.util = u;
                        e.engine = idx(luid).map(|g| (g, k.2 as u8));
                    }
                }
            });
            self.eng_prev = cur;
        }
        if let Some((d, s)) = &mut self.gmem {
            d.each(|n, v| {
                if let Some((pid, ..)) = parse_inst(n) {
                    out.entry(pid).or_default().ded += v;
                }
            });
            s.each(|n, v| {
                if let Some((pid, ..)) = parse_inst(n) {
                    out.entry(pid).or_default().shared += v;
                }
            });
        }
        out
    }
}

/// `pid_123_luid_0x00000000_0x000133FB_phys_0_eng_13_engtype_3D`
fn parse_inst(n: &[u16]) -> Option<(u32, u64, Option<u32>)> {
    let mut nums = [0u64; 5];
    let mut k = 0;
    let mut i = 0;
    // Fields are separated by '_' and alternate label/value.
    while i < n.len() && k < 5 {
        let e = n[i..].iter().position(|&c| c == b'_' as u16).map_or(n.len(), |x| i + x);
        let f = &n[i..e];
        i = e + 1;
        if f.first().is_some_and(|&c| (b'0' as u16..=b'9' as u16).contains(&c)) {
            let hex = f.len() > 2 && f[1] == b'x' as u16;
            let mut v = 0u64;
            for &c in if hex { &f[2..] } else { f } {
                let d = char::from_u32(c as u32)?.to_digit(if hex { 16 } else { 10 })? as u64;
                v = v * if hex { 16 } else { 10 } + d;
            }
            nums[k] = v;
            k += 1;
        }
    }
    (k >= 3).then_some((nums[0] as u32, nums[1] << 32 | nums[2], (k == 5).then_some(nums[4] as u32)))
}

fn disk_ident(h: &Handle) -> (String, String) {
    const QUERY: u32 = 0x002D_1400;
    let mut b = [0u64; 128];
    let p = b.as_mut_ptr() as *mut u8;
    let mut model = String::new();
    let (mut bus, mut removable) = (0u32, false);
    if ioctl(h.0, QUERY, &[0u8; 12], p, 1024).is_some() {
        let raw = unsafe { std::slice::from_raw_parts(p, 1024) };
        let u = |o: usize| u32::from_le_bytes(raw[o..o + 4].try_into().unwrap()) as usize;
        removable = raw[10] != 0;
        bus = u(28) as u32;
        let s = |o: usize| {
            if o == 0 || o >= 1024 {
                return String::new();
            }
            let e = raw[o..].iter().position(|&c| c == 0).unwrap_or(0);
            String::from_utf8_lossy(&raw[o..o + e]).trim().to_string()
        };
        model = format!("{} {}", s(u(12)), s(u(16))).trim().to_string();
    }
    let mut q = [0u8; 12];
    q[0] = 7;
    let mut pen = [0u32; 3];
    let seek = ioctl(h.0, QUERY, &q, pen.as_mut_ptr() as _, 12).map(|_| pen[2] & 0xff != 0);
    let busn = match bus {
        1 => "SCSI", 2 => "ATAPI", 3 => "ATA", 4 => "1394", 5 => "SSA", 6 => "Fibre Channel", 7 => "USB", 8 => "RAID", 9 => "iSCSI", 10 => "SAS", 11 => "SATA",
        12 => "SD", 13 => "MMC", 14 | 15 => "Virtual", 16 => "Spaces", 17 => "NVMe", 18 => "SCM", 19 => "UFS", _ => "",
    };
    let base = if removable || bus == 7 {
        "Removable"
    } else {
        match seek {
            Some(true) => "HDD",
            Some(false) => "SSD",
            None if bus == 17 => "SSD",
            None => "Unknown",
        }
    };
    (model, if busn.is_empty() { base.into() } else { format!("{base} ({busn})") })
}

fn enum_nets(p: &mut Perf) {
    use windows::Win32::NetworkManagement::IpHelper::*;
    use windows::Win32::NetworkManagement::Ndis::*;
    use windows::Win32::Networking::WinSock::*;
    let mut buf = vec![0u64; 4096];
    let mut l = (buf.len() * 8) as u32;
    let fl = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut out = Vec::new();
    unsafe {
        let mut e = GetAdaptersAddresses(AF_UNSPEC.0 as u32, fl, None, Some(buf.as_mut_ptr() as _), &mut l);
        if e == ERROR_BUFFER_OVERFLOW.0 {
            buf = vec![0u64; l as usize / 8 + 512];
            l = (buf.len() * 8) as u32;
            e = GetAdaptersAddresses(AF_UNSPEC.0 as u32, fl, None, Some(buf.as_mut_ptr() as _), &mut l);
        }
        let mut a = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while e == 0 && !a.is_null() {
            let x = &*a;
            a = x.Next;
            let known = p.nets.iter().find(|n| n.luid == x.Luid.Value);
            if !matches!(x.IfType, 6 | 71 | 243 | 244) || x.OperStatus != IfOperStatusUp {
                continue;
            }
            let mut n = known.cloned().unwrap_or_default();
            n.luid = x.Luid.Value;
            n.alias = from_pw(x.FriendlyName);
            n.adapter = from_pw(x.Description);
            n.dns = from_pw(x.DnsSuffix);
            n.title = match x.IfType {
                71 => "Wi-Fi",
                243 | 244 => "Mobile",
                _ if n.adapter.contains("Bluetooth") => "Bluetooth",
                _ => "Ethernet",
            }
            .into();
            n.ctype = n.title.clone();
            n.up = true;
            (n.ipv4, n.ipv6) = (String::new(), String::new());
            let mut u = x.FirstUnicastAddress;
            while !u.is_null() {
                let sa = (*u).Address.lpSockaddr;
                match (*sa).sa_family {
                    AF_INET if n.ipv4.is_empty() => {
                        let b = (*(sa as *const SOCKADDR_IN)).sin_addr.S_un.S_un_b;
                        n.ipv4 = format!("{}.{}.{}.{}", b.s_b1, b.s_b2, b.s_b3, b.s_b4);
                    }
                    AF_INET6 => {
                        let s6 = &*(sa as *const SOCKADDR_IN6);
                        let ip = std::net::Ipv6Addr::from(s6.sin6_addr.u.Byte);
                        let ll = ip.segments()[0] & 0xffc0 == 0xfe80;
                        if n.ipv6.is_empty() || (n.ipv6.starts_with("fe80") && !ll) {
                            n.ipv6 = if ll { format!("{ip}%{}", s6.Anonymous.sin6_scope_id) } else { ip.to_string() };
                        }
                    }
                    _ => {}
                }
                u = (*u).Next;
            }
            if x.IfType == 71 {
                wifi(&mut n);
            }
            out.push(n);
        }
    }
    p.nets = out;
}

fn wifi(n: &mut Net) {
    use windows::Win32::NetworkManagement::IpHelper::ConvertInterfaceLuidToGuid;
    use windows::Win32::NetworkManagement::Ndis::NET_LUID_LH;
    use windows::Win32::NetworkManagement::WiFi::*;
    unsafe {
        let mut g = GUID::zeroed();
        let _ = ConvertInterfaceLuidToGuid(&NET_LUID_LH { Value: n.luid }, &mut g);
        let (mut ver, mut h) = (0, HANDLE::default());
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
            return;
        }
        let (mut sz, mut d) = (0, std::ptr::null_mut());
        if WlanQueryInterface(h, &g, wlan_intf_opcode_current_connection, None, &mut sz, &mut d, None) == 0 {
            let c = &(*(d as *const WLAN_CONNECTION_ATTRIBUTES)).wlanAssociationAttributes;
            let l = c.dot11Ssid.uSSIDLength.min(32) as usize;
            n.ssid = String::from_utf8_lossy(&c.dot11Ssid.ucSSID[..l]).into_owned();
            n.signal = Some(c.wlanSignalQuality);
            n.ctype = match c.dot11PhyType.0 {
                4 => "802.11a", 5 => "802.11b", 6 => "802.11g", 7 => "802.11n", 8 => "802.11ac", 9 => "802.11ad", 10 => "802.11ax", 11 => "802.11be", _ => "Wi-Fi",
            }
            .into();
            WlanFreeMemory(d);
        }
        WlanCloseHandle(h, None);
    }
}

fn enum_gpus() -> Vec<Gpu> {
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    use windows::Wdk::Graphics::Direct3D::*;
    let mut out: Vec<Gpu> = Vec::new();
    let mut ad = [D3DKMT_ADAPTERINFO::default(); 32];
    let mut e = D3DKMT_ENUMADAPTERS2 { NumAdapters: 32, pAdapters: ad.as_mut_ptr() };
    if unsafe { D3DKMTEnumAdapters2(&mut e) } != STATUS_SUCCESS {
        return out;
    }
    let class = Key::open(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}");
    let dxk = Key::open(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\DirectX");
    let (mut gi, mut ni) = (0u32, 0u32);
    for a in &ad[..e.NumAdapters as usize] {
        let q = |ty: i32, p: *mut u8, n: usize| unsafe {
            let mut q = D3DKMT_QUERYADAPTERINFO { hAdapter: a.hAdapter, Type: KMTQUERYADAPTERINFOTYPE(ty), pPrivateDriverData: p as _, PrivateDriverDataSize: n as u32 };
            D3DKMTQueryAdapterInfo(&mut q) == STATUS_SUCCESS
        };
        let mut ty = 0u32;
        q(15, &mut ty as *mut _ as _, 4);
        // Skip software, indirect-display and paravirtual stand-ins.
        let compute_only = ty >> 8 & 0 != 0 || ty >> 10 & 1 != 0 && ty & 2 == 0;
        if ty & 4 != 0 || (ty & 1 == 0 && !compute_only) {
            continue;
        }
        let mut st = D3DKMT_QUERYSTATISTICS { Type: D3DKMT_QUERYSTATISTICS_ADAPTER, AdapterLuid: a.AdapterLuid, ..Default::default() };
        if unsafe { D3DKMTQueryStatistics(&mut st) } != STATUS_SUCCESS {
            continue;
        }
        let (segs, nodes) = unsafe { (st.QueryResult.AdapterInformation.NbSegments, st.QueryResult.AdapterInformation.NodeCount) };
        let mut g = Gpu { luid: (a.AdapterLuid.HighPart as u32 as u64) << 32 | a.AdapterLuid.LowPart as u64, handle: a.hAdapter, ..Default::default() };
        if out.iter().any(|o| o.luid == g.luid) {
            continue;
        }
        let mut ri: Box<D3DKMT_ADAPTERREGISTRYINFO> = Box::default();
        if q(8, &mut *ri as *mut _ as _, size_of::<D3DKMT_ADAPTERREGISTRYINFO>()) {
            g.name = from_wide(&ri.AdapterString);
        }
        g.npu = compute_only && ty & 2 == 0 && ty & 1 == 0;
        g.index = if g.npu { ni } else { gi };
        if g.npu { ni += 1 } else { gi += 1 }
        let mut sz = D3DKMT_SEGMENTSIZEINFO::default();
        if q(3, &mut sz as *mut _ as _, size_of_val(&sz)) {
            g.ded_total = sz.DedicatedVideoMemorySize + sz.DedicatedSystemMemorySize;
            g.shared_total = sz.SharedSystemMemorySize;
        }
        let mut ad = D3DKMT_ADAPTERADDRESS::default();
        if q(6, &mut ad as *mut _ as _, 12) && ad.BusNumber != u32::MAX {
            g.location = format!("PCI bus {}, device {}, function {}", ad.BusNumber, ad.DeviceNumber, ad.FunctionNumber);
        }
        for i in 0..segs {
            let mut s = D3DKMT_QUERYSTATISTICS { Type: D3DKMT_QUERYSTATISTICS_SEGMENT, AdapterLuid: a.AdapterLuid, ..Default::default() };
            s.Anonymous.QuerySegment.SegmentId = i;
            let ok = unsafe { D3DKMTQueryStatistics(&s) } == STATUS_SUCCESS;
            let (ap, lim) = unsafe { (s.QueryResult.SegmentInformation.Aperture != 0, s.QueryResult.SegmentInformation.CommitLimit) };
            g.segs.push(!ok || ap);
            if ok && !ap {
                g.reserved += lim;
            }
        }
        g.reserved = 0;
        let mut count: HashMap<String, u32> = HashMap::new();
        for i in 0..nodes {
            let mut nm = D3DKMT_NODEMETADATA { NodeOrdinalAndAdapterIndex: i, ..Default::default() };
            let mut name = String::new();
            if q(25, &mut nm as *mut _ as _, size_of_val(&nm)) {
                let d = nm.NodeData;
                let (t, f) = (d.EngineType, d.FriendlyName);
                name = match t.0 {
                    1 => "3D".into(),
                    2 => "Video Decode".into(),
                    3 => "Video Encode".into(),
                    4 => "Video Processing".into(),
                    5 => "Scene Assembly".into(),
                    6 => "Copy".into(),
                    7 => "Overlay".into(),
                    8 => "Crypto".into(),
                    9 => "Video Codec".into(),
                    _ => from_wide(&f),
                };
            }
            if name.is_empty() {
                name = format!("Engine {i}");
            }
            let c = count.entry(name.clone()).or_default();
            if *c > 0 {
                name = format!("{name} {c}");
            }
            *c += 1;
            g.engines.push(Engine { name, ..Default::default() });
        }
        if let Some(c) = &class {
            for s in c.subkeys() {
                if !s.starts_with('0') {
                    continue;
                }
                if let Some(k) = Key::open(c.0, &s) {
                    if k.str("DriverDesc").as_deref() == Some(&g.name) {
                        g.driver = k.str("DriverVersion").unwrap_or_default();
                        let d = k.str("DriverDate").unwrap_or_default();
                        let v: Vec<u16> = d.split('-').filter_map(|x| x.parse().ok()).collect();
                        g.date = if v.len() == 3 { short_date(&SYSTEMTIME { wMonth: v[0], wDay: v[1], wYear: v[2], ..Default::default() }) } else { d };
                    }
                }
            }
        }
        if let Some(c) = &dxk {
            for s in c.subkeys() {
                if let Some(k) = Key::open(c.0, &s) {
                    if k.str("Description").as_deref() == Some(&g.name) && k.u64("AdapterLuid").is_none_or(|l| l == g.luid || g.dx.is_empty()) {
                        let f = |v: u32| format!("{}.{}", v >> 12, v >> 8 & 15);
                        let d12 = k.u32("MaxD3D12FeatureLevel").unwrap_or(0);
                        let d11 = k.u32("MaxD3D11FeatureLevel").unwrap_or(0);
                        g.dx = if d12 != 0 { format!("12 (FL {})", f(d12)) } else if d11 != 0 { format!("11 (FL {})", f(d11)) } else { String::new() };
                        // Dedicated VRAM as fitted, minus what the OS can use, is firmware-reserved.
                        if let Some(v) = k.u64("DedicatedVideoMemory") {
                            g.reserved = (v.next_multiple_of(1 << 30)).saturating_sub(g.ded_total.min(v));
                        }
                    }
                }
            }
        }
        out.push(g);
    }
    out
}

/// One-off machine facts. Everything here is cheap (<2 ms total).
pub fn statics(p: &mut Perf) {
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    use windows::Win32::System::SystemInformation::*;
    use windows::Win32::System::Threading::*;
    let c = &mut p.cpu;
    if let Some(k) = Key::open(HKEY_LOCAL_MACHINE, "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0") {
        c.name = k.str("ProcessorNameString").unwrap_or_default().trim().into();
        c.base_ghz = k.u32("~MHz").unwrap_or(0) as f32 / 1000.0;
    }
    unsafe {
        let mut l = 0;
        let _ = GetLogicalProcessorInformationEx(RelationAll, None, &mut l);
        let mut b = vec![0u64; l as usize / 8 + 1];
        if GetLogicalProcessorInformationEx(RelationAll, Some(b.as_mut_ptr() as _), &mut l).is_ok() {
            let base = b.as_ptr() as *const u8;
            let mut o = 0;
            while o < l as usize {
                let i = &*(base.add(o) as *const SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX);
                match i.Relationship {
                    RelationProcessorCore => c.cores += 1,
                    RelationProcessorPackage => c.sockets += 1,
                    RelationCache => {
                        let k = &i.Anonymous.Cache;
                        match k.Level {
                            1 => c.l1 += k.CacheSize as u64,
                            2 => c.l2 += k.CacheSize as u64,
                            3 => c.l3 += k.CacheSize as u64,
                            _ => {}
                        }
                    }
                    RelationNumaNode => {
                        let n = &i.Anonymous.NumaNode;
                        c.nodes.push((n.NodeNumber, n.Anonymous.GroupMask.Group, n.Anonymous.GroupMask.Mask as u64));
                    }
                    _ => {}
                }
                o += i.Size as usize;
            }
        }
        c.logical = GetActiveProcessorCount(ALL_PROCESSOR_GROUPS);
        for g in 0..GetActiveProcessorGroupCount() {
            for i in 0..GetActiveProcessorCount(g) {
                c.node_of.push(c.nodes.iter().find(|n| n.1 == g && n.2 >> i & 1 == 1).map_or(0, |n| n.0));
            }
        }
        #[cfg(target_arch = "x86_64")]
        {
            c.hypervisor = std::arch::x86_64::__cpuid(1).ecx >> 31 & 1 == 1;
        }
        c.virt = c.hypervisor || IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED).as_bool();
        let mut kb = 0u64;
        if GetPhysicallyInstalledSystemMemory(&mut kb).is_ok() {
            p.mem.installed = kb * 1024;
        }
    }
    smbios(&mut p.mem);
}

fn smbios(m: &mut Mem) {
    use windows::Win32::System::SystemInformation::*;
    const RSMB: FIRMWARE_TABLE_PROVIDER = FIRMWARE_TABLE_PROVIDER(0x5253_4d42);
    let n = unsafe { GetSystemFirmwareTable(RSMB, 0, None) };
    let mut b = vec![0u8; n as usize];
    unsafe { GetSystemFirmwareTable(RSMB, 0, Some(&mut b)) };
    let mut o = 8;
    while o + 4 <= b.len() {
        let (t, l) = (b[o], b[o + 1] as usize);
        if l < 4 {
            break;
        }
        if t == 17 && l >= 0x15 && o + l <= b.len() {
            let s = &b[o..o + l];
            let w = |i: usize| if i + 2 <= l { u16::from_le_bytes([s[i], s[i + 1]]) as u32 } else { 0 };
            let mut size = w(0x0c) as u64;
            size = if size == 0x7fff && l >= 0x20 {
                (w(0x1c) as u64 | (w(0x1e) as u64) << 16) << 20
            } else if size & 0x8000 != 0 {
                (size & 0x7fff) << 10
            } else {
                size << 20
            };
            // Only sockets on a system-memory array count as slots.
            m.slots += 1;
            let sp = if w(0x20) != 0 { w(0x20) } else { w(0x15) };
            m.slot_info.push((size, sp));
            if size > 0 {
                m.used_slots += 1;
                m.speed = m.speed.max(sp);
                m.form = match s[0x0e] {
                    3 => "SIMM", 4 => "SIP", 5 => "Chip", 6 => "DIP", 7 => "ZIP", 8 => "Proprietary Card", 9 => "DIMM", 10 => "TSOP", 11 => "Row of chips", 12 => "RIMM",
                    13 => "SODIMM", 14 => "SRIMM", 15 => "FB-DIMM", 16 => "Die", 17 => "CAMM", _ => "Unknown",
                }
                .into();
                m.kind = match s[0x12] {
                    0x18 => "DDR3", 0x1a => "DDR4", 0x1b => "LPDDR", 0x1c => "LPDDR2", 0x1d => "LPDDR3", 0x1e => "LPDDR4", 0x22 => "DDR5", 0x23 => "LPDDR5", _ => "",
                }
                .into();
            }
        }
        o += l;
        while o + 1 < b.len() && (b[o] != 0 || b[o + 1] != 0) {
            o += 1;
        }
        o += 2;
        if t == 127 {
            break;
        }
    }
}
