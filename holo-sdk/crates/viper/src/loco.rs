//! Holo's own way of standing, walking and running, for drawing only.
//!
//! Each frame the layer gets the pose the game made (object space) and returns the pose to draw. The
//! game's skeleton is never written, so aiming, physics and the game's own foot placement don't see it.
//!
//! How it works:
//! * The feet are the game's, always: both legs are solved again from the hips she gets here to the
//!   feet the game has, each knee in the plane the game bends it in. Nothing can slide.
//! * The step phase is read off the game's own feet: where in a stride of the game's normal gait does
//!   one foot stand this far ahead of the other and this much above it. The estimate is led by the
//!   distance covered, so it runs smoothly.
//! * At that phase and speed her clips give the hips and the upper body. The game's normal gait at the
//!   same phase says what the game *would* do on level ground going straight; what the real pose differs
//!   from that (leaning into a turn or a start, looking somewhere) is put on top of hers, slowly.
//! * Standing, she plays passages of the real Holo's, hips over the foot the game has her weight on,
//!   with a gesture now and then. One passage leads into the next by letting the difference die away.
//! * With something in her hands (`arms` 0) the hands stay exactly where the game has them.
//! * Tipsy (`drunk`), she sways over her feet on top of all that ([`Tipsy`]).
//!
//! The clips come from `tools/holo_loco_anim.py`, which also describes the file.

use alloc::string::String;
use alloc::vec::Vec;

pub type V3 = [f32; 3];
/// xyzw
pub type Quat = [f32; 4];

/// A bone in object space: +X right, +Y forward, +Z up, metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub q: Quat,
    pub t: V3,
}

/// The skeleton bones the layer reads and writes, parents before children.
pub const BONES: &[&str] = &[
    "SKEL_Pelvis", "SKEL_Spine0", "SKEL_Spine1", "SKEL_Spine2", "SKEL_Spine3", "SKEL_Neck0", "SKEL_Head",
    "SKEL_L_Clavicle", "SKEL_L_UpperArm", "SKEL_L_Forearm", "SKEL_L_Hand",
    "SKEL_R_Clavicle", "SKEL_R_UpperArm", "SKEL_R_Forearm", "SKEL_R_Hand",
    "SKEL_L_Thigh", "SKEL_L_Calf", "SKEL_L_Foot", "SKEL_R_Thigh", "SKEL_R_Calf", "SKEL_R_Foot",
];
const COUNT: usize = 21;
/// The bones the clips turn: everything but the legs.
const UPPER: usize = 15;
const PARENT: [usize; COUNT] = [usize::MAX, 0, 1, 2, 3, 4, 5, 4, 7, 8, 9, 4, 11, 12, 13, 0, 15, 16, 0, 18, 19];
const CHEST: usize = 4;
const HEAD: usize = 6;
/// Clavicle, upper arm, forearm, hand.
const ARMS: [usize; 2] = [7, 11];
/// Thigh, calf, foot.
const LEGS: [usize; 2] = [15, 18];

/// Seconds: the layer comes in and goes out over these, however suddenly `weight` or `arms` change, and over so
/// much more for each radian her arms have to go. (Always 0.2 s, hands over her head came down at 11 m/s.)
const FADE_IN: f32 = 0.35;
const FADE_OUT: f32 = 0.20;
const FURTHER: f32 = 0.42;
const LONGEST: f32 = 1.2;
/// Her arms are given back within this, whatever the way: something is in her hand already.
const HANDS_BACK: f32 = 0.42;
/// m/s that a metre of missing the walk by, more than the run, counts for.
const RUN_GAIN: f32 = 12.0;
/// How long one passage takes to lead into the next (standing on, and breaking off to walk or turn), and how much
/// longer for each radian of the arms' way.
const LEAD: f32 = 0.85;
const LEAD_FAST: f32 = 0.45;
const LEAD_FURTHER: f32 = 0.45;

pub struct Input {
    /// Seconds since the last step.
    pub dt: f32,
    /// Along her own axes, m/s.
    pub velocity: V3,
    /// rad/s, left positive.
    pub turn: f32,
    /// 0: the game's pose, untouched (once it has faded out).
    pub weight: f32,
    /// More weight for the arms: 0 with a weapon or phone in hand, the hands then stay the game's.
    pub arms: f32,
    /// There is no time for a gentle way out: she is falling, fighting, aiming.
    pub hurry: bool,
    /// How tipsy she is, 0 to 1. It comes and goes over [`SOBER`] seconds, whatever this does.
    pub drunk: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Hers,
    Game,
    Calm,
    Gesture,
    GameStands,
    /// A gesture she only makes when asked to.
    Wish,
}

struct Clip {
    kind: Kind,
    strides: usize,
    run: bool,
    speed: f32,
    stride: f32,
    frames: Vec<Frame>,
}

/// One moment of a clip: the hips' place, how far the left foot is ahead of and above the right one,
/// and each bone's turn within its parent (the hips': in object space). Poses are mixed that way: seen
/// from outside, a hand can be more than half a turn from where it is in another pose, and the short way
/// round then jumps to the other side.
#[derive(Clone, Copy)]
struct Frame {
    hips: V3,
    feet: [f32; 2],
    turn: [Quat; UPPER],
}

/// Object space to turns within the parent, and back.
fn within(q: &[Quat; UPPER]) -> [Quat; UPPER] {
    core::array::from_fn(|i| if i == 0 { q[0] } else { normalize(mul(conj(q[PARENT[i]]), q[i])) })
}
fn outside(q: &[Quat; UPPER]) -> [Quat; UPPER] {
    let mut o = *q;
    for i in 1..UPPER {
        o[i] = normalize(mul(o[PARENT[i]], q[i]));
    }
    o
}

const REST: Frame = Frame { hips: [0.0; 3], feet: [0.0; 2], turn: [ONE; UPPER] };

/// What is left of the passage before, dying away.
#[derive(Clone, Copy)]
struct Rest {
    at: f32,
    over: f32,
    hips: [V3; 2],
    turn: [[V3; 2]; UPPER],
}

/// Two one-pole filters in a row: follows without a corner.
#[derive(Clone, Copy)]
struct Soft<const N: usize> {
    a: [f32; N],
    b: [f32; N],
}

impl<const N: usize> Soft<N> {
    const NEW: Self = Self { a: [0.0; N], b: [0.0; N] };
    fn step(&mut self, to: [f32; N], tau: f32, dt: f32) -> [f32; N] {
        let k = 1.0 - exp(-2.0 * dt / tau);
        for i in 0..N {
            self.a[i] += (to[i] - self.a[i]) * k;
            self.b[i] += (self.a[i] - self.b[i]) * k;
        }
        self.b
    }
    fn set(&mut self, to: [f32; N]) {
        self.a = to;
        self.b = to;
    }
}

/// Seconds from sober to as tipsy as can be, and back.
const SOBER: f32 = 2.0;
/// Swings a second: from side to side (3), to and fro (2), looking left and right (2), and the weaving of a
/// walk (2). No two fit into each other, so that together they don't come round again.
const SWINGS: [f32; 9] = [0.271, 0.173, 0.113, 0.211, 0.137, 0.093, 0.149, 0.229, 0.147];
/// Now and then she leans a little too far, notices, and catches herself: until when she leans, by when she is
/// back (and a bit over on the other side), and when it is all over, seconds.
const CATCH: [f32; 3] = [1.1, 1.5, 2.8];

/// How she sways when she is tipsy. All of it is a function of time alone, so it goes the same way at any frame
/// rate, and what is higher up can do what is below it does, only later.
struct Tipsy {
    level: f32,
    /// Where each of [`SWINGS`] is, in whole swings (0 to 1).
    at: [f32; SWINGS.len()],
    /// Since the last time she caught herself, until the next time after that, and which way she leaned (right, forward).
    since: f32,
    gap: f32,
    way: [f32; 2],
    /// (Not the one the gestures go by: those are to be the same with and without.)
    dice: u32,
}

