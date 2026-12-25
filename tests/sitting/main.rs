// Test bench for sitting.rs (she combs her tail, she dozes) and the tail's way over her lap in chains.rs, on recordings of
// her sitting on the ground (motion.f32, see tests/chains/main.rs).
//
//   rustc -O --edition 2021 -o sitting main.rs
//   sitting check <RIG,RIG,..> <TAILS|-> <motion.f32> ...     numbers for every outfit, recording and frame rate; "BAD" = over its limit
//   sitting show <RIG> <TAILS|-> <motion.f32> <out.txt> <from> <to> <n> [groom=S,S,..] [doze=S,S,..] [rate=60]
//                                                              n moments with every piece's movement, to draw her mesh with
//   sitting trace <RIG> <TAILS|-> <motion.f32> <from> <to> <step> [groom=..] [doze=..] [rate=60]
//
// LEAPS=1 says when something was too fast or too deep. (What stays over a limit: a recording that ends, or whose own head snaps
// round, in the middle of it.)
// RIG: the outfit's own chains; TAILS: HoloTail.anim. groom=20,45: wished for from second 20 to 45.
extern crate alloc;
#[path = "../../holo-sdk/crates/viper/src/chains.rs"]
#[allow(dead_code)]
mod chains;
#[path = "../../holo-sdk/crates/viper/src/loco.rs"]
#[allow(dead_code)]
mod loco;
#[path = "../../holo-sdk/crates/viper/src/sitting.rs"]
mod sitting;
use chains::*;
use loco::Pose;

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
fn ap(r: &Rigid, p: V3) -> V3 { add(rot(r.q, p), r.t) }

// ------------------------------------------------------------------------------- the recording
const PELVIS: usize = 0; const SPINE3: usize = 4; const NECK: usize = 5; const HEAD: usize = 6;
const L_UP: usize = 8; const L_FORE: usize = 9; const L_HAND: usize = 10;
const R_UP: usize = 12; const R_FORE: usize = 13; const R_HAND: usize = 14;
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
fn thighs(s: &Snap) -> [(V3, V3); 2] { [(s.b[L_THIGH].0, s.b[L_CALF].0), (s.b[R_THIGH].0, s.b[R_CALF].0)] }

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
// ----------------------------------------------------------------------------------- the frame
fn to_world(s: &Snap, p: V3) -> V3 { std::array::from_fn(|k| s.p[k] as f32 + s.axes[0][k] * p[0] + s.axes[1][k] * p[1] + s.axes[2][k] * p[2]) }
/// The drawn joints of a chain.
fn drawn(s: &Solver, c: usize, d: &ChainDef, a: &[Rigid]) -> Vec<V3> { let n = d.points.len(); (0..n).map(|i| ap(&s.delta(c, i.min(n - 2)), ap(&a[d.anchor], d.points[i]))).collect() }

/// What skin_slots.rs does each frame.
struct She { solver: Solver, sitting: sitting::Sitting, last: Option<(f64, Snap)>, began: sitting::Began }
impl She {
    fn new(defs: &[(String, ChainDef)], tails: &Option<Vec<u8>>) -> Self {
        let mut solver = Solver::new(defs.iter().map(|d| d.1.clone()).collect()); if let Some(d) = tails { solver.tails(Tails::read(d)); }
        let rest: Vec<Option<Pose>> = REST.iter().map(|r| Some(Pose { q: r.1, t: r.0 })).collect();
        She { solver, sitting: sitting::Sitting::new(&rest).unwrap(), last: None, began: Default::default() }
    }
    /// `now`: the game's pose, turned into hers.
    fn step(&mut self, t: f64, now: &mut Snap, groom: f32, doze: f32) -> Vec<Rigid> {
        let (mut moved, mut dt, mut yaw) = ([0.0; 3], 0.0, 0.0);
        if let Some((t0, l)) = &self.last { let d: V3 = std::array::from_fn(|k| (now.p[k] - l.p[k]) as f32); moved = now.axes.map(|x| dot(d, x)); dt = (t - t0) as f32; yaw = (yaw_of(now) - yaw_of(l)).sin().atan2((yaw_of(now) - yaw_of(l)).cos()) as f32; }
        self.last = Some((t, now.clone()));
        let mut pose: Vec<Option<Pose>> = now.b[..21].iter().map(|b| Some(Pose { q: b.1, t: b.0 })).collect();
        self.began = self.sitting.step(sitting::Input { dt, groom, doze, tail: self.solver.tail() }, &mut pose);
        for (b, p) in now.b.iter_mut().zip(&pose) { let p = p.unwrap(); *b = (p.t, p.q); }
        let a = anchors(now);
        self.solver.step(&Frame { dt, moved, yaw, anchors: &a, capsules: &body(now), thighs: Some(thighs(now)), calm: 0.0, ride: 0.0, mood: Mood::Usual, down: now.axes.map(|x| -x[2]), seat: None, feel: Feel { grounded: true, groom, ..Feel::default() } });
        a
    }
}
/// `groom=20,45`: from when to when.
fn spans(arg: &[String], k: &str) -> Vec<f64> { arg.iter().find_map(|a| a.strip_prefix(k)?.strip_prefix('=').map(|v| v.split(',').map(|x| x.parse().unwrap()).collect())).unwrap_or_default() }
fn wished(v: &[f64], t: f64) -> f32 { (v.iter().filter(|x| **x <= t).count() % 2) as f32 }

