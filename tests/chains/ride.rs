// Draws nothing itself: writes where skirt, tail and legs are when she rides, for ride.py.
//   rustc -O --edition 2021 -o ride ride.rs && ./ride [HoloTail.anim] > ride.txt
extern crate alloc;
#[allow(dead_code)]
#[path = "../../holo-sdk/crates/viper/src/chains.rs"]
mod chains;
use chains::*;

fn main() {
    let speed: f32 = std::env::args().nth(2).map_or(9.0, |v| v.parse().unwrap());
    let tail = std::env::args().nth(1).and_then(|p| std::fs::read(p).ok()).and_then(|d| Tails::read(&d));
    // HoloDress, facing +Y, hips at 0.89 m: eight skirt columns, a tail.
    let mut defs: Vec<ChainDef> = (0..8usize).map(|i| {
        let a = (i as f32 * 45.0).to_radians();
        let (s, c) = (a.sin(), a.cos());
        ChainDef { kind: Kind::Cloth, anchor: 0, second: None, radius: vec![0.012; 6], side: [Some((i + 7) % 8), Some((i + 1) % 8)],
            points: (0..6).map(|k| { let t = k as f32 / 5.0; let r = 0.13 + 0.21 * t; [s * r * 1.1, c * r, 0.93 - 0.69 * t] }).collect() }
    }).collect();
    defs.push(ChainDef { kind: Kind::Tail, anchor: 0, second: None, side: [None; 2], radius: vec![0.04, 0.051, 0.085, 0.092, 0.095, 0.088, 0.068, 0.041, 0.028],
        points: (0..9).map(|k| { let t = k as f32 / 8.0; [0.0, -0.09 - 0.45 * t.sqrt(), 0.92 - 0.62 * t] }).collect() });
    // name, forward lean, hips, then per side (her right first) knee and ankle; the bicycle pedals.
    let poses: [(&str, f32, [V3; 4], f32); 4] = [
        ("sport bike", 38.0, [[0.20, 0.36, 0.66], [0.16, -0.02, 0.36], [-0.20, 0.36, 0.66], [-0.16, -0.02, 0.36]], 0.0),
        ("cruiser", 5.0, [[0.24, 0.38, 0.78], [0.24, 0.55, 0.40], [-0.24, 0.38, 0.78], [-0.24, 0.55, 0.40]], 0.0),
        ("bicycle", 25.0, [[0.12, 0.33, 0.68], [0.12, 0.15, 0.30], [-0.12, 0.33, 0.68], [-0.12, 0.15, 0.30]], 1.2),
        ("standing", 0.0, [[0.12, 0.01, 0.48], [0.12, -0.03, 0.10], [-0.12, 0.01, 0.48], [-0.12, -0.03, 0.10]], 0.0),
    ];
    for (name, lean, j, pedal) in poses {
        let mut s = Solver::new(defs.clone());
        s.tails(tail.as_ref().map(|_| ()).and_then(|_| std::env::args().nth(1)).and_then(|p| std::fs::read(p).ok()).and_then(|d| Tails::read(&d)));
        let ride = if name == "standing" { 0.0 } else { 1.0 };
        for n in 0..420 {
            let t = n as f32 / 60.0;
            let a = -(lean.to_radians());
            let q = [(a * 0.5).sin(), 0.0, 0.0, (a * 0.5).cos()];
            // about the hips' middle
            let h = [0.0, 0.0, 0.89];
            let (c, sn) = (a.cos(), a.sin());
            let turned = [h[0], h[1] * c - h[2] * sn, h[1] * sn + h[2] * c];
            let anchor = Rigid { q, t: [h[0] - turned[0], h[1] - turned[1], h[2] - turned[2]] };
            let up = |i: usize| { let w = std::f32::consts::TAU * pedal * t + if i == 0 { 0.0 } else { std::f32::consts::PI }; if pedal > 0.0 { (0.16 * w.sin(), 0.08 * w.cos()) } else { (0.0, 0.0) } };
            let leg = |i: usize| { let (z, y) = up(i); let k = j[2 * i]; let f = j[2 * i + 1]; ([if i == 0 { 0.09 } else { -0.09 }, 0.0, 0.89], [k[0], k[1] - y * 0.3, k[2] + z * 0.9], [f[0], f[1] + y, f[2] + z]) };
            let l = [leg(0), leg(1)];
            let caps: Vec<Capsule> = l.iter().flat_map(|&(h, k, f)| [Capsule { a: h, b: k, r: 0.075 }, Capsule { a: k, b: f, r: 0.05 }]).collect();
            s.step(&Frame { dt: 1.0 / 60.0, moved: [0.0, if ride > 0.0 { speed / 60.0 } else { 0.0 }, 0.0], yaw: 0.0, anchors: &[anchor], capsules: &caps, thighs: Some([(l[1].0, l[1].1), (l[0].0, l[0].1)]), calm: ride, ride, mood: Mood::Usual, down: [0.0, 0.0, -1.0], seat: None, feel: Feel::default() });
            if [240, 252, 264, 276, 419].contains(&n) {
                println!("pose {name}|{t:.2}");
                for (h, k, f) in l { println!("leg {h:?} {k:?} {f:?}"); }
                for (i, d) in defs.iter().enumerate() {
                    let on = |r: &Rigid, p: V3| { let u = [r.q[0], r.q[1], r.q[2]]; let cr = |a: V3, b: V3| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]; let t = cr(u, p).map(|x| 2.0 * x); let v = cr(u, t); [p[0] + r.q[3] * t[0] + v[0] + r.t[0], p[1] + r.q[3] * t[1] + v[1] + r.t[1], p[2] + r.q[3] * t[2] + v[2] + r.t[2]] };
                    let n = d.points.len();
                    let mut out: Vec<V3> = (0..n - 1).map(|k| on(&s.delta(i, k), on(&anchor, d.points[k]))).collect();
                    out.push(on(&s.delta(i, n - 2), on(&anchor, d.points[n - 1])));
                    println!("{} {out:?}", if d.kind == Kind::Tail { "tail" } else { "cloth" });
                }
            }
        }
    }
}
