//! Debug: a detour on the fragment draw (`0x4E5_1210`, args: sub-draw, draw handler, fragType,
//! mask, ...) that records which fragTypes are drawn (each tick the mod looks at them and adopts
//! a vehicle's high-detail fragment, which streams in and out with the camera).

use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const RVA: u32 = 0x04E5_1210;
const PROLOGUE: [u8; 19] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0xC8, 0x01, 0x00, 0x00,
];

static TRAMP: AtomicUsize = AtomicUsize::new(0);
/// The draw handler to watch (0: record every call's handler too).
pub static WATCH: AtomicUsize = AtomicUsize::new(0);
/// Recorded (handler, fragType, mask) triples.
pub static SEEN: [[AtomicUsize; 3]; 64] = [const { [const { AtomicUsize::new(0) }; 3] }; 64];
pub static CALLS: AtomicUsize = AtomicUsize::new(0);

type Orig = unsafe extern "win64" fn(usize, usize, usize, usize, usize, usize, usize, usize, usize, usize) -> usize;

unsafe extern "win64" fn spy(a: usize, h: usize, ft: usize, mask: usize, e: usize, f: usize, g: usize, i: usize, j: usize, k: usize) -> usize {
    if viper::debug::enabled() {
        CALLS.fetch_add(1, Relaxed);
    }
    let w = WATCH.load(Relaxed);
    if w == 0 || w == h {
        for slot in &SEEN {
            let cur = slot[1].load(Relaxed);
            if cur == ft {
                break;
            }
            if cur == 0 {
                slot[0].store(h, Relaxed);
                slot[2].store(mask, Relaxed);
                slot[1].store(ft, Relaxed);
                break;
            }
        }
    }
    let t: Orig = unsafe { core::mem::transmute(TRAMP.load(Relaxed)) };
    unsafe { t(a, h, ft, mask, e, f, g, i, j, k) }
}

pub fn install() -> Result<(), alloc::string::String> {
    if TRAMP.load(Relaxed) != 0 {
        return Ok(());
    }
    // Through PengVIn: our own relay-page allocation can't get memory near the title image there.
    crate::pengvin::install_game_detour(RVA, &PROLOGUE, spy as usize, &TRAMP)
}

/// Puts the original prologue back.
pub fn uninstall() {
    if TRAMP.load(Relaxed) == 0 {
        return;
    }
    crate::pengvin::remove_game_detour(RVA);
    TRAMP.store(0, Relaxed);
}

pub fn take() -> alloc::vec::Vec<(usize, usize, usize)> {
    let mut v = alloc::vec::Vec::new();
    for s in &SEEN {
        let ft = s[1].load(Relaxed);
        if ft != 0 {
            v.push((s[0].load(Relaxed), ft, s[2].load(Relaxed)));
        }
        s[1].store(0, Relaxed);
        s[0].store(0, Relaxed);
    }
    v
}
