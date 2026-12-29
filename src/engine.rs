//! Background threads. The UI thread never waits on any of this: it receives a
//! message, takes the newest snapshot out of a mutex and repaints.
use crate::sys::cache::{Entry, Files};
use crate::sys::perf::{Perf, PerfSampler};
use crate::sys::procs::{file_info, FileInfo, Proc, Sampler, Static};
use crate::sys::services::{Service, Services};
use crate::sys::users::{self, Session};
use crate::sys::util::*;
use crate::sys::work::{Host, Units};
use crate::sys::{icons, packages};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, Ordering::Relaxed};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::core::BOOL;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::StationsAndDesktops::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_SNAP: u32 = WM_APP + 1;
pub const WM_META: u32 = WM_APP + 2;
pub const WM_JOB: u32 = WM_APP + 3;

/// Icons with a fixed place: the plain one, the gear of service hosts, and what the
/// processes of Edge are (ten for the light theme, ten for the dark one).
pub const ICON_HOST: u32 = 1;
pub const ICON_ROLE: u32 = 2;
/// For windows whose own icon is not known
pub const ICON_WINDOW: u32 = 22;

#[derive(Clone)]
pub struct AppWin {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
    pub hung: bool,
    /// Filled in when the window has told it
    pub icon: Arc<AtomicU32>,
}
pub struct Snap {
    pub procs: Arc<Vec<Proc>>,
    pub wins: Arc<Vec<AppWin>>,
    /// Processes with a visible window
    pub shown: Arc<HashSet<u32>>,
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
    let (wx, wr) = mpsc::channel();
    let _ = std::thread::Builder::new().stack_size(512 << 10).spawn(move || a.sample_loop(tx, wx));
    let c = e.clone();
    let _ = std::thread::Builder::new().stack_size(256 << 10).spawn(move || c.window_icons(wr));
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

