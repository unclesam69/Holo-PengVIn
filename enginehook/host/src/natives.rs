//! The title's script natives, and the call of the mods once a frame from its script thread.
//!
//! A native's function is found by its number: it begins by checking who asks (`cmp dword [rcx+10h], 0`), and when it
//! has to say what it is, it says it with `mov rcx, <number>`. The number is somewhere in the code once, in a
//! function of that shape, or the native counts as not there. (The rule, and the places below, are PengVIn's.)
//!
//! Natives may only run while a script does. So the mods' turn comes at the beginning of the interpreter, on a new
//! frame, for one script that is there in every frame; it is chosen by watching for a second.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use pengvin_mod::Utf8;
use pengvin_mod::hooks::Regs;

use crate::hooks::{Hook, Staged};
use crate::log;

/// The title these places are from: 1.0.2.1.
pub(crate) const TIMESTAMP: u32 = 0x6AF7_83D4;
/// The interpreter: runs the script thread in `rcx`.
const INTERPRET: usize = 0x3DE_2550;
const INTERPRET_ENTRY: [u8; 19] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0xD8, 0x04, 0x00, 0x00];
/// `u32`: which frame it is.
const FRAME: usize = 0xA94_37AC;
/// The player's ped, 0 while there is none.
const PLAYER: usize = 0xAB5_6E38;
/// In the title's thread storage: the running script thread, and whether scripts can run.
const TLS_SCRIPT: usize = 0x1478;
const TLS_READY: usize = 0xF48;
/// In a script thread: its script, and how many calls it is in; in the script: its number.
const THREAD_SCRIPT: usize = 0x8;
const THREAD_CALLS: usize = 0x60;
const SCRIPT_ID: usize = 0x348;

const MAX_ARGS: usize = 32;
const MAX_RESULTS: usize = 16;

static HANDLERS: OnceLock<HashMap<u64, usize>> = OnceLock::new();

thread_local! {
    /// The script thread whose turn it is while the mods have theirs.
    static NOW: Cell<usize> = const { Cell::new(0) };
}

/// Finds the natives in the mapped image: `(number, address)`.
///
/// # Safety
/// `base` is a mapped image of the title.
unsafe fn find(base: usize) -> Result<HashMap<u64, usize>, &'static str> {
    // SAFETY: the headers and sections of the mapped image.
    unsafe {
        let u16_at = |at: usize| (at as *const u16).read_unaligned();
        let u32_at = |at: usize| (at as *const u32).read_unaligned();
        let pe = base + u32_at(base + 0x3C) as usize;
        let (count, optional) = (u16_at(pe + 6) as usize, u16_at(pe + 20) as usize);
        let section = |name: &[u8; 8]| {
            (0..count).map(|i| pe + 24 + optional + i * 40).find(|&s| std::slice::from_raw_parts(s as *const u8, 8) == name).map(|s| (u32_at(s + 12) as usize, u32_at(s + 8) as usize))
        };
        let (text, text_len) = section(b".text\0\0\0").ok_or("no .text")?;
        let (table, table_len) = section(b".pdata\0\0").ok_or("no .pdata")?;
        let image = std::slice::from_raw_parts(base as *const u8, text + text_len);
        let mut functions: Vec<(u32, u32)> = (0..table_len / 12).map(|i| base + table + i * 12).map(|e| (u32_at(e), u32_at(e + 4))).filter(|f| f.0 != 0 && f.1 > f.0).collect();
        functions.sort_unstable();
        Ok(in_code(image, text, &functions).into_iter().map(|(n, at)| (n, base + at)).collect())
    }
}

/// The natives in `image`, whose code begins at `text`: by number, where each begins in it.
fn in_code(image: &[u8], text: usize, functions: &[(u32, u32)]) -> HashMap<u64, usize> {
    let mut sites: HashMap<u64, Option<usize>> = HashMap::new();
    let code = &image[text..];
    let mut i = 0;
    while i + 10 <= code.len() {
        if code[i] == 0x48 && code[i + 1] == 0xB9 {
            let mut n = [0; 8];
            n.copy_from_slice(&code[i + 2..i + 10]);
            let site = text + i;
            sites.entry(u64::from_le_bytes(n)).and_modify(|s| *s = None).or_insert(Some(site));
        }
        i += 1;
    }
    let mut out = HashMap::new();
    for (n, site) in sites {
        let Some(site) = site.filter(|_| n != 0) else { continue };
        let k = functions.partition_point(|f| f.0 as usize <= site);
        let Some(&(begin, end)) = k.checked_sub(1).and_then(|k| functions.get(k)) else { continue };
        if site < end as usize && is_native(image, begin as usize, site) {
            out.insert(n, begin as usize);
        }
    }
    out
}

