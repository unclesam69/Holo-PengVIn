//! Hair physics for the private (player-owned) native mesh.
//!
//! A hair rig (`<model>.hair` beside the `.glb`, see `tools/full_detail.py`) lists chains of rest
//! points hanging off the head and the hair vertices each chain carries. Every frame each chain is
//! simulated in world space (Verlet with gravity and damping, a pull back to its styled rest shape,
//! fixed segment lengths, and collision with capsules around the character's neck, back, shoulders
//! and arms), then every hair vertex is moved along its chain and written back into the vertex
//! buffer in the head's bind frame: the hair stays skinned to the head bone, so the GPU's skinning
//! puts it exactly where the simulation did.
//!
//! Spaces: *glb* (the model file), *vertex* (the ped mesh buffers: bind object space with X and Z
//! exchanged), *object* (the ped's skeleton space, +X right, +Y forward, +Z up) and *world*.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::facial::{quat_mul, quat_normalize, quat_rotate_vec3, SkeletonBufferView};
use crate::native_mesh::{joaat_lower, skeleton_bone_index, BuiltSoaVb};

/// The rig from `<model>.hair`, set by the mod when it loads the model (`None`: no hair physics).
pub static HAIR_RIG: viper_rt::sys::Mutex<Option<HairRig>> = viper_rt::sys::Mutex::new(None);
/// toml `hair_physics` (default on).
pub static HAIR_PHYSICS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

#[derive(Clone, Default)]
pub struct HairRig {
    /// Rest points of each chain in glb space, root first, and the glb vertex indices it carries.
    pub chains: Vec<(String, Vec<[f32; 3]>, Vec<u32>)>,
}

impl HairRig {
    pub fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        if lines.next()?.trim() != "holo-hair 1" {
            return None;
        }
        let mut rig = HairRig::default();
        for line in lines {
            let mut w = line.split_whitespace();
            match w.next() {
                Some("chain") => {
                    let name = String::from(w.next()?);
                    let nums: Vec<f32> = w.filter_map(|x| x.parse().ok()).collect();
                    if nums.len() < 6 || nums.len() % 3 != 0 {
                        return None;
                    }
                    let pts = nums.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
                    rig.chains.push((name, pts, Vec::new()));
                }
                Some("v") => rig.chains.last_mut()?.2.extend(w.filter_map(|x| x.parse::<u32>().ok())),
                _ => {}
            }
        }
        (!rig.chains.is_empty()).then_some(rig)
    }
    /// Every glb vertex the rig moves.
    pub fn vertices(&self) -> impl Iterator<Item = u32> + '_ {
        self.chains.iter().flat_map(|c| c.2.iter().copied())
    }
}

