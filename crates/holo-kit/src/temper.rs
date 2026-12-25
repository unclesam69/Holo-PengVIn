//! Moods that come with time: a few beers, nothing to do, late nights and the smell of food. Everything here only shows
//! on her, but for one thing: left standing long enough she sits down on the ground, by the game's own way
//! of doing that, and gets up at the first touch of the controls (toml `sits`).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::Mutex;

use pengvin_mod::Host;
use viper::skin_slots::{DRUNK, GESTURES, MAKES, WISH};
use viper::{controls, face_morph, sitting, Game, Ped};

use crate::{food, sounds};

/// toml `tipsy`, `bored`, `sits`, `food`, `grooms`, `sleepy`.
pub static TIPSY: AtomicBool = AtomicBool::new(true);
pub static BORED: AtomicBool = AtomicBool::new(true);
pub static SITS: AtomicBool = AtomicBool::new(true);
pub static FOOD: AtomicBool = AtomicBool::new(true);
pub static GROOMS: AtomicBool = AtomicBool::new(true);
pub static SLEEPY: AtomicBool = AtomicBool::new(true);
/// Whether there is a tail to look after.
pub static TAILED: AtomicBool = AtomicBool::new(true);
/// toml `debug_temper` (test): how tipsy she is, how many times faster she gets bored, and what hour it is, as
/// bits of f32, `u32::MAX` for as it comes.
pub static FORCED: [AtomicU32; 3] = [const { AtomicU32::new(u32::MAX) }; 3];

const DRUNKNESS: u64 = 0xB965_4297_9048_9BBD; // _GET_PED_DRUNKNESS
const HOURS: u64 = 0x3D4E_6E66_37D3_0DF7; // GET_CLOCK_HOURS
const TALKS: u64 = 0xD099_E30A_E133_8986; // IS_SCRIPTED_CONVERSATION_PLAYING
const SCENARIO: u64 = 0xEDD6_EAB0_ADB4_ABC9; // TASK_START_SCENARIO_IN_PLACE_HASH
const HAS_TASK: u64 = 0x3786_3328_D6A1_C331; // PED_HAS_USE_SCENARIO_TASK (IS_PED_USING_ANY_SCENARIO says so only once she is down: up to 9 s later)
const CLEAR: u64 = 0xE950_0D32_1E10_C3ED; // CLEAR_PED_TASKS
/// The game's own way of sitting on the ground, bored. (Its plain one, 0x889397D6, now and then is one for a ledge:
/// she sat in the air, her legs in the ground.)
const SIT_GROUND: u64 = 0x1C9D_E9F9;

type At = [f64; 3];

// ------------------------------------------------------------------------------------------- the rules

/// How tipsy she is: it comes over a few seconds and takes its time to go.
#[derive(Clone, Copy, Debug)]
pub struct Tipsy {
    pub much: f32,
    /// Until she giggles about nothing, s.
    giggle: f32,
}

impl Tipsy {
    pub const NEW: Tipsy = Tipsy { much: 0.0, giggle: 9.0 };

    /// `drunk`: what the game says, 0 .. 1. Whether she giggles now (`free`: she could).
    pub fn step(&mut self, drunk: f32, free: bool, luck: f32, dt: f32) -> bool {
        let to = if drunk.is_finite() { drunk.clamp(0.0, 1.0) } else { 0.0 };
        self.much += (to - self.much) * (1.0 - (-dt / if to > self.much { 3.0 } else { 9.0 }).exp());
        if to == 0.0 && self.much < 0.01 {
            self.much = 0.0;
        }
        if self.much < 0.35 || !free {
            self.giggle = self.giggle.max(3.0);
            return false;
        }
        self.giggle -= dt * self.much;
        let now = self.giggle <= 0.0;
        if now {
            self.giggle = 10.0 + 14.0 * luck;
        }
        now
    }
    /// The cheeks are the first to show it. (The marks on them come through the skin from the half of `BLUSH` on.)
    pub fn blush(&self) -> f32 {
        let b = ((self.much - 0.05) / 0.4).clamp(0.0, 1.0);
        if b > 0.0 { 0.55 + 0.45 * b } else { 0.0 }
    }
}

