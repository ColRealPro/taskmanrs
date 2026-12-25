//! User preferences, stored under HKCU\Software\taskmanrs.
use crate::sys::util::*;
use windows::Win32::System::Registry::*;

const PATH: &str = "Software\\taskmanrs";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Processes,
    Performance,
    AppHistory,
    Startup,
    Users,
    Details,
    Services,
    Settings,
}
pub const PAGES: [Page; 7] = [Page::Processes, Page::Performance, Page::AppHistory, Page::Startup, Page::Users, Page::Details, Page::Services];
impl Page {
    pub fn title(self) -> &'static str {
        match self {
            Page::Processes => "Processes",
            Page::Performance => "Performance",
            Page::AppHistory => "App history",
            Page::Startup => "Startup apps",
            Page::Users => "Users",
            Page::Details => "Details",
            Page::Services => "Services",
            Page::Settings => "Settings",
        }
    }
}

macro_rules! prefs {
    ($($f:ident: $d:expr,)*) => {
        #[derive(Clone, PartialEq, Debug)]
        pub struct Settings { $(pub $f: u32,)* pub win: [i32; 4], pub cols: Vec<(String, String)> }
        impl Default for Settings {
            fn default() -> Self { Settings { $($f: $d,)* win: [i32::MIN, 0, 0, 0], cols: Vec::new() } }
        }
        impl Settings {
            pub fn load() -> Settings {
                let mut s = Settings::default();
                let Some(k) = Key::open(HKEY_CURRENT_USER, PATH) else { return s };
                $(if let Some(v) = k.u32(stringify!($f)) { s.$f = v; })*
                if let Some((_, b)) = k.bytes("window") {
                    if b.len() == 16 {
                        for i in 0..4 { s.win[i] = i32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()); }
                    }
                }
                for v in k.values() {
                    if let Some(n) = v.strip_prefix("cols2:") { s.cols.push((n.into(), k.str(&v).unwrap_or_default())); }
                }
                s
            }
            pub fn put(&mut self, k: &str, v: u32) {
                $(if k == stringify!($f) { self.$f = v; })*
            }
            pub fn save(&self) {
                let Ok(k) = Key::create(HKEY_CURRENT_USER, PATH) else { return };
                $(let _ = k.set(stringify!($f), REG_DWORD, &self.$f.to_le_bytes());)*
                let w: Vec<u8> = self.win.iter().flat_map(|v| v.to_le_bytes()).collect();
                let _ = k.set("window", REG_BINARY, &w);
                for (n, v) in &self.cols {
                    let b: Vec<u8> = wide(v).iter().flat_map(|c| c.to_le_bytes()).collect();
                    let _ = k.set(&format!("cols2:{n}"), REG_SZ, &b);
                }
            }
        }
    };
}
prefs! {
    // 0 system, 1 light, 2 dark
    theme: 0,
    start_page: 0,
    // 0 high, 1 normal, 2 low, 3 paused
    speed: 1,
    on_top: 0,
    min_on_use: 1,
    hide_min: 0,
    full_name: 0,
    all_history: 1,
    ask_eco: 1,
    dump_abort: 1,
    dump_hv: 0,
    dump_noness: 0,
    dump_user: 0,
    group: 1,
    nav_open: 0,
    maximized: 0,
    mem_pct: 0,
    disk_pct: 0,
    net_pct: 0,
    // 0 overall, 1 logical, 2 numa
    cpu_graph: 0,
    kernel: 0,
    gpu_single: 0,
    side_graphs: 1,
    hist_since_lo: 0,
    hist_since_hi: 0,
}
impl Settings {
    /// Nothing on the settings page differs from its default.
    pub fn is_default(&self) -> bool {
        let f = |s: &Settings| [s.theme, s.start_page, s.speed, s.on_top, s.min_on_use, s.hide_min, s.full_name, s.all_history, s.ask_eco, s.dump_abort, s.dump_hv, s.dump_noness, s.dump_user];
        f(self) == f(&Settings::default())
    }
    pub fn interval(&self) -> u32 {
        [500, 1000, 4000, 0][self.speed.min(3) as usize]
    }
    pub fn page(&self) -> Page {
        PAGES[(self.start_page as usize).min(6)]
    }
    pub fn set_cols(&mut self, n: &str, v: String) {
        match self.cols.iter_mut().find(|c| c.0 == n) {
            Some(c) => c.1 = v,
            None => self.cols.push((n.into(), v)),
        }
    }
    pub fn get_cols(&self, n: &str) -> Option<&str> {
        self.cols.iter().find(|c| c.0 == n).map(|c| c.1.as_str())
    }
}
