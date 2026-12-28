//! Commands of the game's script engine that the engine crate doesn't wrap. They only run inside
//! PengVIn's per-frame call, on the game's script thread, and the mod's own frame runs elsewhere: they
//! are queued here and run there (`glue`).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use viper::{ScriptHandle, Vec3};

/// One queued native call: its hash and argument cells.
pub struct QueuedCall {
    pub hash: u64,
    pub args: Vec<u64>,
}

static QUEUE: Mutex<Vec<QueuedCall>> = Mutex::new(Vec::new());

pub fn queue(hash: u64, args: Vec<u64>) {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner()).push(QueuedCall { hash, args });
}

/// Takes the queued calls (the mod's tick runs them).
pub fn take_queued() -> Vec<QueuedCall> {
    core::mem::take(&mut *QUEUE.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Not a native: the entity's velocity (two handle cells, three floats), run in turn with the natives.
pub const SET_VELOCITY: u64 = 1;

/// Runs a queued [`SET_VELOCITY`].
///
/// # Safety
/// On the script thread.
pub unsafe fn set_velocity(a: &[u64]) {
    let &[h0, h1, x, y, z] = a else { return };
    let [x, y, z] = [x, y, z].map(|v| f32::from_bits(v as u32));
    let ent = viper_rt::engine::entity_from_script_handle([h0, h1]);
    if ent != 0 {
        // SAFETY: the game just resolved the handle to a live entity.
        unsafe { viper_rt::engine::set_velocity(ent, Vec3::new(x, y, z)) };
    }
}

// Hashes from the game's native table (ViceHook SDK's natives.h for GTA VI 1.0.2.1).
pub const SET_ENTITY_NO_COLLISION_ENTITY: u64 = 0x7DDC3C721FC840F9; // (Entity, Entity, BOOL)
pub const SET_ENTITY_COLLISION: u64 = 0xF6BAC47309907DF6; // (Entity, BOOL on, BOOL keep physics, BOOL)
pub const SET_BLOCKING_OF_NON_TEMPORARY_EVENTS: u64 = 0x9268240B607556B2; // (Ped, BOOL)
pub const SET_ENTITY_INVINCIBLE: u64 = 0x3BD903475A3C78C9; // (Entity, BOOL)
pub const SET_PED_KEEP_TASK: u64 = 0xF043FD1068E2C789; // (Ped, BOOL)
pub const SET_PED_CAN_RAGDOLL: u64 = 0xA95AB1D54ED7C88F; // (Ped, BOOL)
pub const SET_PED_CAN_RAGDOLL_FROM_PLAYER_IMPACT: u64 = 0x16F545DA2066C11A; // (Ped, BOOL)

pub const SET_ENTITY_CAN_BE_DAMAGED: u64 = 0x46F179E0F2F92ADD; // (Entity, BOOL)
pub const CLEAR_PED_BLOOD_DAMAGE: u64 = 0x5A5BA7E8701DD98A; // (Ped)
pub const SET_ENTITY_ROTATION: u64 = 0x0121BBE16337CEB2; // (Entity, Vector3 pitch roll yaw, int order, BOOL)
pub const SET_VEHICLE_GRAVITY: u64 = 0x588ADBCC60B33179; // (Vehicle, BOOL)
pub const SET_CONTROL_VALUE_NEXT_FRAME: u64 = 0x045C4FA1175DA798; // (int pad, Hash control, float)

/// Yes while a world is being loaded, or the player is on their way to another one.
const LOADING: [u64; 3] = [
    0x6F9A64F38E2B40A7, // GET_IS_LOADING_SCREEN_ACTIVE
    0x3888A0D530BA20AF, // IS_LOAD_SCENE_ACTIVE
    0xAD6886E212DF34E0, // IS_PLAYER_SWITCH_IN_PROGRESS
];
const IS_SCREEN_FADED_IN: u64 = 0x0430B50DC8065BD9;
/// Frames in a row the world must have been up: one frame can fall between two parts of a load.
const SETTLED: u32 = 60;

static UP_FOR: AtomicU32 = AtomicU32::new(0);

/// Whether the world is loaded and on the screen, for a second or so by now. Giving the player another
/// ped before that leaves the game loading for ever (PengVIn 0.3.3, which loads a save in seconds).
pub fn world_up() -> bool {
    UP_FOR.load(Relaxed) >= SETTLED
}

/// Asks the game about [`world_up`]; `yes` runs a native without arguments, `None` where it is refused.
/// (Called by the mod's tick, on the script thread.)
pub fn ask_world(yes: impl Fn(u64) -> Option<bool>) {
    UP_FOR.store(up_for(UP_FOR.load(Relaxed), yes), Relaxed);
}

/// A native that can't be asked doesn't hold the player back.
fn up_for(before: u32, yes: impl Fn(u64) -> Option<bool>) -> u32 {
    let loading = LOADING.iter().any(|&n| yes(n).unwrap_or(false));
    if loading || !yes(IS_SCREEN_FADED_IN).unwrap_or(true) { 0 } else { before.saturating_add(1) }
}

pub fn h(e: ScriptHandle) -> [u64; 2] {
    e.0
}

pub fn args(parts: &[&[u64]]) -> Vec<u64> {
    parts.iter().flat_map(|p| p.iter().copied()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_world_is_up_only_after_a_stretch_without_loading() {
        let played = |n: u64| Some(n == IS_SCREEN_FADED_IN);
        let mut t = 0;
        for _ in 0..SETTLED - 1 {
            t = up_for(t, played);
        }
        assert!(t < SETTLED);
        assert_eq!(up_for(t, played), SETTLED);
        // Each kind of loading, and a dark screen, starts the wait again.
        for l in LOADING {
            assert_eq!(up_for(500, |n| Some(n == l || n == IS_SCREEN_FADED_IN)), 0);
        }
        assert_eq!(up_for(500, |_| Some(false)), 0);
        // Nothing can be asked: as if there were nothing to wait for.
        assert_eq!(up_for(500, |_| None), 501);
    }
}
