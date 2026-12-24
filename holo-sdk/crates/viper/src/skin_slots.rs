//! Our own bone matrices for a private mesh.
//!
//! The game skins a character from one list of matrices (3 rows of 4: rest pose to object space), one
//! per skeleton bone that any of the outfit's parts names, filled in once a frame just before the
//! frame is drawn. A part's vertices reach that list through the part's palette, as the game loaded it:
//! re-pointing the palette later changes nothing. So each joint of ours gets a palette slot of its
//! part, and once the game has filled the list, the matrix behind that slot is replaced:
//! - a body joint's by its real bone's exact movement, without the original character's body-shape
//!   scaling and without helper bones that only follow it roughly;
//! - a physics joint's (`phys_...`: hair, tail, ears, cloth) by its chain's.
//! The graphics card does the rest, normals and shadows included; no vertex is rewritten.

use alloc::sync::Arc;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};

use viper_rt::sys::Mutex;

use crate::chains::{Capsule, ChainDef, Field, Frame, Kind, Mood, Rigid, Solver, Tails};
use crate::loco::{self, Loco, Pose};
use crate::facial::{quat_mul, quat_normalize, quat_rotate_vec3, SkeletonBufferView};

type V3 = [f32; 3];
/// Rows of a 3x4 matrix.
type M34 = [[f32; 4]; 3];

/// toml `skin_exact`: use this for private meshes.
pub static EXACT: AtomicBool = AtomicBool::new(true);
/// toml `physics`: move the chains (off: they stay as modelled).
pub static PHYSICS: AtomicBool = AtomicBool::new(true);
/// toml `tail_sway`: how far the tail wanders while she stands (degrees per joint, thousandths).
pub static TAIL_SWAY: AtomicU32 = AtomicU32::new(5000);
/// Sitting, driving (0 to 1, in thousandths), set by the mod.
pub static CALM: AtomicU32 = AtomicU32::new(0);
/// Astride a bike, and what the tail is to say (a place in [`MOODS`]), set by the mod every tick.
pub static RIDE: AtomicBool = AtomicBool::new(false);
/// What she sits in or on (the entity; 0: nothing).
pub static VEHICLE: AtomicUsize = AtomicUsize::new(0);
/// Its shape, once known (`holo_kit::shape`).
pub static SHAPE: Mutex<Option<Arc<Field>>> = Mutex::new(None);
pub static MOOD: AtomicU32 = AtomicU32::new(0);
pub const MOODS: [Mood; 6] = [Mood::Usual, Mood::Happy, Mood::Restless, Mood::Low, Mood::High, Mood::Limp];
/// Recorded tail movements (`chains::Tails`), taken by the next [`set_body`]. A file's bytes.
pub static TAIL: Mutex<Option<Vec<u8>>> = Mutex::new(None);

/// Clips for a way of moving of her own (`loco`), taken by the next [`set_body`]. A file's bytes.
pub static STYLE: Mutex<Option<Vec<u8>>> = Mutex::new(None);
/// How much of it to show, and with the arms (thousandths), set by the mod every tick.
pub static STYLE_WEIGHT: AtomicU32 = AtomicU32::new(0);
pub static STYLE_ARMS: AtomicU32 = AtomicU32::new(0);

/// A capsule on the body: bones at its ends, offsets from them in rest-pose object space, radius.
pub struct CapsuleDef {
    pub a: (usize, V3),
    pub b: (usize, V3),
    pub r: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Source {
    /// Moves with this skeleton bone.
    Bone(usize),
    /// `bone`, turned about its own length (towards `end`) by `quarters`/4 of the way `end` is
    /// twisted against it: a forearm's skin on its way to the wrist.
    Twist { bone: usize, end: usize, quarters: u8 },
    /// `bone` without `quarters`/4 of its own twist against `root`: an upper arm's skin near the
    /// shoulder. `end` is where the bone points.
    Untwist { bone: usize, root: usize, end: usize, quarters: u8 },
    /// Half way between `a` and `b` (its twist left out if `end` is given), about `b`'s joint: keeps
    /// a bent joint round where a plain blend would cave in.
    Half { a: usize, b: usize, end: Option<usize> },
    /// One of her finger joints, by its number in [`Body::joints`].
    Joint(usize),
    Chain { chain: usize, seg: usize, anchor: usize },
}

/// A finger joint of hers: it bends as the game's `bone` does, but about the middle of her own finger. The
/// knuckles are where the game's are, so what the game puts in a hand is held; from there on her fingers have
/// their own length.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Joint {
    pub bone: usize,
    /// The joint that carries this one (`None`: a knuckle).
    pub before: Option<usize>,
    /// In the rest pose, object space.
    pub at: V3,
}

/// Her finger joints among a model's: `SKEL_<side>_Finger<nn>`, named like the game's bones. Per joint of
/// the model its number in the list, if it is one. `bone(j)`: the game's bone of that name; `at(j)`: its
/// place in the rest pose; `flesh(j)`: the vertices that go with it.
pub fn fingers(names: &[String], parents: &[Option<u16>], bone: impl Fn(&str) -> Option<usize>, at: impl Fn(usize) -> V3, flesh: impl Fn(usize) -> Vec<V3>) -> (Vec<Joint>, Vec<Option<usize>>) {
    let mut out: Vec<Joint> = Vec::new();
    let mut of: Vec<Option<usize>> = alloc::vec![None; names.len()];
    // Those nearer the hand first, wherever they stand in the file.
    for _ in 0..4 {
        for (j, n) in names.iter().enumerate() {
            if of[j].is_some() || !(n.starts_with("SKEL_L_Finger") || n.starts_with("SKEL_R_Finger")) {
                continue;
            }
            let up = parents.get(j).copied().flatten().map(|p| p as usize);
            let finger = up.is_some_and(|p| names.get(p).is_some_and(|n| n.contains("_Finger")));
            let before = up.and_then(|p| of[p]);
            if finger && before.is_none() {
                continue;
            }
            if let Some(bone) = bone(n) {
                out.push(Joint { bone, before, at: at(j) });
                of[j] = Some(out.len() - 1);
            }
        }
    }
    // A model's joints may lie anywhere in its fingers (the thumb's near one side): each finger's to its middle.
    let joints = out.clone();
    for knuckle in (0..joints.len()).filter(|&k| joints[k].before.is_none()) {
        let mut chain = alloc::vec![knuckle];
        while let Some(k) = joints.iter().position(|x| x.before == chain.last().copied()) {
            chain.push(k);
        }
        // (Not by the first one's flesh: that is half the palm's.)
        let offs: Vec<V3> = (1..chain.len()).filter_map(|c| {
            let (a, up) = (joints[chain[c]].at, joints[chain[c - 1]].at);
            let next = chain.get(c + 1).map_or_else(|| core::array::from_fn(|i| 2.0 * a[i] - up[i]), |&n| joints[n].at);
            let j = of.iter().position(|o| *o == Some(chain[c]))?;
            off_middle(a, next, &flesh(j))
        }).collect();
        if offs.is_empty() {
            continue;
        }
        let off: V3 = core::array::from_fn(|i| offs.iter().map(|o| o[i]).sum::<f32>() / offs.len() as f32);
        for &k in &chain {
            out[k].at = core::array::from_fn(|i| joints[k].at[i] + off[i]);
        }
    }
    (out, of)
}

