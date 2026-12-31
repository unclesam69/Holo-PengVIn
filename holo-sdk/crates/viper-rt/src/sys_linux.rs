//! The OS layer of a hosted mod (PengVIn on Linux, EngineHook on Windows): the same API as the
//! freestanding `sys.rs`, on Rust's `std` and `libc` instead of the game's import slots.
//!
//! Paths stay UTF-16 [`WidePath`]s so the code above is unchanged. They are turned into Linux paths
//! at the edge: `\` becomes `/`. [`exe_dir`] is the mod's data folder (set by the PengVIn glue
//! with [`set_base_dir`]), which stands in for the game folder VIper writes beside on Windows.

extern crate std;

use alloc::string::String;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::ffi::c_void;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicUsize, Ordering};
#[cfg(target_os = "linux")]
use core::sync::atomic::{AtomicBool, AtomicU32};

use std::io::{Read, Write};
use std::path::PathBuf;

// --- CRT -------------------------------------------------------------------------------------------

pub fn abort() -> ! {
    std::process::abort()
}

/// # Safety
/// As C `memcpy`.
pub unsafe fn memcpy(d: *mut c_void, s: *const c_void, n: usize) -> *mut c_void {
    unsafe { libc::memcpy(d, s, n) }
}
/// # Safety
/// As C `memmove`.
pub unsafe fn memmove(d: *mut c_void, s: *const c_void, n: usize) -> *mut c_void {
    unsafe { libc::memmove(d, s, n) }
}
/// # Safety
/// As C `memset`.
pub unsafe fn memset(d: *mut c_void, c: i32, n: usize) -> *mut c_void {
    unsafe { libc::memset(d, c, n) }
}
/// # Safety
/// As C `memcmp`.
pub unsafe fn memcmp(a: *const c_void, b: *const c_void, n: usize) -> i32 {
    unsafe { libc::memcmp(a, b, n) }
}

/// Kept for API parity; the `.so` uses `std`'s allocator.
pub struct GameHeap;

unsafe impl GlobalAlloc for GameHeap {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        unsafe { std::alloc::System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { std::alloc::System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        unsafe { std::alloc::System.realloc(p, l, new) }
    }
}

// --- Threads, locks, time ----------------------------------------------------------------------------

/// Starts a thread running `f(arg)`. It must not touch game state.
///
/// # Safety
/// `f` must be sound to run on another thread with `arg`, which must stay valid while `f` uses it.
pub unsafe fn spawn_thread(f: unsafe extern "win64" fn(*mut c_void) -> u32, arg: *mut c_void) -> bool {
    let arg = arg as usize;
    std::thread::Builder::new()
        .name(String::from("viper-worker"))
        .spawn(move || unsafe {
            f(arg as *mut c_void);
        })
        .is_ok()
}

pub fn sleep_ms(ms: u32) {
    std::thread::sleep(std::time::Duration::from_millis(ms as u64));
}

/// The kernel thread id (unique among live threads, as on Windows).
pub fn thread_id() -> u32 {
    // SAFETY: plain calls without arguments.
    #[cfg(target_os = "linux")]
    unsafe {
        libc::gettid() as u32
    }
    #[cfg(windows)]
    unsafe {
        windows::GetCurrentThreadId()
    }
}

static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// Milliseconds on a monotonic clock (arbitrary origin).
pub fn now_ms() -> u64 {
    now_us() / 1000
}

/// Microseconds on the same monotonic clock as [`now_ms`].
pub fn now_us() -> u64 {
    EPOCH.get_or_init(std::time::Instant::now).elapsed().as_micros() as u64
}

/// A spin-then-yield lock word. Zero is unlocked, so it can be a `static` or live in shared memory,
/// like the `SRWLOCK` it replaces.
fn lock_word(word: &AtomicUsize) {
    let mut spins = 0u32;
    while word.compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed).is_err() {
        spins += 1;
        if spins < 64 {
            core::hint::spin_loop();
        } else {
            std::thread::yield_now();
        }
    }
}

