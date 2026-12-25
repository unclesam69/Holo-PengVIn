//! Secondary motion for tails, hair, ears, cloth and pouches: damped-spring chains.
//!
//! The solver knows nothing about files or the game. Each frame it gets the anchor bones' rigid
//! movements (bind -> object space), body capsules and how far the character moved in the world,
//! and gives back one rigid correction per chain segment, to be applied on top of the anchor.
//!
//! How it works, and why:
//! * Fixed 120 Hz steps. What is drawn is this frame's pose plus the simulated *offset* from the
//!   pose, interpolated between the last two steps, so the frame rate does not show.
//! * No world coordinates. Chains live in a frame that sits on the anchor and turns with its
//!   heading. The character's own movement arrives through one smoothed, limited channel
//!   (acceleration, speed, turn), so clock noise, teleports and heading snaps cannot shake them.
//! * Each point is an exactly integrated damped spring. Its goal is mostly "where the style puts
//!   it as seen from the point before", with a share of the styled place itself, which keeps long
//!   chains from lagging link by link.
//! * Bends are limited softly and bodies push softly, over a band instead of at a surface.
//! * Legs open cloth before anything touches: the style swings out for them and takes the points
//!   along at once. What is left is pushed over the leg, to the cloth's outer side, also between the
//!   points and between neighbouring columns.
//! * Astride a vehicle she sits on the back of her skirt; the front lies over her lap and hangs loose
//!   from the knees ([`Lap`]). The tail is a rope there, with weight, stiffness and drag, and lies on
//!   whatever is under it (`rope`). Both keep out of the vehicle, whose shape is given ([`Field`]).
//! * A tail has a will of its own: recorded passages ([`Tails`]), chosen by mood, are its style while
//!   she stands or walks. The springs only add what her own movement does to it. Its first piece stays
//!   where it grows; no piece bends far from the one before, and none is twisted against it.
//!
//! Object space: metres, +Z up. Only yaw (about +Z) is treated as turning; the rest is pose.

use alloc::vec;
use alloc::vec::Vec;

pub type V3 = [f32; 3];
/// xyzw
pub type Quat = [f32; 4];

/// `p' = q * p + t`
#[derive(Clone, Copy, Debug)]
pub struct Rigid {
    pub q: Quat,
    pub t: V3,
}

impl Rigid {
    pub const IDENTITY: Rigid = Rigid { q: ONE, t: [0.0; 3] };
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Hair,
    Tail,
    Ear,
    Cloth,
    Pouch,
}

#[derive(Clone, Debug)]
pub struct ChainDef {
    pub kind: Kind,
    /// Index in [`Frame::anchors`] of the bone the chain hangs on.
    pub anchor: usize,
    /// A bone the lower part follows instead (hair: the chest).
    pub second: Option<usize>,
    /// Bind object space, root first, tip last (so one more than there are segments).
    pub points: Vec<V3>,
    /// Thickness at each point, added to the capsules'. Missing entries repeat the last one.
    pub radius: Vec<f32>,
    /// Neighbouring chains (same kind and anchor) this one is loosely tied to.
    pub side: [Option<usize>; 2],
}

/// A body part, this frame, in object space.
#[derive(Clone, Copy, Debug)]
pub struct Capsule {
    pub a: V3,
    pub b: V3,
    pub r: f32,
}

pub struct Frame<'a> {
    pub dt: f32,
    /// World movement since the last frame in this frame's object axes (subtract in f64).
    pub moved: V3,
    /// Heading change since the last frame, radians, counter-clockwise from above.
    pub yaw: f32,
    /// Bind -> object, now.
    pub anchors: &'a [Rigid],
    pub capsules: &'a [Capsule],
    /// Hip and knee of both legs, her left first: they open cloth before anything collides, and carry it on a bike.
    pub thighs: Option<[(V3, V3); 2]>,
    /// 0 on foot .. 1 sitting or driving.
    pub calm: f32,
    /// 0 .. 1 astride a vehicle.
    pub ride: f32,
    pub mood: Mood,
    /// Which way is down (her own axes lean with a vehicle she sits on).
    pub down: V3,
    /// The vehicle's shape, and what takes a place in object space to its axes.
    pub seat: Option<(&'a Field, Rigid)>,
    pub feel: Feel,
}

/// What the world does to her: her ears and her tail show it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Feel {
    /// Where each ear (her left one first) listens to, in object space from the head.
    pub heard: [Option<V3>; 2],
    /// 0 .. 1: ears laid flat, the tail's fur on end, everything soaked.
    pub flat: f32,
    pub puff: f32,
    pub wet: f32,
    /// 0 .. 1: a few beers. The tail swings wide and late, one ear hangs.
    pub tipsy: f32,
    /// She has the ground under her (not water, a ladder or air): her tail doesn't go through it.
    pub grounded: bool,
    /// She is in a vehicle, not astride it: which way, level, the middle of it is (nothing: right there).
    pub aboard: Option<V3>,
    /// 0 .. 1: sitting on the ground she takes her tail over her lap, to comb it (`sitting`).
    pub groom: f32,
}

impl Feel {
    /// How thick the tail is here (0 root .. 1 tip), 1 as it is made. Water takes a brush's air out of it, most
    /// towards the tip.
    pub fn girth(&self, along: f32) -> f32 {
        let past = smooth(along / 0.22);
        let puffed = 1.0 + PUFFED * self.puff.clamp(0.0, 1.0) * past * (1.0 - 0.35 * smooth((along - 0.6) / 0.4));
        puffed * (1.0 - SOAKED * self.wet.clamp(0.0, 1.0) * past * (0.75 + 0.25 * along))
    }
}

/// How far any place is from a solid thing, on a grid: made from where it is solid.
pub struct Field {
    from: V3,
    n: [usize; 3],
    cell: f32,
    far: Vec<f32>,
}

/// How far round a thing its field reaches, m, and what is said beyond.
const ROUND: f32 = 0.30;

impl Field {
    /// `spans`: where the thing is solid over each cell of a grid, lowest and highest place of up to `S`
    /// pieces one above the other (not finite: none); `across` cells to a row, the first at `from`.
    pub fn new<const S: usize>(spans: &[[[f32; 2]; S]], across: usize, cell: f32, from: [f32; 2]) -> Option<Field> {
        let rows = spans.len() / across.max(1);
        let good = |s: &[f32; 2]| s[0].is_finite() && s[1].is_finite() && s[0] <= s[1];
        let there = spans.iter().flatten().filter(|s| good(s));
        let (lo, hi) = there.fold((f32::MAX, f32::MIN), |a, s| (a.0.min(s[1]), a.1.max(s[1])));
        if lo > hi || rows * across != spans.len() {
            return None;
        }
        let pad = (ROUND / cell) as usize + 1;
        let start = [from[0] - pad as f32 * cell, from[1] - pad as f32 * cell, (lo - 0.6).max(hi - 1.8)];
        let n = [across + 2 * pad, rows + 2 * pad, ((hi + ROUND - start[2]) / cell) as usize + 2];
        let mut far = vec![ROUND; n[0] * n[1] * n[2]];
        let (half, reach) = (0.5 * cell, pad as isize);
        let gap = |d: isize| (d.unsigned_abs() as f32 * cell - half).max(0.0);
        // The columns round about, and how far aside each is.
        let mut near: Vec<(isize, isize, f32)> = Vec::new();
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let aside = sqrt(gap(dx) * gap(dx) + gap(dy) * gap(dy));
                if aside < ROUND {
                    near.push((dx, dy, aside));
                }
            }
        }
        let none = [[f32::NAN; 2]; S];
        let mut round: Vec<(f32, [[f32; 2]; S])> = Vec::new();
        for y in 0..n[1] {
            for x in 0..n[0] {
                round.clear();
                for &(dx, dy, aside) in &near {
                    let (cx, cy) = (x as isize - reach + dx, y as isize - reach + dy);
                    let inside = cx >= 0 && cy >= 0 && (cx as usize) < across && (cy as usize) < rows;
                    round.push((aside, if inside { spans[cy as usize * across + cx as usize] } else { none }));
                }
                let own = round.iter().find(|r| r.0 <= 0.0).map_or(none, |r| r.1);
                for z in 0..n[2] {
                    let h = start[2] + z as f32 * cell;
                    let holds = |s: &[f32; 2]| good(s) && h > s[0] && h < s[1];
                    let d = if let Some(s) = own.iter().find(|s| holds(s)) {
                        // Inside: up or down out of it, or aside to where it is free.
                        let ends = (s[1] - h).min(h - s[0]);
                        -round.iter().filter(|c| !c.1.iter().any(holds)).fold(ends, |m, c| m.min(c.0))
                    } else {
                        round.iter().fold(ROUND, |m, c| {
                            c.1.iter().filter(|s| good(s)).fold(m, |m, s| {
                                let up = (h - s[1]).max(s[0] - h).max(0.0);
                                m.min(sqrt(c.0 * c.0 + up * up))
                            })
                        })
                    };
                    far[(z * n[1] + y) * n[0] + x] = d;
                }
            }
        }
        Some(Field { from: start, n, cell, far })
    }

    /// How far `p` is outside (negative: inside), and which way is out.
    pub fn at(&self, p: V3) -> (f32, V3) {
        let g: V3 = core::array::from_fn(|i| (p[i] - self.from[i]) / self.cell);
        if (0..3).any(|i| !(g[i] >= 0.0) || g[i] >= (self.n[i] - 1) as f32) {
            return (ROUND, [0.0, 0.0, 1.0]);
        }
        let c = g.map(|v| v as usize);
        let f: V3 = core::array::from_fn(|i| g[i] - c[i] as f32);
        let at = |x: usize, y: usize, z: usize| self.far[((c[2] + z) * self.n[1] + c[1] + y) * self.n[0] + c[0] + x];
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let edge = |y: usize, z: usize| (at(0, y, z), at(1, y, z));
        let e = [edge(0, 0), edge(1, 0), edge(0, 1), edge(1, 1)];
        let x = e.map(|v| mix(v.0, v.1, f[0]));
        let (y0, y1) = (mix(x[0], x[1], f[1]), mix(x[2], x[3], f[1]));
        let gx = mix(mix(e[0].1 - e[0].0, e[1].1 - e[1].0, f[1]), mix(e[2].1 - e[2].0, e[3].1 - e[3].0, f[1]), f[2]);
        let gy = mix(x[1] - x[0], x[3] - x[2], f[2]);
        (mix(y0, y1, f[2]), unit([gx, gy, y1 - y0], [0.0, 0.0, 1.0]))
    }
}

/// What a tail is made to say.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mood {
    /// Rests, and swishes now and then.
    #[default]
    Usual,
    Happy,
    Restless,
    Low,
    High,
    /// Nothing of its own: she lies on the ground.
    Limp,
}

/// Recorded tail movements (`HoloTail.anim`; tools/holo_tail_anim.py says how it is laid out).
pub struct Tails {
    pieces: usize,
    takes: Vec<(Mood, Vec<[i16; 3]>)>,
}

/// Recorded frames per second.
const TAPE: f32 = 30.0;
/// From one passage to the next, s, and the shortest stay in a mood.
const TURN: f32 = 0.8;
const STAY: f32 = 1.6;

impl Tails {
    pub fn read(d: &[u8]) -> Option<Self> {
        let word = |at: usize| Some(u16::from_le_bytes([*d.get(at)?, *d.get(at + 1)?]));
        if d.get(..4)? != b"HTAL" || word(4)? != 1 {
            return None;
        }
        let (pieces, n) = (word(6)? as usize, word(8)?);
        let (mut takes, mut at) = (Vec::new(), 10);
        for _ in 0..n {
            let mood = match word(at)? {
                1 => Mood::Happy,
                2 => Mood::Restless,
                3 => Mood::Low,
                4 => Mood::High,
                _ => Mood::Usual,
            };
            let len = word(at + 2)? as usize * pieces * 6;
            let raw = d.get(at + 4..at + 4 + len)?;
            let c = |b: &[u8], i: usize| i16::from_le_bytes([b[2 * i], b[2 * i + 1]]);
            takes.push((mood, raw.chunks_exact(6).map(|b| [c(b, 0), c(b, 1), c(b, 2)]).collect()));
            at += 4 + len;
        }
        // (A passage has to be long enough to come and go.)
        let good = pieces > 0 && at == d.len() && takes.iter().any(|t: &(Mood, Vec<[i16; 3]>)| t.0 == Mood::Usual) && takes.iter().all(|t| t.1.len() as f32 > 6.0 * TAPE * pieces as f32);
        good.then_some(Tails { pieces, takes })
    }

    fn seconds(&self, take: usize) -> f32 {
        ((self.takes[take].1.len() / self.pieces) as f32 - 1.0) / TAPE
    }

    /// Which way the tail points at `along` (0 root .. 1 tip), `s` seconds in: x to her right, y ahead, z up.
    fn way(&self, (take, s): (usize, f32), along: f32) -> V3 {
        let d = &self.takes[take].1;
        let last = d.len() / self.pieces - 1;
        let f = (s * TAPE).clamp(0.0, last as f32);
        let p = (along * self.pieces as f32 - 0.5).clamp(0.0, (self.pieces - 1) as f32);
        let (f0, p0) = (f as usize, p as usize);
        let at = |f: usize, p: usize| d[f.min(last) * self.pieces + p.min(self.pieces - 1)].map(|v| v as f32);
        let row = |f: usize| blend(at(f, p0), at(f, p0 + 1), p - p0 as f32);
        unit(blend(row(f0), row(f0 + 1), f - f0 as f32), DOWN)
    }

    fn way_of(&self, w: &Wag, along: f32) -> V3 {
        let now = self.way(w.now, along);
        if w.turn >= 1.0 { now } else { unit(blend(self.way(w.from, along), now, smooth(w.turn)), now) }
    }
}

/// The passage a tail is in and the one it comes from: take and second.
struct Wag {
    now: (usize, f32),
    from: (usize, f32),
    /// 0 .. 1 from the one to the other.
    turn: f32,
    mood: Mood,
    /// Until it may change its mind; until it is happy for no reason, and until that is over.
    stay: f32,
    burst: f32,
    glad: f32,
    /// How much of it shows.
    weight: f32,
    seed: u32,
}

impl Wag {
    fn random(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed >> 8) as f32 / 16_777_216.0
    }

    fn step(&mut self, t: &Tails, mood: Mood, dt: f32) {
        self.stay -= dt;
        self.turn = (self.turn + dt / TURN).min(1.0);
        self.now.1 += dt;
        self.from.1 += dt;
        self.burst -= dt;
        self.glad -= dt;
        if self.burst <= 0.0 {
            self.burst = 30.0 + 50.0 * self.random();
            self.glad = 5.0 + 3.0 * self.random();
        }
        let mood = if mood == Mood::Usual && self.glad > 0.0 { Mood::Happy } else { mood };
        let over = self.now.1 > t.seconds(self.now.0) - TURN;
        if !over && (mood == self.mood || self.stay > 0.0) {
            return;
        }
        let has = |m: Mood| t.takes.iter().filter(|x| x.0 == m).count();
        let of = if has(mood) > 0 { mood } else { Mood::Usual };
        let n = has(of);
        let mut pick = (self.random() * n as f32) as usize % n.max(1);
        let nth = |k: usize| t.takes.iter().enumerate().filter(|x| x.1 .0 == of).nth(k).map_or(0, |x| x.0);
        if n > 1 && nth(pick) == self.now.0 {
            pick = (pick + 1) % n;
        }
        let take = nth(pick);
        let start = self.random() * (t.seconds(take) - 6.0).max(0.0);
        (self.from, self.now, self.turn, self.mood, self.stay) = (self.now, (take, start), 0.0, mood, STAY);
    }
}

/// Her lap astride something, in a body's frame of reference: what a skirt falls over.
struct Lap {
    hip: [V3; 2],
    knee: [V3; 2],
    foot: [V3; 2],
    /// Level, the way her hips face (not her knees: one may be on a pedal, the other foot on the ground).
    ahead: V3,
    /// Level, outward, per leg.
    side: [V3; 2],
    down: V3,
    /// 0 .. 1: on a seat, not astride: nothing hangs down beside what she sits on.
    tucked: f32,
}

/// How far the cloth lies from the middle of a thigh, and how far past the knee it goes before it falls, m.
const LAP_AIR: f32 = 0.135;
const PAST: f32 = 0.05;
/// The same on a seat, where there is less room.
const SEAT_AIR: f32 = 0.115;

impl Lap {
    fn new(f: &Frame, b: &Body) -> Option<Lap> {
        let legs = f.thighs?;
        let foot = |(hip, knee): (V3, V3)| {
            f.capsules.iter().find_map(|c| {
                let other = if length(sub(c.a, knee)) < 0.02 { c.b } else if length(sub(c.b, knee)) < 0.02 { c.a } else { return None };
                (length(sub(other, hip)) > 0.05 && c.r > 0.0).then_some(other)
            }).unwrap_or(add(knee, mul(DOWN, 0.4)))
        };
        let hip = legs.map(|l| b.inside(l.0));
        let knee = legs.map(|l| b.inside(l.1));
        let foot = legs.map(|l| b.inside(foot(l)));
        if !hip.iter().chain(&knee).chain(&foot).flatten().all(|x| x.is_finite()) {
            return None;
        }
        let right = sub(hip[1], hip[0]);
        let right = unit(sub(right, mul(b.down, dot(right, b.down))), [1.0, 0.0, 0.0]);
        Some(Lap { hip, knee, foot, ahead: cross(right, b.down), side: [mul(right, -1.0), right], down: b.down, tucked: 0.0 })
    }

