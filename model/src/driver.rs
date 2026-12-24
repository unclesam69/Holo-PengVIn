//! RDR2's cart driver, played on the player: sitting, leaning with the wagon, working the reins and
//! backing up. The clips (tools/rdr2_driver_anim.py) are local bone rotations; GTA VI's people have
//! the same bones with the same axes, so they are written as they are. The seat still places the
//! pelvis, and the game keeps the head and the fingers. The horse's gaits (gaits.rs) are written the
//! same way.

extern crate std;

use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

use viper::facial::{quat_mul, quat_normalize, quat_rotate_vec3, SkeletonBufferView};

type Quat = [f32; 4];

pub struct Clips {
    /// Name hashes of the bones.
    pub bones: Vec<u32>,
    /// Per clip: frames (1/30 s) of one rotation per bone.
    clips: Vec<Vec<Quat>>,
}

/// The rotation that takes x, y and z to these three axes.
fn quat_of([x, y, z]: [[f32; 3]; 3]) -> Quat {
    // The biggest component first, so that nothing is divided by almost zero.
    let t = [x[0] - y[1] - z[2], y[1] - x[0] - z[2], z[2] - x[0] - y[1], x[0] + y[1] + z[2]];
    let k = (0..4).fold(3, |m, i| if t[i] > t[m] { i } else { m });
    let q = match k {
        0 => [1.0 + t[0], x[1] + y[0], z[0] + x[2], y[2] - z[1]],
        1 => [x[1] + y[0], 1.0 + t[1], y[2] + z[1], z[0] - x[2]],
        2 => [z[0] + x[2], y[2] + z[1], 1.0 + t[2], x[1] - y[0]],
        _ => [y[2] - z[1], z[0] - x[2], x[1] - y[0], 1.0 + t[3]],
    };
    quat_normalize(q)
}

/// The packed clips, in the order the packer was given them.
#[derive(Clone, Copy)]
enum Clip {
    Sit,
    LeanLeft,
    LeanRight,
    LeanForward,
    LeanBack,
    Steer,
    Reverse,
    SteerReverse,
}

impl Clips {
    pub fn parse(b: &[u8]) -> Option<Self> {
        let u16_at = |at: usize| Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?));
        if b.get(..4)? != b"CDRV" {
            return None;
        }
        let (n, count) = (u16_at(4)? as usize, u16_at(6)? as usize);
        if n == 0 || count != Clip::SteerReverse as usize + 1 {
            return None;
        }
        let bones = (0..n).map(|i| Some(u32::from_le_bytes(b.get(8 + 4 * i..12 + 4 * i)?.try_into().ok()?))).collect::<Option<Vec<_>>>()?;
        let mut at = 8 + 4 * n + 2 * count;
        let mut clips = Vec::new();
        for c in 0..count {
            let frames = u16_at(8 + 4 * n + 2 * c)? as usize;
            if frames == 0 {
                return None;
            }
            let mut v = Vec::with_capacity(frames * n);
            for _ in 0..frames * n {
                let mut q = [0.0; 4];
                for x in &mut q {
                    *x = u16_at(at)? as i16 as f32 / 32767.0;
                    at += 2;
                }
                v.push(quat_normalize(q));
            }
            clips.push(v);
        }
        Some(Self { bones, clips })
    }

    fn at(&self, clip: Clip, frame: f32, bone: usize) -> Quat {
        let c = &self.clips[clip as usize];
        let last = c.len() / self.bones.len() - 1;
        let f = frame.clamp(0.0, last as f32);
        let i = f as usize;
        let n = self.bones.len();
        mix(c[i * n + bone], c[(i + 1).min(last) * n + bone], f - i as f32)
    }

    fn frames(&self, clip: Clip) -> f32 {
        (self.clips[clip as usize].len() / self.bones.len() - 1) as f32
    }

    /// Round and round, `t` seconds in.
    fn looped(&self, clip: Clip, t: f32, bone: usize) -> Quat {
        self.at(clip, (t * 30.0) % self.frames(clip).max(1.0), bone)
    }

    /// The body `t` seconds in. `steer` -1 (left) to 1, `side` and `fore` the leans (-1 left/back to
    /// 1 right/forward), `back` how far into backing up.
    pub fn pose(&self, t: f32, steer: f32, side: f32, fore: f32, back: f32) -> Vec<Quat> {
        (0..self.bones.len())
            .map(|b| {
                let mut q = self.looped(Clip::Sit, t, b);
                if back > 0.0 {
                    q = mix(q, self.looped(Clip::Reverse, t, b), back.min(1.0));
                }
                for (amount, clip) in [
                    (-side, Clip::LeanLeft),
                    (side, Clip::LeanRight),
                    (fore, Clip::LeanForward),
                    (-fore, Clip::LeanBack),
                ] {
                    if amount > 0.0 {
                        q = mix(q, self.looped(clip, t, b), amount.min(1.0));
                    }
                }
                // The steering clips are changes on top: left at the start, straight in the middle.
                let pull = |clip| self.at(clip, (steer.clamp(-1.0, 1.0) + 1.0) * 0.5 * self.frames(clip), b);
                let add = mix(pull(Clip::Steer), pull(Clip::SteerReverse), back.clamp(0.0, 1.0));
                quat_normalize(quat_mul(add, q))
            })
            .collect()
    }
}

