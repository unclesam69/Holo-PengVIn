//! Keeps the game from crashing when the wagon scrapes along several solid things at once.
//!
//! The game reports collisions on several threads, one call of `0x11_5100` per touching pair. The
//! call checks the pair's contact (+0x10) when it starts and reads it again at the end without a
//! check. While it runs, another thread's report about the same vehicle can clear it: a null
//! read at `0x11_5465`. The call reads nothing of the pair but its first 24 bytes, so it gets a copy
//! that stays as it was.

use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const RVA: u32 = 0x0011_5100;
const PROLOGUE: [u8; 19] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0xA8, 0x00, 0x00, 0x00,
];

static TRAMP: AtomicUsize = AtomicUsize::new(0);
/// Contacts that went away during a call (each a crash without the copy).
pub static SAVED: AtomicUsize = AtomicUsize::new(0);

type Report = unsafe extern "win64" fn(*const [usize; 3]) -> usize;

unsafe extern "win64" fn report(pair: *const [usize; 3]) -> usize {
    // SAFETY: the game's own live pair; the trampoline was stored before the detour went in.
    unsafe {
        let copy = core::ptr::read_volatile(pair);
        let orig: Report = core::mem::transmute(TRAMP.load(Relaxed));
        let r = orig(&copy);
        if copy[2] != 0 && core::ptr::read_volatile(pair)[2] == 0 {
            SAVED.fetch_add(1, Relaxed);
        }
        r
    }
}

pub fn install() -> Result<(), alloc::string::String> {
    if TRAMP.load(Relaxed) != 0 {
        return Ok(());
    }
    crate::pengvin::install_game_detour(RVA, &PROLOGUE, report as *const () as usize, &TRAMP)
}

/// Puts the original prologue back.
pub fn uninstall() {
    if TRAMP.load(Relaxed) == 0 {
        return;
    }
    crate::pengvin::remove_game_detour(RVA);
    TRAMP.store(0, Relaxed);
}