    fn sample_loop(self: Arc<Self>, meta: mpsc::Sender<Vec<Arc<Static>>>, faces: mpsc::Sender<Arc<Vec<AppWin>>>) {
        let mut ps = PerfSampler::new();
        let mut procs = Sampler::new();
        let mut units = Units::default();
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
        let mut wins: Arc<Vec<AppWin>> = Arc::new(Vec::new());
        let mut shown = Arc::new(HashSet::new());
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
                let mut v = procs.sample(since[0] / since[2].max(1e-9), since[1] / since[2].max(1e-9), need);
                since = [0.0; 3];
                units.fill(&mut v);
                (perf.cpu.threads, perf.cpu.handles) = v.iter().fold((0, 0), |a, p| (a.0 + p.threads, a.1 + p.handles));
                let fresh: Vec<_> = v.iter().filter(|p| !p.pseudo() && !known.contains(&(p.pid, p.st.create))).map(|p| p.st.clone()).collect();
                if known.len() > v.len() + 512 {
                    known = v.iter().map(|p| (p.pid, p.st.create)).collect();
                }
                known.extend(fresh.iter().map(|s| (s.pid, s.create)));
                if !fresh.is_empty() {
                    let _ = meta.send(fresh);
                }
                let (mut w, p) = app_windows();
                for a in &mut w {
                    if let Some(o) = wins.iter().find(|o| o.hwnd == a.hwnd && o.pid == a.pid) {
                        a.icon = o.icon.clone();
                    }
                }
                (wins, shown) = (Arc::new(w), Arc::new(p));
                let _ = faces.send(wins.clone());
                perf.all = v.iter().fold((0.0, 0.0, 0.0), |a, p| (a.0 + p.mem as f64, a.1 + p.disk, a.2 + p.net));
                listed = Arc::new(v);
            }
            if n == 0 {
                // Names and memory are ready long before GPU/disk/adapter discovery.
                if let Some(Ok((s, l))) = early.take().map(|t| t.join()) {
                    svc = s;
                    services = Arc::new(l);
                }
                self.publish(Snap { procs: listed.clone(), wins: wins.clone(), shown: shown.clone(), services: services.clone(), sessions: sessions.clone(), perf: perf.clone(), rates: false });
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
                self.publish(Snap { procs: listed.clone(), wins: wins.clone(), shown: shown.clone(), services: services.clone(), sessions: sessions.clone(), perf: perf.clone(), rates: true });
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
    /// Asks windows for their icons, which may take as long as they are busy.
    fn window_icons(self: Arc<Self>, rx: mpsc::Receiver<Arc<Vec<AppWin>>>) {
        let mut last: HashMap<isize, isize> = HashMap::new();
        let mut known: HashMap<icons::Pix, u32> = HashMap::new();
        while let Ok(mut wins) = rx.recv() {
            // Those with a fixed place come first.
            while self.icons.lock().unwrap().len() <= ICON_WINDOW as usize {
                std::thread::sleep(Duration::from_millis(5));
            }
            while let Ok(w) = rx.try_recv() {
                wins = w;
            }
            last.retain(|h, _| wins.iter().any(|w| w.hwnd == *h));
            let mut new = false;
            for w in wins.iter() {
                let Some(h) = icons::of_window(HWND(w.hwnd as _)) else { continue };
                if last.get(&w.hwnd) == Some(&(h.0 as isize)) && w.icon.load(Relaxed) != ICON_WINDOW {
                    continue;
                }
                let Some(p) = icons::from_hicon(h, self.icon_px.load(Relaxed)) else { continue };
                last.insert(w.hwnd, h.0 as isize);
                let i = *known.entry(p).or_insert_with_key(|p| self.add_icon(p.clone()));
                new |= w.icon.swap(i, Relaxed) != i;
            }
            if new {
                self.post(WM_META);
            }
        }
    }
    /// Names, icons and security details, in that order so text is right first.
    fn meta_loop(self: Arc<Self>, rx: mpsc::Receiver<Vec<Arc<Static>>>) {
        // SAFETY: this thread lives as long as the program.
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        let px = self.icon_px.load(Relaxed);
        self.add_icon(icons::generic(px).unwrap_or_else(|| vec![0; (px * px) as usize].into()));
        self.add_icon(icons::own(icons::tm::HOST, px).unwrap_or_else(|| vec![0; (px * px) as usize].into()));
        // Loaded once there is an Edge to show them for.
        for _ in 0..20 {
            self.add_icon(vec![0; (px * px) as usize].into());
        }
        self.add_icon(icons::own(icons::tm::WINDOW, px).unwrap_or_else(|| vec![0; (px * px) as usize].into()));
        let mut roles = false;
        let sys = expand("%SystemRoot%").to_lowercase();
        let mut names: HashMap<String, Arc<FileInfo>> = HashMap::new();
        let mut pics: HashMap<String, u32> = HashMap::new();
        // Names from the last run
        let mut apps: HashMap<String, String> = HashMap::new();
        // By app id, what tells its package apart and its logo
        let mut packs: HashMap<String, Option<(String, u32)>> = HashMap::new();
        let mut labels: HashMap<String, (String, bool)> = HashMap::new();
        let mut namer = packages::Apps::new();
        let packaged = |s: &Static| -> Option<Arc<packages::Package>> {
            let low = s.path.to_lowercase();
            if s.path.is_empty() || low.starts_with(&sys) && !low.contains("\\systemapps\\") {
                return None;
            }
            s.package().and_then(packages::Package::open).filter(|p| p.holds(&s.path))
        };
        while let Ok(batch) = rx.recv() {
            let px = self.icon_px.load(Relaxed);
            if !roles && batch.iter().any(|s| s.host == Some(Host::Edge)) {
                roles = true;
                let v = spread(&(0..20).collect::<Vec<i32>>(), |i| icons::own(icons::tm::ROLE + i, px));
                let mut all = self.icons.lock().unwrap();
                for (i, p) in v.into_iter().enumerate() {
                    let slot = &mut all[ICON_ROLE as usize + i];
                    // As in `add_icon`
                    let n = (slot.len() as f64).sqrt() as i32;
                    if let Some(p) = p {
                        *slot = if n == px { p } else { icons::rescale(&p, px, n) };
                    }
                }
            }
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
                    apps.get(&s.path).map(|a| s.was.set(a.clone()));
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
                    let got = spread(part, |s| icons::from_file(&s.path, 0, px));
                    for (s, i) in part.iter().zip(got) {
                        if let Some(f) = &mut files {
                            f.put(&s.path, Entry { info: (*names[&s.path]).clone(), icon: i.clone(), ..Default::default() });
                        }
                        pics.insert(s.path.clone(), i.map_or(0, |i| self.add_icon(i)));
                    }
                    tell(&names, &pics, &apps);
                }
            }
            let ids: Vec<String> = batch.iter().map(|s| namer.as_ref().and_then(|a| a.id(s.pid)).unwrap_or_default()).collect();
            for (s, id) in batch.iter().zip(&ids) {
                let app = namer.as_mut().map_or("", |a| a.name(id));
                let _ = s.app.set(s.name(app));
                if let Some(k) = s.package() {
                    let (display, named) = labels.entry(k.into()).or_insert_with(|| packages::Package::open(k).map_or((String::new(), false), |p| (p.display.clone(), p.named)));
                    let _ = s.label.set(if *named && !app.is_empty() { app.into() } else { display.clone() });
                }
            }
            // Apps have a logo of their own, whatever file runs.
            let new: Vec<&String> = ids.iter().filter(|i| i.contains('!') && !packs.contains_key(*i)).collect::<HashSet<_>>().into_iter().collect();
            let got = spread(&new, |id| {
                let pack = packages::identity(id)?;
                Some((pack, packages::logo(id).and_then(|f| icons::from_png(&f, px))))
            });
            for (id, p) in new.into_iter().zip(got) {
                packs.insert(id.clone(), p.map(|(p, i)| (p, i.map_or(0, |i| self.add_icon(i)))));
            }
            for (s, id) in batch.iter().zip(&ids) {
                let p = packs.get(id).cloned().flatten();
                let _ = s.tile.set(p.is_some() && s.immersive());
                let _ = s.logo.set(p.as_ref().map_or(0, |p| p.1));
                let _ = s.pack.set(p.map_or(String::new(), |p| p.0));
            }
            self.named.store(true, Relaxed);
            if batch.len() > 50 {
                self.post(WM_META);
            }
            for s in &batch {
                s.detail();
            }
            self.post(WM_META);
            if let Some(mut f) = files {
                crate::mark(&format!("all of {} processes known", batch.len()));
                // A program that goes by several names has none to be remembered.
                let mut called: HashMap<&str, Option<&str>> = HashMap::new();
                for s in &batch {
                    let n = s.app.get().map(String::as_str);
                    called.entry(&s.path).and_modify(|o| *o = o.filter(|o| Some(*o) == n)).or_insert(n);
                }
                for (p, n) in called {
                    let n = n.unwrap_or("");
                    if let Some(e) = f.get(p).filter(|e| e.app != n).cloned() {
                        f.put(p, Entry { app: n.into(), ..e });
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

/// Tool windows, those that never get the focus and those that belong to another one
/// on screen are not apps, unless they ask for a place on the taskbar.
pub fn wanted(style: u32, owned: bool) -> bool {
    style & WS_EX_APPWINDOW.0 != 0 || !owned && style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) == 0
}

/// Top-level windows that make their process an "App", and the processes with any
/// window that counts as visible, be it an empty one.
pub fn app_windows() -> (Vec<AppWin>, HashSet<u32>) {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let (out, shown) = unsafe { &mut *(l.0 as *mut (Vec<AppWin>, HashSet<u32>)) };
        unsafe {
            if !IsWindowVisible(h).as_bool() {
                return true.into();
            }
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            shown.insert(pid);
            if !wanted(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32, GetWindow(h, GW_OWNER).is_ok_and(|o| IsWindowVisible(o).as_bool())) {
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
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
            if class == "ApplicationFrameWindow" {
                let Ok(core) = FindWindowExW(Some(h), None, windows::core::w!("Windows.UI.Core.CoreWindow"), None) else { return true.into() };
                GetWindowThreadProcessId(core, Some(&mut pid));
            } else if cloaked != 0 && cloaked != 2 {
                return true.into();
            }
            out.push(AppWin { hwnd: h.0 as isize, pid, title: from_wide(&t[..n as usize]), hung: IsHungAppWindow(h).as_bool(), icon: Arc::new(AtomicU32::new(ICON_WINDOW)) });
        }
        true.into()
    }
    /// Those a program keeps on a desktop of its own count too.
    unsafe extern "system" fn desk(n: windows::core::PCWSTR, l: LPARAM) -> BOOL {
        unsafe {
            if let Ok(d) = OpenDesktopW(n, Default::default(), false, DESKTOP_READOBJECTS.0) {
                let _ = EnumDesktopWindows(Some(d), Some(each), l);
                let _ = CloseDesktop(d);
            }
        }
        true.into()
    }
    let mut v = (Vec::new(), HashSet::new());
    unsafe {
        let l = LPARAM(&mut v as *mut _ as isize);
        if GetProcessWindowStation().and_then(|s| EnumDesktopsW(Some(s), Some(desk), l)).is_err() {
            let _ = EnumWindows(Some(each), l);
        }
    }
    v
}