/// From the line between two joints to the middle of what is round it.
fn off_middle(a: V3, b: V3, points: &[V3]) -> Option<V3> {
    let dot = |p: V3, q: V3| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
    let unit = |v: V3| {
        let l = dot(v, v).sqrt();
        (l > 1e-6).then(|| v.map(|x| x / l))
    };
    let d: V3 = core::array::from_fn(|i| b[i] - a[i]);
    let (u, long) = (unit(d)?, dot(d, d).sqrt());
    let across: Vec<V3> = points.iter().filter_map(|p| {
        let r: V3 = core::array::from_fn(|i| p[i] - a[i]);
        let t = dot(r, u);
        (0.1 * long..0.9 * long).contains(&t).then(|| core::array::from_fn(|i| r[i] - u[i] * t))
    }).collect();
    if across.len() < 6 {
        return None;
    }
    let mean: V3 = core::array::from_fn(|i| across.iter().map(|r| r[i]).sum::<f32>() / across.len() as f32);
    // Half way between the outermost points, along the way it is off and at right angles to that.
    let e1 = unit(mean)?;
    let e2 = [u[1] * e1[2] - u[2] * e1[1], u[2] * e1[0] - u[0] * e1[2], u[0] * e1[1] - u[1] * e1[0]];
    let mid = |e: V3| {
        let (lo, hi) = across.iter().map(|r| dot(*r, e)).fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)));
        (lo + hi) * 0.5
    };
    let (m1, m2) = (mid(e1), mid(e2));
    // (No finger is that far off its bone: another model's joints of the same name, then.)
    (m1.abs().max(m2.abs()) < 0.02).then(|| core::array::from_fn(|i| e1[i] * m1 + e2[i] * m2))
}

pub struct Part {
    pub idx: usize,
    /// The skeleton bone whose matrix is taken over, and what goes there.
    pub slots: Vec<(u16, Source)>,
    /// Where each was last found in the game's list.
    pub places: Vec<u32>,
}

pub struct Body {
    skel: usize,
    ped: usize,
    /// Rest-pose place and rotation of every skeleton bone.
    bind: Vec<Option<(V3, [f32; 4])>>,
    parts: Vec<Part>,
    joints: Vec<Joint>,
    solver: Option<Solver>,
    /// The bones the solver's frame wants: `anchors[i]` is this bone.
    anchors: Vec<usize>,
    /// Per chain, its first anchor.
    capsules: Vec<CapsuleDef>,
    thighs: Option<[(usize, usize); 2]>,
    at: Option<([f64; 3], [f32; 2])>,
    time: u64,
    /// The wall clock's step before this one: that is what the game moved her by in this frame.
    last: f32,
    style: Option<Style>,
    frames: u32,
    missing: u32,
}

/// Her own way of moving, over the game's.
struct Style {
    loco: Loco,
    /// The skeleton bone of each of `loco::BONES`.
    bones: Vec<Option<usize>>,
    /// Per skeleton bone, which of `loco::BONES` it goes with.
    follows: Vec<Option<u8>>,
    /// This frame's movement of each, in object space, from the game's pose to hers.
    shift: Vec<Option<Rigid>>,
    /// Seconds left in which the game's pose is hers to keep: it has her do something with her hands or
    /// lean on something.
    busy: f32,
}

impl Style {
    /// Whether the game's pose is more than standing about: a hand raised or reaching out, or leaning
    /// forward. (Standing, her hands hang 14 cm below the hips and she leans back a little; at a railing
    /// it is 13 cm above, 48 forward, and 12 degrees.)
    fn occupied(pose: &[Option<Pose>]) -> bool {
        let at = |n: &str| loco::BONES.iter().position(|b| *b == n).and_then(|i| pose.get(i).copied().flatten()).map(|p| p.t);
        let (Some(hips), Some(neck)) = (at("SKEL_Pelvis"), at("SKEL_Neck0")) else { return false };
        let leans = (neck[1] - hips[1]) > 0.16 * (neck[2] - hips[2]);
        leans || ["SKEL_L_Hand", "SKEL_R_Hand"].iter().filter_map(|h| at(h)).any(|h| h[2] - hips[2] > 0.06 || h[1] - hips[1] > 0.30)
    }

    fn new(data: &[u8], skel: usize, bind: &[Option<(V3, [f32; 4])>]) -> Option<Self> {
        let bones: Vec<Option<usize>> = loco::BONES.iter()
            .map(|n| crate::native_mesh::skeleton_bone_index(skel, crate::glb::bones::joaat_lower(n)).filter(|&i| i >= 0).map(|i| i as usize))
            .collect();
        let rest: Vec<Option<Pose>> = bones.iter().map(|b| bind.get((*b)?).copied().flatten().map(|(t, q)| Pose { q, t })).collect();
        let loco = Loco::new(data, &rest)?;
        let parents = crate::bone_rig::skeleton_parents(skel);
        let follows = (0..bind.len()).map(|b| {
            let mut at = Some(b);
            for _ in 0..64 {
                if let Some(i) = bones.iter().position(|x| x.is_some() && *x == at) {
                    return Some(i as u8);
                }
                at = parents.get(at?).copied().flatten();
            }
            None
        }).collect();
        Some(Self { loco, shift: alloc::vec![None; bones.len()], bones, follows, busy: 0.0 })
    }
}

static BODIES: Mutex<Vec<Body>> = Mutex::new(Vec::new());
/// The skeletons in `BODIES`, for a quick look from the hook.
static SKELS: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];

fn publish(b: &[Body]) {
    for (i, s) in SKELS.iter().enumerate() {
        s.store(b.get(i).map_or(0, |b| b.skel), Relaxed);
    }
}

pub fn watched(skel: usize) -> bool {
    skel != 0 && SKELS.iter().any(|s| s.load(Relaxed) == skel)
}

