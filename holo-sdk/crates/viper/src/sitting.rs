//! What she does while she sits on the ground with nothing to do: she combs her tail, and late at night she dozes off.
//!
//! The game has her sit there by an animation of its own, which changes its pose now and then. This goes over it, on the
//! same bones as `loco`: at 0 nothing is touched, and nothing here knows which pose the game is in.
//!
//! Combing: her tail lies over her lap (`chains`, [`crate::chains::Feel::groom`]). One hand rests on it where it comes over
//! her leg, the other strokes the fur towards the tip, lifts off and comes back; now and then it picks at a spot, pats it
//! smooth or rests. Both hands go to the tail as it was drawn last, in her hips' own axes, so that they stay on it whatever
//! moves. An arm is solved from the shoulder to there; its elbow finds the most natural place that is not inside her.
//!
//! Dozing: her head sinks slowly forward and a little aside, she breathes deep, and once in a while the head sinks too far
//! and she starts up. The arms stay with the game's pose; a hand that holds up her chin keeps it where it is.
//!
//! Object space: metres, +X her right, +Y ahead, +Z up. In the rest pose she faces -Y.

use alloc::vec::Vec;
use core::sync::atomic::AtomicU32;

use crate::chains::{about, add, arc_of, atan2, blend, conj, cos, cross, curve, dot, exp, glide, length, mul, nearest, normal4, part_of, rotate, sin, smooth, soft_max, sqrt, sub, times, unit, Quat, V3};
use crate::loco::Pose;

/// Thousandths: how much she is to comb her tail, and to doze, set by the mod. It takes effect while she sits on the ground.
pub static GROOM: AtomicU32 = AtomicU32::new(0);
pub static DOZE: AtomicU32 = AtomicU32::new(0);
/// Counts the strokes through the fur, each as it begins, and how often she started up half awake.
pub static STROKES: AtomicU32 = AtomicU32::new(0);
pub static JERKS: AtomicU32 = AtomicU32::new(0);

// Places in `loco::BONES`.
const PELVIS: usize = 0;
const SPINE: [usize; 3] = [2, 3, 4];
const NECK: usize = 5;
const HEAD: usize = 6;
/// Clavicle, upper arm, forearm, hand follow each other; her left first. And thigh, calf, foot.
const ARMS: [usize; 2] = [7, 11];
const LEGS: [usize; 2] = [15, 18];
const COUNT: usize = 21;

/// How fast a hand follows its place on the tail at most, m/s.
const REACHES: f32 = 1.3;
/// Her hands don't wait longer than this for a tail that doesn't come, s.
const GIVES_UP: f32 = 5.0;

/// Coming to it and leaving it (about four and a half times this), s.
const COMES: f32 = 0.40;
const GOES: f32 = 0.085;
/// Her head comes up again a little slower than her hands let go, s: at their pace it would snap up.
const UP: f32 = 0.16;
/// The fur stands this much further out than the thickness the solver lets the tail lie on.
pub const FUR: f32 = 1.5;
/// How deep a hand lies in it, m, how far the palm's middle is before the wrist, and how far under it.
const PRESS: f32 = 0.012;
const PALM: f32 = 0.085;
const UNDER: f32 = 0.020;
/// From the tip, m: where the other hand holds the tail, and where strokes begin and end.
const HOLDS: f32 = 0.33;
const FROM: f32 = 0.27;
const TO: f32 = 0.04;
/// How far a wrist bends and a forearm is turned at most, degrees.
const WRIST: f32 = 58.0;
const TWIST: f32 = 80.0;
/// How far the joints of a hand laid flat are bent, degrees.
const FLAT: f32 = 5.0;
/// How high the hand comes back over the fur, m.
const LIFT: f32 = 0.040;
/// The most neck and head turn towards the hand together, degrees, and her back altogether.
const LOOKS: f32 = 32.0;
const LEANS: f32 = 16.0;
/// How much of the game's own turn of her head is left out for it.
const PLAIN: f32 = 0.8;
/// How far ahead she leans over it, as metres ahead per metre up.
const OVER: f32 = 0.10;
/// Dozing: how far down she faces with her head sunk, with it sunk too far, and up again after that, degrees; how much of it aside.
const SUNK: f32 = 40.0;
const TOO_FAR: f32 = 55.0;
const UP_AGAIN: f32 = 16.0;
const ASIDE: f32 = 0.28;
/// The most her head turns for it.
const NODS: f32 = 85.0;

/// What there is to know each frame.
pub struct Input<'a> {
    pub dt: f32,
    /// The wishes, 0 .. 1.
    pub groom: f32,
    pub doze: f32,
    /// `chains::Solver::tail` of the frame before.
    pub tail: Option<(Vec<V3>, &'a [f32], f32, f32)>,
}

/// What began in this frame.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Began {
    pub stroke: bool,
    pub jerk: bool,
}

/// An arm as it is made.
#[derive(Clone, Copy)]
struct Arm {
    /// The rest pose's turns of upper arm, forearm and hand, each from a frame with its x along the bone and its z along the
    /// elbow's axis (the hand: out of the palm).
    own: [Quat; 3],
    /// Out of the palm, in the hand's own axes.
    palm: V3,
    /// What a finger bends about, and which way the hand and its thumb point, in the rest pose.
    knuckles: V3,
    along: V3,
    thumb: V3,
    wrist: V3,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Does {
    Strokes,
    Returns,
    Picks,
    Pats(u32),
    Rests,
}

/// The hand that combs: how far from the tip it is, how high over the fur, how far round the tail.
struct Comb {
    does: Does,
    /// Seconds into it, and how long it takes.
    t: f32,
    over: f32,
    from: f32,
    to: f32,
    high: (f32, f32),
    round: (f32, f32),
    round_to: f32,
    /// Strokes until it does something else.
    more: u32,
    /// What comes after the way back.
    next: Does,
}

/// Her head while she dozes.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Nods {
    Sinks,
    TooFar,
    Starts,
    Awake,
}

pub struct Sitting {
    arms: [Arm; 2],
    /// Which way her face looks and where her eyes are, in the head's own axes; what turns the rest pose's hips.
    face: V3,
    eyes: V3,
    hips: Quat,
    /// Neck and head as they are in the rest pose, each within the bone before.
    plain: [Quat; 2],
    seed: u32,
    clock: f32,
    groom: (f32, f32),
    /// How much of her looking down at it shows.
    look: (f32, f32),
    /// How much of the way from over her lap down to the tail there her hands are.
    laid: (f32, f32),
    /// How long they have waited for it, s.
    idle: f32,
    /// Where each hand was to be last, and which way out of the fur, in the hips' axes.
    aims: [Option<(V3, V3)>; 2],
    /// From that place to each wrist, in her own axes (right, ahead, up).
    wrists: [Option<V3>; 2],
    /// The tail in the hips' axes, smoothed: place and its speed per point, and how thick.
    line: Vec<(V3, V3)>,
    thick: Vec<f32>,
    /// Seconds without a tail to be seen.
    lost: f32,
    /// The side it comes round: the hand on that side holds it.
    side: usize,
    comb: Comb,
    looks: [(f32, f32); 3],
    /// How far each elbow is swung up from where it hangs, radians, and how fast that changes.
    elbows: [Option<(f32, f32)>; 2],
    /// How far each hand's finger joints are bent, degrees, and how fast that changes.
    curls: [(f32, f32); 2],
    doze: (f32, f32),
    nods: Nods,
    left: f32,
    sunk: (f32, f32),
    aside: (f32, f32),
    aside_to: f32,
    propped: f32,
    breath: f32,
}