    /// The line a column that hangs from `root` at the side `out` of her follows. In front it goes over
    /// her thighs (in the middle from one to the other) and a little past the knee, then it falls; at the
    /// sides it falls sooner; behind she sits on it, and what is left over comes out beside her. It only falls
    /// further ahead where a shin is in its way. All of it changes smoothly with the pose.
    fn course(&self, root: V3, out: V3) -> [V3; 6] {
        let c = dot(out, self.ahead);
        let e = dot(out, self.side[1]);
        let i = (e > 0.0) as usize;
        let own = smooth(e.abs() / 0.6);
        // The higher of the two knees carries the middle.
        let lift = |p: [V3; 2]| {
            let up = dot(sub(p[0], p[1]), self.down);
            blend(p[0], p[1], 0.5 + 0.3 * (up / 0.15).clamp(-1.0, 1.0))
        };
        let hip = blend(mul(add(self.hip[0], self.hip[1]), 0.5), self.hip[i], own);
        let knee = blend(lift(self.knee), self.knee[i], own);
        let foot = blend(lift(self.foot), self.foot[i], own);
        let (thigh, shin) = (sub(knee, hip), sub(foot, knee));
        let l = length(thigh).max(0.1);
        let (thigh, shin) = (mul(thigh, 1.0 / l), unit(shin, self.down));
        // Behind: down her back, out to the side over what she sits on, and down.
        let sat = smooth((-c - 0.2) / 0.45);
        let seat = add(add(hip, mul(self.down, 0.09)), mul(out, 0.11));
        let beside = add(add(self.hip[i], mul(self.side[i], 0.17)), add(mul(self.down, 0.11), mul(self.ahead, -0.02)));
        let behind = [
            root,
            blend(root, seat, 0.6),
            seat,
            beside,
            add(beside, add(mul(self.down, 0.3), mul(self.side[i], 0.05))),
            add(beside, add(mul(self.down, 0.9), mul(self.side[i], 0.08))),
        ];
        // In front and at the sides.
        let front = unit(cross(thigh, self.side[0]), self.ahead);
        let round = (1.15 * atan2(e.abs(), c) - 0.12).max(0.0);
        let off = unit(add(mul(front, cos(round)), mul(self.side[i], sin(round) * own)), front);
        let start = dot(sub(root, hip), thigh).clamp(-0.05, 0.4 * l);
        let end = (l + PAST) * (1.0 - 0.45 * smooth((0.75 - c) / 0.7));
        let on = |s: f32, r: f32| add(add(hip, mul(thigh, s)), mul(off, r));
        // Down, unless the lower leg points on ahead or out to the side.
        let fall = add(add(mul(self.ahead, dot(shin, self.ahead).max(0.0)), mul(self.side[i], own * dot(shin, self.side[i]).max(0.0))), mul(self.down, dot(shin, self.down).max(0.35)));
        let fall = unit(add(unit(fall, self.down), mul(off, 0.10)), self.down);
        let edge = on(end, LAP_AIR);
        let front = [
            root,
            on(start + 0.35 * (end - start), LAP_AIR),
            on(start + 0.7 * (end - start), LAP_AIR),
            edge,
            add(edge, add(mul(fall, 0.10), mul(thigh, 0.035))),
            add(edge, add(mul(fall, 1.0), mul(thigh, 0.035))),
        ];
        let astride: [V3; 6] = core::array::from_fn(|k| blend(front[k], behind[k], sat));
        if self.tucked <= 0.0 {
            return astride;
        }
        // On a seat nothing hangs down beside or behind her: it lies on that, by her thighs, and falls before the knees.
        let (u, edge) = self.cushion();
        let mid = mul(add(self.hip[0], self.hip[1]), 0.5);
        let half = dot(sub(self.hip[i], mid), self.side[i]).abs();
        // (A leg she puts out of the door takes it along.)
        let out_by = own * (dot(sub(self.knee[i], self.hip[i]), self.side[i]) - 0.16).max(0.0);
        let at = |x: f32, y: f32| add(add(mid, mul(self.side[i], x + out_by * (y / l).clamp(0.0, 1.0))), add(mul(self.down, 0.088), mul(u, y)));
        let drop = unit(add(mul(self.ahead, dot(shin, self.ahead).max(0.25)), mul(self.down, dot(shin, self.down).max(0.35))), self.down);
        let w = own * (half + 0.145);
        let q = add(add(mid, mul(self.side[i], 0.85 * w)), add(mul(self.down, 0.085), mul(self.ahead, 0.03 - 0.09 * own)));
        let last = at(w, edge + 0.03);
        let behind = [root, blend(root, q, 0.5), q, at(w, 0.08), last, add(last, drop)];
        let w = half + 0.135;
        let last = at(w, edge + 0.03);
        let aside = [
            root,
            add(add(hip, mul(self.side[i], 0.125)), mul(thigh, 0.06)),
            sub(at(w, 0.17), mul(self.down, 0.035)),
            at(w, 0.72 * edge),
            last,
            add(last, drop),
        ];
        let far = l + PAST;
        let edge = on(far, SEAT_AIR);
        let over = [
            root,
            on(start + 0.35 * (far - start), SEAT_AIR),
            on(start + 0.7 * (far - start), SEAT_AIR),
            edge,
            add(edge, add(mul(drop, 0.10), mul(thigh, 0.035))),
            add(edge, add(drop, mul(thigh, 0.035))),
        ];
        let by = smooth((0.45 - c) / 0.35);
        core::array::from_fn(|k| blend(astride[k], blend(blend(over[k], aside[k], by), behind[k], sat), self.tucked))
    }

    /// The top of what she sits on: which way it runs under her thighs, and how far to its edge, just before the lower knee.
    fn cushion(&self) -> (V3, f32) {
        let mid = mul(add(self.hip[0], self.hip[1]), 0.5);
        // (Not one knee or the other: they change places while she gets in and out, and its edge would leap.)
        let of = |k: usize, v: V3| dot(sub(self.knee[k], mid), v);
        let run = soft_max(of(0, self.ahead), of(1, self.ahead), 0.05).max(0.15);
        let fall = soft_max(of(0, self.down), of(1, self.down), 0.05) + UNDER_KNEE - UNDER_HIP;
        (unit(add(self.ahead, mul(self.down, (fall / run).clamp(-0.4, 0.4))), self.ahead), run - SHORT)
    }

    /// The point `s` metres down a line, past its end straight on.
    fn down(line: &[V3; 6], mut s: f32) -> V3 {
        for w in line.windows(2) {
            let l = length(sub(w[1], w[0]));
            if s <= l {
                return blend(w[0], w[1], s.max(0.0) / l.max(1.0e-4));
            }
            s -= l;
        }
        add(line[5], mul(unit(sub(line[5], line[4]), DOWN), s))
    }

    /// Which way the piece of a column from `from` to `to` metres down points, that has come as far as
    /// `here`; `t` (0 .. 1) of the column is above the piece's middle.
    fn way(&self, line: &[V3; 6], here: V3, out: V3, (from, to): (f32, f32), t: f32) -> V3 {
        let goal = Self::down(line, to);
        let run = sub(goal, Self::down(line, from));
        let on = unit(add(sub(goal, here), mul(run, 0.4)), unit(run, self.down));
        // Right behind her all of it is under her, folded. The angle: 0 ahead, a quarter turn down, half a
        // turn back.
        let under = smooth((-dot(out, self.ahead) - 0.8) / 0.15) * (1.0 - self.tucked);
        if under <= 0.0 {
            return on;
        }
        let ease = |from: f32, to: f32| smooth((t - from) / (to - from));
        let hips = mul(add(self.hip[0], self.hip[1]), 0.5);
        let seat = add(add(hips, mul(self.down, 0.115)), mul(self.ahead, -0.06));
        let first = unit(add(sub(seat, here), mul(self.down, 0.05)), self.down);
        let angle = 0.2 + 2.7 * ease(0.45, 0.8);
        let folded = add(mul(self.ahead, cos(angle)), mul(self.down, sin(angle)));
        unit(blend(on, unit(blend(first, folded, ease(0.15, 0.4)), self.down), under), on)
    }
}

/// What she sits on in a vehicle, as her own pose has it: everything under her thighs, as far as just before her
/// knees. (The floor is under her feet: `Body::floor`.)
#[derive(Clone, Copy)]
struct Seat {
    hips: V3,
    ahead: V3,
    down: V3,
    /// How much its top falls on the way ahead (behind her it is level), and where it ends.
    fall: f32,
    edge: f32,
    /// How far down it still is, m: it comes up under her while she sits down.
    sunk: f32,
}

/// From the joint down to the underside of a hip and of a knee, and how far before the knee a seat ends, m.
const UNDER_HIP: f32 = 0.115;
const UNDER_KNEE: f32 = 0.09;
const SHORT: f32 = 0.05;
/// Deeper in a seat than this something is not pushed out but let through, m: it was there when she sat down.
const LET_THROUGH: f32 = 0.10;

impl Seat {
    fn new(l: &Lap, seated: f32) -> Seat {
        let (u, edge) = l.cushion();
        Seat { hips: mul(add(l.hip[0], l.hip[1]), 0.5), ahead: l.ahead, down: l.down, fall: dot(u, l.down) / dot(u, l.ahead).max(0.1), edge, sunk: SUNK * (1.0 - smooth(seated)) }
    }

    /// How far `p` is from it (negative: inside) and which way is out: up, or ahead of its edge.
    fn at(&self, p: V3) -> Option<(f32, V3)> {
        let d = sub(p, self.hips);
        let s = dot(d, self.ahead);
        let over = UNDER_HIP + self.sunk + self.fall * s.clamp(0.0, self.edge) - dot(d, self.down);
        let (past, up) = (s - self.edge, mul(self.down, -1.0));
        if over < -LET_THROUGH && past < 0.0 {
            return None;
        }
        Some(if over > 0.0 && past > 0.0 {
            let l = sqrt(over * over + past * past).max(1.0e-5);
            (l, mul(add(mul(up, over), mul(self.ahead, past)), 1.0 / l))
        } else if over > past {
            (over, up)
        } else {
            (past, self.ahead)
        })
    }
}

/// Her skirt when she lies on the ground: closed round her legs like a blanket, not a bell on its side.
struct Fallen {
    /// Middle of her hips, knees and feet, and half the way from the one to the other.
    line: [V3; 3],
    wide: [f32; 3],
    /// Across her, to her right.
    side: V3,
    /// 0 upright .. 1 lying.
    much: f32,
}

/// How far the cloth lies from the middle of a leg, m, and how much of that is left at the hem.
const WRAP: f32 = 0.088;
const HEM: f32 = 0.75;
/// How much longer the front of a skirt may hang over raised knees.
const GIVES: f32 = 0.38;
/// Whether it may at all: only the finer models' skirts do (`look.rs`).
pub static GIVING: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

impl Fallen {
    fn new(f: &Frame, b: &Body, much: f32) -> Option<Fallen> {
        let l = Lap::new(f, b)?;
        let mid = |p: [V3; 2]| mul(add(p[0], p[1]), 0.5);
        let half = |p: [V3; 2]| (0.5 * length(sub(p[1], p[0]))).min(0.24);
        let (hip, knee, foot) = (mid(l.hip), mid(l.knee), mid(l.foot));
        let thigh = unit(sub(knee, hip), DOWN);
        // Shins folded under or kicked up: the cloth goes only half the way with them.
        let shin = unit(add(unit(sub(foot, knee), thigh), thigh), thigh);
        let side = unit(sub(l.hip[1], l.hip[0]), [1.0, 0.0, 0.0]);
        let end = add(knee, mul(shin, length(sub(foot, knee)).max(0.2)));
        Some(Fallen { line: [hip, knee, end], wide: [half(l.hip), half(l.knee), half(l.foot)], side, much })
    }

    /// Where a column that starts at the side `out` of her is, `s` metres down.
    fn at(&self, out: V3, s: f32) -> V3 {
        let first = length(sub(self.line[1], self.line[0])).max(0.05);
        let second = length(sub(self.line[2], self.line[1])).max(0.05);
        let (k, u) = if s < first { (0, s / first) } else { (1, ((s - first) / second).min(1.6)) };
        let along = unit(sub(self.line[k + 1], self.line[k]), DOWN);
        let on = add(self.line[k], mul(sub(self.line[k + 1], self.line[k]), u));
        let side = unit(sub(self.side, mul(along, dot(self.side, along))), self.side);
        let front = cross(along, side);
        // (Round her as it is sewn on: `out` seen across and before her.)
        let (x, y) = (dot(out, side), dot(out, front));
        let l = sqrt(x * x + y * y).max(1.0e-3);
        let wide = self.wide[k] + (self.wide[k + 1] - self.wide[k]) * u.min(1.0);
        let r = WRAP * (1.0 - (1.0 - HEM) * smooth(s / 0.6));
        add(on, add(mul(side, x / l * (wide + r)), mul(front, y / l * r)))
    }

    fn way(&self, out: V3, here: V3, (from, to): (f32, f32)) -> V3 {
        let goal = self.at(out, to);
        unit(add(sub(goal, here), mul(sub(goal, self.at(out, from)), 0.4)), DOWN)
    }
}

/// Tuning of one [`Kind`]. May be changed at any time.
#[derive(Clone, Copy, Debug)]
pub struct Params {
    /// Spring frequency at the root and at the tip, Hz. A long chain as a whole is about half as
    /// fast, because every point also follows the one before it.
    pub f0: f32,
    pub f1: f32,
    /// Damping ratio (1 = no overshoot).
    pub damping: f32,
    /// Share of the goal taken from the styled place itself rather than from the point before.
    pub whole: f32,
    /// Share of the previous segment's bend the next one inherits. Above 0.3 long chains whip.
    pub follow: f32,
    /// How far the style turns back to hanging down when the body tilts, at the tip (0..1).
    pub level: f32,
    /// Share of the character's acceleration felt, and its soft limit, m/s2.
    pub inertia: f32,
    pub inertia_max: f32,
    /// Air drag, m/s2 per m/s of own speed: how far it streams back.
    pub wind: f32,
    /// Share of a turn it lags behind, and the soft limit of the turn rate, rad/s.
    pub turn: f32,
    pub turn_max: f32,
    /// How strongly it swings outward while turning (1 = physical).
    pub swing_out: f32,
    /// Largest bend away from the style, degrees, root and tip.
    pub bend0: f32,
    pub bend1: f32,
    /// Slow movement of its own while standing: degrees per segment at the tip.
    pub idle: f32,
    /// Raised by this many degrees at a full run.
    pub lift: f32,
    /// Bending stiffness: how much a push at one point spreads up and down the chain, 0..0.8.
    pub even: f32,
    /// Strength of the ties to neighbouring chains, 0..1.
    pub link: f32,
}

impl Params {
    pub const fn of(kind: Kind) -> Params {
        match kind {
            Kind::Hair => Params {
                f0: 4.0, f1: 2.1, damping: 0.80, whole: 0.20, follow: 0.25, level: 0.3,
                inertia: 0.6, inertia_max: 12.0, wind: 0.55, turn: 0.45, turn_max: 7.0, swing_out: 0.4,
                bend0: 45.0, bend1: 75.0, idle: 0.5, lift: 0.0, even: 0.5, link: 0.15,
            },
            Kind::Tail => Params {
                f0: 1.7, f1: 1.0, damping: 0.5, whole: 0.25, follow: 0.3, level: 0.35,
                inertia: 0.5, inertia_max: 12.0, wind: 0.25, turn: 0.75, turn_max: 7.0, swing_out: 0.6,
                bend0: 50.0, bend1: 80.0, idle: 8.0, lift: 12.0, even: 0.65, link: 0.0,
            },
            Kind::Ear => Params {
                f0: 6.0, f1: 5.0, damping: 0.45, whole: 0.0, follow: 0.0, level: 0.0,
                inertia: 0.5, inertia_max: 20.0, wind: 0.6, turn: 0.4, turn_max: 7.0, swing_out: 0.0,
                bend0: 14.0, bend1: 22.0, idle: 0.0, lift: 0.0, even: 0.0, link: 0.0,
            },
            Kind::Cloth => Params {
                f0: 3.4, f1: 2.0, damping: 0.80, whole: 0.20, follow: 0.2, level: 0.7,
                inertia: 0.5, inertia_max: 10.0, wind: 0.45, turn: 0.4, turn_max: 7.0, swing_out: 0.5,
                bend0: 40.0, bend1: 70.0, idle: 0.4, lift: 0.0, even: 0.35, link: 0.5,
            },
            Kind::Pouch => Params {
                f0: 2.6, f1: 2.2, damping: 0.55, whole: 0.3, follow: 0.3, level: 0.7,
                inertia: 0.5, inertia_max: 10.0, wind: 0.1, turn: 0.4, turn_max: 7.0, swing_out: 0.4,
                bend0: 18.0, bend1: 25.0, idle: 0.0, lift: 0.0, even: 0.0, link: 0.0,
            },
        }
    }
}

// ------------------------------------------------------------------------------------- constants