/// Whether the hook that calls [`after`] is in place (without it nothing here can work).
pub static HOOKED: AtomicBool = AtomicBool::new(false);

/// What a `phys_<kind>_<name>_<k>` joint name says: kind, chain name, place in the chain (`None`: end).
pub fn phys_joint(name: &str) -> Option<(Kind, &str, Option<usize>)> {
    let rest = name.strip_prefix("phys_")?;
    let (kind, rest) = rest.split_once('_')?;
    let (chain, k) = rest.rsplit_once('_')?;
    let kind = match kind {
        "hair" => Kind::Hair,
        "tail" => Kind::Tail,
        "ear" => Kind::Ear,
        "cloth" => Kind::Cloth,
        "pouch" => Kind::Pouch,
        _ => return None,
    };
    Some((kind, chain, if k == "end" { None } else { Some(k.parse().ok()?) }))
}

/// The chains of a model: per chain its joints (root first) and the definition for the solver.
pub struct Chains {
    pub defs: Vec<ChainDef>,
    /// Per glb joint: (chain, segment).
    pub of_joint: Vec<Option<(usize, usize)>>,
    pub anchors: Vec<usize>,
}

/// Reads the chains from the joints. `at(j)`: the joint's place in the rest pose; `bone(j)`: the
/// skeleton bone of a body joint.
pub fn chains(names: &[String], parents: &[Option<u16>], at: impl Fn(usize) -> V3, bone: impl Fn(usize) -> Option<usize>, chest: Option<usize>) -> Chains {
    let mut order: Vec<(String, Kind, Vec<(usize, usize)>, Option<usize>)> = Vec::new();
    for (j, n) in names.iter().enumerate() {
        let Some((kind, chain, k)) = phys_joint(n) else { continue };
        let i = order.iter().position(|o| o.0 == chain && o.1 == kind).unwrap_or_else(|| {
            order.push((String::from(chain), kind, Vec::new(), None));
            order.len() - 1
        });
        match k {
            Some(k) => order[i].2.push((k, j)),
            None => order[i].3 = Some(j),
        }
    }
    let mut out = Chains { defs: Vec::new(), of_joint: alloc::vec![None; names.len()], anchors: Vec::new() };
    let mut names_of: Vec<(Kind, String)> = Vec::new();
    for (name, kind, mut js, end) in order {
        js.sort_unstable();
        let good = !js.is_empty() && js.iter().enumerate().all(|(i, e)| e.0 == i);
        let root = js.first().and_then(|r| parents.get(r.1).copied().flatten()).and_then(|p| bone(p as usize));
        let (Some(end), Some(root), true) = (end, root, good) else {
            crate::log!("chains: '{name}' is not complete, it stays stiff");
            continue;
        };
        let mut place = |b: usize| out.anchors.iter().position(|&x| x == b).unwrap_or_else(|| {
            out.anchors.push(b);
            out.anchors.len() - 1
        });
        let anchor = place(root);
        let second = chest.filter(|&c| kind == Kind::Hair && c != root).map(&mut place);
        let mut points: Vec<V3> = js.iter().map(|e| at(e.1)).collect();
        points.push(at(end));
        for (k, j) in &js {
            out.of_joint[*j] = Some((out.defs.len(), *k));
        }
        let n = points.len();
        let radius = match kind {
            // The tail's lock bundle, root to tip.
            Kind::Tail => {
                let r = [0.040, 0.051, 0.085, 0.092, 0.095, 0.088, 0.068, 0.041, 0.028];
                (0..n).map(|i| {
                    let f = i as f32 / (n - 1) as f32 * 8.0;
                    let k = (f as usize).min(7);
                    r[k] + (r[k + 1] - r[k]) * (f - k as f32)
                }).collect()
            }
            Kind::Hair => alloc::vec![0.021; n],
            Kind::Cloth => alloc::vec![0.012; n],
            Kind::Ear | Kind::Pouch => alloc::vec![0.005; n],
        };
        out.defs.push(ChainDef { kind, anchor, second, points, radius, side: [None; 2] });
        names_of.push((kind, name));
    }
    // Locks that hang side by side hold each other loosely: each to its nearest on either side, going
    // round the head, as long as they stay together all the way down.
    let mut ring: Vec<(f32, usize)> = (0..out.defs.len()).filter(|&i| names_of[i].0 == Kind::Hair && out.defs[i].points.len() > 2)
        .map(|i| (out.defs[i].points[0], i)).map(|(p, i)| (p[0].atan2(p[1]), i)).collect();
    ring.sort_by(|a, b| a.0.total_cmp(&b.0));
    for w in ring.windows(2) {
        let (a, b) = (w[0].1, w[1].1);
        let k = out.defs[a].points.len().min(out.defs[b].points.len()) - 1;
        let off = |k: usize| {
            let (p, q) = (out.defs[a].points[k], out.defs[b].points[k]);
            (0..3).map(|i| (p[i] - q[i]) * (p[i] - q[i])).sum::<f32>().sqrt()
        };
        if off(0) < 0.09 && off(k) < 0.09 {
            out.defs[a].side[1] = Some(b);
            out.defs[b].side[0] = Some(a);
        }
    }
    // Cloth columns are numbered round the body (`skirt0`, `skirt1`, ...): neighbours hold each other.
    let number = |s: &str| -> Option<(usize, String)> {
        let at = s.rfind(|c: char| !c.is_ascii_digit()).map_or(0, |i| i + 1);
        Some((s[at..].parse().ok()?, String::from(&s[..at])))
    };
    for i in 0..names_of.len() {
        if names_of[i].0 != Kind::Cloth {
            continue;
        }
        let Some((k, base)) = number(&names_of[i].1) else { continue };
        let count = names_of.iter().filter(|o| o.0 == Kind::Cloth && number(&o.1).is_some_and(|x| x.1 == base)).count();
        if count < 3 {
            continue;
        }
        let find = |w: usize| names_of.iter().position(|o| o.0 == Kind::Cloth && number(&o.1).is_some_and(|x| x.0 == w && x.1 == base));
        out.defs[i].side = [find((k + count - 1) % count), find((k + 1) % count)];
    }
    out
}