type V3 = [f32; 3];
fn add(a: V3, b: V3) -> V3 { [a[0] + b[0], a[1] + b[1], a[2] + b[2]] }
fn sub(a: V3, b: V3) -> V3 { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
fn mul(a: V3, s: f32) -> V3 { [a[0] * s, a[1] * s, a[2] * s] }
fn dot(a: V3, b: V3) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn len(a: V3) -> f32 { dot(a, a).sqrt() }
fn lerp(a: V3, b: V3, t: f32) -> V3 { add(a, mul(sub(b, a), t)) }
fn conj(q: [f32; 4]) -> [f32; 4] { [-q[0], -q[1], -q[2], q[3]] }
fn swap_xz(v: V3) -> V3 { [v[2], v[1], v[0]] }

/// Shortest rotation taking direction `a` to direction `b`.
fn arc(a: V3, b: V3) -> [f32; 4] {
    let (la, lb) = (len(a), len(b));
    if la < 1e-6 || lb < 1e-6 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let (a, b) = (mul(a, 1.0 / la), mul(b, 1.0 / lb));
    let c = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let w = 1.0 + dot(a, b);
    if w < 1e-5 {
        return [0.0, 0.0, 1.0, 0.0];
    }
    quat_normalize([c[0], c[1], c[2], w])
}
fn nlerp(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let s = if a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3] < 0.0 { -1.0 } else { 1.0 };
    quat_normalize([
        a[0] + (s * b[0] - a[0]) * t,
        a[1] + (s * b[1] - a[1]) * t,
        a[2] + (s * b[2] - a[2]) * t,
        a[3] + (s * b[3] - a[3]) * t,
    ])
}
fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Least-squares affine map `y = A * [x, 1]` (3x4) from point pairs.
pub(crate) fn fit_affine(xs: &[V3], ys: &[V3]) -> Option<[[f32; 4]; 3]> {
    let mut m = [[0f64; 4]; 4];
    let mut r = [[0f64; 4]; 3];
    for (x, y) in xs.iter().zip(ys) {
        let h = [x[0] as f64, x[1] as f64, x[2] as f64, 1.0];
        for i in 0..4 {
            for j in 0..4 {
                m[i][j] += h[i] * h[j];
            }
            for a in 0..3 {
                r[a][i] += h[i] * y[a] as f64;
            }
        }
    }
    let mut out = [[0f32; 4]; 3];
    for a in 0..3 {
        let mut aug = [[0f64; 5]; 4];
        for i in 0..4 {
            aug[i][..4].copy_from_slice(&m[i]);
            aug[i][4] = r[a][i];
        }
        for c in 0..4 {
            let p = (c..4).max_by(|&i, &j| aug[i][c].abs().partial_cmp(&aug[j][c].abs()).unwrap())?;
            if aug[p][c].abs() < 1e-12 {
                return None;
            }
            aug.swap(c, p);
            for i in 0..4 {
                if i != c {
                    let f = aug[i][c] / aug[c][c];
                    for k in c..5 {
                        aug[i][k] -= f * aug[c][k];
                    }
                }
            }
        }
        for i in 0..4 {
            out[a][i] = (aug[i][4] / aug[i][i]) as f32;
        }
    }
    Some(out)
}
pub(crate) fn apply_affine(a: &[[f32; 4]; 3], x: V3) -> V3 {
    let f = |r: &[f32; 4]| r[0] * x[0] + r[1] * x[1] + r[2] * x[2] + r[3];
    [f(&a[0]), f(&a[1]), f(&a[2])]
}

struct Chain {
    /// Rest points in bind object space.
    rest: Vec<V3>,
    /// Segment lengths.
    seg: Vec<f32>,
    /// Simulated points in world space, and last step's.
    x: Vec<V3>,
    xp: Vec<V3>,
}

struct HairVert {
    /// Index in the flex range (`out`).
    k: usize,
    chain: usize,
    seg: usize,
    f: f32,
    /// Offset from the chain point in bind object space.
    off: V3,
    /// Rest position in bind object space.
    rest: V3,
    /// 0 rigid with the head (at the scalp), 1 fully on the chain.
    follow: f32,
}

/// A body capsule between two skeleton bones.
struct Capsule {
    a: usize,
    b: usize,
    r: f32,
}

pub struct HairSim {
    chains: Vec<Chain>,
    verts: Vec<HairVert>,
    origin: V3,
    scale: V3,
    head_id: u32,
    skel: usize,
    head_idx: usize,
    head_bind: ([f32; 4], V3),
    caps: Vec<Capsule>,
    bind_pos: Vec<Option<V3>>,
    live: bool,
    frames: u32,
    pushes: u32,
    /// Bone survey (diagnostic): first local rotation and the largest turn away from it per bone.
    survey: Vec<Option<([f32; 4], f32)>>,
}

/// Hair keeps this far outside a body capsule.
const GAP: f32 = 0.012;

const CAPSULES: [(&str, &str, f32); 13] = [
    ("SKEL_Pelvis", "SKEL_Spine2", 0.12),
    ("SKEL_Spine2", "SKEL_Spine3", 0.115),
    ("SKEL_Spine3", "SKEL_Neck0", 0.10),
    ("SKEL_Neck0", "SKEL_Head", 0.055),
    ("SKEL_L_Clavicle", "SKEL_L_UpperArm", 0.06),
    ("SKEL_L_UpperArm", "SKEL_L_Forearm", 0.05),
    ("SKEL_L_Forearm", "SKEL_L_Hand", 0.04),
    ("SKEL_R_Clavicle", "SKEL_R_UpperArm", 0.06),
    ("SKEL_R_UpperArm", "SKEL_R_Forearm", 0.05),
    ("SKEL_R_Forearm", "SKEL_R_Hand", 0.04),
    ("SKEL_Spine3", "SKEL_L_Clavicle", 0.07),
    ("SKEL_Spine3", "SKEL_R_Clavicle", 0.07),
    ("SKEL_Spine0", "SKEL_Pelvis", 0.12),
];

