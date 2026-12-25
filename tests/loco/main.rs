// Test harness for loco.rs: plays recordings of the real game skeleton through the style layer and
// writes what comes out, for measure.py, which also describes how to run both.
//
//   rustc -O --edition 2021 -o loco main.rs
//   loco run <HoloStyle.anim> <motion.f32> <out.f32> [rate=rec|N] [weight=1] [arms=1] [weights=file] [stand=SECONDS] [drunk=0] [play=N]
//   loco edge <HoloStyle.anim> <motion.f32>
//   loco bench <HoloStyle.anim> <motion.f32>
//   loco tipsy <HoloStyle.anim> <motion.f32>           how far and how fast she sways when she is tipsy
//   loco joins <HoloStyle.anim> <motion.f32> [each]    how fast hands and head go from one movement into the next
//
// out: per frame the time, the weight, the style weight on screen, then for the game's pose and the
// layer's 21 bones x (translation, quaternion). `play`: asks for that gesture after 2 s. `weights`: f32 triples (time from the start, weight, arms).
extern crate alloc;
#[path = "../../holo-sdk/crates/viper/src/loco.rs"]
#[allow(dead_code)]
mod loco;
use loco::*;

/// Rest pose (private/cart-test147/twin.log).
const BIND: [(V3, Quat); 21] = include!("bind.in");

#[derive(Clone, Copy)]
struct Snap { t: f64, p: [f64; 3], basis: [[f32; 3]; 3], b: [Pose; 21] }

fn load(path: &str) -> Vec<Snap> {
    let d = std::fs::read(path).expect("motion file");
    let f: Vec<f32> = d.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    let mut v: Vec<Snap> = f.chunks_exact(168).map(|r| Snap {
        t: r[0] as f64 + r[1] as f64 * 1e-6,
        p: [r[2] as f64, r[3] as f64, r[4] as f64],
        basis: std::array::from_fn(|i| std::array::from_fn(|k| r[5 + i * 3 + k])),
        b: std::array::from_fn(|i| { let o = 14 + i * 7; Pose { t: [r[o], r[o + 1], r[o + 2]], q: [r[o + 3], r[o + 4], r[o + 5], r[o + 6]] } }),
    }).collect();
    let t0 = v[0].t;
    for s in &mut v { s.t -= t0; }
    v
}

fn lerp(a: &Snap, b: &Snap, u: f64) -> Snap {
    if (0..3).map(|k| (b.p[k] - a.p[k]).powi(2)).sum::<f64>() > 4.0 { return if u < 0.5 { *a } else { *b }; }
    let w = u as f32;
    let q = |a: Quat, b: Quat| { let s = if (0..4).map(|i| a[i] * b[i]).sum::<f32>() < 0.0 { -1.0 } else { 1.0 }; let q: Quat = std::array::from_fn(|i| a[i] + (s * b[i] - a[i]) * w); let l = q.iter().map(|x| x * x).sum::<f32>().sqrt(); q.map(|x| x / l) };
    Snap {
        t: a.t + (b.t - a.t) * u,
        p: std::array::from_fn(|k| a.p[k] + (b.p[k] - a.p[k]) * u),
        basis: std::array::from_fn(|i| std::array::from_fn(|k| a.basis[i][k] + (b.basis[i][k] - a.basis[i][k]) * w)),
        b: std::array::from_fn(|k| Pose { t: std::array::from_fn(|i| a.b[k].t[i] + (b.b[k].t[i] - a.b[k].t[i]) * w), q: q(a.b[k].q, b.b[k].q) }),
    }
}

/// The recording at even times, or as it was.
fn at_rate(rec: &[Snap], rate: Option<f64>) -> Vec<Snap> {
    let Some(rate) = rate else { return rec.to_vec() };
    let mut i = 0;
    (0..(rec.last().unwrap().t * rate) as usize).map(|k| {
        let t = k as f64 / rate;
        while i + 2 < rec.len() && rec[i + 1].t <= t { i += 1; }
        lerp(&rec[i], &rec[i + 1], ((t - rec[i].t) / (rec[i + 1].t - rec[i].t).max(1e-9)).clamp(0.0, 1.0))
    }).collect()
}

/// Velocity in her own axes and turn, as the mod would work them out from two frames.
fn motion(a: &Snap, b: &Snap) -> (f32, V3, f32) {
    let dt = (b.t - a.t) as f32;
    let d: [f32; 3] = std::array::from_fn(|k| (b.p[k] - a.p[k]) as f32);
    let v = std::array::from_fn(|i| (0..3).map(|k| b.basis[i][k] * d[k]).sum::<f32>() / dt.max(1e-3));
    let (f, g) = (a.basis[1], b.basis[1]);
    (dt, v, (f[0] * g[1] - f[1] * g[0]).atan2(f[0] * g[0] + f[1] * g[1]) / dt.max(1e-3))
}