/// A tail as a rope: its weight, m/s2, and what the air does to it, 1/m (10 m/s across it is about its weight).
const WEIGHT: f32 = 9.81;
const DRAG: f32 = 0.085;
/// Largest bend at a joint, degrees; how much of its fur gives where it lies on something; friction.
const ROPE_BEND: f32 = 34.0;
const PRESS: f32 = 0.55;
const FRICTION: f32 = 0.5;
/// Largest bend of its own movements at a joint, degrees.
const TAIL_BEND: f32 = 27.0;
/// Fur on end is this much thicker, wet fur this much thinner.
const PUFFED: f32 = 0.62;
const SOAKED: f32 = 0.50;
/// An ear: which way it is open at rest (degrees outward from ahead), how far it turns in and out, how far
/// back and out it lies when flat, and how long it takes, s.
const EAR_OPEN: f32 = 18.0;
const EAR_IN: f32 = 24.0;
const EAR_OUT: f32 = 78.0;
const EAR_BACK: f32 = 56.0;
const EAR_DOWN: f32 = 50.0;
const EAR_TIME: f32 = 0.075;
/// How long a tail waits for the shape of what she sits on, s.
const UNKNOWN: f32 = 4.0;
/// How far from the middle of her a tail lies that is curled round her, m (a long one further out), and how far
/// round it goes at most, radians.
const NEST: f32 = 0.33;
const ROUND_HER: f32 = 2.4;
/// Its way when she sits in a vehicle, after her waist: out to the side, the share of the way to her knees, above that, m, and
/// how much of the tip that is. (No joint of a metre of tail bends more than 33 degrees there, and it keeps clear of the skirt.)
const ON_HER_LAP: [(f32, f32, f32, f32); 7] = [
    (0.185, 0.12, 0.170, 0.0), (0.212, 0.375, 0.205, 0.0), (0.200, 0.68, 0.205, 0.0), (0.125, 0.97, 0.195, 0.0),
    (-0.02, 1.19, 0.165, 0.3), (-0.135, 1.23, 0.125, 0.8), (-0.215, 1.20, 0.07, 1.0),
];
/// Its way over her crossed legs when she combs it: out to the side it comes round, ahead, and above the middle between her hips, m. It
/// is as narrow as a metre of tail goes round without a joint over 32 degrees; the last half metre lies on her legs.
const OVER_HER_LAP: [V3; 8] = [
    [0.105, -0.108, 0.078], [0.234, -0.096, 0.125], [0.320, -0.020, 0.150], [0.365, 0.105, 0.160],
    [0.345, 0.265, 0.150], [0.245, 0.400, 0.120], [0.130, 0.448, 0.100], [0.018, 0.450, 0.090],
];
/// How far its middle lies at least from the middle of a leg under it, m, and over her skirt (and this much of its thickness more).
/// And how long it takes to get there and back (about four times this), s.
const ON_LEGS: f32 = 0.115;
const ON_SKIRT: (f32, f32) = (0.010, 0.30);
const TAKES: f32 = 0.45;
/// How far down seat and floor still are when she begins to sit down, m.
const SUNK: f32 = 0.40;
/// How long the skirt takes to follow her legs on to a seat, and to be round them again when she gets up, s.
const SETTLES: f32 = 0.20;
const RISES: f32 = 0.07;
/// How fast she moves it there at most, m/s.
const CALM: f32 = 1.8;
/// Step length, s.
const H: f32 = 1.0 / 120.0;
/// The longest hitch that is played through; the rest of a longer one is skipped.
const LONGEST: f32 = 0.30;
/// How strongly the drawn curve is held to the simulated points (1 = aimed straight at them).
const CATCH: f32 = 0.6;
/// Easing back after a reset, s; a tail's way to its place on a seat, and back.
const EASE: f32 = 0.30;
const EASE_SEAT: f32 = 0.50;
/// Softness of a contact, m: the push builds up over this distance on both sides of the surface.
/// Thick chains (a tail) are fur: they give by `FUR` of their radius.
const BAND: f32 = 0.012;
const FUR: f32 = 0.4;
/// Cloth is two or three centimetres of folds.
const FOLDS: f32 = 0.025;
/// Room between a tail's fur and the skirt under it, m, and how fast the skirt puts it there, m/s.
const SKIRT_AIR: f32 = 0.015;
const SKIRT_ARC: f32 = 0.06;
const SKIRT_SPEED: f32 = 2.5;
/// How deep a leg may be through cloth and still push it, m.
const LET_GO: f32 = 0.10;
/// Fastest push of a leg on cloth, m/s.
const KICK: f32 = 3.5;
/// Fastest way out of a body the chain is already inside, m/s (plus the body's own speed).
const OUT_SPEED: f32 = 0.9;
/// Nothing in a chain moves faster than this relative to its anchor, m/s.
const FASTEST: f32 = 8.0;
/// A change of the character's speed within one frame that is a warp, not a movement, m/s.
const WARP: f32 = 30.0;
/// Frames without a usable anchor before its chains go back to being fixed to it.
const LOST: u8 = 3;
/// Where between two columns and two heights cloth is held off a leg (see `sheet`).
const SPOTS: [(f32, f32); 7] = [(0.25, 0.0), (0.5, 0.0), (0.75, 0.0), (0.0, 0.5), (0.25, 0.5), (0.5, 0.5), (0.75, 0.5)];
/// Half a leg and some air: how far from its axis a leg opens cloth, m.
const THIGH: f32 = 0.12;
/// How far a foot reaches beyond the ankle, m.
const FOOT: f32 = 0.12;
/// Frequencies of the slow idle movement, Hz. No two share a small multiple.
const IDLE_HZ: [f32; 7] = [0.193, 0.317, 0.521, 0.061, 0.149, 0.271, 0.083];

// ------------------------------------------------------------------------------------- the solver

/// What hangs on one anchor bone shares a frame of reference: origin at the middle of the chain
/// roots, turning with the anchor's heading.
struct Body {
    anchor: usize,
    /// Origin in bind space.
    origin: V3,
    live: bool,
    /// Anchor last frame, origin last frame (object space), heading of the frame in object space.
    q: Quat,
    at: V3,
    heading: f32,
    /// Smoothed own velocity and acceleration (this frame's axes), turn rate and its derivative.
    vel: V3,
    acc: V3,
    turn: f32,
    turn_acc: f32,
    /// Down, and what takes a place in this frame to the vehicle's axes.
    down: V3,
    seat: Option<Rigid>,
    /// What she sits on, in a vehicle.
    cushion: Option<Seat>,
    /// On foot or in a vehicle: how far down the ground is, along `down` (below the lowest part of her).
    floor: Option<f32>,
    /// Unsmoothed turn rate over the last frame and this one: an angle carries no clock noise.
    rate0: f32,
    rate: f32,
    caps: Vec<Capsule>,
    caps0: Vec<Capsule>,
    /// Which capsules are thighs or lower legs (one end is a knee).
    legs: Vec<Leg>,
    /// Frames in a row with an impossible speed, and without a usable anchor.
    odd: u8,
    lost: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Leg {
    No,
    Thigh,
    /// A lower leg, its foot at the capsule's end `b` or `a`.
    FootB,
    FootA,
}

struct Chain {
    def: ChainDef,
    body: usize,
    len: Vec<f32>,
    rad: Vec<f32>,
    band: Vec<f32>,
    /// Place along the chain, 0 root .. 1 tip.
    along: Vec<f32>,
    /// How fully point i collides: near the root the styled place wins.
    solid: Vec<f32>,
    /// Share of `second` in each segment.
    share: Vec<f32>,
    /// 0 short and stiff .. 1 long and loose.
    loose: f32,
    /// Horizontal direction away from the body, bind space.
    out_dir: V3,
    // State, in the body's frame.
    x: Vec<V3>,
    v: Vec<V3>,
    pose0: Vec<V3>,
    pose: Vec<V3>,
    /// Bind -> body frame, per segment.
    rot: Vec<Quat>,
    /// Offset from the pose after the last two steps.
    off0: Vec<V3>,
    off: Vec<V3>,
    shown: Vec<V3>,
    /// Per segment: how it was drawn last, as a turn away from its anchor, and how that differed
    /// from the style at the last reset, which fades out. (Turns, because positions would fold a
    /// chain whose pose moves on meanwhile.)
    drawn: Vec<Quat>,
    fade: Vec<Quat>,
    /// Seconds since the last reset, and whether the next answer is the first after it.
    age: f32,
    first: bool,
    /// The anchor's rotation in the body's frame.
    hold: Quat,
    /// Per point: spring step coefficients [xx, xv, vx, vv, 1/w2].
    step: Vec<[f32; 5]>,
    /// Horizontal direction away from the body now, body frame, and the axis cloth swings out about.
    away: V3,
    across: V3,
    /// Cloth: how far thighs and lower legs hold it open, radians.
    open: [f32; 2],
    /// What that does to each point of the pose, last frame and this one, and how much of it the
    /// points have been given: they go along at once, a spring would come after the leg.
    parted0: Vec<V3>,
    parted: Vec<V3>,
    given: Vec<V3>,
    /// False until the first pose: `open` has nothing to ease from.
    opened: bool,
    /// How much longer than it is made it hangs just now (1: as made), and how much it may (0 .. 1).
    long: f32,
    gives: f32,
    /// Astride a vehicle: cloth lies on her lap, a tail is a rope, as soon as it may fall.
    riding: bool,
    falls: bool,
    /// How much she lies or sits on the ground: cloth lies on it, a tail is a rope there too.
    lies: f32,
    /// How much a tail lies curled round her, and where it would like to be then.
    curls: f32,
    nest: Vec<V3>,
    /// How much it has come to lie over her lap, 0 .. 1.
    laid: f32,
    /// Which side it lies on: the one it was on.
    lays: usize,
    root: V3,
    astride: bool,
    /// How long what was drawn last takes to fade out.
    ease: f32,
    /// On a seat in a vehicle: no wind there, and what the vehicle does is felt less.
    indoors: f32,
    /// Its pieces' own ways last frame, seen from her hips, and for how long it has been at one recorded passage (0 .. 1).
    ways: Vec<V3>,
    steady: f32,
    /// It goes over from her one side to the other.
    swaps: bool,
    /// How much of her legs the cloth still feels: all of it, but for what lies beside and behind her once she sits.
    legs: f32,
    tipsy: f32,
    /// A tail while she gets on or off.
    mounting: bool,
    /// Cloth she sits on: it is under her, nothing pushes it about.
    sat: bool,
    /// Seconds, for the gusts.
    clock: f32,
    seed: u32,
    flick_in: f32,
    flick: f32,
    flick_size: f32,
    /// An ear: how far it is turned outward and laid back, radians and a share, and how fast that changes.
    ear: [(f32, f32); 2],
    /// The thickness it is made with.
    made: Vec<f32>,
    out: Vec<Rigid>,
    live: bool,
}

pub struct Solver {
    chains: Vec<Chain>,
    bodies: Vec<Body>,
    /// Tied neighbours: chain, chain, rest distance per point.
    links: Vec<(usize, usize, Vec<f32>)>,
    params: [Params; 5],
    /// The last usable value of every anchor.
    anchors: Vec<Option<Rigid>>,
    accum: f32,
    calm: f32,
    ride: f32,
    phase: [f32; 7],
    tails: Option<Tails>,
    wag: Wag,
    feel: Feel,
    /// Seconds astride something whose shape isn't known yet.
    waits: f32,
    /// 0 .. 1: knocked down or dead.
    limp: f32,
    /// 0 .. 1: sitting on the ground; near it with her knees up, on the way down and up (then the skirt lies on her
    /// lap as it does astride something, or it would slide back over them).
    rests: f32,
    squats: f32,
    /// 0 .. 1: her tail over her lap, to be combed, and how fast that changes.
    laps: (f32, f32),
    /// On a seat in a vehicle, and how much of that shows, 0 .. 1.
    sits: bool,
    seated: f32,
    /// Whether both thighs were really level since, how long they weren't raised, and how long ago she got up, s.
    deep: bool,
    stood: f32,
    rose: f32,
    settles: f32,
    /// How upright her thighs were, how fast they get so (1/s), and whether she is getting up.
    hung: f32,
    lifts: f32,
    rises: bool,
    /// Seconds since she left one.
    ashore: f32,
}

impl Solver {
    pub fn new(chains: Vec<ChainDef>) -> Self {
        let mut bodies: Vec<Body> = Vec::new();
        let mut made = Vec::new();
        // Middle of the cloth roots per anchor: columns open away from it.
        let middle = |anchor: usize| {
            let (mut s, mut n) = ([0.0; 3], 0.0);
            for c in chains.iter().filter(|c| c.kind == Kind::Cloth && c.anchor == anchor && !c.points.is_empty()) {
                s = add(s, c.points[0]);
                n += 1.0;
            }
            mul(s, 1.0 / f32::max(n, 1.0))
        };
        for (index, def) in chains.iter().enumerate() {
            let body = bodies.iter().position(|b| b.anchor == def.anchor).unwrap_or_else(|| {
                let roots: Vec<V3> = chains.iter().filter(|c| c.anchor == def.anchor).filter_map(|c| c.points.first().copied()).collect();
                let origin = mul(roots.iter().fold([0.0; 3], |a, b| add(a, *b)), 1.0 / roots.len().max(1) as f32);
                bodies.push(Body {
                    anchor: def.anchor, origin, live: false, q: ONE, at: [0.0; 3], heading: 0.0, vel: [0.0; 3], acc: [0.0; 3],
                    turn: 0.0, turn_acc: 0.0, down: DOWN, seat: None, cushion: None, floor: None, rate0: 0.0, rate: 0.0, caps: Vec::new(), caps0: Vec::new(), legs: Vec::new(), odd: 0, lost: 0,
                });
                bodies.len() - 1
            });
            made.push(Chain::new(def.clone(), body, index as u32, middle(def.anchor)));
        }
        let mut links: Vec<(usize, usize, Vec<f32>)> = Vec::new();
        for a in 0..made.len() {
            for b in made[a].def.side.into_iter().flatten() {
                let ok = b != a && b < made.len() && made[a].body == made[b].body && made[a].def.kind == made[b].def.kind;
                let (lo, hi) = (a.min(b), a.max(b));
                if ok && !links.iter().any(|l| l.0 == lo && l.1 == hi) {
                    let rest = made[lo].def.points.iter().zip(&made[hi].def.points).map(|(p, q)| length(sub(*p, *q))).collect();
                    links.push((lo, hi, rest));
                }
            }
        }
        let params = [Kind::Hair, Kind::Tail, Kind::Ear, Kind::Cloth, Kind::Pouch].map(Params::of);
        Solver { chains: made, bodies, links, params, anchors: Vec::new(), accum: 0.0, calm: 0.0, ride: 0.0, phase: [0.3, 1.9, 4.1, 5.2, 2.7, 0.9, 3.6], tails: None, wag: Wag { now: (0, 0.0), from: (0, 0.0), turn: 1.0, mood: Mood::Usual, stay: 0.0, burst: 20.0, glad: 0.0, weight: 0.0, seed: 0x2F6E_2B1D }, feel: Feel::default(), waits: 0.0, limp: 0.0, rests: 0.0, squats: 0.0, laps: (0.0, 0.0), sits: false, seated: 0.0, deep: false, stood: 0.0, rose: 10.0, settles: 0.0, hung: 1.0, lifts: 0.0, rises: false, ashore: 10.0 }
    }

    /// A tail piece's thickness now: a place on its middle line and the line's direction, both in bind space,
    /// and how many times as thick it is (`None`: as it is made).
    pub fn girth(&self, chain: usize, segment: usize) -> Option<(V3, V3, f32)> {
        let c = self.chains.get(chain).filter(|c| c.def.kind == Kind::Tail)?;
        let (a, b) = (*c.def.points.get(segment)?, *c.def.points.get(segment + 1)?);
        let k = self.feel.girth(0.5 * (c.along[segment] + c.along[segment + 1]));
        ((k - 1.0).abs() > 1.0e-3).then(|| (a, unit(sub(b, a), DOWN), k))
    }

    /// Cloth that gives: from which point (in the rest pose) and which way that piece is drawn out, and how much. `None`: as made.
    pub fn stretch(&self, chain: usize, segment: usize) -> Option<(V3, V3, f32)> {
        let c = self.chains.get(chain).filter(|c| c.long != 1.0)?;
        let (a, b) = (*c.def.points.get(segment)?, *c.def.points.get(segment + 1)?);
        Some((a, unit(sub(b, a), DOWN), c.long))
    }

    /// Gives its tail movements of its own (`None`: only a slow wave).
    pub fn tails(&mut self, t: Option<Tails>) {
        self.wag.now = (t.as_ref().and_then(|t| t.takes.iter().position(|x| x.0 == Mood::Usual)).unwrap_or(0), 0.0);
        self.wag.from = self.wag.now;
        self.tails = t;
    }

    pub fn params(&mut self, kind: Kind) -> &mut Params {
        &mut self.params[kind as usize]
    }

    /// Forgets all motion. The chains ease from where they are drawn to their style.
    pub fn reset(&mut self) {
        for b in &mut self.bodies {
            b.live = false;
        }
        for c in &mut self.chains {
            c.settle();
        }
    }

    /// `p_object = delta * (anchor * p_bind)` for whatever hangs on `segment`.
    pub fn delta(&self, chain: usize, segment: usize) -> Rigid {
        self.chains.get(chain).and_then(|c| c.out.get(segment)).copied().unwrap_or(Rigid::IDENTITY)
    }

    /// A tail as it is drawn, in object space: its middle line and how thick it is there. And how much she sits on the
    /// ground, and how much it lies over her lap, 0 .. 1.
    pub fn tail(&self) -> Option<(Vec<V3>, &[f32], f32, f32)> {
        let i = self.chains.iter().position(|c| c.def.kind == Kind::Tail)?;
        let c = &self.chains[i];
        let a = (*self.anchors.get(c.def.anchor)?)?;
        let n = c.def.points.len();
        let line: Vec<V3> = (0..n).map(|k| {
            let d = self.delta(i, k.min(n.checked_sub(2)?));
            Some(add(rotate(d.q, add(rotate(a.q, c.def.points[k]), a.t)), d.t))
        }).collect::<Option<_>>()?;
        (c.live && line.iter().flatten().all(|x| x.is_finite())).then_some((line, &c.rad, self.rests, if self.laps.0 > 0.0 { c.laid } else { 0.0 }))
    }

