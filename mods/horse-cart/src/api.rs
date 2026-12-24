//! The wagon's table for the other mods (`wagon_api::WagonApiV1`). They run on other threads than the
//! wagon's frame, so they get a copy of how things stood at its end, and leave notes for the next one.


use std::sync::Mutex;

use holo_kit::glue;
use pengvin_mod::Host;
use wagon_api::{WagonApiV1, WagonState};

use crate::passenger;

static STATE: Mutex<Option<WagonState>> = Mutex::new(None);
/// Load and visible cargo, until the wagon takes them.
static LOAD: Mutex<Option<(f32, u8)>> = Mutex::new(None);

static TABLE: WagonApiV1 = WagonApiV1 {
    size: core::mem::size_of::<WagonApiV1>() as u32,
    version: wagon_api::VERSION,
    state,
    set_load,
    seat_passenger,
};

unsafe extern "C" fn state(to: *mut WagonState) -> bool {
    let Some(s) = *STATE.lock().unwrap_or_else(|e| e.into_inner()) else { return false };
    if to.is_null() {
        return false;
    }
    // SAFETY: the caller's struct, whose first field says how much of it there is.
    unsafe {
        let size = (*to).size;
        let n = (size as usize).min(core::mem::size_of::<WagonState>());
        if n < 8 {
            return false;
        }
        core::ptr::copy_nonoverlapping((&raw const s).cast::<u8>(), to.cast::<u8>(), n);
        (*to).size = size;
    }
    true
}

unsafe extern "C" fn set_load(load: f32, eighths: u8) {
    if load.is_finite() {
        *LOAD.lock().unwrap_or_else(|e| e.into_inner()) = Some((load.clamp(0.0, 1.0), eighths.min(8)));
    }
}

unsafe extern "C" fn seat_passenger(ped: *const u64, flags: u32) -> i32 {
    if ped.is_null() {
        return wagon_api::SEAT_NONE;
    }
    // SAFETY: the caller's two handle cells.
    passenger::ask(unsafe { [*ped, *ped.add(1)] }, flags, viper_rt::sys::now_ms())
}

/// Says where the table is, now and whenever someone asks. While the mod is being loaded.
pub fn open(host: &Host) {
    glue::listen(host, wagon_api::HELLO, |_| announce());
    announce();
}

fn announce() {
    glue::emit(wagon_api::READY, &wagon_api::ready_json(&TABLE));
}

/// How things stand, for everyone. `None`: no wagon.
pub fn publish(s: Option<WagonState>) {
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = s;
}

pub fn take_load() -> Option<(f32, u8)> {
    LOAD.lock().unwrap_or_else(|e| e.into_inner()).take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_no_more_than_the_caller_has_room_for() {
        let full = core::mem::size_of::<WagonState>() as u32;
        let ask = |size| {
            let mut s = WagonState { size, ..WagonState::default() };
            unsafe { state(&mut s) }.then_some(s)
        };
        assert!(ask(full).is_none());
        let now = WagonState { size: full, flags: 3, cart: [5, 6], speed: 2.5, lean: [1.0; 3], ..WagonState::default() };
        publish(Some(now));
        assert_eq!(ask(full), Some(now));
        assert_eq!(ask(24), Some(WagonState { size: 24, flags: 3, cart: [5, 6], ..WagonState::default() }));
        // A newer mod with a longer struct.
        assert_eq!(ask(full + 100).map(|s| (s.size, s.speed)), Some((full + 100, 2.5)));
        assert!(ask(4).is_none());
        publish(None);
        assert!(ask(full).is_none());
    }
}
