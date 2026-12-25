//! What a character of ours notices: noises (her ears turn to them), shots and explosions (ears flat, fur on
//! end), rain and water (a wet tail), and food (`meal`). Everything is asked of the game on its script thread,
//! once a frame or less, and handed to what draws her (`viper::skin_slots::SENSES`, `AT_MOUTH`; `style` picks
//! the tail's mood). Nothing in the game changes by it.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::Mutex;

use pengvin_mod::Host;
use viper::skin_slots::{Senses, SENSES};
use viper::{face_morph, Game, Ped};
use viper_rt::engine;

/// toml `reactions` (ears, tail, startled face) and `sips` (her mouth goes to what she eats and drinks).
pub static ON: AtomicBool = AtomicBool::new(true);
pub static SIPS: AtomicBool = AtomicBool::new(true);
/// toml `debug_feel` (test): flat, puff, wet and where a noise is (degrees to her left) as bits of f32,
/// `u32::MAX` for as it comes.
pub static FORCED: [AtomicU32; 4] = [const { AtomicU32::new(u32::MAX) }; 4];

const SHOOTING: u64 = 0x32F8_0E5E_CB9E_97D7; // IS_PED_SHOOTING
const SPEAKING: u64 = 0xA05C_6136_8D6F_8DCA; // IS_ANY_SPEECH_PLAYING
const SIREN: u64 = 0xC320_47AE_EAF9_E21B; // IS_VEHICLE_SIREN_AUDIO_ON
const ALARM: u64 = 0xBADB_A0A6_2170_658B; // IS_VEHICLE_ALARM_ACTIVATED
const EXPLOSION: u64 = 0x27D3_446F_29D2_27B9; // IS_EXPLOSION_IN_SPHERE (kind, place, radius)
const RAIN: u64 = 0x3ECF_DDB4_6CE4_A0B3; // GET_RAIN_LEVEL
const PUDDLES: u64 = 0xDBF7_81FA_DEF1_8E60; // _GET_RAIN_PUDDLE_LEVEL
const UNDER_WATER: u64 = 0xC026_17CE_B588_3C08; // GET_ENTITY_SUBMERGED_LEVEL
const SIZE: u64 = 0x2FAB_5818_2347_222A; // GET_MODEL_DIMENSIONS (model, least, most)

type At = [f64; 3];

/// Someone or something about that may make a noise.
#[derive(Clone, Copy)]
struct Near {
    handle: [u64; 2],
    vehicle: bool,
    at: At,
    speed: f32,
    /// How loud it was found to be last, 0 .. 3.
    loud: f32,
}

/// What `tick` saw of the world, for `ask`.
struct Scene {
    near: Vec<Near>,
    her: Option<[u64; 2]>,
    at: At,
    ahead: [f32; 2],
    health: i32,
    /// In a car or indoors: no rain there.
    inside: bool,
    /// The two weathers the sky is between, and how far it is towards the second.
    sky: (u32, u32, f32),
    looked: u64,
}
static SCENE: Mutex<Scene> = Mutex::new(Scene { near: Vec::new(), her: None, at: [0.0; 3], ahead: [0.0, 1.0], health: 0, inside: false, sky: (0, 0, 0.0), looked: 0 });
static STATE: Mutex<State> = Mutex::new(State::NEW);

// ------------------------------------------------------------------------------------------- the rules

/// Something she can hear: who, where, how loud (1 a voice beside her).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Noise {
    pub id: u64,
    pub at: At,
    pub loud: f32,
}

/// Which noise each ear is turned to. She listens to one for a while, then it bores her.
#[derive(Clone, Debug)]
pub struct Ears {
    on: [Option<u64>; 2],
    held: f32,
    /// What she has heard enough of: how much, and whether she has turned from it (then it has to be new again).
    bored: Vec<(u64, f32, bool)>,
}

/// Quieter than this at her ear is nothing to turn to; how long she stays with a noise at least, s.
const FAINT: f32 = 0.10;
const HOLD: f32 = 0.7;

impl Ears {
    pub const NEW: Ears = Ears { on: [None; 2], held: 0.0, bored: Vec::new() };