impl HairSim {
    /// `out_base` is the first built vertex of the flex range; `order[k]` the glb vertex of built
    /// vertex `k`; `head_id` the game bone the hair is skinned to.
    pub fn new(rig: &HairRig, b: &BuiltSoaVb, rest: &[u64], out_base: usize, order: &[u32], positions: &[V3], head_id: u32) -> Option<Self> {
        let hdr = |w: usize| f32::from_le_bytes(b.bytes.get(w * 4..w * 4 + 4)?.try_into().ok()?).into();
        let hdr = |w: usize| -> Option<f32> { hdr(w) };
        let origin = [hdr(24)?, hdr(25)?, hdr(26)?];
        let scale = [hdr(28)?, hdr(29)?, hdr(30)?];
        let mut built_of = vec![usize::MAX; positions.len()];
        for (k, &i) in order.iter().enumerate() {
            if let Some(s) = built_of.get_mut(i as usize) {
                *s = k;
            }
        }
        let decode = |k: usize| -> Option<V3> {
            let r = *rest.get(k.checked_sub(out_base)?)?;
            let q = [(r >> 8) & 0xffffff, (r & 255) | ((r >> 24) & 0xffff00), r >> 48];
            Some([origin[0] + q[0] as f32 * scale[0], origin[1] + q[1] as f32 * scale[1], origin[2] + q[2] as f32 * scale[2]])
        };
        // glb -> bind object space, fitted on the rig's own vertices (all rigid with the head).
        let mut xs = Vec::new();
        let mut ys = Vec::new();
        for i in rig.vertices() {
            let k = *built_of.get(i as usize)?;
            if k == usize::MAX {
                continue;
            }
            xs.push(*positions.get(i as usize)?);
            ys.push(swap_xz(decode(k)?));
        }
        if xs.len() < 16 {
            return None;
        }
        let a = fit_affine(&xs, &ys)?;
        let worst = xs.iter().zip(&ys).map(|(x, y)| len(sub(apply_affine(&a, *x), *y))).fold(0.0f32, f32::max);
        if worst > 0.01 {
            crate::log!("hair physics: off (the hair isn't rigid with the head in the mesh: fit error {worst:.3} m)");
            return None;
        }
        let mut chains = Vec::new();
        let mut verts = Vec::new();
        for (ci, (_, pts, vs)) in rig.chains.iter().enumerate() {
            let rest_pts: Vec<V3> = pts.iter().map(|p| apply_affine(&a, *p)).collect();
            let seg: Vec<f32> = rest_pts.windows(2).map(|w| len(sub(w[1], w[0]))).collect();
            let total: f32 = seg.iter().sum();
            for &i in vs {
                let k = built_of[i as usize];
                if k == usize::MAX {
                    continue;
                }
                let v = swap_xz(decode(k)?);
                // Closest point on the rest polyline.
                let (mut best, mut bs, mut bf) = (f32::MAX, 0, 0.0);
                for s in 0..seg.len() {
                    let ab = sub(rest_pts[s + 1], rest_pts[s]);
                    let f = (dot(sub(v, rest_pts[s]), ab) / dot(ab, ab).max(1e-12)).clamp(0.0, 1.0);
                    let d = len(sub(v, lerp(rest_pts[s], rest_pts[s + 1], f)));
                    if d < best {
                        (best, bs, bf) = (d, s, f);
                    }
                }
                let along: f32 = seg[..bs].iter().sum::<f32>() + seg[bs] * bf;
                let follow = smooth((along - 0.04) / (0.10f32).min(total * 0.5).max(0.02));
                let off = sub(v, lerp(rest_pts[bs], rest_pts[bs + 1], bf));
                verts.push(HairVert { k: k - out_base, chain: ci, seg: bs, f: bf, off, rest: v, follow });
            }
            chains.push(Chain { x: vec![[0.0; 3]; rest_pts.len()], xp: vec![[0.0; 3]; rest_pts.len()], rest: rest_pts, seg });
        }
        crate::log!(
            "hair physics: {} chains, {} vertices, glb fit error {:.1} mm, head bone {head_id:#x}",
            chains.len(), verts.len(), worst * 1000.0
        );
        Some(Self { chains, verts, origin, scale, head_id, skel: 0, head_idx: 0, head_bind: ([0.0, 0.0, 0.0, 1.0], [0.0; 3]), caps: Vec::new(), bind_pos: Vec::new(), live: false, frames: 0, pushes: 0, survey: Vec::new() })
    }

