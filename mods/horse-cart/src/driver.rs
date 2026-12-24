//! RDR2's cart driver, played on the player: sitting, leaning with the wagon, working the reins and
//! backing up; the same for a passenger. The clips (tools/rdr2_driver_anim.py) are local bone
//! rotations; GTA VI's people have the same bones with the same axes, so they are written as they are.
//! The seat still places the pelvis, and the game keeps the head and the fingers. The horse's gaits
//! (gaits.rs) are written the same way. All of it is written right before the game skins the meshes
//! (`holo_kit::skin_hook`).

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Mutex;

use holo_kit::pose::{mix, Quat, Slot, Target};
use holo_kit::skin_hook;
use viper::facial::{quat_normalize, SkeletonBufferView};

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
    let mut new = Target::new(skel, bones, pose);
    (new.names, new.hips) = (names.to_vec(), hips);
    DRIVER.set(&mut t, new);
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
    RIDER.set(&mut t, Target::new(skel, bones, pose));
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
    let mut new = Target::new(skel, bones, turns);
    new.root = Some(root);
    // A look at what it will be, and back: the game's logic works from its own pose.
    new.write(&mut view);
    let seen = look
        .iter()
        .map(|&b| view.read_object(view.bone_to_slot(b)?).map(|x| ([x.trans[0], x.trans[1], x.trans[2]], x.rot)))
        .collect();
    new.give_back(&mut view);
    HORSE.set(&mut t, new);
    seen
}

/// Leaves the horse to the game. `skel` as for [`clear`].
pub fn clear_horse(skel: usize) {
    HORSE.clear(skel);
}

/// Whether the driver is posed just now.
pub fn poses_driver() -> bool {
    DRIVER.skel.load(Relaxed) != 0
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

/// What this mod wants of the hooks, for `holo_kit::skin_hook::stage`.
pub const WANTS: skin_hook::Wants = skin_hook::Wants { parts: Some(parts), body: Some(body), matrices: false };

fn parts(skel: usize) {
    if let Some(view) = DRIVER.write(skel, true) {
        note_hands(skel, &view);
        WRITES.fetch_add(1, Relaxed);
    }
    RIDER.write(skel, true);
    HORSE.write(skel, false);
}

/// The horse's body goes through here before its mane and tack go through [`parts`]. (Not the driver's:
/// for her it runs before the frame's animation is done, which would undo the pose.)
fn body(skel: usize) {
    HORSE.write(skel, false);
}

/// From now on the poses are written. They need the hooks that were staged when the mod was loaded.
pub fn install() -> Result<(), &'static str> {
    if skin_hook::open() { Ok(()) } else { Err("PengVIn didn't give the hooks on the game's skinning") }
}

pub fn uninstall() {
    skin_hook::close();
    clear(0);
    clear_horse(0);
    clear_rider(0);
}

/// Only the driver holds the reins.
fn note_hands(skel: usize, view: &SkeletonBufferView) {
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
}
