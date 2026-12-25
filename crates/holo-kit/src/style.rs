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
    crate::temper::TAILED.store(tail.is_some(), Relaxed);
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

/// The places of `viper::chains::Mood`s in `viper::skin_slots::MOODS`.
const HAPPY: u32 = 1;
const RESTLESS: u32 = 2;
const LOW: u32 = 3;
const HIGH: u32 = 4;
const LIMP: u32 = 5;

/// The tail's mood for an expression (a place in `viper::skin_slots::MOODS`).
fn mood_of(face: &str) -> u32 {
    match face {
        "happy" | "laughing" | "wink_left" | "wink_right" => HAPPY,
        "angry" | "sulking" => RESTLESS,
        "sad" | "unimpressed" => LOW,
        "smirk" | "surprised" => HIGH,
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
/// The one she is getting into, from the open door on until she sits in it: the entity and its model.
const ENTERS_ONE: u64 = 0x27C8_5A03_06D9_6E51; // GET_VEHICLE_PED_IS_ENTERING
static ENTERS: Mutex<(usize, u64)> = Mutex::new((0, 0));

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
        *ENTERS.lock().unwrap_or_else(|e| e.into_inner()) = (0, 0);
        crate::senses::ask(host, [None; 2]);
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
    let things = HELD.map(|hash| unsafe { host.natives().call::<2>(hash, &ped) }.filter(|&h| is_something(h)));
    let holds = things.map(|h| h.is_some());
    crate::senses::ask(host, [things[0], things[1]]);
    if yes(RELOADING).unwrap_or(false) || holds.contains(&true) {
        a |= YES_ARMS;
    }
    // (At the open door she is in none yet, but about to sit down.)
    let mut model = VEHICLE.load(Relaxed);
    let mut enters = (0, 0);
    if model == 0 && a & 1 != 0 {
        // SAFETY: as above; the ped and a flag, a handle back.
        let at = unsafe { host.natives().call::<2>(ENTERS_ONE, &[ped[0], ped[1], 0]) }.filter(|&h| is_something(h)).map_or(0, viper_rt::engine::entity_from_script_handle);
        if at != 0 {
            // SAFETY: the game just resolved the handle to a live entity.
            enters = (at, unsafe { viper_rt::engine::model_of(at) });
            model = enters.1;
        }
    }
    *ENTERS.lock().unwrap_or_else(|e| e.into_inner()) = enters;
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

/// How near to the middle of the head the camera has to be, metres, to be looking out of it: in the game's
/// first person, out of it, and once it was.
const INSIDE: [f32; 3] = [0.50, 0.17, 0.22];
/// How far behind the camera the middle of the head goes then, level: no head of ours, hair and all, reaches
/// further than 0.21 from there. (Level, because she looks down at herself, and up.)
const OUT_OF_SIGHT: f32 = 0.24;

/// The way there in object space. `from`: the camera to the head; `yaw`: the camera's, radians; `axes`: right, ahead, up.
fn out_of_sight(from: [f32; 3], yaw: f32, axes: [viper::Vec3; 3]) -> [f32; 3] {
    let (s, c) = yaw.sin_cos();
    let way = [s * OUT_OF_SIGHT - from[0], -c * OUT_OF_SIGHT - from[1]];
    axes.map(|a| a.x * way[0] + a.y * way[1])
}

/// Every frame: whether the picture is seen from inside the player's own head (first person, or a camera with
/// no other room). `skel`: theirs, 0 if they don't wear the model.
pub fn eyes(g: &Game<'_>, me: Option<&Ped<'_>>, skel: usize) {
    use viper::skin_slots::EYES;
    let first = ANSWERS.load(Relaxed) & (1 << AWAY.iter().position(|&h| h == FIRST_PERSON).unwrap_or(31)) != 0;
    let was = EYES.load(Relaxed);
    let far = me.filter(|_| skel != 0).and_then(|me| {
        let bone = viper::native_mesh::skeleton_bone_index(skel, viper::facial::bones::HEAD).filter(|&i| i >= 0)? as usize;
        let head = *viper::bone_rig::posed_objects(skel, &[bone])?.first()?;
        // (The head bone lies at the top of the neck; its own axes: x up, y forward.)
        let up = viper::facial::quat_rotate_vec3(head.1, [0.09, 0.03, 0.0]);
        let ped = Some(viper_rt::engine::entity_from_script_handle(me.entity().handle().ok()?.0)).filter(|&p| p != 0)?;
        // SAFETY: the game just resolved the handle to a live entity.
        let (at, [right, fwd, over]) = unsafe { (viper_rt::engine::position_fine(ped), viper_rt::engine::basis(ped)) };
        let v: [f32; 3] = std::array::from_fn(|i| head.0[i] + up[i]);
        let view = g.rendered_camera();
        let c = view.position;
        let d = [
            (at[0] - c.x as f64) as f32 + right.x * v[0] + fwd.x * v[1] + over.x * v[2],
            (at[1] - c.y as f64) as f32 + right.y * v[0] + fwd.y * v[1] + over.y * v[2],
            (at[2] - c.z as f64) as f32 + right.z * v[0] + fwd.z * v[1] + over.z * v[2],
        ];
        Some(((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt(), out_of_sight(d, view.rotation.yaw, [right, fwd, over]), {
            // (Where the camera is, in object space.)
            let h = [right, fwd, over].map(|a| a.x * d[0] + a.y * d[1] + a.z * d[2]);
            std::array::from_fn::<f32, 3, _>(|i| v[i] - h[i])
        }))
    });
    let (far, behind, eye) = (far.map(|f| f.0), far.map(|f| f.1), far.map(|f| f.2));
    let inside = far.is_some_and(|d| d < INSIDE[if first { 0 } else if was != 0 { 2 } else { 1 }]);
    let now = if inside { skel } else { 0 };
    if let Some(b) = behind.filter(|b| inside && b.iter().all(|x| x.is_finite())) {
        *viper::skin_slots::BEHIND.lock() = b;
        *viper::skin_slots::EYE.lock() = eye.filter(|e| first && e.iter().all(|x| x.is_finite()));
    }
    if EYES.swap(now, Relaxed) != now && (now == 0) != (was == 0) {
        viper::log!("seen through their own eyes: {inside} (the game's first person {first}, the camera {:.2} m from the head)", far.unwrap_or(-1.0));
    }
}

/// Every frame of the mod: how much of the layer to show. `ped`: who wears the model, None while
/// nobody does or another mod poses them.
pub fn tick(g: &Game<'_>, ped: Option<&Ped<'_>>) {
    crate::senses::tick(g, ped);
    crate::sounds::hear(g, ped.is_some());
    let handle = ped.and_then(|p| p.entity().handle().ok());
    *ASKED.lock().unwrap_or_else(|e| e.into_inner()) = handle.map(|h| h.0);
    let vehicle = ped.and_then(|p| p.vehicle().ok().flatten());
    VEHICLE.store(vehicle.as_ref().and_then(|v| v.entity().model().ok()).map_or(0, |m| m.hash()), Relaxed);
    *SEAT.lock().unwrap_or_else(|e| e.into_inner()) = vehicle.as_ref().and_then(|v| v.entity().handle().ok()).map(|h| h.0);
    viper::skin_slots::VEHICLE.store(vehicle.as_ref().and_then(viper::native_vehicle::vehicle_ptr).unwrap_or(0), Relaxed);
    let a = ANSWERS.load(Relaxed);
    let astride = vehicle.is_some() && a & ASTRIDE != 0;
    RIDE.store(astride, Relaxed);
    // (The answer for this model: getting on a bike she would be in a car for a frame, and her tail fall into it.)
    let enters = ped.map_or((0, 0), |_| *ENTERS.lock().unwrap_or_else(|e| e.into_inner()));
    let (model, kind) = (if vehicle.is_some() { VEHICLE.load(Relaxed) } else { enters.1 }, *KIND.lock().unwrap_or_else(|e| e.into_inner()));
    viper::skin_slots::ABOARD.store(model != 0 && kind == (model, false), Relaxed);
    viper::skin_slots::ENTERS.store(if vehicle.is_some() { 0 } else { enters.0 }, Relaxed);
    crate::shape::show(if astride { VEHICLE.load(Relaxed) } else { 0 });
    // (Knocked down or dead, her tail lies as it fell.)
    let down = a & (1 << RAGDOLL) != 0 || ped.is_some_and(|p| !p.is_alive());
    use crate::senses::Says;
    MOOD.store(match crate::senses::says() {
        _ if down => LIMP,
        Says::Afraid => HIGH,
        Says::Shakes => RESTLESS,
        Says::Pleased => HAPPY,
        says => match mood_of(viper::face_morph::now_shown().id) {
            0 if says == Says::Soaked => LOW,
            m => m,
        },
    }, Relaxed);
    let away = a & KNOWN == 0 || a & ((1 << AWAY.len()) - 1) != 0 || a & (1 << 15) == 0;
    let show = ON.load(Relaxed)
        && !away
        && vehicle.is_none()
        && ped.is_some_and(|p| p.is_alive())
        && !g.cutscene_active();
    let hands = a & YES_ARMS == 0 && ped.is_some_and(|p| !p.is_armed().unwrap_or(false));
    // Only these can wait: a pose of the game's own she takes up, or something she handles.
    const GENTLE: u32 = 1 << 11 | 1 << 12;
    viper::skin_slots::STYLE_HURRY.store(!show && (a & KNOWN == 0 || a & ((1 << AWAY.len()) - 1) & !GENTLE != 0 || a & (1 << 15) == 0 || vehicle.is_some()), Relaxed);
    STYLE_WEIGHT.store(if show { 1000 } else { 0 }, Relaxed);
    STYLE_ARMS.store(if show && hands { 1000 } else { 0 }, Relaxed);
    // (Falling, in the air, climbing, swimming, thrown about.)
    const OFF: u32 = 1 << 2 | 1 << 3 | 1 << 4 | 1 << 5 | 1 << RAGDOLL;
    viper::skin_slots::GROUNDED.store(a & KNOWN != 0 && a & OFF == 0 && a & (1 << 15) != 0 && vehicle.is_none(), Relaxed);
    let posed = a & (1 << 11) != 0;
    let calm = !down && vehicle.is_none() && !matches!(crate::senses::says(), Says::Afraid | Says::Shakes) && !crate::senses::hurried(6.0);
    crate::temper::tick(g, ped, show && hands, posed, calm);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_head_goes_behind_the_camera() {
        use viper::Vec3;
        // Looking along +y (yaw 0), she herself turned a quarter to the left: her right is ahead.
        let axes = [Vec3::new(0.0, 1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        let from = [0.02, -0.05, -0.03];
        let way = out_of_sight(from, 0.0, axes);
        let world = [axes[0].x * way[0] + axes[1].x * way[1], axes[0].y * way[0] + axes[1].y * way[1]];
        assert!((from[0] + world[0]).abs() < 1e-5 && (from[1] + world[1] + OUT_OF_SIGHT).abs() < 1e-5 && way[2].abs() < 1e-6, "{way:?}");
        // Looking along -x (yaw 90): behind is +x.
        let way = out_of_sight([0.0; 3], std::f32::consts::FRAC_PI_2, [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)]);
        assert!((way[0] - OUT_OF_SIGHT).abs() < 1e-5 && way[1].abs() < 1e-5, "{way:?}");
    }
}
