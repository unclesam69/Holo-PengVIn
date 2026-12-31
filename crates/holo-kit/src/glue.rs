//! The PengVIn side of a mod, the same for each: [`pengvin_mod!`](crate::pengvin_mod) turns a crate
//! into a native Linux PengVIn mod (ABI v1) that runs the VIper engine it was built with.
//!
//! PengVIn maps the game image and runs its code in this process, so VIper's engine calls work
//! as they do on Windows once they use the Windows calling convention. What the VIper patcher did
//! on Windows happens here instead:
//! * the link block gets the game base, timestamp and slot from the host;
//! * the input hook becomes a PengVIn hook on the same function;
//! * the game folder VIper keeps its files beside becomes the mod's data folder.
//!
//! Every mod library holds its own copy of all of this and of the engine. Hooks that more than one
//! of them needs are PengVIn's staged ones, which chain; those can only be asked for while the mod
//! is being loaded ([`Def::hooks`]).

use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use pengvin_mod::{Host, LogLevel, NativeMod, Utf8};
use viper::__private::rt::layout::{self, Link, LINK_MAGIC};
use viper::__private::rt::win32;

use crate::natives;

/// What sets one mod apart. Made by [`pengvin_mod!`](crate::pengvin_mod).
pub trait Def: Send + Sync + 'static {
    const NAME: &'static str;
    /// Whether the mod's frame comes after every other mod's (they run in load order otherwise).
    const LAST: bool;
    fn link() -> *mut Link;
    fn frame();
    fn early();
    /// Before anything else: brings the files the mod needs into its data folder.
    fn files(host: &Host, data: &Path);
    /// While the mod is being loaded: hooks and events.
    fn hooks(host: &Host) -> Result<(), String>;
    /// The mod is stopped.
    fn stop();
}

/// Makes this crate a PengVIn mod. To be used once, at the crate's root:
/// `pengvin_mod!("Name", register, files, hooks, stop)`, the functions as in [`Def`](crate::glue::Def)
/// and `register` as for `viper::register!`. With `last` at the end, the mod's frame runs after those of
/// all the others.
#[macro_export]
macro_rules! pengvin_mod {
    ($name:literal, $register:path, $files:path, $hooks:path, $stop:path) => {
        $crate::pengvin_mod!(@ false, $name, $register, $files, $hooks, $stop);
    };
    ($name:literal, $register:path, $files:path, $hooks:path, $stop:path, last) => {
        $crate::pengvin_mod!(@ true, $name, $register, $files, $hooks, $stop);
    };
    (@ $last:literal, $name:literal, $register:path, $files:path, $hooks:path, $stop:path) => {
        ::viper::register!($register);

        pub struct PengvinDef;

        impl $crate::glue::Def for PengvinDef {
            const NAME: &'static str = $name;
            const LAST: bool = $last;
            fn link() -> *mut ::viper::__private::rt::layout::Link {
                __viper_link()
            }
            fn frame() {
                __viper_dispatch()
            }
            fn early() {
                __viper_dispatch_early()
            }
            fn files(host: &::pengvin_mod::Host, data: &::std::path::Path) {
                $files(host, data)
            }
            fn hooks(host: &::pengvin_mod::Host) -> ::std::result::Result<(), ::std::string::String> {
                $hooks(host)
            }
            fn stop() {
                $stop()
            }
        }

        ::pengvin_mod::declare_mod!($crate::glue::Glue<PengvinDef>);
    };
}

/// The address of a copy of the mod's `Host`, from `register` to `shutdown`.
static HOST: AtomicUsize = AtomicUsize::new(0);
static FRAME: AtomicUsize = AtomicUsize::new(0);
static EARLY: AtomicUsize = AtomicUsize::new(0);

fn run(f: &AtomicUsize) {
    let at = f.load(Ordering::Acquire);
    if at != 0 {
        // SAFETY: only `Glue::register` stores here, and only `fn()`s.
        let f: fn() = unsafe { core::mem::transmute(at) };
        f();
    }
}

fn run_frame() {
    run(&FRAME);
}

fn run_early() {
    run(&EARLY);
}

