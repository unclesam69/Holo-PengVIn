use viper::Vec3;

/// The driving vehicle carries the front turntable. Constrain the rear axle to
/// its previous track, one wheelbase behind the new pivot, like a drawbar trailer.
#[derive(Default)]
pub(super) struct Trailer {
    pub(super) pivot: Option<Vec3>,
    pub(super) body_heading: f32,
    pub(super) horse_heading: f32,
    pub(super) pose: viper::native_vehicle::CartPose,
}

impl Trailer {
    pub(super) fn follow(&mut self, pivot: Vec3, heading: f32, steer: f32, dt: f32) {
        use viper_rt::math::{forward, heading_of, wrap_angle};
        const BASE: f32 = 1.683;
        let prev = self.pivot.replace(pivot).unwrap_or(pivot);
        let delta = pivot - prev;
        let last_body = self.body_heading;
        let last_horse = self.horse_heading;
        let old_rear = prev - forward(last_body) * BASE;
        let toward = pivot - old_rear;
        let bearing = heading_of(toward);
        let body = heading + angle_diff(bearing, heading).clamp(-0.49, 0.49);
        // Steering acts on the horse immediately. Limit articulation at the
        // wagon corners, including when backing or changing direction sharply.
        let target = heading + steer.clamp(-0.29, 0.29);
        let next = last_horse + angle_diff(target, last_horse) * (dt / 0.095).min(1.);
        let horse = body + angle_diff(next, body).clamp(-0.62, 0.62);
        self.body_heading = wrap_angle(body);
        self.horse_heading = wrap_angle(horse);
        self.pose.body = angle_diff(body, heading);
        self.pose.yoke = angle_diff(horse, heading);
        let rear = pivot - forward(body) * BASE;
        let front_turn = angle_diff(horse, last_horse);
        let rear_turn = angle_diff(body, last_body);
        let front_step = delta.dot(forward(last_horse + front_turn * 0.5));
        let rear_step = (rear - old_rear).dot(forward(last_body + rear_turn * 0.5));
        for (i, step) in [
            front_step - 0.944 * front_turn,
            front_step + 0.944 * front_turn,
            rear_step - 0.865 * rear_turn,
            rear_step + 0.865 * rear_turn,
        ]
        .into_iter()
        .enumerate()
        {
            self.pose.travel[i] += step as f64;
        }
    }
}

/// What the driver asks for: throttle and brake 0 to 1, steer -1 (left) to 1 (right).
#[derive(Default, Clone, Copy)]
pub(super) struct Reins {
    pub(super) throttle: f32,
    pub(super) brake: f32,
    pub(super) steer: f32,
    pub(super) gallop: bool,
}

/// RDR2's draft vehicle: the horse pulls and steers the front axle, and the wagon trails it. The
/// numbers are cart06's own (`CDraftVehHandlingData` in RDR2's handling.meta).
#[derive(Default)]
pub(super) struct Draft {
    pub(super) speed: f32,
    pub(super) accel: f32,
    /// The yoke's angle to the wagon, radians (positive: left).
    pub(super) yoke: f32,
    /// The pull on the reins, -1 to 1.
    pub(super) rein: f32,
    /// What the wagon carries, 0 (empty) to 1 (all it can take).
    pub(super) load: f32,
}

impl Draft {
    const MAX_SPEED: f32 = 15.0;
    const MAX_REVERSE: f32 = -2.0;
    const MAX_FWD_ACCEL: f32 = 7.0;
    const MAX_FWD_DECEL: f32 = 11.0;
    const MIN_FWD_FORCE_RATIO: f32 = 0.1;
    const FWD_FORCE_SPEED_EXP: i32 = 4;
    const MIN_BRAKE_FORCE_RATIO: f32 = 0.5;
    const STEER_SPEED_SLOW: f32 = 0.4;
    const STEER_SPEED_FAST: f32 = 0.28;
    const STEER_CENTRE_SPEED: f32 = 1.0;
    // Not in the tuning data: the speed without urging the horse on, how it slows when left
    // alone, how quickly a pull builds up, the yoke's stop and the sideways grip.
    const TROT: f32 = 7.5;
    const COAST: f32 = 1.5;
    const JERK: f32 = 14.0;
    const MAX_YOKE: f32 = 0.62;
    const GRIP: f32 = 6.0;
    /// From the front axle to the rear one.
    pub(super) const BASE: f32 = 1.683;

