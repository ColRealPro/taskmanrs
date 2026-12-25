//! Background threads. The UI thread never waits on any of this: it receives a
//! message, takes the newest snapshot out of a mutex and repaints.
use crate::sys::cache::{Entry, Files};
use crate::sys::perf::{Perf, PerfSampler};
use crate::sys::procs::{file_info, FileInfo, Proc, Sampler, Static};
use crate::sys::services::{Service, Services};
use crate::sys::users::{self, Session};
use crate::sys::util::*;
use crate::sys::{icons, packages};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, Ordering::Relaxed};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::core::BOOL;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_SNAP: u32 = WM_APP + 1;
pub const WM_META: u32 = WM_APP + 2;
pub const WM_JOB: u32 = WM_APP + 3;

#[derive(Clone)]
pub struct AppWin {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
    pub hung: bool,
}
pub struct Snap {
    pub procs: Arc<Vec<Proc>>,
    pub wins: Arc<Vec<AppWin>>,
    pub services: Arc<Vec<Service>>,
    pub sessions: Arc<Vec<Session>>,
    pub perf: Perf,
    /// false until two samples exist, i.e. while rates are unknown
    pub rates: bool,
}

pub struct Engine {
    pub snap: Mutex<Option<Box<Snap>>>,
    pub icons: Mutex<Vec<icons::Pix>>,
    pub icon_px: AtomicI32,
    hwnd: AtomicIsize,
    /// ms between samples; 0 = paused
    interval: AtomicU32,
    kick: Mutex<u32>,
    cv: Condvar,
    pub need_users: AtomicBool,
    /// Processes are on screen; listing them is most of the work of a sample.
    pub need_procs: AtomicBool,
    /// The next early sample is for the lists only.
    peek: AtomicBool,
    /// The first processes have their names, as far as they were known before.
    pub named: AtomicBool,
    jobs: Mutex<Vec<Box<dyn FnOnce(&mut crate::app::App) + Send>>>,
}

pub fn start(interval: u32, icon_px: i32) -> Arc<Engine> {
    let e = Arc::new(Engine {
        snap: Mutex::new(None),
        icons: Mutex::new(Vec::new()),
        icon_px: AtomicI32::new(icon_px),
        hwnd: AtomicIsize::new(0),
        interval: AtomicU32::new(interval),
        kick: Mutex::new(0),
        cv: Condvar::new(),
        need_users: AtomicBool::new(false),
        need_procs: AtomicBool::new(true),
        peek: AtomicBool::new(false),
        named: AtomicBool::new(false),
        jobs: Mutex::new(Vec::new()),
    });
    let (tx, rx) = mpsc::channel::<Vec<Arc<Static>>>();
    let a = e.clone();
    let _ = std::thread::Builder::new().stack_size(512 << 10).spawn(move || a.sample_loop(tx));
    let b = e.clone();
    let _ = std::thread::Builder::new().stack_size(512 << 10).spawn(move || b.meta_loop(rx));
    e
}

