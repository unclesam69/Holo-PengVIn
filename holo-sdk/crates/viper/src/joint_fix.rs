//! Joint volume correction for the private (player-owned) native mesh.
//!
//! The game skins by blending bone matrices linearly: a vertex shared by two bones lands on the
//! weighted average of where each bone would put it, which cuts across the inside of a bent joint
//! (elbows fold into a V, a raised arm's shoulder caves in, forearms flatten when crossed).
//!
//! Each frame, for every vertex carried mostly by two bones, this works out where the game's blend
//! will put it and where it would land if it turned smoothly around the joint instead (the blend
//! of the two bones' rotations, not of their matrices), and moves the vertex in the buffer so the
//! game's blend lands it there. Vertices are corrected in the bind pose: with bones `A` and `B`,
//! the game draws `S_A(G(x))` with `G(x) = (1-t) x + t K(x)` and `K = S_A^-1 S_B`, so the buffer
//! gets `x = G^-1(H(v))` where `H` turns `v` by the `t`-fraction of `K`'s rotation about the joint.

use alloc::vec::Vec;

use crate::facial::{quat_mul, quat_normalize, quat_rotate_vec3, SkeletonBufferView};
use crate::native_mesh::{skeleton_bone_index, BuiltSoaVb};

/// toml `joint_fix` (default on).
pub static JOINT_FIX: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

type V3 = [f32; 3];
fn add(a: V3, b: V3) -> V3 { [a[0] + b[0], a[1] + b[1], a[2] + b[2]] }
fn sub(a: V3, b: V3) -> V3 { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
fn mul(a: V3, s: f32) -> V3 { [a[0] * s, a[1] * s, a[2] * s] }
fn len(a: V3) -> f32 { (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt() }
fn conj(q: [f32; 4]) -> [f32; 4] { [-q[0], -q[1], -q[2], q[3]] }
fn swap_xz(v: V3) -> V3 { [v[2], v[1], v[0]] }

/// `q^t` (shortest way).
fn qpow(q: [f32; 4], t: f32) -> [f32; 4] {
    let q = if q[3] < 0.0 { [-q[0], -q[1], -q[2], -q[3]] } else { q };
    let w = q[3].clamp(-1.0, 1.0);
    let half = w.acos();
    let s = (1.0 - w * w).sqrt();
    if s < 1e-6 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let a = half * t;
    let k = a.sin() / s;
    [q[0] * k, q[1] * k, q[2] * k, a.cos()]
}

/// Rotation matrix of a unit quaternion (rows).
fn qmat(q: [f32; 4]) -> [[f32; 3]; 3] {
    let [x, y, z, w] = q;
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ]
}

fn solve3(m: [[f32; 3]; 3], b: V3) -> Option<V3> {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if det.abs() < 0.2 {
        return None;
    }
    let inv = 1.0 / det;
    let c = |r: usize, k: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (k1, k2) = ((k + 1) % 3, (k + 2) % 3);
        m[r1][k1] * m[r2][k2] - m[r1][k2] * m[r2][k1]
    };
    // inverse = adjugate / det; adjugate[i][j] = cofactor[j][i]
    let mut x = [0.0; 3];
    for i in 0..3 {
        x[i] = (c(0, i) * b[0] + c(1, i) * b[1] + c(2, i) * b[2]) * inv;
    }
    Some(x)
}

struct Vert {
    /// Index in the flex range.
    k: usize,
    /// Rest position in bind object space.
    rest: V3,
    pair: usize,
    /// Share of the pair's second bone.
    t: f32,
}

struct Pair {
    /// Game bone ids (A, B) and the joint the correction turns about.
    a: u32,
    b: u32,
    ia: usize,
    ib: usize,
    pivot: V3,
}

pub struct JointFix {
    verts: Vec<Vert>,
    pairs: Vec<Pair>,
    origin: V3,
    scale: V3,
    skel: usize,
    bind_rot: Vec<Option<[f32; 4]>>,
    bind_pos: Vec<Option<V3>>,
    frames: u32,
    moved: f32,
}

impl JointFix {
    /// `bones[k]`: the game bones and weights of built vertex `k` (from the palette).
    pub fn new(b: &BuiltSoaVb, rest: &[u64], out_base: usize, ks: &[usize], bones: &[[(u32, f32); 4]]) -> Option<Self> {
        let hdr = |w: usize| -> Option<f32> { Some(f32::from_le_bytes(b.bytes.get(w * 4..w * 4 + 4)?.try_into().ok()?)) };
        let origin = [hdr(24)?, hdr(25)?, hdr(26)?];
        let scale = [hdr(28)?, hdr(29)?, hdr(30)?];
        let mut pairs: Vec<Pair> = Vec::new();
        let mut verts = Vec::new();
        for &k in ks {
            let Some(bw) = bones.get(k) else { continue };
            let mut top: Vec<(u32, f32)> = Vec::new();
            for &(id, w) in bw {
                if w <= 0.0 {
                    continue;
                }
                match top.iter_mut().find(|e| e.0 == id) {
                    Some(e) => e.1 += w,
                    None => top.push((id, w)),
                }
            }
            top.sort_by(|x, y| y.1.partial_cmp(&x.1).unwrap_or(core::cmp::Ordering::Equal));
            if top.len() < 2 || top[0].1 + top[1].1 < 0.85 || top[1].1 < 0.04 {
                continue;
            }
            let (x, y) = if top[0].0 < top[1].0 { (top[0], top[1]) } else { (top[1], top[0]) };
            let r = *rest.get(k.checked_sub(out_base)?)?;
            let q = [(r >> 8) & 0xffffff, (r & 255) | ((r >> 24) & 0xffff00), r >> 48];
            let v = swap_xz([origin[0] + q[0] as f32 * scale[0], origin[1] + q[1] as f32 * scale[1], origin[2] + q[2] as f32 * scale[2]]);
            let pair = match pairs.iter().position(|p| p.a == x.0 && p.b == y.0) {
                Some(i) => i,
                None => {
                    pairs.push(Pair { a: x.0, b: y.0, ia: usize::MAX, ib: usize::MAX, pivot: [0.0; 3] });
                    pairs.len() - 1
                }
            };
            verts.push(Vert { k: k - out_base, rest: v, pair, t: y.1 / (x.1 + y.1) });
        }
        if verts.is_empty() {
            return None;
        }
        crate::log!("joint fix: {} blended vertices over {} bone pairs", verts.len(), pairs.len());
        Some(Self { verts, pairs, origin, scale, skel: 0, bind_rot: Vec::new(), bind_pos: Vec::new(), frames: 0, moved: 0.0 })
    }

