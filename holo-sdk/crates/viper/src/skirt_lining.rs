//! A plain underskirt for a dress (its `phys_cloth_*` chains). Dresses are modelled to be seen from outside:
//! inside there may be no cloth at all, and the body under it isn't finished either. This gives the hem an
//! inside and closes the skirt a hand above it with a shallow dome of the dress's own light cloth, which
//! her legs come out of. It hangs on the same bones as the skirt, so it moves, sits and falls with it.

use alloc::vec::Vec;

use crate::chains::Kind;
use crate::glb::GlbAsset;
use crate::skin_slots::phys_joint;

type V3 = [f32; 3];
fn sub(a: V3, b: V3) -> V3 { core::array::from_fn(|i| a[i] - b[i]) }
fn dot(a: V3, b: V3) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn cross(a: V3, b: V3) -> V3 { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }

/// Round the skirt.
const SPOKES: usize = 32;
/// Heights above the hem the inside of the cloth is followed at, m.
const WALL: [f32; 4] = [0.008, 0.035, 0.065, 0.095];
/// The dome: how far out (of the wall's top), and how much higher, m.
const DOME: [(f32, f32); 3] = [(0.75, 0.025), (0.45, 0.045), (0.18, 0.055)];
const TOP: f32 = 0.058;
/// How far inside the cloth it hangs, m.
const INSIDE: f32 = 0.006;

type Bones = Vec<(u16, f32)>;

fn add_bones(to: &mut Bones, from: &[(u16, f32)], share: f32) {
    for &(j, w) in from {
        match to.iter_mut().find(|b| b.0 == j) {
            Some(b) => b.1 += w * share,
            None => to.push((j, w * share)),
        }
    }
}

/// The `n` that weigh most, adding up to 1.
fn most(mut b: Bones, n: usize) -> Bones {
    b.sort_by(|x, y| y.1.total_cmp(&x.1));
    b.truncate(n);
    let all: f32 = b.iter().map(|b| b.1).sum::<f32>().max(1.0e-6);
    b.iter_mut().for_each(|b| b.1 /= all);
    b
}

