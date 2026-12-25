// Test harness for chains.rs: drives tail, hair, skirt, ears and pouch with a recording of the
// real game skeleton and writes the curves for measure.py (table, patches, paths, strip).
//
//   rustc -O --edition 2021 -o chains main.rs
//   chains run <motion.f32> <rate> <out.bin> [calm] [Kind.param=value ...]
//   chains stop|turn <motion.f32> <rate> <out.bin> ...    a made-up stop and turn, standing pose
//   chains bench <motion.f32>
//   chains edge <motion.f32>
//   chains hard <motion.f32> [word]                     tries to break it (hard.rs); word picks cases
//   chains mesh <motion.f32> <out.txt> <HoloTail.anim|-> <from> <to> <n> [ride=0|1] [mood=0..4] [seat=shape.txt] [speed=m/s]
//                                                       n moments with every piece's movement, to draw her mesh with
//                                                       (RIG=file: another rig than rig.txt)
//   chains ride <motion.f32> <out.txt> <HoloTail.anim|-> <from> <to> [n]    a recorded ride (wall seconds):
//                                                       skirt, tail and legs at n moments, for ride.py
//
// rate: game (the recorded frames), rec (the same, but the solver is told the wall clock's frame
// lengths, as a mod without the game's frame time would), uneven, or frames per second.
extern crate alloc;
#[path = "../../holo-sdk/crates/viper/src/chains.rs"]
mod chains;
mod hard;
use chains::*;
use std::io::Write;

fn add(a: V3, b: V3) -> V3 { [a[0] + b[0], a[1] + b[1], a[2] + b[2]] }
fn sub(a: V3, b: V3) -> V3 { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
fn mul(a: V3, s: f32) -> V3 { [a[0] * s, a[1] * s, a[2] * s] }
fn dot(a: V3, b: V3) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn len(a: V3) -> f32 { dot(a, a).sqrt() }
fn lerp(a: V3, b: V3, t: f32) -> V3 { add(a, mul(sub(b, a), t)) }
fn cross(a: V3, b: V3) -> V3 { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn conj(q: Quat) -> Quat { [-q[0], -q[1], -q[2], q[3]] }
fn qn(q: Quat) -> Quat { let l = q.iter().map(|x| x * x).sum::<f32>().sqrt(); q.map(|x| x / l) }
fn qm(a: Quat, b: Quat) -> Quat {
    [a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1], a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
     a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3], a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2]]
}
fn rot(q: Quat, v: V3) -> V3 { let u = [q[0], q[1], q[2]]; let t = mul(cross(u, v), 2.0); add(add(v, mul(t, q[3])), cross(u, t)) }
fn nlerp(a: Quat, b: Quat, t: f32) -> Quat {
    let s = if (0..4).map(|i| a[i] * b[i]).sum::<f32>() < 0.0 { -1.0 } else { 1.0 };
    qn(std::array::from_fn(|i| a[i] + (s * b[i] - a[i]) * t))
}
fn smooth(t: f32) -> f32 { let t = t.clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) }
fn ap(r: &Rigid, p: V3) -> V3 { add(rot(r.q, p), r.t) }

// ------------------------------------------------------------------------------- the recording
const PELVIS: usize = 0; const SPINE2: usize = 3; const SPINE3: usize = 4; const NECK: usize = 5; const HEAD: usize = 6;
const L_CLAV: usize = 7; const L_UP: usize = 8; const L_FORE: usize = 9; const L_HAND: usize = 10;
const R_CLAV: usize = 11; const R_UP: usize = 12; const R_FORE: usize = 13; const R_HAND: usize = 14;
const L_THIGH: usize = 15; const L_CALF: usize = 16; const L_FOOT: usize = 17; const R_THIGH: usize = 18; const R_CALF: usize = 19; const R_FOOT: usize = 20;

/// Bind pose (private/cart-test147/twin.log): only the three anchors matter.
const BIND: [(usize, V3, Quat); 3] = [
    (PELVIS, [0.0, 0.0, -0.0317], [-0.707, 0.0, 0.707, 0.0]),
    (SPINE3, [0.0, 0.0075, 0.1553], [0.699, 0.110, 0.699, 0.110]),
    (HEAD, [0.0, -0.0156, 0.5551], [0.707, 0.0, 0.707, 0.0]),
];

