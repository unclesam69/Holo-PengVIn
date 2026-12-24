//! A bushy tail's skin. Its bones (a `phys_tail_*` chain) bend it like a rope of a few pieces; weights painted
//! by hand, sharply from bone to bone, show every joint as a crease once it is stretched out or curled the
//! other way. Here each point follows a smooth curve through the joints instead: as far down as it is, by
//! three bones at a time. And the fur gets a little more body.

use alloc::vec::Vec;

use crate::glb::GlbAsset;
use crate::skin_slots::phys_joint;

type V3 = [f32; 3];
fn sub(a: V3, b: V3) -> V3 { core::array::from_fn(|i| a[i] - b[i]) }
fn dot(a: V3, b: V3) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }

/// Where a joint sits, from its inverse bind matrix (columns; no scale).
fn place(m: &[f32; 16]) -> V3 {
    let t = [m[12], m[13], m[14]];
    core::array::from_fn(|i| -dot([m[4 * i], m[4 * i + 1], m[4 * i + 2]], t))
}

/// Points on a smooth curve through `p`, `FINE` to a piece.
const FINE: usize = 40;
fn curve(p: &[V3]) -> Vec<V3> {
    let n = p.len();
    let lean = |i: usize| -> V3 {
        let (a, b) = (p[i.saturating_sub(1)], p[(i + 1).min(n - 1)]);
        let s = if i == 0 || i == n - 1 { 1.0 } else { 0.5 };
        sub(b, a).map(|v| v * s)
    };
    let mut c = Vec::new();
    for k in 0..n - 1 {
        let (g, h) = (lean(k), lean(k + 1));
        for f in 0..FINE {
            let u = f as f32 / FINE as f32;
            let (u2, u3) = (u * u, u * u * u);
            c.push(core::array::from_fn(|i| {
                (2.0 * u3 - 3.0 * u2 + 1.0) * p[k][i] + (u3 - 2.0 * u2 + u) * g[i] + (3.0 * u2 - 2.0 * u3) * p[k + 1][i] + (u3 - u2) * h[i]
            }));
        }
    }
    c.push(p[n - 1]);
    c
}

/// Gives every tail of `a` smooth weights, and its fur `body` times the thickness. How many points that was.
pub fn smooth(a: &mut GlbAsset, body: f32) -> usize {
    let mut joints: Vec<(usize, usize)> = Vec::new();
    let mut end = None;
    for (j, n) in a.joint_names.iter().enumerate() {
        match phys_joint(n) {
            Some((crate::chains::Kind::Tail, _, Some(k))) => joints.push((k, j)),
            Some((crate::chains::Kind::Tail, _, None)) => end = Some(j),
            _ => {}
        }
    }
    joints.sort_unstable();
    let (n, Some(end)) = (joints.len(), end) else { return 0 };
    // (One tail, its bones numbered through.)
    if n < 3 || joints.iter().enumerate().any(|(i, j)| i != j.0) || joints.iter().any(|j| j.1 >= a.inverse_bind_matrices.len()) || end >= a.inverse_bind_matrices.len() {
        return 0;
    }
    let p: Vec<V3> = joints.iter().map(|j| j.1).chain([end]).map(|j| place(&a.inverse_bind_matrices[j])).collect();
    let line = curve(&p);
    let mut done = 0;
    for v in 0..a.positions.len().min(a.joints.len()).min(a.weights.len()) {
        let (mut on, mut far, mut all) = (0.0, 0.0, 0.0);
        for (j, w) in a.joints[v].iter().zip(a.weights[v]) {
            all += w;
            let k = if *j as usize == end { Some(n - 1) } else { joints.iter().position(|x| x.1 == *j as usize) };
            if let Some(k) = k {
                on += w;
                far += w * (k as f32 + 0.5);
            }
        }
        if on < 0.6 * all.max(1.0e-6) {
            continue;
        }
        // The nearest place of the curve, near where its old weights had it.
        let (q, was) = (a.positions[v], far / on);
        let miss = |i: usize| {
            let d = sub(line[i], q);
            let s = 0.035 * (i as f32 / FINE as f32 - was);
            dot(d, d) + s * s
        };
        let best = (0..line.len()).min_by(|x, y| miss(*x).total_cmp(&miss(*y))).unwrap_or(0);
        let s = best as f32 / FINE as f32;
        // A spline over three pieces, each weighing most in its middle.
        let j = s.floor();
        let f = s - j;
        let (mut js, mut ws) = ([joints[0].1 as u16; 4], [0.0f32; 4]);
        for (i, (d, w)) in [(-1.0, 0.5 * (1.0 - f) * (1.0 - f)), (0.0, 0.5 + f * (1.0 - f)), (1.0, 0.5 * f * f)].into_iter().enumerate() {
            js[i] = joints[((j + d).max(0.0) as usize).min(n - 1)].1 as u16;
            ws[i] = w;
        }
        (a.joints[v], a.weights[v]) = (js, ws);
        // More body: away from the curve, not at the root.
        let root = (s / 1.2).min(1.0);
        let more = (body - 1.0) * root * root * (3.0 - 2.0 * root);
        let next = line[(best + 1).min(line.len() - 1)];
        let before = line[best.saturating_sub(1)];
        let along = sub(next, before);
        let off = sub(q, line[best]);
        let share = dot(off, along) / dot(along, along).max(1.0e-9);
        a.positions[v] = core::array::from_fn(|i| q[i] + more * (off[i] - along[i] * share));
        done += 1;
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_meets_the_joints() {
        let p = [[0.0, 0.0, 0.0], [0.1, 0.0, 0.0], [0.2, 0.05, 0.0], [0.25, 0.15, 0.0]];
        let c = curve(&p);
        assert_eq!(c.len(), 3 * FINE + 1);
        for (k, q) in p.iter().enumerate() {
            let d = sub(c[k * FINE], *q);
            assert!(dot(d, d) < 1.0e-12);
        }
    }
}