fn bind() -> Vec<Option<Pose>> { BIND.iter().map(|b| Some(Pose { t: b.0, q: b.1 })).collect() }
fn input(dt: f32, velocity: V3, turn: f32, weight: f32, arms: f32) -> Input { Input { dt, velocity, turn, weight, arms, hurry: false, drunk: 0.0 } }
fn opt(p: &[Pose; 21]) -> Vec<Option<Pose>> { p.iter().map(|p| Some(*p)).collect() }
fn far(a: &[Option<Pose>], b: &[Option<Pose>]) -> f32 {
    a.iter().zip(b).map(|(a, b)| match (a, b) { (Some(a), Some(b)) => (0..3).map(|i| (a.t[i] - b.t[i]).abs()).fold(0.0, f32::max), _ => 0.0 }).fold(0.0, f32::max)
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let data = std::fs::read(&a[1]).expect("HoloStyle.anim");
    let rec = load(&a[2]);
    let has = |k: &str| a.iter().find_map(|x| x.strip_prefix(k).map(String::from));
    match a[0].as_str() {
        "run" => {
            let rate = has("rate=").and_then(|r| r.parse().ok());
            let (w, h): (f32, f32) = (has("weight=").map_or(1.0, |x| x.parse().unwrap()), has("arms=").map_or(1.0, |x| x.parse().unwrap()));
            let table: Vec<[f32; 3]> = has("weights=").map_or(vec![], |f| std::fs::read(f).unwrap().chunks_exact(12).map(|c| std::array::from_fn(|i| f32::from_le_bytes(c[i * 4..i * 4 + 4].try_into().unwrap()))).collect());
            let mut rec = at_rate(&rec, rate);
            // `stand`: nothing but the last frame, for so long.
            if let Some(s) = has("stand=").and_then(|s| s.parse::<f64>().ok()) {
                let last = *rec.last().unwrap();
                let r = rate.unwrap_or(60.0);
                rec = (0..(s * r) as usize).map(|k| Snap { t: k as f64 / r, ..last }).collect();
            }
            let mut l = Loco::new(&data, &bind()).expect("not a clip file");
            let drunk: f32 = has("drunk=").map_or(0.0, |x| x.parse().unwrap());
            let mut wish: Option<usize> = has("play=").map(|x| x.parse().unwrap());
            let mut out: Vec<u8> = Vec::new();
            for i in 0..rec.len() {
                let (dt, v, turn) = motion(&rec[i.max(1) - 1], &rec[i]);
                let (mut w, mut h) = (w, h);
                if let Some(e) = table.iter().take_while(|e| e[0] as f64 <= rec[i].t).last() { w = e[1]; h = e[2]; }
                let mut p = opt(&rec[i].b);
                if rec[i].t > 2.0 { if let Some(n) = wish.take() { l.play(n); } }
                l.step(&Input { drunk, ..input(dt, v, turn, w, h) }, &mut p);
                let mut put = |x: f32| out.extend(x.to_le_bytes());
                put(rec[i].t as f32); put(w); put(l.shown_weight());
                for p in rec[i].b.iter().chain(p.iter().map(|p| p.as_ref().unwrap())) { p.t.iter().chain(&p.q).for_each(|x| put(*x)); }
            }
            std::fs::write(&a[3], out).unwrap();
        }
        "bench" => {
            let mut l = Loco::new(&data, &bind()).unwrap();
            let t = std::time::Instant::now();
            let mut worst = 0.0f64;
            for _ in 0..10 {
                for i in 1..rec.len() {
                    let (dt, v, turn) = motion(&rec[i - 1], &rec[i]);
                    let mut p = opt(&rec[i].b);
                    let s = std::time::Instant::now();
                    l.step(&input(dt, v, turn, 1.0, 1.0), &mut p);
                    worst = worst.max(s.elapsed().as_secs_f64());
                }
            }
            println!("{:.2} us a frame, slowest {:.1} us", t.elapsed().as_secs_f64() * 1e6 / (10 * rec.len()) as f64, worst * 1e6);
        }
        "edge" => edge(&data, &rec),
        "joins" => joins(&data, &rec, a.get(3).is_some()),
        "tipsy" => tipsy(&data, &rec),
        _ => panic!("run, edge, bench, joins or tipsy"),
    }
}

