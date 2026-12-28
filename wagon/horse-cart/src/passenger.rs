//! Whoever another mod wants to sit beside the driver (`wagon_api::WagonApiV1::seat_passenger`): puts them
//! on the bench and lets them off, and poses them there as RDR2's passenger sits
//! (`Cart06Rider.anim`), leaning with the wagon and looking over at the driver now and then.

use std::sync::Mutex;

use holo_kit::model_file;
use holo_kit::pose::Clips;
use viper::native_mesh::ped_skeleton;
use viper::{Game, Ped, ScriptHandle, Seat};
use wagon_api::{WagonState, SEAT_MOVING, SEAT_NONE, SEAT_SPEAKING, SEAT_TAKEN, SEAT_WANTED};

use crate::driver;
use crate::horse_cart::HorseCart;

/// Without a word from the mod that asked for this long (ms), they are let off.
const SILENCE: u64 = 1000;

/// What was asked for last, and what is answered.
#[derive(Clone, Copy)]
struct Request {
    ped: [u64; 2],
    flags: u32,
    at: u64,
    answer: i32,
}

static REQUEST: Mutex<Option<Request>> = Mutex::new(None);

fn request() -> std::sync::MutexGuard<'static, Option<Request>> {
    REQUEST.lock().unwrap_or_else(|e| e.into_inner())
}

/// The call from another mod. From any thread: it only leaves a note.
pub fn ask(ped: [u64; 2], flags: u32, now: u64) -> i32 {
    let mut r = request();
    let want = flags & SEAT_WANTED != 0;
    match r.as_mut() {
        Some(q) if q.ped == ped => {
            (q.flags, q.at) = (flags, now);
            // They fell off, or were let off: said once, then a new wish counts.
            if q.answer == SEAT_NONE {
                *r = None;
                return SEAT_NONE;
            }
            q.answer
        }
        // One seat, one passenger.
        Some(_) => SEAT_NONE,
        None if want => {
            *r = Some(Request { ped, flags, at: now, answer: SEAT_MOVING });
            SEAT_MOVING
        }
        None => SEAT_NONE,
    }
}

#[derive(Default)]
pub struct Passenger {
    aboard: bool,
    clips: Option<Option<Clips>>,
    clock: f32,
    /// How far into the pose, and into the glance at the driver.
    sit: f32,
    look: f32,
    /// Seconds until the next try, and how often they were told to get off.
    wait: f32,
    off_tries: u8,
    last: Option<u64>,
}

impl Passenger {
    /// Once a frame, after the wagon moved.
    pub fn tick(&mut self, g: &Game<'_>, cart: &mut HorseCart, state: Option<&WagonState>) {
        let now = viper_rt::sys::now_ms();
        let dt = self.last.replace(now).map_or(0.0, |was| now.saturating_sub(was) as f32 / 1000.0).min(0.1);
        self.clock += dt;
        self.wait -= dt;
        let Some(q) = *request() else { return };
        let want = q.flags & SEAT_WANTED != 0 && now.saturating_sub(q.at) < SILENCE;
        let ped = g.entity_from_handle(ScriptHandle(q.ped)).ok().and_then(|e| e.as_ped());
        let (Some(p), Some(s)) = (ped, state) else {
            // They or the wagon are gone.
            self.over(0);
            return;
        };
        let answer = if want { self.seat(g, cart, s, &p, q.flags & SEAT_SPEAKING != 0, dt) } else { self.let_off(g, s, &p) };
        match answer {
            // (The mod that asked is gone, so nobody hears the answer.)
            SEAT_NONE if now.saturating_sub(q.at) >= SILENCE => self.over(ped_skeleton(&p)),
            _ => {
                if let Some(r) = request().as_mut().filter(|r| r.ped == q.ped) {
                    r.answer = answer;
                }
            }
        }
    }

    /// Forgets them. `skel` as for `driver::clear`.
    pub fn over(&mut self, skel: usize) {
        driver::clear_rider(skel);
        *request() = None;
        *self = Self { clips: self.clips.take(), last: self.last, clock: self.clock, ..Self::default() };
    }

