//! Packaged (MSIX/UWP) app metadata read straight from the package manifest.
use super::util::*;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Arc;
use windows::core::{IUnknown, Interface, BOOL, GUID, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::Packaging::Appx::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::*;

pub struct Package {
    pub full: String,
    pub dir: String,
    pub display: String,
    pub publisher: String,
    /// The display name depends on the language.
    pub named: bool,
    manifest: String,
}

fn attr(tag: &str, k: &str) -> Option<String> {
    let mut s = tag;
    while let Some(i) = s.find(k) {
        let r = &s[i + k.len()..];
        let pre = s[..i].chars().last();
        if r.starts_with("=\"") && pre.is_some_and(|c| c.is_whitespace()) {
            return r[2..].split('"').next().map(|v| v.replace("&amp;", "&").replace("&quot;", "\""));
        }
        s = r;
    }
    None
}
fn elem(x: &str, n: &str) -> Option<String> {
    let i = x.find(&format!("<{n}>"))? + n.len() + 2;
    x[i..].split('<').next().map(|v| v.trim().replace("&amp;", "&"))
}

impl Package {
    pub fn open(full: &str) -> Option<Arc<Package>> {
        let w = wide(full);
        let mut l = 0;
        unsafe {
            let _ = GetPackagePathByFullName(PCWSTR(w.as_ptr()), &mut l, None);
            let mut b = vec![0u16; l as usize + 1];
            if GetPackagePathByFullName(PCWSTR(w.as_ptr()), &mut l, Some(PWSTR(b.as_mut_ptr()))) != ERROR_SUCCESS {
                return None;
            }
            let dir = from_wide(&b);
            let manifest = std::fs::read_to_string(format!("{dir}\\AppxManifest.xml")).ok()?;
            let mut p = Package { full: full.into(), dir, display: String::new(), publisher: String::new(), named: false, manifest };
            let props = p.manifest.split("<Properties").nth(1).and_then(|s| s.split("</Properties").next()).unwrap_or("").to_string();
            let name = elem(&props, "DisplayName").unwrap_or_default();
            p.named = name.starts_with("ms-resource:");
            p.display = p.res(&name);
            p.publisher = p.res(&elem(&props, "PublisherDisplayName").unwrap_or_default());
            Some(Arc::new(p))
        }
    }
    /// Whether the program is a part of this package. Others, WebView2 for one, run
    /// under the identity of the package that started them.
    pub fn holds(&self, exe: &str) -> bool {
        let w = wide(&self.full);
        let mut b = [0u16; 1024];
        let mut l = b.len() as u32;
        // Where the files are, which for a package around a classic program is not where its manifest is.
        let r = unsafe { GetPackagePathByFullName2(PCWSTR(w.as_ptr()), PackagePathType_Effective, &mut l, Some(PWSTR(b.as_mut_ptr()))) };
        let dir = if r == ERROR_SUCCESS { from_wide(&b) } else { self.dir.clone() };
        let (dir, exe) = (dir.trim_end_matches('\\').to_lowercase(), exe.to_lowercase());
        !dir.is_empty() && exe.strip_prefix(&dir).is_some_and(|r| r.starts_with('\\'))
    }
    fn identity(&self) -> &str {
        self.full.split('_').next().unwrap_or("")
    }
    fn res(&self, s: &str) -> String {
        let Some(r) = s.strip_prefix("ms-resource:") else { return s.to_string() };
        let id = self.identity();
        let tries = if let Some(r) = r.strip_prefix("//") {
            let r = r.trim_start_matches('/');
            vec![if r.starts_with(id) { format!("ms-resource://{r}") } else { format!("ms-resource://{id}/{r}") }]
        } else if r.starts_with('/') || r.contains('/') {
            vec![format!("ms-resource://{id}/{}", r.trim_start_matches('/')), format!("ms-resource://{id}/Resources/{}", r.trim_start_matches('/'))]
        } else {
            vec![format!("ms-resource://{id}/Resources/{r}"), format!("ms-resource://{id}/{r}")]
        };
        for t in tries {
            let q = format!("@{{{}?{}}}", self.full, t);
            let v = indirect(&q);
            if v != q && !v.is_empty() {
                return v;
            }
        }
        String::new()
    }
    fn apps(&self) -> impl Iterator<Item = &str> {
        self.manifest.split("<Application ").skip(1).map(|a| a.split("</Application>").next().unwrap_or(a))
    }
    /// How many of its apps the Start menu lists.
    fn listed(&self) -> usize {
        self.apps().filter(|a| a.split("VisualElements").nth(1).and_then(|v| attr(v.split('>').next()?, "AppListEntry")).as_deref() != Some("none")).count()
    }
    fn app(&self, exe: &str) -> Option<&str> {
        let mut first = None;
        for a in self.apps() {
            first.get_or_insert(a);
            if attr(&format!(" {}", a.split('>').next().unwrap_or("")), "Executable").is_some_and(|e| {
                let e = e.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
                !e.is_empty() && e == exe.rsplit('\\').next().unwrap_or("").to_ascii_lowercase()
            }) {
                return Some(a);
            }
        }
        first
    }
    /// App tile name for the process image, falling back to the package name.
    pub fn app_name(&self, exe: &str) -> String {
        let n = self.app(exe).and_then(|a| a.split("VisualElements").nth(1)).and_then(|v| attr(v, "DisplayName")).map(|s| self.res(&s)).unwrap_or_default();
        if n.is_empty() { self.display.clone() } else { n }
    }
    pub fn app_id(&self, exe: &str) -> Option<String> {
        attr(&format!(" {}", self.app(exe)?.split('>').next()?), "Id")
    }
    /// (display name, executable path) of a startup task by id.
    pub fn startup_task(&self, id: &str) -> Option<(String, String)> {
        for e in self.manifest.split("Extension ").skip(1) {
            let head = format!(" {}", e.split('>').next().unwrap_or(""));
            if !attr(&head, "Category").is_some_and(|c| c == "windows.startupTask") {
                continue;
            }
            let t = format!(" {}", e.split("StartupTask ").nth(1)?.split('>').next()?);
            if attr(&t, "TaskId").as_deref() != Some(id) {
                continue;
            }
            let exe = attr(&head, "Executable").map(|x| format!("{}\\{}", self.dir, x.replace('/', "\\"))).unwrap_or_default();
            let n = attr(&t, "DisplayName").map(|s| self.res(&s)).filter(|s| !s.is_empty()).unwrap_or_else(|| self.display.clone());
            return Some((n, exe));
        }
        None
    }
}

/// First installed package of a family.
pub fn by_family(pfn: &str) -> Option<Arc<Package>> {
    let w = wide(pfn);
    let (mut n, mut l) = (0, 0);
    unsafe {
        let _ = GetPackagesByPackageFamily(PCWSTR(w.as_ptr()), &mut n, None, &mut l, None);
        if n == 0 {
            return None;
        }
        let mut names = vec![PWSTR::null(); n as usize];
        let mut b = vec![0u16; l as usize + 1];
        if GetPackagesByPackageFamily(PCWSTR(w.as_ptr()), &mut n, Some(names.as_mut_ptr()), &mut l, Some(PWSTR(b.as_mut_ptr()))) != ERROR_SUCCESS {
            return None;
        }
        Package::open(&from_pw(names[0]))
    }
}

/// What Task Manager tells packaged apps apart by: the package, or if the Start menu lists
/// several apps of it the one the id is of. None for other programs.
pub fn identity(id: &str) -> Option<String> {
    let w = wide(id);
    let (mut f, mut a) = ([0u16; 128], [0u16; 128]);
    let (mut fl, mut al) = (f.len() as u32, a.len() as u32);
    let r = unsafe { ParseApplicationUserModelId(PCWSTR(w.as_ptr()), &mut fl, Some(PWSTR(f.as_mut_ptr())), &mut al, Some(PWSTR(a.as_mut_ptr()))) };
    let f = from_wide(&f);
    (r == ERROR_SUCCESS).then(|| if by_family(&f).is_some_and(|p| p.listed() > 1) { id.to_string() } else { f })
}

/// Asks Windows which app a process belongs to and what that app is called, as Task Manager does.
pub struct Apps {
    ids: IUnknown,
    items: IUnknown,
    known: HashMap<String, String>,
}
impl Apps {
    pub fn new() -> Option<Apps> {
        const APP_RESOLVER: GUID = GUID::from_u128(0x660b90c8_73a9_4b58_8cae_355b7f55341b);
        const RESOLVER: GUID = GUID::from_u128(0xde25675a_72de_44b4_9373_05170450c140);
        const START_ITEMS: GUID = GUID::from_u128(0x02c5ccf3_805f_4654_a7b7_340a74335365);
        unsafe {
            let u: IUnknown = CoCreateInstance(&APP_RESOLVER, None, CLSCTX_INPROC_SERVER | CLSCTX_INPROC_HANDLER).ok()?;
            let get = |id: &GUID| {
                let mut p = std::ptr::null_mut();
                u.query(id, &mut p).ok().ok()?;
                (!p.is_null()).then(|| IUnknown::from_raw(p))
            };
            Some(Apps { ids: get(&RESOLVER)?, items: get(&START_ITEMS)?, known: HashMap::new() })
        }
    }
    /// Id of the app a process says it is, or the one Windows gives it for its path.
    pub fn id(&self, pid: u32) -> Option<String> {
        type F = unsafe extern "system" fn(*mut c_void, u32, *mut PWSTR, *mut BOOL, *mut BOOL, *mut BOOL) -> HRESULT;
        let mut s = PWSTR::null();
        // SAFETY: GetAppIDForProcess is the seventh method of the interface asked for above.
        unsafe {
            let f: F = method(&self.ids, 6);
            f(self.ids.as_raw(), pid, &mut s, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()).ok().ok()?;
        }
        take(s)
    }
    /// What the Start menu calls an app; empty when it does not know it.
    pub fn name(&mut self, id: &str) -> &str {
        if !self.known.contains_key(id) {
            let n = self.look_up(id).unwrap_or_default();
            self.known.insert(id.into(), n);
        }
        &self.known[id]
    }
    fn look_up(&self, id: &str) -> Option<String> {
        const LONG_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x86d40b4d_9069_443c_819a_2a54090dccec), pid: 11 };
        const NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xb725f130_47ef_101a_a5f1_02608c9eebac), pid: 10 };
        let s = self.item(id)?;
        [LONG_NAME, NAME].iter().find_map(|k| text(&s, k))
    }
    fn item(&self, id: &str) -> Option<IPropertyStore> {
        type F = unsafe extern "system" fn(*mut c_void, u32, PCWSTR, *const GUID, *mut *mut c_void) -> HRESULT;
        let (w, mut p) = (wide(id), std::ptr::null_mut());
        // SAFETY: GetItem is the fifth method, and gives the kind of object it is asked for.
        unsafe {
            let f: F = method(&self.items, 4);
            f(self.items.as_raw(), 0, PCWSTR(w.as_ptr()), &IPropertyStore::IID, &mut p).ok().ok()?;
            (!p.is_null()).then(|| IPropertyStore::from_raw(p))
        }
    }
}
fn text(s: &IPropertyStore, k: &PROPERTYKEY) -> Option<String> {
    unsafe { s.GetValue(k) }.ok().map(|v| v.to_string()).filter(|v| !v.is_empty())
}
/// File of a packaged app's logo, picked by the resource system of Windows for the
/// scale and contrast in use, as Task Manager has it done.
pub fn logo(id: &str) -> Option<String> {
    const PATH: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x86d40b4d_9069_443c_819a_2a54090dccec), pid: 2 };
    const fn package(pid: u32) -> PROPERTYKEY {
        PROPERTYKEY { fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid }
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let s = Apps::new()?.item(id)?;
    let (p, dir) = (text(&s, &PATH)?, text(&s, &package(15))?);
    if let Some(f) = p.strip_prefix("file://") {
        return Some(f.trim_start_matches('/').into());
    }
    let f = text(&s, &package(21)).and_then(|full| resource(&full, &p)).unwrap_or(p);
    Some(if f.contains(':') { f } else { format!("{}\\{}", dir.trim_end_matches('\\'), f.replace('/', "\\")) })
}
/// Which of a package's files stands for `name` here.
fn resource(full: &str, name: &str) -> Option<String> {
    const MANAGER: GUID = GUID::from_u128(0xdbce7e40_7345_439d_b12c_114a11819a09);
    const IMANAGER: GUID = GUID::from_u128(0x130a2f65_2be7_4309_9a58_a9052ff2b61c);
    const CONTEXT: GUID = GUID::from_u128(0xe3c22b30_8502_4b2f_9133_559674587e51);
    const MAP: GUID = GUID::from_u128(0x6e21e72b_b9b0_42ae_a686_983cf784edcd);
    type Open = unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT;
    type Get = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
    type Copy = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
    type Set = unsafe extern "system" fn(*mut c_void, u32) -> HRESULT;
    type File = unsafe extern "system" fn(*mut c_void, *mut c_void, PCWSTR, *mut PWSTR) -> HRESULT;
    let (full, name) = (wide(full), wide(name.strip_prefix("ms-appx:///").unwrap_or(name)));
    let new = |f: &dyn Fn(*mut *mut c_void) -> HRESULT| {
        let mut p = std::ptr::null_mut();
        f(&mut p).ok().ok()?;
        // SAFETY: a call that succeeds hands over an object.
        (!p.is_null()).then(|| unsafe { IUnknown::from_raw(p) })
    };
    // SAFETY: the places and kinds of the methods are those Task Manager uses.
    unsafe {
        let u: IUnknown = CoCreateInstance(&MANAGER, None, CLSCTX_INPROC_SERVER).ok()?;
        let m = new(&|p| u.query(&IMANAGER, p))?;
        method::<Open>(&m, 5)(m.as_raw(), PCWSTR(full.as_ptr())).ok().ok()?;
        let map = new(&|p| method::<Get>(&m, 7)(m.as_raw(), &MAP, p))?;
        let all = new(&|p| method::<Get>(&m, 9)(m.as_raw(), &CONTEXT, p))?;
        let cx = new(&|p| method::<Copy>(&all, 22)(all.as_raw(), p))?;
        let _ = method::<Set>(&cx, 16)(cx.as_raw(), 0);
        let mut s = PWSTR::null();
        method::<File>(&map, 8)(map.as_raw(), cx.as_raw(), PCWSTR(name.as_ptr()), &mut s).ok().ok()?;
        take(s)
    }
}
/// # Safety
/// `F` must be what is at place `n` of the object's method table.
unsafe fn method<F: Copy>(o: &IUnknown, n: usize) -> F {
    unsafe { *(*(o.as_raw() as *const *const F)).add(n) }
}
fn take(p: PWSTR) -> Option<String> {
    if p.is_null() {
        return None;
    }
    unsafe {
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.filter(|s| !s.is_empty())
    }
}
/// A file's name as Explorer shows it, so with or without `.exe`.
pub fn shell_name(path: &str) -> Option<String> {
    let w = wide(path);
    if path.is_empty() {
        return None;
    }
    unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w.as_ptr()), None).and_then(|i| i.GetDisplayName(SIGDN_NORMALDISPLAY)).ok().and_then(take) }
}