/// RDR2's clips of getting on and off (tools/rdr2_mount_anim.py): where the person goes, relative to
/// the cart, and the body.
pub struct Mount {
    pub bones: Vec<u32>,
    clips: Vec<Vec<Step>>,
}

#[derive(Clone)]
pub struct Step {
    /// The person's place and heading, in the cart's frame of the clips.
    pub at: [f32; 3],
    pub heading: f32,
    /// The hips' place and rotation in the same frame.
    pub hips: [f32; 3],
    pub turn: Quat,
    pub pose: Vec<Quat>,
}

impl Mount {
    /// Per side (left, right) ten ways to walk up and the climb; then letting go and jumping down.
    pub const WAYS: usize = 10;
    pub const SIDE: usize = Self::WAYS + 1;
    pub const OFF: usize = 2 * Self::SIDE;

    pub fn parse(b: &[u8]) -> Option<Self> {
        let u16_at = |at: usize| Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?));
        let u32_at = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
        if b.get(..4)? != b"CMNT" {
            return None;
        }
        let (n, count) = (u16_at(4)? as usize, u16_at(6)? as usize);
        if n == 0 || count != Self::OFF + 2 {
            return None;
        }
        let bones = (0..n).map(|i| u32_at(8 + 4 * i)).collect::<Option<Vec<_>>>()?;
        let mut at = 8 + 4 * n + 2 * count;
        let quat = |at: usize| {
            let mut q = [0.0; 4];
            for (i, x) in q.iter_mut().enumerate() {
                *x = u16_at(at + 2 * i)? as i16 as f32 / 32767.0;
            }
            Some(quat_normalize(q))
        };
        let mut clips = Vec::new();
        for c in 0..count {
            let frames = u16_at(8 + 4 * n + 2 * c)? as usize;
            if frames < 2 {
                return None;
            }
            let mut v = Vec::with_capacity(frames);
            for _ in 0..frames {
                let mut f = [0.0; 7];
                for (i, x) in f.iter_mut().enumerate() {
                    *x = f32::from_bits(u32_at(at + 4 * i)?);
                }
                v.push(Step {
                    at: [f[0], f[1], f[2]],
                    heading: f[3],
                    hips: [f[4], f[5], f[6]],
                    turn: quat(at + 28)?,
                    pose: (0..n).map(|i| quat(at + 36 + 8 * i)).collect::<Option<Vec<_>>>()?,
                });
                at += 36 + 8 * n;
            }
            clips.push(v);
        }
        Some(Self { bones, clips })
    }

    pub fn seconds(&self, clip: usize) -> f32 {
        (self.clips[clip].len() - 1) as f32 / 30.0
    }

    pub fn first(&self, clip: usize) -> &Step {
        &self.clips[clip][0]
    }

    pub fn at(&self, clip: usize, t: f32) -> Step {
        let c = &self.clips[clip];
        let f = (t * 30.0).clamp(0.0, (c.len() - 1) as f32);
        let (a, b) = (&c[f as usize], &c[(f as usize + 1).min(c.len() - 1)]);
        let k = f - (f as usize) as f32;
        let line = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * k);
        Step {
            at: line(a.at, b.at),
            heading: a.heading + viper_rt::math::wrap_angle(b.heading - a.heading) * k,
            hips: line(a.hips, b.hips),
            turn: mix(a.turn, b.turn, k),
            pose: a.pose.iter().zip(&b.pose).map(|(&a, &b)| mix(a, b, k)).collect(),
        }
    }
}

