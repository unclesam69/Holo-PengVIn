//! The game's two skinning functions, hooked so that several of our mods can use them at once.
//!
//! - [`PARTS`] (`0x4E3_33F0`) turns a skeleton's pose into the matrices of one mesh. It gets a job that
//!   starts with the skeleton. By then the frame's animation, IK and physics are done, so a pose
//!   written before it is seen and nothing else.
//! - [`BODY`] (`0x534_DBA0`) does a whole body: a horse's, and the outfit parts of a person. It gets the
//!   skeleton, where the matrices go, their number and the list of bones. For the player it runs before
//!   the frame's animation is done.
//!
//! Both go through PengVIn's staged entry hooks: every mod's `before` runs (in load order), then the
//! game's function, then every mod's `after` (the other way round). They can only be staged while the
//! mod is being loaded, so [`stage`] says then what the mod will ever need; [`open`] and [`close`]
//! switch it on and off later. A closed hook costs next to nothing.
//!
//! What `after` needs is gone from the registers by then, so `before` notes it, per thread, with the
//! stack's place: calls inside a call, and other skeletons in between, each find their own.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

use pengvin_mod::hooks::Regs;
use pengvin_mod::{Host, LogLevel};
use viper::facial::SkeletonBufferView;
use viper::skin_slots;

pub const PARTS: u32 = 0x04E3_33F0;
const PARTS_ENTRY: [u8; 19] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0xF8, 0x00, 0x00, 0x00,
];
pub const BODY: u32 = 0x0534_DBA0;
const BODY_ENTRY: [u8; 19] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0xD8, 0x00, 0x00, 0x00,
];

/// Called with the skeleton about to be skinned, on any thread.
pub type Before = fn(usize);

/// What a mod wants of the hooks.
#[derive(Clone, Copy, Default)]
pub struct Wants {
    pub parts: Option<Before>,
    pub body: Option<Before>,
    /// Our own bone matrices, written after the game's (`viper::skin_slots`).
    pub matrices: bool,
}

/// PengVIn skips the callbacks of a hook while its gate is 0.
static PARTS_GATE: AtomicU64 = AtomicU64::new(0);
static BODY_GATE: AtomicU64 = AtomicU64::new(0);
static ON_PARTS: AtomicUsize = AtomicUsize::new(0);
static ON_BODY: AtomicUsize = AtomicUsize::new(0);
static STAGED: AtomicBool = AtomicBool::new(false);
static BROKEN: AtomicBool = AtomicBool::new(false);

/// Asks PengVIn for the hooks. Only while the mod is being loaded.
pub fn stage(host: &Host, wants: Wants) -> Result<(), String> {
    ON_PARTS.store(wants.parts.map_or(0, |f| f as usize), Relaxed);
    ON_BODY.store(wants.body.map_or(0, |f| f as usize), Relaxed);
    let hooks = host.hooks();
    if wants.parts.is_some() {
        // SAFETY: a Win64 function entry of whole instructions; callback and gate live for the process.
        if !unsafe { hooks.stage_entry(host.title_base() + PARTS as usize, &PARTS_ENTRY, Some(before_parts), None, 0, Some(&PARTS_GATE)) } {
            return Err(format!("PengVIn refused the hook on the skinning at {PARTS:#x}"));
        }
    }
    if wants.body.is_some() || wants.matrices {
        let after = wants.matrices.then_some(after_body as pengvin_mod::hooks::HookCallback);
        // SAFETY: as above.
        if !unsafe { hooks.stage_entry(host.title_base() + BODY as usize, &BODY_ENTRY, Some(before_body), after, 0, Some(&BODY_GATE)) } {
            return Err(format!("PengVIn refused the hook on the skinning at {BODY:#x}"));
        }
        skin_slots::HOOKED.store(wants.matrices, Relaxed);
    }
    STAGED.store(true, Relaxed);
    Ok(())
}

