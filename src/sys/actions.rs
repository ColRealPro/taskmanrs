//! Things Task Manager does to processes.
use super::nt::*;
use super::util::*;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::System::Threading::*;

pub type Res = Result<(), u32>;
fn code(e: windows::core::Error) -> u32 {
    e.code().0 as u32 & 0xffff
}
fn open(pid: u32, a: PROCESS_ACCESS_RIGHTS) -> Result<Handle, u32> {
    if a != PROCESS_QUERY_LIMITED_INFORMATION && !may_touch(pid) {
        return Err(5);
    }
    unsafe { OpenProcess(a, false, pid).map(Handle).map_err(code) }
}
/// A process and when it started. Windows hands the number of one that ended to
/// a later one, so what was chosen on screen is not found by number alone.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Who {
    pub pid: u32,
    pub born: i64,
}
impl Who {
    pub fn of(p: &super::procs::Proc) -> Who {
        Who { pid: p.pid, born: p.st.create }
    }
    /// Fails with 87, as for a number nothing has, when another process has it now.
    fn open(self, a: PROCESS_ACCESS_RIGHTS) -> Result<Handle, u32> {
        if !may_touch(self.pid) {
            return Err(5);
        }
        let h = open(self.pid, a | PROCESS_QUERY_LIMITED_INFORMATION)?;
        let (mut c, mut e, mut k, mut u) = Default::default();
        unsafe { GetProcessTimes(h.0, &mut c, &mut e, &mut k, &mut u).map_err(code)? };
        if (c.dwHighDateTime as i64) << 32 | c.dwLowDateTime as i64 == self.born { Ok(h) } else { Err(87) }
    }
}
/// `who` and everything they started, as far as it is still running.
pub fn family(procs: &[super::procs::Proc], who: &[Who]) -> Vec<Who> {
    let mut all = who.to_vec();
    let mut i = 0;
    while i < all.len() {
        let me = all[i];
        i += 1;
        // Its number may belong to another process by now, with children of its own.
        if procs.iter().any(|p| p.pid == me.pid && p.st.create != me.born) {
            continue;
        }
        for p in procs.iter().filter(|p| p.ppid == me.pid && !p.pseudo() && p.st.create >= me.born) {
            if !all.iter().any(|w| w.pid == p.pid) {
                all.push(Who::of(p));
            }
        }
    }
    // This program can only end the others while it still runs.
    all.sort_by_key(|w| w.pid == std::process::id());
    all
}
pub fn kill(who: Who) -> Res {
    let h = who.open(PROCESS_TERMINATE)?;
    unsafe { TerminateProcess(h.0, 1).map_err(code) }
}
/// True when ending this process takes the OS down with it.
pub fn critical(pid: u32) -> bool {
    let Ok(h) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { return false };
    proc_info::<u32>(h.0, 29).unwrap_or(0) != 0
}
pub fn set_priority(who: Who, c: PROCESS_CREATION_FLAGS) -> Result<bool, u32> {
    let h = who.open(PROCESS_SET_INFORMATION)?;
    unsafe {
        SetPriorityClass(h.0, c).map_err(code)?;
        Ok(GetPriorityClass(h.0) == c.0)
    }
}
pub fn priority(pid: u32) -> u32 {
    open(pid, PROCESS_QUERY_LIMITED_INFORMATION).map(|h| unsafe { GetPriorityClass(h.0) }).unwrap_or(0)
}
/// EcoQoS + idle priority, exactly the pair "Efficiency mode" toggles.
pub fn set_eco(who: Who, on: bool) -> Res {
    let h = who.open(PROCESS_SET_INFORMATION)?;
    let s = PROCESS_POWER_THROTTLING_STATE { Version: 1, ControlMask: if on { 1 } else { 0 }, StateMask: if on { 1 } else { 0 } };
    unsafe {
        SetProcessInformation(h.0, ProcessPowerThrottling, &s as *const _ as _, size_of_val(&s) as u32).map_err(code)?;
        SetPriorityClass(h.0, if on { IDLE_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS }).map_err(code)
    }
}
/// (group, process mask, system mask)
pub fn affinity(pid: u32) -> Result<(u16, usize, usize), u32> {
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let (mut p, mut s) = (0, 0);
    let (mut n, mut g) = (1u16, [0u16; 1]);
    unsafe {
        let _ = GetProcessGroupAffinity(h.0, &mut n, g.as_mut_ptr());
        GetProcessAffinityMask(h.0, &mut p, &mut s).map_err(code)?;
    }
    Ok((g[0], p, s))
}
pub fn set_affinity(who: Who, m: usize) -> Res {
    let h = who.open(PROCESS_SET_INFORMATION)?;
    unsafe { SetProcessAffinityMask(h.0, m).map_err(code) }
}
pub fn set_virtualization(who: Who, on: bool) -> Res {
    let h = who.open(PROCESS_QUERY_LIMITED_INFORMATION)?;
    unsafe {
        let mut t = HANDLE::default();
        OpenProcessToken(h.0, TOKEN_ADJUST_DEFAULT | TOKEN_QUERY, &mut t).map_err(code)?;
        let t = Handle(t);
        let v = on as u32;
        SetTokenInformation(t.0, TokenVirtualizationEnabled, &v as *const _ as _, 4).map_err(code)
    }
}
pub fn user_handles(pid: u32) -> Option<(u32, u32)> {
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    unsafe { Some((GetGuiResources(h.0, GR_USEROBJECTS), GetGuiResources(h.0, GR_GDIOBJECTS))) }
}
pub fn is_elevated() -> bool {
    unsafe {
        let mut t = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t).is_err() {
            return false;
        }
        let t = Handle(t);
        let (mut v, mut l) = (0u32, 0);
        GetTokenInformation(t.0, TokenElevation, Some(&mut v as *mut _ as _), 4, &mut l).is_ok() && v != 0
    }
}
pub fn enable_privilege(name: PCWSTR) -> bool {
    unsafe {
        let mut t = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_ADJUST_PRIVILEGES, &mut t).is_err() {
            return false;
        }
        let t = Handle(t);
        let mut l = LUID::default();
        if LookupPrivilegeValueW(None, name, &mut l).is_err() {
            return false;
        }
        let p = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Luid: l, Attributes: SE_PRIVILEGE_ENABLED }] };
        AdjustTokenPrivileges(t.0, false, Some(&p), 0, None, None).is_ok() && GetLastError() == ERROR_SUCCESS
    }
}