pub fn mix(a: Quat, b: Quat, t: f32) -> Quat {
    let dot: f32 = (0..4).map(|i| a[i] * b[i]).sum();
    let s = if dot < 0.0 { -t } else { t };
    quat_normalize(core::array::from_fn(|i| a[i] * (1.0 - t) + b[i] * s))
}

/// What to write.
#[derive(Default)]
struct Target {
    skel: usize,
    names: Vec<u32>,
    /// The person, and where in the world the hips go instead of where the game has them: place,
    /// rotation, and how much of it.
    hips: Option<(usize, [f32; 3], Quat, f32)>,
    /// The root's own transform.
    root: Option<([f32; 3], Quat)>,
    bones: Vec<usize>,
    pose: Vec<Quat>,
    /// The game's own transforms, put back at the next tick: its physics and logic work from them.
    own: Vec<(usize, viper::facial::TransformV, viper::facial::TransformV)>,
    /// Where the bones were put, by slot.
    wrote: Vec<(usize, [f32; 4])>,
}

impl Target {
    /// Puts the game's own pose back (it does not write every bone every frame).
    fn give_back(&mut self, view: &mut SkeletonBufferView) {
        for (slot, local, object) in self.own.drain(..) {
            view.write_local(slot, local);
            view.write_object(slot, object);
        }
    }

    /// The face's skeleton hangs on this one without a parent bone in it: all of it goes along with the
    /// head, every bone as the game had it.
    fn carry_faces(&self, view: &mut SkeletonBufferView) {
        let own = |slot: usize| self.own.iter().find(|o| o.0 == slot).map(|o| o.2);
        let head = viper::native_mesh::skeleton_bone_index(self.skel, viper::glb::bones::joaat_lower("SKEL_Head"));
        let head = head.and_then(|i| view.bone_to_slot(usize::try_from(i).ok()?)).and_then(|s| Some((s, own(s)?, view.read_object(s)?)));
        let Some((_, was, is)) = head else { return };
        let turned = quat_mul(is.rot, [-was.rot[0], -was.rot[1], -was.rot[2], was.rot[3]]);
        for b in 1..view.total_bones() {
            let mut root = b;
            while let Some(p) = view.parent_index(root) {
                root = p;
            }
            if root == 0 {
                continue;
            }
            let near = |x: &viper::facial::TransformV| [0, 1, 2].map(|i| x.trans[i] - was.trans[i]);
            // (The other skeletons without a parent, by the ground, are aiming helpers.)
            let hangs = view.bone_to_slot(root).and_then(own).is_some_and(|r| near(&r).iter().map(|v| v * v).sum::<f32>() < 0.25);
            let Some((slot, mut x)) = view.bone_to_slot(b).and_then(|s| Some((s, own(s)?))).filter(|_| hangs) else { continue };
            let off = quat_rotate_vec3(turned, near(&x));
            for i in 0..3 {
                x.trans[i] = is.trans[i] + off[i];
            }
            x.rot = quat_normalize(quat_mul(turned, x.rot));
            view.write_object(slot, x);
        }
    }

    /// Writes the pose, keeping the game's own.
    fn write(&mut self, view: &mut SkeletonBufferView) {
        // Written once already this frame: what the game has not touched since is not its own.
        let before = core::mem::take(&mut self.own);
        let still: Vec<bool> = self.wrote.iter().map(|w| self.off(view, w) < 1e-5).collect();
        self.put(view);
        if !before.is_empty() {
            for ((slot, _), _) in self.wrote.iter().zip(&still).filter(|(_, &same)| same) {
                if let (Some(old), Some(now)) = (before.iter().find(|o| o.0 == *slot), self.own.iter_mut().find(|o| o.0 == *slot)) {
                    *now = *old;
                }
            }
        }
        self.wrote = (0..view.active_bones()).filter_map(|s| Some((s, view.read_object(s)?.trans))).collect();
    }

    /// How far the bones are from where they were written (m).
    fn moved(&self, view: &SkeletonBufferView) -> f32 {
        self.bones.iter().filter_map(|&b| view.bone_to_slot(b)).filter_map(|s| self.wrote.get(s)).map(|w| self.off(view, w)).fold(0.0, f32::max)
    }

