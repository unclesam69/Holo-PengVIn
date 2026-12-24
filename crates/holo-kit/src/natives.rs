//! Commands of the game's script engine that the engine crate doesn't wrap. They only run inside
//! PengVIn's per-frame call, on the game's script thread, and the mod's own frame runs elsewhere: they
//! are queued here and run there (`glue`).

use std::sync::Mutex;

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

pub fn h(e: ScriptHandle) -> [u64; 2] {
    e.0
}

pub fn args(parts: &[&[u64]]) -> Vec<u64> {
    parts.iter().flat_map(|p| p.iter().copied()).collect()
}