impl Sitting {
    /// `rest`: the rest pose of each of `loco::BONES`. `None` if a bone it needs is missing.
    pub fn new(rest: &[Option<Pose>]) -> Option<Self> {
        let at = |i: usize| rest.get(i).copied().flatten();
        let mut arms = Vec::new();
        for c in ARMS {
            let (u, f, h) = (at(c + 1)?, at(c + 2)?, at(c + 3)?);
            let (up, fore) = (sub(f.t, u.t), sub(h.t, f.t));
            let hinge = cross(up, fore);
            if length(up) < 0.05 || length(fore) < 0.05 || length(hinge) < 1.0e-4 {
                return None;
            }
            // The palm faces along the hand's z, to the side her middle is on.
            let z = rotate(h.q, [0.0, 0.0, 1.0]);
            let palm = if z[0] * h.t[0] < 0.0 { z } else { mul(z, -1.0) };
            let along = rotate(h.q, [1.0, 0.0, 0.0]);
            arms.push(Arm { knuckles: cross(along, palm), along, thumb: rotate(h.q, [0.0, 1.0, 0.0]), wrist: h.t, own: [times(conj(frame(up, hinge)), u.q), times(conj(frame(fore, hinge)), f.q), times(conj(frame(rotate(h.q, [1.0, 0.0, 0.0]), palm)), h.q)], palm: rotate(conj(h.q), palm) });
        }
        let (hips, chest, neck, head) = (at(PELVIS)?, at(NECK - 1)?, at(NECK)?, at(HEAD)?);
        Some(Self {
            arms: [arms[0], arms[1]], face: rotate(conj(head.q), [0.0, -1.0, 0.0]), eyes: rotate(conj(head.q), [0.0, -0.09, 0.075]), hips: conj(hips.q),
            plain: [times(conj(chest.q), neck.q), times(conj(neck.q), head.q)],
            seed: 0x5EED_1E55, clock: 0.0, groom: (0.0, 0.0), look: (0.0, 0.0), laid: (0.0, 0.0), idle: 0.0, aims: [None; 2], wrists: [None; 2], line: Vec::new(), thick: Vec::new(), lost: 0.0, side: 0,
            comb: Comb::new(), looks: [(0.0, 0.0); 3], elbows: [None; 2], curls: [(FLAT, 0.0); 2],
            doze: (0.0, 0.0), nods: Nods::Sinks, left: 9.0, sunk: (UP_AGAIN, 0.0), aside: (0.0, 0.0), aside_to: 1.0, propped: 0.0, breath: 0.0,
        })
    }

    /// How much of it shows: combing, dozing. (0 exactly: nothing.)
    pub fn shown(&self) -> [f32; 2] {
        [self.groom.0, self.doze.0]
    }

    /// Whether the tail lies there and her hands on it.
    pub fn at_it(&self) -> bool {
        self.groom.0 > 0.98 && self.laid.0 > 0.97
    }

    /// The hand that holds the tail: 0 her left.
    pub fn holds(&self) -> usize {
        self.side
    }

    /// How a finger of hers lies on the fur: how much of that shows, the hand's place in `loco::BONES`, and its turn against the hand, in
    /// the rest pose's axes. `nth`: which joint of the finger (the knuckle is 0), `knuckle`: the place of that one in the rest pose. (It
    /// bends round what is under it; the thumb hardly.)
    pub fn finger(&self, nth: usize, knuckle: V3) -> (f32, usize, Quat) {
        let side = (dot(knuckle, self.arms[1].wrist) > dot(knuckle, self.arms[0].wrist)) as usize;
        let arm = &self.arms[side];
        let d = sub(knuckle, arm.wrist);
        let thumb = dot(d, arm.thumb) > 0.6 * dot(d, arm.along);
        let bent = self.curls[side].0 * (nth as f32 + 1.0) * if thumb { 0.35 } else { 1.0 };
        (self.groom.0, ARMS[side] + 3, about(unit(arm.knuckles, [1.0, 0.0, 0.0]), bent.to_radians()))
    }

    /// Puts it over `pose` (each of `loco::BONES`, in object space).
    pub fn step(&mut self, input: Input, pose: &mut [Option<Pose>]) -> Began {
        let mut began = Began::default();
        let dt = if input.dt.is_finite() { input.dt.clamp(0.0, 0.1) } else { 0.0 };
        let wish = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let mut p = [Pose { q: [0.0, 0.0, 0.0, 1.0], t: [0.0; 3] }; COUNT];
        let whole = pose.len() >= COUNT && p.iter_mut().zip(pose.iter()).all(|(p, g)| match g {
            Some(g) if g.q.iter().chain(&g.t).all(|x| x.is_finite() && x.abs() < 1.0e3) => { *p = *g; true }
            _ => false,
        });
        let tail = input.tail.filter(|t| t.0.len() >= 4 && t.1.len() == t.0.len() && t.0.iter().flatten().chain(t.1).all(|x| x.is_finite() && x.abs() < 1.0e3));
        self.lost = if tail.is_some() { 0.0 } else { self.lost + dt };
        let (rests, laps) = tail.as_ref().map_or((0.0, 0.0), |t| (t.2, t.3));
        let sits = smooth((rests - 0.80) / 0.15);
        // (For a frame or two without an answer nothing changes.)
        let hold = !whole || tail.is_none() && self.lost < 0.15;
        let groom = if hold { self.groom.0 } else if self.idle > GIVES_UP { 0.0 } else { wish(input.groom) * sits };
        // (Her hands leave her chin first, and the tail comes in under them.)
        if !hold {
            self.laid = glide(self.laid.0, self.laid.1, smooth((laps - 0.30) / 0.40), 0.48, dt);
            self.idle = if laps > 0.2 || wish(input.groom) <= 0.0 { 0.0 } else { self.idle + dt };
        }
        if !(self.laid.0.is_finite() && self.laid.1.is_finite()) || groom <= 0.0 && self.groom.0 <= 0.0 {
            self.laid = (0.0, 0.0);
        }
        let doze = if hold { self.doze.0 } else { wish(input.doze) * sits * (1.0 - self.look.0) };
        for (now, want, goes) in [(&mut self.groom, groom, GOES), (&mut self.look, groom, UP), (&mut self.doze, doze, GOES)] {
            *now = glide(now.0, now.1, want, if want < now.0 { goes } else { COMES }, dt);
            if !now.0.is_finite() || !now.1.is_finite() || now.0 < 1.0e-3 && want < now.0.max(1.0e-3) {
                *now = (0.0, 0.0);
            }
            now.0 = now.0.min(1.0);
        }
        let combs = self.groom.0 > 0.0 || self.look.0 > 0.0;
        if !combs {
            self.line.clear();
            self.comb = Comb::new();
            self.elbows = [None; 2];
            self.aims = [None; 2];
            self.wrists = [None; 2];
        }
        if self.doze.0 <= 0.0 {
            (self.nods, self.left, self.sunk, self.aside, self.propped) = (Nods::Sinks, 9.0, (UP_AGAIN, 0.0), (0.0, 0.0), 0.0);
        }
        if !whole || !combs && self.doze.0 <= 0.0 {
            return began;
        }
        self.clock = (self.clock + dt) % 1000.0;
        let game = p;
        let hips = Pose { q: times(p[PELVIS].q, self.hips), t: p[PELVIS].t };
        let ahead = rotate(hips.q, [0.0, -1.0, 0.0]);
        let ahead = unit([ahead[0], ahead[1], 0.0], [0.0, 1.0, 0.0]);
        let axes = Axes { right: cross(ahead, [0.0, 0.0, 1.0]), ahead };
        if self.doze.0 > 0.0 {
            began.jerk = self.nod(&mut p, &axes, dt);
            for c in ARMS {
                // (Her hands stay where the game has them, whatever her back does.)
                carry(&mut p, c, game[c + 3].t, game[c + 3].q);
            }
        }
        if combs {
            if let Some((line, thick, ..)) = &tail {
                self.follow(line, thick, &hips, &axes, dt);
            }
            if self.line.len() >= 4 {
                began.stroke = self.combs(&mut p, &hips, &axes, dt);
            }
        }
        if p.iter().all(|b| b.q.iter().chain(&b.t).all(|x| x.is_finite())) {
            for (to, b) in pose.iter_mut().zip(p) {
                *to = Some(b);
            }
        } else {
            // (Never again, then: from the beginning.)
            (self.groom, self.look, self.doze) = ((0.0, 0.0), (0.0, 0.0), (0.0, 0.0));
            self.line.clear();
        }
        began
    }