    fn off(&self, view: &SkeletonBufferView, &(s, was): &(usize, [f32; 4])) -> f32 {
        view.read_object(s).map_or(0.0, |x| (0..3).map(|i| (x.trans[i] - was[i]).powi(2)).sum::<f32>().sqrt())
    }

    fn put(&mut self, view: &mut SkeletonBufferView) {
        self.own = (0..view.active_bones()).filter_map(|s| Some((s, view.read_local(s)?, view.read_object(s)?))).collect();
        for (&b, &q) in self.bones.iter().zip(&self.pose) {
            let Some(slot) = view.bone_to_slot(b) else { continue };
            if let Some(mut x) = view.read_local(slot) {
                x.rot = q;
                view.write_local(slot, x);
            }
        }
        if let (Some((ped, at, turn, much)), Some(slot)) = (self.hips, view.bone_to_slot(0)) {
            if let Some(mut x) = view.read_local(slot) {
                // From the world to the person as they stand in this frame.
                // SAFETY: the live player, set this frame.
                let (p, [r, f, u]) = unsafe { (viper_rt::engine::position(ped), viper_rt::engine::basis(ped)) };
                let d = viper_rt::math::Vec3::new(at[0], at[1], at[2]) - p;
                for (now, to) in x.trans.iter_mut().zip([d.dot(r), d.dot(f), d.dot(u)]) {
                    *now += (to - *now) * much;
                }
                let q = quat_of([r, f, u].map(|v| [v.x, v.y, v.z]));
                x.rot = mix(x.rot, quat_mul([-q[0], -q[1], -q[2], q[3]], turn), much);
                view.write_local(slot, x);
            }
            let mut all = self.bones.clone();
            all.push(0);
            view.propagate_bones(&all);
        } else if let (Some((at, turn)), Some(slot)) = (self.root, view.bone_to_slot(0)) {
            if let Some(mut x) = view.read_local(slot) {
                x.trans[..3].copy_from_slice(&at);
                x.rot = turn;
                view.write_local(slot, x);
            }
            let mut all = self.bones.clone();
            all.push(0);
            view.propagate_bones(&all);
            self.carry_faces(view);
        } else {
            view.propagate_bones(&self.bones);
        }
    }
}

/// One of those whose pose is written.
struct Slot {
    target: Mutex<Option<Target>>,
    /// The skeleton to write to, for a quick look from the hook (0: none).
    skel: AtomicUsize,
    fresh: AtomicU32,
}

impl Slot {
    const fn new() -> Self {
        Self { target: Mutex::new(None), skel: AtomicUsize::new(0), fresh: AtomicU32::new(0) }
    }

    /// Stops. `skel` is the skeleton if it is still there, to put its own pose back.
    fn clear(&self, skel: usize) {
        self.skel.store(0, Relaxed);
        self.fresh.store(0, Relaxed);
        if let Ok(mut t) = self.target.lock() {
            if let Some(mut o) = t.take().filter(|o| skel != 0 && o.skel == skel) {
                // SAFETY: the caller passes a live skeleton.
                if let Some(mut view) = unsafe { SkeletonBufferView::from_skeleton(skel) } {
                    o.give_back(&mut view);
                }
            }
        }
    }
}

static DRIVER: Slot = Slot::new();
static HORSE: Slot = Slot::new();
/// Whoever sits beside the driver.
static RIDER: Slot = Slot::new();
/// Where her hands hold the reins (left, right), relative to her as the skeleton sees it.
static HANDS: Mutex<Option<[[f32; 3]; 2]>> = Mutex::new(None);
pub static WRITES: AtomicU32 = AtomicU32::new(0);

