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
}

// ---- perflib v2 -----------------------------------------------------------
// The GPU counters (and the names in work.rs) come straight from their providers via
// the consumer API that PDH itself sits on, without loading PDH.

#[link(name = "advapi32")]
extern "system" {
    fn PerfOpenQueryHandle(m: *const u16, h: *mut isize) -> u32;
    fn PerfCloseQueryHandle(h: isize) -> u32;
    fn PerfAddCounters(h: isize, ids: *mut u8, cb: u32) -> u32;
    fn PerfQueryCounterData(h: isize, buf: *mut u8, cb: u32, need: *mut u32) -> u32;
}
#[link(name = "nsi", kind = "raw-dylib")]
extern "system" {
    fn NsiGetAllParameters(store: u32, module: *const [u32; 6], object: u32, key: *const u64, kl: u32, rw: *mut u8, rwl: u32, dy: *mut u8, dyl: u32, st: *mut u8, stl: u32) -> u32;
}
#[link(name = "cfgmgr32", kind = "raw-dylib")]
extern "system" {
    fn CM_Get_Device_Interface_List_SizeW(n: *mut u32, class: *const GUID, dev: *const u16, flags: u32) -> u32;
    fn CM_Get_Device_Interface_ListW(class: *const GUID, dev: *const u16, buf: *mut u16, n: u32, flags: u32) -> u32;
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
    /// Visit (instance name as UTF-16, value).
    pub fn each(&mut self, mut f: impl FnMut(&[u16], u64)) -> Option<()> {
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
    /// Logical processors and cores of the whole machine, as the hypervisor under this Windows counts them.
    pub host: Option<(u32, u32)>,
    /// 0 not capable, 1 in a virtual machine, 2 on the hypervisor, 3 on, 4 off, 5 off but Hyper-V capable, 6 off and not capable
    pub virt: u8,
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
    /// logical processor -> NUMA node
    pub node_of: Vec<u32>,
}
#[derive(Default, Clone)]
pub struct Mem {
    pub total: u64,
    pub installed: u64,
    pub avail: u64,
    /// Everything not available, modified pages included.
    pub used: u64,
    /// `used` without the modified pages.
    pub in_use: u64,
    pub compressed: u64,
    /// Bytes put into compression and bytes they became.
    pub squeezed: (u64, u64),
    pub modified: u64,
    pub standby: u64,
    pub free: u64,
    pub commit: u64,
    pub commit_limit: u64,
    pub paged: u64,
    pub nonpaged: u64,
    pub speed: u32,
    /// "MT/s" or "MHz"
    pub speed_unit: &'static str,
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
    /// "SSD"
    pub base: &'static str,
    /// "SSD (NVMe)"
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
    node: u32,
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
    last_procs: Instant,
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
            last_procs: Instant::now(),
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
    /// Between two points of the graphs nothing is `show`n.
    pub fn cpu(&mut self, p: &mut Perf, show: bool) -> (f64, f64) {
        let now = self.cpu_times();
        let first = self.prev.len() != now.len();
        if first {
            self.prev = now.clone();
        }
        let c = &mut p.cpu;
        if c.per.len() != now.len() {
            c.per = vec![Default::default(); now.len()];
        }
        let (mut all, mut busy, mut kern, mut intr) = (0.0, 0.0, 0.0, 0.0);
        for (i, (a, b)) in self.prev.iter().zip(&now).enumerate() {
            let tot = ((b.kernel - a.kernel) + (b.user - a.user)) as f64;
            if tot <= 0.0 {
                if !first && show {
                    c.per[i].0.push(0.0);
                    c.per[i].1.push(0.0);
                }
                continue;
            }
            let idle = (b.idle - a.idle) as f64;
            let (bu, ke) = (tot - idle, (b.kernel - a.kernel) as f64 - idle);
            all += tot;
            busy += bu;
            kern += ke;
            intr += (b.dpc - a.dpc + b.isr - a.isr) as f64;
            if !show {
                continue;
            }
            c.per[i].0.push((bu / tot).clamp(0.0, 1.0) as f32 * 100.0);
            c.per[i].1.push((ke / tot).clamp(0.0, 1.0) as f32 * 100.0);
        }
        let [busy, kern, intr] = [busy, kern, intr].map(|v| if all > 0.0 { f64::clamp(v / all, 0.0, 1.0) } else { 0.0 });
        self.prev = now;
        if !first && show {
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
        let m = &mut p.mem;
        let mut pi = PERFORMANCE_INFORMATION { cb: size_of::<PERFORMANCE_INFORMATION>() as u32, ..Default::default() };
        unsafe {
            let _ = GetPerformanceInfo(&mut pi, pi.cb);
        }
        // {boot, now, ...}: counts time asleep, like Task Manager's Up time.
        if let Some(t) = sys::<[i64; 6]>(3) {
            p.cpu.uptime = ((t[1] - t[0]).max(0) / 10_000_000) as u64;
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
        // {total, available, resident available, committed, shared committed, limit, peak} in bytes
        if let Some(b) = sys::<[u64; 7]>(182) {
            (m.total, m.avail, m.commit, m.commit_limit) = (b[0], b[1], b[3], b[5]);
        }
        m.used = m.total.saturating_sub(m.avail);
        m.in_use = m.total.saturating_sub(m.modified + m.standby + m.free);
        #[repr(C)]
        struct Store {
            ver: u32,
            class: u32,
            data: *mut [u64; 6],
            len: u32,
        }
        // {version | pid, working set, bytes compressed, bytes stored, ...}
        let mut d = [4u64, 0, 0, 0, 0, 0];
        let mut q = Store { ver: 1, class: 22, data: &mut d, len: 0x30 };
        let mut l = 0;
        if unsafe { NtQuerySystemInformation(109, &mut q as *mut _ as _, size_of::<Store>() as u32, &mut l) } >= 0 {
            m.compressed = d[1].min(m.in_use);
            m.squeezed = (d[2], d[3]);
        }
        m.hist.push(m.used as f32);
    }

    /// With `procs`, also what each process makes of the GPUs.
    pub fn rest(&mut self, p: &mut Perf, procs: bool) -> Option<HashMap<u32, ProcGpu>> {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f64().max(0.001);
        self.last = now;
        self.n += 1;
        speed(&mut p.cpu);
        self.disk(p);
        self.net(p, dt);
        self.gpu(p, dt);
        procs.then(|| self.gpu_procs(p))
    }

    // ---- disks ------------------------------------------------------------

    fn enum_disks(&mut self, p: &mut Perf) {
        use windows::Win32::Storage::FileSystem::*;
        const VOL_EXTENTS: u32 = 0x0056_0000;
        // (disk, offset, length, letter or folder)
        let mut vols: Vec<(u32, u64, u64, Vec<String>)> = Vec::new();
        let mut name = [0u16; 64];
        let find = unsafe { FindFirstVolumeW(&mut name) };
        let mut more = find.is_ok();
        while more {
            let v = from_wide(&name);
            if let Some(h) = open_dev(v.trim_end_matches('\\')) {
                let mut b = [0u64; 128];
                if ioctl(h.0, VOL_EXTENTS, &[], b.as_mut_ptr() as _, 1024).is_some() {
                    let mut at = [0u16; 1024];
                    let w = wide(&v);
                    let _ = unsafe { GetVolumePathNamesForVolumeNameW(PCWSTR(w.as_ptr()), Some(&mut at), &mut 0) };
                    let at: Vec<String> = at.split(|c| *c == 0).take_while(|s| !s.is_empty()).map(String::from_utf16_lossy).collect();
                    for k in 0..(b[0] as u32 as usize).min(41) {
                        vols.push((b[1 + k * 3] as u32, b[2 + k * 3], b[3 + k * 3], at.clone()));
                    }
                }
            }
            more = find.as_ref().is_ok_and(|f| unsafe { FindNextVolumeW(*f, &mut name) }.is_ok());
        }
        if let Ok(f) = find {
            let _ = unsafe { FindVolumeClose(f) };
        }
        vols.sort_by_key(|v| (v.0, v.1));
        let sysdrive = expand("%SystemDrive%");
        let pagefiles: Vec<String> = Key::open(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Memory Management")
            .map(|k| k.multi("PagingFiles").into_iter().chain(k.multi("ExistingPageFiles").into_iter().take(1)).collect())
            .unwrap_or_default();
        let pagefiles: Vec<String> = pagefiles.iter().filter_map(|s| s.trim_start_matches("\\??\\").get(..2).map(|s| s.to_uppercase())).collect();
        let mut names = None;
        let mut out: Vec<Disk> = Vec::new();
        for i in 0..64u32 {
            let Some(h) = open_dev(&format!("\\\\.\\PhysicalDrive{i}")) else {
                self.disks.remove(&i);
                if i > 32 && !vols.iter().any(|v| v.0 >= i) {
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
                let bus = disk_ident(&h, &mut d, g[1] as u32);
                // A mounted disk image
                if bus == 15 {
                    continue;
                }
                if let Some(n) = names.get_or_insert_with(disk_names).get(&i) {
                    d.model = n.clone();
                }
            }
            let on = || vols.iter().filter(|v| v.0 == i);
            d.letters = on().flat_map(|v| &v.3).filter(|l| l.len() <= 3).map(|l| l.trim_end_matches('\\').to_string()).collect();
            if d.letters.is_empty() {
                d.letters.extend(on().flat_map(|v| &v.3).next_back().cloned());
            }
            d.formatted = on().map(|v| v.2).sum();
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
                d.resp = response(c.reads.wrapping_sub(o.reads), (c.read_t - o.read_t) + (c.write_t - o.write_t));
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
            n.up = r.OperStatus == IfOperStatusUp && r.MediaConnectState == MediaConnectStateConnected;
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

    fn gpu(&mut self, p: &mut Perf, dt: f64) {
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
            for e in g.engines.iter_mut() {
                // Many engines are never used at all; those are only looked at now and then.
                if e.last == 1 && self.n % 5 != 0 {
                    e.hist.push(0.0);
                    continue;
                }
                let mut q = D3DKMT_QUERYSTATISTICS { Type: D3DKMT_QUERYSTATISTICS_NODE, AdapterLuid: luid, ..Default::default() };
                q.Anonymous.QueryNode.NodeId = e.node;
                unsafe {
                    if D3DKMTQueryStatistics(&raw mut q) != STATUS_SUCCESS {
                        continue;
                    }
                    let n = &q.QueryResult.NodeInformation;
                    let t = n.GlobalInformation.RunningTime + n.SystemInformation.RunningTime;
                    if e.last != 0 {
                        // The first use of an engine may lie a few samples back.
                        let ran = if e.last > 1 { t.saturating_sub(e.last) } else { 0 };
                        e.util = (ran as f64 / (dt * 1e7) * 100.0).min(100.0) as f32;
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
                    if D3DKMTQueryStatistics(&raw mut q) == STATUS_SUCCESS {
                        let r = q.QueryResult.SegmentInformation.BytesResident;
                        if *ap { sh += r } else { ded += r }
                    }
                }
            }
            (g.ded, g.shared) = (ded, sh);
            unsafe {
                let mut t = D3DKMT_ADAPTER_PERFDATA::default();
                let mut q = D3DKMT_QUERYADAPTERINFO { hAdapter: g.handle, Type: KMTQUERYADAPTERINFOTYPE(62), pPrivateDriverData: &mut t as *mut _ as _, PrivateDriverDataSize: size_of_val(&t) as u32 };
                g.temp = (D3DKMTQueryAdapterInfo(&mut q) == STATUS_SUCCESS && t.Temperature > 0).then_some(degrees(t.Temperature));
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
    }
    pub fn gpu_procs(&mut self, p: &Perf) -> HashMap<u32, ProcGpu> {
        let now = Instant::now();
        let dt = (now - self.last_procs).as_secs_f64().max(0.001);
        self.last_procs = now;
        let mut out: HashMap<u32, ProcGpu> = HashMap::new();
        let mut cur = HashMap::with_capacity(self.eng_prev.len() + 16);
        let idx = |luid: u64, node: u32| p.gpus.iter().find(|g| g.luid == luid).and_then(|g| Some((g.index as u8, g.engines.iter().position(|e| e.node == node)? as u8)));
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
                        e.engine = idx(luid, k.2);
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

/// Milliseconds over the last interval. Reads and writes are timed together but
/// Task Manager divides by the reads alone, and not at all when there were none.
pub fn response(reads: u32, t: i64) -> f32 {
    (t.max(0) as f64 / 1e4 / reads.max(1) as f64) as f32
}
/// Tenths of a degree; some AMD drivers report thousandths.
pub fn degrees(t: u32) -> u32 {
    if t / 10 >= 1000 { t / 1000 } else { t / 10 }
}

/// Mean clock of all processors, and the highest nominal one.
fn speed(c: &mut Cpu) {
    use windows::Win32::System::Power::*;
    // {number, max, current, limit, ...} in MHz
    let mut b = vec![[0u32; 6]; c.logical.max(1) as usize];
    let n = (b.len() * 24) as u32;
    if unsafe { CallNtPowerInformation(ProcessorInformation, None, 0, Some(b.as_mut_ptr() as _), n) } == STATUS_SUCCESS {
        // Only this processor group is filled in.
        b.retain(|p| p[1] > 0);
        c.ghz = b.iter().map(|p| p[2] as f32).sum::<f32>() / b.len().max(1) as f32 / 1000.0;
        c.base_ghz = b.iter().map(|p| p[1]).max().unwrap_or(0) as f32 / 1000.0;
    }
}

/// Fills in the model and type of a disk, returns its bus.
fn disk_ident(h: &Handle, d: &mut Disk, media: u32) -> u32 {
    const QUERY: u32 = 0x002D_1400;
    let mut b = [0u64; 128];
    let p = b.as_mut_ptr() as *mut u8;
    let mut bus = 0u32;
    if ioctl(h.0, QUERY, &[0u8; 12], p, 1024).is_some() {
        let raw = unsafe { std::slice::from_raw_parts(p, 1024) };
        let u = |o: usize| u32::from_le_bytes(raw[o..o + 4].try_into().unwrap()) as usize;
        bus = u(28) as u32;
        let s = |o: usize| {
            if o == 0 || o >= 1024 {
                return String::new();
            }
            let e = raw[o..].iter().position(|&c| c == 0).unwrap_or(0);
            String::from_utf8_lossy(&raw[o..o + e]).trim().to_string()
        };
        d.model = format!("{} {}", s(u(12)), s(u(16))).trim().to_string();
    }
    let mut q = [0u8; 12];
    q[0] = 7;
    let mut pen = [0u32; 3];
    let seek = ioctl(h.0, QUERY, &q, pen.as_mut_ptr() as _, 12).is_none_or(|_| pen[2] & 0xff != 0);
    let mut hot = [0u8; 8];
    let removable = ioctl(h.0, 0x002D_0C14, &[], hot.as_mut_ptr(), 8).is_some() && hot[4] != 0 && hot[6] != 0;
    let name = match bus {
        0 => "", 1 => "SCSI", 2 => "ATAPI", 3 => "ATA", 4 => "1394", 5 => "SSA", 6 => "Fibre Channel", 7 => "USB", 8 => "RAID", 9 => "iSCSI", 10 => "SAS", 11 => "SATA",
        12 => "SD", 13 => "MMC", 14 | 15 => "Virtual", 16 => "Spaces", 17 => "NVMe", 18 => "SCM", 19 => "UFS", _ => "Unknown",
    };
    d.base = match bus {
        _ if removable => "Removable",
        18 => "Persistent Memory",
        7 => "USB",
        12 => "SD",
        // Anything but fixed media
        _ if media != 12 => "Unknown",
        _ if seek => "HDD",
        _ => "SSD",
    };
    d.kind = if name.is_empty() || d.base == "Unknown" { d.base.into() } else { format!("{} ({name})", d.base) };
    bus
}

/// Disk number -> the name Device Manager shows.
fn disk_names() -> HashMap<u32, String> {
    const DISK: GUID = GUID::from_u128(0x53f56307_b6bf_11d0_94f2_00a0c91efb8b);
    let mut out = HashMap::new();
    let mut n = 0;
    let mut b = Vec::new();
    unsafe {
        if CM_Get_Device_Interface_List_SizeW(&mut n, &DISK, std::ptr::null(), 0) != 0 {
            return out;
        }
        b.resize(n as usize, 0u16);
        if CM_Get_Device_Interface_ListW(&DISK, std::ptr::null(), b.as_mut_ptr(), n, 0) != 0 {
            return out;
        }
    }
    for path in b.split(|c| *c == 0).filter(|p| !p.is_empty()).map(String::from_utf16_lossy) {
        // {device type, number, partition}
        let mut num = [0u32; 3];
        if open_dev(&path).and_then(|h| ioctl(h.0, 0x002D_1080, &[], num.as_mut_ptr() as _, 12)).is_none() {
            continue;
        }
        // \\?\scsi#disk&ven_x#5&1#{class}
        let id = path.trim_start_matches("\\\\?\\").rsplit_once('#').map_or("", |p| p.0).replace('#', "\\");
        let key = Key::open(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, &format!("SYSTEM\\CurrentControlSet\\Enum\\{id}"));
        if let Some(s) = key.and_then(|k| k.str("FriendlyName").or_else(|| k.str("DeviceDesc"))) {
            out.insert(num[1], s.rsplit(';').next().unwrap_or(&s).trim().to_string());
        }
    }
    out
}

/// How good an IPv6 address is for showing; temporary ones never are.
pub fn v6_rank(ip: &std::net::Ipv6Addr, prefix: i32, suffix: i32) -> u32 {
    let base = match ip.segments()[0] & 0xffc0 {
        0xfe80 => 10,
        0xfec0 => 30,
        _ => 50,
    };
    // Prefix from the router (or the well-known one), suffix from the hardware address.
    let ll = suffix == 4 && prefix == if base == 10 { 2 } else { 4 };
    if suffix == 5 { 0 } else { base + if ll { 10 } else { 0 } }
}

/// NDIS marks the adapters no user interface should list.
fn hidden(luid: u64) -> bool {
    const NDIS: [u32; 6] = [0x18, 1, 0xeb00_4a11, 0x11d4_9b1a, 0x5000_2391, 0xbc59_7704];
    let mut b = [0u32; 0x111];
    unsafe { NsiGetAllParameters(1, &NDIS, 0, &luid, 8, b.as_mut_ptr() as _, 0x444, std::ptr::null_mut(), 0, std::ptr::null_mut(), 0) == 0 && b[0x110] == 1 }
}

fn enum_nets(p: &mut Perf) {
    use windows::Win32::NetworkManagement::IpHelper::*;
    use windows::Win32::NetworkManagement::Ndis::*;
    use windows::Win32::Networking::WinSock::*;
    let mut buf = vec![0u64; 4096];
    let mut l = (buf.len() * 8) as u32;
    let fl = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let ndis = |luid: u64| unsafe {
        let mut r = MIB_IF_ROW2 { InterfaceLuid: NET_LUID_LH { Value: luid }, ..Default::default() };
        (GetIfEntry2(&mut r) == NO_ERROR).then_some((r.PhysicalMediumType.0, r.OperStatus == IfOperStatusUp && r.MediaConnectState == MediaConnectStateConnected))
    };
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
            // PPP, loopback, tunnel, virtual
            if matches!(x.IfType, 23 | 24 | 53 | 131) || hidden(x.Luid.Value) {
                continue;
            }
            let Some((medium, true)) = ndis(x.Luid.Value) else { continue };
            let mut n = known.cloned().unwrap_or_default();
            n.luid = x.Luid.Value;
            n.alias = from_pw(x.FriendlyName);
            n.adapter = from_pw(x.Description);
            n.dns = from_pw(x.DnsSuffix);
            n.title = match medium {
                1 | 9 => "Wi-Fi",
                8 | 12 => "Mobile",
                10 => "Bluetooth",
                _ => "Ethernet",
            }
            .into();
            n.ctype = if medium == 10 { "Bluetooth PAN".into() } else { n.title.clone() };
            n.up = true;
            (n.ipv4, n.ipv6) = (String::new(), String::new());
            let mut u = x.FirstUnicastAddress;
            let mut best = 0;
            while !u.is_null() {
                let a = &*u;
                u = a.Next;
                let sa = a.Address.lpSockaddr;
                if a.DadState != IpDadStatePreferred {
                    continue;
                }
                match (*sa).sa_family {
                    AF_INET => {
                        let b = (*(sa as *const SOCKADDR_IN)).sin_addr.S_un.S_un_b;
                        n.ipv4 = format!("{}.{}.{}.{}", b.s_b1, b.s_b2, b.s_b3, b.s_b4);
                    }
                    AF_INET6 => {
                        let s6 = &*(sa as *const SOCKADDR_IN6);
                        let ip = std::net::Ipv6Addr::from(s6.sin6_addr.u.Byte);
                        let k = v6_rank(&ip, a.PrefixOrigin.0, a.SuffixOrigin.0);
                        if k > best {
                            best = k;
                            let z = s6.Anonymous.sin6_scope_id;
                            n.ipv6 = if z != 0 { format!("{ip}%{z}") } else { ip.to_string() };
                        }
                    }
                    _ => {}
                }
            }
            if n.title == "Wi-Fi" {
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
                0 => "Unknown", 1 => "FHSS", 3 => "Infrared baseband", 4 => "802.11a", 2 | 5 => "802.11b", 6 => "802.11g", 7 => "802.11n", 8 => "802.11ac", 9 => "802.11ad",
                10 => "802.11ax", 11 => "802.11be", _ => "Vendor specific",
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
        let compute_only = ty >> 10 & 1 != 0 && ty & 2 == 0;
        if ty & 4 != 0 || (ty & 1 == 0 && !compute_only) {
            continue;
        }
        let mut st = D3DKMT_QUERYSTATISTICS { Type: D3DKMT_QUERYSTATISTICS_ADAPTER, AdapterLuid: a.AdapterLuid, ..Default::default() };
        if unsafe { D3DKMTQueryStatistics(&raw mut st) } != STATUS_SUCCESS {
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
            let ok = unsafe { D3DKMTQueryStatistics(&raw mut s) } == STATUS_SUCCESS;
            g.segs.push(!ok || unsafe { s.QueryResult.SegmentInformation.Aperture != 0 });
        }
        g.reserved = vram_gap(g.ded_total);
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
                    7 => "Legacy Overlay".into(),
                    8 => "Crypto".into(),
                    9 => "Video Codec".into(),
                    _ => from_wide(&f),
                };
            }
            if name.is_empty() {
                name = format!("Engine {i}");
            }
            let mut s = D3DKMT_QUERYSTATISTICS { Type: D3DKMT_QUERYSTATISTICS_NODE, AdapterLuid: a.AdapterLuid, ..Default::default() };
            s.Anonymous.QueryNode.NodeId = i;
            let last = unsafe { if D3DKMTQueryStatistics(&raw mut s) == STATUS_SUCCESS { s.QueryResult.NodeInformation.GlobalInformation.RunningTime } else { 0 } };
            g.engines.push(Engine { name, node: i, last, ..Default::default() });
        }
        order_engines(&mut g.engines);
        g.engines.iter_mut().for_each(|e| e.last = 0);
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
                    }
                }
            }
        }
        out.push(g);
    }
    out
}

/// What is missing up to the size printed on the box: the next multiple of a
/// step near a tenth of the memory, 512 MB at most.
pub fn vram_gap(v: u64) -> u64 {
    let step = (v / 10).next_power_of_two().min(512 << 20);
    v.next_multiple_of(step) - v
}

/// The engines worth a chart come first, each the busiest of its name; further
/// ones of a name are numbered from 2.
fn order_engines(v: &mut Vec<Engine>) {
    for want in ["Video Decode", "Neural", "Video Encode", "Copy", "3D"] {
        let mut top: Option<usize> = None;
        for (i, e) in v.iter().enumerate() {
            if e.name == want && top.is_none_or(|t| e.last > v[t].last) {
                top = Some(i);
            }
        }
        if let Some(i) = top {
            let e = v.remove(i);
            v.insert(0, e);
        }
    }
    let mut seen: HashMap<String, u32> = HashMap::new();
    for e in v {
        let c = seen.entry(e.name.clone()).or_default();
        *c += 1;
        if *c > 1 {
            e.name = format!("{} {c}", e.name);
        }
    }
}

/// See `Cpu::virt`.
fn virt_state() -> u8 {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::__cpuid;
        use windows::Win32::System::Threading::*;
        let has = |f| unsafe { IsProcessorFeaturePresent(f) }.as_bool();
        let id = __cpuid(1);
        if id.ecx >> 31 & 1 == 1 {
            let h = __cpuid(0x4000_0000);
            let ms = [h.ebx, h.ecx, h.edx] == [0x7263_694d, 0x666f_736f, 0x7648_2074];
            // Only the root partition may create others.
            return if ms && __cpuid(0x4000_0003).ebx & 1 == 1 { 2 } else { 1 };
        }
        let intel = __cpuid(0).ebx == 0x756e_6547;
        if if intel { id.ecx >> 5 & 1 } else { __cpuid(0x8000_0001).ecx >> 2 & 1 } == 0 {
            return 0;
        }
        if has(PF_VIRT_FIRMWARE_ENABLED) {
            return 3;
        }
        if has(PF_SECOND_LEVEL_ADDRESS_TRANSLATION) && has(PF_NX_ENABLED) { 5 } else { 6 }
    }
    #[cfg(not(target_arch = "x86_64"))]
    3
}

/// One-off machine facts. Everything here is cheap (<2 ms total).
#[allow(non_upper_case_globals)]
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
            while o + 8 <= l as usize {
                // Most records are shorter than the type, the last one too.
                let mut i = SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX::default();
                let n = ((base.add(o + 4) as *const u32).read_unaligned() as usize).min(l as usize - o);
                if n < 8 {
                    break;
                }
                std::ptr::copy_nonoverlapping(base.add(o), &raw mut i as *mut u8, n.min(size_of_val(&i)));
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
                o += n;
            }
        }
        c.logical = GetActiveProcessorCount(ALL_PROCESSOR_GROUPS);
        speed(c);
        for g in 0..GetActiveProcessorGroupCount() {
            for i in 0..GetActiveProcessorCount(g) {
                c.node_of.push(c.nodes.iter().find(|n| n.1 == g && n.2 >> i & 1 == 1).map_or(0, |n| n.0));
            }
        }
        c.virt = virt_state();
        if c.virt == 2 {
            // {logical, cores}
            c.host = sys::<[u32; 2]>(0x87).map(|h| (h[0], h[1])).filter(|h| h.0 > 0 && h.1 > 0);
        }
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
    let ver = b.get(1..3).map_or((0, 0), |v| (v[0], v[1]));
    m.speed_unit = if ver >= (3, 1) { "MT/s" } else { "MHz" };
    let mut o = 8;
    while o + 4 <= b.len() {
        let (t, l) = (b[o], b[o + 1] as usize);
        if l < 4 {
            break;
        }
        // Not the read-only kinds, ROM to EPROM
        if t == 17 && l >= 0x17 && o + l <= b.len() && !(8..=12).contains(&b[o + 0x12]) {
            let s = &b[o..o + l];
            let w = |i: usize| u16::from_le_bytes([s[i], s[i + 1]]) as u32;
            let (mut size, mut sp) = (w(0x0c) as u64, w(0x15));
            if size == 0xffff || sp == 0 {
                size = 0;
            }
            if size > 0 {
                let big = if ver >= (2, 7) && l >= 0x22 { w(0x1c) as u64 | (w(0x1e) as u64) << 16 } else { 0 };
                if ver >= (2, 7) && l >= 0x22 {
                    sp = w(0x20);
                }
                size = if big > 0 { big << 20 } else if size & 0x8000 != 0 { (size & 0x7fff) << 10 } else { size << 20 };
            }
            m.slots += 1;
            m.slot_info.push((size, sp));
            if size > 0 {
                m.used_slots += 1;
                m.speed = sp;
                m.form = match s[0x0e] {
                    1 => "Other", 2 => "Unknown", 3 => "SIMM", 4 => "SIP", 5 => "Chip", 6 => "DIP", 7 => "ZIP", 8 => "Proprietary Card", 9 => "DIMM", 10 => "TSOP", 11 => "Row of chips",
                    12 => "RIMM", 13 => "SODIMM", 14 => "SRIMM", 15 => "FB-DIMM", 16 => "Die", 17 => "CAMM", _ => "",
                }
                .into();
                m.kind = match s[0x12] {
                    1 => "Other", 2 => "Unknown", 3 => "DRAM", 4 => "EDRAM", 5 => "VRAM", 6 => "SRAM", 7 => "RAM", 13 => "CDRAM", 14 => "3DRAM", 15 => "SDRAM", 16 => "SGRAM", 17 => "RDRAM",
                    18 => "DDR", 19 => "DDR2", 20 => "DDR2 FB-DIMM", 21..=23 => "Reserved", 24 => "DDR3", 25 => "FBD2", 26 => "DDR4", 27 => "LPDDR", 28 => "LPDDR2", 29 => "LPDDR3", 30 => "LPDDR4",
                    31 => "Logical non-volatile device", 32 => "HBM", 33 => "HBM2", 34 => "DDR5", 35 => "LPDDR5", 36 => "HBM3", _ => "",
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