/// Takes over a character's matrices. `ped`: its entity.
pub fn set_body(skel: usize, ped: usize, parts: Vec<Part>, joints: Vec<Joint>, chains: Option<Chains>, capsules: Vec<CapsuleDef>, thighs: Option<[(usize, usize); 2]>) {
    let (p, r) = (crate::bone_rig::bind_object_positions(skel), crate::bone_rig::bind_object_rotations(skel));
    let bind: Vec<Option<(V3, [f32; 4])>> = p.into_iter().zip(r).map(|(p, r)| Some((p?, r?))).collect();
    let style = STYLE.lock().take().and_then(|d| {
        let s = Style::new(&d, skel, &bind);
        crate::log!("skin slots: her own way of moving: {}", if s.is_some() { "on" } else { "the file does not fit" });
        s
    });
    let (solver, anchors) = match chains {
        Some(c) if !c.defs.is_empty() => {
            let mut s = Solver::new(c.defs);
            s.params(Kind::Tail).idle = TAIL_SWAY.load(Relaxed) as f32 * 1e-3;
            if let Some(d) = TAIL.lock().take() {
                let t = Tails::read(&d);
                crate::log!("skin slots: her tail's own movements: {}", if t.is_some() { "on" } else { "the file does not fit" });
                s.tails(t);
            }
            (Some(s), c.anchors)
        }
        _ => (None, Vec::new()),
    };
    let mut b = BODIES.lock();
    b.retain(|x| x.skel != skel && x.ped != ped);
    if b.len() >= SKELS.len() {
        b.remove(0);
    }
    b.push(Body { skel, ped, bind, parts, joints, solver, anchors, capsules, thighs, at: None, time: 0, last: 0.0, style, frames: 0, missing: 0 });
    publish(&b);
}

/// What takes a place in her object space to the axes of what she sits on.
fn seat_from(vehicle: usize, at: [f64; 3], her: [viper_rt::math::Vec3; 3]) -> Option<Rigid> {
    if vehicle == 0 || !crate::native_vehicle::is_readable(vehicle, 0x400) {
        return None;
    }
    // SAFETY: the vehicle she sat in at the last frame; its memory was just found to be readable.
    let (p, axes) = unsafe { (viper_rt::engine::position_fine(vehicle), viper_rt::engine::basis(vehicle)) };
    let d: V3 = core::array::from_fn(|i| (p[i] - at[i]) as f32);
    let hers = |v: V3| her.map(|a| a.x * v[0] + a.y * v[1] + a.z * v[2]);
    let (from, m) = (hers(d), axes.map(|a| hers([a.x, a.y, a.z])));
    let near = from.iter().map(|x| x * x).sum::<f32>() < 9.0;
    let q = turn_of(m)?;
    let t = quat_rotate_vec3(q, from).map(|x| -x);
    near.then_some(Rigid { q, t })
}

/// The turn that takes the vectors `m` to x, y and z.
fn turn_of(m: [V3; 3]) -> Option<[f32; 4]> {
    if m.iter().any(|r| !((r.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 0.05)) {
        return None;
    }
    let (a, b, c) = (m[0][0], m[1][1], m[2][2]);
    let q = if a + b + c > 0.0 {
        [m[2][1] - m[1][2], m[0][2] - m[2][0], m[1][0] - m[0][1], 1.0 + a + b + c]
    } else if a > b && a > c {
        [1.0 + a - b - c, m[0][1] + m[1][0], m[0][2] + m[2][0], m[2][1] - m[1][2]]
    } else if b > c {
        [m[0][1] + m[1][0], 1.0 + b - a - c, m[1][2] + m[2][1], m[0][2] - m[2][0]]
    } else {
        [m[0][2] + m[2][0], m[1][2] + m[2][1], 1.0 + c - a - b, m[1][0] - m[0][1]]
    };
    Some(quat_normalize(q))
}

/// The matrices go back to the game.
pub fn clear_body(skel: usize) {
    let mut b = BODIES.lock();
    b.retain(|x| x.skel != skel);
    publish(&b);
}

/// The same character on another skeleton (a new outfit): bones keep their numbers.
pub fn move_body(from: usize, to: usize, ped: usize) {
    if from == to || to == 0 {
        return;
    }
    let mut b = BODIES.lock();
    if let Some(x) = b.iter_mut().find(|x| x.skel == from) {
        x.skel = to;
        x.ped = ped;
        x.at = None;
        if let Some(s) = &mut x.solver {
            s.reset();
        }
        if let Some(s) = &mut x.style {
            s.loco.reset();
        }
    }
    publish(&b);
}

fn conj(q: [f32; 4]) -> [f32; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

/// `a` after `b`.
fn after_rigid(a: &Rigid, b: &Rigid) -> Rigid {
    let t = quat_rotate_vec3(a.q, b.t);
    Rigid { q: quat_normalize(quat_mul(a.q, b.q)), t: core::array::from_fn(|i| t[i] + a.t[i]) }
}

fn apply(m: &Rigid, p: V3) -> V3 {
    let r = quat_rotate_vec3(m.q, p);
    core::array::from_fn(|i| r[i] + m.t[i])
}

/// Turned by `q`, with the rest-pose point `p` at `at`.
fn about(q: [f32; 4], p: V3, at: V3) -> Rigid {
    let q = quat_normalize(q);
    let r = quat_rotate_vec3(q, p);
    Rigid { q, t: core::array::from_fn(|i| at[i] - r[i]) }
}

fn matrix(m: &Rigid) -> M34 {
    let [x, y, z, w] = m.q;
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w), m.t[0]],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w), m.t[1]],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y), m.t[2]],
    ]
}

impl Body {
    /// How a skeleton bone has moved from the rest pose, in object space, as she is drawn.
    fn moved(&self, view: &SkeletonBufferView, bone: usize) -> Option<Rigid> {
        let m = self.game_moved(view, bone)?;
        let shift = self.style.as_ref().and_then(|s| s.shift.get((*s.follows.get(bone)?)? as usize).copied().flatten());
        Some(shift.map_or(m, |s| after_rigid(&s, &m)))
    }

    fn game_moved(&self, view: &SkeletonBufferView, bone: usize) -> Option<Rigid> {
        let (p, r) = self.bind.get(bone).copied().flatten()?;
        let o = view.read_object(view.bone_to_slot(bone)?)?;
        let q = quat_normalize(quat_mul(o.rot, conj(r)));
        let back = quat_rotate_vec3(q, p);
        let m = Rigid { q, t: core::array::from_fn(|i| o.trans[i] - back[i]) };
        m.q.iter().chain(&m.t).all(|v| v.is_finite()).then_some(m)
    }