/// What someone does who has nothing to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Does {
    Nothing,
    /// One of the quiet gestures, counted through.
    Fidgets(u32),
    SitsDown,
    GetsUp,
}

/// Seconds of nothing at all: the first yawn, how long until the next thing, and when she sits down.
const YAWN: f32 = 40.0;
const NEXT: f32 = 22.0;
const SIT: f32 = 92.0;
/// How long the game may take to begin with it.
const SEATED: f32 = 3.0;
/// Sitting in the air: when that is certain, and how long she isn't asked to sit again, s.
const DOWN: f32 = 6.0;
const NOT_AGAIN: f32 = 600.0;

#[derive(Clone, Copy, Debug)]
pub struct Bored {
    still: f32,
    did: u32,
    /// Seconds since she was told to sit down; None while she stands.
    pub sits: Option<f32>,
    /// Seconds until she may.
    wait: f32,
}

/// What is so now: she stands about with empty hands; it is quiet enough to sit down; a control was
/// touched; the game has her in a pose of its own.
#[derive(Clone, Copy, Debug, Default)]
pub struct Now {
    pub free: bool,
    pub quiet: bool,
    pub touched: bool,
    pub posed: bool,
    /// Her hips are as high as when she stands.
    pub high: bool,
}

impl Bored {
    pub const NEW: Bored = Bored { still: 0.0, did: 0, sits: None, wait: 0.0 };

    pub fn step(&mut self, now: Now, dt: f32) -> Does {
        self.wait = (self.wait - dt).max(0.0);
        let fresh = Bored { wait: self.wait, ..Bored::NEW };
        if let Some(t) = &mut self.sits {
            *t += dt;
            let over = *t > SEATED && !now.posed;
            let air = *t > DOWN && now.posed && now.high;
            if over || air || now.touched || !now.quiet {
                *self = if air { Bored { wait: NOT_AGAIN, ..Bored::NEW } } else { fresh };
                // (Something else has taken her over: nothing to end.)
                return if over { Does::Nothing } else { Does::GetsUp };
            }
            return Does::Nothing;
        }
        if now.touched || !now.free {
            *self = fresh;
            return Does::Nothing;
        }
        self.still += dt;
        if self.still >= SIT && now.quiet && self.wait <= 0.0 {
            self.sits = Some(0.0);
            return Does::SitsDown;
        }
        if self.still >= YAWN + NEXT * self.did as f32 {
            self.did += 1;
            return Does::Fidgets(self.did - 1);
        }
        Does::Nothing
    }
}

/// How late it is for her, by the game's clock: 0 by day, from ten in the evening on more and more, 1 from one until five.
pub fn late(hour: f32) -> f32 {
    if !hour.is_finite() {
        return 0.0;
    }
    let h = hour.rem_euclid(24.0);
    let h = if h < 12.0 { h + 24.0 } else { h };
    ((h - 21.5) / 3.5).min((31.0 - h) / 2.0).clamp(0.0, 1.0)
}

/// What she does while she sits there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sits {
    Rests,
    /// Her tail.
    Grooms,
    Dozes,
}

/// Until she has settled down, s; how long she grooms and rests in turn (and up to how much longer).
const SETTLED: f32 = 11.0;
const GROOM: (f32, f32) = (32.0, 26.0);
const PAUSE: (f32, f32) = (24.0, 24.0);
/// At night: a short look after her tail, then she nods off; woken, this long until she does again.
const BEFORE_BED: f32 = 16.0;
const AWAKE: (f32, f32) = (14.0, 12.0);

#[derive(Clone, Copy, Debug)]
pub struct Rest {
    does: Sits,
    /// How long this and what is to come after it goes on, s.
    left: f32,
    sat: bool,
}

impl Rest {
    pub const NEW: Rest = Rest { does: Sits::Rests, left: 0.0, sat: false };