/// Standing (from the recording), gesture after gesture and with the game's own idles coming between: the fastest wrist, the
/// quickest turn of the head and of an upper arm and the hardest start or stop of a wrist, in the joins and in the clips.
fn joins(data: &[u8], rec: &[Snap], each: bool) {
    const DT: f32 = 1.0 / 60.0;
    let still = rec.iter().rposition(|s| s.t < 30.0).unwrap();
    let game = rec[still];
    // What the game does by itself now and then: a hand at the head.
    let mut idle = game;
    for (i, p) in [(12, [0.24, 0.10, 0.40]), (13, [0.30, 0.25, 0.30]), (14, [0.10, 0.22, 0.52])] { idle.b[i].t = p; }
    let turn = |a: Quat, b: Quat| 2.0 * (0..4).map(|i| a[i] * b[i]).sum::<f32>().abs().min(1.0).acos().to_degrees();
    let mut rows: Vec<(String, [f32; 4])> = Vec::new();
    let mut watch = |name: String, p: &[Vec<Option<Pose>>]| {
        let at = |k: usize, i: usize| p[k][i].unwrap();
        let mut m = [0.0f32; 4];
        for k in 2..p.len() {
            for w in [10, 14] {
                let v = |k: usize| -> V3 { std::array::from_fn(|i| (at(k, w).t[i] - at(k - 1, w).t[i]) / DT) };
                let (a, b) = (v(k - 1), v(k));
                m[0] = m[0].max(b.iter().map(|x| x * x).sum::<f32>().sqrt());
                m[3] = m[3].max((0..3).map(|i| (b[i] - a[i]).powi(2)).sum::<f32>().sqrt() / DT);
            }
            m[1] = m[1].max(turn(at(k - 1, 6).q, at(k, 6).q) / DT);
            m[2] = m[2].max([8, 12].map(|i| turn(at(k - 1, i).q, at(k, i).q) / DT).into_iter().fold(0.0, f32::max));
        }
        if std::env::var("SHOW").is_ok_and(|s| name.contains(&s)) {
            for k in 1..p.len() { let v = |w: usize| (0..3).map(|i| (at(k, w).t[i] - at(k - 1, w).t[i]).powi(2)).sum::<f32>().sqrt() / DT; println!("{name} {k:3} head {:5.0} deg/s  chest {:5.0}  left {:.2} right {:.2} m/s at {:.2?} {:.2?}", turn(at(k - 1, 6).q, at(k, 6).q) / DT, turn(at(k - 1, 4).q, at(k, 4).q) / DT, v(10), v(14), at(k, 10).t, at(k, 14).t); }
        }
        rows.push((name, m));
    };
    let names: Vec<String> = Loco::new(data, &bind()).unwrap().gestures().map(|g| g.0.to_string()).collect();
    for (g, name) in names.iter().enumerate() {
        let mut l = Loco::new(data, &bind()).unwrap();
        let mut run = |l: &mut Loco, n: usize, w: f32, from: &Snap| -> Vec<Vec<Option<Pose>>> { (0..n).map(|_| { let mut p = opt(&from.b); l.step(&input(DT, [0.0; 3], 0.0, w, 1.0), &mut p); p }).collect() };
        run(&mut l, 300, 1.0, &game);
        l.play(g);
        let into = run(&mut l, 110, 1.0, &game);
        watch(format!("into   {name}"), &into);
        let mut whole = Vec::new();
        while l.making().is_some_and(|m| m.0 == g) && whole.len() < 1500 { whole.extend(run(&mut l, 1, 1.0, &game)); }
        watch(format!("inside {name}"), &whole);
        let out = run(&mut l, 130, 1.0, &game);
        watch(format!("out of {name}"), &out);
        // Half way through it she is asked for the next one, or walks off.
        l.play(g);
        run(&mut l, 150, 1.0, &game);
        l.play((g + 5) % names.len());
        let next = run(&mut l, 150, 1.0, &game);
        watch(format!("switch {name}"), &next);
        run(&mut l, 1100, 1.0, &game);
        l.play(g);
        let mut all = run(&mut l, 150, 1.0, &game);
        let first = rec.iter().position(|s| s.t > 36.6).unwrap();
        all.drain(..145);
        for i in first..first + 100 { let (dt, v, turn) = motion(&rec[i - 1], &rec[i]); let mut p = opt(&rec[i].b); l.step(&input(dt, v, turn, 1.0, 1.0), &mut p); all.push(p); }
        watch(format!("walk   {name}"), &all);
        run(&mut l, 400, 1.0, &game);
        // Half way through it the game begins something of its own, and ends it.
        l.play(g);
        run(&mut l, 150, 1.0, &game);
        let gone = run(&mut l, 60, 0.0, &game);
        watch(format!("broken {name}"), &gone);
        let back = run(&mut l, 90, 1.0, &game);
        watch(format!("back   {name}"), &back);
    }
    println!("                                             wrist m/s  head deg/s  upper arm deg/s  wrist m/s2");
    let kinds = ["into", "inside", "out of", "switch", "walk", "broken", "back"];
    for k in kinds {
        let of: Vec<_> = rows.iter().filter(|r| r.0.starts_with(k)).collect();
        let most: [f32; 4] = std::array::from_fn(|i| of.iter().map(|r| r.1[i]).fold(0.0, f32::max));
        println!("{k:42} {:8.2} {:10.0} {:14.0} {:14.1}", most[0], most[1], most[2], most[3]);
        if each { for r in of { println!("   {:39} {:8.2} {:10.0} {:14.0} {:14.1}", r.0, r.1[0], r.1[1], r.1[2], r.1[3]); } }
    }
}

/// What being tipsy adds: she is played twice at once, with and without, and the one is measured against the other.
/// (hips, chest, head, wrists), each by how far and how fast: m and m/s, degrees and degrees/s.
struct Drift { hz: f32, was: Option<[(V3, V3); 4]>, wrists: [V3; 2] }
impl Drift {
    fn new(hz: f32) -> Self { Self { hz, was: None, wrists: [[0.0; 3]; 2] } }
    /// Hips, chest and head: where they are and how fast they go; the faster wrist.
    fn step(&mut self, with: &[Option<Pose>], without: &[Option<Pose>]) -> ([(f32, f32); 3], f32) {
        let at = |i: usize| (with[i].unwrap(), without[i].unwrap());
        let len = |v: V3| v.iter().map(|x| x * x).sum::<f32>().sqrt();
        let apart = |i: usize| { let (a, b) = at(i); std::array::from_fn(|k| a.t[k] - b.t[k]) };
        // (Axis times angle, degrees.)
        let turned = |i: usize| -> V3 {
            let (a, b) = at(i);
            let (a, b) = (a.q, [-b.q[0], -b.q[1], -b.q[2], b.q[3]]);
            let q = [a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1], a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0], a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3], a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2]];
            let s = if q[3] < 0.0 { -2.0f32 } else { 2.0 };
            std::array::from_fn(|k| (s * q[k]).to_degrees())
        };
        let now = [(apart(0), turned(0)), (apart(4), turned(4)), (apart(6), turned(6)), (apart(10), apart(14))];
        let was = self.was.replace(now).unwrap_or(now);
        let rate = |a: V3, b: V3| len(std::array::from_fn(|k| a[k] - b[k])) * self.hz;
        self.wrists = [now[3].0, now[3].1];
        ([(len(now[0].0), rate(now[0].0, was[0].0)), (len(now[1].1), rate(now[1].1, was[1].1)), (len(now[2].1), rate(now[2].1, was[2].1))], rate(now[3].0, was[3].0).max(rate(now[3].1, was[3].1)))
    }
}

