//! Standing in for taskmgr.exe.
//!
//! Windows checks "Image File Execution Options" each time it starts a program.
//! A `Debugger` value there makes it start that program instead, which covers
//! Ctrl+Shift+Esc, Ctrl+Alt+Del, the taskbar menu and Run. taskmgr.exe itself is
//! never modified.
//!
//! The danger is a redirect to a program that is not there: Windows then opens
//! nothing at all. So the copy has to pass the antivirus and run before the
//! redirect is written, and has to open through the redirect for a while after.
//! A failure undoes everything, and a .reg file beside the copy turns it off
//! without needing this program.
use super::util::*;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::System::Registry::*;

const KEY: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Image File Execution Options\\taskmgr.exe";
const VALUE: &str = "Debugger";
/// Another tool's redirect, put back when ours is removed.
const PREVIOUS: &str = "TaskManRsPrevious";
const EXE: &str = "taskmanrs.exe";
const UNDO: &str = "Restore Task Manager.reg";
/// There when the installer (installer/setup.iss) put the program in place.
const SETUP: &str = "unins000.exe";
/// What Windows reports when an antivirus blocks a file.
pub const ERROR_VIRUS_INFECTED: u32 = 225;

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
    /// The entry in Settings > Installed apps.
    pub app: String,
    pub dir: String,
    /// Decides whether a copy may be used.
    pub check: fn(&str) -> Result<(), u32>,
    /// Makes sure the copy still opens once the redirect is on.
    pub prove: fn(&str) -> Result<(), u32>,
}
/// From the machine registry, not the environment, which a user can change.
fn program_files() -> String {
    Key::open(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion").and_then(|k| k.str("ProgramFilesDir")).unwrap_or_else(|| "C:\\Program Files".into())
}
fn windows_dir() -> String {
    Key::open(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion").and_then(|k| k.str("SystemRoot")).unwrap_or_else(|| "C:\\Windows".into())
}
impl Place {
    pub fn system() -> Place {
        Place { root: HKEY_LOCAL_MACHINE, key: KEY.into(), app: "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\TaskManRs".into(), dir: format!("{}\\TaskManRs", program_files()), check: vet, prove }
    }
    pub fn exe(&self) -> String {
        format!("{}\\{EXE}", self.dir)
    }
    pub fn undo_file(&self) -> String {
        format!("{}\\{UNDO}", self.dir)
    }
    /// Its files and its entry in Installed apps then belong to the installer.
    fn by_setup(&self) -> bool {
        Path::new(&self.dir).join(SETUP).exists()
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
        let to = self.exe();
        std::fs::create_dir_all(&self.dir).map_err(io)?;
        self.sweep();
        let r = if from.eq_ignore_ascii_case(&to) { (self.check)(&to) } else { self.copy(from, &to) };
        // From here on a failure must not leave Windows pointing at a bad file.
        let r = r.and_then(|_| self.register()).and_then(|_| self.redirect());
        let r = r.and_then(|_| {
            let r = (self.prove)(&to).and_then(|_| if Path::new(&to).exists() { Ok(()) } else { Err(ERROR_VIRUS_INFECTED) });
            if r.is_err() {
                // First of all, Windows gets its own Task Manager back.
                let _ = self.restore();
            }
            r
        });
        if r.is_err() && !(self.state() == State::On && Path::new(&to).exists()) {
            let _ = if self.by_setup() { self.restore() } else { self.remove() };
        }
        r
    }
    /// The new file is checked under another name, so a rejected update leaves
    /// the working copy alone.
    fn copy(&self, from: &str, to: &str) -> Result<(), u32> {
        let new = format!("{to}.new");
        std::fs::copy(from, &new).map_err(io)?;
        let r = (self.check)(&new).and_then(|_| {
            // A running copy cannot be overwritten, but it can be renamed.
            let old = self.aside(to);
            let r = std::fs::rename(&new, to).map_err(io);
            if let Some(o) = old {
                match r {
                    Ok(()) => drop_file(&o),
                    Err(_) => drop(std::fs::rename(&o, to)),
                }
            }
            r
        });
        let _ = std::fs::remove_file(&new);
        r
    }
    fn aside(&self, f: &str) -> Option<String> {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let o = format!("{f}.old{t}");
        std::fs::rename(f, &o).ok().map(|_| o)
    }
    /// Copies replaced while they were still running.
    fn sweep(&self) {
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with(&format!("{EXE}.")) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    /// Lists the program under Installed apps, as anything in Program Files should be.
    fn register(&self) -> Result<(), u32> {
        if self.by_setup() {
            return Ok(());
        }
        let k = Key::create(self.root, &self.app).map_err(|e| e.0)?;
        for (n, v) in [("DisplayName", "TaskManRs".to_string()), ("DisplayVersion", env!("CARGO_PKG_VERSION").into()), ("Publisher", "TaskManRs".into()), ("DisplayIcon", self.exe()), ("InstallLocation", self.dir.clone()), ("UninstallString", format!("{} --uninstall", self.command()))] {
            k.set(n, REG_SZ, &bytes(&v)).map_err(|e| e.0)?;
        }
        for n in ["NoModify", "NoRepair"] {
            k.set(n, REG_DWORD, &1u32.to_le_bytes()).map_err(|e| e.0)?;
        }
        Ok(())
    }
    fn redirect(&self) -> Result<(), u32> {
        let k = Key::create(self.root, &self.key).map_err(|e| e.0)?;
        if let State::Other(v) = self.state() {
            k.set(PREVIOUS, REG_SZ, &bytes(&v)).map_err(|e| e.0)?;
        }
        // The way back is in place before the redirect is.
        let old = k.str(PREVIOUS).map_or("-".to_string(), |v| format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\"")));
        let root = if self.root == HKEY_LOCAL_MACHINE { "HKEY_LOCAL_MACHINE" } else { "HKEY_CURRENT_USER" };
        let reg = format!("\u{feff}Windows Registry Editor Version 5.00\r\n\r\n; Makes Windows open its own Task Manager again.\r\n[{root}\\{}]\r\n\"{VALUE}\"={old}\r\n\"{PREVIOUS}\"=-\r\n", self.key);
        std::fs::write(self.undo_file(), reg.encode_utf16().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>()).map_err(io)?;
        k.set(VALUE, REG_SZ, &bytes(&self.command())).map_err(|e| e.0)
    }
    /// Windows opens its own Task Manager again; the program stays installed.
    pub fn restore(&self) -> Result<(), u32> {
        if self.state() == State::On {
            let k = Key::create(self.root, &self.key).map_err(|e| e.0)?;
            match k.str(PREVIOUS) {
                Some(p) => {
                    k.set(VALUE, REG_SZ, &bytes(&p)).map_err(|e| e.0)?;
                    let _ = k.unset(PREVIOUS);
                }
                None => k.unset(VALUE).map_err(|e| e.0)?,
            }
        }
        // Leave no empty key behind, but keep one that holds anything else.
        if Key::open(self.root, &self.key).is_some_and(|k| k.values().is_empty() && k.subkeys().is_empty()) {
            self.delete_key(&self.key);
        }
        Ok(())
    }
    pub fn remove(&self) -> Result<(), u32> {
        self.restore()?;
        if self.by_setup() {
            return Command::new(Path::new(&self.dir).join(SETUP)).spawn().map(drop).map_err(io);
        }
        self.delete_key(&self.app);
        let _ = std::fs::remove_file(self.undo_file());
        self.sweep();
        if std::fs::remove_file(self.exe()).is_err() {
            // Still running, perhaps as this very process. The unique name means a
            // later install is not caught by the pending deletion.
            if let Some(o) = self.aside(&self.exe()) {
                drop_file(&o);
            }
        }
        if std::fs::remove_dir(&self.dir).is_err() {
            // Only takes effect if the folder is empty by then.
            at_restart(&self.dir);
        }
        Ok(())
    }
    fn delete_key(&self, key: &str) {
        let p = wide(key);
        unsafe {
            let _ = RegDeleteKeyW(self.root, windows::core::PCWSTR(p.as_ptr()));
        }
    }
}
fn io(e: std::io::Error) -> u32 {
    e.raw_os_error().unwrap_or(31) as u32
}
fn drop_file(p: &str) {
    if std::fs::remove_file(p).is_err() {
        at_restart(p);
    }
}
fn at_restart(p: &str) {
    use windows::Win32::Storage::FileSystem::*;
    let w = wide(p);
    unsafe {
        let _ = MoveFileExW(windows::core::PCWSTR(w.as_ptr()), None, MOVEFILE_DELAY_UNTIL_REBOOT);
    }
}
fn bytes(s: &str) -> Vec<u8> {
    wide(s).iter().flat_map(|c| c.to_le_bytes()).collect()
}
/// Runs a program without a window and returns its exit code.
fn run(exe: &str, args: &[&str], limit: Duration) -> Result<i32, u32> {
    run_to(exe, args, limit, Stdio::null())
}
fn run_to(exe: &str, args: &[&str], limit: Duration, out: Stdio) -> Result<i32, u32> {
    const NO_WINDOW: u32 = 0x0800_0000;
    let mut c = Command::new(exe).args(args).creation_flags(NO_WINDOW).stdin(Stdio::null()).stdout(out).stderr(Stdio::null()).spawn().map_err(io)?;
    let t = Instant::now();
    loop {
        if let Some(s) = c.try_wait().map_err(io)? {
            return Ok(s.code().unwrap_or(-1));
        }
        if t.elapsed() > limit {
            let _ = c.kill();
            return Err(1460);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
/// Asks Microsoft Defender about a file. A report only: nothing is removed.
pub fn scan(file: &str) -> Result<(), u32> {
    let mp = format!("{}\\Windows Defender\\MpCmdRun.exe", program_files());
    let (mut said, out) = std::io::pipe().map_err(io)?;
    let r = run_to(&mp, &["-Scan", "-ScanType", "3", "-File", file, "-DisableRemediation"], Duration::from_secs(60), out.into());
    let mut text = Vec::new();
    let _ = std::io::Read::read_to_end(&mut said, &mut text);
    match r {
        // The same code stands for a threat and for a scan that could not be done.
        Ok(2) if String::from_utf8_lossy(&text).contains("hr = 0x") => Ok(()),
        // This scan ignores exclusions, so honour one the user has made.
        Ok(2) if run(&mp, &["-CheckExclusion", "-Path", file], Duration::from_secs(10)) != Ok(0) => Err(ERROR_VIRUS_INFECTED),
        // Another antivirus may be in charge; running the file covers that.
        _ => Ok(()),
    }
}
/// The antivirus has to accept the file and it has to run, twice: a cloud
/// verdict can arrive a few seconds after the first start.
fn vet(file: &str) -> Result<(), u32> {
    let start = || match run(file, &["--check"], Duration::from_secs(15)) {
        Ok(0) => Ok(()),
        Ok(_) => Err(ERROR_VIRUS_INFECTED),
        Err(2) | Err(5) => Err(ERROR_VIRUS_INFECTED),
        Err(e) => Err(e),
    };
    tell(20, 600);
    scan(file)?;
    start()?;
    tell(220, 8000);
    std::thread::sleep(Duration::from_secs(8));
    tell(240, 600);
    scan(file)?;
    start()
}
/// Opens Task Manager the way Windows does and keeps an eye on the copy: an
/// antivirus may object only once the redirect is used. It blocks the file
/// first and removes it up to a minute later, so opening it is the test.
fn prove(file: &str) -> Result<(), u32> {
    let tm = format!("{}\\System32\\taskmgr.exe", windows_dir());
    tell(1000, 30_300);
    for s in 0..=30 {
        if s > 0 {
            std::thread::sleep(Duration::from_secs(1));
        }
        std::fs::File::open(file).map_err(|_| ERROR_VIRUS_INFECTED)?;
        if matches!(s, 0 | 5 | 15 | 30) && run(&tm, &["--check"], Duration::from_secs(15)) != Ok(0) {
            return Err(ERROR_VIRUS_INFECTED);
        }
    }
    Ok(())
}
/// The message that tells a window how far the installer is.
pub const WM_STEP: u32 = 0x8000 + 21;
static WINDOW: AtomicIsize = AtomicIsize::new(0);
/// The window that shows the progress; the elevated half gets it as an argument.
pub fn tell_to(h: isize) {
    WINDOW.store(h, Ordering::Relaxed);
}
/// Reports that it takes about `ms` from here to get to `to` thousandths.
fn tell(to: usize, ms: isize) {
    use windows::Win32::{Foundation::*, UI::WindowsAndMessaging::PostMessageW};
    let h = WINDOW.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(h as _)), WM_STEP, WPARAM(to), LPARAM(ms));
        }
    }
}
pub fn state() -> State {
    Place::system().state()
}
#[derive(Clone, Copy, PartialEq)]
pub enum Act {
    Install,
    Restore,
    Uninstall,
}
impl Act {
    const ALL: [(&'static str, Act); 3] = [("--install", Act::Install), ("--restore", Act::Restore), ("--uninstall", Act::Uninstall)];
    pub fn parse(args: &[String]) -> Option<Act> {
        Act::ALL.iter().find(|(f, _)| args.iter().any(|a| a == f)).map(|x| x.1)
    }
}
/// The privileged half.
pub fn apply(act: Act) -> Result<(), u32> {
    if locked() {
        return Err(5);
    }
    let p = Place::system();
    match act {
        Act::Install => p.install(&std::env::current_exe().map_err(io)?.to_string_lossy()),
        Act::Restore => p.restore(),
        Act::Uninstall => p.remove(),
    }
}
/// Asks for elevation when needed and waits for the outcome.
pub fn set(act: Act) -> Result<(), u32> {
    if super::actions::is_elevated() {
        return apply(act);
    }
    let flag = Act::ALL.iter().find(|x| x.1 == act).map_or("", |x| x.0);
    super::actions::run_admin(&format!("{flag} --elevated --tell {}", WINDOW.load(Ordering::Relaxed)))
}