fn unlock_word(word: &AtomicUsize) {
    word.store(0, Ordering::Release);
}

pub struct Mutex<T> {
    lock: AtomicUsize,
    value: UnsafeCell<T>,
}

unsafe impl<T: Send> Sync for Mutex<T> {}
unsafe impl<T: Send> Send for Mutex<T> {}

impl<T> Mutex<T> {
    pub const fn new(v: T) -> Self {
        Self {
            lock: AtomicUsize::new(0),
            value: UnsafeCell::new(v),
        }
    }
    pub fn lock(&self) -> MutexGuard<'_, T> {
        lock_word(&self.lock);
        MutexGuard { m: self }
    }
}

/// Takes a lock word that lives anywhere, e.g. in memory mods share.
///
/// # Safety
/// `lock` must point at a zero-initialised, pointer-aligned word that stays valid.
pub unsafe fn srw_acquire(lock: *mut usize) {
    lock_word(unsafe { AtomicUsize::from_ptr(lock) });
}

/// Releases a lock taken with [`srw_acquire`].
///
/// # Safety
/// The calling thread must hold `lock`.
pub unsafe fn srw_release(lock: *mut usize) {
    unlock_word(unsafe { AtomicUsize::from_ptr(lock) });
}

pub struct MutexGuard<'a, T> {
    m: &'a Mutex<T>,
}

impl<T> Deref for MutexGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.m.value.get() }
    }
}
impl<T> DerefMut for MutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.m.value.get() }
    }
}
impl<T> Drop for MutexGuard<'_, T> {
    fn drop(&mut self) {
        unlock_word(&self.m.lock);
    }
}

// --- Debug output and files ----------------------------------------------------------------------------

/// Where the debugger channel goes on Linux: a sink the PengVIn glue installs (its log), else stderr.
static DEBUG_SINK: AtomicUsize = AtomicUsize::new(0);

/// Routes [`debug_string`] to `sink` (an `fn(&str)`).
pub fn set_debug_sink(sink: fn(&str)) {
    DEBUG_SINK.store(sink as usize, Ordering::Release);
}

/// Sends a NUL-terminated string to the debugger channel.
pub fn debug_string(s: &[u8]) {
    let text = s.strip_suffix(&[0]).unwrap_or(s);
    let text = String::from_utf8_lossy(text);
    let sink = DEBUG_SINK.load(Ordering::Acquire);
    if sink != 0 {
        // SAFETY: only `set_debug_sink` stores here, an `fn(&str)`.
        let f: fn(&str) = unsafe { core::mem::transmute(sink) };
        f(text.trim_end());
    } else {
        std::eprintln!("{}", text.trim_end());
    }
}

/// A NUL-terminated UTF-16 path.
#[derive(Clone)]
pub struct WidePath(Vec<u16>);

impl WidePath {
    /// The path plus `suffix` (e.g. `".tmp"`).
    pub fn with_suffix(&self, suffix: &str) -> Self {
        let mut v = self.0.clone();
        v.pop();
        v.extend(suffix.encode_utf16());
        v.push(0);
        Self(v)
    }

    /// The path without its terminating NUL.
    pub fn units(&self) -> &[u16] {
        &self.0[..self.0.len() - 1]
    }

    /// Joins UTF-16 parts and a UTF-8 tail.
    pub fn join(parts: &[&[u16]], tail: &str) -> Self {
        let mut v: Vec<u16> = parts.iter().flat_map(|p| p.iter().copied()).collect();
        v.extend(tail.encode_utf16());
        v.push(0);
        Self(v)
    }

    /// The Linux path: `\` separators become `/`.
    pub fn to_path(&self) -> PathBuf {
        PathBuf::from(String::from_utf16_lossy(self.units()).replace('\\', "/"))
    }
}

/// An open file.
pub struct File(std::fs::File);

impl File {
    /// Creates (or truncates) a file for writing.
    pub fn create(path: &WidePath) -> Option<Self> {
        std::fs::File::create(path.to_path()).ok().map(Self)
    }