    fn matrix_of(&self, view: &SkeletonBufferView, source: Source) -> Option<Rigid> {
        let place = |b: usize| self.bind.get(b).copied().flatten().map(|x| x.0);
        // `m` (of `bone`), turned by `share` of the twist between `from` and `to` about its length.
        let twisted = |m: Rigid, bone: usize, end: usize, from: &Rigid, to: &Rigid, share: f32| -> Option<Rigid> {
            let (p, e) = (place(bone)?, place(end)?);
            let d: V3 = core::array::from_fn(|i| e[i] - p[i]);
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if l < 1e-4 {
                return Some(m);
            }
            let axis = d.map(|v| v / l);
            let rel = quat_mul(conj(from.q), to.q);
            let mut turn = 2.0 * (rel[0] * axis[0] + rel[1] * axis[1] + rel[2] * axis[2]).atan2(rel[3]);
            if turn > core::f32::consts::PI {
                turn -= core::f32::consts::TAU;
            } else if turn < -core::f32::consts::PI {
                turn += core::f32::consts::TAU;
            }
            let (s, c) = (turn * share * 0.5).sin_cos();
            Some(about(quat_mul(m.q, [axis[0] * s, axis[1] * s, axis[2] * s, c]), p, apply(&m, p)))
        };
        match source {
            Source::Bone(b) => self.moved(view, b),
            Source::Twist { bone, end, quarters } => {
                let (m, e) = (self.moved(view, bone)?, self.moved(view, end)?);
                twisted(m, bone, end, &m, &e, quarters as f32 * 0.25)
            }
            Source::Untwist { bone, root, end, quarters } => {
                let (m, r) = (self.moved(view, bone)?, self.moved(view, root)?);
                twisted(m, bone, end, &r, &m, quarters as f32 * -0.25)
            }
            Source::Half { a, b, end } => {
                let (ma, mut mb) = (self.moved(view, a)?, self.moved(view, b)?);
                let p = place(b)?;
                let at = apply(&mb, p);
                if let Some(e) = end {
                    mb = twisted(mb, b, e, &ma, &mb, -1.0)?;
                }
                let s = if (0..4).map(|i| ma.q[i] * mb.q[i]).sum::<f32>() < 0.0 { -1.0 } else { 1.0 };
                Some(about(core::array::from_fn(|i| ma.q[i] + s * mb.q[i]), p, at))
            }
            Source::Joint(i) => {
                let j = self.joints.get(i)?;
                let m = self.moved(view, j.bone)?;
                // (`fingers` lists every joint after the one that carries it.)
                let at = match j.before {
                    Some(k) if k < i => apply(&self.matrix_of(view, Source::Joint(k))?, j.at),
                    _ => apply(&m, place(j.bone)?),
                };
                Some(about(m.q, j.at, at))
            }
            Source::Chain { chain, seg, anchor } => {
                let a = self.moved(view, anchor)?;
                Some(match &self.solver {
                    Some(s) if PHYSICS.load(Relaxed) => after_rigid(&s.delta(chain, seg), &a),
                    _ => a,
                })
            }
        }
    }

    fn simulate(&mut self, view: &SkeletonBufferView) {
        let now = viper_rt::sys::now_us() as u64;
        // (The same frame's list again.)
        if now.saturating_sub(self.time) < 1000 {
            return;
        }
        // The game moves everything by the length of the frame before, and by no more than 67 ms.
        let took = now.saturating_sub(core::mem::replace(&mut self.time, now)) as f32 * 1e-6;
        let dt = core::mem::replace(&mut self.last, took).min(0.067);
        // SAFETY: the character is live: its skeleton is being skinned.
        let (cell, [right, fwd, up]) = unsafe { (viper_rt::engine::position_fine(self.ped), viper_rt::engine::basis(self.ped)) };
        let (at, turn) = (cell, [fwd.x, fwd.y]);
        let (mut step, mut yaw) = ([0.0f32; 3], 0.0f32);
        if let Some((was, dir)) = self.at.replace((at, turn)) {
            step = core::array::from_fn(|i| (at[i] - was[i]) as f32);
            yaw = (dir[0] * turn[1] - dir[1] * turn[0]).atan2(dir[0] * turn[0] + dir[1] * turn[1]);
        }
        let dot = |v: viper_rt::math::Vec3| v.x * step[0] + v.y * step[1] + v.z * step[2];
        let step = [dot(right), dot(fwd), dot(up)];
        if let Some(mut s) = self.style.take() {
            let was: Vec<Option<Pose>> = s.bones.iter().map(|b| {
                let o = view.read_object(view.bone_to_slot((*b)?)?)?;
                Some(Pose { q: o.rot, t: [o.trans[0], o.trans[1], o.trans[2]] })
            }).collect();
            let mut pose = was.clone();
            let per = if dt > 1e-4 { 1.0 / dt } else { 0.0 };
            let slow = (step[0] * step[0] + step[1] * step[1]).sqrt() * per < 0.35;
            s.busy = if slow && Style::occupied(&was) { 0.7 } else if slow { (s.busy - dt).max(0.0) } else { 0.0 };
            s.loco.step(&loco::Input {
                dt,
                velocity: step.map(|v| (v * per).clamp(-60.0, 60.0)),
                turn: (yaw * per).clamp(-20.0, 20.0),
                weight: if s.busy > 0.0 { 0.0 } else { STYLE_WEIGHT.load(Relaxed) as f32 * 1e-3 },
                arms: STYLE_ARMS.load(Relaxed) as f32 * 1e-3,
                ground: 0.0,
            }, &mut pose);
            for ((to, a), b) in s.shift.iter_mut().zip(&was).zip(&pose) {
                *to = a.zip(*b).map(|(a, b)| about(quat_mul(b.q, conj(a.q)), a.t, b.t)).filter(|m| m.q.iter().chain(&m.t).all(|v| v.is_finite()));
            }
            self.style = Some(s);
        }
        // (The solver knows a bone that could not be read by this.)
        let none = Rigid { q: [f32::NAN; 4], t: [0.0; 3] };
        let anchors: Vec<Rigid> = self.anchors.iter().map(|&b| self.moved(view, b).unwrap_or(none)).collect();
        let end = |e: &(usize, V3)| {
            let (p, _) = self.bind.get(e.0).copied().flatten()?;
            Some(apply(&self.moved(view, e.0)?, core::array::from_fn(|i| p[i] + e.1[i])))
        };
        let capsules: Vec<Capsule> = self.capsules.iter().map(|c| match (end(&c.a), end(&c.b)) {
            (Some(a), Some(b)) => Capsule { a, b, r: c.r },
            // Out of the way: their order must not change.
            _ => Capsule { a: [0.0, 0.0, -100.0], b: [0.0, 0.0, -100.0], r: 0.0 },
        }).collect();
        let thighs = self.thighs.and_then(|t| {
            let leg = |i: usize| Some((end(&(t[i].0, [0.0; 3]))?, end(&(t[i].1, [0.0; 3]))?));
            Some([leg(0)?, leg(1)?])
        });
        if let Some(s) = &mut self.solver {
            // Which way is down for her (on a bike her own axes lean with it), and where its shape is.
            let down = [-right.z, -fwd.z, -up.z];
            let shape = SHAPE.lock().clone();
            let to_seat = seat_from(VEHICLE.load(Relaxed), at, [right, fwd, up]);
            let seat = shape.as_deref().zip(to_seat);
            s.step(&Frame { dt, moved: step, yaw, anchors: &anchors, capsules: &capsules, thighs, calm: CALM.load(Relaxed) as f32 * 1e-3,
                ride: RIDE.load(Relaxed) as u32 as f32, mood: MOODS[(MOOD.load(Relaxed) as usize).min(MOODS.len() - 1)],
                down, seat,
            });
        }
    }
}