    /// `ahead`: which way she faces. Gives each ear's place to listen to, her left one first.
    pub fn step(&mut self, noises: &[Noise], her: At, ahead: [f32; 2], dt: f32) -> [Option<At>; 2] {
        for b in &mut self.bored {
            let listens = self.on.contains(&Some(b.0));
            b.1 = if listens { b.1 + (0.92 - b.1) * (1.0 - (-dt / 2.6).exp()) } else { b.1 * (-dt / 11.0).exp() };
            b.2 = b.1 > 0.35 && (b.2 || !listens);
        }
        self.bored.retain(|b| b.1 > 0.02);
        let worth = |n: &Noise| {
            let d = ((n.at[0] - her[0]).powi(2) + (n.at[1] - her[1]).powi(2) + (n.at[2] - her[2]).powi(2)).sqrt() as f32;
            // (A shot is never boring.)
            let bored = self.bored.iter().find(|b| b.0 == n.id && n.loud < 2.9).map_or(0.0, |b| if b.2 { 1.0 } else { b.1 });
            n.loud / (1.0 + d / 5.0) * (1.0 - bored)
        };
        // To her left: positive.
        let side = |n: &Noise| {
            let d = [(n.at[0] - her[0]) as f32, (n.at[1] - her[1]) as f32];
            (ahead[0] * d[1] - ahead[1] * d[0]) / (d[0] * d[0] + d[1] * d[1]).sqrt().max(0.1)
        };
        self.held += dt;
        let still = |id: Option<u64>| id.and_then(|id| noises.iter().find(|n| n.id == id));
        let best = noises.iter().map(|n| (worth(n), n)).filter(|x| x.0 > FAINT).max_by(|a, b| a.0.total_cmp(&b.0));
        let now = self.on.iter().filter_map(|&id| still(id)).map(worth).fold(0.0, f32::max);
        if self.held > HOLD && best.map_or(true, |b| b.0 > 1.25 * now || now < FAINT) {
            let on = match best {
                None => [None; 2],
                Some((w, n)) => {
                    // The other ear may have something of its own to listen to, on its side.
                    let left = side(n) > 0.0;
                    let other = noises.iter().filter(|m| m.id != n.id && (side(m) > 0.25) != left && side(m).abs() > 0.25).map(|m| (worth(m), m)).filter(|x| x.0 > FAINT.max(0.45 * w)).max_by(|a, b| a.0.total_cmp(&b.0));
                    let other = Some(other.map_or(n.id, |o| o.1.id));
                    if left { [Some(n.id), other] } else { [other, Some(n.id)] }
                }
            };
            if on != self.on {
                self.on = on;
                self.held = 0.0;
            }
        }
        for id in self.on.into_iter().flatten() {
            if !self.bored.iter().any(|b| b.0 == id) {
                self.bored.push((id, 0.03, false));
            }
        }
        self.on.map(|id| still(id).map(|n| n.at))
    }
}

/// Fright: comes at once, stays a moment, and wears off.
#[derive(Clone, Copy, Debug)]
pub struct Fright {
    pub much: f32,
    stay: f32,
    /// Seconds her ears stay flat for a bang she is not afraid of (her own gun), and her startled face lasts.
    ears: f32,
    face: f32,
}

impl Fright {
    pub const NEW: Fright = Fright { much: 0.0, stay: 0.0, ears: 0.0, face: 0.0 };

    /// `scare`: how frightening what happens right now is, `bang`: her own shot.
    pub fn step(&mut self, scare: f32, bang: bool, dt: f32) {
        (self.ears, self.face, self.stay) = ((self.ears - dt).max(0.0), (self.face - dt).max(0.0), (self.stay - dt).max(0.0));
        if self.stay <= 0.0 {
            self.much = (self.much - dt / 5.0).max(0.0);
        }
        if scare > 0.05 {
            if self.much < 0.35 && scare > 0.5 {
                self.face = 0.9;
            }
            self.much = self.much.max(scare.min(1.0));
            self.stay = 2.5;
        }
        if bang {
            self.ears = 0.8;
        }
    }
    pub fn flat(&self) -> f32 {
        ((self.much - 0.35) / 0.25).clamp(0.0, 1.0).max(if self.ears > 0.0 { 0.85 } else { 0.0 })
    }
    pub fn puff(&self) -> f32 {
        (self.much / 0.8).clamp(0.0, 1.0)
    }
    pub fn startled(&self) -> bool {
        self.face > 0.0
    }
}