/// Sets the pose for the frame. Returns how far (degrees-ish, 0 to 1 as sine of half the angle)
/// the skeleton is from what was written last, before anything new is written.
pub fn set(skel: usize, names: &[u32], pose: Vec<Quat>, blend: f32, hips: Option<(usize, [f32; 3], Quat, f32)>) -> Option<f32> {
    let mut t = DRIVER.target.lock().ok()?;
    // SAFETY: the caller passes the live player's skeleton.
    let mut view = unsafe { SkeletonBufferView::from_skeleton(skel) }?;
    if let Some(o) = t.as_mut().filter(|o| o.skel == skel) {
        o.give_back(&mut view);
    }
    if t.as_ref().is_none_or(|o| o.skel != skel) {
        // For the bone tracer: where the left forearm's transforms are.
        let arm = viper::native_mesh::skeleton_bone_index(skel, viper::glb::bones::joaat_lower("skel_l_forearm"))
            .and_then(|i| view.bone_to_slot(i as usize));
        if let Some(s) = arm {
            viper::log!("driver: skeleton {skel:#x} forearm local {:#x} object {:#x}, game at {:#x} bone {:?}", view.local_address(s), view.object_address(s), viper_rt::hooks::game_base(), viper::native_mesh::skeleton_bone_index(skel, viper::glb::bones::joaat_lower("skel_l_forearm")));
        }
    }
    let old = t.take().filter(|o| o.skel == skel && o.names == names);
    let now = |b: usize| Some(view.read_local(view.bone_to_slot(b)?)?.rot);
    let off = old.as_ref().and_then(|o| {
        o.bones.iter().zip(&o.pose).filter_map(|(&b, p)| {
            let q = now(b)?;
            let d: f32 = (0..4).map(|i| q[i] * p[i]).sum();
            Some((1.0 - d * d).max(0.0).powf(0.5))
        }).reduce(f32::max)
    });
    let bones = match old {
        Some(o) => o.bones,
        None => names
            .iter()
            .map(|&h| viper::native_mesh::skeleton_bone_index(skel, h).filter(|&i| i >= 0).map(|i| i as usize))
            .collect::<Option<Vec<_>>>()?,
    };
    let pose = if blend >= 1.0 { pose } else { bones.iter().zip(pose).map(|(&b, p)| now(b).map_or(p, |q| mix(q, p, blend))).collect() };
    *t = Some(Target { skel, names: names.to_vec(), hips, root: None, bones, pose, own: Vec::new(), wrote: Vec::new() });
    DRIVER.fresh.store(1, Relaxed);
    DRIVER.skel.store(skel, Relaxed);
    off
}

/// Sets the pose of whoever sits beside the driver for the frame, `blend` of the way from the game's
/// own. Bones they haven't got are left out.
pub fn set_rider(skel: usize, names: &[u32], pose: Vec<Quat>, blend: f32) -> Option<()> {
    let mut t = RIDER.target.lock().ok()?;
    // SAFETY: the caller passes the live ped's skeleton.
    let mut view = unsafe { SkeletonBufferView::from_skeleton(skel) }?;
    if let Some(mut o) = t.take().filter(|o| o.skel == skel) {
        o.give_back(&mut view);
    }
    let (bones, pose) = names
        .iter()
        .zip(pose)
        .filter_map(|(&h, q)| {
            let b = viper::native_mesh::skeleton_bone_index(skel, h).filter(|&i| i >= 0)? as usize;
            let own = view.read_local(view.bone_to_slot(b)?)?.rot;
            Some((b, if blend >= 1.0 { q } else { mix(own, q, blend) }))
        })
        .unzip();
    *t = Some(Target { skel, bones, pose, ..Target::default() });
    RIDER.fresh.store(1, Relaxed);
    RIDER.skel.store(skel, Relaxed);
    Some(())
}

/// Leaves them to the game. `skel` as for [`clear`].
pub fn clear_rider(skel: usize) {
    RIDER.clear(skel);
}