/// After the game has filled a list of matrices (`count` of them at `dst`, for the skeleton bones at
/// `bones`), before it is drawn from.
///
/// # Safety
/// The arguments of the game's own function, which has just returned.
pub unsafe fn after(skel: usize, dst: usize, count: usize, bones: usize) {
    if bones == 0 || dst == 0 || !(16..=1024).contains(&count) {
        return;
    }
    // SAFETY: the game has just read `count` entries here and written as many matrices.
    let list = unsafe { core::slice::from_raw_parts(bones as *const u16, count) };
    let mut all = BODIES.lock();
    let Some(b) = all.iter_mut().find(|b| b.skel == skel) else { return };
    // SAFETY: `from_skeleton` checks the structures it reads.
    let Some(view) = (unsafe { SkeletonBufferView::from_skeleton(skel) }) else { return };
    let physics = PHYSICS.load(Relaxed);
    if (physics && b.solver.is_some()) || b.style.is_some() {
        b.simulate(&view);
    }
    let mut missing = 0;
    let mut parts = core::mem::take(&mut b.parts);
    for part in &mut parts {
        for ((bone, source), place) in part.slots.iter().zip(&mut part.places) {
            if list.get(*place as usize) != Some(bone) {
                let Some(i) = list.iter().position(|x| x == bone) else {
                    missing += 1;
                    continue;
                };
                *place = i as u32;
            }
            if let Some(m) = b.matrix_of(&view, *source).filter(|m| m.q.iter().chain(&m.t).all(|v| v.is_finite())) {
                // SAFETY: as above.
                unsafe { *((dst + *place as usize * 0x30) as *mut M34) = matrix(&m) };
            }
        }
    }
    b.parts = parts;
    b.frames += 1;
    if b.frames == 1 || (missing != b.missing && b.frames % 60 == 0) {
        b.missing = missing;
        let n: usize = b.parts.iter().map(|p| p.slots.len()).sum();
        crate::log!("skin slots: {n} matrices written into the game's {count}, {missing} without a place");
    }
}

/// The bones that joints of ours stand for.
pub struct Limbs {
    /// Per side: clavicle, upper arm, forearm, hand.
    pub arms: [Option<[usize; 4]>; 2],
    /// Per side: thigh, calf.
    pub legs: [Option<[usize; 2]>; 2],
    pub hips: Option<usize>,
}

/// One vertex' joints (as sources) and weights, spread over the in-between bones. `p`: its place in
/// the rest pose; `at(bone)`: a bone's.
pub fn spread(from: &[(Source, f32)], limbs: &Limbs, p: V3, at: &dyn Fn(usize) -> Option<V3>) -> Vec<(Source, f32)> {
    let mut w: Vec<(Source, f32)> = from.to_vec();
    // Moves weight from both sides of joint `b` to the half-way bone.
    let half = |w: &mut Vec<(Source, f32)>, others: &dyn Fn(usize) -> bool, b: usize, to: Source| {
        let is = |s: &Source| matches!(s, Source::Bone(x) if others(*x));
        let wa: f32 = w.iter().filter(|e| is(&e.0)).map(|e| e.1).sum();
        let wb: f32 = w.iter().filter(|e| e.0 == Source::Bone(b)).map(|e| e.1).sum();
        if wa <= 0.0 || wb <= 0.0 {
            return;
        }
        let both = wa.min(wb);
        for e in w.iter_mut() {
            if is(&e.0) {
                e.1 *= (wa - both) / wa;
            } else if e.0 == Source::Bone(b) {
                e.1 *= (wb - both) / wb;
            }
        }
        w.push((to, 2.0 * both));
    };
    let along = |a: usize, b: usize| -> f32 {
        let (Some(a), Some(b)) = (at(a), at(b)) else { return 0.0 };
        let d: V3 = core::array::from_fn(|i| b[i] - a[i]);
        let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).max(1e-6);
        ((0..3).map(|i| (p[i] - a[i]) * d[i]).sum::<f32>() / l).clamp(0.0, 1.0)
    };
    // A bone's weight on the steps of its twist: `t` from 0 to 1, in halves.
    let steps = |w: &mut Vec<(Source, f32)>, bone: usize, t: f32, step: &dyn Fn(u8) -> Source| {
        let Some(i) = w.iter().position(|e| e.0 == Source::Bone(bone) && e.1 > 0.0) else { return };
        let all = w.swap_remove(i).1;
        let k = ((t * 2.0) as u8).min(1);
        let f = t * 2.0 - k as f32;
        w.push((step(k * 2), all * (1.0 - f)));
        w.push((step(k * 2 + 2), all * f));
    };
    for arm in limbs.arms.iter().flatten() {
        let [clavicle, upper, fore, hand] = *arm;
        let limb: Vec<usize> = limbs.arms.iter().flatten().flat_map(|a| a[1..].to_vec()).chain(limbs.legs.iter().flatten().flatten().copied()).collect();
        half(&mut w, &|b| !limb.contains(&b), upper, Source::Half { a: clavicle, b: upper, end: Some(fore) });
        half(&mut w, &|b| b == upper, fore, Source::Half { a: upper, b: fore, end: None });
        steps(&mut w, fore, along(fore, hand), &|q| if q == 0 { Source::Bone(fore) } else { Source::Twist { bone: fore, end: hand, quarters: q } });
        steps(&mut w, upper, 1.0 - along(upper, fore), &|q| if q == 0 { Source::Bone(upper) } else { Source::Untwist { bone: upper, root: clavicle, end: fore, quarters: q } });
    }
    for leg in limbs.legs.iter().flatten() {
        let [thigh, calf] = *leg;
        if let Some(h) = limbs.hips {
            let limb: Vec<usize> = limbs.arms.iter().flatten().flatten().copied().chain(limbs.legs.iter().flatten().flatten().copied()).collect();
            half(&mut w, &|b| !limb.contains(&b), thigh, Source::Half { a: h, b: thigh, end: None });
        }
        half(&mut w, &|b| b == thigh, calf, Source::Half { a: thigh, b: calf, end: None });
    }
    w.retain(|e| e.1 > 0.004);
    w.sort_by(|a, b| b.1.total_cmp(&a.1));
    w.truncate(4);
    let sum: f32 = w.iter().map(|e| e.1).sum();
    if sum > 0.0 {
        for e in &mut w {
            e.1 /= sum;
        }
    }
    w
}