    fn bind(&mut self, skel: usize) -> bool {
        self.bind_pos = crate::bone_rig::bind_object_positions(skel);
        self.bind_rot = crate::bone_rig::bind_object_rotations(skel);
        let parents = crate::bone_rig::skeleton_parents(skel);
        let depth = |mut i: usize| {
            let mut d = 0;
            while let Some(Some(p)) = parents.get(i) {
                i = *p;
                d += 1;
                if d > 64 {
                    break;
                }
            }
            d
        };
        for p in &mut self.pairs {
            let (Some(ia), Some(ib)) = (skeleton_bone_index(skel, p.a), skeleton_bone_index(skel, p.b)) else {
                p.ia = usize::MAX;
                continue;
            };
            (p.ia, p.ib) = (ia as usize, ib as usize);
            // The joint: the deeper bone's own position (a child turns about its joint).
            let child = if depth(p.ia) > depth(p.ib) { p.ia } else { p.ib };
            p.pivot = self.bind_pos.get(child).copied().flatten().unwrap_or([0.0; 3]);
        }
        self.skel = skel;
        true
    }

    pub fn step(&mut self, skel: usize, out: &mut [u64]) {
        if !JOINT_FIX.load(core::sync::atomic::Ordering::Relaxed) {
            return;
        }
        if skel != self.skel && !self.bind(skel) {
            return;
        }
        let Some(view) = (unsafe { SkeletonBufferView::from_skeleton(skel) }) else { return };
        // Per pair: K (bind -> bind) as rotation + offset, and its rotation as a quaternion.
        let skin = |i: usize| -> Option<([f32; 4], V3)> {
            let o = view.bone_to_slot(i).and_then(|s| view.read_object(s))?;
            let br = self.bind_rot.get(i).copied().flatten()?;
            let bp = self.bind_pos.get(i).copied().flatten()?;
            if !o.trans[0].is_finite() || !o.rot[3].is_finite() {
                return None;
            }
            // S(v) = q (v - bp) + p with q = Pq * conj(Bq), p = P.trans.
            let q = quat_normalize(quat_mul(o.rot, conj(br)));
            let t = sub([o.trans[0], o.trans[1], o.trans[2]], quat_rotate_vec3(q, bp));
            Some((q, t))
        };
        let ks: Vec<Option<([f32; 4], V3)>> = self
            .pairs
            .iter()
            .map(|p| {
                if p.ia == usize::MAX {
                    return None;
                }
                let (qa, ta) = skin(p.ia)?;
                let (qb, tb) = skin(p.ib)?;
                // K = S_A^-1 S_B: x -> conj(qa) (qb x + tb - ta)
                let qk = quat_normalize(quat_mul(conj(qa), qb));
                let ck = quat_rotate_vec3(conj(qa), sub(tb, ta));
                Some((qk, ck))
            })
            .collect();
        let mut moved = 0.0f32;
        for v in &self.verts {
            let Some((qk, ck)) = ks[v.pair] else { continue };
            let Some(slot) = out.get_mut(v.k) else { continue };
            let p = self.pairs[v.pair].pivot;
            let t = v.t;
            let rk = qmat(qk);
            // Where the joint goes under K, and the smooth turn about it.
            let kp = add(quat_rotate_vec3(qk, p), ck);
            let h = add(add(p, quat_rotate_vec3(qpow(qk, t), sub(v.rest, p))), mul(sub(kp, p), t));
            let mut m = [[0.0f32; 3]; 3];
            for r in 0..3 {
                for c in 0..3 {
                    m[r][c] = t * rk[r][c] + if r == c { 1.0 - t } else { 0.0 };
                }
            }
            let Some(x) = solve3(m, sub(h, mul(ck, t))) else { continue };
            let mut d = sub(x, v.rest);
            let l = len(d);
            if !l.is_finite() {
                continue;
            }
            if l > 0.06 {
                d = mul(d, 0.06 / l);
            }
            moved = moved.max(l.min(0.06));
            let vs = swap_xz(add(v.rest, d));
            let mut q = [0u64; 3];
            for a in 0..3 {
                let max = if a == 2 { 65535.0 } else { 16_777_215.0 };
                q[a] = (((vs[a] - self.origin[a]) / self.scale[a]) + 0.5).clamp(0.0, max) as u64;
            }
            *slot = (q[0] << 8) | (q[1] & 255) | ((q[1] & 0xffff00) << 24) | (q[2] << 48);
        }
        self.moved = self.moved.max(moved);
        self.frames += 1;
        if self.frames == 120 || self.frames % 1200 == 0 {
            crate::log!("joint fix: frame {}, largest correction {:.3} m", self.frames, self.moved);
            self.moved = 0.0;
        }
    }
}