/// Standing for ten minutes, and the recording's walking and running over and over.
fn tipsy(data: &[u8], rec: &[Snap]) {
    const HZ: f32 = 60.0;
    let still = rec[rec.iter().rposition(|s| s.t < 30.0).unwrap()];
    let even: Vec<Snap> = at_rate(rec, Some(HZ as f64)).into_iter().filter(|s| s.t > 36.5).collect();
    println!("                 hips cm       chest deg     head deg     hips cm/s  chest deg/s  head deg/s  wrist m/s");
    println!("                 often most    often most    often most   (the fastest)");
    for drunk in [1.0f32, 0.5] {
        let mut rows: Vec<(&str, Vec<([(f32, f32); 3], f32)>)> = vec![("standing", vec![]), ("walking", vec![]), ("running", vec![])];
        for part in 0..2 {
            let (mut a, mut b, mut d) = (Loco::new(data, &bind()).unwrap(), Loco::new(data, &bind()).unwrap(), Drift::new(HZ));
            let n = if part == 0 { 600 * HZ as usize } else { even.len() * 12 };
            for k in 0..n {
                let (s, (dt, v, turn)) = if part == 0 { (&still, (1.0 / HZ, [0.0; 3], 0.0)) } else { let i = (k % even.len()).max(1); (&even[i], motion(&even[i - 1], &even[i])) };
                let (mut p, mut q) = (opt(&s.b), opt(&s.b));
                a.step(&Input { drunk, ..input(dt, v, turn, 1.0, 1.0) }, &mut p);
                b.step(&input(dt, v, turn, 1.0, 1.0), &mut q);
                let m = d.step(&p, &q);
                if k < 5 * HZ as usize || (part == 1 && k % even.len() < HZ as usize) { continue; }
                let fast = (v[0] * v[0] + v[1] * v[1]).sqrt();
                let row = if part == 0 { 0 } else if fast > 0.8 && fast < 2.0 { 1 } else if fast > 3.0 { 2 } else { continue };
                rows[row].1.push(m);
            }
        }
        for (name, m) in rows.iter().filter(|r| !r.1.is_empty()) {
            let most = |f: &dyn Fn(&([(f32, f32); 3], f32)) -> f32| m.iter().map(f).fold(0.0, f32::max);
            // (Often: one moment in twenty it is more.)
            let often = |i: usize| { let mut v: Vec<f32> = m.iter().map(|x| x.0[i].0).collect(); v.sort_by(f32::total_cmp); v[v.len() * 19 / 20] };
            let far = [0, 1, 2].map(|i| (often(i) * if i == 0 { 100.0 } else { 1.0 }, most(&|x| x.0[i].0) * if i == 0 { 100.0 } else { 1.0 }));
            println!("{drunk:.1} {name:9} {:8.1} {:5.1} {:8.1} {:5.1} {:8.1} {:5.1} {:10.1} {:10.0} {:11.0} {:11.2}   ({:.0} s)", far[0].0, far[0].1, far[1].0, far[1].1, far[2].0, far[2].1,
                100.0 * most(&|x| x.0[0].1), most(&|x| x.0[1].1), most(&|x| x.0[2].1), most(&|x| x.1), m.len() as f32 / HZ);
        }
    }
}