/// How wet she is. Out of the water, or in from the rain, she shakes it off first.
#[derive(Clone, Copy, Debug)]
pub struct Damp {
    pub much: f32,
    under: bool,
    pub shake: f32,
}

impl Damp {
    pub const NEW: Damp = Damp { much: 0.0, under: false, shake: 0.0 };

    /// `rain` 0 .. 1 as it falls on her, `deep`: how much of her is under water.
    pub fn step(&mut self, rain: f32, deep: f32, dt: f32) {
        let under = deep > 0.35 || rain > 0.05;
        if self.under && !under && self.much > 0.35 {
            self.shake = 2.4;
        }
        self.under = under;
        self.shake = (self.shake - dt).max(0.0);
        if deep > 0.35 {
            self.much += (1.0 - self.much) * (1.0 - (-dt / 0.6).exp());
        } else if rain > 0.05 {
            let most = (0.45 + rain).min(1.0);
            // (Soaked in half a minute of heavy rain; a drizzle dries nobody who is wetter.)
            self.much = if self.much < most { (self.much + dt * (0.01 + 0.03 * rain)).min(most) } else { self.much - dt / 90.0 };
        } else {
            self.much -= dt / if self.shake > 0.0 { 8.0 } else { 45.0 };
        }
        self.much = self.much.clamp(0.0, 1.0);
    }
}

/// Food and drink: a bite or a sip, and how good it was.
#[derive(Clone, Copy, Debug)]
pub struct Meal {
    at: f32,
    /// Seconds of being pleased left.
    pub joy: f32,
}

impl Meal {
    pub const NEW: Meal = Meal { at: 0.0, joy: 0.0 };

    /// `near`: how much it is at her mouth, `food`: whether it is anything to be pleased about.
    pub fn step(&mut self, near: f32, food: bool, dt: f32) {
        self.joy = (self.joy - dt).max(0.0);
        if near > 0.6 {
            self.at += dt;
        } else if near < 0.3 {
            if self.at > 0.35 && food {
                self.joy = 5.0;
            }
            self.at = 0.0;
        }
    }
    /// Her tail wags at the first sip and goes on a while after the last.
    pub fn wags(&self) -> bool {
        self.at > 0.25 || self.joy > 0.0
    }
    /// How much of it shows on her face: right after it, less and less.
    pub fn relish(&self) -> f32 {
        ((self.joy - 2.2) / 0.6).clamp(0.0, 1.0)
    }
}

/// How far a place is from a box, and the way there (both in the box's axes).
fn from_box(p: [f32; 3], least: [f32; 3], most: [f32; 3]) -> (f32, [f32; 3]) {
    let d: [f32; 3] = std::array::from_fn(|i| p[i].clamp(least[i], most[i]) - p[i]);
    ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt(), d)
}

/// How much something `far` metres from the lips is at the mouth. `before`: how much of the way there is
/// straight ahead (a phone at the ear is beside her mouth, not before it).
fn at_mouth(far: f32, before: f32) -> f32 {
    let near = 1.0 - ((far - 0.022) / 0.075).clamp(0.0, 1.0);
    let front = if far < 0.015 { 1.0 } else { ((before / far - 0.2) / 0.35).clamp(0.0, 1.0) };
    near * near * (3.0 - 2.0 * near) * front
}

struct State {
    ears: Ears,
    fright: Fright,
    damp: Damp,
    meal: Meal,
    last: u64,
    frame: u32,
    health: i32,
    rain: f32,
    /// Sizes of the last few things she held: model, least and most corner.
    sizes: Vec<(u64, [f32; 3], [f32; 3])>,
    said: [u32; 4],
    /// How often she has started up out of her sleep, and seconds her eyes stay open for it.
    jerks: u32,
    woke: f32,
    /// What asking costs: microseconds in all, the most at once, and how often.
    cost: [u64; 3],
}

impl State {
    const NEW: State = State { ears: Ears::NEW, fright: Fright::NEW, damp: Damp::NEW, meal: Meal::NEW, last: 0, frame: 0, health: 0, rain: 0.0, sizes: Vec::new(), said: [0; 4], jerks: 0, woke: 0.0, cost: [0; 3] };
}

