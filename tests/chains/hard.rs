//! Attempts to break the solver: `chains hard <motion.f32> [filter]`. Every case drives the whole
//! rig frame by frame and checks what the graphics card will be given:
//!   gap    how far apart two neighbouring segments put the joint they share, mm (must be ~0)
//!   root   how far the first segment is off its anchor at the root, mm (must be ~0)
//!   move   largest movement of any drawn point in one frame, in its anchor's frame, mm
//!   turn   largest turn of any segment in one frame, in its anchor's frame, degrees
//!   twist  largest twist between neighbouring segments about their length, degrees
//!   bend   largest bend between neighbours beyond the style's own, degrees
use super::*;

#[derive(Clone)]
pub struct In { dt: f32, moved: V3, yaw: f32, anchors: Vec<Rigid>, caps: Vec<Capsule>, thighs: Option<[(V3, V3); 2]>, calm: f32, ride: f32, mood: Mood, seat: bool, reset: bool, feel: Feel }
#[derive(Default, Clone, Copy)]
struct Seen { gap: f32, root: f32, moved: Top, turn: Top, twist: Top, bend: Top, bad: usize }
/// The largest value and the kind of chain it was seen on.
#[derive(Clone, Copy)]
struct Top(f32, Kind);
impl Default for Top { fn default() -> Self { Top(0.0, Kind::Hair) } }
impl Top { fn see(&mut self, v: f32, k: Kind) { if v > self.0 { *self = Top(v, k) } } }
impl std::fmt::Display for Top { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "{:5.1} {:5}", self.0, format!("{:?}", self.1)) } }

const I: Rigid = Rigid { q: [0.0, 0.0, 0.0, 1.0], t: [0.0; 3] };
fn axis(a: V3, deg: f32) -> Quat { let h = deg.to_radians() * 0.5; let l = len(a); [a[0] / l * h.sin(), a[1] / l * h.sin(), a[2] / l * h.sin(), h.cos()] }
fn after(a: &Rigid, b: &Rigid) -> Rigid { Rigid { q: qm(a.q, b.q), t: ap(a, b.t) } }
fn angle(q: Quat) -> f32 { 2.0 * len([q[0], q[1], q[2]]).atan2(q[3].abs()).to_degrees() }
/// Turned about `at`.
fn turned(q: Quat, at: V3) -> Rigid { Rigid { q, t: sub(at, rot(q, at)) } }

/// The recording at `ts`, as the solver's input.
fn inputs(rec: &[Snap], ts: &[f64]) -> Vec<In> {
    let mut last: Option<(Snap, f64)> = None;
    ts.iter().map(|&t| {
        let now = at(rec, t); let a = anchors(&now); let caps = capsules(&now, &a);
        let (mut moved, mut yaw, mut dt) = ([0.0; 3], 0.0, 0.0);
        if let Some((l, t0)) = &last {
            let y = yaw_of(&now); let d: [f64; 3] = std::array::from_fn(|k| now.p[k] - l.p[k]);
            moved = [(d[0] * y.cos() + d[1] * y.sin()) as f32, (-d[0] * y.sin() + d[1] * y.cos()) as f32, d[2] as f32];
            yaw = (y - yaw_of(l)).sin().atan2((y - yaw_of(l)).cos()) as f32; dt = (t - t0) as f32;
        }
        last = Some((now.clone(), t));
        In { dt, moved, yaw, thighs: Some(thighs(&now)), anchors: a, caps, calm: 0.0, ride: 0.0, mood: Mood::Usual, seat: false, reset: false, feel: Feel::default() }
    }).collect()
}
fn new(defs: &[ChainDef]) -> Solver { Solver::new(defs.to_vec()) }
/// A made-up vehicle: a seat 30 cm wide, a wheel behind it, handlebars.
fn box_seat() -> &'static Field {
    static F: std::sync::OnceLock<Field> = std::sync::OnceLock::new();
    F.get_or_init(|| {
        let v: Vec<[[f32; 2]; 3]> = (0..25 * 48).map(|n| {
            let (x, y) = (-0.6 + 0.05 * (n % 25) as f32, -1.4 + 0.05 * (n / 25) as f32); let no = [f32::NAN; 2];
            let seat = if x.abs() < 0.16 && y > -0.9 && y < 0.2 { [0.1, 0.35] } else { no };
            let w = 0.3f32 * 0.3 - (y + 0.8) * (y + 0.8); let wheel = if x.abs() < 0.07 && w > 0.0 { [-0.3 - w.sqrt(), -0.3 + w.sqrt()] } else { no };
            [seat, wheel, if (y - 0.4).abs() < 0.03 { [0.7, 0.74] } else { no }]
        }).collect();
        Field::new(&v, 25, 0.05, [-0.6, -1.4]).unwrap()
    })
}
const MOODS: [Mood; 6] = [Mood::Usual, Mood::Happy, Mood::Restless, Mood::Low, Mood::High, Mood::Limp];
/// A made-up tail file: one or two passages per mood, waving about with `size` (1: far more than a tail would).
fn tape(pieces: usize, size: f32) -> Vec<u8> {
    let mut d = b"HTAL".to_vec();
    for v in [1u16, pieces as u16, 8] { d.extend(v.to_le_bytes()); }
    for k in 0..8u16 {
        let n = 200 + 37 * k;
        for v in [k % 5, n] { d.extend(v.to_le_bytes()); }
        for f in 0..n { for p in 0..pieces {
            let a = f as f32 * (0.05 + 0.03 * k as f32) - p as f32 * 0.4;
            let v = [a.sin() * size, -0.5, (a * 0.7).cos() * size - 0.6]; let l = len(v);
            for x in v { d.extend(((x / l * 32767.0) as i16).to_le_bytes()); }
        } }
    }
    d
}
fn taped(defs: &[ChainDef], size: f32) -> Solver { let mut s = new(defs); let t = Tails::read(&tape(8, size)); assert!(t.is_some()); s.tails(t); s }
fn frame(s: &mut Solver, i: &In) {
    if i.reset { s.reset(); }
    s.step(&Frame { dt: i.dt, moved: i.moved, yaw: i.yaw, anchors: &i.anchors, capsules: &i.caps, thighs: i.thighs, calm: i.calm, ride: i.ride, mood: i.mood, down: [0.0, 0.0, -1.0], seat: i.seat.then(|| (box_seat(), Rigid { q: [0.0, 0.0, 0.0, 1.0], t: [0.0, -0.2, 0.3] })), feel: i.feel });
}
/// Drives `s`; statistics from frame `from` on. `good`: the anchors the game really has (the ones
/// passed may be spoilt).
fn drive(s: &mut Solver, defs: &[ChainDef], input: &[In], good: &dyn Fn(usize) -> Vec<Rigid>, from: usize) -> Seen {
    let mut w = Seen::default(); let mut prev: Vec<Vec<(V3, Quat, Kind)>> = vec![];
    for (n, i) in input.iter().enumerate() {
        frame(s, i);
        let anc = good(n); let mut now = vec![];
        for (c, d) in defs.iter().enumerate() {
            let a = anc.get(d.anchor).copied().unwrap_or(I); let mut row = vec![];
            for k in 0..d.points.len().saturating_sub(1) {
                let m = s.delta(c, k);
                if !m.q.iter().chain(&m.t).all(|x| x.is_finite() && x.abs() < 100.0) || (m.q.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() > 1e-3 { w.bad += 1; continue; }
                let p = |k: usize, j: usize| ap(&s.delta(c, k), ap(&a, d.points[j]));
                if n >= from {
                    if k == 0 { w.root = w.root.max(len(sub(p(0, 0), ap(&a, d.points[0]))) * 1e3); }
                    if k > 0 {
                        w.gap = w.gap.max(len(sub(p(k - 1, k), p(k, k))) * 1e3);
                        let r = qm(conj(s.delta(c, k - 1).q), m.q); w.bend.see(angle(r), d.kind);
                        // Twist about the segment, as the anchor holds it.
                        let e = rot(a.q, sub(d.points[k + 1], d.points[k])); let l = len(e).max(1e-9);
                        let t = 2.0 * (dot([r[0], r[1], r[2]], e) / l).atan2(r[3]).to_degrees();
                        w.twist.see(if t > 180.0 { t - 360.0 } else if t < -180.0 { t + 360.0 } else { t }.abs(), d.kind);
                    }
                }
                let home = |x: V3| rot(conj(a.q), sub(x, a.t));
                row.push((home(p(k, k + 1)), qm(conj(a.q), qm(m.q, a.q)), d.kind));
            }
            now.push(row);
        }
        if n > from { for (x, y) in now.iter().flatten().zip(prev.iter().flatten()) {
            w.moved.see(len(sub(x.0, y.0)) * 1e3, x.2); w.turn.see(angle(qm(conj(y.1), x.1)), x.2);
        } }
        prev = now;
    }
    w
}
fn say(name: &str, w: Seen) {
    println!("{name:46} bad {:3} gap {:.4} root {:.4} | move {} turn {} | twist {} bend {}", w.bad, w.gap, w.root, w.moved, w.turn, w.twist, w.bend);
}
struct Dice(u64);
impl Dice { fn u(&mut self) -> f32 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; (self.0 >> 40) as f32 / (1u64 << 24) as f32 } fn s(&mut self) -> f32 { 2.0 * self.u() - 1.0 } fn n(&mut self, n: usize) -> usize { (self.u() * n as f32) as usize % n.max(1) } }