/// Sets the horse's pose for the frame, `blend` of the way from the game's own. Returns where that
/// puts the bones `look`.
pub fn set_horse(skel: usize, names: &[u32], pose: crate::gaits::Pose, blend: f32, look: &[usize]) -> Option<Vec<([f32; 3], Quat)>> {
    let mut t = HORSE.target.lock().ok()?;
    // SAFETY: the caller passes the live horse's skeleton.
    let mut view = unsafe { SkeletonBufferView::from_skeleton(skel) }?;
    let old = t.take().filter(|o| o.skel == skel);
    let bones = match old {
        Some(mut o) => {
            o.give_back(&mut view);
            o.bones
        }
        None => names
            .iter()
            .map(|&h| viper::native_mesh::skeleton_bone_index(skel, h).filter(|&i| i >= 0).map(|i| i as usize))
            .collect::<Option<Vec<_>>>()?,
    };
    let now = |b: usize| view.read_local(view.bone_to_slot(b)?);
    let (mut root, mut turns) = (pose.root, pose.bones);
    if blend < 1.0 {
        let own = now(0)?;
        for (to, own) in root.0.iter_mut().zip(own.trans) {
            *to = own + (*to - own) * blend;
        }
        root.1 = mix(own.rot, root.1, blend);
        for (&b, q) in bones.iter().zip(&mut turns) {
            *q = now(b).map_or(*q, |own| mix(own.rot, *q, blend));
        }
    }
    let mut new = Target { skel, names: Vec::new(), hips: None, root: Some(root), bones, pose: turns, own: Vec::new(), wrote: Vec::new() };
    // A look at what it will be, and back: the game's logic works from its own pose.
    new.write(&mut view);
    let seen = look
        .iter()
        .map(|&b| view.read_object(view.bone_to_slot(b)?).map(|x| ([x.trans[0], x.trans[1], x.trans[2]], x.rot)))
        .collect();
    new.give_back(&mut view);
    *t = Some(new);
    HORSE.fresh.store(1, Relaxed);
    HORSE.skel.store(skel, Relaxed);
    seen
}

/// Leaves the horse to the game. `skel` as for [`clear`].
pub fn clear_horse(skel: usize) {
    HORSE.clear(skel);
}

/// Where the hands were at the last write.
pub fn hands() -> Option<[[f32; 3]; 2]> {
    *HANDS.lock().ok()?
}

/// Stops. `skel` is the player's skeleton if it is still there, to put its own pose back.
pub fn clear(skel: usize) {
    if let Ok(mut h) = HANDS.lock() {
        *h = None;
    }
    DRIVER.clear(skel);
}

/// The game's skinning (`0x4E3_33F0`): turns a skeleton's pose into the matrices of one mesh. Its
/// argument starts with the skeleton. By now the frame's animation, IK and physics are done, so a
/// pose written here is seen and nothing else.
const RVA: u32 = 0x04E3_33F0;
const PROLOGUE: [u8; 19] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0xF8, 0x00, 0x00, 0x00,
];
static TRAMP: AtomicUsize = AtomicUsize::new(0);
/// Its twin (`0x534_DBA0`), which skins a horse's body, before the other one runs for its mane and
/// tack. It gets the skeleton itself.
const BODY_RVA: u32 = 0x0534_DBA0;
const BODY_PROLOGUE: [u8; 19] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0xD8, 0x00, 0x00, 0x00,
];
static BODY_TRAMP: AtomicUsize = AtomicUsize::new(0);

fn pose(skel: usize, slot: &Slot, driver: bool) {
    if skel != 0 && slot.skel.load(Relaxed) == skel {
        apply(slot, skel, driver);
    }
}

unsafe extern "win64" fn skinning(job: usize) -> usize {
    // SAFETY: the job's first field is the skeleton, as the original reads it.
    let skel = unsafe { *(job as *const usize) };
    pose(skel, &DRIVER, true);
    pose(skel, &RIDER, true);
    pose(skel, &HORSE, false);
    // SAFETY: the trampoline runs the original.
    let orig: unsafe extern "win64" fn(usize) -> usize = unsafe { core::mem::transmute(TRAMP.load(Relaxed)) };
    unsafe { orig(job) }
}

static PED: AtomicUsize = AtomicUsize::new(0);
/// toml `record_motion`: note her motion, for tuning the physics outside the game.
pub static RECORD_MOTION: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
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
    let mut row = alloc::vec![(us / 1_000_000) as f32, (us % 1_000_000) as f32, p.x, p.y, p.z];
    for v in b {
        row.extend([v.x, v.y, v.z]);
    }
    for n in RECORD {
        let x = viper::native_mesh::skeleton_bone_index(skel, viper::glb::bones::joaat_lower(n)).filter(|&i| i >= 0).and_then(|i| view.read_object(view.bone_to_slot(i as usize)?));
        match x {
            Some(x) => { row.extend(&x.trans[..3]); row.extend(x.rot); }
            None => row.extend([f32::NAN; 7]),
        }
    }
    r.extend(&row);
    if (r.len() / row.len()) % 60 == 0 {
        if let Some(d) = crate::pengvin::data_dir() {
            if let Ok(mut f) = std::fs::File::create(std::path::Path::new(d).join("motion.f32")) {
                for v in r.iter() {
                    let _ = f.write_all(&v.to_le_bytes());
                }
            }
        }
    }
}

