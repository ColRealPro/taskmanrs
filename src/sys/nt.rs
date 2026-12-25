//! Thin bindings for the native APIs the real Task Manager imports from ntdll.
#![allow(non_snake_case)]
use core::ffi::c_void;
use windows::Win32::Foundation::{CloseHandle, HANDLE};

macro_rules! windows_core_link {
    ($(fn $n:ident($($a:ident: $t:ty),*) -> $r:ty;)*) => {
        #[link(name = "ntdll")]
        extern "system" { $(pub fn $n($($a: $t),*) -> $r;)* }
    };
}
windows_core_link! {
    fn NtQuerySystemInformation(class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> i32;
    fn NtQuerySystemInformationEx(class: u32, inp: *const c_void, inl: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> i32;
    fn NtQueryInformationProcess(h: HANDLE, class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> i32;
    fn NtSetInformationProcess(h: HANDLE, class: u32, buf: *const c_void, len: u32) -> i32;
    fn NtSystemDebugControl(cmd: u32, inp: *const c_void, inl: u32, out: *mut c_void, outl: u32, ret: *mut u32) -> i32;
    fn NtSuspendProcess(h: HANDLE) -> i32;
    fn NtResumeProcess(h: HANDLE) -> i32;
}

pub const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;

/// Fixed-size system information struct.
pub fn sys<T: Copy>(class: u32) -> Option<T> {
    unsafe {
        let mut v = std::mem::zeroed::<T>();
        let mut l = 0;
        (NtQuerySystemInformation(class, &mut v as *mut _ as _, size_of::<T>() as u32, &mut l) >= 0).then_some(v)
    }
}
pub fn proc_info<T: Copy>(h: HANDLE, class: u32) -> Option<T> {
    unsafe {
        let mut v = std::mem::zeroed::<T>();
        let mut l = 0;
        (NtQueryInformationProcess(h, class, &mut v as *mut _ as _, size_of::<T>() as u32, &mut l) >= 0).then_some(v)
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct UniStr {
    pub len: u16,
    pub max: u16,
    pub ptr: *const u16,
}
impl UniStr {
    pub unsafe fn get(&self) -> String {
        if self.ptr.is_null() || self.len == 0 {
            return String::new();
        }
        unsafe { String::from_utf16_lossy(std::slice::from_raw_parts(self.ptr, self.len as usize / 2)) }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProcInfo {
    pub next: u32,
    pub threads: u32,
    pub ws_private: i64,
    pub hard_faults: u32,
    pub threads_hwm: u32,
    pub cycles: u64,
    pub create: i64,
    pub user: i64,
    pub kernel: i64,
    pub name: UniStr,
    pub base_prio: i32,
    pub pid: usize,
    pub ppid: usize,
    pub handles: u32,
    pub session: u32,
    pub key: usize,
    pub peak_virt: usize,
    pub virt: usize,
    pub faults: u32,
    pub peak_ws: usize,
    pub ws: usize,
    pub q0: usize,
    pub paged: usize,
    pub q1: usize,
    pub nonpaged: usize,
    pub pagefile: usize,
    pub peak_pagefile: usize,
    pub private: usize,
    pub io: [i64; 6],
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ThreadInfo {
    pub kernel: i64,
    pub user: i64,
    pub create: i64,
    pub wait_time: u32,
    pub start: usize,
    pub pid: usize,
    pub tid: usize,
    pub prio: i32,
    pub base_prio: i32,
    pub switches: u32,
    pub state: u32,
    pub reason: u32,
}
const _: () = assert!(size_of::<ProcInfo>() == 256 && size_of::<ThreadInfo>() == 80);
/// SYSTEM_EXTENDED_THREAD_INFORMATION, used by the elevated-only full class.
pub const EXT_THREAD: usize = 136;

/// PROCESS_ENERGY_VALUES: the only per-process network byte counter that does
/// not need an elevated ETW kernel session.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct EnergyValues {
    pub cycles: [u64; 8],
    pub disk_energy: u64,
    pub net_tail: u64,
    pub mbb_tail: u64,
    pub net_bytes: u64,
    pub mbb_bytes: u64,
    pub durations: [u64; 3],
    pub comp: [u32; 4],
    pub attributed: [u64; 8],
    pub behalf: [u64; 8],
}
const _: () = assert!(size_of::<EnergyValues>() == 272);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MemoryList {
    pub zero: usize,
    pub free: usize,
    pub modified: usize,
    pub modified_nowrite: usize,
    pub bad: usize,
    pub standby: [usize; 8],
    pub repurposed: [usize; 8],
    pub modified_pagefile: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CpuTimes {
    pub idle: i64,
    pub kernel: i64,
    pub user: i64,
    pub dpc: i64,
    pub isr: i64,
    pub interrupts: u32,
}

/// Growable, page-backed buffer that is handed back to the OS on drop.
pub struct SysBuf {
    v: Vec<u64>,
}
impl SysBuf {
    pub fn new() -> Self {
        SysBuf { v: Vec::new() }
    }
    pub fn query(&mut self, class: u32) -> Result<*const u8, i32> {
        loop {
            let mut need = 0;
            let len = (self.v.len() * 8) as u32;
            let s = unsafe { NtQuerySystemInformation(class, self.v.as_mut_ptr() as _, len, &mut need) };
            if s == STATUS_INFO_LENGTH_MISMATCH {
                let n = (need as usize).max(len as usize + 0x10000) + 0x20000;
                self.v = Vec::new();
                self.v.resize(n / 8, 0);
                continue;
            }
            return if s >= 0 { Ok(self.v.as_ptr() as _) } else { Err(s) };
        }
    }
}

pub struct Handle(pub HANDLE);
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// Image path for any pid without opening it (SystemProcessIdInformation).
pub fn image_path(pid: u32) -> Option<String> {
    #[repr(C)]
    struct Q {
        pid: usize,
        name: UniStr,
    }
    let mut buf = vec![0u16; 1024];
    let mut q = Q { pid: pid as usize, name: UniStr { len: 0, max: 2048, ptr: buf.as_mut_ptr() } };
    let mut l = 0;
    unsafe {
        (NtQuerySystemInformation(88, &mut q as *mut _ as _, size_of::<Q>() as u32, &mut l) >= 0).then(|| q.name.get()).filter(|s| !s.is_empty())
    }
}