/// Gives every part's sources a slot of its own palette (`bones`: a skeleton bone per slot). One bone's
/// matrix serves all parts, so no two sources share a bone. `keep`: bones not to use for anything but
/// themselves. `Err`: how many found no slot.
pub fn assign(parts: &[(usize, Vec<u16>, Vec<Source>)], keep: &[u16]) -> Result<Vec<(usize, Vec<(Source, u16)>)>, usize> {
    let mut order: Vec<usize> = (0..parts.len()).collect();
    order.sort_by_key(|&i| parts[i].1.len());
    let mut taken: Vec<(u16, Source)> = Vec::new();
    let mut out: Vec<(usize, Vec<(Source, u16)>)> = parts.iter().map(|p| (p.0, Vec::new())).collect();
    let mut short = 0;
    // Real bones first: where the palette has the bone itself, that is its slot.
    for pass in 0..2 {
        for &i in &order {
            let (_, bones, sources) = &parts[i];
            for s in sources {
                if out[i].1.iter().any(|e| e.0 == *s) {
                    continue;
                }
                let free = |b: u16| b != u16::MAX && taken.iter().all(|t| t.0 != b || t.1 == *s);
                let k = if pass == 0 {
                    let Source::Bone(b) = s else { continue };
                    bones.iter().position(|x| *x as usize == *b && free(*x))
                } else {
                    // One already given to the same source by another part, or any that is free.
                    bones.iter().position(|x| taken.contains(&(*x, *s)))
                        .or_else(|| bones.iter().rposition(|x| free(*x) && !keep.contains(x)))
                        .or_else(|| bones.iter().rposition(|x| free(*x)))
                };
                match k {
                    Some(k) => {
                        if !taken.contains(&(bones[k], *s)) {
                            taken.push((bones[k], *s));
                        }
                        out[i].1.push((*s, k as u16));
                    }
                    None if pass == 1 => short += 1,
                    None => {}
                }
            }
        }
    }
    if short > 0 { Err(short) } else { Ok(out) }
}

/// The body as capsules, for hair, tail and cloth to stay out of (as many as the skeleton has bones for).
pub fn body_capsules(skel: usize) -> Vec<CapsuleDef> {
    let bone = |n: &str| crate::native_mesh::skeleton_bone_index(skel, crate::glb::bones::joaat_lower(n)).filter(|&i| i >= 0).map(|i| i as usize);
    let side = |s: &str, p: &str| alloc::format!("SKEL_{s}_{p}");
    let mut v = Vec::new();
    for (a, oa, b, ob, r) in TRUNK {
        if let (Some(a), Some(b)) = (bone(a), bone(b)) {
            v.push(CapsuleDef { a: (a, *oa), b: (b, *ob), r: *r });
        }
    }
    for (s, x) in [("L", 1.0), ("R", -1.0)] {
        for (a, oa, b, ob, r) in LIMBS {
            if let (Some(a), Some(b)) = (bone(&side(s, a)), bone(&side(s, b))) {
                v.push(CapsuleDef { a: (a, [oa[0] * x, oa[1], oa[2]]), b: (b, [ob[0] * x, ob[1], ob[2]]), r: *r });
            }
        }
    }
    v
}