/// Bind-pose joints (private/cart-test147/twin.log) as capsules, for the rest-shape test.
fn bind_capsules() -> (Vec<Capsule>, [(V3, V3); 2]) {
    let c = |a: V3, b: V3, r: f32| Capsule { a, b, r };
    let (t, k, f) = ([0.0916, -0.004, -0.0932], [0.1212, 0.0094, -0.5097], [0.1485, 0.0638, -0.9199]); let m = |p: V3| [-p[0], p[1], p[2]];
    (vec![c([0.0, 0.0, -0.0317], [0.0, 0.0, 0.094], 0.10), c([0.0, 0.0, 0.094], [0.0, 0.0075, 0.1553], 0.095), c([0.0, 0.0075, 0.1553], [0.0, 0.0276, 0.4191], 0.09), c([0.0, 0.0276, 0.4191], [0.0, -0.0156, 0.5551], 0.055),
        c([0.0, -0.03, 0.69], [0.0, -0.03, 0.69], 0.105), c(t, k, 0.075), c(k, f, 0.055), c(m(t), m(k), 0.075), c(m(k), m(f), 0.055)], [(t, k), (m(t), m(k))])
}

/// Where every point of tail and skirt is drawn, frame by frame. `down`: the world's, in her own axes.
fn film(defs: &[ChainDef], frames: usize, at: &dyn Fn(usize) -> (In, V3)) -> Vec<Vec<(Kind, Vec<V3>)>> {
    let mut s = taped(defs, 0.5);
    (0..frames).map(|n| {
        let (i, down) = at(n);
        s.step(&Frame { dt: i.dt, moved: i.moved, yaw: i.yaw, anchors: &i.anchors, capsules: &i.caps, thighs: i.thighs, calm: i.calm, ride: i.ride, mood: i.mood, down, seat: None, feel: i.feel });
        defs.iter().enumerate().filter(|d| matches!(d.1.kind, Kind::Tail | Kind::Cloth)).map(|(c, d)| {
            let a = i.anchors[d.anchor]; let n = d.points.len();
            (d.kind, (0..n).map(|k| ap(&s.delta(c, k.min(n - 2)), ap(&a, d.points[k]))).collect())
        }).collect()
    }).collect()
}
/// In a car, in numbers: what may be seen of it, and how far off its place anything goes. `BAD` where that is too much.
fn cars(defs: &[ChainDef], stands: &In, drives: &dyn Fn(&mut In)) {
    const DT: f32 = 1.0 / 60.0; const Z: V3 = [0.0, 0.0, -1.0];
    let check = |name: &str, what: f32, most: f32, unit: &str| println!("car: {name:58} {what:7.1} {unit}, at most {most:.1} {}", if what <= most { "ok" } else { "BAD" });
    // Pelvis back (degrees), thighs up, shins down: as in a saloon, a low sports car, a truck (recorded).
    for (seat, back, thigh, shin) in [("saloon", 42f32, -3f32, 31f32), ("sports car", 78.0, 10.0, 30.0), ("truck", 35.0, 2.0, 78.0)] {
        let sit = |back: f32| {
            let mut i = stands.clone(); drives(&mut i); (i.dt, i.moved, i.yaw) = (DT, [0.0; 3], 0.0);
            let hip = stands.thighs.map(|t| mul(add(t[0].0, t[1].0), 0.5)).unwrap();
            let lean = |p: V3| add(hip, rot(axis([1.0, 0.0, 0.0], back), sub(p, hip)));
            let (t, s) = (thigh.to_radians(), shin.to_radians());
            let leg = |p: V3| { let d = hip[2] - p[2]; let a = d.min(0.42); let b = (d - 0.42).max(0.0); [p[0], hip[1] + a * t.cos() + b * s.cos(), hip[2] + a * t.sin() - b * s.sin()] };
            let place = |p: V3| if p[2] > hip[2] { lean(p) } else { leg(p) };
            (i.anchors, i.caps) = (stands.anchors.clone(), stands.caps.clone());
            for a in &mut i.anchors { a.t = lean(a.t); a.q = qm(axis([1.0, 0.0, 0.0], back), a.q); }
            for c in &mut i.caps { c.a = place(c.a); c.b = place(c.b); }
            i.thighs = stands.thighs.map(|t| t.map(|l| (l.0, leg(l.1))));
            (i, hip)
        };
        let (car, hip) = sit(back);
        let of = |f: &[(Kind, Vec<V3>)], k: Kind| f.iter().filter(|c| c.0 == k).flat_map(|c| c.1.clone()).collect::<Vec<V3>>();
        let off = |a: &[(Kind, Vec<V3>)], b: &[(Kind, Vec<V3>)], k: Kind| of(a, k).iter().zip(&of(b, k)).map(|(p, q)| len(sub(*p, *q)) * 100.0).fold(0.0, f32::max);
        let stir = |f: &[Vec<(Kind, Vec<V3>)>], k: Kind| f.windows(2).map(|w| off(&w[0], &w[1], k) * 10.0).fold(0.0, f32::max);
        let still = film(defs, 900, &|_| (car.clone(), Z)); let end = still.last().unwrap();
        for (k, kind, most) in [(Kind::Tail, "tail", 4.0), (Kind::Cloth, "skirt", 0.5)] { check(&format!("{seat}: {kind} at rest, movement a frame"), stir(&still[600..], k), most, "mm"); }
        // What could be seen from outside: under her feet, through the seat, out of the door.
        let floor = car.caps.iter().filter(|c| c.r > 0.0).map(|c| c.a[2].min(c.b[2]) - c.r).fold(f32::MAX, f32::min);
        let knee = car.thighs.unwrap()[0].1; let under = |s: f32| hip[2] - 0.115 + (knee[2] - 0.09 - hip[2] + 0.115) * (s / (knee[1] - hip[1])).clamp(0.0, 1.0);
        for (k, kind) in [(Kind::Tail, "tail"), (Kind::Cloth, "skirt")] {
            let p: Vec<V3> = still[600..].iter().flat_map(|f| of(f, k)).collect();
            check(&format!("{seat}: {kind} below her feet"), p.iter().map(|p| (floor - p[2]) * 100.0).fold(-99.0, f32::max), 1.0, "cm");
            check(&format!("{seat}: {kind} through the seat"), p.iter().filter(|p| p[1] - hip[1] < knee[1] - hip[1] - 0.10).map(|p| (under(p[1] - hip[1]) - p[2]) * 100.0).fold(-99.0, f32::max), 3.0, "cm");
            check(&format!("{seat}: {kind} to the door's side"), p.iter().map(|p| -(p[0] - hip[0]) * 100.0).fold(-99.0, f32::max), 31.0, "cm");
            check(&format!("{seat}: {kind} to the middle"), p.iter().map(|p| (p[0] - hip[0]) * 100.0).fold(-99.0, f32::max), 34.0, "cm");
        }
        let with = |change: &dyn Fn(usize, &mut In)| film(defs, 900, &|n| { let mut i = car.clone(); change(n, &mut i); (i, Z) });
        let fast = with(&|_, i| i.moved = [0.0, 40.0 * DT, 0.0]);
        check(&format!("{seat}: tail at 40 m/s, off its place"), off(fast.last().unwrap(), end, Kind::Tail), 5.0, "cm");
        check(&format!("{seat}: skirt at 40 m/s, off its place"), off(fast.last().unwrap(), end, Kind::Cloth), 1.0, "cm");
        for way in [1.5f32, -1.5] {
            let bend = with(&|n, i| { i.moved = [0.0, 20.0 * DT, 0.0]; if (600..840).contains(&n) { i.yaw = way * DT } });
            check(&format!("{seat}: tail in a bend, {way:+} rad/s"), off(&bend[838], end, Kind::Tail), 12.0, "cm");
            check(&format!("{seat}: skirt in a bend, {way:+} rad/s"), off(&bend[838], end, Kind::Cloth), 5.0, "cm");
        }
        let crash = with(&|n, i| i.moved = [0.0, (20.0 - (n.saturating_sub(700) as f32 * 5.0).min(20.0)) * DT, 0.0]);
        check(&format!("{seat}: tail in a crash, off its place"), crash[700..760].iter().map(|f| off(f, end, Kind::Tail)).fold(0.0, f32::max), 12.0, "cm");
        check(&format!("{seat}: tail 2 s after it"), off(&crash[820], end, Kind::Tail), 5.0, "cm");
        let nose = film(defs, 900, &|n| (car.clone(), if n > 700 { [0.0, 1.0, 0.0] } else { Z }));
        check(&format!("{seat}: skirt with the nose straight down"), off(&nose[890], end, Kind::Cloth), 1.0, "cm");
        // Getting in: a second and a half of sitting down; and out again.
        let ease = |u: f32| u * u * (3.0 - 2.0 * u); let up = stands.clone();
        let way = film(defs, 1200, &|n| {
            let u = if n < 60 { 0.0 } else if n < 780 { ((n - 60) as f32 / 90.0).min(1.0) } else { 1.0 - ((n - 780) as f32 / 90.0).min(1.0) };
            let u = ease(u); let mut i = car.clone();
            let m = |a: V3, b: V3| add(mul(a, 1.0 - u), mul(b, u));
            for (a, b) in i.anchors.iter_mut().zip(&up.anchors) { a.t = m(b.t, a.t); a.q = nlerp(b.q, a.q, u); }
            for (a, b) in i.caps.iter_mut().zip(&up.caps) { a.a = m(b.a, a.a); a.b = m(b.b, a.b); }
            i.thighs = Some(std::array::from_fn(|k| (m(up.thighs.unwrap()[k].0, car.thighs.unwrap()[k].0), m(up.thighs.unwrap()[k].1, car.thighs.unwrap()[k].1))));
            if n < 40 || n > 840 { (i.feel.aboard, i.feel.grounded, i.calm) = (None, true, 0.0) }
            (i, Z)
        });
        if std::env::var("LOOK").is_ok() { for n in 61..1200 { let mut m = (0.0, 0, 0); for (c, (p, q)) in way[n].iter().zip(&way[n - 1]).enumerate() { if p.0 == Kind::Cloth { for (k, (a, b)) in p.1.iter().zip(&q.1).enumerate() { let d = len(sub(*a, *b)) * 1e3; if d > m.0 { m = (d, c, k); } } } } if m.0 > 35.0 { let p = &way[n][m.1].1; println!("  {seat} frame {n}: {:.0} mm, column {} point {}: {:?}", m.0, m.1, m.2, p.iter().map(|p| sub(*p, hip).map(|v| (v * 100.0).round() as i32)).collect::<Vec<_>>()); } } }
        // No joint of the tail folded back on the way (the pieces' directions, degrees).
        let fold = way.iter().flat_map(|f| f.iter().filter(|c| c.0 == Kind::Tail).flat_map(|c| c.1.windows(3).map(|w| { let (a, b) = (sub(w[1], w[0]), sub(w[2], w[1])); (dot(a, b) / (len(a) * len(b)).max(1e-9)).clamp(-1.0, 1.0).acos().to_degrees() }).collect::<Vec<f32>>())).fold(0.0, f32::max);
        check(&format!("{seat}: sharpest bend of the tail, getting in and out"), fold, 60.0, "deg");
        check(&format!("{seat}: tail while getting in, a frame"), stir(&way[60..700], Kind::Tail), 120.0, "mm");
        check(&format!("{seat}: skirt while getting in, a frame"), stir(&way[60..700], Kind::Cloth), 105.0, "mm");
        check(&format!("{seat}: tail while getting out, a frame"), stir(&way[780..], Kind::Tail), 120.0, "mm");
        check(&format!("{seat}: skirt while getting out, a frame"), stir(&way[780..], Kind::Cloth), 110.0, "mm");
        check(&format!("{seat}: tail in place 1.5 s after sitting down"), off(&way[240], &way[700], Kind::Tail), 8.0, "cm");
        // By the time she is nearly up it hangs behind her again.
        let bent = (780..1200).find(|&n| { let u = ease(1.0 - ((n - 780) as f32 / 90.0).min(1.0)); let k = add(mul(up.thighs.unwrap()[0].1, 1.0 - u), mul(car.thighs.unwrap()[0].1, u)); let d = sub(k, up.thighs.unwrap()[0].0); -d[2] / len(d) > 0.85 }).unwrap();
        let back = of(&way[bent + 6], Kind::Cloth).iter().map(|p| p[1] - hip[1]).fold(9.0, f32::min);
        if back < 9.0 { check(&format!("{seat}: skirt not behind her when she is nearly up"), (0.10 + back) * 100.0, 0.0, "cm"); }
        // Her pelvis goes from far back to upright and back while she pulls away.
        let lean = film(defs, 600, &|n| { let u = ((n as f32 - 300.0) / 30.0).clamp(0.0, 1.0) - ((n as f32 - 360.0) / 30.0).clamp(0.0, 1.0); (sit(back - 25.0 * ease(u)).0, Z) });
        check(&format!("{seat}: skirt while she leans forward, a frame"), stir(&lean[290..], Kind::Cloth), 40.0, "mm");
    }
}

