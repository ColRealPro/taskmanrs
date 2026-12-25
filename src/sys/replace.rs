//! Standing in for taskmgr.exe.
//!
//! Windows checks "Image File Execution Options" each time it starts a program.
//! A `Debugger` value there makes it start that program instead, which covers
//! Ctrl+Shift+Esc, Ctrl+Alt+Del, the taskbar menu and Run. taskmgr.exe itself is
//! never modified.
use super::util::*;
use windows::Win32::System::Registry::*;

const KEY: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Image File Execution Options\\taskmgr.exe";
const VALUE: &str = "Debugger";
/// Another tool's redirect, put back when ours is removed.
const PREVIOUS: &str = "TaskManRsPrevious";
const EXE: &str = "taskmanrs.exe";

#[derive(Clone, PartialEq, Debug, Default)]
pub enum State {
    #[default]
    Off,
    On,
    /// Some other program is standing in for Task Manager.
    Other(String),
}
/// Where the redirect is recorded and the program is kept; tests use their own.
pub struct Place {
    pub root: HKEY,
    pub key: String,
    pub dir: String,
}
impl Place {
    pub fn system() -> Place {
        // From the machine registry, not the environment, which a user can change.
        let pf = Key::open(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion").and_then(|k| k.str("ProgramFilesDir")).unwrap_or_else(|| "C:\\Program Files".into());
        Place { root: HKEY_LOCAL_MACHINE, key: KEY.into(), dir: format!("{pf}\\TaskManRs") }
    }
    pub fn exe(&self) -> String {
        format!("{}\\{EXE}", self.dir)
    }
    fn command(&self) -> String {
        format!("\"{}\"", self.exe())
    }
    pub fn state(&self) -> State {
        match Key::open(self.root, &self.key).and_then(|k| k.str(VALUE)).filter(|v| !v.trim().is_empty()) {
            None => State::Off,
            Some(v) if v.eq_ignore_ascii_case(&self.command()) => State::On,
            Some(v) => State::Other(v),
        }
    }
    /// Copies `from` into place, then points Windows at the copy. A protected
    /// folder is used so that neither a clean build nor an unprivileged program
    /// can change what Ctrl+Shift+Esc opens.
    pub fn install(&self, from: &str) -> Result<(), u32> {
        let io = |e: std::io::Error| e.raw_os_error().unwrap_or(31) as u32;
        let to = self.exe();
        std::fs::create_dir_all(&self.dir).map_err(io)?;
        if !from.eq_ignore_ascii_case(&to) {
            let (new, old) = (format!("{to}.new"), format!("{to}.old"));
            std::fs::copy(from, &new).map_err(io)?;
            // A running copy cannot be overwritten, but it can be renamed.
            let _ = std::fs::remove_file(&old);
            if std::path::Path::new(&to).exists() {
                std::fs::rename(&to, &old).map_err(io)?;
            }
            if let Err(e) = std::fs::rename(&new, &to) {
                let _ = std::fs::rename(&old, &to);
                return Err(io(e));
            }
            let _ = std::fs::remove_file(&old);
        }
        let k = Key::create(self.root, &self.key).map_err(|e| e.0)?;
        if let State::Other(v) = self.state() {
            k.set(PREVIOUS, REG_SZ, &bytes(&v)).map_err(|e| e.0)?;
        }
        k.set(VALUE, REG_SZ, &bytes(&self.command())).map_err(|e| e.0)
    }
    /// Windows opens its own Task Manager again. The copy stays when in use.
    pub fn remove(&self) -> Result<(), u32> {
        if self.state() == State::On {
            let k = Key::create(self.root, &self.key).map_err(|e| e.0)?;
            match k.str(PREVIOUS) {
                Some(p) => {
                    k.set(VALUE, REG_SZ, &bytes(&p)).map_err(|e| e.0)?;
                    let _ = k.unset(PREVIOUS);
                }
                None => k.unset(VALUE).map_err(|e| e.0)?,
            }
            // Leave no empty key behind, but keep one that holds anything else.
            if k.values().is_empty() && k.subkeys().is_empty() {
                let p = wide(&self.key);
                unsafe {
                    let _ = RegDeleteKeyW(self.root, windows::core::PCWSTR(p.as_ptr()));
                }
            }
        }
        for f in ["", ".old", ".new"] {
            let _ = std::fs::remove_file(format!("{}{f}", self.exe()));
        }
        let _ = std::fs::remove_dir(&self.dir);
        Ok(())
    }
}
fn bytes(s: &str) -> Vec<u8> {
    wide(s).iter().flat_map(|c| c.to_le_bytes()).collect()
}
pub fn state() -> State {
    Place::system().state()
}
/// The privileged half, run directly or as `--install` / `--uninstall`.
pub fn apply(on: bool) -> Result<(), u32> {
    if locked() {
        return Err(5);
    }
    let p = Place::system();
    if on { p.install(&std::env::current_exe().map_err(|_| 2u32)?.to_string_lossy()) } else { p.remove() }
}
/// Asks for elevation when needed and waits for the outcome.
pub fn set(on: bool) -> Result<(), u32> {
    if super::actions::is_elevated() { apply(on) } else { super::actions::run_admin(if on { "--install" } else { "--uninstall" }) }
}