    /// Opens a file for appending, creating it if needed.
    pub fn append(path: &WidePath) -> Option<Self> {
        std::fs::OpenOptions::new().append(true).create(true).open(path.to_path()).ok().map(Self)
    }

    /// Writes all of `data`. Returns whether it worked.
    pub fn write(&mut self, data: &[u8]) -> bool {
        self.0.write_all(data).is_ok()
    }

    pub fn flush(&mut self) {
        let _ = self.0.flush();
    }
}

/// Why [`read_file_checked`] returned no data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadError {
    NotFound,
    TooBig { size: u64, max: usize },
}

impl core::fmt::Display for ReadError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        const MIB: u64 = 1024 * 1024;
        match *self {
            Self::NotFound => f.write_str("not found"),
            Self::TooBig { size, max } if max as u64 >= MIB => {
                write!(f, "is {} MB; the limit is {} MB", size.div_ceil(MIB), max as u64 / MIB)
            }
            Self::TooBig { size, max } => write!(f, "is {size} bytes; the limit is {max} bytes"),
        }
    }
}

/// Reads a whole file of at most `max` bytes. A longer file is an error, never a cut-off copy.
pub fn read_file_checked(path: &WidePath, max: usize) -> Result<Vec<u8>, ReadError> {
    let mut f = std::fs::File::open(path.to_path()).map_err(|_| ReadError::NotFound)?;
    if let Some(size) = f.metadata().ok().map(|m| m.len()).filter(|&s| s > max as u64) {
        return Err(ReadError::TooBig { size, max });
    }
    let mut out = Vec::new();
    let n = (&mut f).take(max as u64 + 1).read_to_end(&mut out).map_err(|_| ReadError::NotFound)?;
    if n > max {
        return Err(ReadError::TooBig { size: n as u64, max });
    }
    Ok(out)
}

/// Reads a whole small file of at most `max` bytes.
pub fn read_file(path: &WidePath, max: usize) -> Option<Vec<u8>> {
    read_file_checked(path, max).ok()
}

static BASE_DIR: std::sync::Mutex<Vec<u16>> = std::sync::Mutex::new(Vec::new());

/// Sets the folder [`exe_dir`] reports (the mod's data folder under PengVIn).
pub fn set_base_dir(dir: &std::path::Path) {
    let mut s = dir.to_string_lossy().into_owned();
    if !s.ends_with(['/', '\\']) {
        s.push('/');
    }
    *BASE_DIR.lock().unwrap_or_else(|e| e.into_inner()) = s.encode_utf16().collect();
}

/// The folder VIper keeps its files in, UTF-16 with a trailing separator (empty if unknown).
pub fn exe_dir() -> Vec<u16> {
    BASE_DIR.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Kept for API parity: there are no Windows file attributes; folders report `0x10`.
pub fn file_attributes(path: &WidePath) -> Option<u32> {
    let m = std::fs::metadata(path.to_path()).ok()?;
    Some(if m.is_dir() { 0x10 } else { 0x80 })
}

pub fn is_dir(path: &WidePath) -> bool {
    path.to_path().is_dir()
}

pub fn create_dir(path: &WidePath) -> bool {
    let p = path.to_path();
    let _ = std::fs::create_dir(&p);
    p.is_dir()
}

pub fn delete_file(path: &WidePath) -> bool {
    let p = path.to_path();
    let _ = std::fs::remove_file(&p);
    !p.exists()
}

pub fn rename_replace(from: &WidePath, to: &WidePath) -> bool {
    std::fs::rename(from.to_path(), to.to_path()).is_ok()
}

/// Writes a whole file through `<path>.tmp`, so a reader sees the old or the new contents.
pub fn write_file_atomic(path: &WidePath, data: &[u8]) -> bool {
    let tmp = path.with_suffix(".tmp");
    let written = File::create(&tmp).is_some_and(|mut f| {
        let ok = f.write(data);
        let _ = f.0.sync_all();
        ok
    });
    if written && rename_replace(&tmp, path) {
        return true;
    }
    delete_file(&tmp);
    File::create(path).is_some_and(|mut f| f.write(data))
}

/// One entry of a folder listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// Last-write time in Windows `FILETIME` units (100 ns since 1601), as on Windows.
    pub modified: u64,
}