/// Whether the function at `start` looks at `[rcx+10h]` first and goes to the `mov rax, [..]` just before `site`
/// when it is negative.
fn is_native(image: &[u8], start: usize, site: usize) -> bool {
    let Some(head) = image.get(start..start + 40) else { return false };
    (0..24).any(|k| {
        if head[k..k + 4] != [0x83, 0x79, 0x10, 0x00] {
            return false;
        }
        // (A `mov r, rcx` may stand between.)
        let j = if head[k + 4] == 0x48 && head[k + 5] == 0x89 && head[k + 6] & 0xF8 == 0xC8 { k + 7 } else { k + 4 };
        let to = match head[j] {
            0x78 => (start + j + 2).wrapping_add_signed(isize::from(head[j + 1] as i8)),
            0x0F if head[j + 1] == 0x88 => (start + j + 6).wrapping_add_signed(i32::from_le_bytes([head[j + 2], head[j + 3], head[j + 4], head[j + 5]]) as isize),
            _ => return false,
        };
        to.checked_add(3) == Some(site) && image.get(to..to + 2) == Some(&[0x48, 0x8B][..])
    })
}

/// Looks the natives up and asks for the hook on the interpreter.
///
/// # Safety
/// The title is mapped at `base` and doesn't run.
pub(crate) unsafe fn prepare(base: usize, staged: &mut Staged, owner: usize) -> Result<(), String> {
    let since = Instant::now();
    // SAFETY: the caller's promise.
    let found = unsafe { find(base) }?;
    if found.len() < 1000 {
        return Err(format!("only {} script natives were found", found.len()));
    }
    log::host(log::INFO, &format!("{} script natives, in {} ms", found.len(), since.elapsed().as_millis()));
    let _ = HANDLERS.set(found);
    let hook = Hook { before: Some(on_interpret), after: None, user: 0, gate: std::ptr::null(), owner };
    if staged.entry(base + INTERPRET, &INTERPRET_ENTRY, hook) { Ok(()) } else { Err("the script interpreter does not begin as expected".into()) }
}

/// Which script lends its turn to the mods: the one that ran in the most of [`WATCH`] frames, until it has been
/// gone for [`GONE`].
#[derive(Default)]
struct Election {
    chosen: Option<(u32, u32)>,
    since: u32,
    /// Number, in how many frames, last frame.
    seen: Vec<(u32, u32, u32)>,
}

const WATCH: u32 = 60;
const GONE: u32 = 90;

impl Election {
    const fn new() -> Self {
        Self { chosen: None, since: 0, seen: Vec::new() }
    }

    /// Script `id` runs in `frame`: whether it is the one.
    fn is_it(&mut self, frame: u32, id: u32) -> bool {
        if let Some((chosen, last)) = self.chosen {
            if chosen == id {
                self.chosen = Some((id, frame));
                return true;
            }
            if frame.wrapping_sub(last) < GONE {
                return false;
            }
            self.chosen = None;
        }
        if self.seen.is_empty() {
            self.since = frame;
        }
        match self.seen.iter_mut().find(|s| s.0 == id) {
            Some(s) if s.2 != frame => (s.1, s.2) = (s.1 + 1, frame),
            Some(_) => {}
            None => self.seen.push((id, 1, frame)),
        }
        if frame.wrapping_sub(self.since) < WATCH {
            return false;
        }
        let best = self.seen.iter().max_by_key(|s| (s.1, u32::MAX - s.0)).map(|s| s.0);
        self.seen.clear();
        self.chosen = best.map(|b| (b, frame));
        best == Some(id)
    }
}

unsafe extern "C" fn on_interpret(_user: usize, regs: *mut Regs) {
    static LAST: AtomicU32 = AtomicU32::new(0);
    static ELECTION: Mutex<Election> = Mutex::new(Election::new());
    let Some(title) = crate::title() else { return };
    // SAFETY: the title's own numbers, in its data; registers of this call; the title's storage of this thread.
    unsafe {
        let frame = ((title.image_base + FRAME) as *const u32).read_volatile();
        if frame == LAST.load(Ordering::Relaxed) {
            return;
        }
        let thread = (*regs).rcx as usize;
        let tls = (title.tls_block)();
        if thread == 0 || tls == 0 || ((tls + TLS_READY) as *const u8).read() == 0 {
            return;
        }
        // The outermost call of the script whose turn it is, not one from inside another.
        if ((tls + TLS_SCRIPT) as *const usize).read() != thread || ((thread + THREAD_CALLS) as *const u32).read() != 1 {
            return;
        }
        let script = ((thread + THREAD_SCRIPT) as *const usize).read();
        if script == 0 {
            return;
        }
        let id = ((script + SCRIPT_ID) as *const u32).read();
        // (Scripts all run on one thread; should another ever come in between, its turn passes.)
        let Ok(mut election) = ELECTION.try_lock() else { return };
        if !election.is_it(frame, id) || LAST.swap(frame, Ordering::Relaxed) == frame {
            return;
        }
        drop(election);
        let player = ((title.image_base + PLAYER) as *const usize).read_volatile() != 0;
        NOW.set(thread);
        crate::mods::tick(frame, player);
        NOW.set(0);
    }
}