/// [`stage`], for a mod that also works (less well) without: says so in the log.
pub fn stage_or_warn(host: &Host, wants: Wants) {
    if let Err(e) = stage(host, wants) {
        host.log(LogLevel::Warn, &format!("{e}: going on without"));
    }
}

/// From now on the callbacks run. False: there are no hooks.
pub fn open() -> bool {
    let ok = STAGED.load(Relaxed) && !BROKEN.load(Relaxed);
    if ok {
        PARTS_GATE.store(1, Relaxed);
        BODY_GATE.store(1, Relaxed);
    }
    ok
}

pub fn close() {
    PARTS_GATE.store(0, Relaxed);
    BODY_GATE.store(0, Relaxed);
}

fn tell(f: &AtomicUsize, skel: usize) {
    let at = f.load(Relaxed);
    if at != 0 && skel != 0 {
        // SAFETY: only `stage` stores here, and only `Before`s.
        let f: Before = unsafe { core::mem::transmute(at) };
        f(skel);
    }
}

/// A panic must not leave a callback: it would end the game. The hooks stay closed after one.
fn guarded(f: impl FnOnce()) {
    if !BROKEN.load(Relaxed) && std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err() {
        BROKEN.store(true, Relaxed);
        close();
        viper::log!("skinning hook: a panic; the hooks stay closed from now on");
    }
}

unsafe extern "C" fn before_parts(_user: usize, regs: *mut Regs) {
    // SAFETY: PengVIn's registers of this call; the job's first field is the skeleton, as the function
    // itself reads it.
    let skel = unsafe { *((*regs).rcx as usize as *const usize) };
    guarded(|| tell(&ON_PARTS, skel));
}

/// One call of [`BODY`] that has begun.
#[derive(Clone, Copy)]
struct Call {
    /// Where the return address is: the stack grows down, so a call inside this one has a smaller one.
    rsp: u64,
    skel: usize,
    to: usize,
    count: usize,
    bones: usize,
}

const NO_CALL: Call = Call { rsp: 0, skel: 0, to: 0, count: 0, bones: 0 };

/// The calls a thread is in. The game doesn't nest them as far as is known; eight is plenty.
struct Calls {
    n: usize,
    of: [Call; 8],
}

impl Calls {
    const NONE: Self = Self { n: 0, of: [NO_CALL; 8] };

    /// A call begins at `rsp`. Whatever is noted there or below is over: its `after` never came (the
    /// hook was closed in between). To be said of every call, also of one that isn't noted: its own
    /// `after` would find the old note and write to where that one's matrices once were.
    fn clear(&mut self, rsp: u64) {
        while self.n > 0 && self.of[self.n - 1].rsp <= rsp {
            self.n -= 1;
        }
    }

    /// Notes a call.
    fn begin(&mut self, c: Call) {
        self.clear(c.rsp);
        if self.n < self.of.len() {
            self.of[self.n] = c;
            self.n += 1;
        }
    }

    /// The call that is over now, if it was noted.
    fn end(&mut self, rsp: u64) -> Option<Call> {
        while self.n > 0 {
            let c = self.of[self.n - 1];
            if c.rsp > rsp {
                return None;
            }
            self.n -= 1;
            if c.rsp == rsp {
                return Some(c);
            }
        }
        None
    }
}

thread_local! {
    static CALLS: RefCell<Calls> = const { RefCell::new(Calls::NONE) };
}

fn calls<R>(f: impl FnOnce(&mut Calls) -> R) -> Option<R> {
    CALLS.try_with(|c| c.try_borrow_mut().ok().map(|mut v| f(&mut v))).ok().flatten()
}

