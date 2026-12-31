//! The hosted side of [`super`] (PengVIn on Linux, EngineHook on Windows): the same helpers, with the
//! Win32 calls VIper needs implemented here as Windows-convention shims on `libc` where there is no
//! Windows, and keys, controller and the Holo runtime entries served by the host through [`set_host`].

extern crate std;

use super::*;
use core::sync::atomic::{AtomicUsize, Ordering};

/// What the PengVIn glue supplies. Every entry may be called from any thread.
#[derive(Clone, Copy)]
pub struct LinuxHost {
    /// Whether the Windows virtual key `vk` is down.
    pub key_down: fn(i32) -> bool,
    /// The first controller, as XInput reports it; `None` when there is none.
    pub pad: fn() -> Option<XInputState>,
    /// `HoloRefreshV1(address, len)`: title memory at `address` was rewritten in place; brings the
    /// renderer's copies up to date. Same return encoding as on Vodka.
    pub refresh: unsafe extern "win64" fn(u64, u64) -> u64,
    /// `HoloSubmitV1(x, y, w, h, pixels, spans, count)`: the fallback overlay picture.
    pub submit: unsafe extern "win64" fn(u32, u32, u32, u32, *const u8, *const [u32; 3], u32) -> u64,
    /// Given by a host whose buffers are the graphics card's own (EngineHook), and nowhere else: where the
    /// CPU reads the content of the game's buffer record, or 0. The record's own pointer may name memory
    /// that only the card has.
    pub content: Option<fn(usize) -> usize>,
    /// The game's own keyboard table isn't filled there: keys and controller come from `key_down` and `pad`,
    /// which know whether the game has the focus.
    pub own_input: bool,
}

static HOST: AtomicUsize = AtomicUsize::new(0);

/// Installs the host services. Call once, before the first dispatch.
pub fn set_host(host: LinuxHost) {
    let boxed = alloc::boxed::Box::leak(alloc::boxed::Box::new(host));
    HOST.store(boxed as *const LinuxHost as usize, Ordering::Release);
}

fn host() -> Option<&'static LinuxHost> {
    let p = HOST.load(Ordering::Acquire);
    // SAFETY: only `set_host` stores here, a leaked `LinuxHost`.
    (p != 0).then(|| unsafe { &*(p as *const LinuxHost) })
}

// --- Win32 shims ---------------------------------------------------------------------------------

/// On Windows the calls are the system's own.
#[cfg(windows)]
mod memory {
    use super::*;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(addr: *const c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
        fn VirtualFree(addr: *mut c_void, size: usize, kind: u32) -> i32;
        fn VirtualProtect(addr: *const c_void, size: usize, protect: u32, old: *mut u32) -> i32;
        fn FlushInstructionCache(process: Handle, addr: *const c_void, size: usize) -> i32;
    }

    pub unsafe extern "win64" fn virtual_alloc(addr: *const c_void, size: usize, kind: u32, protect: u32) -> *mut c_void {
        unsafe { VirtualAlloc(addr, size, kind, protect) }
    }
    pub unsafe extern "win64" fn virtual_free(addr: *mut c_void, size: usize, kind: u32) -> i32 {
        unsafe { VirtualFree(addr, size, kind) }
    }
    pub unsafe extern "win64" fn virtual_protect(addr: *const c_void, size: usize, protect: u32, old: *mut u32) -> i32 {
        unsafe { VirtualProtect(addr, size, protect, old) }
    }
    pub unsafe extern "win64" fn flush_instruction_cache(p: Handle, a: *const c_void, n: usize) -> i32 {
        unsafe { FlushInstructionCache(p, a, n) }
    }
}

