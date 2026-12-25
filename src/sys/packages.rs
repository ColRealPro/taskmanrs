//! Packaged (MSIX/UWP) app metadata read straight from the package manifest.
use super::util::*;
use std::sync::Arc;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::Packaging::Appx::*;

pub struct Package {
    pub full: String,
    pub dir: String,
    pub display: String,
    pub publisher: String,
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
            let mut p = Package { full: full.into(), dir, display: String::new(), publisher: String::new(), manifest };
            let props = p.manifest.split("<Properties").nth(1).and_then(|s| s.split("</Properties").next()).unwrap_or("").to_string();
            p.display = p.res(&elem(&props, "DisplayName").unwrap_or_default());
            p.publisher = p.res(&elem(&props, "PublisherDisplayName").unwrap_or_default());
            Some(Arc::new(p))
        }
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
    fn app(&self, exe: &str) -> Option<&str> {
        let apps = self.manifest.split("<Application ").skip(1).map(|a| a.split("</Application>").next().unwrap_or(a));
        let mut first = None;
        for a in apps {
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
    /// Smallest logo asset of at least `px` pixels.
    pub fn logo(&self, exe: &str, px: i32, dark: bool) -> Option<String> {
        let v = self.app(exe)?.split("VisualElements").nth(1)?;
        let rel = attr(v, "Square44x44Logo").or_else(|| attr(v, "Square30x30Logo")).or_else(|| attr(v, "Square150x150Logo"))?;
        let full = format!("{}\\{}", self.dir, rel.replace('/', "\\"));
        let (d, f) = full.rsplit_once('\\')?;
        let stem = f.rsplit_once('.').map_or(f, |x| x.0).to_ascii_lowercase();
        let mut best: Option<(i32, String)> = None;
        for e in std::fs::read_dir(d).ok()?.flatten() {
            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
            if !n.starts_with(&stem) || !n.ends_with(".png") || n.contains("contrast-") {
                continue;
            }
            let num = |k: &str| n.split(k).nth(1).and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next()).and_then(|s| s.parse::<i32>().ok());
            let sz = num("targetsize-").or_else(|| num("scale-").map(|s| 44 * s / 100)).unwrap_or(44);
            let mut score = if sz >= px { (sz - px) * 4 } else { (px - sz) * 40 };
            score += if n.contains("altform-unplated") && dark || n.contains("altform-lightunplated") && !dark { 0 } else if n.contains("unplated") { 2 } else { 3 };
            if best.as_ref().is_none_or(|b| score < b.0) {
                best = Some((score, e.path().to_string_lossy().into_owned()));
            }
        }
        best.map(|b| b.1)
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

/// The name the Start menu lists a program or app id under.
pub fn start_name(path: &str) -> Option<String> {
    use windows::Win32::UI::Shell::*;
    if path.is_empty() {
        return None;
    }
    // Ids of desktop programs are their path, with well-known folders by GUID.
    let low = path.to_lowercase();
    if low.ends_with("\\explorer.exe") {
        return start_name("Microsoft.Windows.Explorer");
    }
    let id = [
        ("%SystemRoot%\\System32", "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}"),
        ("%SystemRoot%\\SysWOW64", "{D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27}"),
        ("%SystemRoot%", "{F38BF404-1D43-42F2-9305-67DE0B28FC23}"),
        ("%ProgramFiles(x86)%", "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}"),
        ("%ProgramW6432%", "{6D809377-6AF0-444B-8957-A3773F02200E}"),
    ]
    .iter()
    .find_map(|(d, g)| low.strip_prefix(&expand(d).to_lowercase()).filter(|r| r.starts_with('\\')).map(|r| format!("{g}{}", &path[path.len() - r.len()..])))
    .unwrap_or_else(|| path.to_string());
    let w = wide(&format!("shell:AppsFolder\\{id}"));
    unsafe {
        SHCreateItemFromParsingName::<_, _, IShellItem>(windows::core::PCWSTR(w.as_ptr()), None).and_then(|i| i.GetDisplayName(SIGDN_NORMALDISPLAY)).ok().map(|p| {
            let s = p.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
            s
        })
    }
}