impl Engine {
    pub fn attach(&self, h: HWND) {
        self.hwnd.store(h.0 as isize, Relaxed);
        if self.snap.lock().unwrap().is_some() {
            self.post(WM_SNAP);
        }
    }
    fn post(&self, m: u32) {
        let h = self.hwnd.load(Relaxed);
        if h != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(h as _)), m, WPARAM(0), LPARAM(0));
            }
        }
    }
    pub fn set_interval(&self, ms: u32) {
        self.interval.store(ms, Relaxed);
        self.cv.notify_all();
    }
    /// New lists right away, without a point of its own in the graphs.
    pub fn peek(&self) {
        self.peek.store(true, Relaxed);
        self.refresh();
    }
    pub fn refresh(&self) {
        *self.kick.lock().unwrap() += 1;
        self.cv.notify_all();
    }
    /// Run `f` on a worker, then `done` on the UI thread.
    pub fn job<T: Send + 'static>(self: &Arc<Self>, f: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&mut crate::app::App, T) + Send + 'static) {
        let e = self.clone();
        let _ = std::thread::Builder::new().stack_size(512 << 10).spawn(move || {
            let v = f();
            e.jobs.lock().unwrap().push(Box::new(move |a| done(a, v)));
            e.post(WM_JOB);
        });
    }
    pub fn post_ui(&self, f: impl FnOnce(&mut crate::app::App) + Send + 'static) {
        self.jobs.lock().unwrap().push(Box::new(f));
        self.post(WM_JOB);
    }
    pub fn ready(&self) -> bool {
        self.snap.lock().unwrap().is_some()
    }
    pub fn take_jobs(&self) -> Vec<Box<dyn FnOnce(&mut crate::app::App) + Send>> {
        std::mem::take(&mut *self.jobs.lock().unwrap())
    }

    fn sample_loop(self: Arc<Self>, meta: mpsc::Sender<Vec<Arc<Static>>>) {
        let mut ps = PerfSampler::new();
        let mut procs = Sampler::new();
        let mut perf = Perf::default();
        crate::sys::perf::statics(&mut perf);
        crate::mark("  machine facts");
        // Overlaps with the first process walk; both are needed for the first frame.
        let early = std::thread::Builder::new().stack_size(256 << 10).spawn(|| {
            let mut s = Services::default();
            let l = s.list();
            (s, l)
        });
        let mut early = early.ok();
        let mut svc = Services::default();
        let mut services = Arc::new(Vec::new());
        let mut sessions = Arc::new(Vec::new());
        let mut known: HashSet<(u32, i64)> = HashSet::new();
        let mut listed = Arc::new(Vec::new());
        let mut wins = Arc::new(Vec::new());
        // Processor time since the last listing: busy and interrupts, times seconds, and seconds.
        let (mut since, mut then, mut away) = ([0.0; 3], Instant::now(), 0u32);
        let (mut full, mut soon) = (Instant::now(), false);
        let mut n = 0u32;
        loop {
            let t0 = Instant::now();
            let kick0 = *self.kick.lock().unwrap();
            let iv = self.interval.load(Relaxed) as u64;
            let part = (self.peek.swap(false, Relaxed) || soon) && n > 2 && (iv == 0 || t0 - full < Duration::from_millis(iv - iv / 10));
            if !part {
                full = t0;
            }
            let (busy, intr) = ps.cpu(&mut perf, !part);
            let dt = (t0 - then).as_secs_f64();
            then = t0;
            since = [since[0] + busy * dt, since[1] + intr * dt, since[2] + dt];
            if !part {
                ps.mem(&mut perf);
            }
            // The rest of the time a look every ten seconds keeps names ready.
            let need = self.need_procs.load(Relaxed);
            // Rates over the time away are followed quickly by current ones.
            soon = need && away > 0;
            let list = need || away % 10 == 9 || n == 0;
            away = if need { 0 } else { away + 1 };
            if list {
                let v = procs.sample(since[0] / since[2].max(1e-9), since[1] / since[2].max(1e-9), need);
                since = [0.0; 3];
                (perf.cpu.threads, perf.cpu.handles) = v.iter().fold((0, 0), |a, p| (a.0 + p.threads, a.1 + p.handles));
                let fresh: Vec<_> = v.iter().filter(|p| !p.pseudo() && !known.contains(&(p.pid, p.st.create))).map(|p| p.st.clone()).collect();
                if known.len() > v.len() + 512 {
                    known = v.iter().map(|p| (p.pid, p.st.create)).collect();
                }
                known.extend(fresh.iter().map(|s| (s.pid, s.create)));
                if !fresh.is_empty() {
                    let _ = meta.send(fresh);
                }
                wins = Arc::new(app_windows());
                perf.all = v.iter().fold((0.0, 0.0, 0.0), |a, p| (a.0 + p.mem as f64, a.1 + p.disk, a.2 + p.net));
                listed = Arc::new(v);
            }
            if n == 0 {
                // Names and memory are ready long before GPU/disk/adapter discovery.
                if let Some(Ok((s, l))) = early.take().map(|t| t.join()) {
                    svc = s;
                    services = Arc::new(l);
                }
                self.publish(Snap { procs: listed.clone(), wins: wins.clone(), services: services.clone(), sessions: sessions.clone(), perf: perf.clone(), rates: false });
            }
            let gpu = if part { list.then(|| ps.gpu_procs(&perf)) } else { ps.rest(&mut perf, list) };
            if let Some(gpu) = gpu {
                // Shared with the window only after the first sample.
                for p in Arc::make_mut(&mut listed) {
                    if let Some(g) = gpu.get(&p.pid) {
                        (p.gpu, p.gpu_engine, p.gpu_ded, p.gpu_sys) = (g.util, g.engine, g.ded, g.shared);
                    }
                }
            }
            if n % 3 == 1 || kick0 != 0 {
                let l = svc.list();
                if *services != l {
                    services = Arc::new(l);
                }
            }
            if self.need_users.load(Relaxed) || n == 0 {
                let l = users::list();
                if *sessions != l {
                    sessions = Arc::new(l);
                }
            }
            perf.ticks += !part as u32;
            if n > 0 {
                self.publish(Snap { procs: listed.clone(), wins: wins.clone(), services: services.clone(), sessions: sessions.clone(), perf: perf.clone(), rates: true });
            }
            n += 1;
            let mut k = self.kick.lock().unwrap();
            while *k == kick0 {
                let iv = if n <= 2 { 250 * n } else { self.interval.load(Relaxed) };
                // The graphs keep their pace whatever comes in between.
                let mut due = (iv != 0).then(|| full + Duration::from_millis(iv as u64));
                if soon {
                    let d = t0 + Duration::from_millis(250);
                    due = Some(due.map_or(d, |x| x.min(d)));
                }
                if let Some(due) = due {
                    let left = due.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    k = self.cv.wait_timeout(k, left).unwrap().0;
                } else {
                    k = self.cv.wait(k).unwrap();
                }
            }
        }
    }
    fn publish(&self, s: Snap) {
        *self.snap.lock().unwrap() = Some(Box::new(s));
        self.post(WM_SNAP);
    }

    pub fn add_icon(&self, p: icons::Pix) -> u32 {
        let mut v = self.icons.lock().unwrap();
        // Loaded while the window was moving to a monitor with another scale.
        let (n, px) = ((p.len() as f64).sqrt() as i32, self.icon_px.load(Relaxed));
        v.push(if n == px { p } else { icons::rescale(&p, n, px) });
        v.len() as u32 - 1
    }
    /// Names, icons and security details, in that order so text is right first.
    fn meta_loop(self: Arc<Self>, rx: mpsc::Receiver<Vec<Arc<Static>>>) {
        // SAFETY: this thread lives as long as the program.
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        let px = self.icon_px.load(Relaxed);
        self.add_icon(icons::generic(px).unwrap_or_else(|| vec![0; (px * px) as usize].into()));
        // Id 1: what service hosts show on the Processes page.
        self.add_icon(icons::own(icons::tm::HOST, px).unwrap_or_else(|| vec![0; (px * px) as usize].into()));
        let sys = expand("%SystemRoot%").to_lowercase();
        let mut names: HashMap<String, Arc<FileInfo>> = HashMap::new();
        let mut pics: HashMap<String, u32> = HashMap::new();
        let mut apps: HashMap<String, String> = HashMap::new();
        let packaged = |s: &Static| -> Option<Arc<packages::Package>> {
            let low = s.path.to_lowercase();
            if s.path.is_empty() || low.starts_with(&sys) && !low.contains("\\systemapps\\") {
                return None;
            }
            s.package().and_then(packages::Package::open)
        };
        while let Ok(batch) = rx.recv() {
            let px = self.icon_px.load(Relaxed);
            // One representative process per distinct image; the rest share its result.
            let mut seen = HashSet::new();
            let all: Vec<&Arc<Static>> = batch.iter().filter(|s| !names.contains_key(&s.path) && seen.insert(s.path.as_str())).collect();
            // Everything running at launch was most likely running last time too.
            let mut files = (batch.len() > 50).then(|| Files::open("processes.bin", px));
            let known: Vec<Option<Entry>> = files.as_ref().map_or(Vec::new(), |f| spread(&all, |s| f.get(&s.path).cloned()));
            for (s, e) in all.iter().zip(known) {
                let Some(e) = e else { continue };
                names.insert(s.path.clone(), Arc::new(e.info));
                pics.insert(s.path.clone(), e.icon.map_or(0, |i| self.add_icon(i)));
                apps.insert(s.path.clone(), e.app);
            }
            let tell = |names: &HashMap<String, Arc<FileInfo>>, pics: &HashMap<String, u32>, apps: &HashMap<String, String>| {
                for s in &batch {
                    names.get(&s.path).map(|n| s.file.set(n.clone()));
                    pics.get(&s.path).map(|i| s.icon.set(*i));
                    apps.get(&s.path).map(|a| s.app.set(a.clone()));
                }
                self.named.store(true, Relaxed);
                // A few new processes are shown once, when all is known.
                if batch.len() > 50 {
                    self.post(WM_META);
                }
            };
            tell(&names, &pics, &apps);
            let todo: Vec<&Arc<Static>> = all.iter().filter(|s| !names.contains_key(&s.path)).copied().collect();
            if files.is_some() {
                crate::mark(&format!("known names and icons: {} of {}, new {:?}", all.len() - todo.len(), all.len(), todo.iter().take(4).map(|s| (&s.path, crate::sys::cache::stamp(&s.path))).collect::<Vec<_>>()));
            }
            if !todo.is_empty() {
                let got = spread(&todo, |s| {
                    let mut fi = file_info(&s.path);
                    if let Some(p) = packaged(s) {
                        let n = p.app_name(&s.path);
                        if !n.is_empty() {
                            fi.desc = n;
                        }
                        if fi.company.is_empty() {
                            fi.company = p.publisher.clone();
                        }
                    }
                    Arc::new(fi)
                });
                names.extend(todo.iter().map(|s| s.path.clone()).zip(got));
                tell(&names, &pics, &apps);
                for part in todo.chunks(32) {
                    let got = spread(part, |s| {
                        let logo = packaged(s).and_then(|p| p.logo(&s.path, px, true)).and_then(|f| icons::from_png(&f, px));
                        logo.or_else(|| icons::from_file(&s.path, 0, px))
                    });
                    for (s, i) in part.iter().zip(got) {
                        if let Some(f) = &mut files {
                            f.put(&s.path, Entry { info: (*names[&s.path]).clone(), icon: i.clone(), ..Default::default() });
                        }
                        pics.insert(s.path.clone(), i.map_or(0, |i| self.add_icon(i)));
                    }
                    tell(&names, &pics, &apps);
                }
            }
            // Without a description of its own a program keeps its file name.
            let start = |s: &&Arc<Static>| if names[&s.path].desc.is_empty() { String::new() } else { packages::start_name(&s.path).unwrap_or_default() };
            apps.extend(todo.iter().map(|s| s.path.clone()).zip(spread(&todo, start)));
            if !todo.is_empty() {
                tell(&names, &pics, &apps);
            }
            for s in &batch {
                s.detail();
            }
            self.post(WM_META);
            if let Some(mut f) = files {
                crate::mark(&format!("all of {} processes known", batch.len()));
                // A shortcut may have been renamed since; that shows from the next launch.
                for s in &all {
                    let n = if todo.iter().any(|t| t.path == s.path) { apps[&s.path].clone() } else { start(s) };
                    if let Some(e) = f.get(&s.path).filter(|e| e.app != n).cloned() {
                        f.put(&s.path, Entry { app: n, ..e });
                    }
                }
                f.save(|p| names.contains_key(p));
            }
            // Processes without a path must not share one name.
            names.remove("");
            pics.remove("");
            apps.remove("");
        }
    }
}
/// Order-preserving map over a few short-lived threads.
pub fn spread<T: Sync, R: Send>(v: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let n = v.len().div_ceil(8).max(1);
    std::thread::scope(|s| {
        let h: Vec<_> = v.chunks(n).map(|c| s.spawn(|| c.iter().map(&f).collect::<Vec<R>>())).collect();
        h.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    })
}