/// What that does to her right now: the hips' place, the turns (in object space) of hips, chest, head and hanging arms, and
/// how far the shoulders drop.
struct Sway {
    hips: V3,
    turn: [V3; 3],
    arms: V3,
    slack: f32,
    /// How far hanging arms go out for balance, radians.
    out: f32,
}

impl Tipsy {
    const NEW: Self = Self { level: 0.0, at: [0.0, 0.37, 0.71, 0.13, 0.58, 0.29, 0.83, 0.0, 0.45], since: 4.0, gap: 8.0, way: [0.0; 2], dice: 0x51F1_5EED };

    fn step(&mut self, to: f32, dt: f32) {
        self.level = slew(self.level, unit_range(to), dt, SOBER, SOBER);
        if !(self.level > 0.0) {
            return;
        }
        for (at, f) in self.at.iter_mut().zip(SWINGS) {
            *at += f * dt;
            *at -= floor(*at);
        }
        self.since += dt;
        if self.since >= self.gap {
            self.since -= self.gap;
            self.dice ^= self.dice << 13;
            self.dice ^= self.dice >> 17;
            self.dice ^= self.dice << 5;
            self.gap = 6.0 + (self.dice >> 8) as f32 / (1 << 24) as f32 * 8.0;
            // The way she will be leaning anyway by then.
            let [x, y] = self.lean(self.since - CATCH[0]);
            let l = sqrt(x * x + y * y).max(1.0e-3);
            self.way = [x / l, y / l];
        }
    }

    /// One of the swings as it was `ago` seconds ago.
    fn swing(&self, k: usize, ago: f32) -> f32 {
        sin(2.0 * PI * (self.at[k] - SWINGS[k] * ago))
    }

    /// To the right and forward, each hardly ever more than 1.
    fn lean(&self, ago: f32) -> [f32; 2] {
        let s = |k| self.swing(k, ago);
        [0.58 * s(0) + 0.36 * s(1) + 0.22 * s(2), 0.62 * s(3) + 0.42 * s(4)]
    }

    /// Leaning too far and catching herself: up to 0.5, quickly back to -0.9 (which takes back most of how she sways
    /// just then), slowly to 0.
    fn catch(&self, ago: f32) -> f32 {
        let t = self.since - ago;
        let [top, back, end] = CATCH;
        0.5 * ramp(t, 0.0, top) - 1.4 * ramp(t, top, back) + 0.9 * ramp(t, back, end)
    }

    fn sway(&self, moving: f32, run: f32) -> Sway {
        // (Walking she has to look after her feet, running all the more.)
        let much = self.level * mix(mix(1.0, 0.5, moving), 0.07, run);
        let weave = self.level * moving * (1.0 - run);
        // Leaning by so many degrees to the side and forward, and by so many more while catching herself, looking aside, weaving.
        let part = |ago: f32, side: f32, ahead: f32, more: f32, aside: f32, weaving: f32| -> V3 {
            let ([x, y], c) = (self.lean(ago), self.catch(ago) * more);
            let look = 0.6 * self.swing(5, ago) + 0.4 * self.swing(6, ago);
            let w = 0.65 * self.swing(7, ago) + 0.35 * self.swing(8, ago);
            // (About +X: back, about +Y: to the right, about +Z: to the left.)
            scale([-(y * ahead + self.way[1] * c) * much, (x * side + self.way[0] * c) * much + w * weaving * weave, look * aside * much - w * 0.7 * weaving * weave], RAD)
        };
        let ([x, y], c) = (self.lean(0.0), self.catch(0.0) * 0.013);
        let w = 0.65 * self.swing(7, 0.0) + 0.35 * self.swing(8, 0.0);
        Sway {
            // (A little lower: the knees are soft.)
            hips: [(0.031 * x + self.way[0] * c) * much + 0.012 * w * weave, (0.018 * y + self.way[1] * c) * much, -0.007 * much],
            turn: [part(0.10, 2.0, 1.2, 1.0, 1.0, 1.0), part(0.40, 5.8, 3.4, 3.4, 2.6, 3.6), part(0.80, 5.8, 3.8, 4.4, 3.6, 2.4)],
            arms: part(0.70, 3.6, 2.4, 2.4, 2.2, 2.2),
            slack: much,
            out: 8.0 * RAD * much * ramp(self.since, CATCH[0] - 0.1, CATCH[1] + 0.1) * (1.0 - ramp(self.since, CATCH[1] + 0.2, CATCH[2] + 0.4)),
        }
    }
}

pub struct Loco {
    steps: usize,
    clips: Vec<Clip>,
    calm: Vec<usize>,
    gestures: Vec<usize>,
    /// Every gesture there is: its clip, its name, the face that goes with it.
    named: Vec<(usize, String, String)>,
    /// The one asked for, and for how long yet.
    wish: Option<(usize, f32)>,
    /// Whether the one that plays was asked for.
    asked: bool,
    bind: [Pose; COUNT],
    has: [bool; COUNT],
    /// Turns a thigh's or calf's own frame: the axis the knee bends about, in the thigh's frame.
    hinge: [V3; 2],
    started: bool,
    speed: Soft<2>,
    tempo: Soft<1>,
    moving: Soft<1>,
    running: Soft<1>,
    like_run: Soft<1>,
    /// How far off the game's normal pose the hips, the chest and the head are turned.
    off: [Soft<3>; 3],
    phase: f32,
    weight: f32,
    arms: f32,
    odd: Soft<1>,
    /// How much lower the hips are for the legs to reach, and the weight that was at.
    lower: f32,
    shown_w: f32,
    /// Strides/s: how much faster the steps go than the clips' stride says (stairs, a hill), and how fast
    /// the phase is catching up with the feet.
    extra: f32,
    slip: f32,
    slope: Soft<1>,
    stance: Soft<1>,
    // Standing.
    playing: usize,
    time: f32,
    clock: f32,
    still: f32,
    next: f32,
    rest: Option<Rest>,
    shown: Option<(Frame, Frame, f32)>,
    /// The walk's part in the last frame.
    walked: Option<Frame>,
    dice: u32,
    /// The calm passage and the gesture played last, as places in their lists.
    last: [usize; 2],
    tipsy: Tipsy,
}