fn host_ref() -> Option<&'static Host> {
    let h = HOST.load(Ordering::Acquire);
    // SAFETY: `HOST` holds the address of a leaked `Host`: a frame or a skinning callback on another
    // thread may still use it while the mod is being shut down.
    (h != 0).then(|| unsafe { &*(h as *const Host) })
}

fn log_line(text: &str) {
    if let Some(host) = host_ref() {
        host.log(LogLevel::Info, text);
    }
}

/// Detours the game function at `rva` (whose entry must read `prologue`) to `detour` through
/// PengVIn, which allocates the trampoline near the title image; the trampoline lands in `orig`.
/// Only one mod can hold such a detour: what two of ours need is in `skin_hook`.
pub fn install_game_detour(rva: u32, prologue: &[u8], detour: usize, orig: &AtomicUsize) -> Result<(), String> {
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
pub fn remove_game_detour(rva: u32) -> bool {
    let Some(host) = host_ref() else { return false };
    // SAFETY: our own detour; the trampoline page stays mapped for threads still inside it.
    unsafe { host.hooks().remove_detour(host.title_base() + rva as usize) }
}

/// The mod's data folder, once PengVIn has started the mod.
pub fn data_dir() -> Option<&'static Path> {
    host_ref().map(|h| Path::new(h.data_dir()))
}

/// The model file `name` where the player keeps the mod's models, whether it is there or not.
pub fn model_path(name: &str) -> Option<PathBuf> {
    Some(data_dir()?.join("mods").join("models").join(name))
}

// --- PengVIn's event bus ------------------------------------------------------------------------------

/// Sends an event to the other mods (from any thread: PengVIn delivers it on the script thread).
pub fn emit(topic: &str, json: &str) {
    if let Some(host) = host_ref() {
        if !host.events().emit(topic, json, pengvin_mod::events::EVENT_EXCLUDE_SELF) {
            viper::log!("events: '{topic}' was not sent");
        }
    }
}

/// `heard` gets the payload of every `topic` event another mod sends, on the script thread: not in the
/// mod's own frame, so it may only leave a note for that.
pub fn listen(host: &Host, topic: &str, heard: fn(&str)) {
    unsafe extern "C" fn call(user: usize, _name: Utf8, payload: Utf8) {
        // SAFETY: `user` is the function given to `listen`; the text lives for the call.
        let (heard, text) = unsafe { (core::mem::transmute::<usize, fn(&str)>(user), payload.text(32768)) };
        if let Some(text) = text {
            let _ = std::panic::catch_unwind(|| heard(text));
        }
    }
    if host.events().subscribe(topic, call, heard as usize).is_none() {
        host.log(LogLevel::Warn, &format!("could not listen for '{topic}'"));
    }
}

// --- One menu at a time ---------------------------------------------------------------------------------

/// `{"open":1}` from the mod whose menu is open, again and again, and `{"open":0}` when it closes. (Each
/// library's VIper only knows the menus of its own mod, and would open one over another's.)
const MENU: &str = "holo:menu";
/// When we last said so, and when another mod did (0: not open). Both on our own clock.
static MENU_SAID: AtomicU64 = AtomicU64::new(0);
static MENU_HEARD: AtomicU64 = AtomicU64::new(0);

/// For a menu's `open` and `tick` (`true`) and its `closed` (`false`).
pub fn menu_is_open(open: bool) {
    let now = viper_rt::sys::now_ms();
    if !open {
        MENU_SAID.store(0, Ordering::Relaxed);
        emit(MENU, "{\"open\":0}");
    } else if now.saturating_sub(MENU_SAID.load(Ordering::Relaxed)) >= 500 || MENU_SAID.load(Ordering::Relaxed) == 0 {
        MENU_SAID.store(now.max(1), Ordering::Relaxed);
        emit(MENU, "{\"open\":1}");
    }
}

/// Whether another of our mods has its menu open: then our keys do nothing, as with a menu of our own.
pub fn menu_elsewhere() -> bool {
    let heard = MENU_HEARD.load(Ordering::Relaxed);
    heard != 0 && viper_rt::sys::now_ms().saturating_sub(heard) < 1500
}