/// What all that comes to, for `style`: the tail's mood.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Says {
    Nothing,
    Afraid,
    Pleased,
    Shakes,
    Soaked,
}
static SAYS: Mutex<Says> = Mutex::new(Says::Nothing);

pub fn says() -> Says {
    *SAYS.lock().unwrap_or_else(|e| e.into_inner())
}

// ------------------------------------------------------------------------------------------- the game

/// Whether something moves fast on wheels within `far` metres: no place to sit down.
pub fn hurried(far: f64) -> bool {
    let s = SCENE.lock().unwrap_or_else(|e| e.into_inner());
    s.near.iter().any(|n| n.vehicle && n.speed > 2.0 && (n.at[0] - s.at[0]).hypot(n.at[1] - s.at[1]) < far + 1.5 * n.speed as f64)
}

/// Every frame of the mod: who and what is about her. `ped`: who wears the model.
pub fn tick(g: &Game<'_>, ped: Option<&Ped<'_>>) {
    let mut s = SCENE.lock().unwrap_or_else(|e| e.into_inner());
    s.her = ped.filter(|p| p.is_alive()).and_then(|p| p.entity().handle().ok()).map(|h| h.0);
    let Some(me) = ped.filter(|_| s.her.is_some()) else {
        s.near.clear();
        return;
    };
    let (Ok(at), Ok([_, f, _])) = (me.position(), me.entity().basis()) else { return };
    s.at = [at.x as f64, at.y as f64, at.z as f64];
    s.ahead = [f.x, f.y];
    s.health = me.health().unwrap_or(0);
    let now = viper_rt::sys::now_us() as u64;
    if now.saturating_sub(s.looked) < 200_000 || !ON.load(Relaxed) {
        return;
    }
    s.looked = now;
    let w = g.weather_state();
    s.sky = (w.from, w.to, w.blend);
    let vehicle = me.vehicle().ok().flatten();
    s.inside = me.entity().interior().ok().flatten().is_some() || (vehicle.is_some() && !viper::skin_slots::RIDE.load(Relaxed));
    let own = vehicle.as_ref().and_then(|v| v.entity().handle().ok()).map(|h| h.0);
    let mut near: Vec<(f32, Near)> = Vec::new();
    let mut add = |e: viper::Entity<'_>, vehicle: bool| {
        let (Ok(h), Ok(p)) = (e.handle(), e.position()) else { return };
        if Some(h.0) != s.her && Some(h.0) != own {
            let loud = s.near.iter().find(|n| n.handle == h.0).map_or(0.0, |n| n.loud);
            near.push(((p - at).length(), Near { handle: h.0, vehicle, at: [p.x as f64, p.y as f64, p.z as f64 + if vehicle { 0.0 } else { 0.6 }], speed: e.speed().unwrap_or(0.0), loud }));
        }
    };
    for p in g.peds_near(at, 60.0) {
        add(p.entity(), false);
    }
    for v in g.nearby_vehicles(45.0).unwrap_or_default() {
        add(v.entity(), true);
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.truncate(28);
    s.near = near.into_iter().map(|n| n.1).collect();
}