    fn random(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed >> 8) as f32 / 16_777_216.0
    }

    /// Takes over where her tail is, in the hips' axes: there it hardly moves.
    fn follow(&mut self, line: &[V3], thick: &[f32], hips: &Pose, axes: &Axes, dt: f32) {
        let inside = |v: V3| rotate(conj(hips.q), sub(v, hips.t));
        if self.line.len() != line.len() {
            self.line = line.iter().map(|v| (inside(*v), [0.0; 3])).collect();
            self.thick = thick.to_vec();
            let half = line.len() / 2;
            self.side = (dot(sub(line[half], hips.t), axes.right) > 0.0) as usize;
            // The hand starts out where she looks.
            self.looks = [(0.0, 0.0); 3];
        }
        for ((p, v), to) in self.line.iter_mut().zip(line) {
            let to = inside(*to);
            for i in 0..3 {
                (p[i], v[i]) = glide(p[i], v[i], to[i], 0.05, dt);
            }
        }
        for (r, to) in self.thick.iter_mut().zip(thick) {
            *r += (to - *r) * (1.0 - exp(-dt / 0.3));
        }
    }

    /// Both hands on her tail, her eyes on it. Whether a stroke began.
    fn combs(&mut self, p: &mut [Pose; COUNT], hips: &Pose, axes: &Axes, dt: f32) -> bool {
        let (w, look) = (self.groom.0, self.look.0);
        let laid = self.laid.0.clamp(0.0, 1.0);
        let stroke = laid > 0.9 && self.comb.step(&mut self.seed, dt) && w > 0.5;
        // Her back first: upright over her lap and a little into it, whatever she leaned on before.
        let up = sub(p[NECK].t, p[PELVIS].t);
        let (x, y, z) = (dot(up, axes.right), dot(up, axes.ahead), up[2].max(0.1));
        let to = add(add(mul(axes.right, 0.35 * x), mul(axes.ahead, z * (OVER + 0.35 * (y / z - OVER)))), [0.0, 0.0, z]);
        let turn = part_of(within(arc_of(up, to), LEANS), look / SPINE.len() as f32);
        for i in SPINE {
            bend(p, i, NECK - 1, turn);
        }
        let line: Vec<V3> = self.line.iter().map(|l| add(rotate(hips.q, l.0), hips.t)).collect();
        let tail = Fur::new(&line, &self.thick);
        let works = 1 - self.side;
        let mut hand = [0.0; 3];
        for side in 0..2 {
            let c = ARMS[side];
            let game = *p;
            let out = mul(axes.right, if side == 1 { 1.0 } else { -1.0 });
            let (from_tip, high, round) = if side == works {
                (self.comb.place(), self.comb.high.0 + self.comb.pats(), self.comb.round.0)
            } else {
                // (It lies still, as still as a hand does.)
                (HOLDS + 0.012 * sin(0.61 * self.clock) + 0.006 * sin(1.13 * self.clock), 0.0, 0.0)
            };
            let (at, along, r) = tail.at(from_tip);
            // Out of the fur: up and towards her, where a hand comes from; the one that holds it lies over its outer side.
            let top = if side == works { add([0.0, 0.0, 1.0], mul(axes.ahead, sin(round) - 0.55)) } else { add([0.0, 0.0, 1.0], add(mul(out, 0.7), mul(axes.ahead, -0.3))) };
            let n = unit(sub(top, mul(along, dot(top, along))), [0.0, 0.0, 1.0]);
            let fur = tail.out_of(add(at, mul(n, FUR * r - PRESS)), n);
            let fur = add(fur, mul(n, high));
            let wait = add(hips.t, add(mul(out, 0.16), add(mul(axes.ahead, 0.32), [0.0, 0.0, 0.34])));
            let fur = blend(wait, fur, laid);
            // (While the tail still turns under it, the next place on it may be another one at once: her hand goes there.)
            let inside = |v: V3| rotate(conj(hips.q), v);
            let (mut to, mut way) = (inside(sub(fur, hips.t)), inside(n));
            if let Some((was, up)) = self.aims[side] {
                let d = sub(to, was);
                to = add(was, mul(d, (REACHES * dt / length(d).max(1.0e-6)).min(1.0)));
                way = unit(blend(up, way, 1.0 - exp(-dt / 0.06)), way);
            }
            self.aims[side] = Some((to, way));
            let (fur, n) = (add(hips.t, rotate(hips.q, to)), rotate(hips.q, way));
            // The fingers lie over it, trailing the stroke.
            let fingers = if side == works { sub(mul(axes.ahead, 0.8), mul(along, 0.45)) } else { sub(mul(axes.ahead, 0.7), mul(out, 0.7)) };
            self.reach(p, c, fur, n, fingers, out, axes, dt);
            self.mix(&game, p, c, if side == works { w * laid } else { w });
            // Round it, straighter for a pat, and pinching at what they pick.
            let curl = if side == works { self.comb.curl() } else { 13.0 };
            self.curls[side] = glide(self.curls[side].0, self.curls[side].1, curl, 0.07, dt);
            if side == works {
                hand = blend(fur, tail.at(0.5 * (FROM + TO)).0, 0.35);
            }
        }
        // Her eyes follow the hand, her head not quite.
        let inside = rotate(conj(hips.q), sub(hand, hips.t));
        let fresh = self.looks == [(0.0, 0.0); 3];
        for (s, to) in self.looks.iter_mut().zip(inside) {
            *s = if fresh { (to, 0.0) } else { glide(s.0, s.1, to, 0.22, dt) };
        }
        let to = add(rotate(hips.q, self.looks.map(|s| s.0)), hips.t);
        self.plainly(p, look);
        let sees = add(p[HEAD].t, rotate(p[HEAD].q, self.eyes));
        let turn = arc_of(rotate(p[HEAD].q, self.face), sub(to, sees));
        let turn = within(part_of(turn, 0.8), LOOKS);
        bend(p, NECK, HEAD, part_of(turn, 0.4 * look));
        bend(p, HEAD, HEAD, part_of(turn, 0.6 * look));
        stroke
    }

    /// Her head and neck as they are when she looks at nothing: what she does with them starts from there, not from wherever the
    /// game has them.
    fn plainly(&self, p: &mut [Pose; COUNT], w: f32) {
        for i in [NECK, HEAD] {
            let turn = times(times(p[i - 1].q, self.plain[i - NECK]), conj(p[i].q));
            bend(p, i, HEAD, part_of(turn, PLAIN * w));
        }
    }

    /// Her head and breath while she dozes. Whether she started up.
    fn nod(&mut self, p: &mut [Pose; COUNT], axes: &Axes, dt: f32) -> bool {
        let w = self.doze.0.min(1.0);
        let mut jerk = false;
        // A hand at her chin holds the head up.
        let chin = add(p[HEAD].t, rotate(p[HEAD].q, mul(self.eyes, 0.5)));
        let near = ARMS.iter().map(|c| length(sub(add(p[c + 3].t, rotate(p[c + 3].q, [PALM, 0.0, 0.0])), chin))).fold(1.0, f32::min);
        let propped = smooth((0.29 - near) / 0.10);
        self.propped += (propped - self.propped) * (1.0 - exp(-dt / 0.15));
        self.left -= dt;
        if self.left <= 0.0 {
            let r = self.random();
            (self.nods, self.left) = match self.nods {
                Nods::Sinks => (Nods::TooFar, 0.55 + 0.2 * r),
                Nods::TooFar => {
                    jerk = w > 0.5;
                    (Nods::Starts, 0.40)
                }
                Nods::Starts => (Nods::Awake, 0.7 + 1.3 * r),
                Nods::Awake => {
                    if self.random() < 0.5 {
                        self.aside_to = -self.aside_to;
                    }
                    (Nods::Sinks, 11.0 + 22.0 * r * r)
                }
            };
        }
        let (to, tau) = match self.nods {
            Nods::Sinks => (SUNK, 1.7),
            Nods::TooFar => (TOO_FAR, 0.24),
            Nods::Starts => (UP_AGAIN, 0.085),
            Nods::Awake => (UP_AGAIN + 2.0, 0.5),
        };
        self.sunk = glide(self.sunk.0, self.sunk.1, to, tau, dt);
        self.aside = glide(self.aside.0, self.aside.1, self.aside_to * to * ASIDE, tau.max(0.12), dt);
        // Slow and deep: in quicker than out, then nothing for a moment.
        self.breath = (self.breath + dt / (4.9 + 0.5 * sin(0.21 * self.clock))) % 1.0;
        let b = self.breath;
        let air = if b < 0.36 { smooth(b / 0.36) } else { 1.0 - smooth((b - 0.36) / 0.50) };
        // Her back sinks in a little and lifts with each breath. (Down for the face is clockwise about her right.)
        let free = w * (1.0 - 0.9 * self.propped);
        let slump = 0.13 * self.sunk.0 * free - 1.7 * air * w;
        for i in [SPINE[1], SPINE[2]] {
            bend(p, i, NECK - 1, about(axes.right, -0.5 * slump.to_radians()));
        }
        self.plainly(p, free);
        let down = (self.sunk.0 - 1.5 * air).to_radians();
        let to = add(mul(axes.ahead, cos(down)), [0.0, 0.0, -sin(down)]);
        let turn = times(about(axes.ahead, self.aside.0.to_radians()), within(arc_of(rotate(p[HEAD].q, self.face), to), NODS));
        bend(p, NECK, HEAD, part_of(turn, 0.45 * free));
        bend(p, HEAD, HEAD, part_of(turn, 0.55 * free));
        jerk
    }

    /// Lays the hand of arm `c` on `fur`, the palm against `n`, the fingers about along `fingers`.
    #[allow(clippy::too_many_arguments)]
    fn reach(&mut self, p: &mut [Pose; COUNT], c: usize, fur: V3, n: V3, fingers: V3, out: V3, axes: &Axes, dt: f32) {
        let side = (c == ARMS[1]) as usize;
        let arm = &self.arms[side];
        let from = p[c + 1].t;
        let (a, b) = (length(sub(p[c + 2].t, from)), length(sub(p[c + 3].t, p[c + 2].t)));
        let body = Inside::new(p);
        let palm = mul(n, -1.0);
        // The turns of the bones for an elbow and a wrist, and the hand's as she would have it and as a wrist lets her.
        let bones = |elbow: V3, wrist: V3| {
            let (up, fore) = (sub(elbow, from), sub(wrist, elbow));
            let hinge = cross(up, fore);
            let q = normal4(times(frame(fore, hinge), arm.own[1]));
            let way = unit(add(unit(sub(fingers, mul(n, dot(fingers, n))), axes.ahead), mul(unit(sub(fore, mul(n, dot(fore, n))), axes.ahead), 0.8)), axes.ahead);
            (normal4(times(frame(up, hinge), arm.own[0])), q, times(conj(q), times(frame(way, palm), arm.own[2])))
        };
        // (From where it was: the rounds below would else swing between two answers now and then.)
        let last = self.wrists[side].map(|w| add(add(mul(axes.right, w[0]), mul(axes.ahead, w[1])), [0.0, 0.0, w[2]]));
        let mut wrist = match last {
            Some(w) => add(fur, w),
            None => sub(add(fur, mul(n, UNDER)), mul(unit(fingers, axes.ahead), PALM)),
        };
        let mut best = (wrist, p[c + 1].q, p[c + 2].q, p[c + 3].q);
        for round in 0..4 {
            wrist = in_reach(from, wrist, a, b);
            let dir = unit(sub(wrist, from), [0.0, 0.0, -1.0]);
            // Down, out and a little back, but not in her body or thighs, and not with the hand bent off. All ways round are weighed
            // against each other, so that it moves smoothly when they change.
            let like = add(add(mul(out, 0.62), [0.0, 0.0, -0.70]), mul(axes.ahead, -0.25));
            let pole = unit(sub(like, mul(dir, dot(like, dir))), out);
            let at = |phi: f32| elbow_at(from, wrist, a, b, rotate(about(dir, if side == 1 { -phi } else { phi }), pole));
            let (mut all, mut sum) = (0.0, 0.0);
            for k in -8..=12 {
                let phi = 0.125 * k as f32;
                let e = at(phi);
                let deep = body.deep(e, 0.045) + body.deep(blend(e, wrist, 0.4), 0.035) + 0.7 * body.deep(blend(from, e, 0.6), 0.02);
                let (twist, bent) = parts(bones(e, wrist).2);
                let strain = |angle: f32, most: f32| { let u = angle / most.to_radians(); u * u * u * u };
                let weight = exp(-(phi * phi / 0.30 + 120.0 * deep + 2.0 * strain(twist, TWIST) + 2.0 * strain(bent, WRIST)));
                all += weight;
                sum += weight * phi;
            }
            // (Once a frame, and not faster than an elbow goes.)
            if round == 0 {
                let to = sum / all.max(1.0e-30);
                let e = &mut self.elbows[side];
                *e = match *e {
                    Some((phi, v)) => Some(glide(phi, v, to, 0.12, dt)),
                    None => Some((to, 0.0)),
                };
            }
            let elbow = at(self.elbows[side].map_or(0.0, |e| e.0));
            let (upper, fore, hand) = bones(elbow, wrist);
            let hand = normal4(times(fore, eased(hand)));
            best = (elbow, upper, fore, hand);
            // The palm on the fur, however the hand is turned now.
            let next = sub(fur, add(mul(rotate(hand, [1.0, 0.0, 0.0]), PALM), mul(rotate(hand, arm.palm), UNDER)));
            wrist = if last.is_some() { blend(wrist, next, 0.5) } else { next };
            if let Some(w) = last {
                let d = sub(sub(wrist, fur), w);
                wrist = add(add(fur, w), mul(d, (REACHES * dt / length(d).max(1.0e-6)).min(1.0)));
            }
        }
        let to = sub(wrist, fur);
        self.wrists[side] = Some([dot(to, axes.right), dot(to, axes.ahead), to[2]]);
        // (The elbow of the last round, for the wrist of the last round.)
        let (elbow, upper, fore, hand) = best;
        let long = |q: Quat, own: Quat| rotate(q, rotate(conj(own), [1.0, 0.0, 0.0]));
        p[c + 1].q = upper;
        p[c + 2] = Pose { q: fore, t: elbow };
        p[c + 3] = Pose { q: hand, t: add(elbow, mul(long(fore, arm.own[1]), b)) };
    }

    /// Between the game's arm and hers: the hand swings over about the shoulder, the elbow round the line from there to it.
    fn mix(&self, game: &[Pose; COUNT], p: &mut [Pose; COUNT], c: usize, w: f32) {
        if w >= 1.0 {
            return;
        }
        let from = p[c + 1].t;
        let turn = times(p[c].q, conj(game[c].q));
        let theirs = [c + 1, c + 2, c + 3].map(|i| Pose { q: times(turn, game[i].q), t: add(from, rotate(turn, sub(game[i].t, game[c + 1].t))) });
        let hers = [p[c + 1], p[c + 2], p[c + 3]];
        let far = |arm: &[Pose; 3]| sub(arm[2].t, from);
        let (a, b) = (length(sub(hers[1].t, from)), length(sub(hers[2].t, hers[1].t)));
        let (d0, d1) = (far(&theirs), far(&hers));
        let whole = arc_of(d0, d1);
        let pole = |arm: &[Pose; 3], d: V3, on: Quat| {
            let (e, d) = (sub(arm[1].t, from), unit(d, [0.0, 0.0, -1.0]));
            rotate(on, unit(sub(e, mul(d, dot(e, d))), cross(d, [0.0, 0.0, 1.0])))
        };
        let (on, back) = (part_of(whole, w), conj(part_of(whole, 1.0 - w)));
        let dir = unit(rotate(on, d0), [0.0, 0.0, -1.0]);
        let wrist = add(from, mul(dir, (length(d0) + (length(d1) - length(d0)) * w).min((a + b) * 0.9995)));
        let side = blend(pole(&theirs, d0, on), pole(&hers, d1, back), w);
        let side = unit(sub(side, mul(dir, dot(side, dir))), cross(dir, [0.0, 0.0, 1.0]));
        let elbow = elbow_at(from, wrist, a, b, side);
        // (Each bone from both, laid where it is now: they differ only by a turn about its length.)
        let bone = |i: usize, start: V3, end: V3| {
            let laid = |arm: &[Pose; 3]| times(arc_of(sub(arm[i + 1].t, arm[i].t), sub(end, start)), arm[i].q);
            between(laid(&theirs), laid(&hers), w)
        };
        let (upper, fore) = (bone(0, from, elbow), bone(1, elbow, wrist));
        let bent = |arm: &[Pose; 3]| times(conj(arm[1].q), arm[2].q);
        p[c + 1].q = upper;
        p[c + 2] = Pose { q: fore, t: elbow };
        p[c + 3] = Pose { q: normal4(times(fore, between(bent(&theirs), bent(&hers), w))), t: wrist };
        // Half way it may still go through a thigh: round it, then.
        let half = smooth(4.0 * w * (1.0 - w));
        if half > 0.0 {
            let hand = p[c + 3];
            let palm = add(hand.t, rotate(hand.q, [0.06, 0.0, 0.0]));
            let out = Inside::new(p).way_out(palm, -0.015);
            if length(out) > 0.0 {
                carry(p, c, add(hand.t, mul(out, half)), hand.q);
            }
        }
    }
}

