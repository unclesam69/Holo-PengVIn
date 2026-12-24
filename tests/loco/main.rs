// Test harness for loco.rs: plays recordings of the real game skeleton through the style layer and
// writes what comes out, for measure.py, which also describes how to run both.
//
//   rustc -O --edition 2021 -o loco main.rs
//   loco run <HoloStyle.anim> <motion.f32> <out.f32> [rate=rec|N] [weight=1] [arms=1] [weights=file] [stand=SECONDS]
//   loco edge <HoloStyle.anim> <motion.f32>
//   loco bench <HoloStyle.anim> <motion.f32>
//
// out: per frame the time, the weight, the style weight on screen, then for the game's pose and the
// layer's 21 bones x (translation, quaternion). `weights`: f32 triples (time from the start, weight, arms).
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
fn input(dt: f32, velocity: V3, turn: f32, weight: f32, arms: f32) -> Input { Input { dt, velocity, turn, weight, arms, ground: 0.0 } }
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
            let mut out: Vec<u8> = Vec::new();
            for i in 0..rec.len() {
                let (dt, v, turn) = motion(&rec[i.max(1) - 1], &rec[i]);
                let (mut w, mut h) = (w, h);
                if let Some(e) = table.iter().take_while(|e| e[0] as f64 <= rec[i].t).last() { w = e[1]; h = e[2]; }
                let mut p = opt(&rec[i].b);
                l.step(&input(dt, v, turn, w, h), &mut p);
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
        _ => panic!("run, edge or bench"),
    }
}

fn edge(data: &[u8], rec: &[Snap]) {
    let mut bad = 0;
    let mut check = |name: &str, ok: bool, note: String| { println!("{} {name} {note}", if ok { "ok  " } else { "FAIL" }); bad += !ok as u32; };
    let good = |p: &[Option<Pose>]| p.iter().flatten().all(|p| p.t.iter().chain(&p.q).all(|x| x.is_finite() && x.abs() < 10.0));
    let play = |l: &mut Loco, from: usize, n: usize| { for i in from..from + n { let (dt, v, w) = motion(&rec[i - 1], &rec[i]); l.step(&input(dt, v, w, 1.0, 1.0), &mut opt(&rec[i].b)); } };
    let new = || Loco::new(data, &bind()).unwrap();
    let walk = rec.iter().enumerate().skip(1).position(|(i, _)| { let (_, v, _) = motion(&rec[i - 1], &rec[i]); v[1] > 1.4 && v[1] < 2.0 }).unwrap_or(1) + 40;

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
    println!("{}", if bad == 0 { "all good" } else { "something failed" });
    if bad > 0 { std::process::exit(1); }
}
