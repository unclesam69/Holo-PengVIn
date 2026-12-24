//! PengVIn glue: runs this VIper mod as a native Linux PengVIn mod (ABI v1).
//!
//! PengVIn maps the game image and runs its code in this process, so VIper's engine calls work
//! as they do on Windows once they use the Windows calling convention. What the VIper patcher did
//! on Windows happens here instead:
//! * the link block gets the game base, timestamp and slot from the host;
//! * the input hook becomes PengVIn's per-frame `tick` on the game's script thread;
//! * the game folder VIper keeps its files beside becomes the mod's data folder.

extern crate std;

use alloc::format;
use alloc::string::String;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use viper::__private::rt::win32;

use pengvin_mod::{Host, LogLevel, NativeMod, declare_mod};
use viper::__private::rt::layout::{self, Link, LINK_MAGIC};

/// The host's log call for [`log_line`], stored as the `Host` handle's address.
static HOST: AtomicUsize = AtomicUsize::new(0);

fn log_line(text: &str) {
    let h = HOST.load(Ordering::Acquire);
    if h != 0 {
        // SAFETY: `HOST` holds the address of the leaked `Host` set in `init`.
        let host: &Host = unsafe { &*(h as *const Host) };
        host.log(LogLevel::Info, text);
    }
}

/// Detours the game function at `rva` (whose entry must read `prologue`) to `detour` through
/// PengVIn, which allocates the trampoline near the title image; the trampoline lands in `orig`.
pub(crate) fn install_game_detour(rva: u32, prologue: &[u8], detour: usize, orig: &core::sync::atomic::AtomicUsize) -> Result<(), String> {
    let host = host_ref().ok_or_else(|| String::from("no PengVIn host"))?;
    let target = host.title_base() + rva as usize;
    // SAFETY: the caller names a Win64 function entry and a detour with its signature.
    if unsafe { host.hooks().install_detour_into(target, Some(prologue), detour, orig) } {
        Ok(())
    } else {
        Err(format!("PengVIn refused the detour at {rva:#x}"))
    }
}

/// Removes a detour [`install_game_detour`] put at `rva`.
pub(crate) fn remove_game_detour(rva: u32) -> bool {
    let Some(host) = host_ref() else { return false };
    // SAFETY: our own detour; the trampoline page stays mapped for threads still inside it.
    unsafe { host.hooks().remove_detour(host.title_base() + rva as usize) }
}

/// The mod's data folder, once PengVIn has started the mod.
pub(crate) fn data_dir() -> Option<&'static str> {
    host_ref().map(|h| h.data_dir())
}

fn host_ref() -> Option<&'static Host> {
    let h = HOST.load(Ordering::Acquire);
    // SAFETY: `HOST` holds the address of the mod's `Host`, alive until `shutdown` clears it.
    (h != 0).then(|| unsafe { &*(h as *const Host) })
}

// --- Services VIper reaches through `viper_rt::win32` -----------------------------------------------

fn key_down(vk: i32) -> bool {
    (0..=255).contains(&vk) && host_ref().is_some_and(|h| h.input().is_key_down(vk as u8))
}

fn pad() -> Option<win32::XInputState> {
    use pengvin_mod::input as i;
    let p = host_ref()?.input().pad_state(0)?;
    const MAP: [(u32, u16); 14] = [
        (i::PAD_DPAD_UP, 0x0001),
        (i::PAD_DPAD_DOWN, 0x0002),
        (i::PAD_DPAD_LEFT, 0x0004),
        (i::PAD_DPAD_RIGHT, 0x0008),
        (i::PAD_MENU, 0x0010),
        (i::PAD_VIEW, 0x0020),
        (i::PAD_LEFT_THUMB, 0x0040),
        (i::PAD_RIGHT_THUMB, 0x0080),
        (i::PAD_LEFT_SHOULDER, 0x0100),
        (i::PAD_RIGHT_SHOULDER, 0x0200),
        (i::PAD_A, 0x1000),
        (i::PAD_B, 0x2000),
        (i::PAD_X, 0x4000),
        (i::PAD_Y, 0x8000),
    ];
    let buttons = MAP.iter().filter(|m| p.buttons & m.0 != 0).fold(0u16, |b, m| b | m.1);
    let stick = |v: f32| (v.clamp(-1.0, 1.0) * 32767.0) as i16;
    let trigger = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u8;
    static PACKET: AtomicU32 = AtomicU32::new(0);
    Some(win32::XInputState {
        packet_number: PACKET.fetch_add(1, Ordering::Relaxed),
        gamepad: win32::XInputGamepad {
            buttons,
            left_trigger: trigger(p.left_trigger),
            right_trigger: trigger(p.right_trigger),
            thumb_lx: stick(p.left_x),
            thumb_ly: stick(p.left_y),
            thumb_rx: stick(p.right_x),
            thumb_ry: stick(p.right_y),
        },
    })
}

