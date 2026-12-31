//! The mods: found, loaded, called once a frame; and the events between them.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use pengvin_mod::events::EventFn;
use pengvin_mod::{ENTRY_SYMBOL, EntryFn, HostApi, ModCallbacks, Utf8};

use crate::hooks::{STAGED, Staged};
use crate::log::{self, Log};

/// One mod, which stays for as long as the title runs.
pub(crate) struct Mod {
    pub(crate) id: String,
    pub(crate) log: Log,
    /// The two folders, as the mod is told them.
    pub(crate) dir: String,
    pub(crate) data: String,
}

struct Loaded {
    of: &'static Mod,
    calls: ModCallbacks,
}

static MODS: OnceLock<Vec<Loaded>> = OnceLock::new();
/// What the hooks of our own count as.
const OURS: usize = usize::MAX;

/// Folder names: `.data` and `.logs` are ours, `<id>.disabled` is switched off.
fn candidates(folder: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| !n.starts_with('.') && !n.ends_with(".disabled")))
        .collect();
    all.sort();
    all
}

/// The mod's library: the only one in its folder.
fn library(dir: &Path) -> Result<PathBuf, String> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dll"))).collect();
    match (all.pop(), all.len()) {
        (Some(p), 0) => Ok(p),
        (None, _) => Err("no .dll in its folder".into()),
        (_, n) => Err(format!("{} libraries in its folder, not one", n + 1)),
    }
}

/// Loads what is in `folder` and writes the hooks: how many mods are in, -1 when the title must not run.
pub(crate) fn start(folder: &Path) -> i32 {
    let Some(title) = crate::title() else { return -1 };
    let found = candidates(folder);
    if found.is_empty() {
        log::host(log::INFO, &format!("none in {}", folder.display()));
        return 0;
    }
    if title.timestamp != crate::natives::TIMESTAMP {
        log::host(log::WARN, &format!("left out: they are for the game's version 1.0.2.1, not for {:#010x}", title.timestamp));
        return 0;
    }
    let mut staged = Staged::default();
    // SAFETY: the title is mapped and doesn't run yet.
    if let Err(e) = unsafe { crate::natives::prepare(title.image_base, &mut staged, OURS) } {
        log::host(log::ERROR, &format!("left out: {e}"));
        return 0;
    }
    *STAGED.lock().unwrap_or_else(|e| e.into_inner()) = Some(staged);
    let mut mods = Vec::new();
    for dir in found {
        let id = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_owned();
        match load(folder, &dir, &id, mods.len()) {
            Ok(m) => mods.push(m),
            Err(e) => {
                if let Some(s) = STAGED.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                    s.forget(mods.len());
                }
                log::host(log::ERROR, &format!("{id} is left out: {e}"));
            }
        }
    }
    let staged = STAGED.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
    let n = mods.len() as i32;
    if n == 0 {
        return 0;
    }
    let names: Vec<&str> = mods.iter().map(|m: &Loaded| m.of.id.as_str()).collect();
    let names = names.join(", ");
    let _ = MODS.set(mods);
    // SAFETY: the title doesn't run yet.
    match unsafe { staged.write() } {
        Ok(places) => {
            log::host(log::INFO, &format!("{n} in use ({names}), {places} places hooked"));
            n
        }
        Err(e) => {
            log::host(log::ERROR, &e);
            -1
        }
    }
}

fn load(folder: &Path, dir: &Path, id: &str, index: usize) -> Result<Loaded, String> {
    use std::os::windows::ffi::OsStrExt as _;
    let lib = library(dir)?;
    let data = folder.join(".data").join(id);
    std::fs::create_dir_all(&data).map_err(|e| format!("no folder {}: {e}", data.display()))?;
    let text = |p: &Path| p.to_str().map(str::to_owned).ok_or_else(|| format!("{} is no plain text", p.display()));
    let of: &'static Mod = Box::leak(Box::new(Mod { id: id.to_owned(), log: Log::begin(&folder.join(".logs"), id), dir: text(dir)?, data: text(&data)? }));
    let wide: Vec<u16> = lib.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: a name with its zero; the library stays loaded.
    let (module, error) = unsafe { (crate::LoadLibraryW(wide.as_ptr()), crate::GetLastError()) };
    if module.is_null() {
        return Err(format!("Windows does not load {} (error {error})", lib.display()));
    }
    // SAFETY: a loaded library and a name with its zero.
    let entry = unsafe { crate::GetProcAddress(module, ENTRY_SYMBOL.as_ptr()) };
    if entry.is_null() {
        return Err(format!("{} is no mod of this kind", lib.display()));
    }
    // SAFETY: the export of this name has this signature.
    let entry: EntryFn = unsafe { std::mem::transmute(entry) };
    let api: &'static HostApi = Box::leak(Box::new(crate::table::of(of, index).ok_or("the title is gone")?));
    let mut calls = ModCallbacks::default();
    // SAFETY: a full table that stays, and callbacks to fill in.
    if !unsafe { entry(api, &mut calls) } {
        return Err(format!("it did not start; see .logs\\{id}.log"));
    }
    Ok(Loaded { of, calls })
}

