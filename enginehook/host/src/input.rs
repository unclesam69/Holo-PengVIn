//! Keys and the controller, while the title's window has the focus.

use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use pengvin_mod::input as i;
use pengvin_mod::input::Pad;

#[link(name = "user32")]
unsafe extern "system" {
    fn GetAsyncKeyState(vk: i32) -> i16;
    fn GetForegroundWindow() -> usize;
    fn GetWindowThreadProcessId(window: usize, process: *mut u32) -> u32;
}

fn ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Asked again after a few milliseconds at most: every key of every frame wants to know.
pub(crate) extern "C" fn focused() -> bool {
    /// When it was asked (ms, times two), and the answer in the lowest bit.
    static LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let (now, last) = (ms(), LAST.load(Ordering::Relaxed));
    if last != u64::MAX && now.saturating_sub(last >> 1) < 5 {
        return last & 1 != 0;
    }
    let mut process = 0;
    // SAFETY: plain questions to the system.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut process) };
    let ours = process == std::process::id();
    LAST.store(now << 1 | u64::from(ours), Ordering::Relaxed);
    ours
}

/// The keys held now, a bit each.
static HELD: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Asking for every key takes a third of a millisecond, and VIper asks for every key in every frame, each mod for
/// itself: so one thread of our own does it, a hundred times a second, while the title has the focus.
fn watch_keys() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("mods-keys".into()).spawn(|| {
            loop {
                let mut now = [0u64; 4];
                if focused() {
                    for vk in 0x01..=0xFEu8 {
                        // SAFETY: a plain question to the system.
                        if unsafe { GetAsyncKeyState(i32::from(vk)) } < 0 {
                            now[usize::from(vk >> 6)] |= 1 << (vk & 63);
                        }
                    }
                }
                for (held, bits) in HELD.iter().zip(now) {
                    held.store(bits, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });
    });
}

pub(crate) extern "C" fn is_key_down(vk: u8) -> bool {
    watch_keys();
    HELD[usize::from(vk >> 6)].load(Ordering::Relaxed) >> (vk & 63) & 1 != 0 || test_keys(vk)
}

/// For tests without a keyboard: the environment names a file (`ENGINEHOOK_MODS_TEST_KEYS`), and the keys whose
/// numbers are in it (two hexadecimal digits each) count as held. Read again ten times a second.
fn test_keys(vk: u8) -> bool {
    static FILE: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    static NAMED: Mutex<(u64, Vec<u8>)> = Mutex::new((0, Vec::new()));
    let Some(file) = FILE.get_or_init(|| std::env::var_os("ENGINEHOOK_MODS_TEST_KEYS").map(Into::into)) else { return false };
    let mut held = NAMED.lock().unwrap_or_else(|e| e.into_inner());
    let now = ms();
    if now >= held.0 + 100 || held.0 == 0 {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        *held = (now.max(1), text.split_whitespace().filter_map(|w| u8::from_str_radix(w, 16).ok()).collect());
    }
    held.1.contains(&vk)
}

/// `XINPUT_STATE`.
#[repr(C)]
#[derive(Default)]
struct State {
    packet: u32,
    buttons: u16,
    triggers: [u8; 2],
    sticks: [i16; 4],
}

type GetState = unsafe extern "system" fn(u32, *mut State) -> u32;

fn get_state() -> Option<GetState> {
    static AT: OnceLock<Option<GetState>> = OnceLock::new();
    *AT.get_or_init(|| {
        let name: Vec<u16> = "xinput1_4.dll\0".encode_utf16().collect();
        // SAFETY: the system's own library, and its function of this signature.
        unsafe {
            let lib = crate::LoadLibraryW(name.as_ptr());
            let f = if lib.is_null() { std::ptr::null_mut() } else { crate::GetProcAddress(lib, c"XInputGetState".as_ptr().cast()) };
            (!f.is_null()).then(|| std::mem::transmute::<*mut std::ffi::c_void, GetState>(f))
        }
    })
}

const BUTTONS: [(u16, u32); 14] = [
    (0x0001, i::PAD_DPAD_UP),
    (0x0002, i::PAD_DPAD_DOWN),
    (0x0004, i::PAD_DPAD_LEFT),
    (0x0008, i::PAD_DPAD_RIGHT),
    (0x0010, i::PAD_MENU),
    (0x0020, i::PAD_VIEW),
    (0x0040, i::PAD_LEFT_THUMB),
    (0x0080, i::PAD_RIGHT_THUMB),
    (0x0100, i::PAD_LEFT_SHOULDER),
    (0x0200, i::PAD_RIGHT_SHOULDER),
    (0x1000, i::PAD_A),
    (0x2000, i::PAD_B),
    (0x4000, i::PAD_X),
    (0x8000, i::PAD_Y),
];

/// Asking for a controller that isn't there takes long: not again for two seconds.
const AWAY: Duration = Duration::from_secs(2);

pub(crate) unsafe extern "C" fn pad_state(slot: u32, out: *mut Pad) -> bool {
    static GONE: Mutex<[Option<Instant>; 4]> = Mutex::new([None; 4]);
    if slot > 3 || out.is_null() || !focused() {
        return false;
    }
    let Some(ask) = get_state() else { return false };
    let mut gone = GONE.lock().unwrap_or_else(|e| e.into_inner());
    if gone[slot as usize].is_some_and(|t| t.elapsed() < AWAY) {
        return false;
    }
    let mut s = State::default();
    // SAFETY: room for what the system writes.
    if unsafe { ask(slot, &mut s) } != 0 {
        gone[slot as usize] = Some(Instant::now());
        return false;
    }
    let stick = |v: i16| (f32::from(v) / 32767.0).max(-1.0);
    let pad = Pad {
        buttons: BUTTONS.iter().filter(|b| s.buttons & b.0 != 0).fold(0, |all, b| all | b.1),
        left_trigger: f32::from(s.triggers[0]) / 255.0,
        right_trigger: f32::from(s.triggers[1]) / 255.0,
        left_x: stick(s.sticks[0]),
        left_y: stick(s.sticks[1]),
        right_x: stick(s.sticks[2]),
        right_y: stick(s.sticks[3]),
    };
    // SAFETY: the caller's room for one.
    unsafe { out.write(pad) };
    true
}