    fn seat(&mut self, g: &Game<'_>, wagon: &mut HorseCart, s: &WagonState, p: &Ped<'_>, speaking: bool, dt: f32) -> i32 {
        let Ok(cart) = g.entity_from_handle(ScriptHandle(s.cart)) else { return SEAT_NONE };
        let seat = wagon.ready_bench(&cart);
        if !self.aboard {
            let Some(v) = cart.as_vehicle() else { return SEAT_NONE };
            if self.wait > 0.0 {
                return SEAT_MOVING;
            }
            return match p.put_in_vehicle(&v, Seat::Passenger(0)) {
                Ok(()) => {
                    viper::log!("passenger: on the bench (seat moved: {seat})");
                    (self.aboard, self.sit, self.off_tries) = (true, 0.0, 0);
                    SEAT_TAKEN
                }
                Err(e) => {
                    viper::log!("passenger: can't sit: {e:?}");
                    self.wait = 1.0;
                    SEAT_MOVING
                }
            };
        }
        let inside = p.vehicle().ok().flatten().is_some();
        if !inside && self.sit > 0.0 {
            viper::log!("passenger: fell off the bench");
            driver::clear_rider(ped_skeleton(p));
            self.aboard = false;
            return SEAT_NONE;
        }
        let clips = self.clips.get_or_insert_with(|| {
            let path = viper::replace::resolve_glb_path("Cart06Rider.anim");
            let clips = model_file::read(&path, "cart rider").ok().and_then(|b| Clips::parse(&b));
            viper::log!("passenger: {path}: {}", if clips.is_some() { "loaded" } else { "not there" });
            clips
        });
        let Some(clips) = clips.as_ref().filter(|_| inside) else { return SEAT_TAKEN };
        self.sit = (self.sit + dt / 0.2).min(1.0);
        // Five seconds in every twenty, and while they speak.
        let glance = self.clock % 20.0 > 15.0 || speaking;
        self.look += (glance as i32 as f32 - self.look) * (dt / 0.5).min(1.0);
        let skel = ped_skeleton(p);
        if skel != 0 {
            // (Where the driver backs up, the rider's clips look to the left.)
            driver::set_rider(skel, &clips.bones, clips.pose(self.clock, 0.0, s.lean[0], s.lean[1], self.look), self.sit);
        }
        SEAT_TAKEN
    }

    fn let_off(&mut self, g: &Game<'_>, s: &WagonState, p: &Ped<'_>) -> i32 {
        driver::clear_rider(ped_skeleton(p));
        // Getting off is a task of theirs: any other order before it is done would leave them sitting.
        if p.vehicle().ok().flatten().is_some() {
            let cart = g.entity_from_handle(ScriptHandle(s.cart)).ok().and_then(|c| c.as_vehicle());
            if let Some(v) = cart.filter(|_| self.wait <= 0.0) {
                self.off_tries += 1;
                if self.off_tries > 4 {
                    let _ = p.clear_tasks();
                }
                let off = p.leave_vehicle_warp(&v).map(|_| ());
                viper::log!("passenger: getting off the bench (try {}): {off:?}", self.off_tries);
                self.wait = 0.6;
            }
            return SEAT_MOVING;
        }
        (self.aboard, self.off_tries, self.wait) = (false, 0, 0.0);
        SEAT_NONE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_seat_and_answers_said_once() {
        let (a, b) = ([1, 0], [2, 0]);
        let answer = |v| request().as_mut().unwrap().answer = v;
        assert_eq!(ask(a, 0, 0), SEAT_NONE);
        assert_eq!(ask(a, SEAT_WANTED, 10), SEAT_MOVING);
        assert_eq!(ask(b, SEAT_WANTED, 11), SEAT_NONE);
        answer(SEAT_TAKEN);
        assert_eq!(ask(a, SEAT_WANTED | SEAT_SPEAKING, 20), SEAT_TAKEN);
        assert_eq!(request().unwrap().at, 20);
        // Off again: still on the way, then off, and the seat is free.
        assert_eq!(ask(a, 0, 30), SEAT_TAKEN);
        answer(SEAT_MOVING);
        assert_eq!(ask(a, 0, 40), SEAT_MOVING);
        answer(SEAT_NONE);
        assert_eq!(ask(a, 0, 50), SEAT_NONE);
        assert_eq!(ask(b, SEAT_WANTED, 60), SEAT_MOVING);
        // Fell off: told once, then taken up again.
        answer(SEAT_NONE);
        assert_eq!(ask(b, SEAT_WANTED, 70), SEAT_NONE);
        assert_eq!(ask(b, SEAT_WANTED, 80), SEAT_MOVING);
    }
}