/// Measured on her mesh in the rest pose (+X her left, +Y her back): bone, offset, bone, offset, radius.
type Row = (&'static str, V3, &'static str, V3, f32);
const TRUNK: &[Row] = &[
    ("SKEL_Pelvis", [0.056, -0.010, -0.028], "SKEL_Pelvis", [-0.056, -0.010, -0.028], 0.103),
    ("SKEL_Spine1", [0.048, -0.026, 0.045], "SKEL_Spine1", [-0.048, -0.026, 0.045], 0.090),
    ("SKEL_Spine3", [0.056, -0.023, 0.050], "SKEL_Spine3", [-0.056, -0.023, 0.050], 0.097),
    ("SKEL_Spine3", [0.085, 0.003, 0.165], "SKEL_Spine3", [-0.085, 0.003, 0.165], 0.085),
    ("SKEL_Spine3", [0.105, 0.016, 0.232], "SKEL_Spine3", [-0.105, 0.016, 0.232], 0.062),
    ("SKEL_Neck0", [0.0, -0.006, 0.010], "SKEL_Head", [0.0, 0.030, -0.045], 0.046),
    ("SKEL_Head", [0.0, -0.020, 0.110], "SKEL_Head", [0.0, 0.020, 0.135], 0.100),
    ("SKEL_Head", [0.0, -0.060, 0.060], "SKEL_Head", [0.0, -0.010, 0.090], 0.082),
];
/// The left side's (the right one's mirrored). The two of a leg meet at the knee: cloth opens there.
const LIMBS: &[Row] = &[
    ("Thigh", [-0.014, -0.026, -0.030], "Calf", [-0.004, -0.004, 0.0], 0.068),
    ("Calf", [-0.004, -0.004, 0.0], "Foot", [-0.008, -0.010, 0.0], 0.044),
    ("Calf", [0.002, 0.002, -0.060], "Calf", [0.008, 0.020, -0.170], 0.062),
    ("UpperArm", [0.002, 0.012, 0.0], "Forearm", [-0.006, 0.002, -0.007], 0.042),
    ("Forearm", [-0.004, 0.002, -0.007], "Hand", [-0.001, 0.003, -0.004], 0.036),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facial::TransformV;

    fn near(a: V3, b: V3) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-4)
    }

    /// Half a turn's sine and cosine about Z.
    fn about_z(degrees: f32) -> [f32; 4] {
        let (s, c) = (degrees.to_radians() * 0.5).sin_cos();
        [0.0, 0.0, s, c]
    }

    #[test]
    fn turns_from_axes() {
        // A quarter turn left and a lean: each axis must come out as x, y, z.
        for q in [[0.0, 0.0, 0.0, 1.0f32], [0.0, 0.0, 0.7071, 0.7071], [0.6, -0.3, 0.2, 0.7], [0.99, 0.05, 0.05, 0.02], [0.02, 0.99, 0.1, -0.05], [0.01, 0.03, 0.99, 0.0]] {
            let q = quat_normalize(q);
            let m = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|v| quat_rotate_vec3(q, v));
            let back = turn_of(m).unwrap();
            for (i, v) in m.iter().enumerate() {
                let r = quat_rotate_vec3(back, *v);
                assert!((0..3).all(|k| (r[k] - if k == i { 1.0 } else { 0.0 }).abs() < 1.0e-3), "{q:?} {i} {r:?}");
            }
        }
    }

    #[test]
    fn finger_joints_are_listed_after_what_carries_them() {
        let names: Vec<String> = ["Hips", "SKEL_L_Finger12", "L_Hand", "SKEL_L_Finger11", "SKEL_L_Finger21", "SKEL_L_Finger22", "phys_hair_0_0"].iter().map(|n| String::from(*n)).collect();
        let parents = [None, Some(3), Some(0), Some(2), Some(2), Some(4), Some(0)];
        // The skeleton has no Finger21: the joint after it can't bend by itself either.
        let bone = |n: &str| ["SKEL_L_Finger11", "SKEL_L_Finger12", "SKEL_L_Finger22"].iter().position(|x| *x == n).map(|i| 10 + i);
        let (joints, of) = fingers(&names, &parents, bone, |j| [j as f32, 0.0, 0.0], |_| Vec::new());
        assert_eq!(of, [None, Some(1), None, Some(0), None, None, None]);
        assert_eq!(joints, [Joint { bone: 10, before: None, at: [3.0, 0.0, 0.0] }, Joint { bone: 11, before: Some(0), at: [1.0, 0.0, 0.0] }]);
    }

    #[test]
    fn a_finger_bends_about_its_middle_wherever_the_models_joints_lie() {
        let names: Vec<String> = ["L_Hand", "SKEL_L_Finger01", "SKEL_L_Finger02", "SKEL_L_Finger03"].iter().map(|n| String::from(*n)).collect();
        let parents = [None, Some(0), Some(1), Some(2)];
        let at = |j: usize| [0.03 * j as f32, 0.0, 0.0];
        // A round finger, 7 mm thick to every side, whose middle is 8 mm behind the joints and 1 beside.
        let flesh = |j: usize| -> Vec<V3> {
            (0..40).map(|k| {
                let a = k as f32 * core::f32::consts::TAU / 8.0;
                [at(j)[0] + 0.03 * (k / 8) as f32 / 4.0, 0.008 + 0.007 * a.cos(), -0.001 + 0.007 * a.sin()]
            }).collect()
        };
        let (joints, _) = fingers(&names, &parents, |_| Some(1), at, flesh);
        for (i, j) in joints.iter().enumerate() {
            let want = [at(i + 1)[0], 0.008, -0.001];
            assert!((0..3).all(|k| (j.at[k] - want[k]).abs() < 4e-4), "joint {i} at {:?}, not {want:?}", j.at);
        }
    }

    #[test]
    fn a_bent_finger_starts_at_the_games_knuckle_and_keeps_its_own_length() {
        // The game's hand at the origin, its finger along +X in steps of 40 and 25 mm; hers in steps of
        // 30 and 20, and drawn a little beside and nearer the wrist.
        let bind = [[0.0; 3], [0.08, 0.0, 0.0], [0.12, 0.0, 0.0], [0.145, 0.0, 0.0]];
        let hers = [[0.07, 0.01, 0.0], [0.10, 0.01, 0.0], [0.12, 0.01, 0.0]];
        let joints: Vec<Joint> = (0..3).map(|i| Joint { bone: i + 1, before: i.checked_sub(1), at: hers[i] }).collect();
        // Now: the hand moved up and turned by 30 degrees, the finger bent by 90, 45 and 0 more.
        let turns = [30.0, 120.0, 165.0, 165.0];
        let mut buf = alloc::vec![0u128; SkeletonBufferView::required_buffer_bytes(4, 4) / 16 + 1];
        // SAFETY: the buffer is as long as the layout wants, and aligned.
        let mut view = unsafe { SkeletonBufferView::from_raw_parts(buf.as_mut_ptr() as *mut u8, 4, 4, core::ptr::null(), 0) }.unwrap();
        // (Which slot a bone has stands behind the transforms.)
        let slots = (buf.as_mut_ptr() as usize + 0x30 * 9) as *mut i16;
        let mut at = [0.0, 0.0, 0.5];
        let mut game = Vec::new();
        for b in 0..4 {
            if b > 0 {
                let d = quat_rotate_vec3(about_z(turns[b - 1]), [bind[b][0] - bind[b - 1][0], 0.0, 0.0]);
                at = core::array::from_fn(|i| at[i] + d[i]);
            }
            game.push(at);
            // SAFETY: inside the buffer.
            unsafe { slots.add(b).write_unaligned(b as i16) };
            assert!(view.write_object(b, TransformV { rot: about_z(turns[b]), trans: [at[0], at[1], at[2], 0.0], scale: [1.0; 4] }));
        }
        let body = Body {
            skel: 1, ped: 1, bind: bind.iter().map(|p| Some((*p, [0.0, 0.0, 0.0, 1.0]))).collect(), parts: Vec::new(), joints, solver: None, anchors: Vec::new(),
            capsules: Vec::new(), thighs: None, at: None, time: 0, last: 0.0, style: None, frames: 0, missing: 0,
        };
        let place: Vec<V3> = (0..3).map(|i| apply(&body.matrix_of(&view, Source::Joint(i)).unwrap(), hers[i])).collect();
        assert!(near(place[0], game[1]), "the knuckle: {:?}, the game's {:?}", place[0], game[1]);
        // Each next joint is her own length further, the way the game's finger points.
        for (i, step) in [(1, 0.03), (2, 0.02)] {
            let d = quat_rotate_vec3(about_z(turns[i]), [step, 0.0, 0.0]);
            assert!(near(place[i], core::array::from_fn(|k| place[i - 1][k] + d[k])), "joint {i}: {place:?}");
        }
        // With joints where the game's are it is the bone itself.
        let same = Body { joints: (0..3).map(|i| Joint { bone: i + 1, before: i.checked_sub(1), at: bind[i + 1] }).collect(), ..body };
        for i in 0..3 {
            let (a, b) = (same.matrix_of(&view, Source::Joint(i)).unwrap(), same.matrix_of(&view, Source::Bone(i + 1)).unwrap());
            assert!(near(a.t, b.t) && near(apply(&a, [0.2, 0.1, 0.0]), apply(&b, [0.2, 0.1, 0.0])));
        }
    }
}
