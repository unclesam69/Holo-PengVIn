//! A character's own way of standing, walking and running (`viper::loco`), and when it may show. It only
//! changes how they are drawn; the game's own pose, aim and footing stay as they are.
//!
//! Whatever the game does that the clips know nothing of (driving, swimming, falling, cutscenes, ...)
//! switches it off, and something in the hands leaves the arms to the game. The layer itself fades.
//!
//! A tail has clips too (`viper::chains::Tails`): which of them suits the face she makes. And whether
//! she sits astride a bike is asked here, for her skirt's sake.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::Mutex;

use pengvin_mod::Host;
use viper::skin_slots::{MOOD, RIDE, STYLE, STYLE_ARMS, STYLE_WEIGHT, TAIL};
use viper::{Game, Ped};

/// toml `own_style`.
pub static ON: AtomicBool = AtomicBool::new(true);
/// The clips' file beside the models (set once, by the character's mod).
static FILE: Mutex<Option<&'static str>> = Mutex::new(None);
/// toml `own_tail`, and the tail's file.
pub static ON_TAIL: AtomicBool = AtomicBool::new(true);
static TAIL_FILE: Mutex<Option<&'static str>> = Mutex::new(None);

pub fn set_files(style: Option<&'static str>, tail: Option<&'static str>) {
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = style;
    *TAIL_FILE.lock().unwrap_or_else(|e| e.into_inner()) = tail;
}

/// Hands the clips to the next install. (Every install takes them anew.)
pub fn load() {
    let read = |file: &Mutex<Option<&'static str>>, on: &AtomicBool, without: &str| {
        let name = file.lock().unwrap_or_else(|e| e.into_inner()).filter(|_| on.load(Relaxed))?;
        let path: Vec<u16> = viper::replace::resolve_glb_path(name).encode_utf16().collect();
        let bytes = viper_rt::sys::read_file(&viper_rt::sys::WidePath::join(&[&path], ""), 8 * 1024 * 1024);
        if bytes.is_none() {
            viper::log!("no file '{name}': {without}");
        }
        bytes
    };
    *STYLE.lock() = read(&FILE, &ON, "she moves the way the game has it");
    *TAIL.lock() = read(&TAIL_FILE, &ON_TAIL, "her tail only sways a little");
}

/// The place of `viper::chains::Mood::Limp` in `viper::skin_slots::MOODS`.
const LIMP: u32 = 5;

/// The tail's mood for an expression (a place in `viper::skin_slots::MOODS`).
fn mood_of(face: &str) -> u32 {
    match face {
        "happy" | "laughing" | "wink_left" | "wink_right" => 1,
        "angry" | "sulking" => 2,
        "sad" | "unimpressed" => 3,
        "smirk" | "surprised" => 4,
        _ => 0,
    }
}

/// What the game is asked about the ped each frame (its catalogue's names). Any yes switches the layer off...
const AWAY: [u64; 13] = [
    IN_VEHICLE, // IS_PED_IN_ANY_VEHICLE
    0xE152AEA6B1DF64D3, // IS_PED_IN_MELEE_COMBAT
    0x0E3B205C046D5EFD, // IS_PED_FALLING
    0xB68DFF497791C813, // IS_ENTITY_IN_AIR
    0xB74019DCAC1734B0, // IS_PED_CLIMBING
    0xED6A4B3D621CD89C, // IS_PED_SWIMMING
    0xA7E3A4AAB81B1688, // IS_PED_RAGDOLL
    0x0D0FF113D58B1E2A, // IS_PED_GETTING_UP
    FIRST_PERSON, // IS_FIRST_PERSON_CAMERA_ACTIVE (three flags, not the ped)
    0x4A3021953243129D, // IS_PED_AIMING
    0x32F80E5ECB9E97D7, // IS_PED_SHOOTING
    0x7F07AEBCA854B5CF, // IS_PED_USING_ANY_SCENARIO
    0xDEE7A3A2EA5A5AD9, // _IS_ENTITY_IN_ITEM_INTERACTION
];
/// The place of IS_PED_RAGDOLL in it.
const RAGDOLL: u32 = 6;
const IN_VEHICLE: u64 = 0xE2DA35F466854298;
const FIRST_PERSON: u64 = 0xE391F2AC5DB3E2CB;
/// ... and a no to this one.
const ON_FOOT: u64 = 0x4C80A64DFE011982; // IS_PED_ON_FOOT
/// These only take the arms back: whatever she holds (a bottle, the phone, a box) is where the game's hands are.
const RELOADING: u64 = 0x739BA6AEDB4EFF39; // IS_PED_RELOADING
/// What she holds: each gives an entity's handle, all zero for nothing.
const HELD: [u64; 3] = [
    0xECDA45FE2912BC38, // _GET_ENTITY_ATTACHED_TO_PED_LEFT_HAND
    0x562E4C2A72A20A2F, // _GET_ENTITY_ATTACHED_TO_PED_RIGHT_HAND
    0xB0D3D66927F932D5, // _GET_FIRST_ENTITY_PED_IS_CARRYING
];

/// Whether a model is ridden astride. (IS_PED_ON_ANY_BIKE says no to a bicycle.)
const BIKES: [u64; 4] = [
    0xDEDA33888CCE42E0, // IS_THIS_MODEL_A_BIKE
    0xD7CA5AE9D45F5198, // IS_THIS_MODEL_A_BICYCLE
    0xEAFCEB0E8164EABF, // IS_THIS_MODEL_A_QUADBIKE
    0xB9874E62FB539C94, // _IS_THIS_MODEL_A_JETSKI
];
/// The model of what she sits in or on (0: nothing), set every frame; the last one asked about and the answer.
static VEHICLE: AtomicU64 = AtomicU64::new(0);
static SEAT: Mutex<Option<[u64; 2]>> = Mutex::new(None);
static KIND: Mutex<(u64, bool)> = Mutex::new((0, false));