#[derive(Clone)]
struct Snap { t: f64, wall: f64, p: [f64; 3], fwd: [f64; 2], b: [(V3, Quat); 22], axes: [V3; 3], seat: [V3; 4] }
fn load(path: &str) -> Vec<Snap> {
    let d = std::fs::read(path).expect("motion file");
    let f: Vec<f32> = d.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    let mut v: Vec<Snap> = f.chunks_exact(if f.len() % 182 == 0 && f.len() > 200 && (f[182] - f[0]).abs() < 2.0 && f[168] == f[0] { 182 } else { 168 }).map(|r| Snap {
        axes: std::array::from_fn(|i| std::array::from_fn(|k| r[5 + 3 * i + k])),
        seat: std::array::from_fn(|i| std::array::from_fn(|k| if r.len() > 168 { r[170 + 3 * i + k] } else { 0.0 })),
        t: 0.0, wall: r[0] as f64 + r[1] as f64 * 1e-6,
        p: [r[2] as f64, r[3] as f64, r[4] as f64], fwd: [r[8] as f64, r[9] as f64],
        b: std::array::from_fn(|i| { let o = 14 + i * 7; ([r[o], r[o + 1], r[o + 2]], qn([r[o + 3], r[o + 4], r[o + 5], r[o + 6]])) }),
    }).collect();
    // The recording's clock is not the game's: the ped moves by the length of the frame BEFORE
    // (speed noise at a steady run 0.31 m/s against the frame's own length, 0.04 m/s against the
    // one before), and through a hitch of 100 to 250 ms the game moves on by only about 67 ms, then
    // 10 ms. `t` is the game's time worked out by that rule; `wall` the clock as recorded.
    let t0 = v[0].wall;
    for s in &mut v { s.wall -= t0; }
    let d: Vec<f64> = v.windows(2).map(|w| w[1].wall - w[0].wall).collect();
    let (mut before, mut out) = (0.017, vec![v[0].clone()]);
    for i in 1..v.len() {
        let own = d[i - 1];
        if own < 0.004 { continue; } // the same game frame written twice
        v[i].t = out.last().unwrap().t + if own > 0.055 { own.min(0.067) } else if before > 0.055 { 0.010 } else { before };
        before = own;
        out.push(v[i].clone());
    }
    out
}
/// The standing pose with a made-up movement, to measure settling: `stop` runs at 6 m/s and brakes
/// in 0.35 s from t = 5; `turn` turns 180 degrees in 0.4 s from t = 5.
fn synth(rec: &[Snap], what: &str) -> Vec<Snap> {
    let ramp = |x: f64| { let x = x.clamp(0.0, 1.0); x * x * (3.0 - 2.0 * x) };
    let stand = rec.iter().find(|s| s.wall > 25.0).unwrap(); let (mut y, h) = (0.0, 1.0 / 480.0);
    (0..480 * 12).map(|i| {
        let t = i as f64 * h; let (mut v, mut yaw) = (0.0, 0.0);
        if what == "stop" { v = 6.0 * ramp((t - 1.0) / 0.6) * (1.0 - ramp((t - 5.0) / 0.35)) } else { yaw = std::f64::consts::PI * ramp((t - 5.0) / 0.4) }
        y += v * h;
        Snap { t, wall: t, p: [0.0, y, 0.0], fwd: [-yaw.sin(), yaw.cos()], ..stand.clone() }
    }).collect()
}
fn at(rec: &[Snap], t: f64) -> Snap {
    let i = rec.partition_point(|s| s.t <= t).clamp(1, rec.len() - 1);
    let (a, b) = (&rec[i - 1], &rec[i]);
    let u = ((t - a.t) / (b.t - a.t).max(1e-9)).clamp(0.0, 1.0);
    let far = (0..3).map(|k| (b.p[k] - a.p[k]).powi(2)).sum::<f64>().sqrt() > 2.0;
    if far { return if u < 0.5 { a.clone() } else { b.clone() }; }
    // Smooth curves through the recorded frames: straight lines would put a kink at each of them,
    // which counts as jitter.
    let near = |i: usize, o: usize| { let c = &rec[i]; if (0..3).any(|k| (c.p[k] - rec[o].p[k]).abs() > 2.0) { &rec[o] } else { c } };
    let (z, c) = (near(i.saturating_sub(2), i - 1), near((i + 1).min(rec.len() - 1), i));
    let h = b.t - a.t;
    let mix = |z0: f64, a0: f64, b0: f64, c0: f64| {
        let ma = (b0 - z0) / (b.t - z.t).max(h) * h; let mb = (c0 - a0) / (c.t - a.t).max(h) * h;
        let (u2, u3) = (u * u, u * u * u);
        (2.0 * u3 - 3.0 * u2 + 1.0) * a0 + (u3 - 2.0 * u2 + u) * ma + (3.0 * u2 - 2.0 * u3) * b0 + (u3 - u2) * mb
    };
    let fwd = std::array::from_fn(|k| mix(z.fwd[k], a.fwd[k], b.fwd[k], c.fwd[k]));
    let sign = |q: Quat, r: Quat| if (0..4).map(|k| q[k] * r[k]).sum::<f32>() < 0.0 { q.map(|x| -x) } else { q };
    let bone = |k: usize| {
        let (za, qa) = a.b[k]; let (zz, qz) = (z.b[k].0, sign(z.b[k].1, qa)); let (zb, qb) = (b.b[k].0, sign(b.b[k].1, qa)); let (zc, qc) = (c.b[k].0, sign(c.b[k].1, qa));
        let m = |z: f32, a: f32, b: f32, c: f32| mix(z as f64, a as f64, b as f64, c as f64) as f32;
        (std::array::from_fn(|i| m(zz[i], za[i], zb[i], zc[i])), qn(std::array::from_fn(|i| m(qz[i], qa[i], qb[i], qc[i]))))
    };
    Snap { t, wall: a.wall + (b.wall - a.wall) * u, p: std::array::from_fn(|k| mix(z.p[k], a.p[k], b.p[k], c.p[k])), fwd, b: std::array::from_fn(bone), axes: std::array::from_fn(|k| lerp(a.axes[k], b.axes[k], u as f32)), seat: std::array::from_fn(|k| lerp(a.seat[k], b.seat[k], u as f32)) }
}
fn yaw_of(s: &Snap) -> f64 { (-s.fwd[0]).atan2(s.fwd[1]) }

fn anchors(s: &Snap) -> Vec<Rigid> {
    BIND.iter().map(|&(i, p, q)| { let q = qn(qm(s.b[i].1, conj(qn(q)))); Rigid { q, t: sub(s.b[i].0, rot(q, p)) } }).collect()
}
/// Radii measured on HoloFlow's body mesh, in game size.
fn capsules(s: &Snap, a: &[Rigid]) -> Vec<Capsule> {
    let j = |i: usize| s.b[i].0;
    let head = ap(&a[2], [0.0, -0.03, 0.690]);
    let mut v = vec![(j(PELVIS), j(SPINE2), 0.100), (j(SPINE2), j(SPINE3), 0.095), (j(SPINE3), j(NECK), 0.090), (j(NECK), j(HEAD), 0.055), (head, head, 0.105),
        (j(L_THIGH), j(R_THIGH), 0.095)];
    for (c, u, f, h) in [(L_CLAV, L_UP, L_FORE, L_HAND), (R_CLAV, R_UP, R_FORE, R_HAND)] { v.extend([(j(c), j(u), 0.060), (j(u), j(f), 0.046), (j(f), j(h), 0.034)]); }
    for (t, c, f) in [(L_THIGH, L_CALF, L_FOOT), (R_THIGH, R_CALF, R_FOOT)] { v.extend([(j(t), j(c), 0.075), (j(c), j(f), 0.055)]); }
    v.into_iter().map(|(a, b, r)| Capsule { a, b, r }).collect()
}
/// Every recorded bone in the rest pose.
const REST: [(V3, Quat); 21] = [
    ([0.0, 0.0, -0.0317], [-0.707, 0.0, 0.707, 0.0]),
    ([-0.0, 0.0, -0.0201], [0.705, -0.053, 0.705, -0.053]),
    ([-0.0, -0.0083, 0.0352], [0.707, 0.017, 0.707, 0.017]),
    ([-0.0, -0.0054, 0.094], [0.703, 0.073, 0.703, 0.073]),
    ([-0.0, 0.0075, 0.1553], [0.699, 0.11, 0.699, 0.11]),
    ([0.0, 0.0276, 0.4191], [0.69, -0.153, 0.69, -0.153]),
    ([0.0, -0.0156, 0.5551], [0.707, 0.0, 0.707, 0.0]),
    ([0.0274, -0.0114, 0.3824], [0.995, 0.1, -0.026, -0.017]),
    ([0.1572, 0.0151, 0.376], [0.935, -0.048, -0.351, 0.018]),
    ([0.3608, -0.013, 0.198], [0.885, -0.273, -0.361, 0.112]),
    ([0.5161, -0.1613, 0.0457], [0.885, -0.273, -0.361, 0.112]),
    ([-0.0274, -0.0114, 0.3824], [-0.026, -0.017, 0.995, 0.1]),
    ([-0.1572, 0.0151, 0.376], [-0.351, 0.018, 0.935, -0.048]),
    ([-0.3608, -0.013, 0.198], [-0.361, 0.112, 0.885, -0.273]),
    ([-0.5161, -0.1613, 0.0457], [-0.361, 0.112, 0.885, -0.273]),
    ([0.0916, -0.004, -0.0932], [-0.732, -0.027, 0.681, -0.005]),
    ([0.1212, 0.0094, -0.5097], [-0.729, -0.063, 0.68, 0.029]),
    ([0.1485, 0.0638, -0.9199], [-0.595, 0.378, 0.583, -0.404]),
    ([-0.0916, -0.004, -0.0932], [-0.681, 0.005, 0.732, 0.027]),
    ([-0.1212, 0.0094, -0.5097], [-0.68, -0.029, 0.729, 0.063]),
    ([-0.1485, 0.0638, -0.9199], [-0.583, 0.404, 0.595, -0.378]),
];
/// The body as the mod has it (`body_capsules` in skin_slots.rs): bone, offset, bone, offset, radius.
fn body(s: &Snap) -> Vec<Capsule> {
    const TRUNK: [(usize, V3, usize, V3, f32); 8] = [(PELVIS, [0.056, -0.010, -0.028], PELVIS, [-0.056, -0.010, -0.028], 0.103), (2, [0.048, -0.026, 0.045], 2, [-0.048, -0.026, 0.045], 0.090),
        (SPINE3, [0.056, -0.023, 0.050], SPINE3, [-0.056, -0.023, 0.050], 0.097), (SPINE3, [0.085, 0.003, 0.165], SPINE3, [-0.085, 0.003, 0.165], 0.085), (SPINE3, [0.105, 0.016, 0.232], SPINE3, [-0.105, 0.016, 0.232], 0.062),
        (NECK, [0.0, -0.006, 0.010], HEAD, [0.0, 0.030, -0.045], 0.046), (HEAD, [0.0, -0.020, 0.110], HEAD, [0.0, 0.020, 0.135], 0.100), (HEAD, [0.0, -0.060, 0.060], HEAD, [0.0, -0.010, 0.090], 0.082)];
    let at = |b: usize, o: V3, x: f32| { let q = qn(qm(s.b[b].1, conj(qn(REST[b].1)))); add(s.b[b].0, rot(q, [o[0] * x, o[1], o[2]])) };
    let mut v: Vec<Capsule> = TRUNK.iter().map(|r| Capsule { a: at(r.0, r.1, 1.0), b: at(r.2, r.3, 1.0), r: r.4 }).collect();
    for (t, c, f, u, l, h, x) in [(L_THIGH, L_CALF, L_FOOT, L_UP, L_FORE, L_HAND, 1.0), (R_THIGH, R_CALF, R_FOOT, R_UP, R_FORE, R_HAND, -1.0)] {
        for (a, oa, b, ob, r) in [(t, [-0.014, -0.026, -0.030], c, [-0.004, -0.004, 0.0], 0.068), (c, [-0.004, -0.004, 0.0], f, [-0.008, -0.010, 0.0], 0.044), (c, [0.002, 0.002, -0.060], c, [0.008, 0.020, -0.170], 0.062),
            (u, [0.002, 0.012, 0.0], l, [-0.006, 0.002, -0.007], 0.042), (l, [-0.004, 0.002, -0.007], h, [-0.001, 0.003, -0.004], 0.036)] { v.push(Capsule { a: at(a, oa, x), b: at(b, ob, x), r }); }
    }
    v
}
fn rec_from(r: &[Snap]) -> [f64; 3] { std::array::from_fn(|k| r[0].p[k] as f64) }
fn thighs(s: &Snap) -> [(V3, V3); 2] { [(s.b[L_THIGH].0, s.b[L_CALF].0), (s.b[R_THIGH].0, s.b[R_CALF].0)] }