    /// Advances the speed and the yoke. Returns the wagon's turn (radians, positive left).
    pub(super) fn step(&mut self, reins: Reins, dt: f32) -> f32 {
        let ratio = (self.speed.abs() / Self::MAX_SPEED).min(1.0);
        // A laden wagon is slower to get going and to stop, and the horse can't gallop as hard.
        let load = self.load.clamp(0.0, 1.0);
        let light = 1.0 - 0.45 * load;
        let top = if reins.gallop { Self::MAX_SPEED * (1.0 - 0.3 * load) } else { Self::TROT * (1.0 - 0.15 * load) } * reins.throttle.clamp(0.0, 1.0);
        let (goal, limit) = if reins.brake > 0.05 {
            if self.speed > 0.3 {
                let force = Self::MIN_BRAKE_FORCE_RATIO + (1.0 - Self::MIN_BRAKE_FORCE_RATIO) * ratio;
                (0.0, Self::MAX_FWD_DECEL * (1.0 - 0.25 * load) * force * reins.brake)
            } else {
                (Self::MAX_REVERSE * reins.brake, 2.0)
            }
        } else if top > self.speed {
            let force = 1.0 - ratio.powi(Self::FWD_FORCE_SPEED_EXP);
            (top, Self::MAX_FWD_ACCEL * light * force.max(Self::MIN_FWD_FORCE_RATIO))
        } else {
            (top, Self::COAST)
        };
        // Pull towards the goal, easing off as it nears.
        let want = ((goal - self.speed) * 2.5).clamp(-limit, limit);
        self.accel += (want - self.accel).clamp(-Self::JERK * dt, Self::JERK * dt);
        self.speed += self.accel * dt;
        if goal == 0.0 && self.speed.abs() < 0.05 {
            self.speed = 0.0;
            self.accel = 0.0;
        }
        // The horse swings round at RDR2's steering speeds (radians a second), quicker to straighten.
        let turn = Self::STEER_SPEED_SLOW + (Self::STEER_SPEED_FAST - Self::STEER_SPEED_SLOW) * ratio;
        let steer = reins.steer.clamp(-1.0, 1.0);
        let mut left = dt;
        if self.rein * steer <= 0.0 || steer.abs() < self.rein.abs() {
            // Straightening: back to the middle, or to the lesser pull.
            let stop = if self.rein * steer > 0.0 { steer } else { 0.0 };
            let rate = Self::STEER_CENTRE_SPEED / Self::MAX_YOKE;
            let need = (self.rein - stop).abs() / rate;
            let t = need.min(left);
            self.rein += (stop - self.rein).signum() * rate * t;
            left -= t;
        }
        if left > 0.0 {
            let step = turn / Self::MAX_YOKE * left;
            self.rein += (steer - self.rein).clamp(-step, step);
        }
        // A tight yoke at speed would throw the load over: hold the turn to the sideways grip.
        let v = self.speed.abs().max(0.1);
        let hold = (Self::GRIP * Self::BASE / (v * v)).min(1.0);
        let most = Self::MAX_YOKE.min(viper_rt::math::heading_of(Vec3::new(-hold, (1.0 - hold * hold).max(0.0).powf(0.5), 0.0)));
        self.yoke = -self.rein * most;
        self.speed * dt * -viper_rt::math::forward(self.yoke).x / Self::BASE
    }
}

/// Eases a steering input (-1 to 1) in and out like a thumb on a stick: it starts and stops
/// gently and never overshoots, so a key press or a flick from A to D becomes a sweep.
#[derive(Default)]
pub(super) struct Steer {
    pub(super) value: f32,
    rate: f32,
}

impl Steer {
    /// `time`: seconds to cover about 90% of a change.
    pub(super) fn step(&mut self, target: f32, time: f32, dt: f32) -> f32 {
        // A critically damped spring; the usual close fit to e^-x keeps it steady at any frame rate.
        let w = 3.89 / time.max(0.05);
        let off = self.value - target;
        let c = self.rate + w * off;
        let x = w * dt;
        let fade = 1.0 / (1.0 + x + 0.48 * x * x + 0.235 * x * x * x);
        self.value = target + (off + c * dt) * fade;
        self.rate = (self.rate - w * c * dt) * fade;
        self.value
    }
}

/// `a - b` wrapped to [-pi, pi].
pub(super) fn angle_diff(a: f32, b: f32) -> f32 {
    let tau = core::f32::consts::TAU;
    let mut d = (a - b) % tau;
    if d > core::f32::consts::PI {
        d -= tau;
    } else if d < -core::f32::consts::PI {
        d += tau;
    }
    d
}

#[cfg(test)]
mod hitch_tests {
    use super::*;
    use viper_rt::math::{forward, wrap_angle};

    #[test]
    fn straight_reverse_and_stop() {
        let mut trailer = Trailer::default();
        for y in [0.0, 0.3, 0.9, 0.9, 0.5, 0.0] {
            trailer.follow(Vec3::new(0., y, 0.), 0., 0., 0.016);
            for distance in trailer.pose.travel {
                assert!((distance - y as f64).abs() < 1e-5);
            }
            assert!(trailer.pose.body.abs() < 1e-5);
        }
    }

