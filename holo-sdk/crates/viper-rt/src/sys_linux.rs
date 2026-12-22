//! The OS layer on Linux (PengVIn): the same API as the Windows `sys.rs`, on Rust's `std` and
//! `libc` instead of the game's import slots.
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
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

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
    // SAFETY: plain syscall without arguments.
    unsafe { libc::gettid() as u32 }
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
    if !s.ends_with('/') {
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
    MAPS_STAMP.fetch_add(1, Ordering::Relaxed);
    true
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