    /// `sits`: how long already; `late` as above; `stir`: something loud enough to wake her.
    pub fn step(&mut self, sits: Option<f32>, late: f32, grooms: bool, stir: bool, luck: f32, dt: f32) -> Sits {
        if sits.is_none_or(|t| t < SETTLED) {
            *self = Rest::NEW;
            return Sits::Rests;
        }
        let long = |r: (f32, f32)| r.0 + r.1 * luck;
        let night = late > 0.6;
        self.left -= dt;
        if stir && self.does == Sits::Dozes {
            (self.does, self.left) = (Sits::Rests, long(AWAKE));
        } else if self.does == Sits::Dozes && !night {
            (self.does, self.left) = (Sits::Rests, long(PAUSE));
        } else if self.left <= 0.0 && self.does != Sits::Dozes {
            (self.does, self.left) = match self.does {
                Sits::Rests if grooms && !(night && self.sat) => (Sits::Grooms, if night { BEFORE_BED } else { long(GROOM) }),
                _ if night => (Sits::Dozes, 0.0),
                _ => (Sits::Rests, long(PAUSE)),
            };
            self.sat = true;
        }
        self.does
    }
}

/// Something that smells of food: which, where, and how far off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Smell {
    pub id: u64,
    pub at: At,
}

/// She notices food once; the same again only after a while.
#[derive(Clone, Debug)]
pub struct Nose {
    known: Vec<(u64, f32)>,
    pub joy: f32,
    pub at: Option<Smell>,
}

/// How long she is pleased about it, and until the same place is news again, s.
const JOY: f32 = 8.0;
const NEWS: f32 = 240.0;

impl Nose {
    pub const NEW: Nose = Nose { known: Vec::new(), joy: 0.0, at: None };

    /// `smells`: what is near enough right now, the nearest first.
    pub fn step(&mut self, smells: &[Smell], dt: f32) {
        self.joy = (self.joy - dt).max(0.0);
        for k in &mut self.known {
            k.1 += dt;
        }
        self.known.retain(|k| k.1 < NEWS);
        let mut new = None;
        for s in smells {
            match self.known.iter_mut().find(|k| k.0 == s.id) {
                // (Standing beside it all the while it doesn't become news.)
                Some(k) => k.1 = 0.0,
                None => {
                    self.known.push((s.id, 0.0));
                    new = new.or(Some(*s));
                }
            }
        }
        if let Some(s) = new {
            // (One table after the other isn't a new joy each time.)
            if self.joy < JOY - 5.0 {
                self.joy = JOY;
                self.at = Some(s);
            }
        }
        if self.joy <= 0.0 {
            self.at = None;
        }
    }
    /// How much of it her face shows.
    pub fn smiles(&self) -> f32 {
        ((self.joy - (JOY - 3.5)) / 0.6).clamp(0.0, 1.0)
    }
}

// ------------------------------------------------------------------------------------------- the game

struct Scene {
    her: Option<[u64; 2]>,
    now: Now,
    smells: Vec<Smell>,
    looked: u64,
    at: At,
}
static SCENE: Mutex<Scene> = Mutex::new(Scene { her: None, now: Now { free: false, quiet: false, touched: false, posed: false, high: false }, smells: Vec::new(), looked: 0, at: [0.0; 3] });

struct State {
    tipsy: Tipsy,
    bored: Bored,
    nose: Nose,
    last: u64,
    frame: u32,
    drunk: f32,
    talks: bool,
    /// The game says she is at it: sitting down, sitting, getting up.
    task: bool,
    rest: Rest,
    hour: f32,
    /// She has come down on the ground.
    down: bool,
    /// How sleepy she is, and seconds since she was last kept busy.
    tired: f32,
    calm: f32,
    luck: u32,
    said: [u32; 3],
}
static STATE: Mutex<State> = Mutex::new(State { tipsy: Tipsy::NEW, bored: Bored::NEW, nose: Nose::NEW, last: 0, frame: 0, drunk: 0.0, talks: false, task: false, rest: Rest::NEW, hour: 12.0, down: false, tired: 0.0, calm: 0.0, luck: 0x51F1_5E2D, said: [0; 3] });