/// `HoloRefreshV1` on PengVIn: the mod rewrote title memory in place. Writing the same bytes back
/// through the host's guarded write raises PengVIn's write notice for the range, which copies it to
/// the card before the next submission.
unsafe extern "win64" fn refresh(address: u64, len: u64) -> u64 {
    if address == 0 || len == 0 || len > (256 << 20) {
        return 0;
    }
    let Some(h) = host_ref() else { return 0 };
    let mem = h.memory();
    let mut bytes = alloc::vec![0u8; len as usize];
    if !mem.read(address as usize, &mut bytes) {
        return 0;
    }
    // SAFETY: the same bytes the title memory holds.
    if unsafe { mem.write(address as usize, &bytes) } {
        (1u64 << 56) | len
    } else {
        0
    }
}

/// The fallback overlay picture `HoloSubmitV1` hands over, shown by [`overlay_provider`].
struct Avatar {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    rgba: std::sync::Arc<alloc::vec::Vec<u8>>,
    at: std::time::Instant,
    generation: u64,
}

static VIEW: AtomicU64 = AtomicU64::new((1920 << 32) | 1080);
static AVATAR: std::sync::Mutex<Option<Avatar>> = std::sync::Mutex::new(None);
/// The picture the present thread is showing, kept alive until its next call.
static SHOWN: std::sync::Mutex<Option<std::sync::Arc<alloc::vec::Vec<u8>>>> = std::sync::Mutex::new(None);

/// `HoloSubmitV1` on PengVIn: the rows `spans` (`[y, left, right)`) of the `w`x`h` RGBA picture
/// are drawn at `(x, y)`; everything else in it stays clear. `x == 1, w == h == 0` asks only for
/// the view size. Returns the view size as `(width << 32) | height`.
unsafe extern "win64" fn submit(x: u32, y: u32, w: u32, h: u32, pixels: *const u8, spans: *const [u32; 3], count: u32) -> u64 {
    let size = VIEW.load(Ordering::Relaxed);
    if w == 0 && h == 0 && x == 1 {
        return size;
    }
    let (vw, vh) = ((size >> 32) as u32, size as u32);
    let mut avatar = AVATAR.lock().unwrap_or_else(|e| e.into_inner());
    if pixels.is_null() || spans.is_null() || count == 0 || count > 65536 || w == 0 || h == 0
        || x.saturating_add(w) > vw || y.saturating_add(h) > vh || w > 8192 || h > 4320
    {
        *avatar = None;
        return size;
    }
    // SAFETY: the caller passes exactly w*h RGBA pixels and `count` rows, read before returning.
    let src = unsafe { core::slice::from_raw_parts(pixels, w as usize * h as usize * 4) };
    let rows = unsafe { core::slice::from_raw_parts(spans, count as usize) };
    let mut out = alloc::vec![0u8; src.len()];
    for &[row, l, r] in rows {
        if row < h && l < r && r <= w {
            let a = (row as usize * w as usize + l as usize) * 4;
            let b = (row as usize * w as usize + r as usize) * 4;
            for (d, s) in out[a..b].chunks_exact_mut(4).zip(src[a..b].chunks_exact(4)) {
                // Premultiplied, as the host composites it.
                let alpha = s[3] as u32;
                d[0] = (s[0] as u32 * alpha / 255) as u8;
                d[1] = (s[1] as u32 * alpha / 255) as u8;
                d[2] = (s[2] as u32 * alpha / 255) as u8;
                d[3] = s[3];
            }
        }
    }
    let generation = avatar.as_ref().map_or(1, |a| a.generation + 1);
    *avatar = Some(Avatar { x, y, w, h, rgba: std::sync::Arc::new(out), at: std::time::Instant::now(), generation });
    size
}

/// PengVIn's external overlay provider, on the present thread.
unsafe extern "C" fn overlay_provider(_user: usize, width: u32, height: u32, out: *mut pengvin_mod::gpu::ExternalOverlayFrame) -> bool {
    if width != 0 && height != 0 {
        VIEW.store(((width as u64) << 32) | height as u64, Ordering::Relaxed);
    }
    let avatar = AVATAR.lock().unwrap_or_else(|e| e.into_inner());
    let Some(a) = avatar.as_ref().filter(|a| a.at.elapsed().as_millis() <= 450) else {
        *SHOWN.lock().unwrap_or_else(|e| e.into_inner()) = None;
        return false;
    };
    if width == 0 || height == 0 || a.x + a.w > width || a.y + a.h > height {
        return false;
    }
    let rgba = a.rgba.clone();
    // SAFETY: `out` is the host's frame record for this call.
    unsafe {
        *out = pengvin_mod::gpu::ExternalOverlayFrame {
            width: a.w,
            height: a.h,
            generation: a.generation,
            rgba_ptr: rgba.as_ptr(),
            rgba_len: rgba.len(),
            placement: [
                a.x as f32 / width as f32,
                a.y as f32 / height as f32,
                (a.x + a.w) as f32 / width as f32,
                (a.y + a.h) as f32 / height as f32,
            ],
        };
    }
    *SHOWN.lock().unwrap_or_else(|e| e.into_inner()) = Some(rgba);
    true
}