// ------------------------------------------------------------------------------------- the rig
fn rig(text: &str) -> Vec<(String, ChainDef)> {
    let mut v: Vec<(String, ChainDef, [String; 2])> = vec![];
    let bone = |n: &str| match n { "Hips" => 0, "Spine3" => 1, "Head" => 2, _ => panic!("anchor {n}") };
    for l in text.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        if w.first() == Some(&"chain") {
            let kind = match w[1] { "hair" => Kind::Hair, "tail" => Kind::Tail, "ear" => Kind::Ear, "cloth" => Kind::Cloth, _ => Kind::Pouch };
            v.push((w[2].into(), ChainDef { kind, anchor: bone(w[3]), second: (w[4] != "-").then(|| bone(w[4])), points: vec![], radius: vec![], side: [None; 2] }, [w[5].into(), w[6].into()]));
        } else if w.first() == Some(&"p") {
            let n: Vec<f32> = w[1..].iter().map(|x| x.parse().unwrap()).collect();
            let c = &mut v.last_mut().unwrap().1; c.points.push([n[0], n[1], n[2]]); c.radius.push(n[3]);
        }
    }
    let names: Vec<String> = v.iter().map(|c| c.0.clone()).collect();
    v.into_iter().map(|(n, mut d, s)| { d.side = s.map(|x| names.iter().position(|m| *m == x)); (n, d) }).collect()
}
/// The chain fixed to its anchor (hair: directions shared with the chest): what jitter is measured against.
fn styled(d: &ChainDef, a: &[Rigid]) -> Vec<V3> {
    let mut v = vec![ap(&a[d.anchor], d.points[0])];
    for i in 1..d.points.len() {
        let drop = d.points[0][2] - 0.5 * (d.points[i][2] + d.points[i - 1][2]);
        let q = d.second.map_or(a[d.anchor].q, |s| nlerp(a[d.anchor].q, a[s].q, 0.85 * smooth(drop / 0.34)));
        v.push(add(v[i - 1], rot(q, sub(d.points[i], d.points[i - 1]))));
    }
    v
}

// ------------------------------------------------- today's hair_sim.rs step, ported unchanged
const GAP: f32 = 0.012;
const OLD_CAPS: [(usize, usize, f32); 13] = [(PELVIS, SPINE2, 0.12), (SPINE2, SPINE3, 0.115), (SPINE3, NECK, 0.10), (NECK, HEAD, 0.055), (L_CLAV, L_UP, 0.06), (L_UP, L_FORE, 0.05),
    (L_FORE, L_HAND, 0.04), (R_CLAV, R_UP, 0.06), (R_UP, R_FORE, 0.05), (R_FORE, R_HAND, 0.04), (SPINE3, L_CLAV, 0.07), (SPINE3, R_CLAV, 0.07), (1, PELVIS, 0.12)];