impl Loco {
    /// `data`: the clip file; `bind`: the rest pose of each of [`BONES`] (facing -Y, as the game's
    /// skeletons do, or +Y). `None` if the file is not one, or a bone nothing works without is missing.
    pub fn new(data: &[u8], bind: &[Option<Pose>]) -> Option<Self> {
        let mut r = Reader(data);
        if r.take(4)? != b"HLOC" || r.u16()? != 1 || r.u16()? as usize != UPPER {
            return None;
        }
        let (count, steps) = (r.u16()? as usize, r.u16()? as usize);
        r.take(4 * UPPER)?;
        if steps < 8 || count > 256 {
            return None;
        }
        let mut clips = Vec::new();
        for _ in 0..count {
            let what = r.take(1)?[0];
            let kind = match what & 15 {
                0 => Kind::Hers,
                1 => Kind::Game,
                2 => Kind::Calm,
                3 => Kind::Gesture,
                4 => Kind::GameStands,
                5 => Kind::Wish,
                _ => return None,
            };
            let strides = r.take(1)?[0] as usize;
            let n = r.u16()? as usize;
            let (speed, stride, _) = (r.f32()?, r.f32()?, r.f32()?);
            let gait = matches!(kind, Kind::Hers | Kind::Game);
            if n < 2 || (gait && (n != strides * steps || !(speed > 0.0) || !(stride > 0.1))) {
                return None;
            }
            let mut frames = Vec::with_capacity(n);
            for _ in 0..n {
                let mut f = REST;
                for v in f.hips.iter_mut().chain(&mut f.feet) {
                    *v = r.i16()? as f32 / 16384.0;
                }
                for q in &mut f.turn {
                    for v in q.iter_mut() {
                        *v = r.i16()? as f32 / 32767.0;
                    }
                    *q = normalize(*q);
                }
                frames.push(f);
            }
            if matches!(kind, Kind::Calm | Kind::Gesture | Kind::Wish) {
                // Which leg she stands on is the game's; from her comes how she moves over it.
                for k in 0..2 {
                    let mean = frames.iter().map(|f: &Frame| f.hips[k]).sum::<f32>() / n as f32;
                    frames.iter_mut().for_each(|f| f.hips[k] = (f.hips[k] - mean) * 0.7);
                }
            }
            clips.push(Clip { kind, strides, run: what & 16 != 0, speed, stride, frames });
        }
        let of = |k: Kind| -> Vec<usize> { (0..clips.len()).filter(|&i| clips[i].kind == k).collect() };
        let (calm, gestures) = (of(Kind::Calm), of(Kind::Gesture));
        // What they are called and the face to each. (Older files end here.)
        let mut named = Vec::new();
        for (i, _) in clips.iter().enumerate().filter(|(_, c)| matches!(c.kind, Kind::Gesture | Kind::Wish)) {
            let mut text = || {
                let n = r.take(1)?[0] as usize;
                Some(String::from(core::str::from_utf8(r.take(n)?).ok()?))
            };
            let (Some(name), Some(face)) = (text(), text()) else { break };
            named.push((i, name, face));
        }
        let walks = |k: Kind, run: bool| clips.iter().any(|c| c.kind == k && c.run == run);
        if calm.is_empty() || of(Kind::GameStands).is_empty() || !walks(Kind::Hers, false) || !walks(Kind::Hers, true) || !walks(Kind::Game, false) || !walks(Kind::Game, true) {
            return None;
        }

        // The rest pose, facing +Y. Bones the skeleton lacks ride on their parent.
        let mut b = [Pose { q: ONE, t: [0.0; 3] }; COUNT];
        let mut has = [false; COUNT];
        for i in 0..COUNT {
            if let Some(p) = bind.get(i).copied().flatten() {
                if !p.q.iter().chain(&p.t).all(|v| v.is_finite()) {
                    return None;
                }
                b[i] = Pose { q: normalize(p.q), t: p.t };
                has[i] = true;
            } else if PARENT[i] < COUNT {
                b[i] = b[PARENT[i]];
            }
        }
        for l in LEGS {
            if !has[0] || !has[CHEST] || !has[l] || !has[l + 1] || !has[l + 2] {
                return None;
            }
        }
        if b[LEGS[0]].t[0] > b[LEGS[1]].t[0] {
            for p in &mut b {
                *p = Pose { q: mul(HALF, p.q), t: rotate(HALF, p.t) };
            }
        }
        // The knees bend about the axis across the leg.
        let hinge = core::array::from_fn(|i| {
            let l = LEGS[i];
            let down = sub(b[l + 2].t, b[l].t);
            let across = unit(cross(down, [0.0, 1.0, 0.0])).unwrap_or([1.0, 0.0, 0.0]);
            rotate(conj(b[l].q), across)
        });
        // The file has the turns from the rest pose, in object space.
        for f in clips.iter_mut().flat_map(|c| &mut c.frames) {
            let all: [Quat; UPPER] = core::array::from_fn(|i| mul(f.turn[i], b[i].q));
            f.turn = within(&all);
        }
        let playing = calm[0];
        Some(Self {
            steps, clips, calm, gestures, named, wish: None, asked: false, bind: b, has, hinge, started: false,
            speed: Soft::NEW, tempo: Soft::NEW, moving: Soft::NEW, running: Soft::NEW, like_run: Soft::NEW, off: [Soft::NEW; 3], phase: 0.0, weight: 0.0, arms: 1.0,
            odd: Soft::NEW, lower: 0.0, shown_w: 0.0, extra: 0.0, slip: 0.0, slope: Soft::NEW, stance: Soft::NEW, playing, time: 0.0, clock: 0.0, still: 0.0, next: 6.0, rest: None, shown: None, walked: None, dice: 0x2F6E_2B1D, last: [0; 2], tipsy: Tipsy::NEW,
        })
    }

    /// Forget everything about the motion so far (a teleport, another character, a cutscene's end).
    pub fn reset(&mut self) {
        self.started = false;
        self.weight = 0.0;
        (self.lower, self.shown_w, self.extra, self.slip) = (0.0, 0.0, 0.0, 0.0);
        self.stand(self.calm[0]);
        self.rest = None;
        self.still = 0.0;
        self.next = 6.0;
    }