    pub fn step(&mut self, f: &Frame) {
        let sane = |v: &[f32]| v.iter().all(|x| x.is_finite() && x.abs() < 1.0e6);
        // A missing chest keeps its last value; chains whose own anchor is missing pause below.
        let usable = |i: usize| f.anchors.get(i).filter(|a| sane(&a.q) && sane(&a.t) && dot4(a.q, a.q) > 0.25);
        if self.anchors.len() < f.anchors.len() {
            self.anchors.resize(f.anchors.len(), None);
        }
        for (i, known) in self.anchors.iter_mut().enumerate() {
            if let Some(a) = usable(i) {
                *known = Some(Rigid { q: normal4(a.q), t: a.t });
            }
        }
        let real = if f.dt.is_finite() && f.dt > 1.0e-5 { f.dt } else { 0.0 };
        let dt = real.min(LONGEST);
        let moved = if sane(&f.moved) { f.moved } else { [0.0; 3] };
        let yaw = if sane(&[f.yaw]) { f.yaw } else { 0.0 };
        self.calm += (f.calm.clamp(0.0, 1.0) - self.calm) * (1.0 - exp(-dt / 0.25));
        if !self.calm.is_finite() {
            self.calm = 0.0;
        }
        self.ride += (if f.ride.is_finite() { f.ride.clamp(0.0, 1.0) } else { 0.0 } - self.ride) * (1.0 - exp(-dt / 0.2));
        if !self.ride.is_finite() || self.ride < 1.0e-3 {
            self.ride = 0.0;
        }
        // On a seat: in a vehicle, her thighs level against her own axes, which lean with it. The game may say that she has left it while
        // she still sits there. The skirt goes with her legs, on the way down and up; the rest is told apart with a gap, or somebody who
        // stands in a boat with bent knees would be both in turn.
        let aboard = f.feel.aboard.is_some() && f.ride < 0.5;
        self.ashore = if aboard { 0.0 } else { (self.ashore + dt).min(10.0) };
        let there = aboard || self.ashore < 3.0 && self.seated > 0.0 && f.ride < 0.5 && f.mood != Mood::Limp;
        let hangs = f.thighs.filter(|_| there).map(|t| t.iter().map(|l| 0.5 * dot(unit(sub(l.1, l.0), DOWN), DOWN)).sum::<f32>()).filter(|h| h.is_finite());
        let sat = self.sits;
        // Climbing up a step one thigh is level, or both for a moment, and she stands again before she sits down: both have to be
        // raised, a moment upright before she really sat doesn't count, and once she got up she isn't sitting down again at once.
        let hang = |l: &(V3, V3)| dot(unit(sub(l.1, l.0), DOWN), DOWN);
        let most = f.thighs.map_or(1.0, |t| hang(&t[0]).max(hang(&t[1])));
        self.stood = if hangs.is_some_and(|h| h < 0.82) { 0.0 } else { (self.stood + dt).min(10.0) };
        self.rose = (self.rose + dt).min(10.0);
        self.sits = hangs.is_some_and(|h| if sat { h < 0.82 || !self.deep && self.stood < 0.4 } else { aboard && self.rose > 2.0 && h < 0.62 && most < 0.80 });
        if sat && !self.sits && self.deep {
            self.rose = 0.0;
        }
        self.deep = self.sits && (self.deep || most < 0.40);
        if self.sits != sat {
            // The way round her is long for a tail: it is where it belongs at once, and what is drawn follows.
            for c in self.chains.iter_mut().filter(|c| c.def.kind == Kind::Tail || c.def.kind == Kind::Cloth && !c.live) {
                if c.live {
                    c.settle();
                    c.ease = EASE_SEAT;
                } else {
                    // (Nothing was drawn yet: she sat there already.)
                    c.ease = 1.0e-4;
                }
            }
        }
        // Getting up, the skirt has to hang round her again before her legs are straight: it goes ahead of them.
        let (was, h) = (self.hung, hangs.unwrap_or(1.0));
        self.hung = h;
        if dt > 0.0 && hangs.is_some() {
            self.lifts += ((h - was) / dt - self.lifts) * (1.0 - exp(-dt / 0.05));
        }
        if !self.lifts.is_finite() || hangs.is_none() {
            self.lifts = 0.0;
        }
        self.rises = hangs.is_none() || h > 0.10 && if self.rises { self.lifts > -0.5 && (h > 0.45 || self.lifts > 0.1) } else { self.lifts > 0.8 };
        let level = if hangs.is_none() { 0.0 } else if self.rises { smooth((0.55 - h) / 0.45) } else { smooth((0.92 - h) / 0.52) };
        // (Legs are quick, half a metre of cloth isn't.)
        (self.seated, self.settles) = if self.bodies.iter().all(|b| !b.live) { (level, 0.0) } else { glide(self.seated, self.settles, level, if self.rises { RISES } else { SETTLES }, dt) };
        if !(self.seated > 1.0e-3) || !self.settles.is_finite() {
            (self.seated, self.settles) = (0.0, if level > 0.0 && self.settles.is_finite() { self.settles.max(0.0) } else { 0.0 });
        }
        self.seated = self.seated.min(1.0);
        // (Fur rises at once and lies down slowly, and water runs off it: the mod says how much of it there is.)
        for (now, want) in [(&mut self.feel.flat, f.feel.flat), (&mut self.feel.puff, f.feel.puff), (&mut self.feel.wet, f.feel.wet)] {
            let want = if want.is_finite() { want.clamp(0.0, 1.0) } else { 0.0 };
            *now += (want - *now) * (1.0 - exp(-dt / if want > *now { 0.10 } else { 0.35 }));
        }
        self.feel.heard = f.feel.heard;
        self.feel.tipsy = if f.feel.tipsy.is_finite() { f.feel.tipsy.clamp(0.0, 1.0) } else { 0.0 };
        for (p, hz) in self.phase.iter_mut().zip(IDLE_HZ) {
            *p += hz * dt * TAU;
            if *p > TAU {
                *p -= TAU;
            }
        }
        for (i, b) in self.bodies.iter_mut().enumerate() {
            match usable(b.anchor) {
                Some(a) => {
                    b.lost = 0;
                    b.follow(f, Rigid { q: normal4(a.q), t: a.t }, moved, yaw, dt, real, self.seated);
                }
                None => {
                    // For a moment the last answer is near enough; later it would tear the joints.
                    b.lost = b.lost.saturating_add(1);
                    if b.lost == LOST {
                        b.live = false;
                        for c in self.chains.iter_mut().filter(|c| c.body == i) {
                            c.drawn.fill(ONE);
                            c.out.fill(Rigid::IDENTITY);
                            c.settle();
                        }
                    }
                }
            }
        }
        let seated = self.seated * (1.0 - self.ride);
        for b in &mut self.bodies {
            // (Not once she gets up: it would turn over with her thighs, and all behind her be inside it.)
            b.cushion = if self.sits && b.lost == 0 { Lap::new(f, b).map(|l| Seat::new(&l, seated)) } else { None };
        }
        let bodies = &self.bodies;
        if let Some(t) = &self.tails {
            self.wag.step(t, f.mood, dt);
            // Running, it streams; sitting down there is no room for it.
            let speed = self.chains.iter().find(|c| c.def.kind == Kind::Tail).map_or(0.0, |c| length(bodies[c.body].vel));
            let run = speed * speed / (speed * speed + 9.0);
            // (A soaked one is heavy.)
            let want = if f.mood == Mood::Limp { 0.0 } else { (1.0 - 0.75 * run) * (1.0 - self.calm) * (1.0 - 0.45 * self.feel.wet) };
            self.wag.weight += (want - self.wag.weight) * (1.0 - exp(-dt / 0.3));
            if !self.wag.weight.is_finite() {
                self.wag.weight = 0.0;
            }
        }
        let own = self.tails.as_ref().map(|t| (t, &self.wag));
        let (ride, feel) = (self.ride, self.feel);
        // Before the vehicle's shape is known the tail stays up: let fall, it would drop into the thing.
        self.waits = if ride < 0.5 { 0.0 } else if f.seat.is_some() { UNKNOWN } else { self.waits + dt };
        let falls = self.waits >= UNKNOWN;
        self.limp += (if f.mood == Mood::Limp { 1.0 } else { 0.0 } - self.limp) * (1.0 - exp(-dt / 0.18));
        if !(self.limp > 1.0e-3) {
            self.limp = 0.0;
        }
        let limp = self.limp * (1.0 - ride) * (1.0 - seated);
        // Her tail's root this near the ground: she sits on it. (Kneeling it is twice as high.)
        let low = self.chains.iter().find(|c| c.def.kind == Kind::Tail && bodies[c.body].lost == 0).and_then(|c| {
            let b = &bodies[c.body];
            // (Not face down: crawling is not sitting. In the rest pose she faces -y.)
            let prone = dot(rotate(b.q, [0.0, -1.0, 0.0]), f.down);
            let (high, up) = (b.floor.filter(|_| c.live)? - dot(c.pose[0], b.down), 1.0 - smooth((prone - 0.45) / 0.3));
            Some((smooth((0.40 - high) / 0.12) * up, smooth((0.54 - high) / 0.14) * up))
        });
        // (Not in a vehicle, nor just out of one, with the thighs still raised.)
        let (low, squats) = if f.mood == Mood::Limp || self.ashore < 0.5 || self.sits { (0.0, 0.0) } else { low.map_or((0.0, 0.0), |l| (l.0 * (1.0 - ride), l.1 * (1.0 - ride))) };
        let knees = f.thighs.map_or(0.0, |t| t.iter().map(|l| dot(sub(l.0, l.1), f.down)).fold(0.0, f32::max));
        let squats = if knees.is_finite() { squats * smooth((knees - 0.12) / 0.12) } else { 0.0 };
        self.squats += (squats - self.squats) * (1.0 - exp(-dt / 0.1));
        if !(self.squats > 1.0e-3) {
            self.squats = 0.0;
        }
        self.rests += (low - self.rests) * (1.0 - exp(-dt / if low > self.rests { 0.6 } else { 0.25 }));
        if !(self.rests > 1.0e-3) {
            self.rests = 0.0;
        }
        let rests = self.rests;
        // (Only once she sits, and no longer.)
        let groom = if f.feel.groom.is_finite() { f.feel.groom.clamp(0.0, 1.0) * smooth((rests - 0.80) / 0.15) } else { 0.0 };
        self.laps = glide(self.laps.0, self.laps.1, groom, TAKES, dt);
        if !(self.laps.0 > 1.0e-3 && self.laps.1.is_finite()) {
            self.laps = (0.0, if groom > 0.0 && self.laps.1.is_finite() { self.laps.1.max(0.0) } else { 0.0 });
        }
        let laps = self.laps.0.min(1.0);
        let on = self.chains.iter().find(|c| c.def.kind == Kind::Tail).map(|c| c.body);
        let skirt: Vec<V3> = self.chains.iter().filter(|c| laps > 0.0 && c.def.kind == Kind::Cloth && Some(c.body) == on && c.live).flat_map(|c| c.x.iter().skip(1).copied()).collect();
        for c in self.chains.iter_mut().filter(|c| bodies[c.body].lost == 0) {
            let p = self.params[c.def.kind as usize];
            match c.def.kind {
                Kind::Tail => {
                    c.falls = falls;
                    c.tipsy = if feel.tipsy.is_finite() { feel.tipsy.clamp(0.0, 1.0) } else { 0.0 };
                    (0..c.rad.len()).for_each(|i| c.rad[i] = c.made[i] * feel.girth(c.along[i]));
                }
                Kind::Ear => c.listen(&feel, &bodies[c.body], dt),
                _ => {}
            }
            let b = &bodies[c.body];
            let ride = if c.def.kind == Kind::Cloth { ride.max(self.squats * (1.0 - limp)).max(seated) } else { ride };
            let mut lap = if ride > 0.0 && c.def.kind == Kind::Cloth { Lap::new(f, b) } else { None };
            if let Some(l) = &mut lap {
                l.tucked = smooth(seated / 0.5);
            }
            // How far over she is: her hips' own up against the world's.
            let over = 1.0 - dot(rotate(b.q, [0.0, 0.0, 1.0]), mul(f.down, -1.0));
            let lies = limp * smooth((over - 0.18) / 0.5);
            let fallen = if lies > 0.0 && c.def.kind == Kind::Cloth { Fallen::new(f, b, lies) } else { None };
            // (A tail is there or it isn't: what is drawn goes over from the one to the other.)
            let here = if c.def.kind == Kind::Tail { if self.sits { 1.0 - ride } else { 0.0 } } else { seated };
            c.lies = lies.max(rests).max(here);
            c.astride = self.ride > 0.5;
            c.indoors = here;
            if c.def.kind == Kind::Cloth {
                c.lies = c.lies.max(self.squats);
                c.gives = if GIVING.load(core::sync::atomic::Ordering::Relaxed) { self.squats * (1.0 - self.ride) * (1.0 - limp) } else { 0.0 };
            }
            c.curls = if c.def.kind == Kind::Tail { rests.max(here) } else { 0.0 };
            if c.curls > 0.0 {
                if here > rests { c.snuggle(f, b) } else { c.curl(f, b, laps, &skirt) }
            }
            c.pose(f, b, &self.anchors, &p, &self.phase, self.calm, dt, ride, own, lap.as_ref(), fallen.as_ref());
            c.springs(&p, self.calm);
        }

        // Fixed steps; `at` runs from the last frame's pose (0) to this one's (1).
        let before = self.accum;
        self.accum += dt;
        let steps = ((self.accum / H) as usize).min(40);
        self.accum = (self.accum - steps as f32 * H).clamp(0.0, H);
        for s in 1..=steps {
            let at = ((s as f32 * H - before) / dt).clamp(0.0, 1.0);
            for c in self.chains.iter_mut().filter(|c| bodies[c.body].lost == 0) {
                let p = &self.params[c.def.kind as usize];
                // The first step still covers `before` seconds of the last frame.
                let old = if s == 1 { before } else { 0.0 };
                let field = f.seat.map(|s| s.0);
                if c.riding && c.def.kind == Kind::Tail {
                    c.rope(&bodies[c.body], field, at, dt, old);
                } else {
                    c.advance(&bodies[c.body], p, at, dt, old, smooth(c.age / EASE) * (1.0 - 0.85 * self.calm), field);
                }
            }
            for (a, b, rest) in &self.links {
                let body = &bodies[self.chains[*a].body];
                if body.lost > 0 || self.chains[*a].riding {
                    continue;
                }
                let k = self.params[self.chains[*a].def.kind as usize].link;
                let (l, r) = self.chains.split_at_mut(*b);
                // (Lying on a seat they are closer together than they hang.)
                let k = if l[*a].def.kind == Kind::Cloth { k * (1.0 - smooth(l[*a].indoors / 0.7)) } else { k };
                tie(&mut l[*a], &mut r[0], rest, k);
                if l[*a].def.kind == Kind::Cloth {
                    sheet(&mut l[*a], &mut r[0], body, at);
                }
            }
            // A tail lies on a skirt, not in it.
            for i in 0..self.chains.len() {
                let c = &self.chains[i];
                if c.def.kind != Kind::Tail || bodies[c.body].lost > 0 || ride > 0.5 || c.riding {
                    continue;
                }
                for k in 1..c.x.len() {
                    let Some((n, by)) = self.off_the_skirt(i, k) else { continue };
                    let c = &mut self.chains[i];
                    c.x[k] = add(c.x[k], mul(n, by.min(SKIRT_SPEED * H)));
                    let vn = dot(c.v[k], n);
                    if vn < 0.0 {
                        c.v[k] = sub(c.v[k], mul(n, vn));
                    }
                }
            }
            for c in self.chains.iter_mut().filter(|c| bodies[c.body].lost == 0) {
                c.finish(at);
            }
        }
        let between = self.accum / H;
        for c in &mut self.chains {
            let b = &bodies[c.body];
            if let (0, Some(Some(a))) = (b.lost, self.anchors.get(b.anchor)) {
                c.show(*a, b, between);
            }
        }
    }

    /// Which way and how far point `k` of tail `tail` must go to lie on the skirt round the same body.
    fn off_the_skirt(&self, tail: usize, k: usize) -> Option<(V3, f32)> {
        let c = &self.chains[tail];
        let p = c.x[k];
        let mut best: Option<(f32, V3, V3)> = None;
        for (a, b, _) in &self.links {
            let (a, b) = (&self.chains[*a], &self.chains[*b]);
            if a.def.kind != Kind::Cloth || a.body != c.body {
                continue;
            }
            for i in 1..a.x.len().min(b.x.len()) {
                // The nearest place of the piece between the two columns.
                let (m0, m1) = (blend(a.x[i - 1], b.x[i - 1], 0.5), blend(a.x[i], b.x[i], 0.5));
                let share = |from: V3, to: V3| {
                    let d = sub(to, from);
                    (dot(sub(p, from), d) / dot(d, d).max(1.0e-8)).clamp(0.0, 1.0)
                };
                let t = share(m0, m1);
                let (l, r) = (blend(a.x[i - 1], a.x[i], t), blend(b.x[i - 1], b.x[i], t));
                let q = blend(l, r, share(l, r));
                let d = sub(p, q);
                let far = dot(d, d);
                if best.is_none_or(|b| far < b.0) {
                    best = Some((far, q, outside(sub(m1, m0), add(a.away, b.away), add(a.across, b.across))));
                }
            }
        }
        let (_, q, n) = best?;
        let d = sub(p, q);
        let up = dot(d, n);
        // Below the hem, or above the waist, there is no skirt to lie on.
        let aside = length(sub(d, mul(n, up)));
        // (It stands off in an arc, the most in its middle.)
        let full = SKIRT_AIR + SKIRT_ARC * sin(PI * c.along[k]) + 0.9 * c.rad[k];
        let there = (1.0 - smooth(aside / full)) * smooth(c.along[k] * c.len.iter().sum::<f32>() / 0.16);
        let by = (full * there - up).min(0.4) * if up < 0.0 { there } else { 1.0 };
        (by > 0.0 && there > 0.0).then_some((n, by))
    }
}

impl Body {
    /// Moves the frame of reference with the anchor and works out how the character moves.
    fn follow(&mut self, f: &Frame, a: Rigid, moved: V3, yaw: f32, dt: f32, real: f32, seated: f32) {
        let q = a.q;
        let at = add(rotate(q, self.origin), a.t);
        core::mem::swap(&mut self.caps, &mut self.caps0);
        self.rate0 = self.rate;
        if !self.live {
            (self.rate0, self.rate) = (0.0, 0.0);
            // (The speed stays: a pose that depends on it must not jump. It adapts at once.)
            (self.acc, self.turn, self.turn_acc) = ([0.0; 3], 0.0, 0.0);
        } else if dt > 0.0 {
            // Heading change of the anchor in the world: the ped's own plus the bone's on it. A
            // ped that snaps round while the bones turn back therefore counts as no movement.
            let d = times(q, conj(self.q));
            let s = if d[3] < 0.0 { -1.0 } else { 1.0 };
            let bone = 2.0 * atan2(s * d[2], s * d[3]);
            self.heading = wrap(self.heading + bone);
            let mut psi = wrap(yaw + bone);
            if psi.abs() > 1.0 {
                psi = 0.0; // a cut, not a turn
            }
            let way = sub(add(moved, at), turn_z(self.at, -yaw));
            let (vel, acc) = (turn_z(self.vel, -psi), turn_z(self.acc, -psi));
            let mut raw = turn_z(mul(way, 1.0 / real.max(1.0e-4)), -self.heading);
            if length(sub(raw, vel)) > WARP {
                // A teleport: carry on as before. If it lasts it is a speed (she sits in a car).
                self.odd = self.odd.saturating_add(1);
                if self.odd < 3 {
                    raw = vel;
                }
            } else {
                self.odd = 0;
            }
            for i in 0..3 {
                (self.vel[i], self.acc[i]) = glide(vel[i], acc[i], raw[i], 0.05, dt);
            }
            self.rate = psi / dt;
            (self.turn, self.turn_acc) = glide(self.turn, self.turn_acc, psi / dt, 0.03, dt);
        }
        (self.q, self.at) = (q, at);
        let down = turn_z(f.down, -self.heading);
        // (On a seat it is the vehicle that has an up and a down, and her own axes lean with it.)
        let down = if seated > 0.0 { blend(down, DOWN, smooth(seated)) } else { down };
        self.down = if down.iter().all(|x| x.is_finite()) { unit(down, DOWN) } else { DOWN };
        // This frame -> object space -> the vehicle.
        let back = Rigid { q: [0.0, 0.0, sin(0.5 * self.heading), cos(0.5 * self.heading)], t: at };
        self.seat = f.seat.map(|s| Rigid { q: normal4(times(s.1.q, back.q)), t: add(rotate(s.1.q, back.t), s.1.t) })
            .filter(|s| s.q.iter().chain(&s.t).all(|x| x.is_finite()));
        self.caps.clear();
        self.legs.clear();
        for c in f.capsules {
            let near = |p: V3, hip: bool| f.thighs.is_some_and(|t| t.iter().any(|l| length(sub(p, if hip { l.0 } else { l.1 })) < if hip { 0.05 } else { 0.02 }));
            self.legs.push(match (near(c.a, false), near(c.b, false)) {
                (true, false) => if near(c.b, true) { Leg::Thigh } else { Leg::FootB },
                (false, true) => if near(c.a, true) { Leg::Thigh } else { Leg::FootA },
                _ => Leg::No,
            });
            let ok = c.a.iter().chain(&c.b).chain(&[c.r]).all(|x| x.abs() < 1.0e3);
            let c = if ok { *c } else { Capsule { a: [0.0, 0.0, 1.0e4], b: [0.0, 0.0, 1.0e4], r: 0.0 } };
            self.caps.push(Capsule { a: self.inside(c.a), b: self.inside(c.b), r: c.r });
        }
        // She lies on the ground, wherever that is: just under her lowest part.
        self.floor = (f.mood == Mood::Limp || (f.feel.grounded || f.feel.aboard.is_some()) && f.ride < 0.5).then(|| self.caps.iter().filter(|c| c.r > 0.0).flat_map(|c| [dot(c.a, self.down) + c.r, dot(c.b, self.down) + c.r]).fold(f32::MIN, f32::max)).filter(|h| h.abs() < 1.0e3);
        // (Getting in, the hem gives way to her legs, not to the floor that comes up to it.)
        if f.mood != Mood::Limp && !f.feel.grounded {
            self.floor = self.floor.map(|h| h + SUNK * (1.0 - smooth(seated)));
        }
        if !self.live || self.caps0.len() != self.caps.len() {
            self.caps0.clone_from(&self.caps);
        }
        self.live = true;
    }