fn push_out(p: V3, a: V3, b: V3, r: f32) -> Option<V3> {
    let ab = sub(b, a); let f = (dot(sub(p, a), ab) / dot(ab, ab).max(1e-12)).clamp(0.0, 1.0);
    let c = lerp(a, b, f); let d = sub(p, c); let l = len(d);
    (l < r && l > 1e-6).then(|| add(c, mul(d, r / l)))
}
struct OldChain { rest: Vec<V3>, seg: Vec<f32>, x: Vec<V3>, xp: Vec<V3>, pt: Vec<V3>, ph: f32, local: Vec<V3> }
struct Old { c: Vec<OldChain>, anchor: Vec<usize>, caps: Vec<(usize, usize, f32)>, live: bool, reset: bool, time: u64, prev: V3 }
impl Old {
    fn new(d: &[(String, ChainDef)]) -> Self {
        // Capsules shrink until no rest point of the hair starts inside; bind positions as logged.
        let bind: [V3; 15] = [[0.0, 0.0, -0.0317], [0.0, 0.0, -0.0201], [0.0, -0.0083, 0.0352], [0.0, -0.0054, 0.0940], [0.0, 0.0075, 0.1553], [0.0, 0.0276, 0.4191], [0.0, -0.0156, 0.5551],
            [0.0274, -0.0114, 0.3824], [0.1572, 0.0151, 0.3760], [0.3608, -0.0130, 0.1980], [0.5161, -0.1613, 0.0457], [-0.0274, -0.0114, 0.3824], [-0.1572, 0.0151, 0.3760], [-0.3608, -0.0130, 0.1980], [-0.5161, -0.1613, 0.0457]];
        let mut caps = vec![];
        for (a, b, mut r) in OLD_CAPS {
            for c in d.iter().filter(|c| c.1.kind == Kind::Hair) { for p in &c.1.points[1..] {
                let ab = sub(bind[b], bind[a]); let f = (dot(sub(*p, bind[a]), ab) / dot(ab, ab).max(1e-12)).clamp(0.0, 1.0);
                r = r.min(len(sub(*p, lerp(bind[a], bind[b], f))) - GAP - 0.015);
            } }
            if r > 0.015 { caps.push((a, b, r)); }
        }
        Old { c: d.iter().map(|c| OldChain { rest: c.1.points.clone(), seg: c.1.points.windows(2).map(|w| len(sub(w[1], w[0]))).collect(), x: vec![], xp: vec![], pt: vec![], ph: 0.0, local: vec![] }).collect(),
            anchor: d.iter().map(|c| c.1.anchor).collect(), caps, live: false, reset: true, time: 0, prev: [0.0; 3] }
    }
    fn step(&mut self, s: &Snap, anc: &[Rigid], now: u64) -> Vec<Vec<V3>> {
        let wp = s.p.map(|x| x as f32); let (c, sn) = (yaw_of(s).cos() as f32, yaw_of(s).sin() as f32);
        let (wr, wf, wu) = ([c, sn, 0.0], [-sn, c, 0.0], [0.0, 0.0, 1.0f32]);
        let to_w = |v: V3| add(wp, add(mul(wr, v[0]), add(mul(wf, v[1]), mul(wu, v[2]))));
        let to_o = |v: V3| { let d = sub(v, wp); [dot(d, wr), dot(d, wf), dot(d, wu)] };
        let hold = |o: &Old| o.c.iter().zip(&o.anchor).map(|(c, a)| c.local.iter().map(|v| ap(&anc[*a], *v)).collect()).collect();
        let ms = now.saturating_sub(self.time);
        if ms < 12 && self.live { return hold(self); }
        let d = sub(wp, self.prev); self.prev = wp; self.time = now;
        if self.live && (ms > 180 || d.iter().any(|z| z.abs() > 1.8)) { self.reset = true; return hold(self); }
        let dt = ms as f32 * 0.001;
        let caps: Vec<(V3, V3, f32)> = self.caps.iter().map(|c| (to_w(s.b[c.0].0), to_w(s.b[c.1].0), c.2)).collect();
        let reset = self.reset || !self.live || dt > 0.10;
        let steps = ((dt / (1.0 / 120.0)).ceil() as usize).clamp(1, 12);
        let h = dt / steps as f32; let g = [0.0, 0.0, -9.8 * h * h]; let damp = (-15.0 * h).exp();
        let mut out = vec![];
        for (c, &an) in self.c.iter_mut().zip(&self.anchor) {
            let n = c.rest.len();
            let target: Vec<V3> = c.rest.iter().enumerate().map(|(i, p)| {
                let mut st = ap(&anc[an], *p);
                if an == 2 { st = lerp(st, ap(&anc[1], *p), 0.84 * smooth((c.rest[0][2] - p[2]) / 0.34)); }
                let mut q = to_w(st);
                if i > 0 { for &(a, b, r) in &caps { if let Some(o) = push_out(q, a, b, r + GAP) { q = o; } } }
                q
            }).collect();
            if reset || c.pt.len() != n || len(sub(target[0], c.pt[0])) > 0.4 { c.x = target.clone(); c.xp = target.clone(); c.pt = target; c.ph = h; }
            else {
                let travel = mul(sub(target[0], c.pt[0]), 1.0 / dt);
                for step in 0..steps {
                    let al = (step + 1) as f32 / steps as f32;
                    c.x[0] = lerp(c.pt[0], target[0], al); c.xp[0] = c.x[0];
                    for i in 1..n {
                        let rel = sub(mul(sub(c.x[i], c.xp[i]), 1.0 / c.ph), travel);
                        let v = add(travel, mul(rel, damp * (2.5 / len(rel).max(2.5))));
                        let goal = lerp(c.pt[i], target[i], al); let t = i as f32 / (n - 1) as f32;
                        let pull = mul(sub(goal, c.x[i]), (190.0 + 900.0 * (1.0 - t).powi(2)) * h * h);
                        c.xp[i] = c.x[i]; c.x[i] = add(add(c.x[i], mul(v, h)), add(g, pull));
                    }
                    c.ph = h;
                    for _ in 0..2 { for i in 1..n {
                        for &(a, b, r) in &caps { if let Some(p) = push_out(c.x[i], a, b, r + GAP) { c.xp[i] = add(c.xp[i], sub(p, c.x[i])); c.x[i] = p; } }
                        let d = sub(c.x[i], c.x[i - 1]); let l = len(d);
                        if l > 1e-6 { let p = add(c.x[i - 1], mul(d, c.seg[i - 1] / l)); c.xp[i] = add(c.xp[i], sub(p, c.x[i])); c.x[i] = p; }
                    } }
                    for i in 1..n { for &(a, b, r) in &caps { if let Some(p) = push_out(c.x[i], a, b, r + GAP) { c.xp[i] = add(c.xp[i], sub(p, c.x[i])); c.x[i] = p; } } }
                    for i in 1..n { let d = sub(c.x[i], target[i]); if len(d) > 0.5 || !d.iter().all(|v| v.is_finite()) { c.x[i] = target[i]; c.xp[i] = target[i]; } }
                }
                c.pt = target;
            }
            let o: Vec<V3> = c.x.iter().map(|v| to_o(*v)).collect();
            c.local = o.iter().map(|v| rot(conj(anc[an].q), sub(*v, anc[an].t))).collect();
            out.push(o);
        }
        self.live = true; self.reset = false;
        out
    }
}

