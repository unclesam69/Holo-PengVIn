//! Hooks on the title's functions and calls.
//!
//! They are asked for while the mods load ([`Staged`]) and written together before the title runs. Several mods
//! can hook one place: every `before` runs in the order they were loaded, then the title's function, then every
//! `after` the other way round.
//!
//! A hooked function begins with a jump to a thunk of ours. It saves the registers as `pengvin_mod::hooks::Regs`
//! has them, calls [`dispatch_before`], puts them back, runs the instructions the jump lies on and goes on behind
//! them. If somebody wants the function's end, the return address on the stack becomes the thunk's second half and
//! the real one waits in [`RETURNS`].

use std::cell::RefCell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use pengvin_mod::hooks::{HookCallback, Regs};

use crate::memory;

const _: () = {
    use std::mem::offset_of;
    assert!(size_of::<Regs>() == 0x190);
    assert!(offset_of!(Regs, rsp) == 0x100 && offset_of!(Regs, r15) == 0x108);
    assert!(offset_of!(Regs, rax) == 0x178 && offset_of!(Regs, ret) == 0x188);
};

#[derive(Clone, Copy)]
pub(crate) struct Hook {
    pub(crate) before: Option<HookCallback>,
    pub(crate) after: Option<HookCallback>,
    pub(crate) user: usize,
    /// Null, or a number that stays where it is: 0 switches the hook off.
    pub(crate) gate: *const u64,
    /// Which mod asked (its place in the list).
    pub(crate) owner: usize,
}

// SAFETY: functions, and a gate that is only read as an atomic.
unsafe impl Send for Hook {}
// SAFETY: as above.
unsafe impl Sync for Hook {}

impl Hook {
    fn on(&self) -> bool {
        // SAFETY: a gate is aligned (checked when it was staged) and stays for as long as the process.
        self.gate.is_null() || unsafe { AtomicU64::from_ptr(self.gate.cast_mut()) }.load(Ordering::Acquire) != 0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// A function's first instructions.
    Entry,
    /// A `call` of this address.
    Call(usize),
}

struct Edit {
    at: usize,
    old: Vec<u8>,
    kind: Kind,
    hooks: Vec<Hook>,
}

/// What the mods have asked for so far.
#[derive(Default)]
pub(crate) struct Staged(Vec<Edit>);

pub(crate) static STAGED: Mutex<Option<Staged>> = Mutex::new(None);

impl Staged {
    fn add(&mut self, at: usize, old: &[u8], kind: Kind, hook: Hook) -> bool {
        if (hook.before.is_none() && hook.after.is_none()) || !(hook.gate as usize).is_multiple_of(8) {
            return false;
        }
        if let Some(e) = self.0.iter_mut().find(|e| at < e.at + e.old.len() && e.at < at + old.len()) {
            let same = e.at == at && e.old == old && e.kind == kind;
            if same {
                e.hooks.push(hook);
            }
            return same;
        }
        let mut now = vec![0; old.len()];
        // SAFETY: room for as many bytes as are asked for.
        if !unsafe { memory::read(at, now.as_mut_ptr(), now.len()) } || now != old {
            return false;
        }
        self.0.push(Edit { at, old: old.to_vec(), kind, hooks: vec![hook] });
        true
    }

    /// A hook on the function at `at`, whose first whole instructions are `old`.
    pub(crate) fn entry(&mut self, at: usize, old: &[u8], hook: Hook) -> bool {
        old.len() >= 5 && moves(old) && self.add(at, old, Kind::Entry, hook)
    }

    /// A hook on the direct call at `at` of the function `target`.
    pub(crate) fn call(&mut self, at: usize, target: usize, hook: Hook) -> bool {
        branch(0xE8, at, target).is_some_and(|old| self.add(at, &old, Kind::Call(target), hook))
    }

    /// Drops what the mod `owner` asked for.
    pub(crate) fn forget(&mut self, owner: usize) {
        for e in &mut self.0 {
            e.hooks.retain(|h| h.owner != owner);
        }
        self.0.retain(|e| !e.hooks.is_empty());
    }