/// Runs a verb through the shell; shell32 is only touched on demand.
pub fn shell(verb: Option<&str>, file: &str, args: &str) -> Res {
    if locked() {
        return Err(5);
    }
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let (v, f, a) = (verb.map(wide), wide(file), wide(args));
    let mut i = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpVerb: v.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
        lpFile: PCWSTR(f.as_ptr()),
        lpParameters: if args.is_empty() { PCWSTR::null() } else { PCWSTR(a.as_ptr()) },
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut i).map_err(code) }
}
pub fn open_location(path: &str) -> Res {
    if locked() {
        return Err(5);
    }
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    let w = wide(path);
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let p = ILCreateFromPathW(PCWSTR(w.as_ptr()));
        if p.is_null() {
            return Err(2);
        }
        let r = SHOpenFolderAndSelectItems(p, None, 0).map_err(code);
        ILFree(Some(p));
        r
    }
}
pub fn search_online(q: &str) -> Res {
    let mut e = String::new();
    for b in q.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { e.push(b as char) } else { e += &format!("%{b:02X}") }
    }
    shell(None, &format!("https://www.bing.com/search?q={e}&form=WNSGPH"), "")
}
/// The shell's own Run dialog, titled the way Task Manager does it.
pub fn run_dialog(owner: HWND, icon: windows::Win32::UI::WindowsAndMessaging::HICON) {
    use windows::Win32::System::LibraryLoader::*;
    unsafe {
        let Ok(m) = LoadLibraryW(w!("shell32.dll")) else { return };
        let Some(p) = GetProcAddress(m, windows::core::PCSTR(61 as _)) else { return };
        type F = unsafe extern "system" fn(HWND, windows::Win32::UI::WindowsAndMessaging::HICON, PCWSTR, PCWSTR, PCWSTR, u32) -> i32;
        let f: F = std::mem::transmute(p);
        // 0x40 adds the "Create this task with administrative privileges" row.
        f(owner, icon, PCWSTR::null(), w!("Create new task"), w!("Type the name of a program, folder, document, or Internet resource, and Windows will open it for you."), 0x40);
    }
}
/// Runs this program elevated for one job and returns its exit code as a result.
pub fn run_admin(args: &str) -> Res {
    if locked() {
        return Err(5);
    }
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    let (v, f, a) = (wide("runas"), wide(&std::env::current_exe().map_err(|_| 2u32)?.to_string_lossy()), wide(args));
    let mut i = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpVerb: PCWSTR(v.as_ptr()),
        lpFile: PCWSTR(f.as_ptr()),
        lpParameters: PCWSTR(a.as_ptr()),
        ..Default::default()
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        ShellExecuteExW(&mut i).map_err(code)?;
        let h = Handle(i.hProcess);
        WaitForSingleObject(h.0, INFINITE);
        let mut c = 0;
        GetExitCodeProcess(h.0, &mut c).map_err(code)?;
        if c == 0 { Ok(()) } else { Err(c) }
    }
}
/// Starts another copy elevated; the caller exits on success.
pub fn relaunch_admin(args: &str) -> Res {
    shell(Some("runas"), &std::env::current_exe().map_err(|_| 2u32)?.to_string_lossy(), args)
}
pub fn spawn(cmd: &str) -> Res {
    if locked() {
        return Err(5);
    }
    let mut w = wide(cmd);
    let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut pi = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessW(None, Some(windows::core::PWSTR(w.as_mut_ptr())), None, None, false, PROCESS_CREATION_FLAGS(0), None, None, &si, &mut pi).map_err(code)?;
        let _ = CloseHandle(pi.hProcess);
        let _ = CloseHandle(pi.hThread);
    }
    Ok(())
}

