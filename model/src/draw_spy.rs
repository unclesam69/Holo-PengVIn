//! Debug: a detour on the fragment draw (`0x4E5_1210`, args: sub-draw, draw handler, fragType,
//! mask, ...) that records which fragTypes are drawn (each tick the mod looks at them and adopts
//! a vehicle's high-detail fragment, which streams in and out with the camera).

use core::sync::atomic::{AtomicUsize, Ordering::{Acquire, Relaxed, Release}};

const RVA: u32 = 0x04E5_1210;
const PROLOGUE: [u8; 19] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0xC8, 0x01, 0x00, 0x00,
];

static TRAMP: AtomicUsize = AtomicUsize::new(0);
/// The draw handler to watch (0: record every call's handler too).
pub static WATCH: AtomicUsize = AtomicUsize::new(0);
/// Recorded (handler, fragType, mask) triples, found by the fragType's hash. A street has hundreds
/// of fragments: a short list filled with whatever was drawn first, and whether the cart was among
/// them was down to when in the frame the mod looked.
const SLOTS: usize = 2048;
static SEEN: [[AtomicUsize; 3]; SLOTS] = [const { [const { AtomicUsize::new(0) }; 3] }; SLOTS];
/// Draws that found no slot.
pub static DROPPED: AtomicUsize = AtomicUsize::new(0);
pub static CALLS: AtomicUsize = AtomicUsize::new(0);

type Orig = unsafe extern "win64" fn(usize, usize, usize, usize, usize, usize, usize, usize, usize, usize) -> usize;

unsafe extern "win64" fn spy(a: usize, h: usize, ft: usize, mask: usize, e: usize, f: usize, g: usize, i: usize, j: usize, k: usize) -> usize {
    if viper::debug::enabled() {
        CALLS.fetch_add(1, Relaxed);
    }
    let w = WATCH.load(Relaxed);
    if w == 0 || w == h {
        let first = (ft >> 4).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 53;
        let mut kept = ft == 0;
        for i in 0..16 {
            let slot = &SEEN[(first + i) % SLOTS];
            // (Several threads draw: the first to claim the slot fills it.)
            match slot[1].compare_exchange(0, ft, Relaxed, Relaxed) {
                Ok(_) => {
                    slot[2].store(mask, Relaxed);
                    slot[0].store(h, Release);
                    kept = true;
                }
                Err(cur) => kept |= cur == ft,
            }
            if kept {
                break;
            }
        }
        if !kept {
            DROPPED.fetch_add(1, Relaxed);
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
        // (No handler yet: a draw is just filling it in, so it is left for next time.)
        let h = s[0].load(Acquire);
        if h != 0 {
            v.push((h, s[1].load(Relaxed), s[2].load(Relaxed)));
            s[0].store(0, Relaxed);
            s[1].store(0, Release);
        }
    }
    v
}