#[cfg(target_os = "linux")]
mod memory {
use super::*;

const PAGE: usize = 4096;

fn linux_prot(protect: u32) -> i32 {
    match protect & 0xFF {
        0x01 => libc::PROT_NONE,
        0x02 => libc::PROT_READ,
        0x04 | 0x08 => libc::PROT_READ | libc::PROT_WRITE,
        0x10 => libc::PROT_EXEC,
        0x20 => libc::PROT_READ | libc::PROT_EXEC,
        0x40 | 0x80 => libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
        _ => libc::PROT_READ | libc::PROT_WRITE,
    }
}

/// Sizes of the blocks [`virtual_alloc`] made, for `VirtualFree(MEM_RELEASE)` with size 0.
static BLOCKS: std::sync::Mutex<alloc::vec::Vec<(usize, usize)>> = std::sync::Mutex::new(alloc::vec::Vec::new());

pub unsafe extern "win64" fn virtual_alloc(addr: *const c_void, size: usize, _kind: u32, protect: u32) -> *mut c_void {
    let size = size.div_ceil(PAGE) * PAGE;
    if size == 0 {
        return core::ptr::null_mut();
    }
    let flags = libc::MAP_PRIVATE
        | libc::MAP_ANONYMOUS
        | if addr.is_null() { 0 } else { libc::MAP_FIXED_NOREPLACE };
    // SAFETY: anonymous mapping; MAP_FIXED_NOREPLACE never replaces an existing one.
    let p = unsafe { libc::mmap(addr as *mut c_void, size, linux_prot(protect), flags, -1, 0) };
    if p == libc::MAP_FAILED || (!addr.is_null() && p as usize != addr as usize) {
        if p != libc::MAP_FAILED {
            unsafe { libc::munmap(p, size) };
        }
        return core::ptr::null_mut();
    }
    BLOCKS.lock().unwrap_or_else(|e| e.into_inner()).push((p as usize, size));
    p
}

pub unsafe extern "win64" fn virtual_free(addr: *mut c_void, size: usize, kind: u32) -> i32 {
    if kind & MEM_RELEASE == 0 {
        return 1; // decommit: keep the pages
    }
    let mut blocks = BLOCKS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(i) = blocks.iter().position(|b| b.0 == addr as usize) else { return 0 };
    let (base, len) = blocks.swap_remove(i);
    let _ = size;
    // SAFETY: a block this module mapped.
    (unsafe { libc::munmap(base as *mut c_void, len) } == 0) as i32
}

pub unsafe extern "win64" fn virtual_protect(addr: *const c_void, size: usize, protect: u32, old: *mut u32) -> i32 {
    let start = addr as usize & !(PAGE - 1);
    let end = (addr as usize + size.max(1)).div_ceil(PAGE) * PAGE;
    if !old.is_null() {
        let was = crate::sys::query(addr as usize).map_or(0x04, |r| r.protect);
        unsafe { *old = was };
    }
    // SAFETY: changes protection of pages the caller names, as VirtualProtect would.
    let ok = unsafe { libc::mprotect(start as *mut c_void, end - start, linux_prot(protect)) } == 0;
    crate::sys::invalidate_maps();
    ok as i32
}

pub unsafe extern "win64" fn flush_instruction_cache(_p: Handle, _a: *const c_void, _n: usize) -> i32 {
    1 // coherent on x86-64
}
}

use memory::{flush_instruction_cache, virtual_alloc, virtual_free, virtual_protect};

unsafe extern "win64" fn get_current_process() -> Handle {
    usize::MAX as Handle
}

unsafe extern "win64" fn get_current_process_id() -> u32 {
    std::process::id()
}

unsafe extern "win64" fn get_environment_variable_w(name: *const u16, buf: *mut u16, cap: u32) -> u32 {
    let mut n = 0usize;
    while unsafe { *name.add(n) } != 0 {
        n += 1;
    }
    let name = String::from_utf16_lossy(unsafe { core::slice::from_raw_parts(name, n) });
    let Ok(v) = std::env::var(&name) else { return 0 };
    let w: alloc::vec::Vec<u16> = v.encode_utf16().collect();
    if w.len() + 1 > cap as usize {
        return w.len() as u32 + 1;
    }
    unsafe {
        core::ptr::copy_nonoverlapping(w.as_ptr(), buf, w.len());
        *buf.add(w.len()) = 0;
    }
    w.len() as u32
}