impl Comb {
    fn new() -> Self {
        Comb { does: Does::Rests, t: 0.0, over: 1.2, from: FROM, to: FROM, high: (0.0, 0.0), round: (0.0, 0.0), round_to: 0.0, more: 3, next: Does::Strokes }
    }

    /// How far from the tip the hand is.
    fn place(&self) -> f32 {
        let u = (self.t / self.over.max(1.0e-3)).clamp(0.0, 1.0);
        let at = self.from + (self.to - self.from) * u * u * u * (10.0 - 15.0 * u + 6.0 * u * u);
        // Picking: small tugs, in twos and threes.
        let picks = if self.does == Does::Picks { smooth(self.t / 0.3) * smooth((self.over - self.t) / 0.3) } else { 0.0 };
        at - picks * 0.006 * (sin(13.0 * self.t) + 0.6 * sin(8.3 * self.t + 1.0)) * smooth(0.5 + 1.2 * sin(2.4 * self.t))
    }

    /// How far each joint of its fingers is bent, degrees.
    fn curl(&self) -> f32 {
        match self.does {
            Does::Pats(_) => FLAT,
            Does::Picks => 17.0 + 9.0 * sin(8.3 * self.t),
            _ => 11.0,
        }
    }

    /// How high a pat has it.
    fn pats(&self) -> f32 {
        match self.does {
            Does::Pats(n) => {
                let s = sin(core::f32::consts::PI * n as f32 * (self.t / self.over).clamp(0.0, 1.0));
                0.028 * s * s
            }
            _ => 0.0,
        }
    }

