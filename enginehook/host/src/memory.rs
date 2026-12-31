//! Memory: whether the title's can be read or written, and room for code within reach of its image.

use std::ffi::c_void;

const COMMIT_RESERVE: u32 = 0x3000;
const READ_WRITE: u32 = 0x04;
pub(crate) const EXECUTE_READ: u32 = 0x20;
const EXECUTE_READ_WRITE: u32 = 0x40;
const COMMITTED: u32 = 0x1000;
const GUARD_OR_NONE: u32 = 0x101;

#[repr(C)]
#[derive(Default)]
struct Region {
    base: usize,
    allocation: usize,
    first_protect: u32,
    partition: u32,
    size: usize,
    state: u32,
    protect: u32,
    kind: u32,
    pad: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(at: *const c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
    fn VirtualProtect(at: *const c_void, size: usize, protect: u32, was: *mut u32) -> i32;
    fn VirtualQuery(at: *const c_void, out: *mut Region, len: usize) -> usize;
    fn FlushInstructionCache(process: *mut c_void, at: *const c_void, size: usize) -> i32;
}

/// Whether every page of `[at, at + len)` is there with one of the protections in `want`.
fn all(at: usize, len: usize, want: u32) -> bool {
    let Some(end) = at.checked_add(len) else { return false };
    let mut p = at;
    while p < end {
        let mut r = Region::default();
        // SAFETY: the system writes the region it is given room for.
        if unsafe { VirtualQuery(p as *const c_void, &mut r, size_of::<Region>()) } == 0 {
            return false;
        }
        if r.state != COMMITTED || r.protect & GUARD_OR_NONE != 0 || r.protect & want == 0 {
            return false;
        }
        p = r.base + r.size;
    }
    true
}

pub(crate) extern "C" fn is_readable(at: usize, len: usize) -> bool {
    all(at, len, 0xEE)
}

pub(crate) fn is_writable(at: usize, len: usize) -> bool {
    all(at, len, 0xCC)
}

pub(crate) unsafe extern "C" fn read(at: usize, out: *mut u8, len: usize) -> bool {
    let ok = !out.is_null() && is_readable(at, len);
    if ok {
        // SAFETY: just looked at; `out` is the caller's room for `len` bytes.
        unsafe { std::ptr::copy(at as *const u8, out, len) };
    }
    ok
}

pub(crate) unsafe extern "C" fn write(at: usize, data: *const u8, len: usize) -> bool {
    let ok = !data.is_null() && is_writable(at, len);
    if ok {
        // SAFETY: just looked at; `data` has `len` bytes by the caller's promise.
        unsafe { std::ptr::copy(data, at as *mut u8, len) };
    }
    ok
}

/// Puts `code` into memory of its own that a 32-bit jump reaches from all of `[from, to)`. `make` gets the
/// address it will lie at.
pub(crate) fn place_near(from: usize, to: usize, room: usize, make: impl FnOnce(usize) -> Option<Vec<u8>>) -> Option<usize> {
    const STEP: usize = 0x1_0000;
    /// Short of 2 GiB, for the image between.
    const FAR: usize = 0x7000_0000;
    let above = to.next_multiple_of(STEP);
    let below = from & !(STEP - 1);
    let mut at = 0;
    for k in 0..FAR / STEP {
        let places = [Some(above + k * STEP).filter(|p| p + room - from < FAR), below.checked_sub((k + 1) * STEP).filter(|p| to - p < FAR && *p >= STEP)];
        for place in places.into_iter().flatten() {
            // SAFETY: a new allocation at a place of its own; it fails where there is something already.
            at = unsafe { VirtualAlloc(place as *const c_void, room, COMMIT_RESERVE, READ_WRITE) } as usize;
            if at != 0 {
                break;
            }
        }
        if at != 0 {
            break;
        }
    }
    if at == 0 {
        return None;
    }
    let code = make(at).filter(|c| c.len() <= room)?;
    let mut was = 0;
    // SAFETY: our own memory, `room` bytes long, that nothing else knows yet.
    let ok = unsafe {
        std::ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len());
        VirtualProtect(at as *const c_void, room, EXECUTE_READ, &mut was) != 0 && FlushInstructionCache(-1isize as *mut c_void, at as *const c_void, room) != 0
    };
    ok.then_some(at)
}

/// Writes `new` over the title's code at `at`, which must read `old`.
///
/// # Safety
/// No thread runs that code meanwhile, and `new` is as good there as `old`.
pub(crate) unsafe fn patch(at: usize, old: &[u8], new: &[u8]) -> bool {
    if old.len() != new.len() || !is_readable(at, old.len()) {
        return false;
    }
    // SAFETY: readable, as just seen; writable between the two calls.
    unsafe {
        if std::slice::from_raw_parts(at as *const u8, old.len()) != old {
            return false;
        }
        let mut was = 0;
        if VirtualProtect(at as *const c_void, new.len(), EXECUTE_READ_WRITE, &mut was) == 0 {
            return false;
        }
        std::ptr::copy_nonoverlapping(new.as_ptr(), at as *mut u8, new.len());
        let mut unused = 0;
        VirtualProtect(at as *const c_void, new.len(), was, &mut unused);
        FlushInstructionCache(-1isize as *mut c_void, at as *const c_void, new.len());
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_can_be_read_and_written() {
        let mut v = vec![1u8; 10_000];
        let at = v.as_mut_ptr() as usize;
        assert!(is_readable(at, v.len()) && is_writable(at, v.len()));
        assert!(is_readable(is_readable as *const () as usize, 16) && !is_writable(is_readable as *const () as usize, 16));
        assert!(!is_readable(0x10, 4) && !is_readable(usize::MAX - 2, 8));
        // SAFETY: the vector's own bytes.
        assert!(unsafe { write(at + 1, [7, 8].as_ptr(), 2) });
        assert_eq!(v[..4], [1, 7, 8, 1]);
    }
}