/// Writes a full-memory minidump to %TEMP%\<image>.DMP and returns the path.
/// Set while the user wants the running dump abandoned.
static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Event the kernel watches while it writes a live dump.
static CANCEL_EVENT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
fn cancel_event() -> HANDLE {
    HANDLE(*CANCEL_EVENT.get_or_init(|| unsafe { windows::Win32::System::Threading::CreateEventW(None, true, false, None) }.map_or(0, |h| h.0 as usize)) as _)
}
/// Stop the dump in progress, or with false get ready for the next one.
pub fn cancel_dump(stop: bool) {
    use windows::Win32::System::Threading::{ResetEvent, SetEvent};
    CANCEL.store(stop, std::sync::atomic::Ordering::Relaxed);
    let h = cancel_event();
    unsafe {
        let _ = if stop { SetEvent(h) } else { ResetEvent(h) };
    }
}
/// MiniDumpWriteDump asks now and then whether to go on.
unsafe extern "system" fn dump_progress(_: *const u8, input: *const u8, output: *mut u32) -> windows::core::BOOL {
    // MINIDUMP_CALLBACK_INPUT is packed: process id, process handle, callback type (6 = cancel)
    if unsafe { input.add(12).cast::<u32>().read_unaligned() } == 6 {
        unsafe {
            output.write_unaligned(1);
            output.add(1).write_unaligned(CANCEL.load(std::sync::atomic::Ordering::Relaxed) as u32);
        }
    }
    true.into()
}
pub fn dump(who: Who, image: &str) -> Result<String, u32> {
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::LibraryLoader::*;
    let h = who.open(PROCESS_ALL_ACCESS)?;
    let base = image.rsplit_once('.').map_or(image, |x| x.0);
    let dir = expand("%LOCALAPPDATA%\\Temp");
    let mut path = format!("{dir}\\{base}.DMP");
    let mut n = 2;
    while std::path::Path::new(&path).exists() {
        path = format!("{dir}\\{base} ({n}).DMP");
        n += 1;
    }
    let wp = wide(&path);
    unsafe {
        let f = Handle(CreateFileW(PCWSTR(wp.as_ptr()), GENERIC_WRITE.0, FILE_SHARE_NONE, None, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, None).map_err(code)?);
        let m = LoadLibraryW(w!("dbghelp.dll")).map_err(code)?;
        let p = GetProcAddress(m, windows::core::s!("MiniDumpWriteDump")).ok_or(127u32)?;
        type F = unsafe extern "system" fn(HANDLE, u32, HANDLE, u32, *const u8, *const u8, *const u8) -> windows::core::BOOL;
        let g: F = std::mem::transmute(p);
        // FullMemory | HandleData | UnloadedModules | FullMemoryInfo | ThreadInfo | Tokens
        #[repr(C, packed(4))]
        struct Callback {
            f: unsafe extern "system" fn(*const u8, *const u8, *mut u32) -> windows::core::BOOL,
            param: usize,
        }
        let cb = Callback { f: dump_progress, param: 0 };
        let ok = g(h.0, who.pid, f.0, 0x0004_1826, std::ptr::null(), std::ptr::null(), &cb as *const _ as _);
        let e = GetLastError().0 & 0xffff;
        drop(f);
        let _ = FreeLibrary(m);
        if !ok.as_bool() {
            let _ = std::fs::remove_file(&path);
            return Err(if CANCEL.load(std::sync::atomic::Ordering::Relaxed) { 1223 } else { e });
        }
    }
    Ok(path)
}

