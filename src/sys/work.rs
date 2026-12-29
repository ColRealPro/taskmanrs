//! What Edge, Copilot and WebView2 say about their own processes. They publish it
//! as a performance counter whose instances are named
//! `WorkUnit|<number>|<process>|<kind>|<title>`, which is where Task Manager gets
//! the names from; a command line only tells a renderer from a utility.
use super::perf::Counter;
use super::procs::{Proc, Static};
use std::collections::HashMap;
use std::sync::Arc;
use windows::core::{s, w, GUID};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

const WORK_UNIT: GUID = GUID::from_u128(0xdd36a036_c923_4794_b696_70577630b5cf);
const OWNER: u32 = 1;

#[derive(Clone)]
pub struct Unit {
    pub title: String,
    pub kind: Kind,
    /// The program that shows the web page.
    pub app: Option<Arc<Static>>,
}
/// What a process is there for. A process doing several things goes by the first of them.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind {
    Browser,
    Page,
    Other,
    Extension,
    Frame,
    Renderer,
    Plugin,
    Worker,
    Gpu,
    ServiceWorker,
    Utility,
    Crashpad,
}
impl Kind {
    fn new(n: u32) -> Option<Kind> {
        Some(match n {
            1000 => Kind::Browser,
            1005..=1007 | 1022 => Kind::Page,
            1008 | 1009 | 1020 => Kind::Other,
            1001..=1004 | 1010 | 1011 | 1018 => Kind::Extension,
            1012 | 1013 => Kind::Frame,
            1014 => Kind::Renderer,
            1023 | 1024 => Kind::Plugin,
            1015 | 1016 => Kind::Worker,
            1021 => Kind::Gpu,
            1017 => Kind::ServiceWorker,
            1019 => Kind::Utility,
            _ => return None,
        })
    }
    /// Place of its symbol among the ten Task Manager has.
    pub fn symbol(self) -> u32 {
        match self {
            Kind::Browser => 0,
            Kind::Crashpad => 1,
            Kind::Extension => 2,
            Kind::Gpu => 3,
            Kind::Other => 4,
            Kind::Frame => 5,
            Kind::Renderer => 6,
            Kind::Plugin => 7,
            Kind::Page | Kind::Worker | Kind::ServiceWorker => 8,
            Kind::Utility => 9,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Host {
    /// Edge, or Copilot, which is built on it
    Edge,
    WebView,
}
/// The Copilot app is left alone until Windows turns that part of Task Manager on.
fn copilot() -> bool {
    type Query = unsafe extern "system" fn(id: u32, kind: u32, stamp: *mut u64, f: *mut [u32; 3]) -> i32;
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| unsafe {
        // Older versions of Windows have neither this nor the app.
        let Some(f) = GetModuleHandleW(w!("ntdll.dll")).ok().and_then(|m| GetProcAddress(m, s!("RtlQueryFeatureConfiguration"))) else { return false };
        let (query, mut stamp, mut state) = (std::mem::transmute::<unsafe extern "system" fn() -> isize, Query>(f), 0, [0; 3]);
        query(63327867, 1, &mut stamp, &mut state) == 0 && state[1] >> 4 & 3 == 2
    });
    *ON
}
/// Whether Task Manager looks for names of its own for this program's processes.
pub fn host(image: &str) -> Option<Host> {
    let is = |n: &[&str]| n.iter().any(|n| image.eq_ignore_ascii_case(n));
    if is(&["msedgewebview2.exe"]) {
        Some(Host::WebView)
    } else {
        (is(&["msedge.exe", "mscopilot.exe"]) || is(&["copilotapp.exe", "copilotapphost.exe"]) && copilot()).then_some(Host::Edge)
    }
}

/// Process, rank and title from an instance name. A title may hold any character.
pub fn parse(name: &str) -> Option<(u32, (Kind, u32), &str)> {
    let mut p = name.splitn(5, '|');
    if p.next()? != "WorkUnit" {
        return None;
    }
    let n = p.next()?.parse().unwrap_or(u32::MAX);
    let pid = p.next()?.parse().ok().filter(|p| *p != 0)?;
    Some((pid, (Kind::new(p.next()?.parse().ok()?)?, n), p.next().filter(|t| !t.is_empty())?))
}

#[derive(Default)]
pub struct Units(Option<Counter>);

impl Units {
    pub fn fill(&mut self, v: &mut [Proc]) {
        if !v.iter().any(|p| p.st.host.is_some()) {
            self.0 = None;
            return;
        }
        if self.0.is_none() {
            self.0 = Counter::new(WORK_UNIT, OWNER, "*");
        }
        let mut found: HashMap<u32, ((Kind, u32), String, u32)> = HashMap::new();
        let ok = self.0.as_mut().and_then(|c| {
            c.each(|name, owner| {
                let name = String::from_utf16_lossy(name);
                let Some((pid, rank, title)) = parse(&name) else { return };
                let e = found.entry(pid).or_insert_with(|| (rank, title.to_string(), owner as u32));
                if rank < e.0 {
                    *e = (rank, title.to_string(), owner as u32);
                }
            })
        });
        if ok.is_none() {
            // Asked anew the next time
            self.0 = None;
        }
        if found.is_empty() {
            return;
        }
        let of: HashMap<u32, Arc<Static>> = v.iter().filter(|p| !p.pseudo()).map(|p| (p.pid, p.st.clone())).collect();
        for p in v.iter_mut().filter(|p| p.st.host.is_some()) {
            p.unit = found.remove(&p.pid).map(|((kind, _), title, app)| Arc::new(Unit { title, kind, app: of.get(&app).cloned() }));
        }
    }
}