    #[test]
    fn trailer_cuts_inside_and_straightens() {
        for sign in [1.0, -1.0] {
            let mut trailer = Trailer::default();
            let mut p = Vec3::ZERO;
            trailer.follow(p, 0., 0., 0.016);
            for i in 1..=80 {
                let yaw = i as f32 * 0.012 * sign;
                p = p + forward(yaw) * 0.06;
                trailer.follow(p, yaw, 0.12 * sign, 0.016);
                assert!(trailer.pose.body * sign < 0.0);
                assert!((trailer.pose.yoke - trailer.pose.body).abs() <= 0.621);
            }
            assert!((trailer.pose.travel[1] - trailer.pose.travel[0]) * sign as f64 > 0.);
            assert!((trailer.pose.travel[3] - trailer.pose.travel[2]) * sign as f64 > 0.);
            for _ in 0..200 {
                p = p + forward(0.96 * sign) * 0.06;
                trailer.follow(p, 0.96 * sign, 0., 0.016);
            }
            assert!(trailer.pose.body.abs() < 0.002 && trailer.pose.yoke.abs() < 0.002);
        }
    }

    #[test]
    fn a_load_slows_the_horse_but_does_not_stop_it() {
        let run = |load: f32| {
            let mut d = Draft { load, ..Default::default() };
            let go = Reins { throttle: 1.0, gallop: true, ..Default::default() };
            for _ in 0..60 {
                d.step(go, 1.0 / 60.0);
            }
            let early = d.speed;
            for _ in 0..1800 {
                d.step(go, 1.0 / 60.0);
            }
            let top = d.speed;
            let mut stop = 0;
            while d.speed > 0.1 && stop < 6000 {
                d.step(Reins { brake: 1.0, ..Default::default() }, 1.0 / 60.0);
                stop += 1;
            }
            (early, top, stop)
        };
        let (empty, half, full) = (run(0.0), run(0.5), run(1.0));
        assert!(empty.0 > half.0 && half.0 > full.0 && full.0 > 1.0, "{empty:?} {full:?}");
        assert!(empty.1 > half.1 && half.1 > full.1 && full.1 > 9.0, "{full:?}");
        assert!(full.2 < 400, "{full:?}");
    }

    #[test]
    fn draft_horse_keeps_to_rdr2_tuning() {
        for dt in [1.0 / 144.0, 1.0 / 30.0] {
            let mut d = Draft::default();
            let go = Reins { throttle: 1.0, gallop: true, ..Default::default() };
            for _ in 0..(20.0 / dt) as u32 {
                let before = d.speed;
                assert_eq!(d.step(go, dt), 0.0);
                assert!((d.speed - before) / dt <= 7.01);
            }
            assert!((14.0..15.05).contains(&d.speed), "{}", d.speed);
            // Hard over at a gallop: the yoke stays small, and the pull builds up over time.
            let right = Reins { steer: 1.0, ..go };
            d.step(right, dt);
            assert!(d.rein < 0.05);
            for _ in 0..(3.0 / dt) as u32 {
                assert!(d.step(right, dt) <= 0.0);
            }
            assert!(d.rein > 0.99 && d.yoke < 0.0 && d.yoke > -0.1, "{} {}", d.rein, d.yoke);
            // Over to the other side: no jump on the way.
            let mut last = d.rein;
            for _ in 0..(4.0 / dt) as u32 {
                d.step(Reins { steer: -1.0, ..go }, dt);
                assert!(d.rein <= last && last - d.rein <= 1.7 * dt);
                last = d.rein;
            }
            assert!(d.rein < -0.99);
            // Brake to a stop, then back up slowly.
            let stop = Reins { brake: 1.0, ..Default::default() };
            let mut t = 0.0;
            while d.speed > 0.3 {
                d.step(stop, dt);
                t += dt;
            }
            assert!((1.0..5.0).contains(&t), "{t}");
            for _ in 0..(5.0 / dt) as u32 {
                d.step(stop, dt);
            }
            assert!((-2.05..-1.5).contains(&d.speed), "{}", d.speed);
            for _ in 0..(5.0 / dt) as u32 {
                d.step(Reins::default(), dt);
            }
            assert_eq!(d.speed, 0.0);
        }
    }

    #[test]
    fn steering_sweeps_from_side_to_side() {
        for dt in [1.0 / 144.0, 1.0 / 30.0] {
            let mut s = Steer { value: -1.0, rate: 0.0 };
            let (mut t, mut last) = (0.0, -1.0);
            while t < 3.0 {
                let v = s.step(1.0, 1.0, dt);
                t += dt;
                assert!(v >= last && v <= 1.0001, "no snap back or overshoot");
                // Far from there after a tenth of a second, nearly there after one.
                assert!(t > 0.1 || v < -0.8);
                assert!(t < 1.05 || v > 0.75);
                last = v;
            }
            assert!((last - 1.0).abs() < 0.01);
        }
    }

    #[test]
    fn heading_wrap_is_a_small_turn() {
        let mut t = Trailer::default();
        t.body_heading = 3.14;
        t.horse_heading = 3.14;
        t.follow(Vec3::ZERO, wrap_angle(3.15), 0., 0.016);
        assert!(t.pose.body.abs() < 0.02);
        assert!(t.pose.yoke.abs() < 0.02);
    }
}