    /// Reads the skeleton's bind pose: the head bone and the body capsules (each capsule's radius
    /// is shrunk so no rest point of the hair starts inside it).
    fn bind(&mut self, skel: usize) -> bool {
        let Some(hi) = skeleton_bone_index(skel, self.head_id) else { return false };
        let pos = crate::bone_rig::bind_object_positions(skel);
        let rot = crate::bone_rig::bind_object_rotations(skel);
        let (Some(Some(hp)), Some(Some(hr))) = (pos.get(hi as usize), rot.get(hi as usize)) else { return false };
        self.head_idx = hi as usize;
        self.head_bind = (*hr, *hp);
        self.caps.clear();
        let mut log = String::new();
        for (a, b, r) in CAPSULES {
            let (Some(ia), Some(ib)) = (skeleton_bone_index(skel, joaat_lower(a)), skeleton_bone_index(skel, joaat_lower(b))) else { continue };
            let (Some(Some(pa)), Some(Some(pb))) = (pos.get(ia as usize), pos.get(ib as usize)) else { continue };
            let mut r = r;
            for c in &self.chains {
                for p in &c.rest[1..] {
                    r = r.min(seg_dist(*p, *pa, *pb) - GAP - 0.015);
                }
            }
            if r > 0.015 {
                log.push_str(&alloc::format!(" {}-{}:{:.3}", &a[5..], &b[5..], r));
                self.caps.push(Capsule { a: ia as usize, b: ib as usize, r });
            }
        }
        crate::log!("hair physics: bound skeleton {skel:#x}; body capsules (m){log}");
        self.bind_pos = pos;
        self.skel = skel;
        self.live = false;
        true
    }