// ----------------------------------------------------------------------------------- the runs
fn times(rec: &[Snap], mode: &str) -> Vec<f64> {
    let end = rec.last().unwrap().t;
    match mode {
        "rec" | "game" => rec.iter().map(|s| s.t).collect(),
        "uneven" => { let (mut t, mut r, mut v) = (0.0, 88172645463325252u64, vec![]);
            while t < end { v.push(t); r ^= r << 13; r ^= r >> 7; r ^= r << 17; let u = (r >> 11) as f64 / (1u64 << 53) as f64; t += 0.007 + 0.038 * u * u; } v }
        m => { let f: f64 = m.parse().expect("rate"); (0..(end * f) as usize).map(|i| i as f64 / f).collect() }
    }
}
fn set(s: &mut Solver, a: &str) {
    let (k, v) = a.split_once('=').expect("Kind.param=value"); let (k, p) = k.split_once('.').unwrap(); let v: f32 = v.parse().unwrap();
    let kind = match k { "hair" => Kind::Hair, "tail" => Kind::Tail, "ear" => Kind::Ear, "cloth" => Kind::Cloth, _ => Kind::Pouch };
    let q = s.params(kind);
    *match p { "f0" => &mut q.f0, "f1" => &mut q.f1, "damping" => &mut q.damping, "whole" => &mut q.whole, "follow" => &mut q.follow, "level" => &mut q.level, "inertia" => &mut q.inertia,
        "inertia_max" => &mut q.inertia_max, "wind" => &mut q.wind, "turn" => &mut q.turn, "turn_max" => &mut q.turn_max, "swing_out" => &mut q.swing_out, "bend0" => &mut q.bend0, "bend1" => &mut q.bend1,
        "idle" => &mut q.idle, "lift" => &mut q.lift, "link" => &mut q.link, "even" => &mut q.even, x => panic!("{x}") } = v;
}
/// What the mod will do: movement and turn since the last frame from f64, then one step.
struct Drive { last: Option<Snap>, ride: f32 }
impl Drive {
    fn step(&mut self, s: &mut Solver, now: &Snap, dt: f32, calm: f32) -> (Vec<Rigid>, Vec<Capsule>) {
        let a = anchors(now); let caps = capsules(now, &a);
        let seen: &[Capsule] = if std::env::var("NOCAPS").is_ok() { &[] } else { &caps };
        let (mut moved, mut yaw) = ([0.0; 3], 0.0);
        if let Some(l) = &self.last {
            let y = yaw_of(now); let d: [f64; 3] = std::array::from_fn(|k| now.p[k] - l.p[k]);
            moved = [(d[0] * y.cos() + d[1] * y.sin()) as f32, (-d[0] * y.sin() + d[1] * y.cos()) as f32, d[2] as f32];
            let mut dy = y - yaw_of(l); if dy > std::f64::consts::PI { dy -= std::f64::consts::TAU } if dy < -std::f64::consts::PI { dy += std::f64::consts::TAU }
            yaw = dy as f32;
        }
        s.step(&Frame { dt, moved, yaw, anchors: &a, capsules: seen, thighs: Some(thighs(now)), calm, ride: self.ride, mood: Mood::Usual, down: [0.0, 0.0, -1.0], seat: None, feel: Feel::default() });
        self.last = Some(now.clone());
        (a, caps)
    }
}
/// Drawn points, as a vertex at each joint would be placed by its segment's movement.
fn drawn(s: &Solver, c: usize, d: &ChainDef, a: &[Rigid]) -> Vec<V3> {
    let n = d.points.len();
    (0..n).map(|i| { let k = i.min(n - 2); ap(&s.delta(c, k), ap(&a[d.anchor], d.points[i])) }).collect()
}