fn tipsy_edge(data: &[u8], rec: &[Snap], check: &mut dyn FnMut(&str, bool, String)) {
    let new = || Loco::new(data, &bind()).unwrap();
    let good = |p: &[Option<Pose>]| p.iter().flatten().all(|p| p.t.iter().chain(&p.q).all(|x| x.is_finite() && x.abs() < 10.0));
    let gap = |a: V3, b: V3| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
    let still = rec[rec.iter().rposition(|s| s.t < 30.0).unwrap()];
    let even = |hz: f64| -> Vec<Snap> { at_rate(rec, Some(hz)).into_iter().filter(|s| s.t > 24.0 && s.t < 75.0).collect() };

    // Not tipsy at all, not a number, or sober again: the old result to the bit, through the whole recording.
    let (mut a, mut b, mut c, mut same) = (new(), new(), new(), [true; 3]);
    let shot = |l: &mut Loco, i: usize, drunk: f32| { let (dt, v, w) = motion(&rec[i - 1], &rec[i]); let mut p = opt(&rec[i].b); l.step(&Input { drunk, ..input(dt, v, w, 1.0, 1.0) }, &mut p); p };
    let half = rec.iter().position(|s| s.t > rec.last().unwrap().t * 0.5).unwrap();
    for i in 1..rec.len() {
        let was = shot(&mut a, i, 0.0);
        same[0] &= was == shot(&mut b, i, if i % 2 == 0 { f32::NAN } else { -3.0 });
        let p = shot(&mut c, i, if i < half - 200 { 1.0 } else { 0.0 });
        // (How low the hips are for the legs to reach dies away; that is all there is left.)
        if i >= half { same[1] &= far(&was, &p) < if i < half + 600 { 1.0e-2 } else { 1.0e-6 }; }
        same[2] &= good(&p);
    }
    check("not tipsy, or NaN", same[0], String::new());
    check("sober again", same[1] && same[2], String::new());

    // Tipsy from one frame to the next, and flickering, and broken numbers: it comes and goes slowly all the same.
    for (name, how) in [("tipsy at once and not at all at once", 0), ("tipsiness flickering", 1), ("tipsiness NaN, infinite, huge", 2)] {
        let (mut a, mut b, mut d, mut most, mut feet, mut fine) = (new(), new(), Drift::new(60.0), [0.0f32; 4], 0.0f32, true);
        for (k, s) in even(60.0).windows(2).enumerate() {
            let (dt, v, turn) = motion(&s[0], &s[1]);
            let drunk = match how { 0 => (k / 170 % 2) as f32, 1 => (k % 2) as f32, _ => [f32::NAN, f32::INFINITY, 1.0e30, 1.0, -f32::INFINITY][k % 5] };
            let (mut p, mut q) = (opt(&s[1].b), opt(&s[1].b));
            a.step(&Input { drunk, ..input(dt, v, turn, 1.0, 1.0) }, &mut p);
            b.step(&input(dt, v, turn, 1.0, 1.0), &mut q);
            fine &= good(&p);
            let m = d.step(&p, &q);
            for (x, y) in most.iter_mut().zip([m.0[0].1, m.0[1].1, m.0[2].1, m.1]) { *x = x.max(y); }
            for i in [17, 20] { feet = feet.max(gap(p[i].unwrap().t, s[1].b[i].t)); }
        }
        check(name, fine && feet < 1e-5 && most[0] < 0.35 && most[1] < 40.0 && most[2] < 60.0 && most[3] < 1.2, format!("(hips {:.0} cm/s, chest {:.0} and head {:.0} deg/s, wrists {:.2} m/s; feet off by {:.4} mm)", most[0] * 100.0, most[1], most[2], most[3], feet * 1e3));
    }

    // Something in her hands: they end exactly where the game has them, however she sways.
    let (mut l, mut hands, mut turned, mut first) = (new(), 0.0f32, 0.0f32, 0);
    // (And no arm gets longer for it than sober: from shoulder blade to shoulder, and from elbow to hand.)
    let (mut sober, mut long) = (new(), [[0.0f32; 2]; 2]);
    for (k, s) in even(60.0).windows(2).enumerate() {
        let (dt, v, turn) = motion(&s[0], &s[1]);
        let mut p = opt(&s[1].b);
        l.step(&Input { drunk: 1.0, ..input(dt, v, turn, 1.0, 0.0) }, &mut p);
        let mut q = opt(&s[1].b);
        sober.step(&input(dt, v, turn, 1.0, 0.0), &mut q);
        // (Her hands are given back within a second and a bit.)
        if k < 90 { first = k; continue; }
        for (p, m) in [&p, &q].into_iter().zip(&mut long) {
            for (j, a, b) in [(0, 7, 8), (0, 11, 12), (1, 9, 10), (1, 13, 14)] { m[j] = m[j].max(gap(p[a].unwrap().t, p[b].unwrap().t) - gap(s[1].b[a].t, s[1].b[b].t)); }
        }
        for i in [10, 14] { let (p, g) = (p[i].unwrap(), s[1].b[i]); hands = hands.max(gap(p.t, g.t)); turned = turned.max((0..4).map(|j| (p.q[j].abs() - g.q[j].abs()).abs()).fold(0.0, f32::max)); }
    }
    check("tipsy with bound hands", first > 0 && hands < 1e-5 && turned < 1e-3, format!("(hands off by {:.4} mm; shoulders reach {:.0} mm further, sober {:.0}, forearms {:.0} mm longer, sober {:.0})", hands * 1e3, long[0][0] * 1e3, long[1][0] * 1e3, long[0][1] * 1e3, long[1][1] * 1e3));

    // Frames of 1 ms and of 250 ms, a pause and a hitch.
    for hz in [1000.0, 4.0] {
        let (mut l, mut fine, mut feet) = (new(), true, 0.0f32);
        for s in even(hz).windows(2) {
            let (dt, v, turn) = motion(&s[0], &s[1]);
            let mut p = opt(&s[1].b);
            l.step(&Input { drunk: 1.0, ..input(dt, v, turn, 1.0, 1.0) }, &mut p);
            fine &= good(&p);
            for i in [17, 20] { feet = feet.max(gap(p[i].unwrap().t, s[1].b[i].t)); }
        }
        check("tipsy", fine && feet < 1e-5, format!("with frames of {} ms (feet off by {:.4} mm)", 1000.0 / hz, feet * 1e3));
    }
    for dt in [0.0, -0.5, 2.0, 1.0e9] {
        let mut l = new();
        let mut go = |dt: f32| { let mut p = opt(&still.b); l.step(&Input { drunk: 1.0, ..input(dt, [0.0; 3], 0.0, 1.0, 1.0) }, &mut p); p };
        let mut was = go(0.016);
        for _ in 0..700 { was = go(0.016); }
        let p = go(dt);
        let next = go(0.016);
        let j = far(&was, &p).max(far(&p, &next));
        check("tipsy", good(&p) && j < 0.06, format!("and a frame of {dt} s (moves {:.1} mm)", j * 1e3));
    }

    // The same way at any frame rate: what it adds to standing and to walking, looked at every half second. (Her hands
    // also depend on where in a passage she is just then, which goes by whole frames, with and without this.)
    for (name, walks) in [("standing", false), ("walking", true)] {
        let path = |hz: f64| -> Vec<([V3; 5], [V3; 2])> {
            let (mut a, mut b, mut d, mut out) = (new(), new(), Drift::new(hz as f32), Vec::new());
            let rec: Vec<Snap> = if walks { even(hz).into_iter().filter(|s| s.t > 37.0).collect() } else { (0..(120.0 * hz) as usize).map(|k| Snap { t: k as f64 / hz, ..still }).collect() };
            for (k, s) in rec.windows(2).enumerate() {
                let (dt, v, turn) = if walks { motion(&s[0], &s[1]) } else { (1.0 / hz as f32, [0.0; 3], 0.0) };
                let (mut p, mut q) = (opt(&s[1].b), opt(&s[1].b));
                a.step(&Input { drunk: 1.0, ..input(dt, v, turn, 1.0, 1.0) }, &mut p);
                b.step(&input(dt, v, turn, 1.0, 1.0), &mut q);
                d.step(&p, &q);
                let w = d.was.unwrap();
                if (k + 1) % (hz * 0.5) as usize == 0 { out.push(([w[0].0, w[1].1, w[2].1, w[3].0, w[3].1], [q[10].unwrap().t, q[14].unwrap().t])); }
            }
            out
        };
        let (a, b, c) = (path(60.0), path(30.0), path(144.0));
        let n = a.len().min(b.len()).min(c.len());
        let most = |f: &dyn Fn(usize, &[([V3; 5], [V3; 2])]) -> f32| (0..n).map(|k| f(k, &b).max(f(k, &c))).fold(0.0, f32::max);
        let m: Vec<f32> = (0..5).map(|i| most(&|k, x| gap(a[k].0[i], x[k].0[i]))).collect();
        let sober = most(&|k, x| gap(a[k].1[0], x[k].1[0]).max(gap(a[k].1[1], x[k].1[1])));
        check("tipsy at 30, 60 and 144 Hz", n > 60 && m[0] < 0.003 && m[1].max(m[2]) < if walks { 0.6 } else { 0.1 } && m[3].max(m[4]) < 0.25 * sober + 0.005,
            format!("{name}: apart by at most {:.1} mm at the hips, {:.2} deg chest, {:.2} deg head, {:.1} mm at the hands (sober those are {:.0} mm apart already)", m[0] * 1e3, m[1], m[2], m[3].max(m[4]) * 1e3, sober * 1e3));
    }

    // Nothing hops: how fast the hips and the head change their speed (second differences), walking and running, with and without.
    let mut hop = [[0.0f32; 2]; 2];
    for (k, drunk) in [0.0, 1.0].into_iter().enumerate() {
        let (mut l, mut last) = (new(), [still.b; 2]);
        for (n, s) in even(60.0).windows(2).enumerate() {
            let (dt, v, turn) = motion(&s[0], &s[1]);
            let mut p = opt(&s[1].b);
            l.step(&Input { drunk, ..input(dt, v, turn, 1.0, 1.0) }, &mut p);
            let p: [Pose; 21] = std::array::from_fn(|i| p[i].unwrap());
            if n > 60 { for (j, i) in [0, 6].into_iter().enumerate() { hop[k][j] = hop[k][j].max((0..3).map(|a| (p[i].t[a] - 2.0 * last[1][i].t[a] + last[0][i].t[a]).abs()).fold(0.0, f32::max) * 1e3); } }
            last = [last[1], p];
        }
    }
    check("tipsy does not hop", hop[1][0] < hop[0][0] * 1.25 && hop[1][1] < hop[0][1] * 1.25, format!("(hips change speed by at most {:.2} mm a frame, sober {:.2}; head {:.2}, sober {:.2})", hop[1][0], hop[0][0], hop[1][1], hop[0][1]));
}

