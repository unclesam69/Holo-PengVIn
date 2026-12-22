//! RDR2's harness horse, played on the wagon's horse: walk, trot, canter and gallop, turning,
//! pulling hard and backing up. The clips (tools/rdr2_horse_anim.py) are the ones RDR2's own
//! motions for a draft horse name; GTA VI's horse has the same skeleton, so they fit as they are.
//! All of them know when the left hind foot is furthest forward, so any two can be mixed in step.

use alloc::vec::Vec;

use viper::facial::{quat_mul, quat_normalize, quat_rotate_vec3};

use crate::driver::mix;

type Quat = [f32; 4];

/// The whole horse, or part of the way to it.
#[derive(Clone)]
pub struct Pose {
    /// Where the root is in the horse's own frame, 1 m above the ground, and its rotation.
    pub root: ([f32; 3], Quat),
    pub bones: Vec<Quat>,
}

impl Pose {
    fn towards(mut self, to: &Pose, k: f32) -> Pose {
        if k <= 0.0 {
            return self;
        }
        for (a, b) in self.root.0.iter_mut().zip(to.root.0) {
            *a += (b - *a) * k;
        }
        self.root.1 = mix(self.root.1, to.root.1, k);
        for (a, &b) in self.bones.iter_mut().zip(&to.bones) {
            *a = mix(*a, b, k);
        }
        self
    }

    /// Tilted about the ground under the horse: `pitch` radians, nose up.
    pub fn tilted(mut self, pitch: f32) -> Pose {
        let half = viper_rt::math::forward(-pitch * 0.5);
        let turn = quat_normalize([half.x, 0.0, 0.0, half.y]);
        let [x, y, z] = self.root.0;
        let [x, y, z] = quat_rotate_vec3(turn, [x, y, z + 1.0]);
        self.root = ([x, y, z - 1.0], quat_mul(turn, self.root.1));
        self
    }
}

struct Clip {
    /// Metres a second, and radians a second to the left.
    speed: f32,
    turn: f32,
    set: u8,
    gait: u8,
    /// The frames of the left hind foot's strides.
    marks: Vec<f32>,
    /// The last frame is the first again.
    frames: Vec<Pose>,
}

impl Clip {
    /// Metres a stride.
    fn stride(&self) -> f32 {
        self.speed.abs() * (self.frames.len() - 1) as f32 / 30.0 / self.marks.len() as f32
    }

    fn at(&self, cycle: f32) -> Pose {
        let (n, last) = (self.marks.len(), (self.frames.len() - 1) as f32);
        let c = cycle.rem_euclid(n as f32);
        let i = (c as usize).min(n - 1);
        let from = self.marks[i];
        let to = if i + 1 < n { self.marks[i + 1] } else { self.marks[0] + last };
        let f = (from + (to - from) * (c - i as f32)).rem_euclid(last);
        let k = (f as usize).min(self.frames.len() - 2);
        self.frames[k].clone().towards(&self.frames[k + 1], f - k as f32)
    }
}

pub struct Gaits {
    pub bones: Vec<u32>,
    /// In threes: straight on, to the left, to the right.
    clips: Vec<Clip>,
}

/// How the horse is moving.
#[derive(Default)]
pub struct Walk {
    /// Strides so far.
    cycle: f32,
    gait: u8,
    /// The gait before, and how much of it is left.
    was: (u8, f32),
    back: bool,
    /// How hard it pulls, the pull in the turn and how much of all this shows, 0 to 1.
    pub strain: f32,
    turn: f32,
    much: f32,
}

const USUAL: u8 = 0;
const STRAIN: u8 = 1;
const BACK: u8 = 2;