fn filetime(t: std::io::Result<std::time::SystemTime>) -> u64 {
    const UNIX_TO_1601: u64 = 11_644_473_600 * 10_000_000;
    t.ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| UNIX_TO_1601 + (d.as_nanos() / 100) as u64)
}

pub fn list_dir(dir: &WidePath) -> Option<Vec<DirEntry>> {
    let rd = std::fs::read_dir(dir.to_path()).ok()?;
    let mut out = Vec::new();
    for e in rd.flatten().take(4096) {
        let Ok(m) = e.metadata() else { continue };
        out.push(DirEntry {
            name: e.file_name().to_string_lossy().into_owned(),
            is_dir: m.is_dir(),
            size: m.len(),
            modified: filetime(m.modified()),
        });
    }
    Some(out)
}

pub fn file_stamp(path: &WidePath) -> Option<(u64, u64)> {
    let m = std::fs::metadata(path.to_path()).ok()?;
    Some((m.len(), filetime(m.modified())))
}

// --- Loading DLLs (not on Linux) -------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryLoader {
    GameW,
    GameA,
    HostW,
}

impl LibraryLoader {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GameW => "game LoadLibraryExW",
            Self::GameA => "game LoadLibraryExA",
            Self::HostW => "host LoadLibraryExW",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadLibraryError {
    pub host_last_error: Option<u32>,
}

/// Hot reload of Windows mod DLLs does not exist under PengVIn.
pub fn load_library_ex(_path: &WidePath, _ansi: Option<&[u8]>) -> Result<(usize, LibraryLoader), LoadLibraryError> {
    Err(LoadLibraryError { host_last_error: None })
}

pub fn load_library(path: &WidePath, ansi: Option<&[u8]>) -> Option<usize> {
    load_library_ex(path, ansi).ok().map(|(m, _)| m)
}

// --- Process-wide memory ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
/// Commits `size` bytes of zeroed read-write memory at exactly `addr`; `false` if any of it is taken.
pub fn alloc_at(addr: usize, size: usize) -> bool {
    // SAFETY: MAP_FIXED_NOREPLACE never replaces an existing mapping.
    let p = unsafe {
        libc::mmap(
            addr as *mut c_void,
            size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED_NOREPLACE,
            -1,
            0,
        )
    };
    if p == libc::MAP_FAILED {
        return false;
    }
    if p as usize != addr {
        unsafe { libc::munmap(p, size) };
        return false;
    }
    invalidate_maps();
    true
}

/// Commits `size` bytes of zeroed read-write memory at exactly `addr`; `false` if any of it is taken.
#[cfg(windows)]
pub fn alloc_at(addr: usize, size: usize) -> bool {
    // SAFETY: a new reservation at a stated place never replaces an existing one.
    let p = unsafe { windows::VirtualAlloc(addr as *mut c_void, size, 0x3000, 0x04) } as usize;
    if p != 0 && p != addr {
        // (The place was rounded down: not where the caller asked.)
        unsafe { windows::VirtualFree(p as *mut c_void, 0, 0x8000) };
    }
    p == addr && p != 0
}

/// The Win32 calls of this module.
#[cfg(windows)]
mod windows {
    use core::ffi::c_void;