    /// Whether a stroke began.
    fn step(&mut self, seed: &mut u32, dt: f32) -> bool {
        let mut random = || {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 17;
            *seed ^= *seed << 5;
            (*seed >> 8) as f32 / 16_777_216.0
        };
        self.t += dt;
        let mut began = false;
        if self.t >= self.over {
            // (No pause of exactly nothing: what is left of the frame counts.)
            let here = self.to;
            self.t = (self.t - self.over).min(dt);
            self.from = here;
            let (a, b, c) = (random(), random(), random());
            (self.does, self.to, self.over) = match self.does {
                Does::Returns => match self.next {
                    Does::Strokes => {
                        began = true;
                        self.more = self.more.saturating_sub(1);
                        // Mostly down to the tip, now and then only part of the way.
                        let to = if a < 0.25 { here - 0.12 - 0.08 * b } else { TO + 0.06 * b };
                        let to = to.clamp(TO, here - 0.08);
                        (Does::Strokes, to, (1.2 + 1.2 * c).max(5.0 * (here - to)))
                    }
                    d => (d, here, match d { Does::Pats(n) => n as f32 * (0.40 + 0.10 * a), Does::Picks => 1.8 + 1.8 * a, _ => 1.2 + 1.8 * a }),
                },
                // From the fur back to where the next one begins, or straight on with what she stopped for.
                was => {
                    self.next = if self.more > 0 {
                        Does::Strokes
                    } else {
                        self.more = 3 + (4.0 * c) as u32;
                        if matches!(was, Does::Picks) || a < 0.3 { Does::Pats(2 + (2.5 * b) as u32) } else if a < 0.75 { Does::Picks } else { Does::Rests }
                    };
                    let to = if self.next == Does::Strokes { FROM - 0.09 * b } else { 0.16 + 0.14 * b };
                    self.round_to = 0.5 * c - 0.25;
                    (Does::Returns, to, 0.62 + 1.0 * (to - here).abs() + 0.25 * a)
                }
            };
        }
        // Off the fur for the way back, as the stroke ends, and on it again before the next.
        let left = self.over - self.t;
        let lifts = self.does == Does::Returns && left > 0.26 || self.does == Does::Strokes && left < 0.10;
        self.high = glide(self.high.0, self.high.1, if lifts { LIFT } else { 0.0 }, 0.075, dt);
        self.round = glide(self.round.0, self.round.1, self.round_to, 0.3, dt);
        began
    }
}

/// Level axes of her hips.
struct Axes {
    right: V3,
    ahead: V3,
}

/// Her tail as a smooth line with a thickness, by the distance from its tip.
struct Fur {
    line: Vec<V3>,
    /// From the tip, m.
    far: Vec<f32>,
    thick: Vec<f32>,
}

impl Fur {
    fn new(points: &[V3], thick: &[f32]) -> Self {
        let line = curve(points);
        let mut far = alloc::vec![0.0; line.len()];
        for i in (0..line.len() - 1).rev() {
            far[i] = far[i + 1] + length(sub(line[i + 1], line[i]));
        }
        let per = (line.len() - 1) as f32 / (points.len() - 1) as f32;
        let thick = (0..line.len()).map(|i| {
            let s = i as f32 / per;
            let k = (s as usize).min(thick.len() - 2);
            thick[k] + (thick[k + 1] - thick[k]) * (s - k as f32)
        }).collect();
        Fur { line, far, thick }
    }

    /// `p`, out along `n` until it is no deeper than a hand lies in the fur, whichever part of the tail that is: it is thicker further up,
    /// and it bends.
    fn out_of(&self, mut p: V3, n: V3) -> V3 {
        for _ in 0..3 {
            let deep = self.line.iter().zip(&self.thick).map(|(c, r)| FUR * r - length(sub(p, *c))).fold(f32::MIN, f32::max);
            p = add(p, mul(n, (deep - PRESS).max(0.0)));
        }
        p
    }

    /// Its middle, which way it runs towards the tip, and how thick it is.
    fn at(&self, from_tip: f32) -> (V3, V3, f32) {
        let last = self.line.len() - 1;
        let i = self.far.iter().position(|f| *f <= from_tip).unwrap_or(last).clamp(1, last);
        let u = ((self.far[i - 1] - from_tip) / (self.far[i - 1] - self.far[i]).max(1.0e-6)).clamp(0.0, 1.0);
        let along = |k: usize| unit(sub(self.line[(k + 3).min(last)], self.line[k.saturating_sub(3)]), [0.0, 1.0, 0.0]);
        (blend(self.line[i - 1], self.line[i], u), unit(blend(along(i - 1), along(i), u), [0.0, 1.0, 0.0]), self.thick[i - 1] + (self.thick[i] - self.thick[i - 1]) * u)
    }
}

/// Turns bone `i` and everything up to `last` that hangs on it about its joint. (Above her hips a bone's own come after it; a
/// spine's are all up to the hands.)
fn bend(p: &mut [Pose; COUNT], i: usize, last: usize, q: Quat) {
    let last = if last < NECK { ARMS[1] + 3 } else { last };
    let at = p[i].t;
    for b in &mut p[i..=last] {
        *b = Pose { q: normal4(times(q, b.q)), t: add(at, rotate(q, sub(b.t, at))) };
    }
}

/// Brings an arm's hand to `to`, the elbow about where it is.
fn carry(p: &mut [Pose; COUNT], c: usize, to: V3, hand: Quat) {
    let (a, b) = (length(sub(p[c + 2].t, p[c + 1].t)), length(sub(p[c + 3].t, p[c + 2].t)));
    let from = p[c + 1].t;
    let wrist = in_reach_of(from, to, (a + b) * 0.9995);
    let dir = unit(sub(wrist, from), [0.0, 0.0, -1.0]);
    let off = sub(p[c + 2].t, from);
    let pole = unit(sub(off, mul(dir, dot(off, dir))), cross(dir, [0.0, 0.0, 1.0]));
    let elbow = elbow_at(from, wrist, a, b, pole);
    let (up, fore) = (arc_of(off, sub(elbow, from)), arc_of(sub(p[c + 3].t, p[c + 2].t), sub(wrist, elbow)));
    p[c + 1].q = normal4(times(up, p[c + 1].q));
    p[c + 2] = Pose { q: normal4(times(fore, p[c + 2].q)), t: elbow };
    p[c + 3] = Pose { q: hand, t: wrist };
}