    /// Writes all of them. An error names the place; then the title must not run.
    ///
    /// # Safety
    /// None of the title's threads runs.
    pub(crate) unsafe fn write(self) -> Result<usize, String> {
        let n = self.0.len();
        for e in self.0 {
            let what = format!("the hook at {:#x}", e.at);
            let site: &'static Site = Box::leak(Box::new(Site { hooks: e.hooks, second: AtomicUsize::new(0) }));
            let (moved, resume) = match e.kind {
                Kind::Entry => (&e.old[..], e.at + e.old.len()),
                Kind::Call(target) => (&[][..], target),
            };
            let thunk = memory::place_near(e.at, e.at + e.old.len(), 0x1000, |at| {
                let (code, second) = thunk(site, moved, resume);
                site.second.store(at + second, Ordering::Release);
                Some(code)
            })
            .ok_or_else(|| format!("no memory within reach for {what}"))?;
            let op = if e.kind == Kind::Entry { 0xE9 } else { 0xE8 };
            let mut new = branch(op, e.at, thunk).ok_or_else(|| format!("{what} does not reach its code"))?.to_vec();
            new.resize(e.old.len(), 0x90);
            // SAFETY: the caller's promise; the bytes were these when the hook was staged.
            if !unsafe { memory::patch(e.at, &e.old, &new) } {
                return Err(format!("{what} could not be written"));
            }
        }
        Ok(n)
    }
}

/// `call` or `jmp` (`op`) at `at` to `to`.
fn branch(op: u8, at: usize, to: usize) -> Option<[u8; 5]> {
    let far = i32::try_from(to as i64 - (at as i64 + 5)).ok()?;
    let [a, b, c, d] = far.to_le_bytes();
    Some([op, a, b, c, d])
}

/// Whether `code` is made of whole instructions that do the same wherever they lie, of the few kinds that functions
/// begin with: `push`, `sub rsp`, moves between registers and into the caller's stack room.
fn moves(code: &[u8]) -> bool {
    let mut c = code;
    while !c.is_empty() {
        let n = match *c {
            [0x50..=0x57, ..] => 1,
            [0x40 | 0x41, 0x50..=0x57, ..] => 2,
            [0x48, 0x83, 0xEC, _, ..] => 4,
            [0x48, 0x81, 0xEC, _, _, _, _, ..] => 7,
            // mov r64, r64
            [0x48 | 0x49 | 0x4C | 0x4D, 0x89 | 0x8B, m, ..] if m >= 0xC0 => 3,
            // mov [rsp + d8], r64
            [0x48 | 0x4C, 0x89, m, 0x24, _, ..] if m & 0xC7 == 0x44 => 5,
            _ => return false,
        };
        if n > c.len() {
            return false;
        }
        c = &c[n..];
    }
    true
}

struct Site {
    hooks: Vec<Hook>,
    /// The thunk's second half.
    second: AtomicUsize,
}

/// A call whose end somebody waits for: where it really returns to, and which hooks (a bit each).
#[derive(Clone, Copy)]
struct Return {
    to: u64,
    /// The stack where the return address lies.
    rsp: u64,
    who: u64,
}

thread_local! {
    static RETURNS: RefCell<Vec<Return>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "win64" fn dispatch_before(site: *const Site, regs: *mut Regs) {
    // SAFETY: the thunk's own site, and the registers it has just saved.
    let site = unsafe { &*site };
    let mut who = 0u64;
    for (i, h) in site.hooks.iter().enumerate().filter(|(_, h)| h.on()) {
        if let Some(f) = h.before {
            // SAFETY: the mod's callback, with its own argument.
            unsafe { f(h.user, regs) };
        }
        if h.after.is_some() && i < 64 {
            who |= 1 << i;
        }
    }
    if who != 0 {
        // SAFETY: as above.
        let r = unsafe { &mut *regs };
        let noted = RETURNS.try_with(|v| v.borrow_mut().push(Return { to: r.ret, rsp: r.rsp, who })).is_ok();
        if noted {
            r.ret = site.second.load(Ordering::Acquire) as u64;
        }
    }
}

unsafe extern "win64" fn dispatch_after(site: *const Site, regs: *mut Regs) {
    // SAFETY: as in `dispatch_before`.
    let (site, r) = unsafe { (&*site, &mut *regs) };
    let back = RETURNS.with(|v| {
        let mut v = v.borrow_mut();
        // Calls inside this one that never came back (the title left them by an exception) are over too.
        while v.last().is_some_and(|b| b.rsp < r.rsp) {
            v.pop();
        }
        v.pop()
    });
    let Some(back) = back else {
        // Nowhere to return to: going on would run anything.
        std::process::abort();
    };
    r.ret = back.to;
    for (i, h) in site.hooks.iter().enumerate().rev() {
        if let (Some(f), true) = (h.after, i < 64 && back.who >> i & 1 != 0) {
            // SAFETY: the mod's callback, with its own argument.
            unsafe { f(h.user, regs) };
        }
    }
}

/// `pushfq`, then rax, rcx, rdx, r8 to r11, rbx, rsi, rdi, rbp, r12 to r15.
const PUSH: [u8; 24] = [
    0x9C, 0x50, 0x51, 0x52, 0x41, 0x50, 0x41, 0x51, 0x41, 0x52, 0x41, 0x53, 0x53, 0x56, 0x57, 0x55, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57,
];
const POP: [u8; 24] = [
    0x41, 0x5F, 0x41, 0x5E, 0x41, 0x5D, 0x41, 0x5C, 0x5D, 0x5F, 0x5E, 0x5B, 0x41, 0x5B, 0x41, 0x5A, 0x41, 0x59, 0x41, 0x58, 0x5A, 0x59, 0x58, 0x9D,
];

/// `movups` of all sixteen, to (`0x11`) or from (`0x10`) `[rsp + 16 n]`.
fn xmm(c: &mut Vec<u8>, op: u8) {
    for n in 0..16u8 {
        if n >= 8 {
            c.push(0x44);
        }
        let reg = (n & 7) << 3;
        c.extend([0x0F, op, 0x84 | reg, 0x24]);
        c.extend((u32::from(n) * 16).to_le_bytes());
    }
}

/// Saves the registers, calls `f(site, registers)`, puts them back.
fn around(c: &mut Vec<u8>, site: usize, f: usize) {
    c.extend(PUSH);
    c.extend([0x48, 0x8D, 0x84, 0x24, 0x80, 0, 0, 0, 0x50]); // lea rax, [rsp + 80h]; push rax
    c.extend([0x48, 0x81, 0xEC, 0x00, 0x01, 0, 0]); // sub rsp, 100h
    xmm(c, 0x11);
    c.extend([0x48, 0x89, 0xE5, 0x48, 0x83, 0xE4, 0xF0, 0x48, 0x83, 0xEC, 0x20]); // mov rbp, rsp; and rsp, -16; sub rsp, 20h
    c.extend([0x48, 0xB9]); // mov rcx, site
    c.extend((site as u64).to_le_bytes());
    c.extend([0x48, 0x89, 0xEA, 0xFC, 0x48, 0xB8]); // mov rdx, rbp; cld; mov rax, f
    c.extend((f as u64).to_le_bytes());
    c.extend([0xFF, 0xD0, 0x48, 0x89, 0xEC]); // call rax; mov rsp, rbp
    xmm(c, 0x10);
    c.extend([0x48, 0x81, 0xC4, 0x08, 0x01, 0, 0]); // add rsp, 108h
    c.extend(POP);
}

/// The code of one place, and where in it the second half begins. It holds only whole addresses: it does the
/// same wherever it lies.
fn thunk(site: &'static Site, moved: &[u8], resume: usize) -> (Vec<u8>, usize) {
    let at = std::ptr::from_ref(site) as usize;
    let mut c = Vec::with_capacity(1024);
    let gates: Vec<usize> = site.hooks.iter().map(|h| h.gate as usize).collect();
    // All of them switched off: straight on. This runs thousands of times a frame.
    let mut skip = None;
    if !gates.contains(&0) && gates.len() <= 8 {
        c.extend([0x50, 0x9C]); // push rax; pushfq
        let mut found = Vec::new();
        for g in &gates {
            c.extend([0x48, 0xB8]); // mov rax, gate
            c.extend((*g as u64).to_le_bytes());
            c.extend([0x48, 0x83, 0x38, 0x00, 0x0F, 0x85, 0, 0, 0, 0]); // cmp qword [rax], 0; jne
            found.push(c.len());
        }
        c.extend([0x9D, 0x58, 0xE9, 0, 0, 0, 0]); // popfq; pop rax; jmp to the moved instructions
        skip = Some(c.len());
        for f in found {
            let far = (c.len() - f) as u32;
            c[f - 4..f].copy_from_slice(&far.to_le_bytes());
        }
        c.extend([0x9D, 0x58]);
    }
    around(&mut c, at, dispatch_before as *const () as usize);
    if let Some(s) = skip {
        let far = (c.len() - s) as u32;
        c[s - 4..s].copy_from_slice(&far.to_le_bytes());
    }
    c.extend(moved);
    c.extend([0xFF, 0x25, 0, 0, 0, 0]); // jmp [rip]
    c.extend((resume as u64).to_le_bytes());
    let second = c.len();
    c.extend([0x6A, 0x00]); // push 0: where the return address goes
    around(&mut c, at, dispatch_after as *const () as usize);
    c.push(0xC3);
    (c, second)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    static SEEN: Mutex<Vec<(usize, u64, u64)>> = Mutex::new(Vec::new());
    static GATE: AtomicU64 = AtomicU64::new(1);
    static AFTER: AtomicU32 = AtomicU32::new(0);

    unsafe extern "C" fn before(user: usize, r: *mut Regs) {
        // SAFETY: the thunk's registers.
        let r = unsafe { &mut *r };
        SEEN.lock().unwrap().push((user, r.rcx, r.rdx));
        r.rdx += 100;
    }

    unsafe extern "C" fn after(user: usize, r: *mut Regs) {
        // SAFETY: as above.
        let r = unsafe { &mut *r };
        AFTER.fetch_add(1, Ordering::Relaxed);
        r.rax = r.rax * 10 + user as u64;
    }

    /// `push rsi; push rdi; push rbx; sub rsp, 30h; mov rax, rcx; add rax, rdx; add rsp, 30h; pop rbx; pop rdi; pop rsi; ret`
    const CODE: [u8; 21] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30, 0x48, 0x89, 0xC8, 0x48, 0x01, 0xD0, 0x48, 0x83, 0xC4, 0x30, 0x5B, 0x5F, 0x5E, 0xC3];

    #[test]
    fn a_function_with_two_hooks_and_a_gate() {
        let near = moves as *const () as usize;
        let at = memory::place_near(near, near + 1, 0x1000, |_| Some(CODE.to_vec())).unwrap();
        // SAFETY: the code above: two numbers in, their sum out.
        let f: extern "win64" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(at) };
        assert_eq!(f(1, 2), 3);
        let gate = GATE.as_ptr().cast_const();
        let mut s = Staged::default();
        assert!(s.entry(at, &CODE[..7], Hook { before: Some(before), after: Some(after), user: 1, gate, owner: 0 }));
        assert!(s.entry(at, &CODE[..7], Hook { before: Some(before), after: Some(after), user: 2, gate, owner: 1 }));
        assert!(!s.entry(at, &CODE[..4], Hook { before: Some(before), after: None, user: 3, gate, owner: 1 }));
        assert!(!s.entry(at + 1, &[0; 7], Hook { before: Some(before), after: None, user: 3, gate, owner: 1 }));
        // SAFETY: nobody runs it.
        assert_eq!(unsafe { s.write() }, Ok(1));
        // Both add 100; the second to come is the first to go: (203 * 10 + 2) * 10 + 1.
        assert_eq!(f(1, 2), (203 * 10 + 2) * 10 + 1);
        assert_eq!(*SEEN.lock().unwrap(), [(1, 1, 2), (2, 1, 102)]);
        GATE.store(0, Ordering::Relaxed);
        assert_eq!((f(1, 2), AFTER.load(Ordering::Relaxed)), (3, 2));
        // The same again on many threads at once.
        GATE.store(1, Ordering::Relaxed);
        std::thread::scope(|t| {
            for _ in 0..8 {
                t.spawn(|| assert!((0..2000).all(|k| f(k, 0) == ((k + 200) * 10 + 2) * 10 + 1)));
            }
        });
    }

    #[test]
    fn only_instructions_that_can_be_moved() {
        assert!(moves(&[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0xD8, 0, 0, 0]));
        assert!(moves(&[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30]));
        assert!(!moves(&[0x48, 0x81, 0xEC, 0xD8, 0]) && !moves(&[0x8B, 0x35, 1, 2, 3, 4]) && !moves(&[0xE8, 0, 0, 0, 0]));
    }
}