fn on_menu(json: &str) {
    let open = json.contains("\"open\":1");
    MENU_HEARD.store(if open { viper_rt::sys::now_ms().max(1) } else { 0 }, Ordering::Relaxed);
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
    if win32::native_buffers() {
        return (1u64 << 56) | len; // the card reads the very memory that was written
    }
    let Some(h) = host_ref() else { return 0 };
    let mem = h.memory();
    let mut bytes = vec![0u8; len as usize];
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

/// `HoloSubmitV1`, the fallback overlay picture: these mods draw none.
unsafe extern "win64" fn submit(_x: u32, _y: u32, _w: u32, _h: u32, _pixels: *const u8, _spans: *const [u32; 3], _count: u32) -> u64 {
    0
}

/// What only EngineHook's mod host offers, beyond PengVIn's interface: its buffers are the graphics
/// card's own, so what the game keeps in one has to be asked for.
mod enginehook {
    /// `extern "C" fn(record) -> address`, exported by the host's library under this name.
    #[cfg(windows)]
    pub fn content() -> Option<fn(usize) -> usize> {
        use std::sync::OnceLock;

        type Content = unsafe extern "C" fn(usize) -> usize;
        static ASK: OnceLock<Option<Content>> = OnceLock::new();
        #[link(name = "kernel32")]
        extern "system" {
            fn GetModuleHandleA(name: *const u8) -> usize;
            fn GetProcAddress(module: usize, name: *const u8) -> usize;
        }
        fn ask(record: usize) -> usize {
            // SAFETY: the host's function; a record of the game's, as the caller says.
            ASK.get().copied().flatten().map_or(0, |f| unsafe { f(record) })
        }
        let found = ASK.get_or_init(|| {
            // SAFETY: plain look-ups; the library stays for as long as the game runs.
            unsafe {
                let host = GetModuleHandleA(c"enginehook_mods.dll".as_ptr().cast());
                let f = if host == 0 { 0 } else { GetProcAddress(host, c"enginehook_buffer_content".as_ptr().cast()) };
                (f != 0).then(|| core::mem::transmute::<usize, Content>(f))
            }
        });
        found.map(|_| ask as fn(usize) -> usize)
    }

    #[cfg(not(windows))]
    pub fn content() -> Option<fn(usize) -> usize> {
        None
    }
}

// --- The two game sites VIper's Windows patcher hooked ------------------------------------------------

/// `Cheat_ProcessPadInput`'s entry: the game runs it each time it handles gameplay input, so VIper
/// runs exactly when it did on Windows (not during loading screens).
unsafe extern "C" fn on_cheat_input(_user: usize, _regs: *mut pengvin_mod::hooks::Regs) {
    if RUNNING.load(Ordering::Relaxed) {
        let _ = std::panic::catch_unwind(run_frame);
    }
}

/// The call that creates each streamed UI movie: the first comes early in boot, where the patcher
/// registered mods before any UI loads.
unsafe extern "C" fn on_movie_create(_user: usize, _regs: *mut pengvin_mod::hooks::Regs) {
    if RUNNING.load(Ordering::Relaxed) && !EARLY_DONE.swap(true, Ordering::Relaxed) {
        let _ = std::panic::catch_unwind(run_early);
    }
}

static RUNNING: AtomicBool = AtomicBool::new(true);
static EARLY_DONE: AtomicBool = AtomicBool::new(false);

/// Stages both hooks with PengVIn (verified bytes, collision-checked). Must run during entry.
fn stage_frame(host: &Host, last: bool) -> Result<(), String> {
    use layout::game as g;
    let base = host.title_base();
    let hooks = host.hooks();
    let input = g::CHEAT_PROCESS_PAD_INPUT;
    // The prologue the Windows patcher moved: push rsi; push rdi; push rbx; sub rsp, 0x30.
    let prologue = &input.bytes[..7];
    // Before the function in load order, or right after it: then all the others have had their frame.
    let call = Some(on_cheat_input as pengvin_mod::hooks::HookCallback);
    let (before, after) = if last { (None, call) } else { (call, None) };
    // SAFETY: a Win64 function entry; the callback stays valid for the process.
    if !unsafe { hooks.stage_entry(base + input.rva as usize, prologue, before, after, 0, None) } {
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
            "game timestamp {got:#010x} is not {:#010x} ({}); the mod's memory layouts fit only that build",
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

/// A mod as PengVIn sees it.
pub struct Glue<D: Def> {
    host: Host,
    def: PhantomData<D>,
}

impl<D: Def> Glue<D> {
    fn hook_up(host: &Host) -> Result<(), String> {
        viper::__private::rt::sys::set_debug_sink(log_line);
        win32::set_host(win32::LinuxHost { key_down, pad, refresh, submit, content: enginehook::content(), own_input: enginehook::content().is_some() });
        // SAFETY: once, before any dispatch.
        unsafe { fill_link(host, D::link()) };
        EARLY.store(D::early as fn() as usize, Ordering::Release);
        FRAME.store(D::frame as fn() as usize, Ordering::Release);
        stage_frame(host, D::LAST)?;
        listen(host, MENU, on_menu);
        D::hooks(host)?;
        host.log(LogLevel::Info, "hooked the cheat-input handler; VIper runs from there, as on Windows");
        Ok(())
    }
}

impl<D: Def> NativeMod for Glue<D> {
    const HAS_OVERLAY: bool = false;

    fn init(host: Host) -> Result<Self, String> {
        // VIper's clock starts at its first use, in every library for itself, and the times the mods leave
        // each other on VIper's bus (how long a menu blocks input) are compared: so all start it here,
        // within the moment it takes to load them, and not whenever each first logs something.
        viper_rt::sys::now_ms();
        check_build(&host)?;
        let data = PathBuf::from(host.data_dir());
        let _ = std::fs::create_dir_all(data.join("mods").join("models"));
        D::files(&host, &data);
        viper::__private::rt::sys::set_base_dir(&data);
        host.log(
            LogLevel::Info,
            &format!("{}: game base {:#x}, timestamp {:#010x}, data folder {}", D::NAME, host.title_base(), host.title_timestamp(), data.display()),
        );
        Ok(Self { host, def: PhantomData })
    }

    fn register(&self, host: Host) -> Result<(), String> {
        // (Never freed: see `host_ref`. What it points to, PengVIn keeps for as long as it runs.)
        HOST.store(core::ptr::from_ref(Box::leak(Box::new(host))) as usize, Ordering::Release);
        let ok = Self::hook_up(&host);
        if ok.is_err() {
            // PengVIn forgets a mod that didn't start.
            HOST.store(0, Ordering::Release);
        }
        ok
    }

    fn tick(&self, _frame: u32, _dt: f64, _player_ready: bool) {
        // Native calls the mod queued (they only run inside this callback).
        let host_natives = self.host.natives();
        // SAFETY: on the script thread (this is the mod's tick); these take nothing and answer yes or no.
        natives::ask_world(|hash| unsafe { host_natives.call::<1>(hash, &[]) }.map(|r| r[0] & 0xff != 0));
        crate::style::ask(&self.host);
        for c in natives::take_queued() {
            if c.hash == natives::SET_VELOCITY {
                // SAFETY: on the script thread (this is the mod's tick).
                unsafe { natives::set_velocity(&c.args) };
                continue;
            }
            // SAFETY: on the script thread (this is the mod's tick); the argument cells follow
            // each native's signature, as written where the call was queued.
            let ok = unsafe { host_natives.call_void(c.hash, &c.args) };
            if !ok {
                self.host.log(LogLevel::Warn, &format!("native {:#018x} refused", c.hash));
            }
        }
    }

    fn shutdown(&self) {
        RUNNING.store(false, Ordering::Relaxed);
        crate::skin_hook::close();
        D::stop();
        viper_rt::sys::stop_maps();
        self.host.log(LogLevel::Info, &format!("{} stopped", D::NAME));
        HOST.store(0, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_mods_menu_counts_until_it_closes() {
        assert!(!menu_elsewhere());
        on_menu("{\"open\":1}");
        assert!(menu_elsewhere());
        on_menu("{\"open\":0}");
        assert!(!menu_elsewhere());
    }
}