unsafe extern "win64" fn get_async_key_state(vk: i32) -> i16 {
    if async_key_down(vk) { i16::MIN } else { 0 }
}

unsafe extern "win64" fn get_foreground_window() -> Hwnd {
    core::ptr::null_mut()
}
unsafe extern "win64" fn get_window_thread_process_id(_h: Hwnd, _pid: *mut u32) -> u32 {
    0
}
unsafe extern "win64" fn get_window_long_ptr_w(_h: Hwnd, _i: i32) -> isize {
    0
}
unsafe extern "win64" fn set_window_long_ptr_w(_h: Hwnd, _i: i32, _v: isize) -> isize {
    0
}
unsafe extern "win64" fn call_window_proc_w(_p: isize, _h: Hwnd, _m: u32, _w: usize, _l: isize) -> isize {
    0
}

static API: Win32Api = Win32Api {
    virtual_alloc,
    virtual_free,
    virtual_protect,
    flush_instruction_cache,
    get_current_process,
    get_current_process_id,
    get_environment_variable_w,
    get_async_key_state,
    get_foreground_window,
    get_window_thread_process_id,
    get_window_long_ptr_w,
    set_window_long_ptr_w,
    call_window_proc_w,
};

/// The Win32 calls VIper uses, served by this module.
pub fn api() -> Option<&'static Win32Api> {
    Some(&API)
}

// --- The helpers of the Windows module ------------------------------------------------------------

pub unsafe fn find_module(_name: &str) -> Option<*const u8> {
    None
}

pub unsafe fn find_export(_module_base: *const u8, _name: &str) -> Option<*const c_void> {
    None
}

/// Resolves only the Holo runtime entries (`vodka.exe`'s `HoloRefreshV1` and `HoloSubmitV1` on
/// Windows), to the PengVIn equivalents.
pub unsafe fn resolve_proc(module: &str, name: &str) -> Option<*const c_void> {
    let h = host()?;
    if !module.eq_ignore_ascii_case("vodka.exe") {
        return None;
    }
    match name {
        "HoloRefreshV1" => Some(h.refresh as *const c_void),
        "HoloSubmitV1" => Some(h.submit as *const c_void),
        _ => None,
    }
}

pub fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Whether the game's buffers are the graphics card's own: one the game makes is written through its CPU
/// pointer and seen by the card, and nothing has to be told of a write.
pub fn native_buffers() -> bool {
    host().is_some_and(|h| h.content.is_some())
}

/// Whether keys and controller are to be asked of the host, whatever is known of a window.
pub fn host_input() -> bool {
    host().is_some_and(|h| h.own_input)
}

/// Where the CPU reads the content of the buffer `record`; `None` when the record's own pointer says it.
pub fn buffer_content(record: usize) -> Option<usize> {
    host().and_then(|h| h.content).map(|f| f(record))
}

pub fn async_key_down(vk: i32) -> bool {
    host().is_some_and(|h| (h.key_down)(vk))
}

/// No game window handle exists for VIper under PengVIn.
pub fn focused_window() -> Option<Hwnd> {
    None
}

pub unsafe fn get_window_long_ptr(_hwnd: Hwnd, _index: i32) -> isize {
    0
}

pub unsafe fn set_window_long_ptr(_hwnd: Hwnd, _index: i32, _new_val: isize) -> isize {
    0
}

pub unsafe fn call_window_proc(_prev: isize, _hwnd: Hwnd, _msg: u32, _wparam: usize, _lparam: isize) -> isize {
    0
}

pub fn current_process_id() -> u32 {
    std::process::id()
}

pub fn xinput_get_state(user_index: u32) -> Option<XInputState> {
    if user_index != 0 {
        return None;
    }
    host().and_then(|h| (h.pad)())
}