/// What her ears and tail are told of all that.
#[derive(Clone, Copy, Debug, Default)]
pub struct Shows {
    pub smell: Option<At>,
    pub id: u64,
    pub pleased: bool,
    pub smiles: f32,
    pub tipsy: f32,
    /// 0 .. 1: her ears hang, for sleepiness.
    pub droop: f32,
    pub sits: Option<Sits>,
}

/// Every frame of the mod. `free`: she shows her own way of standing, hands empty; `posed`: the game has her in
/// a scenario; `quiet`: nothing about that one gets up for.
pub fn tick(g: &Game<'_>, ped: Option<&Ped<'_>>, free: bool, posed: bool, quiet: bool) {
    let mut s = SCENE.lock().unwrap_or_else(|e| e.into_inner());
    s.her = ped.filter(|p| p.is_alive()).and_then(|p| p.entity().handle().ok()).map(|h| h.0);
    let Some(me) = ped.filter(|_| s.her.is_some()) else {
        (s.now, s.smells) = (Now::default(), Vec::new());
        return;
    };
    use controls::*;
    let pushed = [MOVE_LR, MOVE_UD].iter().any(|&c| value(g, c).abs() > 0.25);
    let touched = pushed || [JUMP, ATTACK, AIM, DUCK, COVER, ENTER, CONTEXT, PHONE, RELOAD].iter().any(|&c| pressed(g, c));
    let moves = me.entity().speed().unwrap_or(0.0) > 0.4;
    let wanted = g.player().and_then(|p| p.wanted_level()).unwrap_or(0) > 0;
    // (From the middle of her standing: about 0.1 below it, on the ground 0.85.)
    let high = viper::bone_rig::posed_objects(viper::native_mesh::ped_skeleton(me), &[0]).and_then(|v| v.first().map(|h| h.0[2])).is_some_and(|z| z > -0.55);
    s.now = Now { free: free && !moves, quiet: quiet && !wanted, touched, posed, high };

    let Ok(at) = me.position() else { return };
    s.at = [at.x as f64, at.y as f64, at.z as f64];
    let now = viper_rt::sys::now_us() as u64;
    if now.saturating_sub(s.looked) < 700_000 {
        return;
    }
    s.looked = now;
    let mut near: Vec<(f32, Smell)> = Vec::new();
    // (Driving past isn't smelling it.)
    if FOOD.load(Relaxed) && viper::skin_slots::GROUNDED.load(Relaxed) && me.vehicle().ok().flatten().is_none() {
        for &(x, y) in &food::PLACES {
            let d = ((x as f32 - at.x).powi(2) + (y as f32 - at.y).powi(2)).sqrt();
            if d < 20.0 {
                near.push((d, Smell { id: (x as u16 as u64) << 16 | y as u16 as u64, at: [x as f64, y as f64, s.at[2] + 0.4] }));
            }
        }
        let mut add = |e: viper::Entity<'_>| {
            if let Ok(p) = e.position() {
                near.push(((p - at).length(), Smell { id: e.address() as u64, at: [p.x as f64, p.y as f64, p.z as f64 + 0.3] }));
            }
        };
        for o in g.objects_near(at, 7.0) {
            if o.entity().model().is_ok_and(|m| food::THINGS.iter().any(|t| t.0 == m.hash())) {
                add(o.entity());
            }
        }
        for v in g.nearby_vehicles(14.0).unwrap_or_default() {
            if v.entity().model().is_ok_and(|m| food::VANS.contains(&m.hash())) {
                add(v.entity());
            }
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    s.smells = near.into_iter().map(|n| n.1).collect();
}

/// Has her make the gesture of that name, if the movement file has it.
fn makes(name: &str) -> bool {
    let nth = GESTURES.lock().iter().position(|n| n.0.starts_with(name));
    if let Some(i) = nth {
        WISH.store(i as u32 + 1, Relaxed);
    }
    nth.is_some()
}

/// The same, on the game's script thread. `stir`: a noise that would wake anybody.
pub fn ask(host: &Host, stir: bool) -> Shows {
    let scene = SCENE.lock().unwrap_or_else(|e| e.into_inner());
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let st = &mut *state;
    let now = viper_rt::sys::now_us() as u64;
    let dt = (now.saturating_sub(std::mem::replace(&mut st.last, now)) as f32 * 1e-6).min(0.1);
    let Some(her) = scene.her else {
        DRUNK.store(0, Relaxed);
        face_morph::BLUSH.store(0, Relaxed);
        sitting::GROOM.store(0, Relaxed);
        sitting::DOZE.store(0, Relaxed);
        (st.tipsy, st.bored, st.drunk) = (Tipsy::NEW, Bored::NEW, 0.0);
        return Shows::default();
    };
    st.frame = st.frame.wrapping_add(1);
    // SAFETY: on the script thread; each takes what its use below gives it.
    let ask = |hash: u64, args: &[u64]| unsafe { host.natives().call::<1>(hash, args) }.map_or(0, |r| r[0]);
    if st.frame % 20 == 0 {
        st.drunk = f32::from_bits(ask(DRUNKNESS, &her) as u32);
        st.talks = ask(TALKS, &[0]) & 0xff != 0;
        st.hour = ask(HOURS, &[]) as i32 as f32 + 0.5;
    }
    st.luck ^= st.luck << 13;
    st.luck ^= st.luck >> 17;
    st.luck ^= st.luck << 5;
    let luck = (st.luck >> 8) as f32 / 16_777_216.0;

    // ---- a few beers
    let forced = |i: usize| match FORCED[i].load(Relaxed) {
        u32::MAX => None,
        bits => Some(f32::from_bits(bits)),
    };
    let drunk = if TIPSY.load(Relaxed) { forced(0).unwrap_or(st.drunk) } else { 0.0 };
    let idle = scene.now.free && MAKES.load(Relaxed) == 0 && !st.talks;
    if st.tipsy.step(drunk, idle, luck, dt) {
        makes("Giggle");
    }
    DRUNK.store((st.tipsy.much * 1000.0) as u32, Relaxed);
    face_morph::BLUSH.store((st.tipsy.blush() * 1000.0) as u32, Relaxed);

    // ---- late at night
    let late = if SLEEPY.load(Relaxed) { late(forced(2).unwrap_or(st.hour)) } else { 0.0 };
    st.calm = if scene.now.touched || !scene.now.quiet { 0.0 } else { (st.calm + dt).min(60.0) };
    let tired = late * (0.35 + 0.65 * (st.calm / 20.0).min(1.0));
    st.tired += (tired - st.tired) * (1.0 - (-dt / if tired > st.tired { 4.0 } else { 0.6 }).exp());

    // ---- nothing to do
    let sits = SITS.load(Relaxed);
    if st.bored.sits.is_some() && st.frame % 5 == 0 {
        st.task = ask(HAS_TASK, &her) & 0xff != 0;
    }
    let so = Now { posed: scene.now.posed || st.task, free: scene.now.free && !st.talks && BORED.load(Relaxed), quiet: scene.now.quiet && sits && !st.talks, ..scene.now };
    let hurry = forced(1).filter(|_| st.bored.sits.is_none()).unwrap_or(1.0) * (1.0 + 0.6 * late);
    match st.bored.step(so, dt * hurry) {
        Does::Nothing => {}
        Does::Fidgets(n) => {
            const QUIET: [&str; 4] = ["Yawn", "Rock from side to side", "Sigh", "Stretch"];
            const NIGHT: [&str; 4] = ["Yawn", "Stretch", "Yawn", "Sigh"];
            let what = if late > 0.4 { NIGHT } else { QUIET }[n as usize % 4];
            let did = makes(what);
            viper::dlog!("temper: nothing to do: {what} ({did})");
        }
        Does::SitsDown => {
            // (Ped, scenario, for ever, with getting there, no given place.)
            ask(SCENARIO, &[her[0], her[1], SIT_GROUND, -1i64 as u64, 1, 0, (-1.0f32).to_bits() as u64, 0]);
            st.task = true;
            viper::dlog!("temper: she sits down");
        }
        Does::GetsUp => {
            ask(CLEAR, &[her[0], her[1], 1, 0]);
            viper::dlog!("temper: she gets up");
        }
    }

    // ---- and once she sits
    let does = st.rest.step(st.bored.sits, late, GROOMS.load(Relaxed) && TAILED.load(Relaxed), stir, luck, dt);
    sitting::GROOM.store(if does == Sits::Grooms { 1000 } else { 0 }, Relaxed);
    sitting::DOZE.store(if does == Sits::Dozes { 1000 } else { 0 }, Relaxed);
    let down = st.bored.sits.is_some() && so.posed && !so.high;
    if down && !std::mem::replace(&mut st.down, down) {
        sounds::play(sounds::Sound::Sit, scene.at, 0.8);
    }
    st.down = down;

    // ---- food
    st.nose.step(&scene.smells, dt);
    let said = [(st.tipsy.much * 4.0) as u32 | ((st.tired * 3.0) as u32) << 8, if st.bored.sits.is_some() { 1 + does as u32 } else { 0 }, st.nose.at.map_or(0, |s| s.id as u32 | 1)];
    if said != st.said {
        st.said = said;
        viper::dlog!("temper: {:.2} tipsy (the game says {:.2}), {:.2} tired, {} ({so:?}), food {:?}", st.tipsy.much, st.drunk, st.tired, ["stands", "sits", "sits and grooms", "sits and dozes"][said[1] as usize % 4], st.nose.at);
    }
    Shows { smell: st.nose.at.map(|s| s.at), id: st.nose.at.map_or(0, |s| s.id), pleased: st.nose.joy > 0.0, smiles: st.nose.smiles(), tipsy: st.tipsy.much, droop: st.tired, sits: st.bored.sits.map(|_| does) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;
    const IDLE: Now = Now { free: true, quiet: true, touched: false, posed: false, high: false };

    #[test]
    fn bored() {
        let mut b = Bored::NEW;
        let mut did = Vec::new();
        for n in 0..(100 * 60) {
            let now = Now { posed: b.sits.is_some_and(|t| t > 0.2), free: b.sits.is_none(), ..IDLE };
            match b.step(now, DT) {
                Does::Nothing => {}
                d => did.push((n / 60, d)),
            }
        }
        assert_eq!(did.iter().map(|d| d.1).collect::<Vec<_>>(), [Does::Fidgets(0), Does::Fidgets(1), Does::Fidgets(2), Does::SitsDown]);
        assert!((39..=41).contains(&did[0].0) && (91..=93).contains(&did[3].0), "{did:?}");
        // At the first touch she gets up, once.
        let posed = Now { free: false, posed: true, ..IDLE };
        assert_eq!(b.step(posed, DT), Does::Nothing);
        assert_eq!(b.step(Now { touched: true, ..posed }, DT), Does::GetsUp);
        assert_eq!(b.step(Now { touched: true, ..posed }, DT), Does::Nothing);
        // Not quiet: she stays on her feet and fidgets on.
        let mut b = Bored::NEW;
        assert!((0..200 * 60).map(|_| b.step(Now { quiet: false, ..IDLE }, DT)).all(|d| d != Does::SitsDown));
        // Trouble: up. Taken over by something else: nothing is cleared.
        let mut b = Bored { sits: Some(20.0), ..Bored::NEW };
        assert_eq!(b.step(Now { quiet: false, ..posed }, DT), Does::GetsUp);
        let mut b = Bored { sits: Some(20.0), ..Bored::NEW };
        assert_eq!(b.step(Now { free: false, ..IDLE }, DT), Does::Nothing);
        assert!(b.sits.is_none());
        // In the air: up at once, and not again for a long while.
        let mut b = Bored { sits: Some(DOWN), ..Bored::NEW };
        assert_eq!(b.step(Now { high: true, ..posed }, DT), Does::GetsUp);
        assert!((0..500 * 60).map(|_| b.step(IDLE, DT)).all(|d| d != Does::SitsDown));
        // Every step starts it over.
        let mut b = Bored::NEW;
        assert!((0..600 * 60).map(|n| b.step(Now { touched: n % 1800 == 0, ..IDLE }, DT)).all(|d| d == Does::Nothing));
    }

    #[test]
    fn night() {
        assert!([7.5, 12.0, 21.0].map(late) == [0.0; 3] && [1.5, 4.0].map(late) == [1.0; 2]);
        assert!(late(23.5) > 0.5 && late(6.0) == 0.5 && late(f32::NAN) == 0.0 && late(-1.0) == late(23.0));
        let run = |late: f32, stir: &dyn Fn(usize) -> bool, grooms: bool| {
            let mut r = Rest::NEW;
            let mut all: Vec<(usize, Sits)> = Vec::new();
            for n in 0..240 * 60 {
                let d = r.step(Some(n as f32 * DT), late, grooms, stir(n), 0.5, DT);
                if all.last().is_none_or(|l| l.1 != d) {
                    all.push((n / 60, d));
                }
            }
            all
        };
        use Sits::*;
        // By day her tail and rest, in turn; nothing before she has settled.
        let day = run(0.0, &|_| false, true);
        assert!(day[0].1 == Rests && day[1] == (11, Grooms) && day[2].1 == Rests && day[3].1 == Grooms && day.iter().all(|d| d.1 != Dozes), "{day:?}");
        assert_eq!(run(0.0, &|_| false, false).len(), 1);
        // At night her tail once, then she sleeps on, until something wakes her; then again.
        let all = run(1.0, &|n| n == 100 * 60, true);
        assert_eq!(all.iter().map(|d| d.1).collect::<Vec<_>>(), [Rests, Grooms, Dozes, Rests, Dozes]);
        assert!(all[2].0 < 30 && all[3].0 == 100 && (113..128).contains(&all[4].0), "{all:?}");
        // Up again: from the beginning.
        let mut r = Rest { does: Dozes, left: 0.0, sat: true };
        assert_eq!(r.step(None, 1.0, true, false, 0.5, DT), Rests);
    }

    #[test]
    fn tipsy() {
        let mut t = Tipsy::NEW;
        assert!((0..60 * 60).all(|_| !t.step(0.0, true, 0.5, DT)) && t.much == 0.0 && t.blush() == 0.0);
        let giggles = (0..60 * 60).filter(|_| t.step(1.0, true, 0.5, DT)).count();
        assert!((2..=6).contains(&giggles), "{giggles}");
        assert!(t.much > 0.99 && t.blush() == 1.0);
        assert!((0..60 * 60).all(|_| !t.step(1.0, false, 0.5, DT)));
        assert!((0..20 * 60).all(|_| !t.step(f32::NAN, false, 0.5, DT)) && t.much < 0.2);
        for _ in 0..60 * 60 {
            t.step(0.0, true, 0.5, DT);
        }
        assert_eq!(t.much, 0.0);
    }

    #[test]
    fn food() {
        let stall = Smell { id: 7, at: [3.0, 0.0, 1.0] };
        let mut n = Nose::NEW;
        n.step(&[stall], DT);
        assert!(n.at == Some(stall) && n.joy > 7.0 && n.smiles() == 1.0);
        // It passes, and standing beside it doesn't bring it back.
        let joys = (0..600 * 60).filter(|_| { n.step(&[stall], DT); n.joy == JOY }).count();
        assert!(joys == 0 && n.at.is_none());
        // Away for long enough it is news again; for a moment it is not.
        (0..60).for_each(|_| n.step(&[], DT));
        n.step(&[stall], DT);
        assert!(n.at.is_none());
        (0..250 * 60).for_each(|_| n.step(&[], DT));
        n.step(&[stall], DT);
        assert!(n.at.is_some());
        // A market: one joy, not twenty.
        let mut n = Nose::NEW;
        let joys = (0..180).filter(|&k| { n.step(&[Smell { id: k / 9, ..stall }], DT); n.joy == JOY }).count();
        assert_eq!(joys, 1);
    }

    #[test]
    fn list() {
        assert!(food::PLACES.iter().all(|p| p.0.abs() < 12000 && p.1.abs() < 12000));
        let mut h: Vec<u64> = food::THINGS.iter().map(|t| t.0).collect();
        h.sort_unstable();
        h.dedup();
        assert_eq!(h.len(), food::THINGS.len());
    }
}