fn edge(data: &[u8], rec: &[Snap]) {
    let mut bad = 0;
    let mut check = |name: &str, ok: bool, note: String| { println!("{} {name} {note}", if ok { "ok  " } else { "FAIL" }); bad += !ok as u32; };
    let good = |p: &[Option<Pose>]| p.iter().flatten().all(|p| p.t.iter().chain(&p.q).all(|x| x.is_finite() && x.abs() < 10.0));
    let play = |l: &mut Loco, from: usize, n: usize| { for i in from..from + n { let (dt, v, w) = motion(&rec[i - 1], &rec[i]); l.step(&input(dt, v, w, 1.0, 1.0), &mut opt(&rec[i].b)); } };
    let new = || Loco::new(data, &bind()).unwrap();
    let walk = rec.iter().enumerate().skip(1).position(|(i, _)| { let (_, v, _) = motion(&rec[i - 1], &rec[i]); v[1] > 1.4 && v[1] < 2.0 }).unwrap_or(1) + 40;

    // Hands high up when the game takes over: they used to come down at 11 m/s.
    let still = rec[rec.iter().rposition(|s| s.t < 30.0).unwrap()];
    for hurry in [false, true] {
        let mut l = new();
        let mut worst = 0.0f32;
        let mut last: Option<[V3; 2]> = None;
        let nth = l.gestures().position(|g| g.0 == "Stretch");
        for k in 0..560 {
            if k == 300 { if let Some(n) = nth { l.play(n); } }
            let mut p = opt(&still.b);
            l.step(&Input { hurry: hurry && k >= 470, ..input(1.0 / 60.0, [0.0; 3], 0.0, if k < 470 { 1.0 } else { 0.0 }, 1.0) }, &mut p);
            let now = [10, 14].map(|i| p[i].unwrap().t);
            if let (Some(w), true) = (last, k >= 470) { for (a, b) in w.iter().zip(&now) { worst = worst.max((0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt() * 60.0); } }
            last = Some(now);
        }
        check(if hurry { "given back in a hurry" } else { "given back gently" }, nth.is_none() || if hurry { worst > 4.0 } else { worst < 3.0 }, format!("(hands at most {worst:.1} m/s)"));
    }

    // Files that are not one, or cut short.
    check("broken files", Loco::new(b"", &bind()).is_none() && Loco::new(b"HLOC", &bind()).is_none() && (0..400).all(|k| Loco::new(&data[..data.len() * k / 400], &bind()).is_none()), String::new());
    let mut junk = data.to_vec();
    let mut x = 12345u32;
    let mut lived = 0;
    for _ in 0..300 {
        for _ in 0..20 { x ^= x << 13; x ^= x >> 17; x ^= x << 5; let k = 4 + x as usize % (junk.len() - 4); junk[k] = (x >> 24) as u8; }
        if let Some(mut l) = Loco::new(&junk, &bind()) { let mut p = opt(&rec[walk].b); for _ in 0..5 { l.step(&input(0.016, [0.0, 1.6, 0.0], 0.0, 1.0, 1.0), &mut p); } lived += 1; assert!(good(&p)); }
    }
    check("files with random damage", true, format!("({lived} of 300 still loaded)"));

    // Bones missing for good.
    let mut fine = true;
    for k in 0..21 {
        let mut b = bind(); b[k] = None;
        let l = Loco::new(data, &b);
        let needed = [0, 4, 15, 16, 17, 18, 19, 20].contains(&k);
        if l.is_none() != needed { fine = false; println!("     without {}: {}", BONES[k], l.is_some()); }
        if let Some(mut l) = l {
            for i in walk..walk + 200 {
                let (dt, v, w) = motion(&rec[i - 1], &rec[i]);
                let mut p = opt(&rec[i].b); p[k] = None;
                l.step(&input(dt, v, w, 1.0, 1.0), &mut p);
                fine &= good(&p) && p[k].is_none();
            }
            fine &= l.shown_weight() == 1.0;
        }
    }
    check("a missing bone", fine, String::new());
    // ... or for a frame.
    let mut l = new(); play(&mut l, walk, 100);
    let mut p = opt(&rec[walk + 100].b); p[16] = None; let was = p.clone();
    l.step(&input(0.016, [0.0, 1.6, 0.0], 0.0, 1.0, 1.0), &mut p);
    check("a bone gone for a frame leaves the pose alone", far(&p, &was) == 0.0, String::new());

    // Broken numbers.
    let mut fine = true;
    for v in [f32::NAN, f32::INFINITY, -f32::INFINITY, 1e30] {
        for case in 0..6 {
            let mut l = new(); play(&mut l, walk, 60);
            let mut p = opt(&rec[walk + 60].b);
            let mut i = input(0.016, [0.0, 1.6, 0.0], 0.0, 1.0, 1.0);
            match case { 0 => i.dt = v, 1 => i.velocity = [v; 3], 2 => i.turn = v, 3 => i.weight = v, 4 => i.arms = v, _ => p[8].as_mut().unwrap().q[1] = v }
            l.step(&i, &mut p);
            let mut q = opt(&rec[walk + 61].b);
            l.step(&input(0.016, [0.0, 1.6, 0.0], 0.0, 1.0, 1.0), &mut q);
            if !good(&q) || (case < 5 && !good(&p)) { fine = false; println!("     {v} in case {case}"); }
        }
    }
    check("NaN and infinity", fine, String::new());

    // Weight 0 is the game's pose to the bit.
    let mut l = new();
    let mut worst = 0.0f32;
    for i in 1..rec.len() { let (dt, v, w) = motion(&rec[i - 1], &rec[i]); let mut p = opt(&rec[i].b); let was = p.clone(); l.step(&input(dt, v, w, 0.0, 1.0), &mut p); worst = worst.max(if p == was { 0.0 } else { 1.0 }); }
    check("weight 0 changes nothing", worst == 0.0, String::new());

    // A hitch, a pause and a teleport in the middle of a walk: what the layer adds must not jump.
    for (name, dt, v) in [("a frame of 2 s", 2.0, [0.0, 1.6, 0.0]), ("a frame of 0 s", 0.0, [0.0, 0.0, 0.0]), ("a negative frame", -0.5, [0.0, 1.6, 0.0]), ("a teleport", 0.016, [-9000.0, 40000.0, 200.0])] {
        let mut l = new(); play(&mut l, walk, 120);
        let s = &rec[walk + 119].b;
        let mut a = opt(s); l.step(&input(0.016, [0.0, 1.6, 0.0], 0.0, 1.0, 1.0), &mut a);
        let mut b = opt(s); l.step(&input(dt, v, 0.0, 1.0, 1.0), &mut b);
        let mut c = opt(s); l.step(&input(0.016, [0.0, 1.6, 0.0], 0.0, 1.0, 1.0), &mut c);
        let j = far(&a, &b).max(far(&b, &c));
        check(name, good(&b) && good(&c) && j < 0.06, format!("(moves {:.1} mm)", j * 1e3));
    }
    // Standing for five minutes: nothing hops when one passage leads into the next (second differences),
    // at any frame rate.
    let still = &rec[rec.len() - 1].b;
    for hz in [30.0f32, 60.0, 144.0] {
        let (mut l, mut last, mut hop) = (new(), [*still; 2], 0.0f32);
        for k in 0..(300.0 * hz) as usize {
            let mut p = opt(still);
            l.step(&input(1.0 / hz, [0.0; 3], 0.0, 1.0, 1.0), &mut p);
            let p: [Pose; 21] = std::array::from_fn(|k| p[k].unwrap());
            if k > hz as usize { hop = hop.max((0..3).map(|a| (p[0].t[a] - 2.0 * last[1][0].t[a] + last[0][0].t[a]).abs()).fold(0.0, f32::max)); }
            last = [last[1], p];
        }
        // (At a constant speed-up this goes with the square of the frame time.)
        check("standing", hop < 0.004 * (60.0 / hz).max(1.0).powi(2), format!("at {hz} Hz (the hips change speed by at most {:.2} mm a frame)", hop * 1e3));
    }
    // Frames of 1 ms and of 250 ms, and the weight on and off every frame, through the whole recording.
    for (name, rate, flick) in [("1 ms frames", 1000.0, false), ("250 ms frames", 4.0, false), ("weight flickering", 60.0, true)] {
        let even: Vec<Snap> = at_rate(rec, Some(rate)).into_iter().filter(|s| s.t > 24.0 && s.t < 75.0).collect();
        let (mut l, mut off, mut fine) = (new(), 0.0f32, true);
        for i in 1..even.len() {
            let (dt, v, turn) = motion(&even[i - 1], &even[i]);
            let mut p = opt(&even[i].b);
            let w = if flick { (i % 2) as f32 } else { 1.0 };
            l.step(&input(dt, v, turn, w, w), &mut p);
            fine &= good(&p);
            for k in [17, 20] { off = off.max((0..3).map(|a| (p[k].unwrap().t[a] - even[i].b[k].t[a]).abs()).fold(0.0, f32::max)); }
        }
        check(name, fine && off < 1e-5, format!("(feet off by {:.4} mm)", off * 1e3));
    }
    // Weight and arms switched hard at random all through: feet and (arms 0) hands exact, nothing turns
    // much faster than in the game.
    let even = at_rate(rec, Some(60.0));
    let even: Vec<Snap> = even.into_iter().filter(|s| s.t > 24.0).collect();
    let angle = |a: Quat, b: Quat| (0..4).map(|i| a[i] * b[i]).sum::<f32>().abs().min(1.0).acos().to_degrees() * 2.0;
    let (mut l, mut w, mut h, mut until, mut last) = (new(), 1.0, 1.0, 0.0, even[0].b);
    let (mut feet, mut ours, mut games) = (0.0f32, 0.0f32, 0.0f32);
    for i in 1..even.len() {
        if even[i].t > until { x ^= x << 13; x ^= x >> 17; x ^= x << 5; until = even[i].t + 0.1 + (x >> 8 & 1023) as f64 * 0.0014; w = (x >> 20 & 1) as f32; h = (x >> 21 & 1) as f32; }
        let (dt, v, turn) = motion(&even[i - 1], &even[i]);
        let mut p = opt(&even[i].b);
        l.step(&input(dt, v, turn, w, h), &mut p);
        let p: [Pose; 21] = std::array::from_fn(|k| p[k].unwrap());
        for k in [17, 20] { feet = feet.max((0..3).map(|a| (p[k].t[a] - even[i].b[k].t[a]).abs()).fold(0.0, f32::max)); }
        for k in 0..21 { ours = ours.max(angle(p[k].q, last[k].q)); games = games.max(angle(even[i].b[k].q, even[i - 1].b[k].q)); }
        last = p;
    }
    check("random switching", feet < 1e-5 && ours < 1.3 * games, format!("(feet off by {:.4} mm; turns at most {ours:.1} deg a frame, the game's pose {games:.1})", feet * 1e3));
    tipsy_edge(data, rec, &mut check);
    println!("{}", if bad == 0 { "all good" } else { "something failed" });
    if bad > 0 { std::process::exit(1); }
}