    /// How far a place in this frame is outside the vehicle, and which way is out.
    fn off_the_seat(&self, field: Option<&Field>, p: V3) -> Option<(f32, V3)> {
        let ground = self.floor.map(|h| (h - dot(p, self.down), mul(self.down, -1.0)));
        let seat = field.zip(self.seat).map(|(f, s)| {
            let (d, n) = f.at(add(rotate(s.q, p), s.t));
            (d, rotate(conj(s.q), n))
        });
        // (The nearest of them.)
        let near = |a: Option<(f32, V3)>, b: Option<(f32, V3)>| match (a, b) {
            (Some(g), Some(s)) => Some(if g.0 < s.0 { g } else { s }),
            (g, s) => g.or(s),
        };
        near(near(ground, seat), self.cushion.and_then(|c| c.at(p)))
    }

    /// Object space -> this frame of reference.
    fn inside(&self, p: V3) -> V3 {
        turn_z(sub(p, self.at), -self.heading)
    }
}

impl Chain {
    fn new(def: ChainDef, body: usize, index: u32, middle: V3) -> Self {
        let n = def.points.len();
        let len: Vec<f32> = def.points.windows(2).map(|w| length(sub(w[1], w[0])).max(1.0e-4)).collect();
        let total = len.iter().sum::<f32>().max(1.0e-4);
        let mut s = 0.0;
        let mut arc = vec![0.0; n];
        for i in 1..n {
            s += len[i - 1];
            arc[i] = s;
        }
        let rad: Vec<f32> = (0..n).map(|i| def.radius.get(i).or(def.radius.last()).copied().unwrap_or(0.01)).collect();
        // Lower hair hangs along the chest: directions blend with the drop below the root.
        let share = (1..n)
            .map(|i| {
                let drop = def.points[0][2] - 0.5 * (def.points[i][2] + def.points[i - 1][2]);
                if def.second.is_some() { 0.85 * smooth(drop / 0.34) } else { 0.0 }
            })
            .collect();
        let mean = mul(def.points.iter().fold([0.0; 3], |a, b| add(a, *b)), 1.0 / n.max(1) as f32);
        let from = if def.kind == Kind::Cloth { middle } else { def.points.first().copied().unwrap_or([0.0; 3]) };
        let d = sub(mean, from);
        let flat = length([d[0], d[1], 0.0]);
        let out_dir = if flat > 0.004 { [d[0] / flat, d[1] / flat, 0.0] } else { [0.0, 1.0, 0.0] };
        // A tail grows straight back, whichever way it is modelled to curl.
        let out_dir = match (def.kind, def.points.get(..2)) {
            (Kind::Tail, Some(p)) => [0.0, if p[1][1] < p[0][1] { -1.0 } else { 1.0 }, 0.0],
            _ => out_dir,
        };
        Chain {
            body,
            along: arc.iter().map(|a| a / total).collect(),
            solid: arc.iter().map(|a| smooth(a / (if def.kind == Kind::Tail { 0.5 } else { 0.35 } * total))).collect(),
            band: rad.iter().map(|r| if def.kind == Kind::Cloth { FOLDS } else { BAND.max(FUR * r) }).collect(),
            share,
            loose: if def.kind == Kind::Hair { smooth((total - 0.08) / 0.30) } else { 1.0 },
            out_dir,
            x: vec![[0.0; 3]; n],
            v: vec![[0.0; 3]; n],
            pose0: vec![[0.0; 3]; n],
            pose: vec![[0.0; 3]; n],
            rot: vec![ONE; len.len()],
            off0: vec![[0.0; 3]; n],
            off: vec![[0.0; 3]; n],
            shown: vec![[0.0; 3]; n],
            drawn: vec![ONE; len.len()],
            fade: vec![ONE; len.len()],
            age: 0.0,
            first: true,
            hold: ONE,
            step: vec![[0.0; 5]; n],
            away: [0.0, 1.0, 0.0],
            across: [1.0, 0.0, 0.0],
            open: [0.0; 2],
            parted0: vec![[0.0; 3]; n],
            parted: vec![[0.0; 3]; n],
            given: vec![[0.0; 3]; n],
            opened: false, long: 1.0, gives: 0.0,
            riding: false,
            falls: false,
            lies: 0.0,
            curls: 0.0,
            nest: Vec::new(),
            laid: 0.0,
            lays: 0,
            root: DOWN,
            astride: false,
            ease: EASE,
            indoors: 0.0,
            ways: Vec::new(),
            swaps: false,
            steady: 0.0,
            legs: 1.0,
            tipsy: 0.0,
            mounting: false,
            sat: false,
            clock: index as f32,
            seed: (index + 1).wrapping_mul(0x9E37_79B9) | 1,
            flick_in: 2.0 + 1.7 * index as f32,
            flick: 1.0,
            flick_size: 0.0,
            ear: [(0.0, 0.0); 2],
            made: rad.clone(),
            rad,
            out: vec![Rigid::IDENTITY; len.len()],
            len,
            def,
            live: false,
        }
    }

    /// Back to the style; what was drawn last fades out.
    fn settle(&mut self) {
        self.live = false;
        self.first = true;
        self.age = 0.0;
        self.ease = EASE;
        self.swaps = false;
        for o in self.off0.iter_mut().chain(&mut self.off).chain(&mut self.v) {
            *o = [0.0; 3];
        }
    }

    fn random(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed >> 8) as f32 / 16_777_216.0
    }

    /// The styled chain this frame, in the body's frame: anchor and second bone blended by
    /// direction, turned part of the way back to hanging, with idle movement and open cloth.
    #[allow(clippy::too_many_arguments)]
    fn pose(&mut self, f: &Frame, b: &Body, anchors: &[Option<Rigid>], p: &Params, phase: &[f32; 7], calm: f32, dt: f32, ride: f32, own: Option<(&Tails, &Wag)>, lap: Option<&Lap>, fallen: Option<&Fallen>) {
        let n = self.def.points.len();
        if n < 2 {
            return;
        }
        core::mem::swap(&mut self.pose, &mut self.pose0);
        core::mem::swap(&mut self.parted, &mut self.parted0);
        let home = [0.0, 0.0, sin(-0.5 * b.heading), cos(-0.5 * b.heading)];
        let qa = times(home, b.q);
        let qs = self.def.second.and_then(|s| *anchors.get(s)?).map(|r| times(home, r.q));
        self.hold = qa;
        self.age = (self.age + dt).min(10.0);
        self.pose[0] = rotate(qa, sub(self.def.points[0], b.origin));
        // Axes that go with the body: flattened ones would flip when it tips over.
        let (out, down) = (rotate(qa, self.out_dir), rotate(qa, DOWN));
        self.away = out;
        let across = cross(down, out);
        self.across = across;
        let speed = length([b.vel[0], b.vel[1], 0.0]);
        let run = speed * speed / (speed * speed + 9.0) * (1.0 - calm);
        let own = own.filter(|_| self.def.kind == Kind::Tail);
        let idle = p.idle.to_radians() * (1.0 - 0.7 * calm) * (1.0 - 0.6 * run) * (0.75 + 0.25 * sin(phase[3])) * (1.0 - own.map_or(0.0, |o| o.1.weight));
        self.riding = match self.def.kind {
            // (Getting down to the ground and up again her legs move under it: they still push it.)
            Kind::Cloth => self.astride && lap.is_some(),
            // (At once: held up by its springs it would press on the ground, and leap when they let go.)
            Kind::Tail => ride > 0.5 && self.falls || self.lies > 0.04,
            _ => false,
        };
        // Which side of her it is on, however far she leans. (On a seat she leans back so far that its place now says little: as it is
        // sewn on, then. In the rest pose she faces -y, her right is -x.)
        let flat = lap.map_or(out, |l| {
            let own = unit(sub(out, mul(l.down, dot(out, l.down))), out);
            if l.tucked <= 0.0 {
                return own;
            }
            let sewn = sub(mul(l.ahead, -self.out_dir[1]), mul(l.side[1], self.out_dir[0]));
            unit(blend(own, sewn, l.tucked), own)
        });
        self.legs = lap.map_or(1.0, |l| {
            let spread = (0..2).map(|i| dot(sub(l.knee[i], l.hip[i]), l.side[i])).fold(0.0, f32::max);
            1.0 - (1.0 - smooth((dot(flat, l.ahead) - 0.3) / 0.4)) * smooth((ride - 0.85) / 0.15) * smooth(l.tucked) * (1.0 - smooth((spread - 0.16) / 0.10))
        });
        self.sat = self.riding && self.def.kind == Kind::Cloth && lap.is_some_and(|l| l.tucked < 0.5 && dot(flat, l.ahead) < -0.7);
        let rope = ride.max(self.lies);
        self.mounting = self.def.kind == Kind::Tail && rope > 0.0;
        self.clock = (self.clock + dt) % 1000.0;
        let flick = self.ears(dt, calm);
        if self.def.kind == Kind::Cloth {
            // A leg throws it open quickly; it falls back more slowly, so that two running legs do
            // not beat it.
            let want = self.opening(f, b, qa, out);
            for (o, w) in self.open.iter_mut().zip(want) {
                let tau = if w > *o { 0.02 } else { 0.22 };
                *o = if self.opened { *o + (w - *o) * (1.0 - exp(-dt / tau)) } else { w };
            }
        }
        self.opened = true;
        let lies = if lap.is_some() { ride } else { 0.0 };
        let wraps = fallen.map_or(0.0, |l| l.much);
        let open = self.open.map(|o| o * (1.0 - lies.max(wraps)));
        let knee = f.thighs.map_or(0.4, |t| length(sub(t[0].1, t[0].0)));
        let (mut sway, mut nod, mut arc) = (0.0, 0.0, 0.0);
        // Her knees before her, getting down on the ground or up: pulled over them its front is too short for her shins,
        // and stands open. It gives, then, as cloth that isn't drawn tight does.
        let front = lap.map_or(0.0, |l| smooth((dot(flat, l.ahead) - 0.05) / 0.5));
        let long = if self.def.kind == Kind::Cloth { 1.0 + GIVES * self.gives * front } else { 1.0 };
        self.long += (long - self.long) * (1.0 - exp(-dt / 0.12));
        if !((self.long - 1.0).abs() > 1.0e-3 || long > 1.001) {
            self.long = 1.0;
        }
        let long = self.long;
        let mut shut = self.pose[0];
        let course = lap.map_or([[0.0; 3]; 6], |l| l.course(self.pose[0], flat));
        for k in 0..n - 1 {
            let t = 0.5 * (self.along[k] + self.along[k + 1]);
            let mut q = match qs {
                Some(s) => between(qa, s, self.share[k]),
                None => qa,
            };
            // Upside down there is no telling which way round to turn it: the less, the nearer.
            let hang = rotate(q, DOWN);
            let level = p.level * smooth(t / 0.6) * smooth((1.0 - hang[2]) / 0.8);
            if level > 0.0 {
                q = times(between(ONE, arc_of(hang, DOWN), level), q);
            }
            let wave = |j: usize, lag: f32| sin(phase[j] - lag * t);
            if idle > 0.0 {
                // A slow wave running down the chain, never quite repeating.
                sway += idle * (0.3 + 0.7 * t) * (0.55 * wave(0, 1.6) + 0.45 * wave(1, 2.3) + 0.22 * wave(2, 3.2));
                nod += idle * (0.2 + 0.8 * t) * (0.35 * wave(4, 1.8) + 0.25 * wave(5, 2.6) + 0.12 * wave(6, 1.0));
            }
            let raise = nod + p.lift.to_radians() * run * smooth((k as f32 + 1.0) / 3.0);
            if sway != 0.0 || raise != 0.0 {
                q = times(times(about(out, sway), about(across, raise)), q);
            }
            if flick != 0.0 {
                q = times(about(unit(sub(out, mul(down, 0.6)), out), flick), q);
            }
            if self.def.kind == Kind::Ear {
                q = times(self.ear_turn(qa, k), q);
            }
            let along = mul(sub(self.def.points[k + 1], self.def.points[k]), long);
            shut = add(shut, rotate(q, along));
            if open[0] + open[1] > 0.0 {
                // Past the knee cloth hangs again, unless the lower leg carries it.
                let a = soft_max(open[0] * (1.0 - 0.6 * smooth((arc + 0.5 * (self.len[k] * long) - 0.9 * knee) / 0.2)), open[1], 0.1) - 0.025;
                q = times(about(across, a), q);
            }
            arc += self.len[k] * long;
            if let (Some(l), true) = (lap, lies > 0.0) {
                let way = rotate(q, along);
                let to = l.way(&course, self.pose[k], flat, (arc - (self.len[k] * long), arc), t);
                q = times(arc_of(way, unit(blend(unit(way, DOWN), to, lies), way)), q);
            }
            if let Some(l) = fallen {
                let way = rotate(q, along);
                let to = l.way(out, self.pose[k], (arc - (self.len[k] * long), arc));
                q = times(arc_of(way, unit(blend(unit(way, DOWN), to, wraps), way)), q);
            }
            self.rot[k] = q;
            self.pose[k + 1] = add(self.pose[k], rotate(q, along));
            self.parted[k + 1] = sub(self.pose[k + 1], shut);
        }
        if self.def.kind == Kind::Tail && (own.is_some() || rope > 0.0) {
            self.tail_pose(b, qa, own, rope, dt);
        }
        if !self.live {
            self.pose0.clone_from(&self.pose);
            self.x.clone_from(&self.pose);
            self.parted0.clone_from(&self.parted);
            self.given.clone_from(&self.parted);
            self.live = true;
        } else if dt <= 0.0 {
            // No time passed: whatever the pose did, the chain goes along.
            for ((x, new), old) in self.x.iter_mut().zip(&self.pose).zip(&self.pose0) {
                *x = add(*x, sub(*new, *old));
            }
            self.given.clone_from(&self.parted);
            self.parted0.clone_from(&self.parted);
        }
    }