pub(crate) extern "C" fn on_script_thread() -> bool {
    NOW.get() != 0
}

pub(crate) extern "C" fn script_thread() -> usize {
    NOW.get()
}

pub(crate) extern "C" fn exists(number: u64) -> bool {
    HANDLERS.get().is_some_and(|h| h.contains_key(&number))
}

/// Names aren't known here, only numbers.
pub(crate) unsafe extern "C" fn resolve(_name: Utf8) -> u64 {
    0
}

/// What a native is given.
#[repr(C)]
struct Context {
    args: *mut u64,
    results: *mut u64,
    arg_count: i32,
    result_count: u32,
}

#[repr(C, align(32))]
struct Cells<const N: usize>([u64; N]);

pub(crate) unsafe extern "C" fn invoke(number: u64, args: *const u64, count: usize, results: *mut u64, room: usize) -> bool {
    if !on_script_thread() || count > MAX_ARGS || room > MAX_RESULTS || (count > 0 && args.is_null()) || (room > 0 && results.is_null()) {
        return false;
    }
    let Some(&at) = HANDLERS.get().and_then(|h| h.get(&number)) else { return false };
    let mut given = Cells([0; MAX_ARGS]);
    // (Some write a whole structure, whatever number of results is asked for.)
    let mut back = Cells([0; MAX_RESULTS]);
    // SAFETY: `count` cells of the caller's; a native found by its number, called as the interpreter calls it, on
    // the script thread; `room` cells of the caller's.
    unsafe {
        if count > 0 {
            std::ptr::copy_nonoverlapping(args, given.0.as_mut_ptr(), count);
        }
        let mut context = Context { args: given.0.as_mut_ptr(), results: back.0.as_mut_ptr(), arg_count: count as i32, result_count: 4 };
        let native: extern "win64" fn(*mut Context) = std::mem::transmute(at);
        native(&mut context);
        if room > 0 {
            std::ptr::copy_nonoverlapping(back.0.as_ptr(), results, room);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `push rsi; push rdi; sub rsp, 38h; cmp dword [rcx+10h], 0; mov rsi, rcx; js +n`, some code, then
    /// `mov rax, [rsi]; mov rcx, number; ..`.
    fn native(number: u64) -> Vec<u8> {
        let mut c = vec![0x56, 0x57, 0x48, 0x83, 0xEC, 0x38, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x78, 30];
        c.extend([0x90; 30]);
        c.extend([0x48, 0x8B, 0x06, 0x48, 0xB9]);
        c.extend(number.to_le_bytes());
        c.extend([0x48, 0x89, 0x08, 0xC3]);
        c
    }

    #[test]
    fn natives_are_found_by_number_and_shape() {
        let (a, b) = (native(0x1111_2222_3333_4444), native(0x5555_6666_7777_8888));
        let mut image = vec![0xCC; 16];
        image.extend(&a);
        let second = image.len();
        image.extend(&b);
        // The second number once more, in a function of another kind: then nobody knows which it is.
        let third = image.len();
        image.extend([0x48, 0xB9]);
        image.extend(0x5555_6666_7777_8888u64.to_le_bytes());
        image.extend([0xC3; 48]);
        let f = [(16, second as u32), (second as u32, third as u32), (third as u32, image.len() as u32)];
        assert_eq!(in_code(&image, 16, &f), HashMap::from([(0x1111_2222_3333_4444, 16)]));
        assert_eq!(in_code(&image[..third], 16, &f[..2]).len(), 2);
    }

    #[test]
    fn the_script_that_is_always_there_is_chosen() {
        let mut e = Election::new();
        for f in 0..WATCH {
            assert!(!e.is_it(f, 7) && !e.is_it(f, 3));
            if f % 2 == 0 {
                assert!(!e.is_it(f, 1));
            }
        }
        assert!(e.is_it(WATCH, 3) || e.is_it(WATCH, 3));
        assert!(!e.is_it(WATCH + 1, 7) && e.is_it(WATCH + 1, 3));
        // It ends: another one after a while.
        let late = (WATCH + 2..).find(|&f| e.is_it(f, 7)).unwrap();
        assert_eq!(late, WATCH + 1 + GONE + WATCH);
        assert!(e.is_it(late + 1, 7) && !e.is_it(late + 1, 3));
    }
}