    /// The gestures by name, and the face to each.
    pub fn gestures(&self) -> impl Iterator<Item = (&str, &str)> + '_ {
        self.named.iter().map(|n| (n.1.as_str(), n.2.as_str()))
    }

    /// Asks for a gesture (its place in [`Self::gestures`]). She makes it once she stands still with free hands,
    /// if that is within four seconds (the game may be at an idle of its own).
    pub fn play(&mut self, nth: usize) {
        self.wish = self.named.get(nth).map(|n| (n.0, 4.0));
    }

    /// The gesture she is making, and whether it was asked for.
    pub fn making(&self) -> Option<(usize, bool)> {
        let i = self.named.iter().position(|n| n.0 == self.playing)?;
        (self.weight > 0.5).then_some((i, self.asked))
    }

    /// How much of her is on screen right now, 0 to 1 (after the layer's own fading).
    pub fn shown_weight(&self) -> f32 {
        smooth(self.weight)
    }

    /// In: the game's pose; out: the pose to draw. The rest of the skeleton follows its nearest bone in
    /// [`BONES`] rigidly (new * old^-1). Leaves `pose` alone when the weight is 0 or something in it is
    /// missing or broken.
    pub fn step(&mut self, input: &Input, pose: &mut [Option<Pose>]) {
        if pose.len() < COUNT || !input.dt.is_finite() {
            return;
        }
        let mut g = [Pose { q: ONE, t: [0.0; 3] }; COUNT];
        for i in 0..COUNT {
            if !self.has[i] {
                let p = PARENT[i];
                let off = rotate(conj(self.bind[p].q), sub(self.bind[i].t, self.bind[p].t));
                g[i] = Pose { q: g[p].q, t: add(g[p].t, rotate(g[p].q, off)) };
                continue;
            }
            match pose[i] {
                Some(p) if p.q.iter().chain(&p.t).all(|v| v.is_finite() && v.abs() < 1.0e3) && dot4(p.q, p.q) > 0.25 => g[i] = Pose { q: normalize(p.q), t: p.t },
                _ => {
                    self.reset();
                    return;
                }
            }
        }
        // (A long frame is a hitch: go on from here, not through it.)
        let dt = input.dt.clamp(0.0, 0.1);
        self.tipsy.step(input.drunk, dt);
        let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
        let mut v = [finite(input.velocity[0]), finite(input.velocity[1])];
        let up = finite(input.velocity[2]);
        let fast = sqrt(v[0] * v[0] + v[1] * v[1]);
        // (After a hitch only the feet can tell the phase, and the speed over it says little.)
        let hitch = input.dt > 0.12;
        if fast > 14.0 || (hitch && self.started) {
            v = self.speed.b; // a teleport, not a step
        }
        let turning = finite(input.turn).clamp(-10.0, 10.0);

        // ---- what she is doing
        if !self.started {
            self.speed.set(v);
            self.slope.set([0.0]);
        }
        let v = self.speed.step(v, 0.10, dt);
        let along = sqrt(v[0] * v[0] + v[1] * v[1]);
        // On stairs or a hill the front foot is higher (or lower) by the ground's slope; the clips are level.
        let climb = if fast > 14.0 || hitch || along < 0.3 { self.slope.b[0] } else { (up / along).clamp(-1.0, 1.0) };
        let slope = self.slope.step([climb], 0.3, dt)[0];
        let feet = [LEGS[0] + 2, LEGS[1] + 2].map(|i| g[i].t);
        let ahead = feet[0][1] - feet[1][1];
        let apart = [ahead, feet[0][2] - feet[1][2] - slope * ahead];
        let going = ramp(along * sqrt(1.0 + slope * slope), 0.2, 0.9);
        // Walk or run: between 1.8 and 3 m/s the game does both, there the feet tell.
        let walk_or_run = {
            let miss = |run: f32| self.miss(&self.gait(Kind::Game, along, run), apart);
            miss(0.0) - miss(1.0)
        };
        if !self.started {
            self.moving.set([going]);
            self.like_run.set([0.0]);
        }
        let like = self.like_run.step([walk_or_run], 0.5, dt)[0];
        let runs = ramp(along + (like * RUN_GAIN).clamp(-0.6, 0.6), 2.2, 2.9);
        if !self.started {
            self.running.set([runs]);
        }
        let moving = self.moving.step([going], 0.16, dt)[0].clamp(0.0, 1.0);
        let run = self.running.step([runs], 0.32, dt)[0].clamp(0.0, 1.0);

        // ---- where in the stride
        let forward = v[1];
        let game = self.gait(Kind::Game, along, run);
        let stride = game.iter().map(|g| self.clips[g.0].stride * g.1).sum::<f32>().max(0.5);
        let led = if hitch { self.phase } else { self.phase + (forward / stride + self.extra) * dt };
        let seen = self.find_phase(&game, apart, led, if self.started && !hitch { 0.25 } else { 0.0 });
        self.phase = if self.started {
            // Caught up with smoothly: at once, the hands would jerk whenever the feet change their step.
            let miss = (seen - led).clamp(-0.15, 0.15);
            if hitch {
                led + (seen - led).clamp(-0.5, 0.5) * 0.7
            } else {
                self.slip += (miss * mix(5.0, 8.0, moving) - self.slip) * (1.0 - exp(-dt / 0.06));
                let learn = if moving > 0.5 && forward > 0.3 { miss * 4.0 } else { 0.0 };
                self.extra = ((self.extra + learn * dt) * exp(-dt / 1.5)).clamp(-0.6, 0.6);
                led + self.slip * dt
            }
        } else {
            seen
        };
        // (All clips' numbers of strides divide 12.)
        self.phase -= 12.0 * floor(self.phase / 12.0);

        // ---- what the game would do, and what she does instead
        let stance_to = self.game_stands(apart[0]);
        if !self.started {
            self.stance.set([stance_to]);
        }
        let stance = self.stance.step([stance_to], 0.5, dt)[0];
        let base = self.standing_frame(stance);
        let normal = self.stride_frame(&game, self.phase);
        // (Her clips differ more from one speed to the next than the game's: over to them more slowly.)
        if !self.started {
            self.tempo.set([along]);
        }
        let tempo = self.tempo.step([along], 0.4, dt)[0];
        let hers = self.gait(Kind::Hers, tempo, run);
        let walks = self.stride_frame(&hers, self.phase);
        let stands = self.standing(dt, moving, turning, apart[1], input.arms, along, &walks);
        let normal_now = outside(&blend(&base, &normal, moving).turn);
        // (What is left of the last passage dies away over the walk too: arms that were up come down as she goes.)
        let together = self.leading(stands, blend(&stands, &walks, moving), dt);
        let mut style = outside(&together.turn);
        let stands = Frame { hips: together.hips, ..stands };
        self.walked = Some(walks);
        // Hips: how far hers are from the game's, each seen the way its clips are.
        let mut hips = mix3(sub(stands.hips, [0.0, 0.0, base.hips[2]]), sub(walks.hips, normal.hips), moving);

        // ---- standing: weight on one leg
        let calm = 1.0 - moving;
        // (-1: over the left foot.)
        let side = (stance * 2.0 - 1.0) * calm;
        hips[0] += 0.012 * side;
        let breath = sin(self.clock * core::f32::consts::TAU * 0.24) * calm;
        // Turned about +X: chest back, about +Y: left side up, about +Z: to the left.
        let more: [V3; 3] = [
            [0.0, -4.2 * side, 2.0 * side],
            [0.45 * breath, 1.8 * side, 0.0],
            [-0.25 * breath, 3.0 * side, 0.0],
        ].map(|v: V3| scale(v, RAD));

        // ---- what the game does beyond its normal gait: leaning, looking
        let limit = [25.0, 35.0, 70.0];
        let taus = [0.18, 0.18, 0.14];
        let mut off = [[0.0f32; 3]; 3];
        let mut aside = 0.0;
        for (k, i) in [0, CHEST, HEAD].into_iter().enumerate() {
            let to = log(mul(g[i].q, conj(normal_now[i])));
            if k == 0 {
                aside = length(to);
            }
            let to = clamp_len(to, limit[k] * RAD);
            if !self.started {
                self.off[k].set(to);
            }
            off[k] = self.off[k].step(to, taus[k], dt);
        }
        let off: [V3; 3] = core::array::from_fn(|k| add(scale(off[k], 0.85), more[k]));
        for (i, q) in style.iter_mut().enumerate() {
            let e = match i {
                0 => off[0],
                1..=4 => mix3(off[0], off[1], i as f32 * 0.25),
                5 => mix3(off[1], off[2], 0.5),
                6 => off[2],
                _ => off[1],
            };
            *q = normalize(mul(turn(e), *q));
        }

        // ---- how much of it
        // A pose nothing like standing or walking (crouched, down, bent over): hands off, whoever calls.
        let up = rotate(mul(g[CHEST].q, conj(self.bind[CHEST].q)), [0.0, 0.0, 1.0])[2];
        let low = base.hips[2] - (g[0].t[2] - feet[0][2].min(feet[1][2]));
        // Nor one with the hips turned far from where a walk has them, as in backing off sideways.
        let odd = ramp(low, 0.15, 0.27).max(1.0 - ramp(up, 0.45, 0.68)).max(ramp(aside, 40.0 * RAD, 75.0 * RAD));
        // Going sideways or backwards is not what the gaits are for.
        let astray = moving * (1.0 - ramp(forward / along.max(0.3), 0.3, 0.9)) * 0.75;
        if !self.started {
            self.odd.set([odd.max(astray)]);
        }
        let odd = self.odd.step([odd.max(astray)], 0.16, dt)[0].clamp(0.0, 1.0);
        self.started = true;
        // How far her arms are from the game's, radians.
        let (from, to) = (within(&core::array::from_fn(|i| g[i].q)), within(&style));
        let far = [8, 9, 12, 13].iter().map(|&i| length(log(mul(to[i], conj(from[i]))))).fold(0.0, f32::max);
        let longer = if input.hurry { 0.0 } else { FURTHER * far };
        let (come, go) = ((FADE_IN + longer).min(LONGEST), (FADE_OUT + longer).min(LONGEST));
        self.weight = slew(self.weight, unit_range(input.weight), dt, come, go);
        // (One of them at a time: both together would throw the hands across twice as fast.)
        if unit_range(input.weight) >= self.weight || self.weight <= 0.0 {
            self.arms = slew(self.arms, unit_range(input.arms), dt, come, go.min(HANDS_BACK));
        }
        let all = smooth(self.weight) * if odd > 0.995 { 0.0 } else { 1.0 - odd };
        if !(all > 0.0) {
            (self.lower, self.shown_w) = (0.0, 0.0);
            if self.weight <= 0.0 && self.gesturing() {
                // Nobody saw the end of it: she comes back standing, not in the middle of it.
                self.stand(self.calm[0]);
                (self.rest, self.shown, self.asked) = (None, None, false);
            }
            return;
        }
        let arms = smooth(self.arms);
        // With her hands bound the body keeps closer to what the hands were posed for.
        let w = all * mix(0.45, 1.0, arms);

        // ---- build it
        let mut o = g;
        let q = outside(&core::array::from_fn(|i| nlerp(from[i], to[i], w)));
        for i in 0..UPPER {
            o[i].q = q[i];
        }
        let cap = [0.09, 0.09, 0.07];
        let hips: V3 = core::array::from_fn(|i| hips[i] / sqrt(1.0 + (hips[i] / cap[i]) * (hips[i] / cap[i])) * w);
        o[0].t = add(g[0].t, hips);
        if self.tipsy.level > 0.0 {
            let s = self.tipsy.sway(moving, run);
            self.stagger(&mut o, &s, all * mix(0.5, 1.0, arms));
        }
        // Down at once, for the feet must be reached, but up again only slowly: a leg that leaves the ground
        // would let go of the hips from one frame to the next.
        self.lower *= exp(-dt / 0.45) * if w < self.shown_w { w / self.shown_w } else { 1.0 };
        self.lower = self.lower.max(self.reach(&g, &o[0], w));
        self.shown_w = w;
        o[0].t[2] -= self.lower;
        for i in 1..LEGS[1] + 1 {
            if i < UPPER || i == LEGS[0] || i == LEGS[1] {
                self.attach(&g, &mut o, i, w);
            }
        }
        for a in ARMS {
            if self.has[a + 1] && self.has[a + 2] && self.has[a + 3] {
                self.clear_of_body(&mut o, a, w * arms);
                self.keep_hand(&g, &mut o, a, 1.0 - arms);
            }
        }
        for (side, l) in LEGS.into_iter().enumerate() {
            let inward = mix(mix(3.0, 2.0, moving), 4.0, run) * RAD * w * if side == 0 { 1.0 } else { -1.0 };
            self.leg(&g, &mut o, side, l, inward, w);
        }
        if !o.iter().all(|p| p.q.iter().chain(&p.t).all(|v| v.is_finite())) {
            self.reset();
            return;
        }
        for i in 0..COUNT {
            if self.has[i] && pose[i].is_some() {
                pose[i] = Some(o[i]);
            }
        }
    }

    // ------------------------------------------------------------------------------------- the gaits

    /// Which clips play at this speed, and how much of each.
    fn gait(&self, kind: Kind, speed: f32, run: f32) -> [(usize, f32); 4] {
        let mut out = [(0, 0.0); 4];
        for (k, (is, share)) in [(false, 1.0 - run), (true, run)].into_iter().enumerate() {
            // The neighbours in speed.
            let (mut lo, mut hi) = (None, None);
            for (i, c) in self.clips.iter().enumerate().filter(|(_, c)| c.kind == kind && c.run == is) {
                if c.speed <= speed && lo.is_none_or(|j: usize| self.clips[j].speed < c.speed) {
                    lo = Some(i);
                }
                if c.speed > speed && hi.is_none_or(|j: usize| self.clips[j].speed > c.speed) {
                    hi = Some(i);
                }
            }
            let (a, b) = (lo.or(hi).unwrap_or(0), hi.or(lo).unwrap_or(0));
            let t = if a == b { 0.0 } else { (speed - self.clips[a].speed) / (self.clips[b].speed - self.clips[a].speed) };
            out[k * 2] = (a, share * (1.0 - t));
            out[k * 2 + 1] = (b, share * t);
        }
        out
    }

    /// The clips at a phase (in strides).
    fn stride_frame(&self, gait: &[(usize, f32); 4], phase: f32) -> Frame {
        let mut out = REST;
        let mut sum = 0.0;
        for &(i, w) in gait.iter().filter(|g| g.1 > 0.0) {
            let c = &self.clips[i];
            let n = c.frames.len();
            let at = phase - c.strides as f32 * floor(phase / c.strides as f32);
            let at = (at * self.steps as f32).max(0.0);
            let k = (at as usize).min(n - 1);
            let f = blend(&c.frames[k], &c.frames[(k + 1) % n], at - k as f32);
            sum += w;
            out = if sum == w { f } else { blend(&out, &f, w / sum) };
        }
        out
    }

    /// How far the feet are from anything they do in this gait, metres.
    fn miss(&self, game: &[(usize, f32); 4], apart: [f32; 2]) -> f32 {
        let mut best = f32::MAX;
        for k in 0..self.steps {
            let y = self.feet(game, k);
            let (a, b) = (y[0] - apart[0], y[1] - apart[1]);
            best = best.min(a * a + b * b);
        }
        sqrt(best)
    }

    /// How far the left foot is ahead of and above the right one at a step of the stride.
    fn feet(&self, game: &[(usize, f32); 4], k: usize) -> [f32; 2] {
        let mut y = [0.0f32; 2];
        for &(i, w) in game.iter().filter(|g| g.1 > 0.0) {
            let f = &self.clips[i].frames[k % self.clips[i].frames.len()];
            y[0] += f.feet[0] * w;
            y[1] += f.feet[1] * w;
        }
        y
    }

    /// The phase nearest to `near` at which the game's feet would be `apart` like this. `lead`: how much
    /// `near` counts.
    fn find_phase(&self, game: &[(usize, f32); 4], apart: [f32; 2], near: f32, lead: f32) -> f32 {
        let n = self.steps;
        let feet = |k: usize| self.feet(game, k);
        let mut most = [0.05f32, 0.03];
        for k in 0..n {
            let y = feet(k);
            most = [most[0].max(y[0].abs()), most[1].max(y[1].abs())];
        }
        let cost = |k: usize| {
            let y = feet(k);
            let (a, b) = ((y[0] - apart[0]) / most[0], (y[1] - apart[1]) / most[1]);
            let d = k as f32 / n as f32 - near;
            let d = d - floor(d + 0.5);
            a * a + 0.5 * b * b + lead * 16.0 * d * d
        };
        let mut best = (0, f32::MAX);
        for k in 0..n {
            let c = cost(k);
            if c < best.1 {
                best = (k, c);
            }
        }
        let (a, c) = (cost((best.0 + n - 1) % n), cost((best.0 + 1) % n));
        let bend = a - 2.0 * best.1 + c;
        let fine = if bend > 1.0e-6 { (0.5 * (a - c) / bend).clamp(-0.5, 0.5) } else { 0.0 };
        let p = (best.0 as f32 + fine) / n as f32 - near;
        near + p - floor(p + 0.5)
    }

    /// Which way the game has her stand: 0 weight on the left foot, right foot back; 1 the other way.
    fn game_stands(&self, ahead: f32) -> f32 {
        let (mut lo, mut hi) = (None, None);
        for c in self.clips.iter().filter(|c| c.kind == Kind::GameStands) {
            if c.frames[0].hips[0] < 0.0 { lo = Some(c.frames[0].feet[0]) } else { hi = Some(c.frames[0].feet[0]) }
        }
        match (lo, hi) {
            (Some(a), Some(b)) if (a - b).abs() > 0.02 => ramp((ahead - a) / (b - a), 0.2, 0.8),
            (None, Some(_)) => 1.0,
            _ => 0.0,
        }
    }

    fn standing_frame(&self, stance: f32) -> Frame {
        let mut out: Option<Frame> = None;
        for c in self.clips.iter().filter(|c| c.kind == Kind::GameStands) {
            out = Some(match out {
                None => c.frames[0],
                Some(o) if o.hips[0] < c.frames[0].hips[0] => blend(&o, &c.frames[0], stance),
                Some(o) => blend(&c.frames[0], &o, stance),
            });
        }
        out.unwrap_or(REST)
    }

    // ------------------------------------------------------------------------------------ standing

    fn stand(&mut self, clip: usize) {
        self.playing = clip;
        self.time = 0.0;
    }

    fn roll(&mut self) -> u32 {
        self.dice ^= self.dice << 13;
        self.dice ^= self.dice >> 17;
        self.dice ^= self.dice << 5;
        self.dice >> 8
    }

    fn gesturing(&self) -> bool {
        matches!(self.clips[self.playing].kind, Kind::Gesture | Kind::Wish)
    }

    /// Goes over to another passage; what they differ by dies away over `over` seconds and more for a longer way.
    /// `walks`: the walk's pose now and how much of it shows.
    fn go_to(&mut self, clip: usize, over: f32, step: f32, walks: (&Frame, f32)) {
        self.stand(clip);
        // (Already this frame's step into it, as what is left of the last one will be.)
        self.time = step;
        let Some((now, was, dt)) = self.shown else { return };
        let to = Frame { hips: self.clips[clip].frames[0].hips, ..blend(&self.clips[clip].frames[0], walks.0, walks.1) };
        let to2 = Frame { hips: self.clips[clip].frames[1].hips, ..blend(&self.clips[clip].frames[1], walks.0, walks.1) };
        let went = self.walked.unwrap_or(*walks.0);
        let rate = |a: V3, b: V3| if dt > 1.0e-4 { clamp_len(scale(sub(a, b), 1.0 / dt), 1.5) } else { [0.0; 3] };
        let mut r = Rest { at: 0.0, over, hips: [[0.0; 3]; 2], turn: [[[0.0; 3]; 2]; UPPER] };
        r.hips = [sub(now.hips, to.hips), sub(rate(now.hips, was.hips), scale(sub(to2.hips, to.hips), 30.0))];
        for i in 0..UPPER {
            let d = log(mul(now.turn[i], conj(to.turn[i])));
            // (The walk goes on meanwhile: its own movement is not what is left over.)
            let walk = scale(rate(log(mul(walks.0.turn[i], conj(went.turn[i]))), [0.0; 3]), walks.1);
            let v = sub(sub(rate(log(mul(now.turn[i], conj(was.turn[i]))), [0.0; 3]), walk), scale(log(mul(to2.turn[i], conj(to.turn[i]))), 30.0));
            r.turn[i] = [d, v];
        }
        // A big change (arms folded, hands over her head) takes longer.
        let far = [8, 9, 12, 13].iter().map(|&i| length(r.turn[i][0])).fold(0.0, f32::max);
        r.over = over + LEAD_FURTHER * far.min(2.6);
        for t in r.turn.iter_mut() {
            t[1] = clamp_len(t[1], 2.0);
        }
        self.rest = Some(r);
    }

    #[allow(clippy::too_many_arguments)]
    fn standing(&mut self, dt: f32, moving: f32, turning: f32, lift: f32, arms: f32, along: f32, walks: &Frame) -> Frame {
        let walks = (walks, moving);
        self.clock += dt;
        if self.clock > 100.0 {
            self.clock -= 100.0;
        }
        self.time += dt;
        let quiet = along < 0.12 && moving < 0.05 && turning.abs() < 0.25 && lift.abs() < 0.05;
        self.still = if quiet { self.still + dt } else { 0.0 };
        let gesture = self.gesturing();
        if let Some((clip, left)) = self.wish {
            // From one gesture to another by way of standing: straight across, her hands would go through her.
            let free = !gesture && self.rest.is_none_or(|r| r.at > 0.7 * r.over);
            if quiet && arms > 0.9 && self.weight > 0.6 && !free {
                if gesture {
                    let calm = self.calm[0];
                    self.go_to(calm, LEAD_FAST, dt, walks);
                    self.asked = false;
                }
                return self.passage();
            }
            if quiet && arms > 0.9 && self.weight > 0.6 {
                self.wish = None;
                self.next = self.still + 20.0;
                self.go_to(clip, LEAD, dt, walks);
                self.asked = true;
                return self.passage();
            }
            self.wish = (left > dt).then_some((clip, left - dt));
        }
        if gesture && (!quiet || !(arms > 0.9)) {
            let calm = self.calm[0];
            self.go_to(calm, LEAD_FAST, dt, walks);
            self.asked = false;
            self.next = 5.0;
        } else if moving > 0.97 && self.playing == self.calm[0] {
            // Nobody sees it: wait at the start.
            self.time = 0.0;
            self.next = 5.0;
        }
        let end = (self.clips[self.playing].frames.len() - 1) as f32 / 30.0;
        // Leave before the end, so that the last frames still move while the next one takes over.
        if self.time >= end - 0.1 {
            let roll = self.roll() as usize;
            let due = self.still > self.next && arms > 0.9 && !self.gestures.is_empty();
            // (Never the same one twice in a row.)
            let k = (due && !gesture) as usize;
            let from = if k == 1 { &self.gestures } else { &self.calm };
            self.last[k] = (self.last[k] + 1 + roll % (from.len() - 1).max(1)) % from.len();
            let to = from[self.last[k]];
            if due && !gesture {
                self.next = self.still + end + 14.0 + (self.roll() % 1000) as f32 * 0.012;
            }
            self.go_to(to, LEAD, dt, walks);
            self.asked = false;
        }
        self.passage()
    }

    /// This moment of the passage that plays.
    fn passage(&self) -> Frame {
        let c = &self.clips[self.playing];
        let at = (self.time * 30.0).clamp(0.0, (c.frames.len() - 1) as f32 - 0.001);
        let k = at as usize;
        blend(&c.frames[k], &c.frames[k + 1], at - k as f32)
    }

    /// The pose of standing and walking together, and on it what is left of the passage before. (The hips are the
    /// standing ones: their place is mixed elsewhere.)
    fn leading(&mut self, stands: Frame, together: Frame, dt: f32) -> Frame {
        let mut f = Frame { hips: stands.hips, ..together };
        if let Some(r) = &mut self.rest {
            r.at += dt;
            if r.at >= r.over {
                self.rest = None;
            } else {
                let u = r.at / r.over;
                let stay = 1.0 - u * u * (3.0 - 2.0 * u);
                let slide = u * (1.0 - u) * (1.0 - u) * r.over;
                let left = |x: &[V3; 2]| add(scale(x[0], stay), scale(x[1], slide));
                f.hips = add(f.hips, left(&r.hips));
                for i in 0..UPPER {
                    f.turn[i] = normalize(mul(turn(left(&r.turn[i])), f.turn[i]));
                }
            }
        }
        let was = self.shown.map_or(f, |s| s.0);
        self.shown = Some((f, was, dt));
        f
    }

    // ---------------------------------------------------------------------------------- the skeleton

    /// Tipsy: turns the upper body and shifts the hips, `w` (0 to 1) of it. Legs and hands are solved after this.
    fn stagger(&self, o: &mut [Pose; COUNT], s: &Sway, w: f32) {
        o[0].t = add(o[0].t, scale(s.hips, w));
        // An arm that hangs swings behind; one that does something (a hand at her mouth, on her hip) stays with her.
        let hangs = ARMS.map(|c| {
            let rest = sub(self.bind[c + 3].t, self.bind[c + 2].t);
            let fore = unit(rotate(mul(o[c + 2].q, conj(self.bind[c + 2].q)), rest)).unwrap_or([0.0; 3]);
            ramp(-fore[2], 0.35, 0.85)
        });
        let [hips, chest, head] = s.turn;
        for (i, p) in o.iter_mut().enumerate().take(UPPER) {
            let (k, side) = if i < ARMS[1] { (0, -1.0) } else { (1, 1.0) };
            let e = match i {
                0..=4 => mix3(hips, chest, i as f32 * 0.25),
                5 => mix3(chest, head, 0.5),
                6 => head,
                // The shoulders drop, and a little forward.
                _ if i == ARMS[k] => add(chest, scale([0.0, 3.5 * side, 1.5 * side], s.slack * RAD)),
                _ => add(mix3(chest, s.arms, hangs[k]), [0.0, -side * s.out * hangs[k], 0.0]),
            };
            p.q = normalize(mul(turn(scale(e, w)), p.q));
        }
    }

    /// Puts bone `i` where its parent carries it.
    fn attach(&self, g: &[Pose; COUNT], o: &mut [Pose; COUNT], i: usize, w: f32) {
        let p = PARENT[i];
        let live = rotate(conj(g[p].q), sub(g[i].t, g[p].t));
        let rest = rotate(conj(self.bind[p].q), sub(self.bind[i].t, self.bind[p].t));
        o[i].t = add(o[p].t, rotate(o[p].q, mix3(live, rest, w)));
    }

    /// How much lower the hips must be for both legs to reach the game's feet.
    fn reach(&self, g: &[Pose; COUNT], hips: &Pose, w: f32) -> f32 {
        let need = LEGS.map(|l| {
            let long = length(sub(g[l + 1].t, g[l].t)) + length(sub(g[l + 2].t, g[l + 1].t));
            let most = (long * 0.996).max(length(sub(g[l + 2].t, g[l].t)));
            let at = add(hips.t, rotate(hips.q, rotate(conj(g[0].q), sub(g[l].t, g[0].t))));
            let d = sub(at, g[l + 2].t);
            d[2] - sqrt((most * most - d[0] * d[0] - d[1] * d[1]).max(0.0))
        });
        let k = 0.012 * w;
        let (a, b) = (need[0], need[1]);
        let most = 0.5 * (a + b + sqrt((a - b) * (a - b) + k * k));
        (0.5 * (most + sqrt(most * most + k * k))).clamp(0.0, 0.2)
    }

    /// Two-bone leg from the new hip joint to the game's foot, in the plane the game bends it in.
    fn leg(&self, g: &[Pose; COUNT], o: &mut [Pose; COUNT], side: usize, l: usize, inward: f32, w: f32) {
        let (hip, foot) = (o[l].t, g[l + 2]);
        let (a, b) = (length(sub(g[l + 1].t, g[l].t)), length(sub(g[l + 2].t, g[l + 1].t)));
        o[l + 2] = foot;
        let d = sub(foot.t, hip);
        let r = length(d).max(1.0e-4);
        let dir = scale(d, 1.0 / r);
        let across = self.knee_axis(g, side, l, w);
        let axis = rotate(turn(scale(dir, inward)), across);
        let Some(axis) = unit(sub(axis, scale(dir, dot(axis, dir)))) else { return };
        // (The knee goes forward: `axis` is across the leg, to her right.)
        let ahead = cross(axis, dir);
        let ahead = if self.knee_sign(side) < 0.0 { scale(ahead, -1.0) } else { ahead };
        let reach = r.clamp((a - b).abs() + 1.0e-3, a + b);
        let along = (a * a + reach * reach - b * b) / (2.0 * reach);
        let out = sqrt((a * a - along * along).max(0.0));
        let knee = add(hip, add(scale(dir, along), scale(ahead, out)));
        for (i, from, to, was) in [(l, hip, knee, sub(g[l + 1].t, g[l].t)), (l + 1, knee, foot.t, sub(g[l + 2].t, g[l + 1].t))] {
            o[i].t = from;
            // The bone keeps its place about its own length: carried from the old frame to the new one.
            let old = frame(was, across);
            let new = frame(sub(to, from), axis);
            if let (Some(old), Some(new)) = (old, new) {
                o[i].q = normalize(mul(mul(new, conj(old)), g[i].q));
            }
        }
    }

    /// The axis the knee bends about: the thigh's own, which is steady even with a straight leg; with
    /// little weight the one the game's knee really is off the straight line by, or the leg would start
    /// with a small jump when the layer comes in.
    fn knee_axis(&self, g: &[Pose; COUNT], side: usize, l: usize, w: f32) -> V3 {
        let own = rotate(g[l].q, self.hinge[side]);
        let (a, b) = (sub(g[l + 1].t, g[l].t), sub(g[l + 2].t, g[l + 1].t));
        // (Its length is the sine of the bend.)
        let bend = scale(cross(a, b), 1.0 / (length(a) * length(b)).max(1.0e-6));
        let bend = if dot(bend, own) < 0.0 { scale(bend, -1.0) } else { bend };
        let sure = (length(bend) / 0.02).min(1.0);
        match unit(bend) {
            Some(n) => unit(mix3(own, n, sure * (1.0 - w))).unwrap_or(own),
            None => own,
        }
    }

    fn knee_sign(&self, side: usize) -> f32 {
        let l = LEGS[side];
        let down = sub(self.bind[l + 2].t, self.bind[l].t);
        cross(rotate(self.bind[l].q, self.hinge[side]), down)[1]
    }

    /// Brings the arm `by` (0 to 1) over to the game's; at 1 the hand is exactly where the game has it.
    /// The joints are mixed, so that a hand swings across rather than going straight through her, and
    /// what the hand then misses, because her chest is not where the game's is, is made up by the elbow.
    fn keep_hand(&self, g: &[Pose; COUNT], o: &mut [Pose; COUNT], c: usize, by: f32) {
        if by <= 0.0 {
            return;
        }
        let (u, f, h) = (c + 1, c + 2, c + 3);
        let arm = |by: f32| {
            let mut a = [o[c], o[u], o[f], o[h]];
            for k in 1..4 {
                let i = c + k;
                let q = nlerp(mul(conj(o[i - 1].q), o[i].q), mul(conj(g[i - 1].q), g[i].q), by);
                let t = mix3(rotate(conj(o[i - 1].q), sub(o[i].t, o[i - 1].t)), rotate(conj(g[i - 1].q), sub(g[i].t, g[i - 1].t)), by);
                a[k] = Pose { q: normalize(mul(a[k - 1].q, q)), t: add(a[k - 1].t, rotate(a[k - 1].q, t)) };
            }
            a
        };
        let (now, all) = (arm(by), arm(1.0));
        let to = if by >= 1.0 { g[h].t } else { add(now[3].t, scale(sub(g[h].t, all[3].t), by)) };
        let (a, b) = (length(sub(now[2].t, now[1].t)), length(sub(now[3].t, now[2].t)));
        let shoulder = now[1].t;
        let d = sub(to, shoulder);
        let dir = unit(d).unwrap_or([0.0, 0.0, -1.0]);
        // Too far for the arm: the shoulder reaches along.
        let far = (length(d) - (a + b) * 0.9995).clamp(0.0, 0.05);
        let pole = sub(now[2].t, shoulder);
        let shoulder = add(shoulder, scale(dir, far));
        let r = (length(d) - far).max(1.0e-4);
        o[c].q = normalize(mul(between(sub(now[1].t, o[c].t), sub(shoulder, o[c].t)), o[c].q));
        let Some(pole) = unit(sub(pole, scale(dir, dot(pole, dir)))).or_else(|| unit(cross(dir, [1.0, 0.0, 0.0]))) else { return };
        let reach = r.clamp((a - b).abs() + 1.0e-3, (a + b) * 0.9999);
        let along = (a * a + reach * reach - b * b) / (2.0 * reach);
        let out = sqrt((a * a - along * along).max(0.0));
        let elbow = add(shoulder, add(scale(dir, along), scale(pole, out)));
        let upper = between(sub(now[2].t, now[1].t), sub(elbow, shoulder));
        let fore = between(sub(now[3].t, now[2].t), sub(to, elbow));
        o[u] = Pose { q: normalize(mul(upper, now[1].q)), t: shoulder };
        o[f] = Pose { q: normalize(mul(fore, now[2].q)), t: elbow };
        // The hand keeps its turn in space; at 1 that must be the game's own.
        let left = log(mul(g[h].q, conj(all[3].q)));
        o[h] = Pose { q: if by >= 1.0 { g[h].q } else { normalize(mul(turn(scale(left, by)), now[3].q)) }, t: to };
    }

    /// Swings the arm out sideways where forearm or hand would be in the hips or thighs.
    fn clear_of_body(&self, o: &mut [Pose; COUNT], c: usize, w: f32) {
        if w <= 0.0 {
            return;
        }
        let (u, f, h) = (c + 1, c + 2, c + 3);
        let hand = add(o[h].t, scale(sub(o[h].t, o[f].t), 0.30));
        let l = if c == ARMS[0] { LEGS[0] } else { LEGS[1] };
        let hip = o[l].t;
        let out = if c == ARMS[0] { -1.0 } else { 1.0 };
        // How far out sideways the point must be at its height and depth: the hips' outline.
        let mut need: f32 = 0.0;
        for p in [o[h].t, hand] {
            let d = sub(p, hip);
            let up = ramp(d[2], -0.35, -0.05) * (1.0 - ramp(d[2], 0.10, 0.25));
            let deep = 1.0 - ramp(d[1].abs(), 0.04, 0.17);
            // (A hand in front of her and across her middle, arms folded, is far on the wrong side of this hip. That counts
            // little by little as it comes down to the hips, and not at all well beyond her middle, or the arm would be
            // thrown out from one frame to the next.)
            let aside = d[0] * out;
            let across = ramp(d[1], 0.0, 0.05) * ramp(-aside, 0.09, 0.12);
            let depth = (CLEAR * deep * up - aside * mix(1.0, ramp(deep * up, 0.0, 0.3), across)) * mix(1.0, ramp(aside, -0.19, -0.09), across);
            need = need.max(soft_plus(depth * if deep * up > 0.0 { 1.0 } else { 0.0 } - (1.0 - deep * up) * 0.05, 0.02));
        }
        let arm = length(sub(hand, o[u].t)).max(0.2);
        let angle = (need / arm).clamp(0.0, 0.35) * w;
        if angle < 1.0e-5 {
            return;
        }
        // About +Y: the left arm (at -X) goes out with a positive turn.
        let q = turn([0.0, -out * angle, 0.0]);
        let root = o[u].t;
        for i in [u, f, h] {
            o[i] = Pose { q: normalize(mul(q, o[i].q)), t: add(root, rotate(q, sub(o[i].t, root))) };
        }
    }
}