/// The worst of everything while she combs: see `limits` in "check". (Coming to it and leaving it: how much faster than in the game's own
/// movement, which goes on under it.) `toggles`: switched on and off at any moment.
fn measure(defs: &[(String, ChainDef)], tails: &Option<Vec<u8>>, rec: &[Snap], rate: f64, toggles: bool) -> ([f32; 15], u32) {
    let mut she = She::new(defs, tails); let (mut m, mut strokes, mut since, mut full) = ([0f32; 15], 0, 9.0f32, 0.0f32); let mut old: Option<([V3; 2], Quat, Vec<V3>)> = None; let (mut before_game, mut hands) = ([0.0, 0.0, 0.0, 1.0], [[0.0; 3]; 2]);
    let sits = |s: &Snap| s.b[PELVIS].0[2] - [L_FOOT, R_FOOT].map(|f| s.b[f].0[2]).into_iter().fold(9.0, f32::min) < 0.25;
    let (mut down, mut seed, mut next, mut on) = (0.0f32, 7u32, 0.0f32, false); let dt = 1.0 / rate as f32;
    let tail = defs.iter().position(|d| d.1.kind == Kind::Tail).unwrap();
    for i in 0..(rec.last().unwrap().t * rate) as usize {
        let t = i as f64 / rate; let mut now = at(rec, t); let game = now.clone();
        down = if sits(&game) { down + dt } else { 0.0 };
        if toggles { next -= dt; if next < 0.0 { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); next = 0.05 + 11.0 * ((seed >> 8) as f32 / 16777216.0).powi(2); on = !on; } } else { on = down > 3.0 && !(1..11).any(|k| !sits(&at(rec, t + 0.3 * k as f64))); }
        let before = she.sitting.shown()[0]; let a = she.step(t, &mut now, on as u32 as f32, 0.0);
        let w = she.sitting.shown()[0]; let going = w < before || w == 0.0; full = if she.sitting.at_it() { full + dt } else { 0.0 };
        if she.began.stroke { since = 0.0; strokes += 1; } else { since += dt; }
        let x = drawn(&she.solver, tail, &defs[tail].1, &a);
        let wrists = [L_HAND, R_HAND].map(|h| to_world(&now, now.b[h].0)); let head = now.b[HEAD].1; let turned = qm(qm(conj(now.b[SPINE3].1), now.b[HEAD].1), conj(qm(conj(qn(REST[SPINE3].1)), qn(REST[HEAD].1)))); let line: Vec<V3> = x.iter().map(|p| to_world(&now, *p)).collect();
        let worst = |m: &mut f32, v: f32| if !(v <= *m) { *m = v };
        if let (Some((h, q, l)), true) = (&old, down > 1.5) {
            let v = (0..2).map(|k| (len(sub(wrists[k], h[k])) / dt, len(sub(to_world(&game, game.b[[L_HAND, R_HAND][k]].0), hands[k])) / dt)).map(|v| if full > 0.0 { v.0 } else { v.0 - v.1 }).fold(0.0, f32::max);
            if v > if going { 3.0 } else { 1.2 } && std::env::var("LEAPS").is_ok() { println!("   {:.3} s: {v:.1} m/s at {w:.2}{}; wrists {:?} from {:?}", now.wall, if going { " (leaving)" } else { "" }, wrists.map(|p| sub(p, to_world(&now, now.b[PELVIS].0)).map(|v| (v * 100.0).round() as i32)), h.map(|p| sub(p, to_world(&now, now.b[PELVIS].0)).map(|v| (v * 100.0).round() as i32))); }
            if full > 0.0 { worst(&mut m[2], v); } else if w > 0.0 { worst(&mut m[if going { 14 } else { 3 }], v); }
            let v = angle(qm(head, conj(*q))) / dt; let own = angle(qm(game.b[HEAD].1, conj(before_game))) / dt;
            if (v - own > 90.0 || full > 0.0 && v > 80.0) && w > 0.0 && std::env::var("LEAPS").is_ok() { println!("   {:.3} s: head {v:.0} deg/s, the game's {own:.0}, at {w:.2}{}", now.wall, if going { " (leaving)" } else { "" }); }
            if w > 0.0 { worst(&mut m[if going { 12 } else { 9 }], if full > 0.0 { v } else { v - own }); }
            if she.solver.tail().is_some_and(|t| t.3 > 0.0) { worst(&mut m[11], line.iter().zip(l).map(|(p, q)| len(sub(*p, *q)) / dt).fold(0.0, f32::max)); }
        }
        old = Some((wrists, head, line)); (before_game, hands) = (game.b[HEAD].1, [L_HAND, R_HAND].map(|h| to_world(&game, game.b[h].0)));
        if w > 0.0 { worst(&mut m[8], angle(turned) * w); }
        let caps = body(&now);
        let into = |p: V3, r: f32| caps[..6].iter().chain([&caps[8], &caps[13]]).map(|c| { let ab = sub(c.b, c.a); let u = (dot(sub(p, c.a), ab) / dot(ab, ab).max(1e-9)).clamp(0.0, 1.0); c.r + r - len(sub(p, lerp(c.a, c.b, u))) }).fold(0.0, f32::max);
        // (On the way: only what isn't so in the game's own pose.)
        if w > 0.0 && full <= 0.0 { let g = body(&game); for h in [L_HAND, R_HAND] {
            let of = |s: &Snap, c: &[Capsule]| { let p = add(s.b[h].0, rot(s.b[h].1, [0.05, 0.0, 0.0])); c[..6].iter().chain([&c[8], &c[13]]).map(|c| { let ab = sub(c.b, c.a); let u = (dot(sub(p, c.a), ab) / dot(ab, ab).max(1e-9)).clamp(0.0, 1.0); c.r + 0.01 - len(sub(p, lerp(c.a, c.b, u))) }).fold(0.0, f32::max) };
            let v = of(&now, &caps) - of(&game, &g); if v > 0.02 && std::env::var("LEAPS").is_ok() { println!("   {:.3} s: hand {h} {v:.3} in her on the way, at {w:.2}{}", now.wall, if going { " (leaving)" } else { "" }); } worst(&mut m[13], v);
        } }
        if full <= 0.0 { continue; }
        let (points, thick, ..) = she.solver.tail().unwrap(); let fine = curve(&points); let works = 1 - she.sitting.holds();
        for (k, h) in [L_HAND, R_HAND].into_iter().enumerate() {
            let (at, q) = now.b[h]; let out = if k == 0 { 1.0 } else { -1.0 };
            let palm = add(at, rot(q, [0.085, 0.0, 0.020 * out]));
            let j = (0..fine.len()).min_by(|a, b| len(sub(fine[*a], palm)).total_cmp(&len(sub(fine[*b], palm)))).unwrap(); let s = j as f32 / 12.0; let c = (s as usize).min(thick.len() - 2);
            let off = len(sub(fine[j], palm)) - sitting::FUR * (thick[c] + (thick[c + 1] - thick[c]) * (s - c as f32));
            if full > 0.5 && (k != works || (0.15..1.0).contains(&since)) { worst(&mut m[0], off); worst(&mut m[1], -off); if off.abs() > 0.03 && std::env::var("LEAPS").is_ok() { println!("   {:.3} s: {} hand {off:.3} from the fur, piece {s:.1}, {since:.2} s after a stroke began", now.wall, if k == works { "combing" } else { "holding" }); } }
            worst(&mut m[4], into(now.b[h - 1].0, 0.035)); worst(&mut m[5], into(palm, 0.01));
            let r = qm(conj(now.b[h - 1].1), q); let x = rot(r, [1.0, 0.0, 0.0]);
            worst(&mut m[6], x[0].clamp(-1.0, 1.0).acos().to_degrees()); worst(&mut m[7], (2.0 * r[0].atan2(r[3])).sin().atan2((2.0 * r[0].atan2(r[3])).cos()).abs().to_degrees());
        }
        for k in 1..x.len() - 1 { let (a, b) = (sub(x[k], x[k - 1]), sub(x[k + 1], x[k])); worst(&mut m[10], (dot(a, b) / (len(a) * len(b))).clamp(-1.0, 1.0).acos().to_degrees()); }
    }
    (m, strokes)
}
/// The same while she dozes: head, degrees a second; hands from where the game has them; her face in a hand, beyond the game's own pose;
/// and how often she started up, and how far down she faced at most, degrees.
fn dozes(defs: &[(String, ChainDef)], tails: &Option<Vec<u8>>, rec: &[Snap], rate: f64) -> [f32; 5] {
    let mut she = She::new(defs, tails); let mut m = [0f32; 5]; let mut down = 0.0f32; let mut old: Option<(Quat, Quat)> = None; let dt = 1.0 / rate as f32;
    for i in 0..(rec.last().unwrap().t * rate) as usize {
        let t = i as f64 / rate; let mut now = at(rec, t); let game = now.clone();
        down = if game.b[PELVIS].0[2] - [L_FOOT, R_FOOT].map(|f| game.b[f].0[2]).into_iter().fold(9.0, f32::min) < 0.25 { down + dt } else { 0.0 };
        she.step(t, &mut now, 0.0, if down > 3.0 { 1.0 } else { 0.0 }); let w = she.sitting.shown()[1];
        if let (Some((h, g)), true) = (old, w > 0.0) { m[0] = m[0].max((angle(qm(now.b[HEAD].1, conj(h))) - angle(qm(game.b[HEAD].1, conj(g)))) / dt); }
        old = Some((now.b[HEAD].1, game.b[HEAD].1));
        if w <= 0.0 { continue; }
        let face = |s: &Snap| { let q = qm(s.b[HEAD].1, conj(qn(REST[HEAD].1))); add(s.b[HEAD].0, rot(q, [0.0, -0.06, 0.06])) };
        for h in [L_HAND, R_HAND] {
            m[1] = m[1].max(len(sub(now.b[h].0, game.b[h].0)));
            let into = |s: &Snap| (0.082 + 0.02 - len(sub(add(s.b[h].0, rot(s.b[h].1, [0.085, 0.0, 0.0])), face(s)))).max(0.0); m[2] = m[2].max(into(&now) - into(&game));
        }
        m[3] += she.began.jerk as u32 as f32; if w > 0.98 { m[4] = m[4].max((-rot(qm(now.b[HEAD].1, conj(qn(REST[HEAD].1))), [0.0, -1.0, 0.0])[2]).asin().to_degrees()); }
    }
    m
}
fn angle(q: Quat) -> f32 { 2.0 * (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt().atan2(q[3].abs()).to_degrees() }

fn main() {
    let arg: Vec<String> = std::env::args().collect();
    let read = |p: &str| rig(&std::fs::read_to_string(p).unwrap());
    let tails = std::fs::read(&arg[3]).ok();
    match arg[1].as_str() {
        "check" => {
            let outfits: Vec<(String, Vec<(String, ChainDef)>)> = arg[2].split(',').map(|p| (p.rsplit(['_', '/']).next().unwrap().trim_end_matches(".txt").into(), read(p))).collect();
            let limits = [("fur off", 0.030), ("fur in", 0.030), ("wrist m/s", 1.2), ("coming m/s", 1.2), ("elbow in", 0.02), ("hand in", 0.02), ("wrist bent", 62.0), ("wrist twist", 85.0), ("head turned", 46.0), ("head deg/s", 90.0), ("tail joint", 36.0), ("tail m/s", 2.5), ("leaving deg/s", 180.0), ("hand in on the way", 0.02), ("leaving m/s", 9.0)];
            for (name, defs) in &outfits { for path in &arg[4..] {
                let rec = load(path); let test = path.rsplit('/').nth(1).unwrap_or(path);
                for rate in [30.0, 60.0, 144.0] { let d = dozes(defs, &tails, &rec, rate); let bad = d[0] > 240.0 || d[1] > 0.01 || d[2] > 0.02;
                    println!("{name:7} {test} {rate:3} Hz dozes     : head {:.0} deg/s, hands {:.3} from the game's, face {:.3} into a hand, starts up {} times, faces {:.0} down{}", d[0], d[1], d[2], d[3], d[4], if bad { "  BAD" } else { "" });
                    for toggles in [false, true] {
                    let m = measure(defs, &tails, &rec, rate, toggles); let mut line = String::new(); let mut bad = false;
                    for (v, (n, most)) in m.0.iter().zip(limits) { let b = !(*v <= most) && !(toggles && n.ends_with("m/s") ); bad |= b; line += &format!(" {n} {v:.*}{}", if most > 20.0 { 0 } else { 3 }, if b { "!" } else { "" }); }
                    println!("{name:7} {test} {rate:3} Hz {} strokes {:2}:{line}{}", if toggles { "on and off" } else { "steady    " }, m.1, if bad { "  BAD" } else { "" });
                } }
            } }
        }
        "show" | "trace" => {
            use std::fmt::Write as _;
            let show = arg[1] == "show"; let k = if show { 6 } else { 5 };
            let (defs, rec) = (read(&arg[2]), load(&arg[4])); let (from, to, n): (f64, f64, f64) = (arg[k].parse().unwrap(), arg[k + 1].parse().unwrap(), arg[k + 2].parse().unwrap());
            let (groom, doze) = (spans(&arg, "groom"), spans(&arg, "doze")); let rate = spans(&arg, "rate").first().copied().unwrap_or(60.0);
            let mut she = She::new(&defs, &tails); let (mut out, mut done) = (String::new(), 0.0); let step = if show { (to - from) / n } else { n };
            let tail = defs.iter().position(|d| d.1.kind == Kind::Tail).unwrap();
            for i in 0..(rec.last().unwrap().t * rate) as usize {
                let t = i as f64 / rate; let mut now = at(&rec, t); if now.wall < from - 6.0 || now.wall > to { continue; }
                let (g, z) = (wished(&groom, now.wall), wished(&doze, now.wall)); let a = she.step(t, &mut now, g, z);
                if she.began.stroke && !show { println!("{:.2} stroke", now.wall); }
                if she.began.jerk && !show { println!("{:.2} starts up", now.wall); }
                if now.wall < from + step * (done + if show { 0.5 } else { 0.0 }) { continue; }
                done += 1.0;
                if !show {
                    let x = drawn(&she.solver, tail, &defs[tail].1, &a); let o = now.b[PELVIS].0; let g = |p: V3| sub(p, o).map(|v| (v * 100.0).round() as i32);
                    println!("{:.2} groom {:.2} doze {:.2} laps {:.2} | tail {:?} | hands {:?} {:?} elbows {:?} {:?} head {:?}", now.wall, she.sitting.shown()[0], she.sitting.shown()[1], she.solver.tail().map_or(0.0, |t| t.3), x.iter().map(|p| g(*p)).collect::<Vec<_>>(), g(now.b[L_HAND].0), g(now.b[R_HAND].0), g(now.b[L_FORE].0), g(now.b[R_FORE].0), g(now.b[HEAD].0));
                    continue;
                }
                writeln!(out, "frame {:.2} {:.2}", now.wall, she.sitting.shown()[0] + she.sitting.shown()[1]).unwrap();
                for (p, q) in now.b { writeln!(out, "b {} {} {} {} {} {} {}", p[0], p[1], p[2], q[0], q[1], q[2], q[3]).unwrap(); }
                // Her fingers: how much is hers, and the turn against the hand, per side, thumb or not, joint.
                for side in [1.0, -1.0] { for thumb in [false, true] { for nth in 0..3 { let k = [side * if thumb { 0.503 } else { 0.559 }, if thumb { -0.228 } else { -0.211 }, if thumb { 0.017 } else { 0.002 }]; let (w, _, q) = she.sitting.finger(nth, k); writeln!(out, "f {} {} {nth} {w} {} {} {} {}", if side > 0.0 { "L" } else { "R" }, thumb as u32, q[0], q[1], q[2], q[3]).unwrap(); } } }
                for (i, (name, d)) in defs.iter().enumerate() { for k in 0..d.points.len() - 1 { let m = she.solver.delta(i, k); let a = &a[d.anchor]; let g = Rigid { q: qm(m.q, a.q), t: ap(&m, a.t) }; writeln!(out, "s {name} {k} {} {} {} {} {} {} {}", g.t[0], g.t[1], g.t[2], g.q[0], g.q[1], g.q[2], g.q[3]).unwrap(); } }
            }
            if show { std::fs::write(&arg[5], out).unwrap(); }
        }
        _ => panic!("check | show | trace"),
    }
}