/// The mods' turn, on the script thread.
pub(crate) fn tick(frame: u32, player: bool) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let now = Instant::now();
    let dt = LAST.lock().unwrap_or_else(|e| e.into_inner()).replace(now).map_or(0.0, |t| (now - t).as_secs_f64());
    deliver();
    for m in MODS.get().into_iter().flatten() {
        if let Some(f) = m.calls.tick {
            // SAFETY: the mod's own callback and argument; it lets no panic out.
            unsafe { f(m.calls.user, frame, dt, player) };
        }
    }
}

// --- Events -----------------------------------------------------------------------------------------------

struct Listener {
    handle: u64,
    owner: usize,
    topic: String,
    f: EventFn,
    user: usize,
}

struct Event {
    from: usize,
    topic: String,
    text: String,
    not_self: bool,
}

static LISTENERS: Mutex<Vec<Listener>> = Mutex::new(Vec::new());
static WAITING: Mutex<Vec<Event>> = Mutex::new(Vec::new());
const MOST_WAITING: usize = 4096;

pub(crate) unsafe extern "C" fn subscribe(owner: usize, topic: Utf8, f: EventFn, user: usize) -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    // SAFETY: the caller's text, read during the call.
    let Some(topic) = (unsafe { topic.text(256) }).filter(|t| !t.is_empty()) else { return 0 };
    let handle = NEXT.fetch_add(1, Ordering::Relaxed);
    LISTENERS.lock().unwrap_or_else(|e| e.into_inner()).push(Listener { handle, owner, topic: topic.to_owned(), f, user });
    handle
}

pub(crate) unsafe extern "C" fn unsubscribe(owner: usize, handle: u64) -> bool {
    let mut all = LISTENERS.lock().unwrap_or_else(|e| e.into_inner());
    let n = all.len();
    all.retain(|l| (l.handle, l.owner) != (handle, owner));
    all.len() < n
}

/// From any thread: they are handed over at the mods' next turn.
pub(crate) unsafe extern "C" fn emit(from: usize, topic: Utf8, text: Utf8, flags: u32) -> bool {
    // SAFETY: the caller's texts, read during the call.
    let (Some(topic), Some(text)) = (unsafe { topic.text(256) }, unsafe { text.text(1 << 20) }) else { return false };
    let mut all = WAITING.lock().unwrap_or_else(|e| e.into_inner());
    let room = all.len() < MOST_WAITING;
    if room {
        let not_self = flags & pengvin_mod::events::EVENT_EXCLUDE_SELF != 0;
        all.push(Event { from, topic: topic.to_owned(), text: text.to_owned(), not_self });
    }
    room
}

fn deliver() {
    let events = std::mem::take(&mut *WAITING.lock().unwrap_or_else(|e| e.into_inner()));
    for e in events {
        // (Not under the lock: a listener may listen for more.)
        let to: Vec<(EventFn, usize)> = LISTENERS.lock().unwrap_or_else(|p| p.into_inner()).iter().filter(|l| l.topic == e.topic && !(e.not_self && l.owner == e.from)).map(|l| (l.f, l.user)).collect();
        for (f, user) in to {
            // SAFETY: the listener's own function and argument; the texts live for the call.
            unsafe { f(user, Utf8::new(&e.topic), Utf8::new(&e.text)) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static HEARD: Mutex<Vec<(usize, String)>> = Mutex::new(Vec::new());

    unsafe extern "C" fn hear(user: usize, _topic: Utf8, text: Utf8) {
        // SAFETY: the text of the call.
        HEARD.lock().unwrap().push((user, unsafe { text.text(100) }.unwrap().to_owned()));
    }

    #[test]
    fn events_reach_the_others() {
        // SAFETY: texts that live long enough, a listener that only notes.
        unsafe {
            let t = || Utf8::new("a:topic");
            let (a, b) = (subscribe(0, t(), hear, 10), subscribe(1, t(), hear, 11));
            assert!(a != 0 && b != 0 && subscribe(1, Utf8::new(""), hear, 0) == 0);
            assert!(emit(0, t(), Utf8::new("one"), pengvin_mod::events::EVENT_EXCLUDE_SELF) && emit(0, t(), Utf8::new("two"), 0) && emit(0, Utf8::new("other"), t(), 0));
            assert!(HEARD.lock().unwrap().is_empty());
            deliver();
            assert!(!unsubscribe(0, b) && unsubscribe(1, b));
            emit(1, t(), Utf8::new("three"), 0);
            deliver();
        }
        let heard: Vec<(usize, String)> = [(11, "one"), (10, "two"), (11, "two"), (10, "three")].map(|(u, t)| (u, t.to_owned())).to_vec();
        assert_eq!(*HEARD.lock().unwrap(), heard);
    }
}