/// How far out from the hip joint a hand must stay, metres.
const CLEAR: f32 = 0.145;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn i16(&mut self) -> Option<i16> {
        self.u16().map(|v| v as i16)
    }
    fn f32(&mut self) -> Option<f32> {
        self.take(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

fn blend(a: &Frame, b: &Frame, t: f32) -> Frame {
    Frame { hips: mix3(a.hips, b.hips, t), feet: [mix(a.feet[0], b.feet[0], t), mix(a.feet[1], b.feet[1], t)], turn: core::array::from_fn(|i| nlerp(a.turn[i], b.turn[i], t)) }
}

// ------------------------------------------------------------------------------------------- numbers

const ONE: Quat = [0.0, 0.0, 0.0, 1.0];
/// Half a turn about +Z.
const HALF: Quat = [0.0, 0.0, 1.0, 0.0];
const PI: f32 = core::f32::consts::PI;
const RAD: f32 = PI / 180.0;

fn mix(a: f32, b: f32, t: f32) -> f32 { a + (b - a) * t }
fn mix3(a: V3, b: V3, t: f32) -> V3 { core::array::from_fn(|i| a[i] + (b[i] - a[i]) * t) }
fn smooth(t: f32) -> f32 { let t = t.clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) }
/// 0 below `a`, 1 above `b`, smooth between.
fn ramp(x: f32, a: f32, b: f32) -> f32 { smooth((x - a) / (b - a)) }
fn unit_range(x: f32) -> f32 { if x.is_finite() { x.clamp(0.0, 1.0) } else { 0.0 } }
fn slew(x: f32, to: f32, dt: f32, come: f32, go: f32) -> f32 {
    if to > x { (x + dt / come).min(to) } else { (x - dt / go).max(to) }
}
fn soft_plus(x: f32, k: f32) -> f32 { 0.5 * (x + sqrt(x * x + k * k)) }
fn add(a: V3, b: V3) -> V3 { [a[0] + b[0], a[1] + b[1], a[2] + b[2]] }
fn sub(a: V3, b: V3) -> V3 { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
fn scale(a: V3, s: f32) -> V3 { [a[0] * s, a[1] * s, a[2] * s] }
fn dot(a: V3, b: V3) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn cross(a: V3, b: V3) -> V3 { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn length(a: V3) -> f32 { sqrt(dot(a, a)) }
fn unit(a: V3) -> Option<V3> { let l = length(a); (l > 1.0e-5).then(|| scale(a, 1.0 / l)) }
fn clamp_len(a: V3, m: f32) -> V3 { let l = length(a); if l > m { scale(a, m / l) } else { a } }
fn dot4(a: Quat, b: Quat) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3] }
fn conj(q: Quat) -> Quat { [-q[0], -q[1], -q[2], q[3]] }
fn normalize(q: Quat) -> Quat {
    let l = sqrt(dot4(q, q));
    if l > 1.0e-6 { q.map(|v| v / l) } else { ONE }
}
fn mul(a: Quat, b: Quat) -> Quat {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}
fn rotate(q: Quat, v: V3) -> V3 {
    let u = [q[0], q[1], q[2]];
    let t = scale(cross(u, v), 2.0);
    add(add(v, scale(t, q[3])), cross(u, t))
}
fn nlerp(a: Quat, b: Quat, t: f32) -> Quat {
    let s = if dot4(a, b) < 0.0 { -1.0 } else { 1.0 };
    normalize(core::array::from_fn(|i| a[i] + (s * b[i] - a[i]) * t))
}
/// The turn as axis times angle.
fn log(q: Quat) -> V3 {
    let q = if q[3] < 0.0 { q.map(|v| -v) } else { q };
    let v = [q[0], q[1], q[2]];
    let l = length(v);
    if l < 1.0e-6 { scale(v, 2.0) } else { scale(v, 2.0 * atan2(l, q[3]) / l) }
}
/// Axis times angle as a turn.
fn turn(v: V3) -> Quat {
    let a = length(v);
    if a < 1.0e-6 {
        return normalize([v[0] * 0.5, v[1] * 0.5, v[2] * 0.5, 1.0]);
    }
    let s = sin(a * 0.5) / a;
    [v[0] * s, v[1] * s, v[2] * s, sin(a * 0.5 + 0.5 * PI)]
}
/// The shortest turn from one direction to another.
fn between(a: V3, b: V3) -> Quat {
    let (Some(a), Some(b)) = (unit(a), unit(b)) else { return ONE };
    let c = cross(a, b);
    let w = 1.0 + dot(a, b);
    if w < 1.0e-4 { ONE } else { normalize([c[0], c[1], c[2], w]) }
}
/// A frame with its x along `x` and its z near `z`, as a turn.
fn frame(x: V3, z: V3) -> Option<Quat> {
    let x = unit(x)?;
    let z = unit(sub(z, scale(x, dot(x, z))))?;
    let y = cross(z, x);
    let m = [x, y, z]; // columns
    let trace = x[0] + y[1] + z[2];
    Some(normalize(if trace > 0.0 {
        let s = 2.0 * sqrt(trace + 1.0);
        [(m[1][2] - m[2][1]) / s, (m[2][0] - m[0][2]) / s, (m[0][1] - m[1][0]) / s, 0.25 * s]
    } else {
        let i = if x[0] >= y[1] && x[0] >= z[2] { 0 } else if y[1] >= z[2] { 1 } else { 2 };
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        let s = 2.0 * sqrt((1.0 + m[i][i] - m[j][j] - m[k][k]).max(0.0));
        let mut q = [0.0; 4];
        q[i] = 0.25 * s;
        q[j] = (m[j][i] + m[i][j]) / s;
        q[k] = (m[k][i] + m[i][k]) / s;
        q[3] = (m[j][k] - m[k][j]) / s;
        q
    }))
}

fn floor(x: f32) -> f32 {
    let i = x.clamp(-1.0e9, 1.0e9) as i32 as f32;
    if i > x { i - 1.0 } else { i }
}
fn sin(x: f32) -> f32 {
    // To -PI/2..PI/2, then the series.
    let k = floor(x / PI + 0.5);
    let r = x - k * PI;
    let s = r * r;
    let y = r * (1.0 + s * (-1.0 / 6.0 + s * (1.0 / 120.0 + s * (-1.0 / 5040.0 + s / 362_880.0))));
    if (k as i32) & 1 == 0 { y } else { -y }
}
#[cfg(target_arch = "x86_64")]
fn sqrt(x: f32) -> f32 {
    use core::arch::x86_64::{_mm_cvtss_f32, _mm_set_ss, _mm_sqrt_ss};
    // SAFETY: SSE is part of x86_64.
    unsafe { _mm_cvtss_f32(_mm_sqrt_ss(_mm_set_ss(x.max(0.0)))) }
}
#[cfg(not(target_arch = "x86_64"))]
fn sqrt(x: f32) -> f32 {
    if !(x > 0.0) { return 0.0; }
    let mut y = f32::from_bits((x.to_bits() >> 1) + 0x1FC0_0000);
    for _ in 0..4 { y = 0.5 * (y + x / y); }
    y
}
fn exp(x: f32) -> f32 {
    let x = x.clamp(-80.0, 80.0);
    let k = (x * core::f32::consts::LOG2_E + if x < 0.0 { -0.5 } else { 0.5 }) as i32;
    let r = x - k as f32 * core::f32::consts::LN_2;
    let e = 1.0 + r * (1.0 + r * (0.5 + r * (1.0 / 6.0 + r * (1.0 / 24.0 + r * (1.0 / 120.0 + r / 720.0)))));
    e * f32::from_bits(((k + 127) as u32) << 23)
}
fn atan2(y: f32, x: f32) -> f32 {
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