fn main() {
    let arg: Vec<String> = std::env::args().collect();
    let defs = rig(&std::env::var("RIG").ok().map_or(include_str!("rig.txt").into(), |p| std::fs::read_to_string(p).unwrap()));
    let rec = load(&arg[2]);
    let new = || Solver::new(defs.iter().map(|d| d.1.clone()).collect());
    match arg[1].as_str() {
        "run" | "stop" | "turn" => {
            let rec = if arg[1] == "run" { rec.clone() } else { synth(&rec, &arg[1]) };
            let mut s = new(); let mut calm = 0.0;
            for a in &arg[5..] { if a.contains('=') { set(&mut s, a) } else { calm = a.parse().unwrap() } }
            let (mut old, mut drive, mut last) = (Old::new(&defs), Drive { last: None, ride: 0.0 }, None);
            let f = std::fs::File::create(&arg[4]).unwrap(); let mut f = std::io::BufWriter::new(f);
            let mut stretch = 0f32;
            for t in times(&rec, &arg[3]) {
                let now = at(&rec, t); let clock = if arg[3] == "rec" { now.wall } else { t };
                let dt = last.map_or(0.0, |l: f64| clock - l) as f32; last = Some(clock);
                let (a, caps) = drive.step(&mut s, &now, dt, calm);
                let o = old.step(&now, &a, (clock * 1000.0) as u64 + 1000);
                let mut row: Vec<f32> = vec![t as f32, now.wall as f32, dt, now.p[0] as f32, now.p[1] as f32, yaw_of(&now) as f32];
                for c in &caps { row.extend(c.a); row.extend(c.b); row.push(c.r); }
                for (i, (_, d)) in defs.iter().enumerate() {
                    let x = drawn(&s, i, d, &a);
                    for k in 1..x.len() { stretch = stretch.max((len(sub(x[k], x[k - 1])) / len(sub(d.points[k], d.points[k - 1])) - 1.0).abs()); }
                    for ((n, o), p) in x.iter().zip(&o[i]).zip(&styled(d, &a)) { row.extend(n); row.extend(o); row.extend(p); }
                }
                for v in row { f.write_all(&v.to_le_bytes()).unwrap(); }
            }
            println!("{} stretch {:.4} %", arg[3], stretch * 100.0);
        }
        // rest REC FROM TO: a recorded sitting on the ground; where the tail's middle and tip are from its root, in her own axes.
        "rest" => {
            let (from, to): (f64, f64) = (arg[3].parse().unwrap(), arg[4].parse().unwrap());
            let mut s = new(); if let Ok(p) = std::env::var("TAILS") { s.tails(Tails::read(&std::fs::read(p).unwrap())); }
            let rate = std::env::var("RATE").unwrap_or("60".into()); let (mut last, mut shown, mut old, mut most) = (None::<(f64, Snap)>, 0.0, None::<Vec<V3>>, 0f32);
            let i = defs.iter().position(|d| d.1.kind == Kind::Tail).unwrap();
            for t in times(&rec, &rate) {
                let now = at(&rec, t); if now.wall < from - 3.0 || now.wall > to { continue; }
                let a = anchors(&now); let caps = body(&now); let (mut moved, mut dt, mut yaw) = ([0.0; 3], 0.0, 0.0);
                if let Some((t0, l)) = &last { let d: V3 = std::array::from_fn(|k| (now.p[k] - l.p[k]) as f32); moved = now.axes.map(|x| dot(d, x)); dt = if rate == "rec" { now.wall - l.wall } else { t - t0 } as f32; yaw = (yaw_of(&now) - yaw_of(l)).sin().atan2((yaw_of(&now) - yaw_of(l)).cos()) as f32; }
                last = Some((t, now.clone()));
                s.step(&Frame { dt, moved, yaw, anchors: &a, capsules: &caps, thighs: Some(thighs(&now)), calm: 0.0, ride: 0.0, mood: Mood::Usual, down: now.axes.map(|x| -x[2]), seat: None, feel: Feel { grounded: true, ..Feel::default() } });
                let x = drawn(&s, i, &defs[i].1, &a); let n = x.len();
                // (In the world: the game sets her object's middle anew now and then, her body stays.)
                let w: Vec<V3> = x.iter().map(|p| std::array::from_fn(|k| (now.p[k] - rec_from(&rec)[k]) as f32 + now.axes[0][k] * p[0] + now.axes[1][k] * p[1] + now.axes[2][k] * p[2])).collect();
                if let Some(o) = &old { most = w.iter().zip(o).map(|(p, q)| len(sub(*p, *q)) * 1e3).fold(most, f32::max); }
                old = Some(w);
                if now.wall >= from && now.wall - shown > std::env::var("STEP").map_or(0.25, |v| v.parse().unwrap()) {
                    shown = now.wall; let low = caps.iter().filter(|c| c.r > 0.0).map(|c| c.a[2].min(c.b[2]) - c.r).fold(f32::MAX, f32::min);
                    let (h, g) = (thighs(&now), |p: V3| sub(p, x[0]).map(|v| (v * 100.0).round() as i32));
                    println!("{:.2} root {:.2} over the lowest; middle {:?} tip {:?} moved at most {most:.0} mm a frame; heights {:?} hips {:?} knees {:?}", now.wall, x[0][2] - low, g(x[n / 2]), g(x[n - 1]), x.iter().map(|p| ((p[2] - low) * 100.0).round() as i32).collect::<Vec<_>>(), [h[0].0, h[1].0].map(|p| g(p)), [h[0].1, h[1].1].map(|p| g(p))); most = 0.0;
                }
            }
        }
        // car REC [FROM TO]: a recorded drive. How far skirt and tail come down (against the soles of her feet), how far out to the sides
        // (from the middle of her hips), and what moved most in one frame, relative to the car. RIG, TAILS, RATE, STEP as for `rest`.
        "car" => {
            let (from, to): (f64, f64) = (arg.get(3).map_or(0.0, |v| v.parse().unwrap()), arg.get(4).map_or(1e9, |v| v.parse().unwrap()));
            let mut s = new(); if let Ok(p) = std::env::var("TAILS") { s.tails(Tails::read(&std::fs::read(p).unwrap())); }
            let rate = std::env::var("RATE").unwrap_or("60".into()); let step: f64 = std::env::var("STEP").map_or(0.5, |v| v.parse().unwrap());
            let (mut last, mut shown, mut old, mut most) = (None::<(f64, Snap)>, -9.0, None::<Vec<Vec<V3>>>, [0f32; 2]);
            let (mut low, mut wide, mut since) = ([9f32; 2], [[9f32, -9f32]; 2], None::<f64>);
            let mut out = std::env::var("OUT").ok().map(|p| std::io::BufWriter::new(std::fs::File::create(p).unwrap()));
            for t in times(&rec, &rate) {
                let now = at(&rec, t); if now.wall < from - 3.0 || now.wall > to { continue; }
                let a = anchors(&now); let caps = body(&now); let (mut moved, mut dt, mut yaw) = ([0.0; 3], 0.0, 0.0);
                if let Some((t0, l)) = &last { let d: V3 = std::array::from_fn(|k| (now.p[k] - l.p[k]) as f32); moved = now.axes.map(|x| dot(d, x)); dt = if rate == "rec" { now.wall - l.wall } else { t - t0 } as f32; yaw = (yaw_of(&now) - yaw_of(l)).sin().atan2((yaw_of(&now) - yaw_of(l)).cos()) as f32; }
                last = Some((t, now.clone()));
                let on = len(now.seat[1]) > 0.5;
                // The vehicle's right axis and how far right of its middle she is, in her own axes.
                let right = now.axes.map(|x| dot(now.seat[1], x)); let off = -dot(now.seat[0], now.seat[1]);
                let aboard = on.then(|| mul([right[0], right[1], 0.0], -off));
                let down = if on { [0.0, 0.0, -1.0] } else { now.axes.map(|x| -x[2]) };
                s.step(&Frame { dt, moved, yaw, anchors: &a, capsules: &caps, thighs: Some(thighs(&now)), calm: on as u32 as f32, ride: 0.0, mood: Mood::Usual, down, seat: None, feel: Feel { grounded: !on, aboard, ..Feel::default() } });
                let x: Vec<Vec<V3>> = defs.iter().enumerate().map(|(i, d)| drawn(&s, i, &d.1, &a)).collect();
                if on != since.is_some() { since = on.then_some(now.wall); println!("{:.2} {}", now.wall, if on { "gets in" } else { "gets out" }); }
                let sole = now.b[L_FOOT].0[2].min(now.b[R_FOOT].0[2]) - 0.085; let hip = mul(add(now.b[L_THIGH].0, now.b[R_THIGH].0), 0.5);
                for (d, p) in defs.iter().zip(&x) { let k = match d.1.kind { Kind::Cloth => 0, Kind::Tail => 1, _ => continue }; for (j, q) in p.iter().enumerate() { if q[2] - sole < low[k] && std::env::var("WHO").is_ok() && now.wall - since.unwrap_or(now.wall) > 1.5 { println!("   lowest so far: {} point {j} at {:?} from the hips, {:+.2} over the soles", d.0, sub(*q, hip).map(|v| (v * 100.0).round() as i32), q[2] - sole); } low[k] = low[k].min(q[2] - sole); wide[k] = [wide[k][0].min(q[0] - hip[0]), wide[k][1].max(q[0] - hip[0])]; } }
                if let Some(o) = &old { for ((d, p), q) in defs.iter().zip(&x).zip(o) { let k = match d.1.kind { Kind::Cloth => 0, Kind::Tail => 1, _ => continue }; for (p, q) in p.iter().zip(q) { most[k] = most[k].max(len(sub(*p, *q)) * 1e3); } } }
                if let Some(o) = &mut out { use std::io::Write as _; if on { let line = |v: V3| format!("{:.3} {:.3} {:.3}", v[0], v[1], v[2]); writeln!(o, "t {:.3}", now.wall).unwrap(); for c in &caps { writeln!(o, "c {} {} {}", line(c.a), line(c.b), c.r).unwrap(); } for (d, p) in defs.iter().zip(&x) { writeln!(o, "k {} {:?} {}", d.0, d.1.kind, p.iter().map(|q| line(*q)).collect::<Vec<_>>().join(" ")).unwrap(); } } }
                // UP=1: while she gets up, how far the skirt is from hanging round her (the hem's middle from below her hips) and how level her thighs are.
                if std::env::var("UP").is_ok() {
                    let th = thighs(&now); let h = th.iter().map(|l| { let d = sub(l.1, l.0); 0.5 * -d[2] / len(d) }).sum::<f32>();
                    let ends: Vec<V3> = defs.iter().zip(&x).filter(|d| d.0.1.kind == Kind::Cloth).map(|d| *d.1.last().unwrap()).collect();
                    if !ends.is_empty() { let m = mul(ends.iter().fold([0.0; 3], |a, b| add(a, *b)), 1.0 / ends.len() as f32); let q = now.b[PELVIS].1; let _ = q;
                        let back = ends.iter().map(|e| e[1] - hip[1]).fold(9.0, f32::min);
                        println!("up {:.3} thighs {h:.2} hem's middle ahead {:+.2} down {:+.2}, the part furthest back at {back:+.2}{}", now.wall, m[1] - hip[1], hip[2] - m[2], if on { " in it" } else { "" }); }
                }
                old = Some(x);
                if now.wall >= from && now.wall - shown >= step {
                    shown = now.wall;
                    if on { println!("{:6.2} {:4.1} s in | skirt: lowest {:+.2} sides {:+.2} {:+.2} moves {:3.0} | tail: lowest {:+.2} sides {:+.2} {:+.2} moves {:3.0}", now.wall, now.wall - since.unwrap_or(now.wall), low[0], wide[0][0], wide[0][1], most[0], low[1], wide[1][0], wide[1][1], most[1]); }
                    most = [0.0; 2]; low = [9.0; 2]; wide = [[9.0, -9.0]; 2];
                }
            }
        }
        "bench" => {
            let ts = times(&rec, "60"); let fr: Vec<(Vec<Rigid>, Vec<Capsule>, [(V3, V3); 2])> = ts.iter().map(|t| { let s = at(&rec, *t); let a = anchors(&s); let c = capsules(&s, &a); (a, c, thighs(&s)) }).collect();
            let mut s = new(); let t0 = std::time::Instant::now(); let mut sum = 0.0;
            for _ in 0..5 { for (a, c, th) in &fr { s.step(&Frame { dt: 1.0 / 60.0, moved: [0.0, 0.05, 0.0], yaw: 0.0, anchors: a, capsules: c, thighs: Some(*th), calm: 0.0, ride: 0.0, mood: Mood::Usual, down: [0.0, 0.0, -1.0], seat: None, feel: Feel::default() }); sum += s.delta(0, 3).t[0]; } }
            println!("{:.1} us per frame at 60 fps, {} chains, {} points, {} capsules ({sum:.1})", t0.elapsed().as_secs_f64() * 1e6 / (5 * fr.len()) as f64, defs.len(), defs.iter().map(|d| d.1.points.len()).sum::<usize>(), fr[0].1.len());
        }
        "mesh" => {
            use std::fmt::Write as _;
            let (from, to, n): (f64, f64, usize) = (arg[5].parse().unwrap(), arg[6].parse().unwrap(), arg[7].parse().unwrap());
            let opt = |k: &str| arg[8..].iter().find_map(|a| a.strip_prefix(k).and_then(|a| a.strip_prefix('=')).map(String::from));
            let num = |k: &str, d: f32| opt(k).map_or(d, |v| v.parse().unwrap());
            let (ride, fake) = (num("ride", 0.0), opt("speed").map(|v| v.parse::<f32>().unwrap()));
            let mood = [Mood::Usual, Mood::Happy, Mood::Restless, Mood::Low, Mood::High, Mood::Limp][num("mood", 0.0) as usize];
            // What was scanned (tops and undersides), 25 to a row, 5 cm apart (crates/holo-kit/src/shape.rs).
            let field = opt("seat").map(|p| { let v: Vec<[[f32; 2]; 5]> = std::fs::read_to_string(p).unwrap().lines().map(|l| { let z: Vec<f32> = l.split_whitespace().map(|x| x.parse().unwrap()).collect(); std::array::from_fn(|k| if z.len() < 5 && k > 3 { [f32::NAN; 2] } else if z.len() > 4 { if z[2 * k] < -8.0 { [f32::NAN; 2] } else { [z[2 * k + 1], z[2 * k]] } } else if z[k] < -8.0 { [f32::NAN; 2] } else { [if k == 3 || z[k + 1] < -8.0 { -1.0 } else { z[k] - 0.12 }, z[k]] }) }).collect(); Field::new(&v, 25, 0.05, [-0.6, -1.4]).unwrap() });
            let mut s = new(); s.tails(std::fs::read(&arg[4]).ok().and_then(|d| Tails::read(&d)));
            let (mut out, mut done, mut last, mut prev, mut most) = (String::new(), 0, None::<(f64, Snap)>, Vec::<Vec<V3>>::new(), [0f32; 5]);
            for t in times(&rec, "60") {
                let now = at(&rec, t); if now.wall < from - 4.0 || now.wall > to { continue; }
                let a = anchors(&now); let caps = capsules(&now, &a);
                let (mut moved, mut yaw, mut dt) = ([0.0; 3], 0.0, 0.0);
                if let Some((t0, l)) = &last {
                    let d: V3 = std::array::from_fn(|k| (now.p[k] - l.p[k]) as f32); moved = now.axes.map(|x| dot(d, x)); dt = (t - t0) as f32;
                    yaw = (yaw_of(&now) - yaw_of(l)).sin().atan2((yaw_of(&now) - yaw_of(l)).cos()) as f32;
                }
                if let Some(v) = fake { moved = [0.0, v * dt, 0.0]; yaw = 0.0; }
                last = Some((t, now.clone()));
                // Object space -> the vehicle's axes.
                let ob = |v: V3| now.axes.map(|x| dot(v, x)); let (sp, sx) = (ob(now.seat[0]), [ob(now.seat[1]), ob(now.seat[2]), ob(now.seat[3])]);
                let m = [[sx[0][0], sx[0][1], sx[0][2]], [sx[1][0], sx[1][1], sx[1][2]], [sx[2][0], sx[2][1], sx[2][2]]]; // rows: the vehicle's axes in hers
                let tr = m[0][0] + m[1][1] + m[2][2]; let w = (1.0 + tr).max(1e-6).sqrt() * 0.5; let q = qn([(m[2][1] - m[1][2]) / (4.0 * w), (m[0][2] - m[2][0]) / (4.0 * w), (m[1][0] - m[0][1]) / (4.0 * w), w]);
                let to_seat = Rigid { q, t: mul(rot(q, sp), -1.0) };
                let on = len(sx[0]) > 0.5; let r = if on { ride } else { 0.0 };
                let down = now.axes.map(|x| -x[2]);
                s.step(&Frame { dt, moved, yaw, anchors: &a, capsules: &caps, thighs: Some(thighs(&now)), calm: r, ride: r, mood, down, seat: field.as_ref().filter(|_| on).map(|f| (f, to_seat)), feel: Feel::default() });
                let x: Vec<Vec<V3>> = defs.iter().enumerate().map(|(i, d)| drawn(&s, i, &d.1, &a)).collect();
                if now.wall > from { for ((p, q), d) in x.iter().zip(&prev).zip(&defs) { for (p, q) in p.iter().zip(q) { let k = d.1.kind as usize; let m = len(sub(*p, *q)) * 1e3; most[k] = most[k].max(m); if m > 90.0 && k == Kind::Cloth as usize && std::env::var("JUMPS").is_ok() { println!("{:.2} s {} {m:.0}", now.wall, d.0); } } } }
                prev = x.clone();
                if now.wall >= from + (to - from) * (done as f64 + 0.5) / n as f64 && done < n {
                    done += 1; writeln!(out, "frame {:.2} {:.2}", now.wall, len(moved) / dt.max(1e-4)).unwrap();
                    writeln!(out, "seat {to_seat:?}").unwrap();
                    for (p, q) in now.b { writeln!(out, "b {} {} {} {} {} {} {}", p[0], p[1], p[2], q[0], q[1], q[2], q[3]).unwrap(); }
                    for (i, (name, d)) in defs.iter().enumerate() { for k in 0..d.points.len() - 1 { let m = s.delta(i, k); let a = &a[d.anchor]; let g = Rigid { q: qm(m.q, a.q), t: ap(&m, a.t) }; writeln!(out, "s {name} {k} {} {} {} {} {} {} {}", g.t[0], g.t[1], g.t[2], g.q[0], g.q[1], g.q[2], g.q[3]).unwrap(); } }
                }
            }
            println!("most movement in one frame, mm: hair {:.0} tail {:.0} ear {:.0} skirt {:.0} pouch {:.0}", most[Kind::Hair as usize], most[Kind::Tail as usize], most[Kind::Ear as usize], most[Kind::Cloth as usize], most[Kind::Pouch as usize]);
            std::fs::write(&arg[3], out).unwrap();
        }
        "ride" => {
            use std::fmt::Write as _;
            let (from, to): (f64, f64) = (arg[5].parse().unwrap(), arg[6].parse().unwrap()); let n: usize = arg.get(7).map_or(5, |n| n.parse().unwrap());
            let mut s = new(); s.tails(std::fs::read(&arg[4]).ok().and_then(|d| Tails::read(&d)));
            let (mut drive, mut out, mut done, mut last, mut most) = (Drive { last: None, ride: 0.0 }, String::new(), 0, None, [0f32; 2]); let mut prev: Vec<Vec<V3>> = vec![];
            for t in times(&rec, "60") {
                let now = at(&rec, t); if now.wall < from - 3.0 || now.wall > to { continue; }
                let dt = last.map_or(0.0, |l: f64| t - l) as f32; last = Some(t); drive.ride = 1.0;
                let (a, _) = drive.step(&mut s, &now, dt, 1.0);
                let x: Vec<Vec<V3>> = defs.iter().enumerate().map(|(i, d)| drawn(&s, i, &d.1, &a)).collect();
                if now.wall > from { for ((p, q), d) in x.iter().zip(&prev).zip(&defs) { for (p, q) in p.iter().zip(q) { let k = (d.1.kind == Kind::Tail) as usize; if k == 1 || d.1.kind == Kind::Cloth { let m = len(sub(*p, *q)) * 1e3; if m > most[k] { most[k] = m; } if m > 60.0 && std::env::var("JUMPS").is_ok() { println!("{:.2} s {} {m:.0} mm", now.wall, d.0); } } } } }
                prev = x.clone();
                if now.wall >= from + (to - from) * (done as f64 + 0.5) / n as f64 && done < n {
                    done += 1; writeln!(out, "pose {:.2} s|0", now.wall).unwrap();
                    for (h, k, f) in [(L_THIGH, L_CALF, L_FOOT), (R_THIGH, R_CALF, R_FOOT)] { writeln!(out, "leg {:?} {:?} {:?}", now.b[h].0, now.b[k].0, now.b[f].0).unwrap(); }
                    writeln!(out, "body {:?} {:?} {:?}", now.b[PELVIS].0, now.b[SPINE3].0, now.b[HEAD].0).unwrap();
                    for (d, x) in defs.iter().zip(&x) { match d.1.kind { Kind::Cloth => writeln!(out, "cloth {x:?}").unwrap(), Kind::Tail => writeln!(out, "tail {x:?}").unwrap(), _ => {} } }
                }
            }
            println!("most movement of a point in one frame (1/60 s), in her own axes: skirt {:.0} mm, tail {:.0} mm", most[0], most[1]);
            std::fs::write(&arg[3], out).unwrap();
        }
        "edge" => edge(&rec, &defs),
        "hard" => hard::hard(&rec, &defs, arg.get(3).map_or("", |s| s)),
        _ => panic!("run | ride | stop | turn | bench | edge | hard"),
    }
}