/// `q`, softly held to at most `degrees`.
fn within(q: Quat, degrees: f32) -> Quat {
    let s = sqrt(q[0] * q[0] + q[1] * q[1] + q[2] * q[2]);
    let angle = 2.0 * atan2(s, q[3].abs());
    let most = degrees.to_radians();
    if angle < 1.0e-5 {
        return q;
    }
    // (Nearly all of a small turn, never more than `most`.)
    let u = angle / most;
    let u4 = u * u * u * u;
    part_of(q, 1.0 / sqrt(sqrt(1.0 + u4)))
}

/// A frame with its x along `x` and its z near `z`, as a turn.
fn frame(x: V3, z: V3) -> Quat {
    let x = unit(x, [1.0, 0.0, 0.0]);
    let q = arc_of([1.0, 0.0, 0.0], x);
    let z = unit(sub(z, mul(x, dot(x, z))), rotate(q, [0.0, 0.0, 1.0]));
    let (a, b) = (rotate(q, [0.0, 0.0, 1.0]), rotate(q, [0.0, 1.0, 0.0]));
    normal4(times(about(x, atan2(-dot(z, b), dot(z, a))), q))
}

/// `to`, or as far towards it as an arm goes without being stretched or folded.
fn in_reach(from: V3, to: V3, a: f32, b: f32) -> V3 {
    let to = in_reach_of(from, to, 0.965 * (a + b));
    let d = sub(to, from);
    let l = length(d);
    let least = 0.37 * (a + b);
    add(from, mul(unit(d, [0.0, 0.0, -1.0]), soft_max(l, least, 0.02)))
}
fn in_reach_of(from: V3, to: V3, most: f32) -> V3 {
    let d = sub(to, from);
    let l = length(d);
    add(from, mul(unit(d, [0.0, 0.0, -1.0]), -soft_max(-l, -most, 0.004)))
}

/// Where an elbow is that sticks out towards `pole` (at right angles to the way from `from` to `to`, length 1).
fn elbow_at(from: V3, to: V3, a: f32, b: f32, pole: V3) -> V3 {
    let d = sub(to, from);
    let r = length(d).max(1.0e-4);
    let along = (a * a + r * r - b * b) / (2.0 * r);
    add(from, add(mul(d, along / r), mul(pole, sqrt((a * a - along * along).max(0.0)))))
}

/// What an elbow stays out of: her trunk and her thighs.
struct Inside([(V3, V3, f32); 4]);

impl Inside {
    fn new(p: &[Pose; COUNT]) -> Self {
        let leg = |l: usize| (p[l].t, p[l + 1].t, 0.095);
        Inside([(p[PELVIS].t, p[SPINE[1]].t, 0.135), (p[SPINE[1]].t, blend(p[SPINE[2]].t, p[NECK].t, 0.7), 0.125), leg(LEGS[0]), leg(LEGS[1])])
    }

    /// How deep a ball at `q` is in them, all together.
    fn deep(&self, q: V3, r: f32) -> f32 {
        self.0.iter().map(|c| (c.2 + r - length(sub(q, nearest(c.0, c.1, q)))).max(0.0)).sum()
    }

    /// Which way and how far it has to go to be out of them.
    fn way_out(&self, q: V3, r: f32) -> V3 {
        self.0.iter().fold([0.0; 3], |out, c| {
            let d = sub(add(q, out), nearest(c.0, c.1, add(q, out)));
            add(out, mul(unit(d, [0.0, 0.0, 1.0]), (c.2 + r - length(d)).max(0.0)))
        })
    }
}

/// A hand's turn against the forearm: how far about its length, and how far it is bent, radians.
fn parts(q: Quat) -> (f32, f32) {
    let q = if q[3] < 0.0 { q.map(|x| -x) } else { q };
    (2.0 * atan2(q[0], q[3]), 2.0 * atan2(sqrt(q[1] * q[1] + q[2] * q[2]), sqrt(q[0] * q[0] + q[3] * q[3])))
}

/// The same as far as a wrist goes.
fn eased(q: Quat) -> Quat {
    let (twist, _) = parts(q);
    let about_x = about([1.0, 0.0, 0.0], twist);
    times(within(about_x, TWIST), within(times(conj(about_x), q), WRIST))
}

