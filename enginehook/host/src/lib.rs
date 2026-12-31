//! Loads PengVIn's native mods into EngineHook, on Windows.
//!
//! EngineHook maps the title and runs it in its own process, as PengVIn does, so a mod's calls into the
//! title work alike. What a mod asks of its host comes through one table (`pengvin_mod::HostApi`). This
//! library fills it: [`hooks`] on the title's functions, [`natives`] on its script thread, [`input`],
//! events between the mods, a log for each. What no mod here needs answers "no" ([`table`]).
//!
//! EngineHook (built with its feature `native-mods`) loads this library before it maps the title and calls
//! [`enginehook_mods_start`] when all of its own places are written and no instruction of the title has run.
//! The other way round there are three functions of its own in [`Title`].

#![cfg(all(windows, target_arch = "x86_64"))]

mod hooks;
mod input;
mod log;
mod memory;
mod mods;
mod natives;
mod table;

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::OnceLock;

/// The version of [`Title`]: raised with every change to it.
pub const VERSION: u32 = 1;

/// The mapped title, as EngineHook hands it over.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Title {
    /// `size_of::<Title>()`.
    pub size: u32,
    /// [`VERSION`].
    pub version: u32,
    pub image_base: usize,
    pub image_size: u32,
    /// The time stamp in the title's header: which build it is.
    pub timestamp: u32,
    /// The folder of the native mods: UTF-16, zero at the end.
    pub folder: *const u16,
    /// The title's own thread storage of the calling thread, 0 without one.
    pub tls_block: extern "C" fn() -> usize,
    /// Where the CPU reads the content of the title's buffer record, 0 when nowhere.
    pub content: unsafe extern "C" fn(record: usize) -> usize,
    /// A line for EngineHook's own log: 0 error, 1 warning, else a note; UTF-8.
    pub log: unsafe extern "C" fn(level: u8, text: *const u8, len: usize),
}

// SAFETY: plain values, and functions that any thread may call.
unsafe impl Send for Title {}
// SAFETY: as above.
unsafe impl Sync for Title {}

static TITLE: OnceLock<Title> = OnceLock::new();

pub(crate) fn title() -> Option<&'static Title> {
    TITLE.get()
}

/// Loads the mods and writes their hooks. Returns how many mods are in, or -1: another version, called twice, or a hook could not
/// be written, and then the title must not run.
///
/// # Safety
/// `title` points to a [`Title`] of `size` bytes; the title is mapped, its places are written, and none of its
/// threads runs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn enginehook_mods_start(title: *const Title) -> i32 {
    // SAFETY: the caller's promise; the two leading fields first.
    let (size, version) = unsafe { ((&raw const (*title).size).read(), (&raw const (*title).version).read()) };
    if version != VERSION || size as usize != size_of::<Title>() {
        return -1;
    }
    // SAFETY: as above.
    let title = unsafe { *title };
    if TITLE.set(title).is_err() {
        return -1;
    }
    std::panic::catch_unwind(|| {
        // SAFETY: a string with its zero, by the caller's promise.
        let folder = unsafe { wide_path(title.folder) };
        mods::start(&folder)
    })
    .unwrap_or(-1)
}

/// Where the CPU reads the content of the title's buffer `record`: for the mods, which look this function up by its name.
///
/// # Safety
/// A live buffer record of the title's.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn enginehook_buffer_content(record: usize) -> usize {
    // SAFETY: the caller's promise.
    title().map_or(0, |t| unsafe { (t.content)(record) })
}

/// # Safety
/// Null, or UTF-16 with a zero at the end.
unsafe fn wide_path(p: *const u16) -> PathBuf {
    use std::os::windows::ffi::OsStringExt as _;
    if p.is_null() {
        return PathBuf::new();
    }
    // SAFETY: the caller's promise.
    let units = unsafe {
        let len = (0..).take_while(|&i| *p.add(i) != 0).count();
        std::slice::from_raw_parts(p, len)
    };
    std::ffi::OsString::from_wide(units).into()
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn GetLastError() -> u32;
    fn GetCurrentThreadId() -> u32;
}