    #[repr(C)]
    #[derive(Default)]
    pub struct MemoryBasicInformation {
        pub base: usize,
        pub allocation_base: usize,
        pub allocation_protect: u32,
        pub partition: u32,
        pub size: usize,
        pub state: u32,
        pub protect: u32,
        pub kind: u32,
        pub pad: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetCurrentThreadId() -> u32;
        pub fn VirtualAlloc(at: *mut c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
        pub fn VirtualFree(at: *mut c_void, size: usize, kind: u32) -> i32;
        pub fn VirtualQuery(at: *const c_void, out: *mut MemoryBasicInformation, len: usize) -> usize;
    }
}

/// What the OS says about the page at `addr`, with Windows `PAGE_*` protection values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub base: usize,
    pub size: usize,
    pub committed: bool,
    pub protect: u32,
}

impl Region {
    pub fn readable(&self) -> bool {
        self.committed && self.protect & 0x100 == 0 && self.protect & 0xEE != 0
    }
    pub fn writable(&self) -> bool {
        self.committed && self.protect & 0x100 == 0 && self.protect & 0xCC != 0
    }
    pub fn executable(&self) -> bool {
        self.committed && self.protect & 0x100 == 0 && self.protect & 0xF0 != 0
    }
}

pub use regions::{invalidate_maps, query, stop_maps};

/// On Windows one address can be asked about by itself. But the system goes through every page of the region
/// it lies in (3 microseconds for a megabyte), and the game has regions of gigabytes: with thousands of
/// questions a frame the game stood still. So big regions are kept for a moment; small ones are always asked.
#[cfg(windows)]
mod regions {
    use super::*;
    use core::sync::atomic::AtomicBool;
    use std::sync::Mutex;

    /// From this size on a region is kept. (Below it a question takes 15 microseconds at most.)
    const BIG: usize = 4 << 20;
    /// Kept this long (ms); a question after [`FRESH`] has it looked at again in the background.
    const KEPT: u64 = 1000;
    const FRESH: u64 = 250;

    #[derive(Clone, Copy)]
    struct Kept {
        region: Region,
        at_ms: u64,
        /// It is being looked at again.
        asked: bool,
    }

    /// By address; none over another.
    static BIG_ONES: Mutex<Vec<Kept>> = Mutex::new(Vec::new());
    /// What was let go in [`invalidate_maps`] must not come back from a question begun before.
    static STAMP: AtomicUsize = AtomicUsize::new(0);
    static WORKING: AtomicBool = AtomicBool::new(false);
    static STOP: AtomicBool = AtomicBool::new(false);

    fn big_ones() -> std::sync::MutexGuard<'static, Vec<Kept>> {
        BIG_ONES.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn ask(addr: usize) -> Option<(Region, usize)> {
        const COMMIT: u32 = 0x1000;
        let mut m = windows::MemoryBasicInformation::default();
        let len = core::mem::size_of_val(&m);
        // SAFETY: the system writes `len` bytes at most.
        let got = unsafe { windows::VirtualQuery(addr as *const c_void, &mut m, len) };
        (got == len).then(|| (Region { base: m.base, size: m.size, committed: m.state == COMMIT, protect: m.protect }, m.allocation_base))
    }

    /// The answer begins at the page asked for, not where the region does: for a big one also the part
    /// before it, if that is all one with it.
    fn whole(addr: usize) -> Option<Region> {
        let (r, start) = ask(addr)?;
        if r.size < BIG || start == 0 || start >= r.base {
            return Some(r);
        }
        match ask(start) {
            Some((w, _)) if w.base + w.size == r.base + r.size && (w.committed, w.protect) == (r.committed, r.protect) => Some(w),
            _ => Some(r),
        }
    }

    fn at(all: &[Kept], addr: usize) -> Option<usize> {
        let i = all.partition_point(|k| k.region.base + k.region.size <= addr);
        all.get(i).filter(|k| k.region.base <= addr).map(|_| i)
    }

    fn keep(r: Region, stamp: usize) {
        if r.size < BIG {
            return;
        }
        let mut all = big_ones();
        if STAMP.load(Ordering::Relaxed) != stamp {
            return;
        }
        let now = now_ms();
        let end = r.base + r.size;
        all.retain(|k| (k.region.base >= end || k.region.base + k.region.size <= r.base) && now.saturating_sub(k.at_ms) < KEPT);
        let i = all.partition_point(|k| k.region.base < r.base);
        all.insert(i, Kept { region: r, at_ms: now, asked: false });
    }

