//! The table a mod gets its host's services from.
//!
//! A PengVIn mod may ask for much that isn't here: drawing over the picture, a list of settings in the launcher, sound clips,
//! watching files. All of that is answered by one function that says 0: "no", "none", "not taken". In this
//! calling convention the caller clears the stack, so it can stand in for any other.

use pengvin_mod::hooks::{HookCallback, HooksApi, MemoryApi, NativesApi};
use pengvin_mod::input::InputApi;
use pengvin_mod::{ABI_VERSION, HostApi, Utf8, events::EventsApi};

use crate::hooks::{Hook, STAGED};
use crate::mods::{self, Mod};
use crate::{input, memory, natives};

extern "C" fn no() -> u64 {
    0
}

unsafe extern "C" fn log(of: usize, level: u8, text: Utf8) {
    // SAFETY: the mod's own entry (`of` below), which stays; a text that lives for the call.
    unsafe {
        let of = &*(of as *const Mod);
        of.log.line(level, text.text(1 << 20).unwrap_or("(no text)"));
    }
}

/// Runs `f` on what is staged, while the mods load; later there is nothing.
fn staged(f: impl FnOnce(&mut crate::hooks::Staged) -> bool) -> bool {
    STAGED.lock().unwrap_or_else(|e| e.into_inner()).as_mut().is_some_and(f)
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn stage_entry(owner: usize, at: usize, old: *const u8, len: usize, before: Option<HookCallback>, after: Option<HookCallback>, user: usize, gate: *const u64) -> bool {
    if old.is_null() || len > 64 {
        return false;
    }
    // SAFETY: the mod's bytes.
    let old = unsafe { std::slice::from_raw_parts(old, len) };
    staged(|s| s.entry(at, old, Hook { before, after, user, gate, owner }))
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn stage_call(owner: usize, at: usize, target: usize, before: Option<HookCallback>, after: Option<HookCallback>, user: usize, gate: *const u64, skippable: bool) -> bool {
    !skippable && staged(|s| s.call(at, target, Hook { before, after, user, gate, owner }))
}

extern "C" fn thread_id() -> u32 {
    // SAFETY: a plain question to the system.
    unsafe { crate::GetCurrentThreadId() }
}

extern "C" fn tls_block() -> usize {
    crate::title().map_or(0, |t| (t.tls_block)())
}

/// The table for the mod `of`, number `index`.
pub(crate) fn of(of: &'static Mod, index: usize) -> Option<HostApi> {
    let title = crate::title()?;
    // Every word "no" first: function pointers and their contexts are all that is in the tables.
    let words = [no as *const () as usize; size_of::<HostApi>() / 8];
    const { assert!(size_of::<HostApi>().is_multiple_of(8) && align_of::<HostApi>() == 8) };
    // SAFETY: `HostApi` is plain words, functions that must not be null, and plain numbers, which are set below.
    let mut api: HostApi = unsafe { std::mem::transmute_copy(&words) };
    api.abi_version = ABI_VERSION;
    api.size = size_of::<HostApi>() as u32;
    api.title_base = title.image_base;
    api.title_image_size = title.image_size;
    api.title_timestamp = title.timestamp;
    api.mod_id = Utf8::new(&of.id);
    api.data_dir = Utf8::new(&of.data);
    api.mod_dir = Utf8::new(&of.dir);
    api.ctx = std::ptr::from_ref(of) as usize;
    api.log = log;
    api.natives = NativesApi {
        resolve: natives::resolve,
        exists: natives::exists,
        invoke: natives::invoke,
        on_script_thread: natives::on_script_thread,
        script_thread: natives::script_thread,
    };
    api.memory = MemoryApi { read: memory::read, write: memory::write, is_readable: memory::is_readable, title_tls_block: tls_block, win32_tid: thread_id, ..api.memory };
    api.hooks = HooksApi { ctx: index, stage_entry, stage_call, ..api.hooks };
    api.input = InputApi { ctx: index, is_key_down: input::is_key_down, pad_state: input::pad_state, window_focused: input::focused, ..api.input };
    api.events = EventsApi { ctx: index, subscribe: mods::subscribe, unsubscribe: mods::unsubscribe, emit: mods::emit };
    Some(api)
}