const YES_ARMS: u32 = 1 << 16;
const ASTRIDE: u32 = 1 << 17;
const KNOWN: u32 = 1 << 31;

/// The ped asked about, and the last answers: a bit per entry of `AWAY`, on foot at 15, `YES_ARMS`, `ASTRIDE`.
static ASKED: Mutex<Option<[u64; 2]>> = Mutex::new(None);
static ANSWERS: AtomicU32 = AtomicU32::new(0);

/// Whether a handle the game gave is one of an entity.
fn is_something(handle: [u64; 2]) -> bool {
    handle != [0; 2] && handle[0] != u64::MAX && viper_rt::engine::entity_from_script_handle(handle) != 0
}

/// Asks the game (its script thread, PengVIn's per-frame call).
pub fn ask(host: &Host) {
    let Some(ped) = *ASKED.lock().unwrap_or_else(|e| e.into_inner()) else {
        ANSWERS.store(0, Relaxed);
        return;
    };
    // (In a vehicle: getting in counts.)
    let vehicle = [ped[0], ped[1], 1, 0, 0];
    // SAFETY: on the script thread; each takes the ped's handle (two cells) and nothing else, but for
    // the vehicle's three flags more and the camera's three flags instead.
    let yes = |hash: u64| unsafe {
        host.natives().call::<1>(hash, match hash {
            IN_VEHICLE => &vehicle,
            FIRST_PERSON => &[0; 3],
            _ => &ped,
        })
    }.map(|r| r[0] & 0xff != 0);
    let mut a = KNOWN;
    for (i, h) in AWAY.iter().enumerate() {
        if yes(*h).unwrap_or(false) {
            a |= 1 << i;
        }
    }
    if yes(ON_FOOT).unwrap_or(true) {
        a |= 1 << 15;
    }
    // SAFETY: as above; these give a handle, two cells.
    let holds = HELD.map(|hash| unsafe { host.natives().call::<2>(hash, &ped) }.is_some_and(is_something));
    if yes(RELOADING).unwrap_or(false) || holds.contains(&true) {
        a |= YES_ARMS;
    }
    let model = VEHICLE.load(Relaxed);
    let mut kind = KIND.lock().unwrap_or_else(|e| e.into_inner());
    if kind.0 != model {
        // SAFETY: as above; these take a model's hash.
        let is = BIKES.map(|hash| model != 0 && unsafe { host.natives().call::<1>(hash, &[model]) }.is_some_and(|r| r[0] & 0xff != 0));
        viper::dlog!("she sits on {model:#x}: a motorbike {}, a bicycle {}, a quad {}, a jet ski {}", is[0], is[1], is[2], is[3]);
        *kind = (model, is.contains(&true));
    }
    if kind.1 {
        a |= ASTRIDE;
    }
    let astride = kind.1;
    drop(kind);
    let seat = *SEAT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = seat.filter(|_| astride && !crate::shape::is_known(model)) {
        // SAFETY: on the script thread, handles of this frame.
        unsafe { crate::shape::look(host, v, model) };
    }
    if ANSWERS.swap(a, Relaxed) != a {
        viper::dlog!("own way of moving: the game says {a:#x}, in her left hand {}, in her right hand {}, carried {}", holds[0], holds[1], holds[2]);
    }
}

/// Every frame of the mod: how much of the layer to show. `ped`: who wears the model, None while
/// nobody does or another mod poses them.
pub fn tick(g: &Game<'_>, ped: Option<&Ped<'_>>) {
    let handle = ped.and_then(|p| p.entity().handle().ok());
    *ASKED.lock().unwrap_or_else(|e| e.into_inner()) = handle.map(|h| h.0);
    let vehicle = ped.and_then(|p| p.vehicle().ok().flatten());
    VEHICLE.store(vehicle.as_ref().and_then(|v| v.entity().model().ok()).map_or(0, |m| m.hash()), Relaxed);
    *SEAT.lock().unwrap_or_else(|e| e.into_inner()) = vehicle.as_ref().and_then(|v| v.entity().handle().ok()).map(|h| h.0);
    viper::skin_slots::VEHICLE.store(vehicle.as_ref().and_then(viper::native_vehicle::vehicle_ptr).unwrap_or(0), Relaxed);
    let a = ANSWERS.load(Relaxed);
    let astride = vehicle.is_some() && a & ASTRIDE != 0;
    RIDE.store(astride, Relaxed);
    crate::shape::show(if astride { VEHICLE.load(Relaxed) } else { 0 });
    // (Knocked down or dead, her tail lies as it fell.)
    let down = a & (1 << RAGDOLL) != 0 || ped.is_some_and(|p| !p.is_alive());
    MOOD.store(if down { LIMP } else { mood_of(viper::face_morph::shown().id) }, Relaxed);
    let away = a & KNOWN == 0 || a & ((1 << AWAY.len()) - 1) != 0 || a & (1 << 15) == 0;
    let show = ON.load(Relaxed)
        && !away
        && vehicle.is_none()
        && ped.is_some_and(|p| p.is_alive())
        && !g.cutscene_active();
    let hands = a & YES_ARMS == 0 && ped.is_some_and(|p| !p.is_armed().unwrap_or(false));
    STYLE_WEIGHT.store(if show { 1000 } else { 0 }, Relaxed);
    STYLE_ARMS.store(if show && hands { 1000 } else { 0 }, Relaxed);
}