    /// Looks at the regions marked for it, on a thread of its own.
    fn look_again() {
        if STOP.load(Ordering::Acquire) || WORKING.swap(true, Ordering::AcqRel) {
            return;
        }
        let started = std::thread::Builder::new().name("holo-maps".into()).spawn(|| {
            let stamp = STAMP.load(Ordering::Relaxed);
            let old: Vec<Region> = big_ones().iter().filter(|k| k.asked).map(|k| k.region).collect();
            for r in old {
                match ask(r.base).map(|a| a.0) {
                    Some(new) if new.size >= BIG => keep(new, stamp),
                    // It isn't there any more, or not in one piece.
                    _ => big_ones().retain(|k| k.region.base != r.base),
                }
            }
            WORKING.store(false, Ordering::Release);
        });
        if started.is_err() {
            WORKING.store(false, Ordering::Release);
        }
    }

    /// The region `addr` lies in.
    pub fn query(addr: usize) -> Option<Region> {
        let now = now_ms();
        let stamp = STAMP.load(Ordering::Relaxed);
        let mut again = false;
        let found = {
            let mut all = big_ones();
            at(&all, addr).filter(|&i| now.saturating_sub(all[i].at_ms) < KEPT).map(|i| {
                let k = &mut all[i];
                if now.saturating_sub(k.at_ms) >= FRESH && !k.asked {
                    k.asked = true;
                    again = true;
                }
                k.region
            })
        };
        if again {
            look_again();
        }
        found.or_else(|| {
            let r = whole(addr)?;
            keep(r, stamp);
            Some(r)
        })
    }

    /// Lets go of what is kept, after a protection change or a new allocation.
    pub fn invalidate_maps() {
        let mut all = big_ones();
        STAMP.fetch_add(1, Ordering::Relaxed);
        all.clear();
    }