/// Lines the skirt of `a`. `colour`: what the texture shows at a place, if it is known. How many points were added.
pub fn line(a: &mut GlbAsset, colour: impl Fn([f32; 2]) -> Option<[u8; 3]>) -> usize {
    let n = a.positions.len();
    if a.joints.len() != n || a.weights.len() != n || a.normals.len() != n || a.uvs.len() != n || a.triangle_materials.len() != a.indices.len() / 3 {
        return 0;
    }
    let cloth: Vec<bool> = a.joint_names.iter().map(|j| matches!(phys_joint(j), Some((Kind::Cloth, ..)))).collect();
    let on = |v: u32| {
        let v = v as usize;
        v < n && a.joints[v].iter().zip(a.weights[v]).map(|(j, w)| if cloth.get(*j as usize) == Some(&true) { w } else { 0.0 }).sum::<f32>() > 0.5
    };
    let skirt: Vec<(usize, [usize; 3])> = a.indices.chunks_exact(3).enumerate().filter(|t| t.1.iter().all(|&v| on(v))).map(|(i, t)| (i, [t[0] as usize, t[1] as usize, t[2] as usize])).collect();
    if skirt.is_empty() {
        return 0;
    }
    let corners = || skirt.iter().flat_map(|t| t.1).map(|v| a.positions[v]);
    let hem = corners().map(|p| p[1]).fold(f32::MAX, f32::min);
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in corners().filter(|p| p[1] < hem + 0.06) {
        for (k, x) in [p[0], p[2]].into_iter().enumerate() {
            (lo[k], hi[k]) = (lo[k].min(x), hi[k].max(x));
        }
    }
    let mid = [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1])];

    // The inside of the cloth: how far out it is at each height, and which bones it hangs on there.
    let way = |s: usize| {
        let t = s as f32 / SPOKES as f32 * core::f32::consts::TAU;
        [t.sin(), 0.0, t.cos()]
    };
    let meets = |s: usize, y: f32| {
        let (from, d) = ([mid[0], y, mid[1]], way(s));
        let mut best: Option<(f32, usize, [f32; 3])> = None;
        for (i, (_, t)) in skirt.iter().enumerate() {
            let [p, q, r] = t.map(|v| a.positions[v]);
            let (e, f) = (sub(q, p), sub(r, p));
            let x = cross(d, f);
            let det = dot(e, x);
            if det.abs() < 1.0e-12 {
                continue;
            }
            let o = sub(from, p);
            let u = dot(o, x) / det;
            let y = cross(o, e);
            let v = dot(d, y) / det;
            let l = dot(f, y) / det;
            if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && l > 0.08 && best.is_none_or(|b| l < b.0) {
                best = Some((l, i, [1.0 - u - v, u, v]));
            }
        }
        best
    };
    // (A hem may hang lower at the back.)
    let ends: Vec<f32> = (0..SPOKES).map(|s| (0..16).map(|k| hem + 0.004 * k as f32).find(|y| meets(s, y + WALL[0]).is_some()).unwrap_or(hem)).collect();
    let mut wall: Vec<Vec<(f32, Bones)>> = Vec::new();
    for h in WALL {
        let mut ring: Vec<Option<(f32, Bones)>> = Vec::new();
        for s in 0..SPOKES {
            ring.push(meets(s, ends[s] + h).map(|(l, i, share)| {
                let mut b = Bones::new();
                for (v, share) in skirt[i].1.into_iter().zip(share) {
                    let its: Bones = a.joints[v].into_iter().zip(a.weights[v]).filter(|b| b.1 > 0.0).collect();
                    add_bones(&mut b, &its, share);
                }
                (l, most(b, 4))
            }));
        }
        // A gap (a slit, the cloth ending in points): as beside it. Mostly gaps: not a skirt to line.
        if ring.iter().filter(|r| r.is_none()).count() > SPOKES / 4 {
            return 0;
        }
        let near = |s: usize| (0..SPOKES).find_map(|k| ring[(s + k) % SPOKES].clone().or_else(|| ring[(s + SPOKES - k) % SPOKES].clone()));
        let full: Vec<(f32, Bones)> = (0..SPOKES).filter_map(near).collect();
        // Never outside a fold between two spokes.
        wall.push((0..SPOKES).map(|s| {
            let l = full[(s + SPOKES - 1) % SPOKES].0.min(full[s].0).min(full[(s + 1) % SPOKES].0);
            (l - INSIDE, full[s].1.clone())
        }).collect());
    }

    // Its colour: the largest piece of plain light cloth on the skirt.
    let area = |t: &[usize; 3]| {
        let [p, q, r] = t.map(|v| a.uvs[v]);
        ((q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])).abs()
    };
    let centre = |t: &[usize; 3]| core::array::from_fn::<f32, 2, _>(|k| t.iter().map(|&v| a.uvs[v][k]).sum::<f32>() / 3.0);
    let light = |t: &[usize; 3]| {
        let c = centre(t);
        t.iter().map(|&v| a.uvs[v]).chain([c]).filter_map(|p| colour(core::array::from_fn(|k| c[k] + 0.9 * (p[k] - c[k])))).flatten().min().unwrap_or(0)
    };
    let best = skirt.iter().map(|t| (light(&t.1), t)).max_by(|x, y| (x.0 / 12).cmp(&(y.0 / 12)).then(area(&x.1.1).total_cmp(&area(&y.1.1))));
    let Some((_, &(tri, piece))) = best else { return 0 };
    let (uv, material, tint) = (centre(&piece), a.triangle_materials[tri], a.colors.get(piece[0]).copied());

    let mut put = |p: V3, normal: V3, bones: Bones| -> u32 {
        let l = dot(normal, normal).sqrt().max(1.0e-6);
        let normal = normal.map(|x| x / l);
        let bones = most(bones, 4);
        let i = a.positions.len() as u32;
        a.positions.push(p);
        a.normals.push(normal);
        a.uvs.push(uv);
        if a.tangents.len() == i as usize {
            // (Any way along the cloth: it is one colour.)
            let t = cross(normal, if normal[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] });
            let l = dot(t, t).sqrt().max(1.0e-6);
            a.tangents.push([t[0] / l, t[1] / l, t[2] / l, 1.0]);
        }
        if let (true, Some(c)) = (a.colors.len() == i as usize, tint) {
            a.colors.push(c);
        }
        a.joints.push(core::array::from_fn(|k| bones.get(k).map_or(0, |b| b.0)));
        a.weights.push(core::array::from_fn(|k| bones.get(k).map_or(0.0, |b| b.1)));
        i
    };
    let mut rings: Vec<Vec<u32>> = Vec::new();
    for (h, ring) in WALL.iter().zip(&wall) {
        rings.push((0..SPOKES).map(|s| {
            let d = way(s);
            put([mid[0] + d[0] * ring[s].0, ends[s] + h, mid[1] + d[2] * ring[s].0], [-d[0], -0.3, -d[2]], ring[s].1.clone())
        }).collect());
    }
    // The dome hangs on the two columns next to it and, the further in, as much on those across.
    let (edge, rim) = (&wall[WALL.len() - 1], WALL[WALL.len() - 1]);
    let level = ends.iter().sum::<f32>() / SPOKES as f32;
    for (out, up) in DOME {
        rings.push((0..SPOKES).map(|s| {
            let d = way(s);
            let mut b = Bones::new();
            add_bones(&mut b, &most(edge[s].1.clone(), 2), 0.5 + 0.5 * out);
            add_bones(&mut b, &most(edge[(s + SPOKES / 2) % SPOKES].1.clone(), 2), 0.5 - 0.5 * out);
            let l = edge[s].0 * out;
            put([mid[0] + d[0] * l, level + (ends[s] - level) * out + rim + up, mid[1] + d[2] * l], [-0.4 * d[0], -1.0, -0.4 * d[2]], b)
        }).collect());
    }
    let mut b = Bones::new();
    for k in 0..4 {
        add_bones(&mut b, &most(edge[k * SPOKES / 4].1.clone(), 1), 0.25);
    }
    let top = put([mid[0], level + rim + TOP, mid[1]], [0.0, -1.0, 0.0], b);
    let mut face = |t: [u32; 3]| {
        a.indices.extend(t);
        a.triangle_materials.push(material);
    };
    // Its good side faces in and down.
    for w in rings.windows(2) {
        for s in 0..SPOKES {
            let e = (s + 1) % SPOKES;
            face([w[0][s], w[1][e], w[0][e]]);
            face([w[0][s], w[1][s], w[1][e]]);
        }
    }
    for s in 0..SPOKES {
        face([rings[rings.len() - 1][s], top, rings[rings.len() - 1][(s + 1) % SPOKES]]);
    }
    a.positions.len() - n
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    /// A bell of eight columns, open below.
    fn bell() -> GlbAsset {
        let mut a = GlbAsset { positions: Vec::new(), normals: Vec::new(), tangents: Vec::new(), uvs: Vec::new(), colors: Vec::new(), joints: Vec::new(), weights: Vec::new(), indices: Vec::new(), triangle_materials: Vec::new(), joint_names: Vec::new(), joint_parents: Vec::new(), inverse_bind_matrices: Vec::new(), materials: Vec::new(), coord_system: crate::glb::CoordSystem::GltfYUp };
        for c in 0..8 {
            for k in 0..3 { a.joint_names.push(format!("phys_cloth_skirt{c}_{k}")); a.joint_parents.push(None); }
        }
        for y in 0..7 {
            for s in 0..24u16 {
                let (t, r) = (s as f32 / 24.0 * core::f32::consts::TAU, 0.33 - 0.03 * y as f32);
                a.positions.push([r * t.sin(), 0.3 + 0.1 * y as f32, r * t.cos()]);
                a.normals.push([t.sin(), 0.0, t.cos()]);
                a.uvs.push([s as f32 / 24.0, y as f32 / 7.0]);
                a.joints.push([s / 3 * 3 + 2 - (y / 3) as u16, (s / 3 + 1) % 8 * 3 + 2 - (y / 3) as u16, 0, 0]);
                let w = (s % 3) as f32 / 3.0;
                a.weights.push([1.0 - w, w, 0.0, 0.0]);
            }
        }
        for y in 0..6u32 { for s in 0..24u32 {
            let e = (s + 1) % 24;
            a.indices.extend([y * 24 + s, y * 24 + e, y * 24 + 24 + s, y * 24 + e, y * 24 + 24 + e, y * 24 + 24 + s]);
            a.triangle_materials.extend([0, 0]);
        } }
        a
    }

    #[test]
    fn closes_a_skirt_and_nothing_else() {
        let mut a = bell();
        let (n, t) = (a.positions.len(), a.indices.len());
        let added = line(&mut a, |_| Some([230; 3]));
        assert_eq!(added, SPOKES * (WALL.len() + DOME.len()) + 1);
        assert!(a.indices.iter().all(|&i| (i as usize) < n + added));
        assert_eq!(a.triangle_materials.len(), a.indices.len() / 3);
        for v in n..n + added {
            let p = a.positions[v];
            // Inside the bell, in its lower third, on cloth bones only, weights whole.
            assert!((p[0] * p[0] + p[2] * p[2]).sqrt() < 0.33 - 0.3 * (p[1] - 0.3) - 0.003, "{p:?}");
            assert!(p[1] > 0.3 && p[1] < 0.5);
            assert!((a.weights[v].iter().sum::<f32>() - 1.0).abs() < 1.0e-4);
        }
        // Every new face looks in or down, never out or up.
        for f in a.indices[t..].chunks_exact(3) {
            let [p, q, r] = [f[0], f[1], f[2]].map(|i| a.positions[i as usize]);
            let m = cross(sub(q, p), sub(r, p));
            let out = [p[0] + q[0] + r[0], 0.0, p[2] + q[2] + r[2]];
            assert!(m[1] < 0.0 || dot(m, out) < 0.0, "{m:?} {out:?}");
        }
        // No cloth bones: no lining.
        let mut b = bell();
        b.joint_names.iter_mut().for_each(|j| *j = "Spine".into());
        assert_eq!(line(&mut b, |_| None), 0);
        let mut b = bell();
        b.indices.clear();
        b.triangle_materials.clear();
        assert_eq!(line(&mut b, |_| None), 0);
    }

    /// `LINING=in.glb:out.obj`: the lined model's triangles, for looking at (not run by itself).
    #[test]
    #[ignore]
    fn on_a_model() {
        extern crate std;
        use std::fmt::Write as _;
        for job in std::env::var("LINING").unwrap().split(',') {
            let (from, to) = job.split_once(':').unwrap();
            let mut a = GlbAsset::from_bytes_with_coords(&std::fs::read(from).unwrap(), crate::glb::CoordSystem::GltfYUp).unwrap();
            let t = a.indices.len();
            let added = line(&mut a, |_| None);
            let mut out = std::string::String::new();
            for p in &a.positions { writeln!(out, "v {} {} {}", p[0], p[1], p[2]).unwrap(); }
            for (i, f) in a.indices.chunks_exact(3).enumerate() { writeln!(out, "{} {} {} {}", if i * 3 < t { "f" } else { "l" }, f[0], f[1], f[2]).unwrap(); }
            std::fs::write(to, out).unwrap();
            std::println!("{from}: {added} points");
        }
    }
}