pub fn hard(rec: &[Snap], rig: &[(String, ChainDef)], filter: &str) {
    let defs: Vec<ChainDef> = rig.iter().map(|d| d.1.clone()).collect();
    let want = |n: &str| filter.is_empty() || n.contains(filter);
    let sixty = |a: f64, b: f64| -> Vec<f64> { (0..((b - a) * 60.0) as usize).map(|i| a + i as f64 / 60.0).collect() };
    let game = |wall: f64| rec[rec.partition_point(|s| s.wall < wall).min(rec.len() - 1)].t;
    let run = (game(35.5), game(39.0)); // standing start, full run
    let still = |dt: f32, a: Vec<Rigid>, caps: Vec<Capsule>, th| In { dt, moved: [0.0; 3], yaw: 0.0, anchors: a, caps, thighs: th, calm: 0.0, ride: 0.0, mood: Mood::Usual, seat: false, reset: false, feel: Feel::default() };
    let kinds = [Kind::Hair, Kind::Tail, Kind::Ear, Kind::Cloth, Kind::Pouch];

    if want("rest") {
        let (caps, th) = bind_capsules();
        for (name, c, t) in [("rest: nothing near", vec![], None), ("rest: thighs only", vec![], Some(th)), ("rest: body and thighs", caps, Some(th))] {
            let mut s = new(&defs); for k in kinds { s.params(k).idle = 0.0; }
            let i = still(1.0 / 60.0, vec![I; 3], c, t);
            // Ears flick: measured in a quiet moment of their own, so left out here.
            for _ in 0..1200 { frame(&mut s, &i); }
            let off = |k: Kind| defs.iter().enumerate().filter(|d| d.1.kind == k).flat_map(|(c, d)| { let s = &s; (0..d.points.len() - 1).map(move |k| (len(sub(ap(&s.delta(c, k), d.points[k + 1]), d.points[k + 1])) * 1e3, angle(s.delta(c, k).q))) }).fold((0f32, 0f32), |a, b| (a.0.max(b.0), a.1.max(b.1)));
            println!("{name:30} off the model's own shape, mm and degrees: tail {:.3?} hair {:.3?} cloth {:.3?} pouch {:.3?}", off(Kind::Tail), off(Kind::Hair), off(Kind::Cloth), off(Kind::Pouch));
        }
    }
    if want("still") {
        let p = inputs(rec, &[game(25.0)]).remove(0);
        for idle in [true, false] { for (name, dts) in [("60 fps", vec![1.0 / 60.0]), ("5/40 ms", vec![0.005, 0.040]), ("1 ms", vec![0.001]), ("250 ms", vec![0.25])] {
            let mut s = new(&defs); if !idle { for k in kinds { s.params(k).idle = 0.0; } }
            let (mut t, mut n) = (0.0, 0); let mut worst = [0f32; 5]; let mut span = vec![([9f32; 3], [-9f32; 3]); defs.len()]; let mut prev: Vec<V3> = vec![];
            while t < 60.0 {
                let dt = dts[n % dts.len()]; n += 1; t += dt as f64;
                frame(&mut s, &In { dt, ..p.clone() });
                let tips: Vec<V3> = defs.iter().enumerate().map(|(c, d)| *drawn(&s, c, d, &p.anchors).last().unwrap()).collect();
                if t > 20.0 { for (c, d) in defs.iter().enumerate() {
                    if d.kind != Kind::Ear { worst[d.kind as usize] = worst[d.kind as usize].max(len(sub(tips[c], prev[c])) / dt * 1e3); }
                    for k in 0..3 { span[c].0[k] = span[c].0[k].min(tips[c][k]); span[c].1[k] = span[c].1[k].max(tips[c][k]); }
                } }
                prev = tips;
            }
            let sp = |k: Kind| defs.iter().zip(&span).filter(|d| d.0.kind == k).map(|d| len(sub(d.1.1, d.1.0))).fold(0f32, f32::max) * 1e3;
            println!("still 60 s, {name:8} idle {idle:5} | fastest tip after 20 s, mm/s: tail {:.2} hair {:.2} cloth {:.2} pouch {:.2} | reach mm: tail {:.1} hair {:.1} cloth {:.1}", worst[1], worst[0], worst[3], worst[4], sp(Kind::Tail), sp(Kind::Hair), sp(Kind::Cloth));
        } }
    }
    let base = inputs(rec, &sixty(run.0, run.1));
    let spoil = |name: &str, change: &dyn Fn(usize, &mut In)| if want(name) {
        let bent: Vec<In> = base.iter().cloned().enumerate().map(|(n, mut i)| { change(n, &mut i); i }).collect();
        say(name, drive(&mut new(&defs), &defs, &bent, &|n| base[n].anchors.clone(), 0));
    };
    if want("half") {
        // Skin at a joint, a ring of vertices bound half and half to the segments on both sides, as
        // the graphics card blends them: how much of the chain's thickness is left at the worst bend.
        let mut s = new(&defs); let mut left = [1f32; 5]; let mut middle = 0f32;
        for i in &base { frame(&mut s, i); for (c, d) in defs.iter().enumerate() { for k in 1..d.points.len() - 1 {
            let a = &i.anchors[d.anchor]; let (p, l) = (d.points[k], sub(d.points[k + 1], d.points[k - 1])); let r = d.radius[k].max(0.01);
            let u = { let c = cross(l, [0.3, 0.9, 0.2]); mul(c, r / len(c)) }; let w = { let c = cross(l, u); mul(c, r / len(c)) };
            let at = |v: V3| lerp(ap(&s.delta(c, k - 1), ap(a, v)), ap(&s.delta(c, k), ap(a, v)), 0.5); let m = at(p);
            for j in 0..12 { let f = j as f32 * std::f32::consts::TAU / 12.0; let e = &mut left[d.kind as usize]; *e = e.min(len(sub(at(add(p, add(mul(u, f.cos()), mul(w, f.sin())))), m)) / r); }
            // The joint itself, blended, against both segments' own idea of it.
            middle = middle.max(len(sub(m, ap(&s.delta(c, k), ap(a, p)))) * 1e3);
        } } }
        println!("half: joints off by at most {middle:.4} mm; thickness left at the worst joint of the run, %: hair {:.0} tail {:.0} cloth {:.0} pouch {:.0}", left[0] * 100.0, left[1] * 100.0, left[3] * 100.0, left[4] * 100.0);
    }
    let nan = f32::NAN;
    spoil("run, undisturbed", &|_, _| {});
    spoil("run: NaN thigh, one frame", &|n, i| if n == 150 { i.thighs = Some([([nan; 3], [nan; 3]); 2]) });
    spoil("run: NaN knee every 3rd frame", &|n, i| if n % 3 == 0 { i.thighs.as_mut().unwrap()[0].1 = [nan; 3] });
    spoil("run: thighs lost for 20 frames", &|n, i| if (150..170).contains(&n) { i.thighs = None });
    spoil("run: NaN capsule, one frame", &|n, i| if n == 150 { i.caps[12].a = [nan; 3]; i.caps[14].r = nan });
    spoil("run: NaN capsules every 2nd frame", &|n, i| if n % 2 == 0 { for c in &mut i.caps { c.b[1] = nan } });
    spoil("run: infinite and 1e30 capsules", &|n, i| if n % 5 == 0 { i.caps[0].a = [f32::INFINITY; 3]; i.caps[1].b = [1e30; 3]; i.caps[2].r = 1e30; i.caps[3].r = -1.0 });
    spoil("run: no capsules every 2nd frame", &|n, i| if n % 2 == 0 { i.caps.clear() });
    spoil("run: capsule order reversed for a frame", &|n, i| if n == 150 { i.caps.reverse() });
    spoil("run: dt, moved, yaw, calm NaN", &|n, i| if n % 7 == 0 { i.dt = nan; i.moved = [nan; 3]; i.yaw = nan; i.calm = nan; i.ride = nan });
    spoil("run: dt inf, -1, 1e-40, 1e-12", &|n, i| if n % 6 == 0 { i.dt = [f32::INFINITY, -1.0, 1e-40, 1e-12][n / 6 % 4] });
    spoil("run: chest anchor NaN 10 frames", &|n, i| if (150..160).contains(&n) { i.anchors[1].q = [nan; 4] });
    spoil("run: anchors missing 10 frames", &|n, i| if (150..160).contains(&n) { i.anchors.clear() });
    spoil("run: anchors zero quaternion one frame", &|n, i| if n == 150 { for a in &mut i.anchors { a.q = [0.0; 4] } });
    spoil("run: anchors identity one frame", &|n, i| if n == 150 { for a in &mut i.anchors { *a = I } });
    spoil("run: reset()", &|n, i| i.reset = n == 150);
    spoil("run: reset() every frame, 20 frames", &|n, i| i.reset = (150..170).contains(&n));
    spoil("run: dt halved (time at half speed)", &|_, i| i.dt *= 0.5);
    spoil("run: dt 0 every 2nd frame", &|n, i| if n % 2 == 0 { i.dt = 0.0 });
    spoil("run: teleport 5 km + 2 rad every second", &|n, i| if n % 60 == 30 { i.moved = [3000.0, -4000.0, 30.0]; i.yaw = 2.0 });
    spoil("run: warp 1.4 m every second", &|n, i| if n % 60 == 30 { i.moved[0] += 1.4 });
    spoil("run: calm flips every frame", &|n, i| i.calm = (n % 2) as f32);
    spoil("run: astride a bike and off it again", &|n, i| i.ride = (n / 40 % 2) as f32);
    // Uneven time on the real motion.
    for (name, dts) in [("time: 1 ms", vec![0.001]), ("time: 5/40 ms", vec![0.005, 0.040]), ("time: 250 ms", vec![0.25]), ("time: 16 ms with 250 ms every 20", { let mut v = vec![0.0166; 20]; v[7] = 0.25; v })] {
        if !want(name) { continue; }
        let (mut t, mut n, mut ts) = (run.0, 0, vec![]); while t < run.1 { ts.push(t); t += dts[n % dts.len()]; n += 1; }
        let v = inputs(rec, &ts); let a: Vec<_> = v.iter().map(|i| i.anchors.clone()).collect();
        say(name, drive(&mut new(&defs), &defs, &v, &|n| a[n].clone(), 1));
    }
    // The body through angles the recording never has. Standing pose, turned about the hips or neck.
    let p = inputs(rec, &[game(25.0)]).remove(0);
    let whole = |i: &mut In, m: &Rigid| { for a in &mut i.anchors { *a = after(m, a) } for c in &mut i.caps { c.a = ap(m, c.a); c.b = ap(m, c.b) } if let Some(t) = &mut i.thighs { for l in t { l.0 = ap(m, l.0); l.1 = ap(m, l.1) } } };
    let head = |i: &mut In, q: Quat| { let m = turned(q, ap(&p.anchors[2], [0.0, -0.0156, 0.5551])); i.anchors[2] = after(&m, &i.anchors[2]); };
    let pose = |name: &str, dt: f32, secs: f32, change: &dyn Fn(f32, &mut In)| if want(name) {
        let v: Vec<In> = (0..(secs / dt) as usize).map(|n| { let mut i = In { dt, ..p.clone() }; change(n as f32 * dt - 1.0, &mut i); i }).collect();
        say(name, drive(&mut new(&defs), &defs, &v, &|n| v[n].anchors.clone(), 1));
    };
    pose("pose: head nods +-80 deg at 1 Hz", 1.0 / 60.0, 6.0, &|t, i| if t > 0.0 { head(i, axis([1.0, 0.0, 0.0], 80.0 * (6.283 * t).sin())) });
    pose("pose: head back 90 deg and held", 1.0 / 60.0, 6.0, &|t, i| head(i, axis([1.0, 0.0, 0.0], 90.0 * smooth(t / 0.3))));
    pose("pose: head turns +-90 deg at 1 Hz", 1.0 / 60.0, 6.0, &|t, i| if t > 0.0 { head(i, axis([0.0, 0.0, 1.0], 90.0 * (6.283 * t).sin())) });
    pose("pose: head jumps 60 deg every second", 1.0 / 60.0, 6.0, &|t, i| if t > 0.0 && t as i32 % 2 == 0 { head(i, axis([1.0, 0.3, 0.2], 60.0)) });
    pose("pose: somersaults, 1 turn/s", 1.0 / 60.0, 6.0, &|t, i| if t > 0.0 { whole(i, &turned(axis([1.0, 0.0, 0.0], 360.0 * t % 360.0), [0.0; 3])) });
    pose("pose: cartwheels, 1 turn/s", 1.0 / 60.0, 6.0, &|t, i| if t > 0.0 { whole(i, &turned(axis([0.0, 1.0, 0.0], 360.0 * t % 360.0), [0.0; 3])) });
    pose("pose: tumbling, slow, odd axis", 1.0 / 60.0, 21.0, &|t, i| if t > 0.0 { whole(i, &after(&turned(axis([1.0, 0.0, 0.0], 36.0 * t), [0.0; 3]), &turned(axis([0.1, 1.0, 0.0], 23.0 * t), [0.0; 3]))) });
    pose("pose: head down, rocking +-3 deg", 1.0 / 60.0, 8.0, &|t, i| whole(i, &turned(qm(axis([1.0, 0.0, 0.0], 180.0 * smooth(t) + 3.0 * (5.0 * t).sin()), axis([0.0, 1.0, 0.0], 3.0 * (3.7 * t).sin())), [0.0; 3])));
    pose("pose: lying on the back", 1.0 / 60.0, 6.0, &|t, i| whole(i, &turned(axis([1.0, 0.0, 0.0], 90.0 * smooth(t / 0.8)), [0.0; 3])));
    pose("pose: anchors jump 0.5 m every second", 1.0 / 60.0, 6.0, &|t, i| if t > 0.0 && t as i32 % 2 == 0 { whole(i, &Rigid { q: I.q, t: [0.3, 0.4, 0.0] }) });
    pose("pose: spinning 20 rad/s", 1.0 / 60.0, 6.0, &|t, i| if t > 0.0 { i.yaw = 20.0 / 60.0 });
    pose("pose: 80 m/s from one frame to the next", 1.0 / 60.0, 6.0, &|t, i| if t > 0.0 { i.moved = [0.0, 80.0 / 60.0, 0.0] });
    pose("pose: 80 m/s, one frame in 20 counted 4x", 1.0 / 60.0, 6.0, &|t, i| if t > 0.0 { i.moved = [0.0, 80.0 / 60.0 * if (t * 60.0) as i32 % 20 == 0 { 4.0 } else { 1.0 }, 0.0] });
    pose("pose: capsule 0.3 m round all roots", 1.0 / 60.0, 6.0, &|_, i| { for k in 0..3 { let o = ap(&i.anchors[k], defs.iter().find(|d| d.anchor == k || k == 1).unwrap().points[0]); i.caps.push(Capsule { a: o, b: o, r: 0.3 }) } });
    pose("pose: capsule 1 m, everything inside", 1.0 / 60.0, 6.0, &|_, i| i.caps.push(Capsule { a: [0.0; 3], b: [0.0; 3], r: 1.0 }));
    pose("pose: big capsule appears for 1 s", 1.0 / 60.0, 4.0, &|t, i| { let r = if t > 0.0 && t < 1.0 { 0.25 } else { 0.0 }; i.caps.push(Capsule { a: [0.0, -0.1, -0.4], b: [0.0, -0.1, -0.4], r }) });

    if want("odd") {
        let q = |points: Vec<V3>, radius: Vec<f32>, kind: Kind, anchor: usize| ChainDef { kind, anchor, second: None, points, radius, side: [None; 2] };
        let mut odd = vec![];
        for k in kinds {
            odd.push(q(vec![], vec![], k, 0)); odd.push(q(vec![[0.0, 0.1, 0.0]], vec![], k, 0));
            odd.push(q(vec![[0.0, 0.1, 0.0], [0.0, 0.15, -0.1]], vec![], k, 0));
            odd.push(q(vec![[0.0, 0.1, 0.0]; 4], vec![0.01], k, 0)); // no length at all
            odd.push(q(vec![[0.0, 0.1, 0.0], [0.0, 0.1, 0.0], [0.0, 0.2, 0.0], [0.0, 0.2, 0.0]], vec![0.01], k, 0));
            odd.push(q(vec![[0.0, 0.1, 0.0], [0.0, 0.1, 0.1], [0.0, 0.1, 0.0], [0.0, 0.1, 0.1]], vec![0.01, 0.02], k, 2)); // folded back on itself
        }
        let n = odd.len(); for (i, d) in odd.iter_mut().enumerate() { d.side = [Some((i + 6) % (n + 3)), Some(i)]; d.second = [None, Some(1), Some(99)][i % 3]; }
        let v: Vec<In> = base.clone(); say("odd: 0, 1, 2 points, no length, wrong links", drive(&mut new(&odd), &odd, &v, &|n| base[n].anchors.clone(), 0));
        let far = vec![q(vec![[0.0; 3], [0.0, 0.1, 0.0]], vec![], Kind::Hair, 7)]; say("odd: anchor that does not exist", drive(&mut new(&far), &far, &v, &|n| base[n].anchors.clone(), 0));
        say("odd: no chains", drive(&mut new(&[]), &[], &v, &|n| base[n].anchors.clone(), 0));
    }
    if want("tape") {
        // Files that are not whole must be refused, not read past their end; any odd number of pieces will do.
        let whole = tape(8, 0.5); let mut wrong = 0;
        for cut in (0..200).chain((200..whole.len()).step_by(997)) { if Tails::read(&whole[..cut]).is_some() { wrong += 1; } }
        let mut r = Dice(77); for _ in 0..3000 { let mut d = whole.clone(); for _ in 0..4 { let k = r.n(24); d[k] = r.n(256) as u8; } let _ = Tails::read(&d); }
        for pieces in [1, 2, 8, 31] { let mut s = new(&defs); s.tails(Tails::read(&tape(pieces, 0.5))); for i in &base { frame(&mut s, i); } }
        println!("tape: {} cut files, {wrong} taken; {} spoilt ones read without a crash; 1 to 31 pieces fit", 200 + (whole.len() - 200) / 997 + 1, 3000);
        say("tape: run", drive(&mut taped(&defs, 0.5), &defs, &base, &|n| base[n].anchors.clone(), 0));
        let with = |name: &str, f: &dyn Fn(usize, &mut In)| { let mut v = base.clone(); for (n, i) in v.iter_mut().enumerate() { f(n, i) } say(name, drive(&mut taped(&defs, 0.5), &defs, &v, &|n| base[n].anchors.clone(), 0)); };
        with("tape: another mood every frame", &|n, i| i.mood = MOODS[n % 6]);
        with("tape: another mood every 2 s", &|n, i| i.mood = MOODS[n / 120 % 6]);
        with("tape: on and off a bike", &|n, i| { i.ride = (n / 40 % 2) as f32; i.calm = i.ride; });
        with("tape: calm flips every frame", &|n, i| i.calm = (n % 2) as f32);
    }
    if want("seat") {
        let f = box_seat();
        for (p, d, n) in [([0.0, -0.2, 0.45], 0.10, [0.0, 0.0, 1.0]), ([0.265, -0.2, 0.2], 0.09, [1.0, 0.0, 0.0]), ([0.0, -0.2, 0.31], -0.04, [0.0, 0.0, 1.0]), ([0.0, 0.4, 0.60], 0.10, [0.0, 0.0, -1.0]), ([5.0, 5.0, 5.0], 0.30, [0.0, 0.0, 1.0])] {
            let (e, m) = f.at(p); println!("seat: at {p:?} {e:+.3} m away (about {d:+.2}), out is {m:.2?} (about {n:?}) {}", if (e - d).abs() < 0.03 && dot(m, n) > 0.8 { "ok" } else { "WRONG" });
        }
        let with = |name: &str, f: &dyn Fn(usize, &mut In)| { let mut v = base.clone(); for (n, i) in v.iter_mut().enumerate() { f(n, i) } say(name, drive(&mut taped(&defs, 0.5), &defs, &v, &|n| base[n].anchors.clone(), 0)); };
        let all = |f: f32, p: f32, w: f32, to: V3| Feel { heard: [Some(to), Some([-to[0], to[1], 0.0])], flat: f, puff: p, wet: w, tipsy: 0.0, grounded: false, ..Feel::default() };
        with("feel: everything at once", &|_, i| i.feel = all(1.0, 1.0, 1.0, [3.0, -2.0, 0.0]));
        with("feel: on and off every frame", &|n, i| i.feel = if n % 2 == 0 { all(1.0, 1.0, 0.0, [0.0, -5.0, 0.0]) } else { Feel::default() });
        with("feel: noises jump about", &|n, i| { let a = n as f32 * 2.4; i.feel = all(0.0, 0.0, 0.3, [9.0 * a.sin(), 9.0 * a.cos(), 1.0]); });
        with("feel: not numbers", &|n, i| i.feel = all(f32::NAN, f32::INFINITY, -4.0, [f32::NAN, if n % 3 == 0 { f32::INFINITY } else { 0.0 }, 0.0]));
        with("feel: tipsy", &|_, i| i.feel.tipsy = 1.0);
        with("feel: tipsy on and off every frame", &|n, i| i.feel.tipsy = [0.0, 1.0, f32::NAN, 7.0][n % 4]);
        with("feel: noise right on her", &|_, i| i.feel = all(0.5, 0.2, 0.5, [0.0; 3]));
        // Over she goes, about her feet, by `by` radians round an axis on the ground.
        let tip = |i: &mut In, by: f32, axis: V3| {
            let (s, c) = (by * 0.5).sin_cos();
            let m = Rigid { q: [axis[0] * s, axis[1] * s, axis[2] * s, c], t: [0.0, 0.0, 0.0] };
            let at = |p: V3| { let mut q = ap(&m, [p[0], p[1], p[2] + 1.0]); q[2] -= 0.9; q };
            for a in &mut i.anchors { a.t = at(a.t); a.q = qm(m.q, a.q); }
            for c in &mut i.caps { c.a = at(c.a); c.b = at(c.b); }
            if let Some(t) = &mut i.thighs { for l in t { *l = (at(l.0), at(l.1)); } }
            i.mood = Mood::Limp;
        };
        let lying = |name: &str, f: &dyn Fn(usize, &mut In)| {
            let mut v = base.clone(); for (n, i) in v.iter_mut().enumerate() { f(n, i) }
            let good: Vec<_> = v.iter().map(|i| i.anchors.clone()).collect();
            say(name, drive(&mut taped(&defs, 0.5), &defs, &v, &|n| good[n].clone(), 0));
        };
        for (name, axis) in [("on her back", [1.0, 0.0, 0.0]), ("on her face", [-1.0, 0.0, 0.0]), ("on her side", [0.0, 1.0, 0.0]), ("askew", [0.6, -0.8, 0.0])] {
            lying(&format!("lies {name}"), &|n, i| tip(i, 1.571 * (n as f32 / 40.0).min(1.0), axis));
        }
        lying("lies: head down", &|n, i| tip(i, 2.9 * (n as f32 / 60.0).min(1.0), [1.0, 0.0, 0.0]));
        lying("lies: down and up again every second", &|n, i| if n / 60 % 2 == 0 { tip(i, 1.571, [1.0, 0.0, 0.0]) });
        lying("lies: on and off every frame", &|n, i| if n % 2 == 0 { tip(i, 1.571, [0.0, 1.0, 0.0]) });
        lying("lies: limp on a bike", &|n, i| { tip(i, 1.2, [0.0, 1.0, 0.0]); i.ride = (n / 50 % 2) as f32; i.seat = true; });
        // Sitting on the ground, her legs before her.
        let sits = |i: &mut In| {
            let Some(t) = i.thighs else { return };
            let hip = mul(add(t[0].0, t[1].0), 0.5);
            let bend = |p: V3| if p[2] < hip[2] { [p[0], hip[1] + hip[2] - p[2], hip[2] - 0.04 + 0.1 * (p[1] - hip[1])] } else { p };
            for c in &mut i.caps { c.a = bend(c.a); c.b = bend(c.b); }
            i.thighs = Some(t.map(|l| (l.0, bend(l.1))));
            i.feel.grounded = true;
        };
        with("the ground comes and goes every frame", &|n, i| { if n % 3 == 0 { sits(i) } i.feel.grounded = n % 2 == 0; });
        with("sits on the ground", &|_, i| sits(i));
        with("sits down and gets up every 2 s", &|n, i| if n / 120 % 2 == 0 { sits(i) });
        with("sits every other frame", &|n, i| if n % 2 == 0 { sits(i) });
        // At the wheel: thighs level, shins down again, her body bent a little back.
        let drives = |i: &mut In| {
            let Some(t) = i.thighs else { return };
            let hip = mul(add(t[0].0, t[1].0), 0.5);
            let bend = |p: V3| { let s = hip[2] - p[2]; if s <= 0.0 { p } else if s < 0.42 { [p[0], hip[1] + s, hip[2] - 0.02] } else { [p[0], hip[1] + 0.42 + 0.7 * (s - 0.42), hip[2] - 0.02 - 0.7 * (s - 0.42)] } };
            for c in &mut i.caps { c.a = bend(c.a); c.b = bend(c.b); }
            i.thighs = Some(t.map(|l| (l.0, bend(l.1))));
            (i.calm, i.feel.grounded, i.feel.aboard) = (1.0, false, Some([0.45, 0.0, 0.0]));
        };
        with("car: at the wheel", &|_, i| drives(i));
        with("car: in and out every 2 s", &|n, i| if n / 120 % 2 == 0 { drives(i) });
        with("car: in and out every frame", &|n, i| if n % 2 == 0 { drives(i) });
        with("car: 45 m/s, braking to nothing and off again", &|n, i| { drives(i); i.moved = [0.0, if n / 90 % 2 == 0 { 45.0 } else { 0.0 } * i.dt, 0.0]; });
        with("car: round corners, 1.5 rad/s", &|n, i| { drives(i); i.moved = [0.0, 20.0 * i.dt, 0.0]; i.yaw = if n / 120 % 2 == 0 { 1.5 } else { -1.5 } * i.dt; });
        with("car: spins, 9 rad/s", &|_, i| { drives(i); i.yaw = 9.0 * i.dt; });
        with("car: other side every frame", &|n, i| { drives(i); i.feel.aboard = Some([if n % 2 == 0 { 0.4 } else { -0.4 }, 0.0, 0.0]); });
        with("car: which side is not a number", &|n, i| { drives(i); i.feel.aboard = Some(if n % 2 == 0 { [f32::NAN; 3] } else { [f32::INFINITY, 0.0, 0.0] }); });
        with("car: no thighs known", &|n, i| { drives(i); if n % 3 == 0 { i.thighs = None } });
        with("car: she dies at the wheel", &|n, i| { drives(i); if n > 100 { i.mood = Mood::Limp } });
        with("car: stands in it", &|_, i| { i.calm = 1.0; i.feel.aboard = Some([0.0; 3]); });
        with("car: from a bike into it and back", &|n, i| { drives(i); if n / 60 % 2 == 0 { (i.ride, i.seat, i.feel.aboard) = (1.0, true, None) } });
        with("car: sits on the ground, then drives", &|n, i| if n / 90 % 2 == 0 { sits(i) } else { drives(i) });
        cars(&defs, &base[0], &drives);
        with("seat: rides on it", &|_, i| { i.ride = 1.0; i.calm = 1.0; i.seat = true; });
        with("seat: comes and goes every frame", &|n, i| { i.ride = 1.0; i.calm = 1.0; i.seat = n % 2 == 0; });
        with("seat: on and off, 80 m/s", &|n, i| { i.ride = (n / 60 % 2) as f32; i.calm = i.ride; i.seat = true; i.moved = [0.0, 80.0 * i.dt, 0.0]; });
        // Standing still on it for a minute: does the tail come to rest?
        let p = &base[0]; let mut s = taped(&defs, 0.5); let mut last: Vec<V3> = vec![]; let mut most = [0f32; 6];
        for n in 0..3600 { s.step(&Frame { dt: 1.0 / 60.0, moved: [0.0; 3], yaw: 0.0, anchors: &p.anchors, capsules: &p.caps, thighs: p.thighs, calm: 1.0, ride: 1.0, mood: Mood::Usual, down: [0.0, 0.0, -1.0], seat: Some((f, Rigid { q: [0.0, 0.0, 0.0, 1.0], t: [0.0, -0.2, 0.3] })), feel: Feel::default() });
            let c = defs.iter().position(|d| d.kind == Kind::Tail).unwrap(); let x: Vec<V3> = (0..8).map(|k| ap(&s.delta(c, k), ap(&p.anchors[0], defs[c].points[k + 1]))).collect();
            if !last.is_empty() { let m = x.iter().zip(&last).map(|(a, b)| len(sub(*a, *b)) * 1e3).fold(0.0, f32::max); let k = n / 600; most[k] = most[k].max(m); } last = x; }
        println!("seat: standing still, most movement of the tail per frame in each 10 s, mm: {most:.2?}");
    }
    if want("many") {
        let mut many = defs.clone(); while many.len() < 40 { let mut d = defs[many.len() % 10].clone(); for p in &mut d.points { p[0] += 0.01; } d.side = [None; 2]; many.push(d); }
        say("many: 40 chains", drive(&mut new(&many), &many, &base, &|n| base[n].anchors.clone(), 0));
        let mut s = new(&many); let t = std::time::Instant::now(); for _ in 0..10 { for i in &base { frame(&mut s, i); } }
        println!("many: 40 chains, {} points: {:.0} us per frame", many.iter().map(|d| d.points.len()).sum::<usize>(), t.elapsed().as_secs_f64() * 1e6 / (10 * base.len()) as f64);
    }
    if want("fuzz") {
        // Everything at once, at random. Only panics and bad output count.
        let mut worst = Seen::default(); let mut frames = 0;
        for seed in 1..=60u64 {
            let mut r = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1); let mut s = if seed % 2 == 0 { new(&defs) } else { taped(&defs, 1.0) }; let mut v = base.clone();
            for i in &mut v {
                if r.u() < 0.1 { i.dt = [0.0, 1e-3, 0.25, 0.7, 3.0, nan, -1.0, 1e-9][r.n(8)]; }
                if r.u() < 0.05 { i.moved = [r.s() * 1e4, r.s() * 1e4, r.s() * 1e3]; }
                if r.u() < 0.05 { i.yaw = r.s() * 7.0; }
                if r.u() < 0.05 { for a in &mut i.anchors { *a = Rigid { q: qn([r.s(), r.s(), r.s(), r.s() + 1e-3]), t: [r.s(), r.s(), r.s()] }; } }
                if r.u() < 0.03 { let k = r.n(3); i.anchors[k].q[r.n(4)] = [nan, f32::INFINITY, 0.0][r.n(3)]; }
                if r.u() < 0.1 { let k = r.n(16); i.caps[k] = Capsule { a: [r.s(), r.s(), r.s()], b: [r.s(), nan * (r.u() < 0.3) as u8 as f32, r.s()], r: r.s() * 0.6 }; }
                if r.u() < 0.05 { let n = r.n(17); i.caps.truncate(n); }
                if r.u() < 0.05 { i.thighs = if r.u() < 0.5 { None } else { Some([([r.s(); 3], [r.s(); 3]), ([nan; 3], [r.s(); 3])]) }; }
                i.calm = r.u() * 3.0 - 1.0; i.ride = r.u() * 3.0 - 1.0; i.mood = MOODS[r.n(6)]; i.seat = r.u() < 0.8; i.reset = r.u() < 0.01;
            }
            let good: Vec<Vec<Rigid>> = base.iter().map(|b| b.anchors.clone()).collect();
            let w = drive(&mut s, &defs, &v, &|n| good[n].clone(), 0); frames += v.len();
            worst.bad += w.bad;
        }
        println!("fuzz: {frames} frames, bad outputs {}", worst.bad);
    }
}