    /// Starts no more background looks and waits for the one under way.
    pub fn stop_maps() {
        STOP.store(true, Ordering::Release);
        for _ in 0..500 {
            if !WORKING.load(Ordering::Acquire) {
                break;
            }
            sleep_ms(1);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn big_regions_are_asked_about_once() {
            const SIZE: usize = 256 << 20;
            // SAFETY: an allocation of our own, given back at the end.
            unsafe {
                let p = windows::VirtualAlloc(core::ptr::null_mut(), SIZE, 0x3000, 0x04) as usize;
                assert!(p != 0);
                core::ptr::write_bytes(p as *mut u8, 1, SIZE);
                let far = p + SIZE - 100;
                // Only what lies behind the address is gone through: near the end that is little.
                assert!(query(far).unwrap().writable());
                let r = query(p + SIZE / 2).unwrap();
                assert!((r.base, r.size) == (p, SIZE) && r.writable());
                let since = std::time::Instant::now();
                for i in 0..20_000 {
                    assert_eq!(query(p + i * 4096).unwrap().base, p);
                }
                // (Asked one by one that is 16 s.)
                assert!(since.elapsed().as_millis() < 500, "{:?}", since.elapsed());
                // Small ones are always seen as they are.
                let own = 5u64;
                assert!(query(&own as *const u64 as usize).unwrap().readable());
                assert!(!query(0x10).is_some_and(|r| r.readable()));
                windows::VirtualFree(p as *mut c_void, 0, 0x8000);
                invalidate_maps();
                assert!(!query(far).unwrap().readable());
            }
        }
    }
}

/// On Linux the mappings are read as a whole and kept for a moment.
#[cfg(target_os = "linux")]
mod regions {
use super::*;

/// `r`/`w`/`x` to the matching Windows `PAGE_*` value.
fn page_protect(r: bool, w: bool, x: bool) -> u32 {
    match (r, w, x) {
        (_, true, true) => 0x40,
        (_, false, true) if r => 0x20,
        (_, false, true) => 0x10,
        (_, true, false) => 0x04,
        (true, false, false) => 0x02,
        _ => 0x01,
    }
}

/// `[start, end, protect]` of every mapping, sorted, from `/proc/self/maps`.
struct Maps {
    stamp: u32,
    at_ms: u64,
    spans: Vec<(usize, usize, u32)>,
}

static MAPS: std::sync::Mutex<Option<Maps>> = std::sync::Mutex::new(None);
static MAPS_STAMP: AtomicU32 = AtomicU32::new(0);
static MAPS_BUSY: AtomicBool = AtomicBool::new(false);

fn read_maps() -> Vec<(usize, usize, u32)> {
    let Ok(text) = std::fs::read_to_string("/proc/self/maps") else { return Vec::new() };
    let mut spans = Vec::with_capacity(text.lines().count());
    for line in text.lines() {
        let mut it = line.split_ascii_whitespace();
        let (Some(range), Some(perms)) = (it.next(), it.next()) else { continue };
        let Some((a, b)) = range.split_once('-') else { continue };
        let (Ok(a), Ok(b)) = (usize::from_str_radix(a, 16), usize::from_str_radix(b, 16)) else { continue };
        let p = perms.as_bytes();
        if p.len() < 3 {
            continue;
        }
        spans.push((a, b, page_protect(p[0] == b'r', p[1] == b'w', p[2] == b'x')));
    }
    spans
}

/// Reads the mappings again and keeps them, unless another thread is at it.
fn refresh_maps(stamp: u32) -> bool {
    if MAPS_BUSY.swap(true, Ordering::Acquire) {
        return false;
    }
    let at_ms = now_ms();
    let spans = read_maps();
    *MAPS.lock().unwrap_or_else(|e| e.into_inner()) = Some(Maps { stamp, at_ms, spans });
    MAPS_BUSY.store(false, Ordering::Release);
    true
}

/// Background reads under way, and whether new ones may start.
static MAPS_THREADS: AtomicU32 = AtomicU32::new(0);
static MAPS_STOP: AtomicBool = AtomicBool::new(false);

/// Refreshes the mappings on a thread of their own: the game has so many that reading them takes a
/// frame's time.
fn refresh_maps_behind(stamp: u32) {
    if MAPS_STOP.load(Ordering::Acquire) || MAPS_THREADS.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Relaxed).is_err() {
        return;
    }
    let started = std::thread::Builder::new().name("holo-maps".into()).spawn(move || {
        refresh_maps(stamp);
        MAPS_THREADS.store(0, Ordering::Release);
    });
    if started.is_err() {
        MAPS_THREADS.store(0, Ordering::Release);
    }
}

/// Starts no more background reads and waits for the one under way, before the library may go.
pub fn stop_maps() {
    MAPS_STOP.store(true, Ordering::Release);
    for _ in 0..500 {
        if MAPS_THREADS.load(Ordering::Acquire) == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// The region `addr` lies in. Mappings are cached; after 250 ms they are read again in the
/// background, and until that is done (some tens of ms) the ones at hand answer. An address the
/// cache does not hold reads them at once.
pub fn query(addr: usize) -> Option<Region> {
    let find = |spans: &[(usize, usize, u32)]| {
        let i = spans.partition_point(|s| s.1 <= addr);
        spans.get(i).filter(|s| s.0 <= addr).map(|&(a, b, p)| Region { base: a, size: b - a, committed: true, protect: p })
    };
    let now = now_ms();
    let stamp = MAPS_STAMP.load(Ordering::Relaxed);
    {
        let g = MAPS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = g.as_ref() {
            let age = now.saturating_sub(m.at_ms);
            // (Older than a second nothing has asked for a while: not worth trusting.)
            if m.stamp == stamp && age < 1000 {
                if let Some(r) = find(&m.spans) {
                    if age >= 250 {
                        refresh_maps_behind(stamp);
                    }
                    return Some(r);
                }
            }
        }
    }
    // Another thread may be reading them, perhaps from before a change this caller made: wait for it
    // and read again.
    for _ in 0..200 {
        if refresh_maps(stamp) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let g = MAPS.lock().unwrap_or_else(|e| e.into_inner());
    g.as_ref().and_then(|m| find(&m.spans))
}

/// Drops the cached mappings, after a protection change or a new mapping.
pub fn invalidate_maps() {
    MAPS_STAMP.fetch_add(1, Ordering::Relaxed);
}
}