    /// The styled tail: its recorded movements, or straight back where it is a rope (then that is only what
    /// the curve is measured from).
    fn tail_pose(&mut self, b: &Body, qa: Quat, own: Option<(&Tails, &Wag)>, ride: f32, dt: f32) {
        let n = self.def.points.len();
        let (out, across) = (self.away, self.across);
        let down = rotate(qa, DOWN);
        let w = own.map_or(0.0, |o| o.1.weight) * (1.0 - ride);
        let plain: Vec<V3> = (0..n - 1).map(|k| unit(sub(self.pose[k + 1], self.pose[k]), DOWN)).collect();
        let flat = |v: V3| sub(v, mul(b.down, dot(v, b.down)));
        // (On her back "out of it" is into the ground, and which way along it anybody's guess: to her feet.)
        let level = unit(add(flat(out), mul(flat(rotate(qa, DOWN)), 0.6 * self.lies)), out);
        let (tipsy, time) = (w * self.tipsy, self.clock);
        let mut dir: Vec<V3> = (0..n - 1).map(|k| {
            let t = 0.5 * (self.along[k] + self.along[k + 1]);
            let mut d = plain[k];
            if let Some((tails, wag)) = own {
                let r = tails.way_of(wag, t);
                // It grows out of her back: the first piece hardly moves, the next ones more and more.
                let free = w * smooth((t + 0.02) / 0.34);
                d = unit(blend(d, sub(mul(out, -r[1]), add(mul(across, r[0]), mul(down, r[2]))), free), d);
                if tipsy > 0.0 {
                    // Wide, slow and never quite in time with itself, the tip long after the root.
                    let wide = 0.75 * sin(TAU * 0.31 * time - 3.4 * t) + 0.35 * sin(TAU * 0.193 * time - 2.1 * t + 1.3);
                    let high = 0.30 * sin(TAU * 0.23 * time - 2.6 * t + 0.7) + 0.22;
                    d = unit(add(d, mul(add(mul(across, wide), mul(down, high)), tipsy * smooth((t - 0.02) / 0.4))), d);
                }
            }
            let d = unit(blend(d, unit(add(level, mul(b.down, 0.3)), level), ride), d);
            match (self.curls > 0.0, self.nest.get(k), self.nest.get(k + 1)) {
                (true, Some(p), Some(q)) => unit(blend(d, unit(sub(*q, *p), d), if self.live || self.indoors <= 0.0 { self.curls * self.curls } else { self.curls }), d),
                _ => d,
            }
        }).collect();
        if w > 0.0 {
            // A gentle curve: no joint bends far, and neighbours share a bend.
            let most = (TAIL_BEND + 45.0 * (1.0 - w)).to_radians();
            for _ in 0..2 {
                for k in 1..dir.len() {
                    let (a, d) = (dir[k - 1], dir[k]);
                    let axis = cross(a, d);
                    let angle = atan2(length(axis), dot(a, d));
                    if angle > most {
                        dir[k] = rotate(about(unit(axis, across), most), a);
                    }
                }
                let was = dir.clone();
                for k in 1..dir.len() - 1 {
                    let even = unit(add(mul(was[k], 2.0), add(was[k - 1], was[k + 1])), was[k]);
                    dir[k] = unit(blend(was[k], even, w), was[k]);
                }
            }
        }
        // Between two passages it may have to turn right over: not in one frame.
        self.steady = if own.is_some_and(|o| o.1.turn >= 1.0) { (self.steady + dt / 0.5).min(1.0) } else { 0.0 };
        let (most, back) = ((8.0 + 52.0 * smooth((w - 0.75) / 0.2) * smooth(self.steady)) * dt, conj(qa));
        if self.live && self.ways.len() == dir.len() {
            for (d, was) in dir.iter_mut().zip(&self.ways) {
                let was = rotate(qa, *was);
                let axis = cross(was, *d);
                let angle = atan2(length(axis), dot(was, *d));
                if angle > most {
                    *d = rotate(about(unit(axis, across), most), was);
                }
            }
        }
        self.ways.clear();
        self.ways.extend(dir.iter().map(|d| rotate(back, *d)));
        // On the ground the pose is only what the rope is measured from: the rope as it lies, so that nothing
        // can leap when a direction turns over. Its root swings round slowly.
        if self.lies > 0.0 && self.x.len() == n && (self.live || self.indoors <= 0.0) {
            let much = smooth(self.lies / 0.1);
            self.root = unit(blend(self.root, dir[0], 1.0 - exp(-dt / 0.2)), dir[0]);
            dir[0] = unit(blend(dir[0], self.root, much), dir[0]);
            for k in 1..n - 1 {
                dir[k] = unit(blend(dir[k], unit(sub(self.x[k + 1], self.x[k]), dir[k]), much), dir[k]);
            }
        } else {
            self.root = dir[0];
        }
        // Each piece turned from the one before, the shortest way: turned one by one they were twisted
        // against each other, and the tail wrung like a cloth.
        let mut q = qa;
        for k in 0..n - 1 {
            let along = sub(self.def.points[k + 1], self.def.points[k]);
            q = normal4(times(arc_of(rotate(q, along), dir[k]), q));
            let next = add(self.pose[k], rotate(q, along));
            self.parted[k + 1] = add(self.parted[k + 1], sub(next, self.pose[k + 1]));
            self.pose[k + 1] = next;
            self.rot[k] = q;
        }
    }

    /// Where a tail lies when she sits on the ground: out beside her and round to the front, the tip now and
    /// then lifted a little. `laps`: how much of it she has taken over her lap, and the `skirt` it lies on there.
    fn curl(&mut self, f: &Frame, b: &Body, laps: f32, skirt: &[V3]) {
        let (Some(l), Some(floor)) = (Lap::new(f, b), b.floor) else {
            self.curls = 0.0;
            return;
        };
        let hip = mul(add(l.hip[0], l.hip[1]), 0.5);
        if self.curls < 0.2 {
            // (Where most of it is and where it swings to.)
            let n = self.x.len();
            let lean = (n / 2..n).map(|i| dot(add(sub(self.x[i], self.x[0]), mul(self.v[i], 0.1)), l.side[1])).sum::<f32>();
            self.lays = (lean > 0.0) as usize;
        }
        let level = |p: V3, up: f32| add(p, mul(b.down, floor - up - dot(p, b.down)));
        let middle = add(hip, mul(l.ahead, 0.05));
        let time = self.clock;
        let tap = sin(TAU * 0.11 * time).max(0.0) * (0.5 + 0.5 * sin(TAU * 0.8 * time));
        self.nest.clear();
        self.laid = 0.0;
        let mut s = 0.0;
        let far = NEST.max(self.len.iter().sum::<f32>() / ROUND_HER);
        for i in 0..self.along.len() {
            if i > 0 {
                s += self.len[i - 1];
            }
            let turn = s / far;
            let tip = smooth((s - 0.42) / 0.3);
            let up = 0.6 * self.rad[i] + 0.13 * tip * tap;
            let p = add(middle, mul(add(mul(l.side[self.lays], sin(turn)), mul(l.ahead, -cos(turn))), far - 0.05 * tip));
            self.nest.push(level(p, up));
        }
        // (From where it grows, piece by piece: one it can't reach it would hunt for, and climb over her.)
        self.nest[0] = self.x[0];
        self.nest = in_lengths(&curve(&self.nest), self.x[0], &self.len);
        if laps > 0.0 {
            self.over_her_lap(&l, laps, skirt);
        }
    }

    /// Takes its nest from the ground beside her over her legs: always over them and what she wears, also on the way.
    fn over_her_lap(&mut self, l: &Lap, laps: f32, skirt: &[V3]) {
        let mid = mul(add(l.hip[0], l.hip[1]), 0.5);
        let up = |p: V3| dot(sub(mid, p), l.down);
        // As high as it is meant to be, or as her legs and her skirt hold it: smooth, or it would climb each fold in steps.
        let held = |p: V3, h: f32, thick: f32| {
            let mut top = h;
            let mut on = |c: V3, over: f32| {
                let d = sub(p, c);
                let aside = sub(d, mul(l.down, dot(d, l.down)));
                top = soft_max(top, up(c) + over - 2.2 * dot(aside, aside), 0.015);
            };
            for i in 0..2 {
                for (from, to) in [(l.hip[i], l.knee[i]), (l.knee[i], l.foot[i])] {
                    (0..5).for_each(|k| on(blend(from, to, k as f32 / 4.0), ON_LEGS));
                }
            }
            skirt.iter().for_each(|c| on(*c, ON_SKIRT.0 + ON_SKIRT.1 * thick));
            add(p, mul(l.down, up(p) - top))
        };
        let mut by = vec![self.x[0]];
        by.extend(OVER_HER_LAP.iter().enumerate().map(|(i, &[x, y, h])| {
            let k = (i + 1) * (self.rad.len() - 1) / OVER_HER_LAP.len();
            held(add(mid, add(mul(l.side[self.lays], x), mul(l.ahead, y))), h, self.rad[k])
        }));
        let lap = in_lengths(&curve(&by), self.x[0], &self.len);
        for ((p, q), r) in self.nest.iter_mut().zip(lap).zip(&self.rad) {
            let on = blend(*p, q, laps);
            // (Half way there her knee is under it.)
            *p = blend(on, held(on, up(on), *r), smooth(4.0 * laps * (1.0 - laps)));
        }
        let half = self.x.len() / 2;
        let miss = self.x[half..].iter().zip(&self.nest[half..]).map(|(x, p)| length(sub(*x, *p))).fold(0.0, f32::max);
        self.laid = laps * (1.0 - smooth((miss - 0.05) / 0.15));
    }

    /// Where a tail lies when she sits in a vehicle: round her waist and along the top of one thigh, the tip across at the knees. On
    /// the side away from the door.
    fn snuggle(&mut self, f: &Frame, b: &Body) {
        let Some(l) = Lap::new(f, b) else {
            self.curls = 0.0;
            return;
        };
        let to = f.feel.aboard.map_or(0.0, |v| dot(turn_z(v, -b.heading), l.side[1]));
        // (Not while she turns round in the door.)
        let level = (0..2).map(|k| 0.5 * dot(unit(sub(l.knee[k], l.hip[k]), l.down), l.down)).sum::<f32>() < 0.3;
        if to.abs() > 0.15 && to.is_finite() && (level || !self.live) && self.lays != (to > 0.0) as usize {
            self.lays = (to > 0.0) as usize;
            if self.live {
                // (She moved over to the other seat.)
                self.settle();
                self.ease = EASE_SEAT;
                self.swaps = true;
            }
        }
        let i = self.lays;
        let mid = mul(add(l.hip[0], l.hip[1]), 0.5);
        let up = dot(sub(l.knee[0], l.knee[1]), l.down);
        let knee = sub(blend(l.knee[0], l.knee[1], 0.5 + 0.3 * (up / 0.15).clamp(-1.0, 1.0)), mid);
        let run = add(mul(l.ahead, dot(knee, l.ahead)), mul(l.down, dot(knee, l.down)));
        let root = if self.live { self.x[0] } else {
            f.anchors.get(self.def.anchor).map_or(self.x[0], |a| b.inside(add(rotate(a.q, self.def.points[0]), a.t)))
        };
        let d = sub(root, mid);
        let tap = sin(TAU * 0.11 * self.clock).max(0.0) * (0.5 + 0.5 * sin(TAU * 0.8 * self.clock));
        let mut by = vec![root, add(add(mid, mul(l.side[i], 0.10)), add(mul(l.ahead, 0.5 * dot(d, l.ahead) - 0.005), mul(l.down, 0.5 * dot(d, l.down) - 0.085)))];
        by.extend(ON_HER_LAP.iter().map(|&(x, s, h, tip)| add(add(mid, mul(l.side[i], x)), sub(mul(run, s), mul(l.down, h + 0.04 * tip * tap)))));
        let line = curve(&by);
        self.nest = in_lengths(&line, root, &self.len);
    }

    /// One step of a tail as a rope: it falls, the air drags on it, it lies on what is under it.
    fn rope(&mut self, b: &Body, field: Option<&Field>, at: f32, dt: f32, old: f32) {
        let n = self.def.points.len();
        let still = 1.0 - self.indoors;
        let lag = -(b.rate0 * old + b.rate * (H - old)) * still;
        for i in 1..n {
            self.given[i] = blend(self.parted0[i], self.parted[i], at);
        }
        self.v[0] = mul(sub(self.pose[0], self.pose0[0]), 1.0 / dt);
        self.x[0] = blend(self.pose0[0], self.pose[0], at);
        let vel = mul(b.vel, still);
        // (Never more than 3 m/s2 of what the vehicle does: she holds on to it.)
        let felt = mul(b.acc, 0.3);
        let acc = blend(b.acc, mul(felt, 1.0 / sqrt(1.0 + dot(felt, felt) / 9.0)), self.indoors);
        let speed = length(vel);
        let (flow, time) = (speed.min(45.0), self.clock + at * dt);
        let mut was = self.x.clone();
        let mut fell = vec![0.0f32; n];
        for i in 1..n {
            let (x, v) = (turn_z(self.x[i], lag), turn_z(self.v[i], lag));
            was[i] = x;
            let s = self.along[i];
            // Still air, but for her own speed and what she and the machine stir up.
            let beat = |hz: f32, k: f32| sin(TAU * hz * time - k * s);
            let hz = 1.1 + 0.11 * flow;
            let stir = add(mul(self.across, 0.6 * beat(hz, 4.5) + 0.4 * beat(1.7 * hz, 7.0)), mul(b.down, 0.5 * beat(1.3 * hz, 5.5)));
            let air = add(mul(add(vel, v), -1.0), mul(stir, 0.16 * flow));
            let dir = unit(sub(x, was[i - 1]), b.down);
            let flat = mul(dir, dot(air, dir));
            let drag = mul(add(sub(air, flat), mul(flat, 0.25)), DRAG * length(air).min(40.0) * (0.3 + 0.7 * smooth(s / 0.4)));
            let mut nv = add(v, mul(sub(add(mul(b.down, WEIGHT), drag), acc), H));
            // (Muscle and fur: its pieces don't swing on their own for long.)
            nv = mul(add(nv, mul(sub(self.v[i - 1], nv), 1.0 - exp(-6.0 * H))), exp(-1.4 * H));
            if let (true, Some(to)) = (self.curls > 0.0, self.nest.get(i)) {
                // She lays it there: a soft pull, her own strength against its weight.
                let k = self.curls * smooth(self.along[i] / 0.15);
                let pull = mul(sub(*to, x), 55.0);
                let l = length(pull);
                let pull = mul(pull, 1.0 / (1.0 + l / (13.0 + 12.0 * self.indoors)));
                nv = mul(add(nv, mul(sub(pull, mul(b.down, 0.9 * WEIGHT)), k * H)), exp(-(11.0 - 4.0 * self.indoors) * k * H));
            }
            fell[i] = length(nv);
            self.x[i] = add(x, mul(nv, H));
        }
        let first = unit(sub(self.pose[1], self.pose[0]), b.down);
        let narrow = |i: usize| {
            let (p, q) = (self.len[i - 1], self.len[i]);
            sqrt(p * p + q * q + 2.0 * p * q * cos(ROPE_BEND.to_radians()))
        };
        let least: Vec<f32> = (0..n).map(|i| if i == 0 || i + 1 >= n { 0.0 } else { narrow(i) }).collect();
        let mut pressed = vec![0.0f32; n];
        let mut out_of = vec![[0.0f32; 3]; n];
        // (With few passes the stiffness and the lengths never agree, and what is left over sets it swinging.)
        for pass in 0..36 {
            for i in 1..n {
                let d = sub(self.x[i], self.x[i - 1]);
                let l = length(d).max(1.0e-5);
                let off = mul(d, (l - self.len[i - 1]) / l);
                if i == 1 {
                    self.x[1] = sub(self.x[1], off);
                } else {
                    self.x[i - 1] = add(self.x[i - 1], mul(off, 0.5));
                    self.x[i] = sub(self.x[i], mul(off, 0.5));
                }
            }
            // It grows out of her back.
            let d = unit(sub(self.x[1], self.x[0]), first);
            let axis = cross(first, d);
            let angle = atan2(length(axis), dot(first, d));
            let most = 28.0f32.to_radians();
            if angle > most {
                self.x[1] = add(self.x[0], mul(rotate(about(unit(axis, self.across), most), first), self.len[0]));
            }
            for i in 1..n - 1 {
                let d = sub(self.x[i + 1], self.x[i - 1]);
                let l = length(d);
                if l < least[i] {
                    // (Both ends alike: anything else would be a push from nowhere, and set it spinning.)
                    let push = mul(unit(d, first), least[i] - l);
                    if i > 1 {
                        self.x[i + 1] = add(self.x[i + 1], mul(push, 0.5));
                        self.x[i - 1] = sub(self.x[i - 1], mul(push, 0.5));
                    } else {
                        self.x[i + 1] = add(self.x[i + 1], push);
                    }
                }
            }
            for i in (1..n).filter(|_| pass % 4 == 3) {
                // The points, and half way between them.
                for half in [false, true] {
                    let p = if half { mul(add(self.x[i], self.x[i - 1]), 0.5) } else { self.x[i] };
                    let r = PRESS * if half { 0.5 * (self.rad[i] + self.rad[i - 1]) } else { self.rad[i] };
                    let Some((far, up)) = b.off_the_seat(field, p) else { break };
                    let deep = (r - far).min(0.05);
                    if deep <= 0.0 {
                        continue;
                    }
                    let go = mul(up, 0.7 * deep);
                    self.x[i] = add(self.x[i], go);
                    if half && i > 1 {
                        self.x[i - 1] = add(self.x[i - 1], go);
                    }
                    if !half {
                        pressed[i] = pressed[i].max(deep);
                        out_of[i] = up;
                    }
                }
                // (Lying round her it goes under an arm she leans on: the thin ones.)
                for (c, c0) in b.caps.iter().zip(&b.caps0).filter(|c| self.curls <= 0.0 || c.0.r > 0.05) {
                    let near = nearest(blend(c0.a, c.a, at), blend(c0.b, c.b, at), self.x[i]);
                    let d = sub(self.x[i], near);
                    let r = (c.r + PRESS * self.rad[i]) * self.solid[i];
                    let l = length(d);
                    if l < r && l > 1.0e-4 {
                        self.x[i] = add(self.x[i], mul(d, 0.5 * (r - l).min(0.04) / l));
                    }
                }
            }
        }
        for i in 1..n {
            let mut go = sub(self.x[i], was[i]);
            if self.curls > 0.0 {
                // She lays it round her without haste, whatever pulls at it.
                let most = (FASTEST + (CALM - FASTEST) * smooth(self.curls / 0.3)) * H;
                go = mul(go, 1.0 / sqrt(1.0 + dot(go, go) / (most * most)));
                self.x[i] = add(was[i], go);
            }
            if pressed[i] > 0.0 {
                // Lying on something it stays where it is until something pulls hard enough.
                let up = out_of[i];
                let slide = sub(go, mul(up, dot(go, up)));
                let l = length(slide);
                let grip = FRICTION * WEIGHT * H * H * (1.0 + 40.0 * pressed[i]) * (1.0 - 0.8 * self.indoors);
                let keep = if l > grip { 1.0 - grip / l } else { 0.0 };
                self.x[i] = sub(self.x[i], mul(slide, 1.0 - keep));
                go = sub(self.x[i], was[i]);
            }
            // (Pushing it off something must not make it faster than it was.)
            let v = mul(go, 1.0 / H);
            let l = length(v);
            let most = (fell[i] + 0.4 * (1.0 - self.curls)).min(FASTEST);
            self.v[i] = if l > most { mul(v, most / l) } else { v };
        }
    }