/// The same, on the game's script thread. `held`: what is in her hands.
pub fn ask(host: &Host, held: [Option<[u64; 2]>; 2]) {
    let mut scene = SCENE.lock().unwrap_or_else(|e| e.into_inner());
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let (scene, st) = (&mut *scene, &mut *state);
    let now = viper_rt::sys::now_us() as u64;
    let dt = (now.saturating_sub(std::mem::replace(&mut st.last, now)) as f32 * 1e-6).min(0.1);
    let Some(her) = scene.her else {
        *SENSES.lock() = Senses::default();
        viper::skin_slots::AT_MOUTH.store(0, Relaxed);
        face_morph::RELISH.store(0, Relaxed);
        *SAYS.lock().unwrap_or_else(|e| e.into_inner()) = Says::Nothing;
        crate::temper::ask(host, false);
        (st.fright, st.damp, st.meal, st.health) = (Fright::NEW, Damp::NEW, Meal::NEW, 0);
        return;
    };
    st.frame = st.frame.wrapping_add(1);
    let frame = st.frame;
    // SAFETY: on the script thread; what each function takes is written beside its hash.
    let ask = |hash: u64, args: &[u64]| unsafe { host.natives().call::<1>(hash, args) }.map_or(0, |r| r[0]);
    let yes = |hash: u64, h: [u64; 2]| engine::entity_from_script_handle(h) != 0 && ask(hash, &h) & 0xff != 0;

    // ---- noises and frights
    let (mut noises, mut scare, mut bang) = (Vec::new(), 0.0f32, false);
    if ON.load(Relaxed) {
        for (i, n) in scene.near.iter_mut().enumerate() {
            let d = ((n.at[0] - scene.at[0]).powi(2) + (n.at[1] - scene.at[1]).powi(2) + (n.at[2] - scene.at[2]).powi(2)).sqrt() as f32;
            // (Shots last a frame; the rest is asked in turn.)
            let turn = (frame as usize + i) % 6 == 0;
            let mut shot = false;
            if !n.vehicle {
                shot = yes(SHOOTING, n.handle);
                if turn {
                    n.loud = if d < 18.0 && yes(SPEAKING, n.handle) { 0.6 } else if n.speed > 3.0 { 0.3 } else { 0.0 };
                }
            } else if turn {
                n.loud = if yes(SIREN, n.handle) { 2.4 } else if yes(ALARM, n.handle) { 1.6 } else if n.speed > 1.5 { (0.25 + n.speed * 0.05).min(1.4) } else { 0.0 };
            }
            if shot {
                n.loud = 3.0;
                scare = scare.max(1.0 - d / 75.0);
            }
            if n.loud > 0.0 {
                noises.push(Noise { id: n.handle[0] ^ n.handle[1].rotate_left(32), at: n.at, loud: n.loud });
            }
        }
        bang = yes(SHOOTING, her);
        let [x, y, z] = scene.at.map(|v| (v as f32).to_bits() as u64);
        let near = |r: f32| ask(EXPLOSION, &[(-1i32) as u32 as u64, x | y << 32, z, r.to_bits() as u64]) & 0xff != 0;
        if near(70.0) {
            scare = scare.max(if near(30.0) { 1.0 } else { 0.7 });
        }
        if st.health - scene.health >= 4 && st.health > 0 {
            scare = scare.max((0.35 + (st.health - scene.health) as f32 / 60.0).min(1.0));
        }
    }
    st.health = scene.health;
    st.fright.step(scare, bang, dt);
    // ---- beer, boredom and food nearby
    // (What would wake her.)
    let stir = scare > 0.0 || bang || noises.iter().any(|n| {
        let d = ((n.at[0] - scene.at[0]).powi(2) + (n.at[1] - scene.at[1]).powi(2) + (n.at[2] - scene.at[2]).powi(2)).sqrt() as f32;
        n.loud / (1.0 + d / 5.0) > 0.38
    });
    let mood = crate::temper::ask(host, stir);
    let jerks = viper::sitting::JERKS.load(Relaxed);
    st.woke = if std::mem::replace(&mut st.jerks, jerks) != jerks { 1.8 } else { (st.woke - dt).max(0.0) };
    let dozes = mood.sits == Some(crate::temper::Sits::Dozes);
    if let (true, Some(at)) = (ON.load(Relaxed), mood.smell) {
        noises.push(Noise { id: mood.id, at, loud: 2.0 });
    }
    let heard = st.ears.step(&noises, scene.at, scene.ahead, dt);

    // ---- rain and water
    if frame % 15 == 0 {
        let rain = f32::from_bits(ask(RAIN, &[]) as u32);
        let open = rain > 0.02 && !scene.inside && crate::shape::open_sky(host, her);
        st.rain = if rain.is_finite() && open { rain.clamp(0.0, 1.0) } else { 0.0 };
        if frame % 300 == 0 {
            let puddles = f32::from_bits(ask(PUDDLES, &[]) as u32);
            viper::dlog!("senses: rain {rain:.2}, puddles {puddles:.2}, sky {:x?}, {}; she is {:.2} wet", scene.sky, if scene.inside { "she is inside" } else if open { "on her" } else { "something is over her" }, st.damp.much);
        }
    }
    let deep = f32::from_bits(ask(UNDER_WATER, &her) as u32);
    st.damp.step(st.rain, if deep.is_finite() { deep.clamp(0.0, 1.0) } else { 0.0 }, dt);

    // ---- food
    let (mut near, mut food) = (0.0f32, false);
    if SIPS.load(Relaxed) {
        for h in held.into_iter().flatten() {
            let Some((far, before, size)) = lips_to(host, her, h, &mut st.sizes) else { continue };
            let much = at_mouth(far, before);
            if much > near {
                // (A cigarette is thin; there is nothing to enjoy about that.)
                let mut s = size;
                s.sort_by(f32::total_cmp);
                (near, food) = (much, s[1] > 0.022);
            }
            if frame % 30 == 0 && far < 0.3 {
                viper::dlog!("senses: what she holds is {far:.3} m from her lips, {before:.3} ahead, {size:.2?} big: {much:.2}");
            }
        }
    }
    st.meal.step(near, food, dt);
    viper::skin_slots::AT_MOUTH.store((near * 1000.0) as u32, Relaxed);
    face_morph::RELISH.store((st.meal.relish().max(if ON.load(Relaxed) { 0.7 * mood.smiles } else { 0.0 }) * 1000.0) as u32, Relaxed);

    let on = ON.load(Relaxed);
    let force = |i: usize, v: f32| match FORCED[i].load(Relaxed) {
        u32::MAX => if on { v } else { 0.0 },
        bits => f32::from_bits(bits),
    };
    let heard = match FORCED[3].load(Relaxed) {
        u32::MAX => heard,
        bits => {
            let (s, c) = f32::from_bits(bits).to_radians().sin_cos();
            let [x, y] = scene.ahead;
            [Some([scene.at[0] + (5.0 * (x * c - y * s)) as f64, scene.at[1] + (5.0 * (y * c + x * s)) as f64, scene.at[2] + 0.6]); 2]
        }
    };
    let feel = Senses { heard, flat: force(0, st.fright.flat().max(mood.droop * if dozes { 0.36 } else { 0.24 })), puff: force(1, st.fright.puff()), wet: force(2, st.damp.much) };
    *SENSES.lock() = feel;
    let says = if st.fright.much > 0.45 {
        Says::Afraid
    } else if st.damp.shake > 0.0 {
        Says::Shakes
    } else if st.meal.wags() || mood.pleased {
        Says::Pleased
    } else if feel.wet > 0.55 {
        Says::Soaked
    } else {
        Says::Nothing
    };
    *SAYS.lock().unwrap_or_else(|e| e.into_inner()) = if on || says == Says::Pleased { says } else { Says::Nothing };
    // Startled, or the face to her gesture. (One she makes by herself doesn't change a face chosen in the menu.)
    let makes = viper::skin_slots::MAKES.load(Relaxed);
    let asked = makes & viper::skin_slots::ASKED != 0;
    let gesture = (makes & 0xffff != 0 && (asked || face_morph::shown().id == face_morph::EXPRESSIONS[0].id))
        .then(|| viper::skin_slots::GESTURES.lock().get((makes & 0xffff) as usize - 1).map_or(0, |g| face_morph::place_of(&g.1)));
    // (A few beers show on it as long as they last, unless a face was chosen.)
    let tipsy = if mood.tipsy > 0.4 && face_morph::shown().id == face_morph::EXPRESSIONS[0].id { face_morph::place_of("tipsy") } else { 0 };
    let tipsy = match mood.sits {
        // (Started up out of a dream: awake for a moment.)
        Some(crate::temper::Sits::Dozes) if st.woke > 0.0 => 0,
        Some(crate::temper::Sits::Dozes) => face_morph::place_of("asleep"),
        Some(crate::temper::Sits::Grooms) if tipsy == 0 && face_morph::shown().id == face_morph::EXPRESSIONS[0].id => face_morph::place_of("gentle"),
        _ => tipsy,
    };
    face_morph::MOMENT.store(if on && st.fright.startled() { face_morph::place_of("surprised") } else { gesture.filter(|&g| g != 0).unwrap_or(tipsy) }, Relaxed);
    let said = [st.ears.on[0].is_some() as u32 | (st.ears.on[1].is_some() as u32) << 1 | ((st.ears.on[0] != st.ears.on[1]) as u32) << 2, (feel.flat * 4.0) as u32 | ((feel.puff * 4.0) as u32) << 8, (feel.wet * 7.9) as u32, says as u32];
    if said != st.said {
        st.said = said;
        viper::dlog!("senses: {} noises, ears on {:?}, flat {:.2}, fur {:.2}, wet {:.2} (rain {:.2}, water {deep:.2}), {says:?}", noises.len(), st.ears.on, feel.flat, feel.puff, feel.wet, st.rain);
    }
    let took = (viper_rt::sys::now_us() as u64).saturating_sub(now);
    st.cost = [st.cost[0] + took, st.cost[1].max(took), st.cost[2] + 1];
    if st.cost[2] >= 1200 {
        viper::dlog!("senses: {:.1} us a frame, at most {}, {} about her", st.cost[0] as f32 / st.cost[2] as f32, st.cost[1], scene.near.len());
        st.cost = [0; 3];
    }
}