// --- The two game sites VIper's Windows patcher hooked ------------------------------------------------

/// `Cheat_ProcessPadInput`'s entry: the game runs it each time it handles gameplay input, so VIper
/// runs exactly when it did on Windows (not during loading screens).
unsafe extern "C" fn on_cheat_input(_user: usize, _regs: *mut pengvin_mod::hooks::Regs) {
    if RUNNING.load(Ordering::Relaxed) {
        let _ = std::panic::catch_unwind(crate::__viper_dispatch);
    }
}

/// The call that creates each streamed UI movie: the first comes early in boot, where the patcher
/// registered mods before any UI loads.
unsafe extern "C" fn on_movie_create(_user: usize, _regs: *mut pengvin_mod::hooks::Regs) {
    if RUNNING.load(Ordering::Relaxed) && !EARLY_DONE.swap(true, Ordering::Relaxed) {
        let _ = std::panic::catch_unwind(crate::__viper_dispatch_early);
    }
}

static RUNNING: AtomicBool = AtomicBool::new(true);
static EARLY_DONE: AtomicBool = AtomicBool::new(false);

/// Stages both hooks with PengVIn (verified bytes, collision-checked). Must run during entry.
fn stage_hooks(host: &Host) -> Result<(), String> {
    use layout::game as g;
    let base = host.title_base();
    let hooks = host.hooks();
    let input = g::CHEAT_PROCESS_PAD_INPUT;
    // The prologue the Windows patcher moved: push rsi; push rdi; push rbx; sub rsp, 0x30.
    let prologue = &input.bytes[..7];
    // SAFETY: a Win64 function entry; the callback stays valid for the process.
    if !unsafe { hooks.stage_entry(base + input.rva as usize, prologue, Some(on_cheat_input), None, 0, None) } {
        return Err(format!("could not hook {} at {:#x} (another mod, or PengVIn, may hold it)", input.name, input.rva));
    }
    let site = g::STREAMED_MOVIE_CREATE_CALL;
    let target = base + g::GFX_CREATE_MOVIE.rva as usize;
    // SAFETY: a direct call to `target` (checked by the host); the callback stays valid.
    if !unsafe { hooks.stage_call(base + site.rva as usize, target, Some(on_movie_create), None, 0, None, false) } {
        // Registration then happens at the first cheat-input call, as with an older patcher.
        host.log(LogLevel::Warn, &format!("early registration hook at {:#x} not staged; registering at the first input call", site.rva));
    }
    Ok(())
}

/// The game build VIper's layouts describe, checked against the image PengVIn mapped.
fn check_build(host: &Host) -> Result<(), String> {
    let want = &layout::game::SUPPORTED;
    let got = host.title_timestamp();
    if got != want.timestamp {
        return Err(format!(
            "game timestamp {got:#010x} is not {:#010x} ({}); Holo's memory layouts fit only that build",
            want.timestamp, want.name
        ));
    }
    if host.title_base() == 0 {
        return Err(String::from("PengVIn reported no game image"));
    }
    Ok(())
}

/// Fills the link block the way the Windows patcher would.
///
/// # Safety
/// Called once, before the first dispatch, on the thread that dispatches.
unsafe fn fill_link(host: &Host, link: *mut Link) {
    unsafe {
        (*link).magic = LINK_MAGIC;
        (*link).game_base = host.title_base() as u64;
        (*link).game_timestamp = host.title_timestamp();
        // Mod 1 of 1: index 0 in the low 16 bits, count in the high 16.
        (*link).mods = 1 << 16;
        (*link).linked = 1;
    }
}

/// FNV-1a over a file's bytes (to tell whether a seeded file was changed by the user).
fn file_hash(path: &std::path::Path) -> Option<u64> {
    let bytes = std::fs::read(path).ok()?;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    Some(h)
}