unsafe extern "C" fn before_body(_user: usize, regs: *mut Regs) {
    // SAFETY: PengVIn's registers of this call.
    let r = unsafe { &*regs };
    let skel = r.rcx as usize;
    guarded(|| {
        tell(&ON_BODY, skel);
        // (The count is 32 bits: what is above it is whatever the caller left there.)
        let c = Call { rsp: r.rsp, skel, to: r.rdx as usize, count: r.r8 as u32 as usize, bones: r.r9 as usize };
        if !skin_slots::watched(skel) {
            calls(|v| if skin_slots::stands_in(c.bones) { v.begin(c) } else { v.clear(r.rsp) });
            return;
        }
        if RECORD_MOTION.load(Relaxed) {
            record(skel);
        }
        if RECORD_POSES.load(Relaxed) {
            record_poses(skel);
        }
        calls(|v| v.begin(c));
    });
}

unsafe extern "C" fn after_body(_user: usize, regs: *mut Regs) {
    // SAFETY: PengVIn's registers at the return.
    let rsp = unsafe { (*regs).rsp };
    guarded(|| {
        if let Some(c) = calls(|v| v.end(rsp)).flatten() {
            // SAFETY: the game's own arguments, and it has just filled the list.
            unsafe { skin_slots::after(c.skel, c.to, c.count, c.bones) };
        }
    });
}

// --- A recording of the player's motion, for tuning the physics outside the game ------------------------

/// toml `record_motion`: into `motion.f32` in the data folder.
pub static RECORD_MOTION: AtomicBool = AtomicBool::new(false);
static PED: AtomicUsize = AtomicUsize::new(0);
/// The bones a recording holds.
const RECORD: [&str; 22] = [
    "SKEL_Pelvis", "SKEL_Spine0", "SKEL_Spine1", "SKEL_Spine2", "SKEL_Spine3", "SKEL_Neck0", "SKEL_Head", "SKEL_L_Clavicle",
    "SKEL_L_UpperArm", "SKEL_L_Forearm", "SKEL_L_Hand", "SKEL_R_Clavicle", "SKEL_R_UpperArm", "SKEL_R_Forearm", "SKEL_R_Hand",
    "SKEL_L_Thigh", "SKEL_L_Calf", "SKEL_L_Foot", "SKEL_R_Thigh", "SKEL_R_Calf", "SKEL_R_Foot", "SKEL_ROOT",
];
static RECORDING: Mutex<Vec<f32>> = Mutex::new(Vec::new());

/// Notes the pose the frame is drawn with (the test's recording): time, place, right, forward and up
/// axes, then place and rotation of every bone of `RECORD`.
fn record(skel: usize) {
    use std::io::Write as _;
    let ped = PED.load(Relaxed);
    // SAFETY: the live player's skeleton and entity, seen this frame.
    let Some(view) = (unsafe { SkeletonBufferView::from_skeleton(skel) }) else { return };
    let Ok(mut r) = RECORDING.lock() else { return };
    if ped == 0 || r.len() > 60 * 120 * 180 {
        return;
    }
    let (p, b) = unsafe { (viper_rt::engine::position(ped), viper_rt::engine::basis(ped)) };
    let us = viper_rt::sys::now_us() as u64 % 1_000_000_000;
    // (Seconds and the rest apart: an f32 holds no microseconds of a long time.)
    let mut row = vec![(us / 1_000_000) as f32, (us % 1_000_000) as f32, p.x, p.y, p.z];
    for v in b {
        row.extend([v.x, v.y, v.z]);
    }
    let v = skin_slots::VEHICLE.load(Relaxed);
    let mut seat = vec![row[0], row[1]];
    if v != 0 {
        // SAFETY: the live player's vehicle, seen this frame.
        let (q, b) = unsafe { (viper_rt::engine::position(v), viper_rt::engine::basis(v)) };
        seat.extend([q.x - p.x, q.y - p.y, q.z - p.z]);
        seat.extend(b.iter().flat_map(|v| [v.x, v.y, v.z]));
    }
    seat.resize(14, 0.0);
    for n in RECORD {
        let x = viper::native_mesh::skeleton_bone_index(skel, viper::glb::bones::joaat_lower(n)).filter(|&i| i >= 0).and_then(|i| view.read_object(view.bone_to_slot(i as usize)?));
        match x {
            Some(x) => { row.extend(&x.trans[..3]); row.extend(x.rot); }
            None => row.extend([f32::NAN; 7]),
        }
    }
    row.extend(seat);
    r.extend(&row);
    if (r.len() / row.len()) % 60 == 0 {
        if let Some(d) = crate::glue::data_dir() {
            if let Ok(mut f) = std::fs::File::create(d.join("motion.f32")) {
                for v in r.iter() {
                    let _ = f.write_all(&v.to_le_bytes());
                }
            }
        }
    }
}