    /// Which side of her an ear is on: -1 her left, 1 her right (the rest pose faces -y, so her left is at +x there).
    fn ear_side(&self) -> f32 {
        if self.def.points.first().is_some_and(|p| p[0] > 0.0) { -1.0 } else { 1.0 }
    }

    /// Turns an ear to what it hears, or lays it flat.
    fn listen(&mut self, f: &Feel, b: &Body, dt: f32) {
        let side = self.ear_side();
        let to = f.heard[if side < 0.0 { 0 } else { 1 }].map_or(0.0, |v| {
            // Seen from the head: its own ahead, right and up.
            let v = rotate(conj(b.q), v);
            let (right, ahead) = (-v[0], -v[1]);
            if !(right * right + ahead * ahead > 1.0e-6) {
                return 0.0;
            }
            // How far round to this ear's side it is; what is right behind her has both ears turn back.
            let round = atan2(right * side, ahead).to_degrees();
            let round = if round < -140.0 { round + 360.0 } else { round };
            (round - EAR_OPEN).clamp(-EAR_IN, EAR_OUT).to_radians()
        });
        // Tipsy, her left ear hangs.
        let hangs = if side < 0.0 { 0.42 * f.tipsy.clamp(0.0, 1.0) } else { 0.0 };
        let flat = f.flat.clamp(0.0, 1.0).max(hangs);
        for (s, want) in self.ear.iter_mut().zip([to * (1.0 - flat), flat]) {
            if want.is_finite() {
                let (x, v) = glide(s.0, s.1, want, EAR_TIME, dt);
                *s = if x.is_finite() && v.is_finite() { (x, v) } else { (0.0, 0.0) };
            }
        }
    }

    /// That turn for piece `k`, about the head's own axes: the foot of an ear hardly moves, its shell does.
    fn ear_turn(&self, qa: Quat, k: usize) -> Quat {
        let [(turn, _), (flat, _)] = self.ear;
        if turn.abs() < 1.0e-4 && flat.abs() < 1.0e-4 {
            return ONE;
        }
        let share = (0.55 + 0.3 * k as f32).min(1.0);
        let side = self.ear_side();
        // (In the rest pose she faces -y: her right is -x.)
        let (up, right, ahead) = (rotate(qa, [0.0, 0.0, 1.0]), rotate(qa, [-1.0, 0.0, 0.0]), rotate(qa, [0.0, -1.0, 0.0]));
        // Outward for the right ear is clockwise from above.
        let round = about(up, -side * turn * share);
        let back = about(right, flat * EAR_BACK.to_radians() * share);
        let down = about(ahead, side * flat * EAR_DOWN.to_radians() * share);
        times(down, times(back, round))
    }

    /// An ear twitches now and then: one or two quick turns.
    fn ears(&mut self, dt: f32, calm: f32) -> f32 {
        if self.def.kind != Kind::Ear {
            return 0.0;
        }
        self.flick_in -= dt;
        if self.flick_in <= 0.0 {
            let (a, b, c) = (self.random(), self.random(), self.random());
            self.flick_in = 3.5 + 8.0 * a;
            self.flick_size = (12.0 + 12.0 * b).to_radians() * if c < 0.35 { 2.0 } else { 1.0 };
            self.flick = 0.0;
        }
        if self.flick >= 1.0 {
            return 0.0;
        }
        let twice = self.flick_size > 0.42;
        self.flick += dt / if twice { 0.42 } else { 0.22 };
        let u = self.flick.min(1.0);
        let s = sin(u * PI * if twice { 2.0 } else { 1.0 });
        let size = if twice { 0.5 } else { 1.0 };
        self.flick_size * size * s * s * (1.0 - 0.4 * calm)
    }

    /// How far a cloth column must swing out for the thighs and for the lower legs, radians: a
    /// smooth maximum over both legs, fading with the sideways distance between leg and column.
    /// A capsule that starts at a knee is taken to be that lower leg.
    fn opening(&self, f: &Frame, b: &Body, qa: Quat, out: V3) -> [f32; 2] {
        let Some(legs) = f.thighs else { return [0.0; 2] };
        let down = rotate(qa, DOWN);
        let out = unit(sub(out, mul(down, dot(out, down))), out);
        let beside = cross(down, out);
        let root = self.pose[0];
        // The style's own flare: outward metres per metre down.
        let (first, last) = (self.def.points[0], self.def.points[self.def.points.len() - 1]);
        let d = sub(last, first);
        let flare = atan2(dot(d, self.out_dir), (-d[2]).max(0.01));
        let mut open = [0.0; 2];
        let mut part = |which: usize, from: V3, to: V3| {
            for u in [0.4, 0.7, 1.0] {
                let c = sub(blend(from, to, u), root);
                let near = 1.0 - smooth((dot(c, beside).abs() - 0.5 * THIGH) / 0.36);
                // (A knee higher than the waist takes the cloth past the level.)
                let ahead = dot(c, out) + THIGH;
                let need = atan2(ahead, dot(c, down).max(-0.35 * ahead.max(0.0)).max(-0.3)) - flare;
                open[which] = soft_max(open[which], need.min(1.7) * near, 0.12);
            }
        };
        for (hip, knee) in legs {
            if !hip.iter().chain(&knee).all(|x| x.is_finite()) {
                continue;
            }
            part(0, b.inside(hip), b.inside(knee));
            for (c, raw) in b.caps.iter().zip(f.capsules) {
                let other = if length(sub(raw.a, knee)) < 0.02 { raw.b } else if length(sub(raw.b, knee)) < 0.02 { raw.a } else { continue };
                if length(sub(other, hip)) > 0.05 && c.r > 0.0 {
                    part(1, b.inside(knee), b.inside(add(other, mul(unit(sub(other, knee), DOWN), FOOT))));
                }
            }
        }
        open.map(|o| (o - 0.03).max(0.0))
    }