/// Things that must never explode or pop. Prints the largest per-frame tip movement of each case
/// relative to the anchor, next to that of an undisturbed run.
fn edge(rec: &[Snap], defs: &[(String, ChainDef)]) {
    let ts = times(rec, "60");
    let cases: [(&str, &dyn Fn(usize, &mut Frame, &mut bool)); 9] = [
        ("undisturbed", &|_, _, _| {}),
        ("dt 0 for 30 frames", &|i, f, _| if (2300..2330).contains(&i) { f.dt = 0.0; }),
        ("reset() while running", &|i, _, r| *r = i == 2300),
        ("reset() every frame, 20 frames", &|i, _, r| *r = (2300..2320).contains(&i)),
        ("dt NaN, moved NaN", &|i, f, _| if i == 2300 { f.dt = f32::NAN; f.moved = [f32::NAN; 3]; }),
        ("anchor NaN one frame", &|i, f, _| if i == 2300 { f.anchors = &[Rigid { q: [f32::NAN; 4], t: [0.0; 3] }; 3]; }),
        ("5 km jump in one frame", &|i, f, _| if i == 2300 { f.moved = [3000.0, 4000.0, 20.0]; f.yaw = 2.5; }),
        ("dt 5 s once", &|i, f, _| if i == 2300 { f.dt = 5.0; }),
        ("heading snaps by 180 deg", &|i, f, _| if i == 2300 { f.yaw = 3.14; }),
    ];
    let mut base = vec![];
    for (name, change) in cases {
        let mut s = Solver::new(defs.iter().map(|d| d.1.clone()).collect());
        let mut last: Option<Snap> = None; let mut prev: Vec<V3> = vec![]; let mut worst = vec![0f32; defs.len()]; let mut finite = true;
        for i in 2100..2700 {
            let now = at(rec, ts[i]); let a = anchors(&now); let caps = capsules(&now, &a);
            let (mut moved, mut yaw) = ([0.0; 3], 0.0);
            if let Some(l) = &last { let y = yaw_of(&now); let d: [f64; 3] = std::array::from_fn(|k| now.p[k] - l.p[k]);
                moved = [(d[0] * y.cos() + d[1] * y.sin()) as f32, (-d[0] * y.sin() + d[1] * y.cos()) as f32, d[2] as f32]; yaw = (y - yaw_of(l)) as f32; }
            last = Some(now.clone());
            let mut f = Frame { dt: 1.0 / 60.0, moved, yaw, anchors: &a, capsules: &caps, thighs: Some(thighs(&now)), calm: 0.0, ride: 0.0, mood: Mood::Usual, down: [0.0, 0.0, -1.0], seat: None, feel: Feel::default() };
            let mut reset = false; change(i, &mut f, &mut reset);
            if reset { s.reset(); }
            s.step(&f);
            // The tip in its anchor's bind frame.
            let tips: Vec<V3> = defs.iter().enumerate().map(|(c, d)| { let x = *drawn(&s, c, &d.1, &a).last().unwrap(); rot(conj(a[d.1.anchor].q), sub(x, a[d.1.anchor].t)) }).collect();
            finite &= tips.iter().flatten().all(|x| x.is_finite() && x.abs() < 3.0);
            if (2295..2400).contains(&i) { for c in 0..defs.len() { worst[c] = worst[c].max(len(sub(tips[c], prev[c]))); } }
            prev = tips;
        }
        if base.is_empty() { base = worst.clone(); }
        let pick = |k: Kind, w: &[f32]| defs.iter().zip(w).filter(|d| d.0.1.kind == k).map(|d| *d.1).fold(0.0, f32::max) * 1000.0;
        println!("{name:32} finite {finite} | tip mm per frame: tail {:.0} hair {:.0} ear {:.0} cloth {:.0}", pick(Kind::Tail, &worst), pick(Kind::Hair, &worst), pick(Kind::Ear, &worst), pick(Kind::Cloth, &worst));
    }
}