/// toml `record_poses` (test): every bone of her skeleton ten times a second, into `poses.f32` in the data
/// folder. A row: the wall clock's seconds (whole, and the rest), the number of bones, then per bone its
/// place and rotation in object space and within its parent (14 numbers).
pub static RECORD_POSES: AtomicBool = AtomicBool::new(false);
static LAST_POSE: AtomicU64 = AtomicU64::new(0);

fn record_poses(skel: usize) {
    use std::io::Write as _;
    let now = viper_rt::sys::now_us() as u64;
    if now.saturating_sub(LAST_POSE.load(Relaxed)) < 100_000 {
        return;
    }
    LAST_POSE.store(now, Relaxed);
    // SAFETY: the live player's skeleton, about to be skinned.
    let Some(view) = (unsafe { SkeletonBufferView::from_skeleton(skel) }) else { return };
    let clock = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let mut row = vec![(clock.as_secs() % 1_000_000) as f32, clock.subsec_micros() as f32 * 1e-6, view.total_bones() as f32];
    for b in 0..view.total_bones() {
        let slot = view.bone_to_slot(b);
        for x in [slot.and_then(|s| view.read_object(s)), slot.and_then(|s| view.read_local(s))] {
            match x {
                Some(x) => { row.extend(&x.trans[..3]); row.extend(x.rot); }
                None => row.extend([f32::NAN; 7]),
            }
        }
    }
    let Some(d) = crate::glue::data_dir() else { return };
    let ids = d.join("poses.ids");
    if !ids.exists() {
        let _ = std::fs::write(&ids, bone_list(skel, &view));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(d.join("poses.f32")) {
        // (Two minutes are 60 MB; then it is enough.)
        if f.metadata().is_ok_and(|m| m.len() < 80 << 20) {
            let bytes: Vec<u8> = row.iter().flat_map(|v| v.to_le_bytes()).collect();
            let _ = f.write_all(&bytes);
        }
    }
}

/// What stands behind the numbers of a recording: a line per bone with its number, its parent's, its name's
/// hash and its rest within the parent (place, rotation); then the numbers of the face bones known by name.
fn bone_list(skel: usize, view: &SkeletonBufferView) -> String {
    use std::fmt::Write as _;
    // Where the skeleton keeps its sets of bones, and those their names' hashes.
    const SETS: usize = 0x14;
    const SET: usize = 0x18;
    const BONES: usize = 0x28;
    const COUNT: usize = 0x6C;
    let read = |at: usize| viper::native_vehicle::is_readable(at, 8).then(|| unsafe { core::ptr::read_unaligned(at as *const u64) });
    let mut hashes: Vec<u32> = Vec::new();
    for i in 0..read(skel + SETS).map_or(0, |n| (n as u32).min(16)) as usize {
        let Some(set) = read(skel + SET + i * 8).map(|v| v as usize) else { break };
        let (Some(bones), Some(n)) = (read(set + BONES).map(|v| v as usize), read(set + COUNT).map(|v| v as u16 as usize)) else { break };
        hashes.extend((0..n).map(|k| read(bones + k * 0x50 + 0x1C).map_or(0, |v| v as u32)));
    }
    let mut out = String::from("# number parent hash rest(x y z qx qy qz qw)\n");
    for b in 0..view.total_bones() {
        let rest = view.read_bind_local(b).map_or([f32::NAN; 7], |x| [x.trans[0], x.trans[1], x.trans[2], x.rot[0], x.rot[1], x.rot[2], x.rot[3]]);
        let rest: Vec<String> = rest.iter().map(|v| format!("{v:.6}")).collect();
        let _ = writeln!(out, "{b} {} {:08x} {}", view.parent_index(b).map_or(-1, |p| p as i32), hashes.get(b).copied().unwrap_or(0), rest.join(" "));
    }
    for n in FACE {
        if let Some(i) = viper::native_mesh::skeleton_bone_index(skel, viper::glb::bones::joaat_lower(n)) {
            let _ = writeln!(out, "name {n} {i}");
        }
    }
    out
}

const FACE: [&str; 32] = [
    "SKEL_Head", "FB_Root", "FB_Jaw", "FB_L_Eyeball", "FB_R_Eyeball", "FB_RetargetingRoot", "FB_Retargeting_Jaw", "FB_Retargeting_C_Chin",
    "FB_Retargeting_C_MouthUpper", "FB_Retargeting_C_MouthLower", "FB_Retargeting_C_LipUpper", "FB_Retargeting_C_LipLower",
    "FB_Retargeting_L_LipUpper", "FB_Retargeting_R_LipUpper", "FB_Retargeting_L_LipLower", "FB_Retargeting_R_LipLower",
    "FB_Retargeting_L_LipCorner", "FB_Retargeting_R_LipCorner", "FB_Retargeting_L_Cheek", "FB_Retargeting_R_Cheek",
    "FB_Retargeting_L_CheekLower", "FB_Retargeting_R_CheekLower", "FB_Retargeting_L_EyebrowInner", "FB_Retargeting_R_EyebrowInner",
    "FB_Retargeting_L_EyebrowOuter", "FB_Retargeting_R_EyebrowOuter", "FB_Retargeting_L_EyeLid", "FB_Retargeting_R_EyeLid",
    "FB_Retargeting_L_EyeLidLower", "FB_Retargeting_R_EyeLidLower", "FB_Retargeting_L_Nose", "FB_Retargeting_R_Nose",
];

/// The player's entity, for the recording.
pub fn record_of(ped: usize) {
    PED.store(ped, Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(rsp: u64, skel: usize) -> Call {
        Call { rsp, skel, ..NO_CALL }
    }

    #[test]
    fn calls_inside_calls_find_their_own() {
        let mut c = Calls::NONE;
        c.begin(call(1000, 1));
        c.begin(call(800, 2));
        // One that wasn't noted (another skeleton) ends in between.
        assert!(c.end(600).is_none());
        assert_eq!(c.end(800).map(|c| c.skel), Some(2));
        assert!(c.end(900).is_none());
        assert_eq!(c.end(1000).map(|c| c.skel), Some(1));
        assert!(c.end(1000).is_none());
    }

    #[test]
    fn an_old_note_is_not_taken_for_a_call_that_was_not_noted() {
        let mut c = Calls::NONE;
        c.begin(call(2000, 9));
        // The hook was closed during 1; then someone else's skeleton comes by at the same place.
        c.begin(call(1000, 1));
        c.clear(1000);
        assert!(c.end(1000).is_none());
        assert_eq!(c.end(2000).map(|c| c.skel), Some(9));
    }

    #[test]
    fn a_call_whose_end_was_missed_does_no_harm() {
        let mut c = Calls::NONE;
        // The hook was closed during 1 and 2.
        c.begin(call(1000, 1));
        c.begin(call(800, 2));
        c.begin(call(1000, 3));
        assert_eq!((c.n, c.end(1000).map(|c| c.skel)), (1, Some(3)));
        c.begin(call(1000, 1));
        c.begin(call(700, 2));
        assert_eq!((c.end(1000).map(|c| c.skel), c.n), (Some(1), 0));
        for i in 0..20 {
            c.begin(call(1000 - i, i as usize));
        }
        assert_eq!(c.n, 8);
        assert_eq!((c.end(1000 - 19).is_none(), c.end(1000 - 7).map(|c| c.skel)), (true, Some(7)));
    }
}