pub fn record_of(ped: usize) {
    PED.store(ped, Relaxed);
}

type Body = unsafe extern "win64" fn(usize, usize, usize, usize, usize, usize, usize, usize) -> usize;

unsafe extern "win64" fn body_skinning(skel: usize, b: usize, c: usize, d: usize, e: usize, f: usize, g: usize, h: usize) -> usize {
    // (Not hers: for her it runs before the frame's animation is done, which would undo the pose.)
    pose(skel, &HORSE, false);
    let ours = viper::skin_slots::watched(skel);
    if ours && RECORD_MOTION.load(Relaxed) {
        record(skel);
    }
    // SAFETY: the trampoline runs the original, with all it was given.
    let orig: Body = unsafe { core::mem::transmute(BODY_TRAMP.load(Relaxed)) };
    let done = unsafe { orig(skel, b, c, d, e, f, g, h) };
    if ours {
        // SAFETY: the game's own arguments (the count is 32 bits), and it has just filled the list.
        unsafe { viper::skin_slots::after(skel, b, c as u32 as usize, d) };
    }
    done
}

pub fn install() -> Result<(), alloc::string::String> {
    if BODY_TRAMP.load(Relaxed) == 0 {
        crate::pengvin::install_game_detour(BODY_RVA, &BODY_PROLOGUE, body_skinning as usize, &BODY_TRAMP)?;
    }
    if TRAMP.load(Relaxed) == 0 {
        crate::pengvin::install_game_detour(RVA, &PROLOGUE, skinning as usize, &TRAMP)?;
    }
    viper::skin_slots::HOOKED.store(true, Relaxed);
    Ok(())
}

pub fn uninstall() {
    viper::skin_slots::HOOKED.store(false, Relaxed);
    clear(0);
    clear_horse(0);
    clear_rider(0);
    for (rva, tramp) in [(RVA, &TRAMP), (BODY_RVA, &BODY_TRAMP)] {
        if tramp.load(Relaxed) != 0 && crate::pengvin::remove_game_detour(rva) {
            tramp.store(0, Relaxed);
        }
    }
}

/// Writes the pose, once a frame. Meshes are skinned on several threads: the others wait for it.
fn apply(slot: &Slot, skel: usize, driver: bool) {
    let Ok(mut t) = slot.target.lock() else { return };
    let fresh = slot.fresh.swap(0, Relaxed) != 0;
    if !fresh && driver {
        return;
    }
    let Some(t) = t.as_mut().filter(|t| t.skel == skel) else { return };
    // SAFETY: set this frame from the live player or horse.
    let Some(mut view) = (unsafe { SkeletonBufferView::from_skeleton(t.skel) }) else { return };
    if !fresh {
        // A horse is skinned in parts, and the game can move it on between two of them: then its head
        // is drawn in another pose than its body and the bridle.
        let off = t.moved(&view);
        if t.wrote.is_empty() || off < 0.002 {
            return;
        }
        static AGAIN: AtomicU32 = AtomicU32::new(0);
        let n = AGAIN.fetch_add(1, Relaxed);
        if n % 300 == 0 {
            viper::log!("driver: the game had moved the horse by {off:.3} m between two of its parts ({n} times before)");
        }
    }
    t.write(&mut view);
    // (Only the driver holds the reins.)
    if !core::ptr::eq(slot, &DRIVER) {
        return;
    }
    // Between the thumb and the first finger.
    let at = |name: &str| {
        let b = viper::native_mesh::skeleton_bone_index(skel, viper::glb::bones::joaat_lower(name)).filter(|&i| i >= 0)?;
        Some(view.read_object(view.bone_to_slot(b as usize)?)?.trans)
    };
    let grip = |thumb, finger| {
        let (a, b): ([f32; 4], [f32; 4]) = (at(thumb)?, at(finger)?);
        Some([0, 1, 2].map(|i| (a[i] + b[i]) * 0.5))
    };
    if let (Some(l), Some(r), Ok(mut h)) = (grip("skel_l_finger01", "skel_l_finger11"), grip("skel_r_finger01", "skel_r_finger11"), HANDS.lock()) {
        *h = Some([l, r]);
    }
    WRITES.fetch_add(1, Relaxed);
}