/// Copies the settings and model the package ships (`defaults/` beside the library, laid out as
/// the data folder's `mods/`) into the data folder: a missing file is copied; a file the package
/// ships a new version of is replaced only if the user left the earlier copy unchanged (recorded
/// in `mods/.seeded`). Settings are only ever copied when missing.
fn seed_defaults(host: &Host, mod_dir: &std::path::Path, data: &std::path::Path) {
    use std::fmt::Write as _;
    use std::{vec, vec::Vec};
    let src = mod_dir.join("defaults");
    let dst = data.join("mods");
    if !src.is_dir() {
        return;
    }
    let record_path = dst.join(".seeded");
    let record = std::fs::read_to_string(&record_path).unwrap_or_default();
    let seeded = |rel: &str| -> Option<u64> {
        record.lines().find_map(|l| {
            let (h, p) = l.split_once(' ')?;
            (p == rel).then(|| u64::from_str_radix(h, 16).ok()).flatten()
        })
    };
    let mut files = Vec::new();
    let mut stack = vec![std::path::PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(src.join(&rel)) else { continue };
        for e in entries.flatten() {
            let r = rel.join(e.file_name());
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(r),
                Ok(t) if t.is_file() => files.push(r),
                _ => {}
            }
        }
    }
    let mut out = String::new();
    let mut copied = 0;
    for rel in files {
        let key = rel.to_string_lossy().replace('\\', "/");
        let (from, to) = (src.join(&rel), dst.join(&rel));
        let Some(new_hash) = file_hash(&from) else { continue };
        let settings = key.ends_with(".toml");
        let copy = match file_hash(&to) {
            None => true,
            Some(h) if h == new_hash => false,
            Some(h) => !settings && seeded(&key) == Some(h),
        };
        if copy {
            if let Some(parent) = to.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match std::fs::copy(&from, &to) {
                Ok(_) => copied += 1,
                Err(e) => host.log(LogLevel::Warn, &format!("could not install {key}: {e}")),
            }
        }
        let now = if copy { Some(new_hash) } else { file_hash(&to).filter(|h| *h == new_hash).or(seeded(&key)) };
        if let Some(h) = now {
            let _ = writeln!(out, "{h:016x} {key}");
        }
    }
    let _ = std::fs::write(&record_path, out);
    if copied > 0 {
        host.log(LogLevel::Info, &format!("installed {copied} bundled file(s) into {}", dst.display()));
    }
}

struct HoloMod {
    host: Host,
}

impl NativeMod for HoloMod {
    const HAS_OVERLAY: bool = false;

    fn init(host: Host) -> Result<Self, String> {
        check_build(&host)?;
        let data = std::path::PathBuf::from(host.data_dir());
        let _ = std::fs::create_dir_all(data.join("mods").join("models"));
        seed_defaults(&host, std::path::Path::new(host.mod_dir()), &data);
        viper::__private::rt::sys::set_base_dir(&data);
        host.log(
            LogLevel::Info,
            &format!(
                "Holo Player Skin for PengVIn: game base {:#x}, timestamp {:#010x}, data folder {}",
                host.title_base(),
                host.title_timestamp(),
                data.display()
            ),
        );
        Ok(Self { host })
    }

    fn register(&self, host: Host) -> Result<(), String> {
        // `self` (and its `Host`) now has a stable address until `shutdown`.
        HOST.store(core::ptr::from_ref(&self.host) as usize, Ordering::Release);
        viper::__private::rt::sys::set_debug_sink(log_line);
        win32::set_host(win32::LinuxHost { key_down, pad, refresh, submit });
        // SAFETY: a plain function, valid for the life of the process.
        unsafe { host.gpu_ext().set_external_overlay(Some(overlay_provider), 0) };
        // SAFETY: once, before any dispatch.
        unsafe { fill_link(&host, crate::__viper_link()) };
        stage_hooks(&host)?;
        host.log(LogLevel::Info, "hooked the cheat-input handler; VIper runs from there, as on Windows");
        Ok(())
    }

    fn tick(&self, _frame: u32, _dt: f64, _player_ready: bool) {
        // Native calls VIper queued (they only run inside this callback).
        let calls = crate::horse_cart::take_queued();
        if calls.is_empty() {
            return;
        }
        let natives = self.host.natives();
        for c in calls {
            if c.hash == crate::horse_cart::SET_VELOCITY {
                // SAFETY: on the script thread (this is the mod's tick).
                unsafe { crate::horse_cart::set_velocity(&c.args) };
                continue;
            }
            // SAFETY: on the script thread (this is the mod's tick); the argument cells follow
            // each native's signature, as written where the call was queued.
            let ok = unsafe { natives.call_void(c.hash, &c.args) };
            if !ok {
                self.host.log(LogLevel::Warn, &format!("native {:#018x} refused", c.hash));
            }
        }
    }

    fn shutdown(&self) {
        RUNNING.store(false, Ordering::Relaxed);
        viper_rt::sys::stop_maps();
        // SAFETY: clears the provider set in `register`.
        unsafe { self.host.gpu_ext().set_external_overlay(None, 0) };
        self.host.log(LogLevel::Info, "Holo Player Skin stopped");
        HOST.store(0, Ordering::Release);
    }
}

declare_mod!(HoloMod);