impl Gaits {
    pub fn parse(b: &[u8]) -> Option<Self> {
        let u16_at = |at: usize| Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?));
        let u32_at = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
        let f32_at = |at: usize| u32_at(at).map(f32::from_bits).filter(|v| v.is_finite());
        let quat = |at: usize| {
            let mut q = [0.0; 4];
            for (i, x) in q.iter_mut().enumerate() {
                *x = u16_at(at + 2 * i)? as i16 as f32 / 32767.0;
            }
            Some(quat_normalize(q))
        };
        if b.get(..4)? != b"CGAT" {
            return None;
        }
        let (n, count) = (u16_at(4)? as usize, u16_at(6)? as usize);
        if n == 0 || count == 0 || count % 3 != 0 {
            return None;
        }
        let bones = (0..n).map(|i| u32_at(8 + 4 * i)).collect::<Option<Vec<_>>>()?;
        let mut at = 8 + 4 * n;
        let mut clips = Vec::new();
        for i in 0..count {
            let (speed, turn) = (f32_at(at)?, f32_at(at + 4)?);
            let (frames, strides) = (u16_at(at + 8)? as usize, u16_at(at + 10)? as usize);
            let &[set, gait, way, _] = b.get(at + 12..at + 16)? else { return None };
            if frames < 2 || strides == 0 || way as usize != i % 3 || speed.abs() < 0.1 {
                return None;
            }
            at += 16;
            let marks = (0..strides).map(|k| f32_at(at + 4 * k)).collect::<Option<Vec<_>>>()?;
            at += 4 * strides;
            let mut v = Vec::with_capacity(frames);
            for _ in 0..frames {
                v.push(Pose {
                    root: ([f32_at(at)?, f32_at(at + 4)?, f32_at(at + 8)?], quat(at + 12)?),
                    bones: (0..n).map(|k| quat(at + 20 + 8 * k)).collect::<Option<Vec<_>>>()?,
                });
                at += 20 + 8 * n;
            }
            // Between the shafts it stays in one place, whatever the gait.
            let mean = v.iter().map(|p| p.root.0[1]).sum::<f32>() / frames as f32;
            for p in &mut v {
                p.root.0[1] -= mean;
            }
            clips.push(Clip { speed, turn, set, gait, marks, frames: v });
        }
        Some(Self { bones, clips })
    }

    /// The two clips either side of a speed (their place in the list, straight on), and how far
    /// from the first to the second.
    fn stage(&self, set: u8, gait: u8, speed: f32) -> Option<(usize, usize, f32)> {
        let mut own = (0..self.clips.len()).step_by(3).filter(|&i| self.clips[i].set == set && self.clips[i].gait == gait);
        let mut low = own.next()?;
        let mut high = low;
        for i in own {
            if self.clips[high].speed.abs() < speed {
                low = high;
                high = i;
            }
        }
        let (a, b) = (self.clips[low].speed.abs(), self.clips[high].speed.abs());
        Some((low, high, if b > a { ((speed - a) / (b - a)).clamp(0.0, 1.0) } else { 0.0 }))
    }

    /// The horse at a speed and turn (radians a second, positive left), and its stride's length.
    fn moving(&self, set: u8, gait: u8, speed: f32, turn: f32, cycle: f32) -> Option<(Pose, f32)> {
        let (low, high, k) = self.stage(set, gait, speed)?;
        let one = |i: usize| {
            let c = &self.clips[i];
            let side = &self.clips[i + if (turn > 0.0) == (self.clips[i + 1].turn > 0.0) { 1 } else { 2 }];
            // Played faster or slower, it turns faster or slower.
            let does = side.turn.abs() * speed / side.speed.abs();
            c.at(cycle).towards(&side.at(cycle), (turn.abs() / does.max(0.05)).min(1.0))
        };
        let (a, b) = (self.clips[low].stride(), self.clips[high].stride());
        let pose = one(low);
        Some((if k > 0.0 { pose.towards(&one(high), k) } else { pose }, a + (b - a) * k))
    }

    /// One frame on: `speed` m/s (negative: backwards), `turn` rad/s (positive: left), `strain` how
    /// hard it pulls (0 to 1). The pose, and how much of it to show (none of it standing still).
    pub fn step(&self, w: &mut Walk, speed: f32, turn: f32, strain: f32, dt: f32) -> Option<(Pose, f32)> {
        // Where each gait takes over, and where it gives way again.
        const UP: [f32; 3] = [2.2, 8.3, 13.6];
        const DOWN: [f32; 3] = [1.8, 7.7, 12.8];
        let v = speed.abs();
        let ease = |time: f32| (dt / time).min(1.0);
        w.strain += (strain.clamp(0.0, 1.0) - w.strain) * ease(0.35);
        w.turn += (turn - w.turn) * ease(0.15);
        w.much = (w.much + (if v > 0.25 { dt } else { -dt }) / 0.3).clamp(0.0, 1.0);
        if w.much <= 0.0 {
            *w = Walk { strain: w.strain, ..Walk::default() };
            return None;
        }
        // (Slowing to a stop it still takes its last step.)
        if v > 0.25 {
            w.back = speed < 0.0;
        }
        let mut gait = w.gait;
        while (gait as usize) < 3 && v > UP[gait as usize] {
            gait += 1;
        }
        while gait > 0 && v < DOWN[gait as usize - 1] {
            gait -= 1;
        }
        if w.back {
            gait = 0;
        }
        if gait != w.gait {
            w.was = (w.gait, 1.0);
            w.gait = gait;
        }
        w.was.1 = (w.was.1 - dt / 0.35).max(0.0);
        let smooth = |x: f32| x * x * (3.0 - 2.0 * x);
        let one = |gait: u8| {
            let set = if w.back { BACK } else { USUAL };
            let (pose, stride) = self.moving(set, gait, v, w.turn, w.cycle)?;
            match self.moving(STRAIN, gait, v, w.turn, w.cycle).filter(|_| !w.back && w.strain > 0.01) {
                Some((hard, s)) => Some((pose.towards(&hard, w.strain), stride + (s - stride) * w.strain)),
                None => Some((pose, stride)),
            }
        };
        let (mut pose, mut stride) = one(w.gait)?;
        if w.was.1 > 0.0 {
            if let Some((old, s)) = one(w.was.0) {
                let k = smooth(w.was.1);
                pose = pose.towards(&old, k);
                stride += (s - stride) * k;
            }
        }
        // (Whole numbers of every clip's strides, so that wrapping round isn't seen.)
        w.cycle = (w.cycle + v * dt / stride.max(0.3)) % 840.0;
        Some((pose, smooth(w.much)))
    }

}

impl Walk {
    /// For the log: gait, strides, how much of it shows.
    pub fn state(&self) -> (u8, f32, f32) {
        (self.gait, self.cycle, self.much)
    }
}