    /// One exact step of the damped spring, as coefficients.
    fn springs(&mut self, p: &Params, calm: f32) {
        let stiff = (1.0 + 0.6 * calm) * (1.0 + 2.0 * (1.0 - self.loose));
        let z = (p.damping + (0.95 - p.damping) * calm.max(0.7 * (1.0 - self.loose))).clamp(0.05, 0.98);
        for (c, t) in self.step.iter_mut().zip(&self.along) {
            let w = TAU * (p.f0 + (p.f1 - p.f0) * t).clamp(0.05, 30.0) * stiff;
            let wd = w * sqrt(1.0 - z * z);
            let e = exp(-z * w * H);
            let (s, co) = (sin(wd * H), cos(wd * H));
            *c = [e * (co + z * w / wd * s), e * s / wd, -e * w * w / wd * s, e * (co - z * w / wd * s), 1.0 / (w * w)];
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn advance(&mut self, b: &Body, p: &Params, at: f32, dt: f32, old: f32, awake: f32, field: Option<&Field>) {
        let n = self.def.points.len();
        if n < 2 {
            return;
        }
        let limit = |w: f32| w / sqrt(1.0 + (w / p.turn_max.max(0.1)) * (w / p.turn_max.max(0.1)));
        let lag = -p.turn * awake * (limit(b.rate0) * old + limit(b.rate) * (H - old));
        let rate = limit(b.turn);
        let push = add(mul(b.acc, -p.inertia * (1.0 - 0.5 * self.indoors)), mul(b.vel, -p.wind * (1.0 - self.indoors)));
        let m = p.inertia_max.max(0.1);
        let push = mul(push, awake / sqrt(1.0 + dot(push, push) / (m * m)));
        let spin = p.swing_out * awake * rate * rate;
        let reach = 0.25 + 0.75 * self.loose;

        if matches!(self.def.kind, Kind::Cloth | Kind::Tail) {
            for i in 1..n {
                let now = blend(self.parted0[i], self.parted[i], at);
                // (Not while a tail turns into a rope or back: it falls and rises by itself.)
                if !self.mounting {
                    self.x[i] = add(self.x[i], sub(now, self.given[i]));
                }
                self.given[i] = now;
            }
        }
        self.v[0] = mul(sub(self.pose[0], self.pose0[0]), 1.0 / dt);
        self.x[0] = blend(self.pose0[0], self.pose[0], at);
        let mut last = self.x[0];
        let mut bend = ONE;
        for i in 1..n {
            let t = self.along[i];
            // The body turned under it.
            let (x, v) = (turn_z(self.x[i], lag), turn_z(self.v[i], lag));
            let here = blend(self.pose0[i], self.pose[i], at);
            let before = last;
            let way = sub(here, before);
            last = here;
            let l = self.len[i - 1] * self.long;
            let from = self.x[i - 1];

            let goal = add(from, mul(unit(rotate(between(ONE, bend, p.follow), way), way), l));
            let mut goal = blend(goal, here, p.whole);
            if p.even > 0.0 && i + 1 < n {
                let next = sub(turn_z(self.x[i + 1], lag), blend(self.pose0[i + 1], self.pose[i + 1], at));
                let mid = mul(add(sub(from, before), next), 0.5);
                goal = blend(goal, add(here, mid), p.even);
            }
            let force = add(push, [spin * x[0], spin * x[1], 0.0]);
            goal = add(goal, mul(force, t.max(0.3) * self.step[i][4]));
            let cloth = self.def.kind == Kind::Cloth;
            for ((c, c0), leg) in b.caps.iter().zip(&b.caps0).zip(&b.legs).filter(|l| !self.sat && (!self.riding || *l.1 == Leg::No)) {
                goal = if cloth && *leg != Leg::No {
                    // Over the leg, not to whichever side of it the point has got.
                    let (c, c0) = (thin(with_foot(c, *leg), self.legs), with_foot(c0, *leg));
                    let (ca, cb) = (blend(c0.a, c.a, at), blend(c0.b, c.b, at));
                    let n = outside(sub(goal, from), self.away, self.across);
                    add(goal, mul(n, soft_push(under(goal, n, ca, cb, self.reach(i, here, ca, cb, c.r), self.band[i]), self.band[i])))
                } else {
                    self.clear(goal, i, here, x, c, c0, at)
                };
            }

            let k = self.step[i];
            let d = sub(x, goal);
            let mut nx = add(goal, add(mul(d, k[0]), mul(v, k[1])));
            let mut nv = add(mul(d, k[2]), mul(v, k[3]));

            // Bend limit, soft from 60 % on.
            let limit = (p.bend0 + (p.bend1 - p.bend0) * t).to_radians() * reach;
            let (soft, style) = (0.6 * limit, unit(way, [0.0, 0.0, -1.0]));
            let mut dir = unit(sub(nx, from), style);
            let axis = cross(style, dir);
            let angle = atan2(length(axis), dot(style, dir));
            if angle > soft {
                let axis = unit(axis, square(style));
                let over = (angle - soft) / (limit - soft);
                dir = rotate(about(axis, soft + (limit - soft) * (1.0 - exp(-over))), style);
                let outward = cross(axis, dir);
                let speed = dot(sub(nv, self.v[i - 1]), outward);
                if speed > 0.0 {
                    nv = sub(nv, mul(outward, speed * over.min(1.0)));
                }
            }
            nx = add(from, mul(dir, l));

            for ((c, c0), leg) in b.caps.iter().zip(&b.caps0).zip(&b.legs).filter(|l| !self.sat && (!self.riding || *l.1 == Leg::No)) {
                if cloth && *leg != Leg::No {
                    let n = outside(sub(nx, from), self.away, self.across);
                    self.lift(&mut nx, &mut nv, i, here, n, &thin(with_foot(c, *leg), self.legs), &with_foot(c0, *leg), at, dt);
                } else {
                    self.collide(&mut nx, &mut nv, i, here, c, c0, at, dt);
                }
            }
            if let (true, Some((far, up))) = ((self.riding && !self.sat || cloth && self.lies > 0.1 || self.def.kind == Kind::Tail && b.floor.is_some()) && i > 1, b.off_the_seat(field, nx)) {
                let deep = (self.rad[i] + 0.012 - far).min(0.08);
                if deep > 0.0 {
                    nx = add(nx, mul(up, 0.5 * deep));
                    let vn = dot(nv, up);
                    if vn < 0.0 {
                        nv = sub(nv, mul(up, vn));
                    }
                }
            }
            self.hold(i, nx, nv);
            bend = arc_of(way, sub(self.x[i], from));
        }
    }

    /// Radius of capsule `c` for point `i`: near the root never more than the style leaves free.
    fn reach(&self, i: usize, here: V3, a: V3, b: V3, r: f32) -> f32 {
        let full = r + self.rad[i];
        let free = length(sub(here, nearest(a, b, here)));
        if free < full { free + (full - free) * self.solid[i] } else { full }
    }

    /// Moves a goal out of a body part, to the side the point is on.
    fn clear(&self, goal: V3, i: usize, here: V3, x: V3, c: &Capsule, c0: &Capsule, at: f32) -> V3 {
        let (a, b) = (blend(c0.a, c.a, at), blend(c0.b, c.b, at));
        let near = nearest(a, b, goal);
        let d = sub(goal, near);
        let band = self.band[i];
        let most = c.r + self.rad[i] + band;
        if dot(d, d) > most * most {
            return goal;
        }
        let r = self.reach(i, here, a, b, c.r);
        let away = unit(sub(x, nearest(a, b, x)), [0.0, 0.0, 1.0]);
        add(goal, mul(unit(add(d, mul(away, 0.25 * r)), away), soft_push(r - length(d), band)))
    }

    fn collide(&self, x: &mut V3, v: &mut V3, i: usize, here: V3, c: &Capsule, c0: &Capsule, at: f32, dt: f32) {
        let (a, b) = (blend(c0.a, c.a, at), blend(c0.b, c.b, at));
        let near = nearest(a, b, *x);
        let d = sub(*x, near);
        let band = self.band[i];
        let most = c.r + self.rad[i] + band;
        if dot(d, d) > most * most {
            return;
        }
        let r = self.reach(i, here, a, b, c.r);
        let depth = r - length(d);
        if depth < -band {
            return;
        }
        let n = unit(d, unit(sub(here, near), [0.0, 0.0, 1.0]));
        let speed = mul(add(sub(c.a, c0.a), sub(c.b, c0.b)), 0.5 / dt);
        let toward = dot(speed, n).clamp(0.0, FASTEST);
        let grip = ((depth + band) / band).min(1.0);
        *x = add(*x, mul(n, (0.4 * soft_push(depth, band) + 0.6 * (depth - 0.5 * (band - BAND)).max(0.0)).min((OUT_SPEED + toward) * H)));
        let vn = dot(*v, n) - toward.min(2.0);
        if vn < 0.0 {
            *v = sub(*v, mul(n, vn * grip * grip));
        }
    }

    /// Cloth against a leg: always out over it, also when the leg has already gone through.
    fn lift(&self, x: &mut V3, v: &mut V3, i: usize, here: V3, n: V3, c: &Capsule, c0: &Capsule, at: f32, dt: f32) {
        let (a, b) = (blend(c0.a, c.a, at), blend(c0.b, c.b, at));
        let r = self.reach(i, here, a, b, c.r);
        let depth = under(*x, n, a, b, r, self.band[i]);
        if depth <= -self.band[i] {
            return;
        }
        let speed = dot(mul(add(sub(c.a, c0.a), sub(c.b, c0.b)), 0.5 / dt), n).clamp(0.0, FASTEST);
        *x = add(*x, mul(n, (0.4 * soft_push(depth, self.band[i])).min((OUT_SPEED + speed).min(KICK) * H)));
        let vn = dot(*v, n) - speed.min(1.0);
        let grip = ((depth + self.band[i]) / (2.0 * self.band[i])).min(1.0);
        if vn < 0.0 {
            *v = sub(*v, mul(n, vn * grip * grip));
        }
    }

    /// Stores a point at its segment's length, without speed along the segment.
    fn hold(&mut self, i: usize, x: V3, v: V3) {
        let from = self.x[i - 1];
        let dir = unit(sub(x, from), unit(sub(self.pose[i], self.pose[i - 1]), [0.0, 0.0, -1.0]));
        let mut v = sub(v, mul(dir, dot(sub(v, self.v[i - 1]), dir)));
        let speed = length(v);
        if speed > FASTEST {
            v = mul(v, FASTEST / speed);
        }
        self.x[i] = add(from, mul(dir, self.len[i - 1] * self.long));
        self.v[i] = v;
    }

    /// End of a step: lengths once more (ties moved points) and the offset from the pose.
    fn finish(&mut self, at: f32) {
        core::mem::swap(&mut self.off0, &mut self.off);
        let mut good = true;
        for i in 0..self.x.len() {
            if i > 0 {
                self.hold(i, self.x[i], self.v[i]);
            }
            self.off[i] = sub(self.x[i], blend(self.pose0[i], self.pose[i], at));
            good &= self.x[i].iter().chain(&self.v[i]).all(|a| a.is_finite());
        }
        if !good {
            self.settle();
            self.x.clone_from(&self.pose);
            self.live = true;
        }
    }

    /// This frame's answer: pose plus offset, each segment as a rigid movement over the anchor.
    fn show(&mut self, anchor: Rigid, b: &Body, part: f32) {
        let n = self.def.points.len();
        if n < 2 || !self.live {
            return;
        }
        let back = [0.0, 0.0, sin(0.5 * b.heading), cos(0.5 * b.heading)];
        let undo = conj(anchor.q);
        let left = if self.ease < 1.0e-3 { 0.0 } else { 1.0 - smooth(self.age / self.ease) };
        for i in 1..n {
            self.shown[i] = blend(self.off0[i], self.off[i], part);
        }
        // Drawn curves are smooth even where a leg presses on a single point.
        let passes = match self.def.kind {
            Kind::Tail => 3,
            Kind::Hair => 1,
            _ => 0,
        };
        for _ in 0..passes {
            let mut above = self.shown[0];
            for i in 1..n - 1 {
                let here = self.shown[i];
                self.shown[i] = add(mul(here, 0.5), mul(add(above, self.shown[i + 1]), 0.25));
                above = here;
            }
        }
        // Where the simulated curve is, and (after a reset not the same) the drawn one.
        let (mut own, mut p, mut before) = (self.pose[0], self.pose[0], self.hold);
        let (mut prev, mut old) = (self.hold, ONE);
        let tail = self.def.kind == Kind::Tail && self.ease > EASE;
        for k in 0..n - 1 {
            let i = k + 1;
            let off = self.shown[i];
            let way = sub(self.pose[i], self.pose[k]);
            // Mostly the curve's own direction, partly back towards the curve: aiming straight at
            // the next point makes the segment spin when that point comes close.
            let run = add(way, sub(off, self.shown[k]));
            let miss = sub(add(self.pose[k], self.shown[k]), own);
            let dir = unit(add(run, mul(miss, CATCH)), way);
            // (Points on top of each other have no direction to follow.)
            let bend = if dot(way, way) > 1.0e-8 { arc_of(way, dir) } else { ONE };
            let style = if self.def.kind == Kind::Tail {
                // From the piece before, the shortest way (see `tail_pose`).
                normal4(times(arc_of(rotate(before, sub(self.def.points[i], self.def.points[k])), dir), before))
            } else {
                normal4(times(bend, self.rot[k]))
            };
            let hinge = before;
            before = style;
            // A tail's long way to another place: joint by joint, or its pieces, each going its own way, would be wrung against each other.
            let joint = tail && k > 0 && !self.swaps;
            if self.first {
                self.fade[k] = if joint { times(conj(old), self.drawn[k]) } else { times(conj(style), times(self.hold, self.drawn[k])) };
                old = self.drawn[k];
            }
            let mut q = if left <= 0.0 {
                style
            } else if joint {
                normal4(times(prev, between(times(conj(hinge), style), self.fade[k], left)))
            } else {
                normal4(times(style, part_of(self.fade[k], left)))
            };
            if tail && left > 0.0 && k > 0 && self.swaps {
                // Only its direction, turned from the piece before the shortest way, and not far.
                let along = sub(self.def.points[i], self.def.points[k]);
                let (from, mut to) = (rotate(prev, along), rotate(q, along));
                let was = unit(rotate(prev, sub(self.def.points[k], self.def.points[k - 1])), from);
                let axis = cross(was, unit(to, was));
                let (angle, most) = (atan2(length(axis), dot(was, unit(to, was))), 40.0f32.to_radians());
                if angle > most {
                    to = rotate(about(unit(axis, self.across), most), was);
                }
                q = normal4(times(arc_of(from, to), prev));
            }
            prev = q;
            self.drawn[k] = times(conj(self.hold), q);
            let turn = normal4(times(times(back, q), undo));
            let at = add(rotate(back, p), b.at);
            let rest = add(rotate(anchor.q, self.def.points[k]), anchor.t);
            self.out[k] = Rigid { q: turn, t: sub(at, rotate(turn, rest)) };
            // Exactly where this segment puts the next joint, so that the two meet there.
            p = add(p, rotate(q, mul(sub(self.def.points[i], self.def.points[k]), self.long)));
            own = add(own, mul(dir, self.len[k] * self.long));
        }
        self.first = false;
    }
}

/// Keeps two neighbouring chains from drifting apart or through each other.
fn tie(a: &mut Chain, b: &mut Chain, rest: &[f32], k: f32) {
    if k <= 0.0 {
        return;
    }
    // Cloth has folds to let out: held tighter, a long stride would come through it.
    let give = if a.def.kind == Kind::Cloth { 1.5 } else { 1.2 };
    for i in 1..rest.len().min(a.x.len()).min(b.x.len()) {
        let d = sub(b.x[i], a.x[i]);
        let l = length(d);
        let (lo, hi) = (0.75 * rest[i], give * rest[i]);
        let off = if l > hi { l - hi } else if l < lo { l - lo } else { continue };
        let n = unit(d, [0.0; 3]);
        // Limited, so that a tie can never throw a chain.
        let move_by = (0.5 * k * off).clamp(-1.5 * H, 1.5 * H);
        a.x[i] = add(a.x[i], mul(n, move_by));
        b.x[i] = sub(b.x[i], mul(n, move_by));
        let speed = dot(sub(b.v[i], a.v[i]), n);
        if speed * off > 0.0 {
            a.v[i] = add(a.v[i], mul(n, 0.5 * k * speed));
            b.v[i] = sub(b.v[i], mul(n, 0.5 * k * speed));
        }
    }
}

/// Keeps legs from coming through between two cloth columns, and between a column's points.
fn sheet(a: &mut Chain, b: &mut Chain, body: &Body, at: f32) {
    let (away, across) = (add(a.away, b.away), add(a.across, b.across));
    for i in 1..a.x.len().min(b.x.len()) {
        let along = add(sub(a.x[i], a.x[i - 1]), sub(b.x[i], b.x[i - 1]));
        let n = outside(along, away, across);
        let rad = 0.5 * (a.rad[i] + b.rad[i]);
        for ((c, c0), leg) in body.caps.iter().zip(&body.caps0).zip(&body.legs).filter(|l| *l.1 != Leg::No) {
            let (c, c0) = (thin(with_foot(c, *leg), 0.5 * (a.legs + b.legs)), with_foot(c0, *leg));
            let (ca, cb) = (blend(c0.a, c.a, at), blend(c0.b, c.b, at));
            // s: from one column to the other; t: from this pair of points towards the one above.
            for (s, t) in SPOTS {
                let p = blend(blend(a.x[i], b.x[i], s), blend(a.x[i - 1], b.x[i - 1], s), t);
                let solid = 0.5 * ((a.solid[i] + b.solid[i]) * (1.0 - t) + (a.solid[i - 1] + b.solid[i - 1]) * t);
                let depth = under(p, n, ca, cb, (c.r + rad) * solid, BAND);
                if depth <= -BAND {
                    continue;
                }
                // (The root stays where it is.)
                let t = if i > 1 { t } else { 0.0 };
                let all = ((1.0 - s) * (1.0 - s) + s * s) * ((1.0 - t) * (1.0 - t) + t * t);
                let push = (0.5 * soft_push(depth, BAND)).min(5.0 * OUT_SPEED * H) / all;
                for (e, across) in [(&mut *a, 1.0 - s), (&mut *b, s)] {
                    for (i, w) in [(i, across * (1.0 - t)), (i - 1, across * t)] {
                        if w > 0.0 {
                            e.x[i] = add(e.x[i], mul(n, push * w));
                            let vn = dot(e.v[i], n);
                            if vn < 0.0 {
                                e.v[i] = sub(e.v[i], mul(n, vn * w));
                            }
                        }
                    }
                }
            }
        }
    }
}

/// So much of a leg (0: none of it).
fn thin(c: Capsule, much: f32) -> Capsule {
    Capsule { r: c.r * much - 0.08 * (1.0 - much), ..c }
}

/// A lower leg as cloth meets it: longer by the foot, which points on from it when it swings back.
fn with_foot(c: &Capsule, leg: Leg) -> Capsule {
    let on = |from: V3, to: V3| add(to, mul(unit(sub(to, from), DOWN), FOOT));
    match leg {
        Leg::FootB => Capsule { b: on(c.a, c.b), ..*c },
        Leg::FootA => Capsule { a: on(c.b, c.a), ..*c },
        _ => *c,
    }
}

/// The outer side of a piece of cloth running along `d`: the side `away` of the body, swung out with
/// it about `across` (which is up when it lies on a lap, however far the body bends over it).
fn outside(d: V3, away: V3, across: V3) -> V3 {
    let (d, o) = (unit(d, [0.0, 0.0, -1.0]), unit(add(unit(away, away), [0.0, 0.0, 0.35]), away));
    let flat = unit(sub(o, mul(d, dot(o, d))), o);
    let n = cross(unit(across, [1.0, 0.0, 0.0]), d);
    // (Running sideways it has no such side.)
    unit(blend(flat, n, smooth((length(n) - 0.2) / 0.5)), o)
}

/// How far `p` must move along `n` to be over a leg; -1 when it is not near one.
fn under(p: V3, n: V3, a: V3, b: V3, r: f32, band: f32) -> f32 {
    let d = sub(p, nearest(a, b, p));
    let up = dot(d, n);
    let aside = sub(d, mul(n, up));
    let q = (r + band) * (r + band) - dot(aside, aside);
    if q <= 0.0 || r <= 0.0 {
        return -1.0;
    }
    let depth = sqrt(q) - band - up;
    // A leg far through is let go gently: chasing it would tear the cloth about.
    if depth > 0.0 { depth * (1.0 - smooth((depth - LET_GO) / LET_GO)) } else { depth }
}

// ----------------------------------------------------------------------------------------- maths

const ONE: Quat = [0.0, 0.0, 0.0, 1.0];
const DOWN: V3 = [0.0, 0.0, -1.0];
const PI: f32 = core::f32::consts::PI;
const TAU: f32 = core::f32::consts::TAU;

pub(crate) fn add(a: V3, b: V3) -> V3 { [a[0] + b[0], a[1] + b[1], a[2] + b[2]] }
pub(crate) fn sub(a: V3, b: V3) -> V3 { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
pub(crate) fn mul(a: V3, s: f32) -> V3 { [a[0] * s, a[1] * s, a[2] * s] }
pub(crate) fn dot(a: V3, b: V3) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
pub(crate) fn cross(a: V3, b: V3) -> V3 { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
pub(crate) fn length(a: V3) -> f32 { sqrt(dot(a, a)) }
pub(crate) fn blend(a: V3, b: V3, t: f32) -> V3 { add(a, mul(sub(b, a), t)) }
pub(crate) fn unit(a: V3, or: V3) -> V3 {
    let l = length(a);
    if l > 1.0e-7 { return mul(a, 1.0 / l); }
    let l = length(or);
    if l > 1.0e-7 { mul(or, 1.0 / l) } else { [0.0, 0.0, -1.0] }
}
/// Some direction at right angles to the unit vector `a`.
fn square(a: V3) -> V3 {
    unit(cross(a, if a[2].abs() < 0.8 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] }), [1.0, 0.0, 0.0])
}
fn dot4(a: Quat, b: Quat) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3] }
pub(crate) fn normal4(q: Quat) -> Quat {
    let l = sqrt(dot4(q, q));
    if l > 1.0e-7 { q.map(|x| x / l) } else { ONE }
}
pub(crate) fn conj(q: Quat) -> Quat { [-q[0], -q[1], -q[2], q[3]] }
pub(crate) fn times(a: Quat, b: Quat) -> Quat {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}
pub(crate) fn rotate(q: Quat, v: V3) -> V3 {
    let u = [q[0], q[1], q[2]];
    let t = mul(cross(u, v), 2.0);
    add(add(v, mul(t, q[3])), cross(u, t))
}
pub(crate) fn between(a: Quat, b: Quat, t: f32) -> Quat {
    let s = if dot4(a, b) < 0.0 { -1.0 } else { 1.0 };
    let m = |i: usize| a[i] + (s * b[i] - a[i]) * t;
    normal4([m(0), m(1), m(2), m(3)])
}
/// The rotation `q` with its angle times `t`: an even speed, also for large angles.
pub(crate) fn part_of(q: Quat, t: f32) -> Quat {
    let s = if q[3] < 0.0 { -1.0 } else { 1.0 };
    let v = [s * q[0], s * q[1], s * q[2]];
    let l = length(v);
    if l < 1.0e-6 { return ONE; }
    about(mul(v, 1.0 / l), 2.0 * t * atan2(l, s * q[3]))
}
pub(crate) fn about(axis: V3, angle: f32) -> Quat {
    let (s, c) = (sin(0.5 * angle), cos(0.5 * angle));
    [axis[0] * s, axis[1] * s, axis[2] * s, c]
}
/// Shortest rotation taking direction `a` to direction `b`.
pub(crate) fn arc_of(a: V3, b: V3) -> Quat {
    let (a, b) = (unit(a, [0.0, 0.0, -1.0]), unit(b, a));
    let c = cross(a, b);
    let w = 1.0 + dot(a, b);
    if w < 1.0e-5 { let s = square(a); return [s[0], s[1], s[2], 0.0]; }
    normal4([c[0], c[1], c[2], w])
}
fn turn_z(v: V3, a: f32) -> V3 {
    let (s, c) = (sin(a), cos(a));
    [c * v[0] - s * v[1], s * v[0] + c * v[1], v[2]]
}
pub(crate) fn nearest(a: V3, b: V3, p: V3) -> V3 {
    let ab = sub(b, a);
    blend(a, b, (dot(sub(p, a), ab) / dot(ab, ab).max(1.0e-9)).clamp(0.0, 1.0))
}
pub(crate) fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
/// 0 below -band, `d` above band, a parabola between.
fn soft_push(d: f32, band: f32) -> f32 {
    if d <= -band { 0.0 } else if d >= band { d } else { (d + band) * (d + band) / (4.0 * band) }
}
pub(crate) fn soft_max(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0);
    a.max(b) + h * h / (4.0 * k)
}
fn wrap(mut a: f32) -> f32 {
    if !(a.abs() < 100.0) { return 0.0; }
    while a > PI { a -= TAU; }
    while a < -PI { a += TAU; }
    a
}
/// Points on a smooth curve through `p`, a dozen to a piece.
pub(crate) fn curve(p: &[V3]) -> Vec<V3> {
    let n = p.len();
    let lean = |i: usize| {
        let (a, b) = (p[i.saturating_sub(1)], p[(i + 1).min(n - 1)]);
        mul(sub(b, a), if i == 0 || i == n - 1 { 1.0 } else { 0.5 })
    };
    let mut out = Vec::with_capacity(12 * n);
    for k in 0..n - 1 {
        for s in 0..12 {
            let u = s as f32 / 12.0;
            let (u2, u3) = (u * u, u * u * u);
            let ends = add(mul(p[k], 2.0 * u3 - 3.0 * u2 + 1.0), mul(p[k + 1], 3.0 * u2 - 2.0 * u3));
            out.push(add(ends, add(mul(lean(k), u3 - 2.0 * u2 + u), mul(lean(k + 1), u3 - u2))));
        }
    }
    out.push(p[n - 1]);
    out
}

/// A line in a tail's own lengths, each piece straight: in a nest that is too short it never comes to rest.
fn in_lengths(line: &[V3], root: V3, len: &[f32]) -> Vec<V3> {
    let mut out = Vec::with_capacity(len.len() + 1);
    out.push(root);
    let mut k = 0;
    for (j, &l) in len.iter().enumerate() {
        let from = out[j];
        while k + 1 < line.len() && length(sub(line[k], from)) < l {
            k += 1;
        }
        let last = sub(line[line.len() - 1], line[line.len() - 2]);
        let way = if length(sub(line[k], from)) < l { last } else { sub(line[k], from) };
        out.push(add(from, mul(unit(way, last), l)));
    }
    out
}

/// Critically damped approach of (value, rate) to `goal` with time constant `tau`, exact in `dt`.
pub(crate) fn glide(x: f32, v: f32, goal: f32, tau: f32, dt: f32) -> (f32, f32) {
    let y = 1.0 / tau;
    let e = exp(-y * dt);
    let j0 = x - goal;
    let j1 = v + j0 * y;
    (e * (j0 + j1 * dt) + goal, e * (v - j1 * y * dt))
}

#[cfg(target_arch = "x86_64")]
pub(crate) fn sqrt(x: f32) -> f32 {
    use core::arch::x86_64::{_mm_cvtss_f32, _mm_set_ss, _mm_sqrt_ss};
    // SAFETY: SSE is part of x86_64.
    unsafe { _mm_cvtss_f32(_mm_sqrt_ss(_mm_set_ss(x.max(0.0)))) }
}
#[cfg(not(target_arch = "x86_64"))]
pub(crate) fn sqrt(x: f32) -> f32 {
    if !(x > 0.0) { return 0.0; }
    let mut y = f32::from_bits((x.to_bits() >> 1) + 0x1FC0_0000);
    for _ in 0..4 { y = 0.5 * (y + x / y); }
    y
}
pub(crate) fn sin(x: f32) -> f32 {
    let mut r = x - TAU * ((x / TAU + if x < 0.0 { -0.5 } else { 0.5 }) as i32) as f32;
    if r > 0.5 * PI { r = PI - r; } else if r < -0.5 * PI { r = -PI - r; }
    let s = r * r;
    r * (1.0 + s * (-1.0 / 6.0 + s * (1.0 / 120.0 + s * (-1.0 / 5040.0 + s * (1.0 / 362_880.0)))))
}
pub(crate) fn cos(x: f32) -> f32 { sin(x + 0.5 * PI) }
pub(crate) fn exp(x: f32) -> f32 {
    let x = x.clamp(-80.0, 80.0);
    let k = (x * core::f32::consts::LOG2_E + if x < 0.0 { -0.5 } else { 0.5 }) as i32;
    let r = x - k as f32 * core::f32::consts::LN_2;
    let e = 1.0 + r * (1.0 + r * (0.5 + r * (1.0 / 6.0 + r * (1.0 / 24.0 + r * (1.0 / 120.0 + r / 720.0)))));
    e * f32::from_bits(((k + 127) as u32) << 23)
}
pub(crate) fn atan2(y: f32, x: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    let (lo, hi) = (ax.min(ay), ax.max(ay));
    if !(hi > 1.0e-20) { return 0.0; }
    // On 0..1, folded once more at tan(pi/8).
    let z = lo / hi;
    let (z, base) = if z > 0.414_213_56 { ((z - 1.0) / (z + 1.0), 0.25 * PI) } else { (z, 0.0) };
    let s = z * z;
    let mut a = base + z * (1.0 + s * (-0.333_329_5 + s * (0.199_777_1 + s * (-0.138_776_8 + s * 0.080_537_45))));
    if ay > ax { a = 0.5 * PI - a; }
    if x < 0.0 { a = PI - a; }
    if y < 0.0 { -a } else { a }
}
