//! Poses of our own on the game's skeletons: written just before the game skins a mesh (`skin_hook`),
//! so they are seen and nothing else, and taken off again at the next tick, because the game's logic
//! works from its own pose.
//!
//! One mod poses a skeleton at a time: while the wagon says it has the player (`wagon_api::DRIVEN`,
//! `MOUNTING`) or a seated passenger, nobody else does.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

use viper::facial::{quat_mul, quat_normalize, quat_rotate_vec3, SkeletonBufferView};

pub type Quat = [f32; 4];

/// RDR2's clips of someone sitting on the bench (tools/rdr2_driver_anim.py): local bone rotations.
pub struct Clips {
    /// Name hashes of the bones.
    pub bones: Vec<u32>,
    /// Per clip: frames (1/30 s) of one rotation per bone.
    clips: Vec<Vec<Quat>>,
}

/// The rotation that takes x, y and z to these three axes.
pub fn quat_of([x, y, z]: [[f32; 3]; 3]) -> Quat {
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

pub fn mix(a: Quat, b: Quat, t: f32) -> Quat {
    let dot: f32 = (0..4).map(|i| a[i] * b[i]).sum();
    let s = if dot < 0.0 { -t } else { t };
    quat_normalize(core::array::from_fn(|i| a[i] * (1.0 - t) + b[i] * s))
}

/// What to write.
#[derive(Default)]
pub struct Target {
    pub skel: usize,
    pub names: Vec<u32>,
    /// The person, and where in the world the hips go instead of where the game has them: place,
    /// rotation, and how much of it.
    pub hips: Option<(usize, [f32; 3], Quat, f32)>,
    /// The root's own transform.
    pub root: Option<([f32; 3], Quat)>,
    pub bones: Vec<usize>,
    pub pose: Vec<Quat>,
    /// The game's own transforms, put back at the next tick: its physics and logic work from them.
    own: Vec<(usize, viper::facial::TransformV, viper::facial::TransformV)>,
    /// Where the bones were put, by slot.
    pub wrote: Vec<(usize, [f32; 4])>,
}

impl Target {
    /// `bones` (indices in the skeleton) turned as in `pose`.
    pub fn new(skel: usize, bones: Vec<usize>, pose: Vec<Quat>) -> Self {
        Self { skel, bones, pose, ..Self::default() }
    }

    /// Puts the game's own pose back (it does not write every bone every frame).
    pub fn give_back(&mut self, view: &mut SkeletonBufferView) {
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
    pub fn write(&mut self, view: &mut SkeletonBufferView) {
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
    pub fn moved(&self, view: &SkeletonBufferView) -> f32 {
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
pub struct Slot {
    pub target: Mutex<Option<Target>>,
    /// The skeleton to write to, for a quick look from the hook (0: none).
    pub skel: AtomicUsize,
    pub fresh: AtomicU32,
}

impl Slot {
    pub const fn new() -> Self {
        Self { target: Mutex::new(None), skel: AtomicUsize::new(0), fresh: AtomicU32::new(0) }
    }

    /// Stops. `skel` is the skeleton if it is still there, to put its own pose back.
    pub fn clear(&self, skel: usize) {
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

    /// Sets the pose for the frame.
    pub fn set(&self, held: &mut Option<Target>, new: Target) {
        let skel = new.skel;
        *held = Some(new);
        self.fresh.store(1, Relaxed);
        self.skel.store(skel, Relaxed);
    }

    /// Writes the pose if `skel` is the one it is for (from the skinning hook, on any thread: meshes are
    /// skinned on several, and the others wait for it). `once`: only once a tick; otherwise again when
    /// the game has moved the skeleton on since. Returns the skeleton it wrote to.
    pub fn write(&self, skel: usize, once: bool) -> Option<SkeletonBufferView> {
        if skel == 0 || self.skel.load(Relaxed) != skel {
            return None;
        }
        let mut t = self.target.lock().ok()?;
        let fresh = self.fresh.swap(0, Relaxed) != 0;
        if !fresh && once {
            return None;
        }
        let t = t.as_mut().filter(|t| t.skel == skel)?;
        // SAFETY: set this frame from a live skeleton.
        let mut view = unsafe { SkeletonBufferView::from_skeleton(t.skel) }?;
        if !fresh {
            // A horse is skinned in parts, and the game can move it on between two of them: then its head
            // is drawn in another pose than its body and the bridle.
            let off = t.moved(&view);
            if t.wrote.is_empty() || off < 0.002 {
                return None;
            }
            static AGAIN: AtomicU32 = AtomicU32::new(0);
            let n = AGAIN.fetch_add(1, Relaxed);
            if n % 300 == 0 {
                viper::log!("pose: the game had moved a skeleton by {off:.3} m between two of its parts ({n} times before)");
            }
        }
        t.write(&mut view);
        Some(view)
    }
}
