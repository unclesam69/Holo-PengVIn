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
    fn heading_wrap_is_a_small_turn() {
        let mut t = Trailer::default();
        t.body_heading = 3.14;
        t.horse_heading = 3.14;
        t.follow(Vec3::ZERO, wrap_angle(3.15), 0., 0.016);
        assert!(t.pose.body.abs() < 0.02);
        assert!(t.pose.yoke.abs() < 0.02);
    }
}