/// `a` turned towards `b`, the shorter way.
fn between(a: Quat, b: Quat, w: f32) -> Quat {
    let turn = normal4(times(conj(a), b));
    normal4(times(a, part_of(if turn[3] < 0.0 { turn.map(|x| -x) } else { turn }, w)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chains::{Capsule, ChainDef, Feel, Frame, Kind, Mood, Rigid, Solver};
    use alloc::vec;

    /// The rest pose, facing -Y (places, and the turns of the bones that matter).
    const REST: [(V3, Quat); COUNT] = [
        ([0.0, 0.0, -0.0317], [-0.707, 0.0, 0.707, 0.0]), ([0.0, 0.0, -0.0201], [0.705, -0.053, 0.705, -0.053]), ([0.0, -0.0083, 0.0352], [0.707, 0.017, 0.707, 0.017]),
        ([0.0, -0.0054, 0.094], [0.703, 0.073, 0.703, 0.073]), ([0.0, 0.0075, 0.1553], [0.699, 0.11, 0.699, 0.11]), ([0.0, 0.0276, 0.4191], [0.69, -0.153, 0.69, -0.153]),
        ([0.0, -0.0156, 0.5551], [0.707, 0.0, 0.707, 0.0]),
        ([0.0274, -0.0114, 0.3824], [0.995, 0.1, -0.026, -0.017]), ([0.1572, 0.0151, 0.376], [0.935, -0.048, -0.351, 0.018]), ([0.3608, -0.013, 0.198], [0.885, -0.273, -0.361, 0.112]), ([0.5161, -0.1613, 0.0457], [0.885, -0.273, -0.361, 0.112]),
        ([-0.0274, -0.0114, 0.3824], [-0.026, -0.017, 0.995, 0.1]), ([-0.1572, 0.0151, 0.376], [-0.351, 0.018, 0.935, -0.048]), ([-0.3608, -0.013, 0.198], [-0.361, 0.112, 0.885, -0.273]), ([-0.5161, -0.1613, 0.0457], [-0.361, 0.112, 0.885, -0.273]),
        ([0.0916, -0.004, -0.0932], [-0.732, -0.027, 0.681, -0.005]), ([0.1212, 0.0094, -0.5097], [-0.729, -0.063, 0.68, 0.029]), ([0.1485, 0.0638, -0.9199], [-0.595, 0.378, 0.583, -0.404]),
        ([-0.0916, -0.004, -0.0932], [-0.681, 0.005, 0.732, 0.027]), ([-0.1212, 0.0094, -0.5097], [-0.68, -0.029, 0.729, 0.063]), ([-0.1485, 0.0638, -0.9199], [-0.583, 0.404, 0.595, -0.378]),
    ];
    fn rest() -> Vec<Option<Pose>> {
        REST.iter().map(|r| Some(Pose { q: normal4(r.1), t: r.0 })).collect()
    }

    /// Cross-legged on the ground, facing +Y, her arms as in the rest pose.
    fn seated() -> Vec<Option<Pose>> {
        let half = [0.0, 0.0, 1.0, 0.0];
        let mut p: Vec<Pose> = REST.iter().map(|r| Pose { q: normal4(times(half, r.1)), t: rotate(half, r.0) }).collect();
        for (l, x) in [(15, -1.0f32), (18, 1.0)] {
            for (i, at) in [(l + 1, [0.31 * x, 0.35, 0.03]), (l + 2, [-0.05 * x, 0.30, -0.16])] {
                p[i].t = at;
            }
        }
        p.into_iter().map(Some).collect()
    }

    /// A tail over her lap: it comes round her left (`x` -1) or right side.
    fn tail(x: f32) -> (Vec<V3>, Vec<f32>) {
        let line = [[0.0, -0.04, -0.03], [0.105, -0.10, 0.03], [0.234, -0.09, 0.07], [0.32, 0.02, 0.10], [0.36, 0.13, 0.15], [0.34, 0.27, 0.19], [0.26, 0.42, 0.18], [0.15, 0.47, 0.14], [0.04, 0.48, 0.13]];
        (line.iter().map(|p| [p[0] * x, p[1], p[2]]).collect(), vec![0.040, 0.051, 0.085, 0.092, 0.095, 0.088, 0.068, 0.041, 0.028])
    }

    const DT: f32 = 1.0 / 60.0;

    struct Bench { s: Sitting, tail: (Vec<V3>, Vec<f32>), game: Vec<Option<Pose>> }
    impl Bench {
        fn new(side: f32) -> Self {
            Bench { s: Sitting::new(&rest()).unwrap(), tail: tail(side), game: seated() }
        }
        fn step(&mut self, groom: f32, doze: f32) -> (Vec<Pose>, Began) {
            let mut p = self.game.clone();
            let began = self.s.step(Input { dt: DT, groom, doze, tail: Some((self.tail.0.clone(), &self.tail.1, 1.0, 1.0)) }, &mut p);
            (p.into_iter().map(|p| p.unwrap()).collect(), began)
        }
        /// How far the middle of a palm is from the fur's surface.
        fn off(&self, p: &[Pose], c: usize) -> f32 {
            let hand = p[c + 3];
            let palm = add(hand.t, add(mul(rotate(hand.q, [1.0, 0.0, 0.0]), PALM), mul(rotate(hand.q, self.s.arms[(c == ARMS[1]) as usize].palm), UNDER)));
            let f = Fur::new(&self.tail.0, &self.tail.1);
            f.line.iter().zip(&f.thick).map(|(q, r)| length(sub(palm, *q)) - FUR * r).fold(9.0, f32::min)
        }
    }
    fn far(a: &[Pose], b: &[Pose]) -> f32 {
        [10, 14, 6].iter().map(|&i| length(sub(a[i].t, b[i].t))).fold(0.0, f32::max)
    }
    fn plain(p: &[Option<Pose>]) -> Vec<Pose> {
        p.iter().map(|p| p.unwrap()).collect()
    }

    #[test]
    fn without_a_wish_nothing_is_touched() {
        let mut b = Bench::new(1.0);
        for _ in 0..200 {
            assert!(b.step(0.0, 0.0).0 == plain(&b.game));
        }
        // And exactly nothing again afterwards.
        for wish in [(1.0, 0.0), (0.0, 1.0)] {
            (0..200).for_each(|_| { b.step(wish.0, wish.1); });
            assert!(b.step(wish.0, wish.1).0 != plain(&b.game));
            let gone = (0..200).position(|_| b.step(0.0, 0.0).0 == plain(&b.game)).unwrap() as f32 * DT;
            assert!(gone < 1.6, "gone after {gone} s");
            assert!((0..100).all(|_| b.step(0.0, 0.0).0 == plain(&b.game)));
        }
        // Not while she doesn't sit, or her tail isn't there.
        let mut p = b.game.clone();
        for (rests, laps) in [(0.0, 1.0), (1.0, 0.0)] {
            // (Her hands wait for it, but not for ever.)
            for _ in 0..600 {
                p = b.game.clone();
                b.s.step(Input { dt: DT, groom: 1.0, doze: 0.0, tail: Some((b.tail.0.clone(), &b.tail.1, rests, laps)) }, &mut p);
                assert!(rests > 0.5 || p == b.game);
            }
            assert!(p == b.game);
        }
    }

    #[test]
    fn both_hands_lie_on_the_fur_and_strokes_are_never_alike() {
        for side in [-1.0, 1.0] {
            let mut b = Bench::new(side);
            (0..150).for_each(|_| { b.step(1.0, 0.0); });
            let holds = ARMS[(side > 0.0) as usize];
            let combs = ARMS[(side < 0.0) as usize];
            let (mut since, mut last, mut gaps, mut before) = (9.0, None, Vec::new(), b.step(1.0, 0.0).0);
            for i in 0..60 * 90 {
                let (p, began) = b.step(1.0, 0.0);
                assert!(b.s.holds() == (side > 0.0) as usize);
                assert!(b.off(&p, holds).abs() < 0.03, "holding {} at {i}", b.off(&p, holds));
                since += DT;
                if began.stroke {
                    since = 0.0;
                    if let Some(l) = last.replace(i) { gaps.push((i - l) as f32 * DT); }
                }
                if (0.1..1.05).contains(&since) {
                    assert!(b.off(&p, combs).abs() < 0.03, "combing {} {since} s into a stroke", b.off(&p, combs));
                }
                assert!(far(&p, &before) < 1.2 * DT, "{} m/s", far(&p, &before) / DT);
                before = p;
            }
            let (lo, hi) = gaps.iter().fold((9.0f32, 0.0f32), |m, g| (m.0.min(*g), m.1.max(*g)));
            assert!(gaps.len() > 18 && lo > 1.7 && hi > lo + 1.5, "{} strokes, {lo} to {hi} s apart", gaps.len());
            assert!(gaps.windows(2).filter(|g| (g[0] - g[1]).abs() < 0.03).count() < gaps.len() / 4, "like a clock: {gaps:?}");
        }
    }

    #[test]
    fn joints_stay_within_what_a_body_does() {
        let mut b = Bench::new(1.0);
        let neutral = |p: &[Pose]| times(conj(p[4].q), p[HEAD].q);
        let straight = neutral(&plain(&rest()));
        (0..200).for_each(|_| { b.step(1.0, 0.0); });
        for _ in 0..60 * 40 {
            let (p, _) = b.step(1.0, 0.0);
            for c in ARMS {
                let (twist, bent) = parts(times(conj(p[c + 2].q), p[c + 3].q));
                assert!(twist.to_degrees().abs() <= TWIST + 1.0 && bent.to_degrees() <= WRIST + 1.0, "{} {}", twist.to_degrees(), bent.to_degrees());
                let body = Inside::new(&core::array::from_fn(|i| p[i]));
                // (Its thighs are 27 mm thicker than hers.)
                assert!(body.deep(p[c + 2].t, 0.02) < 0.01 && body.deep(p[c + 3].t, 0.0) < 0.025, "in her body: {} {}", body.deep(p[c + 2].t, 0.02), body.deep(p[c + 3].t, 0.0));
                let (a, d) = (length(sub(p[c + 2].t, p[c + 1].t)), length(sub(p[c + 3].t, p[c + 2].t)));
                assert!((a - 0.2720).abs() < 2.0e-3 && (d - 0.2634).abs() < 2.0e-3, "as long as ever: {a} {d}");
            }
            let q = times(neutral(&p), conj(straight));
            let turned = 2.0 * atan2(length([q[0], q[1], q[2]]), q[3].abs());
            assert!(turned.to_degrees() < LOOKS + 6.0, "{}", turned.to_degrees());
        }
    }

    #[test]
    fn switched_at_any_moment_nothing_leaps() {
        let mut b = Bench::new(-1.0);
        let (mut seed, mut wish, mut before) = (99u32, (0.0, 0.0), plain(&b.game));
        let mut left = 0;
        for i in 0..60 * 120 {
            if left == 0 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                left = 1 + (seed >> 24);
                wish = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.0, 0.0), (1.0, 0.0)][(seed >> 16) as usize % 6];
            }
            left -= 1;
            let (p, _) = b.step(wish.0, wish.1);
            // (Letting go takes 0.4 s, half a metre away.)
            assert!(far(&p, &before) < 5.0 * DT, "{} m/s at {i}", far(&p, &before) / DT);
            before = p;
        }
    }

    #[test]
    fn broken_input_does_no_harm() {
        let mut b = Bench::new(1.0);
        (0..240).for_each(|_| { b.step(1.0, 0.0); });
        let good = b.step(1.0, 0.0).0;
        // A frame without a bone, or with one that is no place, is left as it is.
        let mut p = b.game.clone();
        p[9] = None;
        let was = p.clone();
        b.s.step(Input { dt: DT, groom: 1.0, doze: 0.0, tail: None }, &mut p);
        assert!(p == was);
        p = b.game.clone();
        p[14] = Some(Pose { q: [0.0, 0.0, 0.0, 1.0], t: [f32::NAN; 3] });
        b.s.step(Input { dt: DT, groom: 1.0, doze: 1.0, tail: None }, &mut p);
        assert!(p[14].unwrap().t[0].is_nan() && p[10] == b.game[10]);
        // Her tail not to be seen every other frame, in a broken place, wishes and times that are none.
        for i in 0..240 {
            let line = if i % 4 == 1 { vec![[f32::INFINITY; 3]; 9] } else { b.tail.0.clone() };
            let mut p = b.game.clone();
            let dt = if i % 50 == 7 { f32::NAN } else { DT };
            b.s.step(Input { dt, groom: 1.0, doze: 0.0, tail: (i % 2 == 1).then_some((line, &b.tail.1, 1.0, 1.0)) }, &mut p);
            let p = plain(&p);
            assert!(p.iter().all(|p| p.q.iter().chain(&p.t).all(|x| x.is_finite())));
            // (The holding hand: it stays where it was.)
            assert!(length(sub(p[14].t, good[14].t)) < 0.05, "{i}");
        }
        for v in [f32::NAN, f32::INFINITY, -5.0, 9.0] {
            assert!((0..50).all(|_| b.step(v, v).0.iter().all(|p| p.q.iter().chain(&p.t).all(|x| x.is_finite()))));
        }
        assert!(Sitting::new(&[None; COUNT]).is_none() && Sitting::new(&[]).is_none());
    }

    #[test]
    fn dozing_her_head_sinks_and_starts_up_and_her_hands_stay() {
        let mut b = Bench::new(1.0);
        let down = |b: &Bench, p: &[Pose]| -rotate(p[HEAD].q, b.s.face)[2].asin().to_degrees();
        let (mut jerks, mut before, mut deepest, mut low) = (Vec::new(), plain(&b.game), 0.0f32, 0.0f32);
        for i in 0..60 * 180 {
            let (p, began) = b.step(0.0, 1.0);
            let d = down(&b, &p);
            if began.jerk {
                jerks.push(i as f32 * DT);
                assert!(d > SUNK + 5.0, "too far first: {d}");
            }
            if let Some(j) = jerks.last() {
                if ((i as f32 * DT - j) - 0.38).abs() < DT { assert!(d < UP_AGAIN + 9.0, "up again: {d}"); }
            }
            deepest = deepest.max(d);
            low = low.max(d - down(&b, &before));
            for c in ARMS {
                assert!(length(sub(p[c + 3].t, b.game[c + 3].unwrap().t)) < 1.0e-3, "her hands stay");
            }
            before = p;
        }
        assert!((5..14).contains(&jerks.len()), "{jerks:?}");
        assert!(deepest < TOO_FAR + 6.0 && low < 1.5, "{deepest}, {low} degrees in a frame");
        assert!(jerks.windows(2).all(|j| j[1] - j[0] > 10.0), "{jerks:?}");
        // A hand that holds her chin up holds it.
        let chin = b.game[HEAD].unwrap().t;
        b.game[14].as_mut().unwrap().t = add(chin, [0.03, 0.10, -0.03]);
        let own = plain(&b.game);
        (0..120).for_each(|_| { b.step(0.0, 1.0); });
        for _ in 0..60 * 60 {
            let p = b.step(0.0, 1.0).0;
            assert!((down(&b, &p) - down(&b, &own)).abs() < 9.0, "{} from {}", down(&b, &p), down(&b, &own));
        }
    }

    #[test]
    fn fingers_bend_into_the_palm_and_the_thumb_hardly() {
        let mut b = Bench::new(1.0);
        (0..200).for_each(|_| { b.step(1.0, 0.0); });
        for (x, hand) in [(1.0, 10), (-1.0, 14)] {
            // Middle finger and thumb of the model, and the way out of the palm.
            let (knuckle, thumb) = ([0.559 * x, -0.211, 0.002], [0.503 * x, -0.228, 0.017]);
            let palm = rotate(rest()[hand].unwrap().q, b.s.arms[(x < 0.0) as usize].palm);
            let along = b.s.arms[(x < 0.0) as usize].along;
            let into = |nth: usize, k: V3| { let (w, h, q) = b.s.finger(nth, k); assert!(w > 0.99 && h == hand); dot(rotate(q, along), palm) };
            assert!(into(0, knuckle) > 0.05 && into(2, knuckle) > 2.0 * into(0, knuckle), "{} {}", into(0, knuckle), into(2, knuckle));
            assert!(into(2, thumb) < 0.5 * into(2, knuckle));
        }
    }

    /// Her tail by the solver: `groom` over time, and what comes out each frame.
    fn solve(groom: impl Fn(usize) -> f32, frames: usize, mut each: impl FnMut(usize, &Solver)) {
        let points = vec![[-0.0023, 0.0394, -0.0445], [0.0251, 0.1477, -0.1162], [0.0146, 0.2475, -0.2188], [-0.024, 0.294, -0.31], [-0.0961, 0.296, -0.4121], [-0.2063, 0.2327, -0.4883], [-0.3033, 0.0971, -0.5307], [-0.3475, -0.007, -0.5811], [-0.3831, -0.0838, -0.6538]];
        let mut s = Solver::new(vec![ChainDef { kind: Kind::Tail, anchor: 0, second: None, points, radius: tail(1.0).1, side: [None; 2] }]);
        let p = plain(&seated());
        let legs = [15, 18].map(|l| (p[l].t, p[l + 1].t));
        let mut caps = vec![Capsule { a: [-0.056, 0.0, -0.06], b: [0.056, 0.0, -0.06], r: 0.103 }];
        for l in [15, 18] {
            caps.extend([Capsule { a: p[l].t, b: p[l + 1].t, r: 0.068 }, Capsule { a: p[l + 1].t, b: p[l + 2].t, r: 0.044 }]);
        }
        for i in 0..frames {
            s.step(&Frame { dt: DT, moved: [0.0; 3], yaw: 0.0, anchors: &[Rigid { q: [0.0, 0.0, 1.0, 0.0], t: [0.0; 3] }], capsules: &caps, thighs: Some(legs), calm: 0.0, ride: 0.0, mood: Mood::Usual, down: [0.0, 0.0, -1.0], seat: None, feel: Feel { grounded: true, groom: groom(i), ..Feel::default() } });
            each(i, &s);
        }
    }

    #[test]
    fn her_tail_comes_over_her_lap_and_goes_again() {
        let mut lines: Vec<Vec<V3>> = Vec::new();
        let mut laid = Vec::new();
        solve(|i| if (300..1200).contains(&i) { 1.0 } else { 0.0 }, 1800, |_, s| {
            let (line, _, _, laps) = s.tail().unwrap();
            lines.push(line);
            laid.push(laps);
        });
        assert!(laid[299] == 0.0 && laid[800..1199].iter().all(|l| *l > 0.9) && laid[1799] == 0.0, "{} {} {}", laid[299], laid[800], laid[1799]);
        // The last 40 cm before her, over her legs, and quite still.
        for p in &lines[1100][6..] {
            assert!(p[1] > 0.2 && p[2] > -0.02 && p[0].abs() < 0.33, "{p:?}");
        }
        let still = lines[1000].iter().zip(&lines[1199]).map(|(a, b)| length(sub(*a, *b))).fold(0.0, f32::max);
        assert!(still < 0.02, "{still}");
        for (i, w) in lines.windows(2).enumerate().skip(120) {
            let fast = w[0].iter().zip(&w[1]).map(|(a, b)| length(sub(*a, *b)) / DT).fold(0.0, f32::max);
            assert!(fast < 2.6, "{fast} m/s at {i}");
        }
    }

    #[test]
    fn a_wish_that_is_none_leaves_her_tail_alone() {
        let run = |groom: f32| {
            let mut out = Vec::new();
            solve(|_| groom, 400, |_, s| out.extend(s.tail().unwrap().0));
            out
        };
        let none = run(0.0);
        for v in [f32::NAN, f32::INFINITY, -1.0] {
            assert!(run(v) == none, "{v}");
        }
    }
}