/// Top-level windows that make their process an "App".
pub fn app_windows() -> Vec<AppWin> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let out = unsafe { &mut *(l.0 as *mut Vec<AppWin>) };
        unsafe {
            if !IsWindowVisible(h).as_bool() || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
                return true.into();
            }
            if GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
                return true.into();
            }
            let mut t = [0u16; 260];
            // Reads the title from the kernel, so a hung app cannot stall us.
            let n = InternalGetWindowText(h, &mut t);
            if n == 0 {
                return true.into();
            }
            let mut c = [0u16; 64];
            let cn = GetClassNameW(h, &mut c);
            let class = String::from_utf16_lossy(&c[..cn.max(0) as usize]);
            if matches!(class.as_str(), "Progman" | "Shell_TrayWnd" | "Windows.UI.Core.CoreWindow" | "WorkerW") {
                return true.into();
            }
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
            if class == "ApplicationFrameWindow" {
                let Ok(core) = FindWindowExW(Some(h), None, windows::core::w!("Windows.UI.Core.CoreWindow"), None) else { return true.into() };
                GetWindowThreadProcessId(core, Some(&mut pid));
            } else if cloaked != 0 && cloaked != 2 {
                return true.into();
            }
            out.push(AppWin { hwnd: h.0 as isize, pid, title: from_wide(&t[..n as usize]), hung: IsHungAppWindow(h).as_bool() });
        }
        true.into()
    }
    let mut v = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v
}