    /// One frame. `world` is the ped's position and basis (right, forward, up); `dt` seconds.
    /// Writes the moved hair vertices into `out` (packed positions of the flex range).
    pub fn step(&mut self, skel: usize, world: (V3, V3, V3, V3), dt: f32, reset: bool, out: &mut [u64]) {
        if !HAIR_PHYSICS.load(core::sync::atomic::Ordering::Relaxed) {
            return;
        }
        if (skel != self.skel && !self.bind(skel)) || self.caps.is_empty() && self.skel == 0 {
            return;
        }
        let Some(view) = (unsafe { SkeletonBufferView::from_skeleton(skel) }) else { return };
        let obj = |idx: usize| view.bone_to_slot(idx).and_then(|s| view.read_object(s));
        let Some(head) = obj(self.head_idx) else { return };
        if !head.trans[0].is_finite() || !head.rot[3].is_finite() {
            return;
        }
        let (wp, wr, wf, wu) = world;
        let to_world = |v: V3| add(wp, add(mul(wr, v[0]), add(mul(wf, v[1]), mul(wu, v[2]))));
        let to_obj = |v: V3| {
            let d = sub(v, wp);
            [dot(d, wr), dot(d, wf), dot(d, wu)]
        };
        let rot_world = |v: V3| add(mul(wr, v[0]), add(mul(wf, v[1]), mul(wu, v[2])));
        // Head skin: bind object -> object.
        let hq = quat_normalize(quat_mul(head.rot, conj(self.head_bind.0)));
        let ht = [head.trans[0], head.trans[1], head.trans[2]];
        let skin = |v: V3| add(quat_rotate_vec3(hq, sub(v, self.head_bind.1)), ht);
        let unskin = |v: V3| add(quat_rotate_vec3(conj(hq), sub(v, ht)), self.head_bind.1);
        // Body capsules in world space.
        let caps: Vec<(V3, V3, f32)> = self
            .caps
            .iter()
            .filter_map(|c| {
                let (a, b) = (obj(c.a)?, obj(c.b)?);
                Some((to_world([a.trans[0], a.trans[1], a.trans[2]]), to_world([b.trans[0], b.trans[1], b.trans[2]]), c.r))
            })
            .collect();

        let reset = reset || !self.live;
        let steps = ((dt / (1.0 / 120.0)).ceil() as usize).clamp(1, 4);
        let h = dt / steps as f32;
        let g = [0.0, 0.0, -9.8 * h * h];
        let damp = (1.0 - 20.0 * h).clamp(0.5, 1.0);
        let mut pushes = 0;
        for c in &mut self.chains {
            let n = c.rest.len();
            // The styled place, kept outside the body: a target inside a shoulder would have the
            // pull and the collision fight every step (jitter).
            let target: Vec<V3> = c
                .rest
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let mut q = to_world(skin(*p));
                    if i > 0 {
                        for &(a, b, r) in &caps {
                            if let Some(o) = push_out(q, a, b, r + GAP) {
                                q = o;
                            }
                        }
                    }
                    q
                })
                .collect();
            if reset {
                c.x.clone_from(&target);
                c.xp.clone_from(&target);
                continue;
            }
            for _ in 0..steps {
                c.x[0] = target[0];
                c.xp[0] = target[0];
                for i in 1..n {
                    let mut v = mul(sub(c.x[i], c.xp[i]), damp);
                    // No strand moves faster than 2.5 m/s relative to the world (sudden turns).
                    let vmax = 2.5 * h;
                    let vl = len(v);
                    if vl > vmax {
                        v = mul(v, vmax / vl);
                    }
                    c.xp[i] = c.x[i];
                    c.x[i] = add(add(c.x[i], v), g);
                    // Pull back toward the styled shape: strong near the scalp, loose at the tips.
                    let t = i as f32 / (n - 1) as f32;
                    // Only the scalp end holds the styled shape firmly; lower down, gravity and the
                    // body decide (a head-relative shape points into the back when she bends).
                    let stiff = 90.0 * (1.0 - t).powi(2) + 7.0;
                    let k = 1.0 - (-stiff * h).exp();
                    c.x[i] = lerp(c.x[i], target[i], k);
                }
                for _ in 0..2 {
                    for i in 1..n {
                        for &(a, b, r) in &caps {
                            if let Some(p) = push_out(c.x[i], a, b, r + GAP) {
                                // Move last step's point too, so a contact stops the hair rather
                                // than bouncing it off.
                                c.xp[i] = add(c.xp[i], sub(p, c.x[i]));
                                c.x[i] = p;
                                pushes += 1;
                            }
                        }
                        let d = sub(c.x[i], c.x[i - 1]);
                        let l = len(d);
                        if l > 1e-6 {
                            let p = add(c.x[i - 1], mul(d, c.seg[i - 1] / l));
                            // Most of the length correction is not new speed (follow-the-leader).
                            c.xp[i] = add(c.xp[i], sub(p, c.x[i]));
                            c.x[i] = p;
                        }
                    }
                }
                for i in 1..n {
                    for &(a, b, r) in &caps {
                        if let Some(p) = push_out(c.x[i], a, b, r + GAP) {
                            c.xp[i] = add(c.xp[i], sub(p, c.x[i]));
                            c.x[i] = p;
                        }
                    }
                }
                // Never let a point run far from its styled place (a teleport, a fast camera cut).
                for i in 1..n {
                    let d = sub(c.x[i], target[i]);
                    if len(d) > 0.5 {
                        c.x[i] = target[i];
                        c.xp[i] = target[i];
                    }
                }
            }
        }
        self.live = true;
        self.pushes = self.pushes.wrapping_add(pushes);

        // Joint rotations: each segment's turn from its styled direction, averaged at the joints.
        let jrot: Vec<Vec<[f32; 4]>> = self
            .chains
            .iter()
            .map(|c| {
                let segs: Vec<[f32; 4]> = (0..c.seg.len())
                    .map(|s| arc(rot_world(quat_rotate_vec3(hq, sub(c.rest[s + 1], c.rest[s]))), sub(c.x[s + 1], c.x[s])))
                    .collect();
                (0..=segs.len())
                    .map(|j| match (j.checked_sub(1).map(|p| segs[p]), segs.get(j)) {
                        (Some(a), Some(b)) => nlerp(a, *b, 0.5),
                        (Some(a), None) => a,
                        (None, Some(b)) => *b,
                        _ => [0.0, 0.0, 0.0, 1.0],
                    })
                    .collect()
            })
            .collect();
        for v in &self.verts {
            let Some(slot) = out.get_mut(v.k) else { continue };
            let c = &self.chains[v.chain];
            let rigid = to_world(skin(v.rest));
            let q = nlerp(jrot[v.chain][v.seg], jrot[v.chain][v.seg + 1], v.f);
            let on = add(lerp(c.x[v.seg], c.x[v.seg + 1], v.f), quat_rotate_vec3(q, rot_world(quat_rotate_vec3(hq, v.off))));
            let p = lerp(rigid, on, v.follow);
            let vs = swap_xz(unskin(to_obj(p)));
            let mut q = [0u64; 3];
            for a in 0..3 {
                let max = if a == 2 { 65535.0 } else { 16_777_215.0 };
                q[a] = (((vs[a] - self.origin[a]) / self.scale[a]) + 0.5).clamp(0.0, max) as u64;
            }
            *slot = (q[0] << 8) | (q[1] & 255) | ((q[1] & 0xffff00) << 24) | (q[2] << 48);
        }
        self.frames += 1;
        if self.frames == 120 || self.frames % 1200 == 0 {
            let sway: f32 = self
                .chains
                .iter()
                .map(|c| {
                    let tip = c.rest.len() - 1;
                    len(sub(c.x[tip], to_world(skin(c.rest[tip]))))
                })
                .fold(0.0, f32::max);
            crate::log!("hair physics: frame {}, largest tip swing {:.3} m, body pushes {}", self.frames, sway, self.pushes);
        }
        self.survey_bones(skel);
    }

    /// Watches every bone's local rotation and logs, once, each bone's parent, bind position and
    /// how far it turned (to find bones the game moves on its own: hair, cloth, jiggle).
    fn survey_bones(&mut self, skel: usize) {
        if self.frames > 1500 || !crate::debug::enabled() {
            return;
        }
        let Some(view) = (unsafe { crate::facial::SkeletonBufferView::from_skeleton(skel) }) else {
            if self.frames == 1500 {
                crate::log!("bone survey: no skeleton view");
            }
            return;
        };
        let n = view.total_bones();
        if self.survey.len() != n {
            self.survey = vec![None; n];
        }
        for i in 0..n {
            let Some(l) = view.bone_to_slot(i).and_then(|s| view.read_local(s)) else { continue };
            let q = l.rot;
            match &mut self.survey[i] {
                None => self.survey[i] = Some((q, 0.0)),
                Some((q0, m)) => {
                    let d = (q[0] * q0[0] + q[1] * q0[1] + q[2] * q0[2] + q[3] * q0[3]).abs().min(1.0);
                    *m = m.max(2.0 * d.acos().to_degrees());
                }
            }
        }
        if self.frames == 1500 {
            let parents = crate::bone_rig::skeleton_parents(skel);
            let mut line = alloc::string::String::new();
            for i in 0..n {
                let p = self.bind_pos.get(i).copied().flatten().unwrap_or([f32::NAN; 3]);
                let par = parents.get(i).copied().flatten().map_or(-1, |x| x as i64);
                let m = self.survey[i].map_or(-1.0, |e| e.1);
                line.push_str(&alloc::format!(" {i}:{par}:{:.2},{:.2},{:.2}:{:.1}", p[0], p[1], p[2], m));
                if i % 24 == 23 || i + 1 == n {
                    crate::log!("bone survey ({n} bones, head {}):{line}", self.head_idx);
                    line.clear();
                }
            }
        }
    }

}

fn seg_dist(p: V3, a: V3, b: V3) -> f32 {
    let ab = sub(b, a);
    let f = (dot(sub(p, a), ab) / dot(ab, ab).max(1e-12)).clamp(0.0, 1.0);
    len(sub(p, lerp(a, b, f)))
}

fn push_out(p: V3, a: V3, b: V3, r: f32) -> Option<V3> {
    let ab = sub(b, a);
    let f = (dot(sub(p, a), ab) / dot(ab, ab).max(1e-12)).clamp(0.0, 1.0);
    let c = lerp(a, b, f);
    let d = sub(p, c);
    let l = len(d);
    (l < r && l > 1e-6).then(|| add(c, mul(d, r / l)))
}