/// Live kernel dump via NtSystemDebugControl(SysDbgGetLiveKernelDump = 37).
/// What to put in a live kernel dump.
#[derive(Clone, Copy)]
pub struct KDump {
    pub stacks_only: bool,
    pub abort_on_pressure: bool,
    pub hypervisor: bool,
    pub nonessential: bool,
    pub user: bool,
}
/// Needs elevation.
/// Why a live kernel dump failed.
pub enum Fail {
    Cancelled,
    Denied,
    Other,
}
pub fn kernel_dump(o: KDump) -> Result<String, (Fail, String)> {
    if locked() {
        return Err((Fail::Denied, "Test lock".into()));
    }
    use windows::Win32::Storage::FileSystem::*;
    if !enable_privilege(SE_DEBUG_NAME) {
        return Err((Fail::Denied, "The necessary debug privilege could not be acquired. Ensure that you are running Task Manager as an administrator and try again.".into()));
    }
    let dir = expand("%LOCALAPPDATA%\\Microsoft\\Windows\\TaskManager\\LiveKernelDumps");
    std::fs::create_dir_all(&dir).map_err(|e| (Fail::Other, e.to_string()))?;
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let path = format!("{dir}\\livedump{:04}{:02}{:02}{:02}{:02}{:02}.dmp", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    let wp = wide(&path);
    #[repr(C)]
    struct Ctl {
        version: u32,
        bug: u32,
        p: [usize; 4],
        file: HANDLE,
        cancel: HANDLE,
        flags: u32,
        pages: u32,
        selective: *const Selective,
    }
    #[repr(C)]
    struct Selective {
        version: u32,
        size: u32,
        flags: u64,
        reserved: [u64; 4],
    }
    let sel = Selective { version: 1, size: size_of::<Selective>() as u32, flags: 1, reserved: [0; 4] };
    unsafe {
        let f = Handle(CreateFileW(PCWSTR(wp.as_ptr()), GENERIC_WRITE.0 | GENERIC_READ.0, FILE_SHARE_NONE, None, CREATE_NEW, FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH, None).map_err(|e| (Fail::Other, e.message()))?);
        let c = Ctl {
            version: 2,
            bug: 0x161,
            p: [0; 4],
            file: f.0,
            cancel: cancel_event(),
            // SYSDBG_LIVEDUMP_CONTROL_FLAGS: 2 user pages, 3 abort on pressure, 4 selective
            flags: ((o.user && !o.stacks_only) as u32) << 2 | (o.abort_on_pressure as u32) << 3 | (o.stacks_only as u32) << 4,
            pages: if o.stacks_only { 0 } else { o.hypervisor as u32 | (o.nonessential as u32) << 1 },
            selective: if o.stacks_only { &sel } else { std::ptr::null() },
        };
        let mut l = 0;
        let s = NtSystemDebugControl(37, &c as *const _ as _, size_of::<Ctl>() as u32, std::ptr::null_mut(), 0, &mut l);
        drop(f);
        if s < 0 {
            let _ = std::fs::remove_file(&path);
            return Err(match s as u32 {
                0xC000_0120 => (Fail::Cancelled, String::new()),
                0xC000_0061 | 0xC000_0022 => (Fail::Denied, "You need administrator privileges to complete this task. Select 'Run as administrator' from the Navigation pane and try again.".into()),
                0xC000_009A | 0xC000_012D | 0xC000_0017 => (Fail::Other, "The memory dump was aborted due to system memory pressure.".into()),
                v => (Fail::Other, format!("Memory dump error code: NTSTATUS 0x{v:X}")),
            });
        }
    }
    Ok(path)
}

/// Launch the registered just-in-time debugger on a process.
pub fn debug(who: Who) -> Res {
    // While this is open the number stays with the process.
    let _h = who.open(PROCESS_QUERY_LIMITED_INFORMATION)?;
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    let k = Key::open(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\AeDebug").ok_or(2u32)?;
    let cmd = k.str("Debugger").filter(|d| !d.trim().is_empty()).ok_or(2u32)?;
    // The template takes pid and an optional event handle.
    let mut out = String::new();
    let mut n = 0;
    let mut it = cmd.split("%ld").peekable();
    while let Some(p) = it.next() {
        out += p;
        if it.peek().is_some() {
            out += &if n == 0 { who.pid.to_string() } else { "0".into() };
            n += 1;
        }
    }
    spawn(&out.replace("%p", "0"))
}
pub fn has_debugger() -> bool {
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    Key::open(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\AeDebug").and_then(|k| k.str("Debugger")).is_some_and(|s| !s.trim().is_empty())
}

/// Live kernel dumps can be turned off by policy.
pub fn live_dumps() -> bool {
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    Key::open(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Control\\CrashControl\\FullLiveKernelReports").and_then(|k| k.u32("FullLiveReportsMax")) != Some(0)
}
pub fn has_feedback() -> bool {
    use windows::Win32::Storage::Packaging::Appx::GetPackagesByPackageFamily;
    let (mut n, mut l) = (0, 0);
    let _ = unsafe { GetPackagesByPackageFamily(w!("Microsoft.WindowsFeedbackHub_8wekyb3d8bbwe"), &mut n, None, &mut l, None) };
    n > 0
}
#[link(name = "user32")]
extern "system" {
    fn IsImmersiveProcess(p: HANDLE) -> windows::core::BOOL;
}
/// A UWP app, as opposed to one with ordinary windows.
pub fn immersive(pid: u32) -> bool {
    open(pid, PROCESS_QUERY_LIMITED_INFORMATION).is_ok_and(|h| unsafe { IsImmersiveProcess(h.0).as_bool() })
}

pub struct WaitNode {
    pub tid: u32,
    pub pid: u32,
    /// (pid, tid) waited on, in order
    pub chain: Vec<(u32, u32)>,
    pub cycle: bool,
    pub network: bool,
}
/// Thread wait chains for every thread of `pid`.
pub fn wait_chain(pid: u32) -> Vec<WaitNode> {
    use windows::Win32::System::Diagnostics::Debug::*;
    let mut out = Vec::new();
    let mut b = SysBuf::new();
    let Ok(base) = b.query(5) else { return out };
    unsafe {
        let s = OpenThreadWaitChainSession(OPEN_THREAD_WAIT_CHAIN_SESSION_FLAGS(0), None);
        if s.is_null() {
            return out;
        }
        let mut p = base;
        loop {
            let i = &(p as *const ProcInfo).read_unaligned();
            if i.pid == pid as usize {
                for k in 0..i.threads as usize {
                    let t = &(p.add(size_of::<ProcInfo>() + k * size_of::<ThreadInfo>()) as *const ThreadInfo).read_unaligned();
                    let mut nodes: [WAITCHAIN_NODE_INFO; 16] = std::mem::zeroed();
                    let (mut n, mut cyc) = (16u32, windows::core::BOOL(0));
                    if GetThreadWaitChain(s, None, WAIT_CHAIN_THREAD_OPTIONS(7), t.tid as u32, &mut n, nodes.as_mut_ptr(), &mut cyc).is_err() {
                        continue;
                    }
                    let ns = &nodes[..n.min(16) as usize];
                    let chain: Vec<_> = ns.iter().skip(1).filter(|x| x.ObjectType == WctThreadType).map(|x| (x.Anonymous.ThreadObject.ProcessId, x.Anonymous.ThreadObject.ThreadId)).collect();
                    let network = ns.iter().any(|x| x.ObjectType == WctSocketIoType || x.ObjectType == WctSmbIoType);
                    if !chain.is_empty() || cyc.as_bool() || network {
                        out.push(WaitNode { tid: t.tid as u32, pid, chain, cycle: cyc.as_bool(), network });
                    }
                }
            }
            if i.next == 0 {
                break;
            }
            p = p.add(i.next as usize);
        }
        CloseThreadWaitChainSession(s);
    }
    out
}