/// How far what she holds is from her lips, how much of that is straight ahead, and how big it is.
fn lips_to(host: &Host, her: [u64; 2], thing: [u64; 2], sizes: &mut Vec<(u64, [f32; 3], [f32; 3])>) -> Option<(f32, f32, [f32; 3])> {
    use viper::facial::{bones, quat_rotate_vec3};
    let (me, it) = (engine::entity_from_script_handle(her), engine::entity_from_script_handle(thing));
    if me == 0 || it == 0 {
        return None;
    }
    // SAFETY: the game just resolved both handles to live entities.
    let (model, a, [ar, af, au], b, [br, bf, bu]) = unsafe { (engine::model_of(it), engine::position_fine(me), engine::basis(me), engine::position_fine(it), engine::basis(it)) };
    let skel = viper::skin_slots::skeleton_of(me)?;
    let bone = |id: u32| viper::native_mesh::skeleton_bone_index(skel, id).filter(|&i| i >= 0).map(|i| i as usize);
    let posed = viper::bone_rig::posed_objects(skel, &[bone(bones::LIP_UPPER_MIDDLE)?, bone(bones::LIP_LOWER_MIDDLE)?, bone(bones::HEAD)?])?;
    let lips: [f32; 3] = std::array::from_fn(|i| 0.5 * (posed[0].0[i] + posed[1].0[i]));
    // (The head bone's own axes: x up, y forward.)
    let ahead = quat_rotate_vec3(posed[2].1, [0.0, 1.0, 0.0]);
    let world = |v: [f32; 3]| ar * v[0] + af * v[1] + au * v[2];
    let (l, f) = (world(lips), world(ahead));
    let d = viper::Vec3::new((a[0] - b[0]) as f32 + l.x, (a[1] - b[1]) as f32 + l.y, (a[2] - b[2]) as f32 + l.z);
    let dot = |a: viper::Vec3, b: viper::Vec3| a.x * b.x + a.y * b.y + a.z * b.z;
    let p = [dot(d, br), dot(d, bf), dot(d, bu)];
    if !sizes.iter().any(|s| s.0 == model) {
        // (Two vectors; the buffers are big enough for any layout of one.)
        #[repr(align(16))]
        struct Room([f32; 8]);
        let (mut least, mut most) = (Room([0.0; 8]), Room([0.0; 8]));
        // SAFETY: on the script thread; the function writes a vector into each buffer and keeps neither.
        unsafe { host.natives().call_void(SIZE, &[model, least.0.as_mut_ptr() as u64, most.0.as_mut_ptr() as u64]) };
        let (lo, hi) = ([least.0[0], least.0[1], least.0[2]], [most.0[0], most.0[1], most.0[2]]);
        let good = (0..3).all(|i| lo[i].is_finite() && hi[i].is_finite() && hi[i] > lo[i] && hi[i] - lo[i] < 1.5);
        viper::dlog!("senses: she holds {model:#x}, from {lo:.3?} to {hi:.3?}{}", if good { "" } else { ": not usable" });
        if sizes.len() > 15 {
            sizes.remove(0);
        }
        // (Without a size: a small thing about its middle.)
        sizes.push(if good { (model, lo, hi) } else { (model, [-0.03; 3], [0.03; 3]) });
    }
    let (_, lo, hi) = *sizes.iter().find(|s| s.0 == model)?;
    let (far, way) = from_box(p, lo, hi);
    let way = br * way[0] + bf * way[1] + bu * way[2];
    far.is_finite().then_some((far, dot(way, f), std::array::from_fn(|i| hi[i] - lo[i])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(id: u64, x: f64, y: f64, loud: f32) -> Noise {
        Noise { id, at: [x, y, 0.0], loud }
    }

    #[test]
    fn she_turns_to_the_louder_noise_and_tires_of_it() {
        let mut e = Ears::NEW;
        let n = [noise(1, -4.0, 0.0, 0.6), noise(2, 6.0, 0.0, 0.5)];
        let mut seen = Vec::new();
        for _ in 0..1200 {
            let to = e.step(&n, [0.0; 3], [0.0, 1.0], 1.0 / 60.0);
            if seen.last() != Some(&to) {
                seen.push(to);
            }
        }
        // First the voice at her left, her right ear on the other one; and in twenty seconds it changes.
        let first = seen.iter().find(|s| s[0].is_some()).unwrap();
        assert_eq!(first[0], Some(n[0].at));
        assert!(seen.len() > 2 && seen.len() < 9, "{seen:?}");
    }

    #[test]
    fn one_noise_gets_both_ears_and_a_faint_one_none() {
        let mut e = Ears::NEW;
        let run = |e: &mut Ears, n: &[Noise]| (0..60).map(|_| e.step(n, [0.0; 3], [0.0, 1.0], 1.0 / 60.0)).last().unwrap();
        assert_eq!(run(&mut e, &[noise(1, 3.0, 3.0, 1.0)]), [Some([3.0, 3.0, 0.0]); 2]);
        let mut e = Ears::NEW;
        assert_eq!(run(&mut e, &[noise(1, 60.0, 30.0, 0.6)]), [None; 2]);
    }

    #[test]
    fn a_shot_frightens_at_once_and_wears_off_but_her_own_only_hurts_her_ears() {
        let mut f = Fright::NEW;
        f.step(0.8, false, 0.016);
        assert!(f.puff() > 0.95 && f.flat() > 0.95 && f.startled());
        (0..60).for_each(|_| f.step(0.0, false, 0.016));
        assert!(!f.startled() && f.puff() > 0.95);
        (0..600).for_each(|_| f.step(0.0, false, 0.016));
        assert!(f.puff() == 0.0 && f.flat() == 0.0);
        f.step(0.0, true, 0.016);
        assert!(f.puff() == 0.0 && f.flat() > 0.8 && !f.startled());
    }

    #[test]
    fn water_soaks_her_quickly_rain_slowly_and_she_shakes_it_off() {
        let mut d = Damp::NEW;
        (0..180).for_each(|_| d.step(0.0, 0.8, 0.016));
        assert!(d.much > 0.95 && d.shake == 0.0);
        d.step(0.0, 0.0, 0.016);
        assert!(d.shake > 2.0);
        (0..60 * 60).for_each(|_| d.step(0.0, 0.0, 0.016));
        assert!(d.much < 0.05 && d.shake == 0.0);
        (0..60 * 8).for_each(|_| d.step(0.8, 0.0, 0.016));
        assert!(d.much > 0.15 && d.much < 0.5, "{}", d.much);
    }

    #[test]
    fn a_can_at_the_lips_counts_and_a_phone_at_the_ear_does_not() {
        assert!(at_mouth(0.0, 0.0) == 1.0 && at_mouth(0.02, 0.018) > 0.95);
        // Held up before her face to look at.
        assert!(at_mouth(0.11, 0.10) == 0.0);
        // Beside her mouth.
        assert!(at_mouth(0.04, -0.01) == 0.0);
        let (far, way) = from_box([0.0, -0.10, 0.02], [-0.03, -0.03, 0.0], [0.03, 0.03, 0.15]);
        assert!((far - 0.07).abs() < 1e-5 && way[1] > 0.069);
        let mut m = Meal::NEW;
        (0..60).for_each(|_| m.step(1.0, true, 0.016));
        assert!(m.wags() && m.relish() == 0.0);
        m.step(0.0, true, 0.016);
        assert!(m.wags() && m.relish() == 1.0);
        (0..400).for_each(|_| m.step(0.0, true, 0.016));
        assert!(!m.wags());
    }
}
