//! How the wagon, the characters and the trading game talk to each other. Each is a mod of its own,
//! with its own copy of everything, so they share nothing but this:
//!
//! - **The wagon's table** ([`WagonApiV1`]): plain C functions. horse-cart sends its address with the
//!   event [`READY`] when it starts, and again whenever it hears [`HELLO`]. No answer: no wagon.
//!   The functions only copy a snapshot or leave a request for the wagon's next frame, so they can be
//!   called from any thread. The library is never unloaded, so the table stays good.
//! - **Events** (PengVIn's bus, JSON): [`NEWS`] from the trading game, [`CLAIMS`] and [`COMPANION`] from
//!   the characters.

use std::sync::atomic::{AtomicUsize, Ordering};

pub const VERSION: u32 = 1;

/// horse-cart: `{"abi":1,"table":"0x..."}`.
pub const READY: &str = "wagon:ready";
/// Anyone: where is the wagon?
pub const HELLO: &str = "wagon:hello";
/// merchants-road: see [`News`].
pub const NEWS: &str = "merchant:news";
/// A character mod: see [`Claim`].
pub const CLAIMS: &str = "character:claims";
/// Anyone: which leads have a model of their own?
pub const CHARACTERS: &str = "character:hello";
/// A character mod: `{"lead":"0x...","handle":"0x...:0x..."}`, the ped it brought along (empty: none).
pub const COMPANION: &str = "character:companion";

/// [`WagonState::flags`]: there is a wagon.
pub const OUT: u32 = 1;
/// The player has the reins, and isn't getting on or off.
pub const DRIVEN: u32 = 2;
/// The player is getting on or off. While this or [`DRIVEN`] is set, the wagon poses the player.
pub const MOUNTING: u32 = 4;
/// It stands still.
pub const STANDING: u32 = 8;

/// `seat_passenger`: they are to sit (without it: to get off).
pub const SEAT_WANTED: u32 = 1;
/// They are speaking, so they look at the driver.
pub const SEAT_SPEAKING: u32 = 2;

/// Answers of `seat_passenger`.
pub const SEAT_NONE: i32 = 0;
pub const SEAT_MOVING: i32 = 1;
pub const SEAT_TAKEN: i32 = 2;

/// The wagon at the end of its last frame.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WagonState {
    /// `size_of::<WagonState>()` of whoever asks: no more than that is written.
    pub size: u32,
    pub flags: u32,
    /// Script handles.
    pub cart: [u64; 2],
    pub horse: [u64; 2],
    /// Metres, in the world.
    pub at: [f32; 3],
    pub right: [f32; 3],
    /// Radians.
    pub heading: f32,
    /// m/s, backwards below 0.
    pub speed: f32,
    /// How the wagon throws its people: side, fore, backing up.
    pub lean: [f32; 3],
}

impl WagonState {
    pub fn is(&self, flags: u32) -> bool {
        self.flags & flags != 0
    }
}

#[repr(C)]
pub struct WagonApiV1 {
    /// `size_of::<WagonApiV1>()` of horse-cart.
    pub size: u32,
    pub version: u32,
    /// Fills in the snapshot. False: no wagon is out.
    pub state: unsafe extern "C" fn(*mut WagonState) -> bool,
    /// How heavy it is loaded (0 to 1), and how much of it there is to see (eighths of a full bed).
    pub set_load: unsafe extern "C" fn(f32, u8),
    /// Seats a ped (its two handle cells) beside the driver and poses them there, or lets them off. To be
    /// called every frame for as long as they sit; after a second without a call they are let off.
    /// The ped is best not drawn while the answer is [`SEAT_MOVING`].
    pub seat_passenger: unsafe extern "C" fn(*const u64, u32) -> i32,
}

// Mods built at different times share these: what is there stays where it is, new things go at the end.
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<WagonState>() == 88 && align_of::<WagonState>() == 8);
    assert!(offset_of!(WagonState, flags) == 4 && offset_of!(WagonState, cart) == 8 && offset_of!(WagonState, horse) == 24);
    assert!(offset_of!(WagonState, at) == 40 && offset_of!(WagonState, right) == 52 && offset_of!(WagonState, heading) == 64);
    assert!(offset_of!(WagonState, speed) == 68 && offset_of!(WagonState, lean) == 72);
    assert!(size_of::<WagonApiV1>() == 32 && offset_of!(WagonApiV1, version) == 4 && offset_of!(WagonApiV1, state) == 8);
    assert!(offset_of!(WagonApiV1, set_load) == 16 && offset_of!(WagonApiV1, seat_passenger) == 24);
};

/// The payload of [`READY`].
pub fn ready_json(table: &'static WagonApiV1) -> String {
    format!("{{\"abi\":{VERSION},\"table\":\"{:#x}\"}}", std::ptr::from_ref(table) as usize)
}

/// The wagon as another mod sees it.
pub struct Wagon {
    table: AtomicUsize,
}

impl Default for Wagon {
    fn default() -> Self {
        Self::new()
    }
}

impl Wagon {
    pub const fn new() -> Self {
        Self { table: AtomicUsize::new(0) }
    }

    /// Takes the payload of [`READY`]. False: not a table this code can use.
    pub fn ready(&self, payload: &str) -> bool {
        let abi = number(payload, "abi");
        let at = text(payload, "table").and_then(|t| usize::from_str_radix(t.trim_start_matches("0x"), 16).ok());
        let (Some(abi), Some(at)) = (abi, at) else { return false };
        if abi != i64::from(VERSION) || at == 0 || at % std::mem::align_of::<WagonApiV1>() != 0 {
            return false;
        }
        // SAFETY: horse-cart sent the address of a static of its library, which is never unloaded. Every
        // version of it starts with these two; there is no more of it for sure before they are looked at.
        let [size, version] = unsafe { *(at as *const [u32; 2]) };
        if version != VERSION || (size as usize) < std::mem::size_of::<WagonApiV1>() {
            return false;
        }
        self.table.store(at, Ordering::Release);
        true
    }

    fn api(&self) -> Option<&'static WagonApiV1> {
        let at = self.table.load(Ordering::Acquire);
        // SAFETY: checked in `ready`.
        (at != 0).then(|| unsafe { &*(at as *const WagonApiV1) })
    }

    /// Whether the wagon mod is running.
    pub fn is_there(&self) -> bool {
        self.api().is_some()
    }

    /// The wagon, while one is out.
    pub fn state(&self) -> Option<WagonState> {
        let mut s = WagonState { size: std::mem::size_of::<WagonState>() as u32, ..WagonState::default() };
        // SAFETY: as the table asks.
        unsafe { (self.api()?.state)(&mut s) }.then_some(s)
    }

    pub fn set_load(&self, load: f32, eighths: u8) {
        if let Some(t) = self.api() {
            // SAFETY: as the table asks.
            unsafe { (t.set_load)(load, eighths) }
        }
    }

    pub fn seat(&self, ped: [u64; 2], flags: u32) -> i32 {
        // SAFETY: as the table asks.
        self.api().map_or(SEAT_NONE, |t| unsafe { (t.seat_passenger)(ped.as_ptr(), flags) })
    }
}

/// Something in the trade worth a word.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Arrived { place: String, due: bool },
    /// Good value to carry from here: what, and where to.
    Tip { good: String, to: String },
    Dawn,
    Heavy,
    Sold { gain: i64 },
    Delivered,
    Founded,
}

impl News {
    pub fn json(&self) -> String {
        match self {
            News::Arrived { place, due } => format!("{{\"kind\":\"arrived\",\"place\":{},\"due\":{due}}}", quoted(place)),
            News::Tip { good, to } => format!("{{\"kind\":\"tip\",\"good\":{},\"to\":{}}}", quoted(good), quoted(to)),
            News::Dawn => String::from("{\"kind\":\"dawn\"}"),
            News::Heavy => String::from("{\"kind\":\"heavy\"}"),
            News::Sold { gain } => format!("{{\"kind\":\"sold\",\"gain\":{gain}}}"),
            News::Delivered => String::from("{\"kind\":\"delivered\"}"),
            News::Founded => String::from("{\"kind\":\"founded\"}"),
        }
    }

    pub fn read(json: &str) -> Option<Self> {
        Some(match text(json, "kind")?.as_str() {
            "arrived" => News::Arrived { place: text(json, "place")?, due: raw(json, "due")? == "true" },
            "tip" => News::Tip { good: text(json, "good")?, to: text(json, "to")? },
            "dawn" => News::Dawn,
            "heavy" => News::Heavy,
            "sold" => News::Sold { gain: number(json, "gain")? },
            "delivered" => News::Delivered,
            "founded" => News::Founded,
            _ => return None,
        })
    }
}

/// A lead has a model of their own.
#[derive(Clone, Debug, PartialEq)]
pub struct Claim {
    /// The lead's model hash.
    pub lead: u64,
    /// The file. Empty: no longer.
    pub model: String,
    /// The lead is being played and wears it, or isn't being played. False: it is still being put on.
    pub ready: bool,
}

impl Claim {
    pub fn json(&self) -> String {
        format!("{{\"lead\":\"{:#x}\",\"model\":{},\"ready\":{}}}", self.lead, quoted(&self.model), self.ready)
    }

    pub fn read(json: &str) -> Option<Self> {
        Some(Self { lead: hex(&text(json, "lead")?)?, model: text(json, "model")?, ready: raw(json, "ready")? == "true" })
    }
}

/// The payload of [`COMPANION`].
pub fn companion_json(lead: u64, ped: Option<[u64; 2]>) -> String {
    let ped = ped.map_or(String::new(), |[a, b]| format!("{a:#x}:{b:#x}"));
    format!("{{\"lead\":\"{lead:#x}\",\"handle\":\"{ped}\"}}")
}

pub fn read_companion(json: &str) -> Option<(u64, Option<[u64; 2]>)> {
    let ped = text(json, "handle")?;
    let ped = match ped.split_once(':') {
        Some((a, b)) => Some([hex(a)?, hex(b)?]),
        None => None,
    };
    Some((hex(&text(json, "lead")?)?, ped))
}

fn hex(s: &str) -> Option<u64> {
    u64::from_str_radix(s.strip_prefix("0x")?, 16).ok()
}

// --- Flat JSON objects, as these events are ----------------------------------------------------------

fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Reads a string that starts at `s`'s quote. Returns it and what follows.
fn string(s: &str) -> Option<(String, &str)> {
    let s = s.strip_prefix('"')?;
    let mut out = String::new();
    let mut it = s.char_indices();
    while let Some((i, c)) = it.next() {
        match c {
            '"' => return Some((out, &s[i + 1..])),
            '\\' => match it.next()?.1 {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                'u' => {
                    let mut v = 0;
                    for _ in 0..4 {
                        v = v * 16 + it.next()?.1.to_digit(16)?;
                    }
                    out.push(char::from_u32(v).unwrap_or('?'));
                }
                c => out.push(c),
            },
            c => out.push(c),
        }
    }
    None
}

/// The value of `key`, as it is written.
fn raw<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let mut s = json.trim().strip_prefix('{')?;
    loop {
        let (k, rest) = string(s.trim_start())?;
        let v = rest.trim_start().strip_prefix(':')?.trim_start();
        let after = if v.starts_with('"') { string(v)?.1 } else { &v[v.find([',', '}'])?..] };
        if k == key {
            return Some(v[..v.len() - after.len()].trim());
        }
        s = after.trim_start().strip_prefix(',')?;
    }
}

fn text(json: &str, key: &str) -> Option<String> {
    Some(string(raw(json, key)?)?.0)
}

fn number(json: &str, key: &str) -> Option<i64> {
    raw(json, key)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn news_comes_across_as_it_was() {
        for n in [
            News::Arrived { place: String::from("The \"Old\" Harbour, \\ east}"), due: true },
            News::Arrived { place: String::from("Küste\n2"), due: false },
            News::Tip { good: String::from("Salt"), to: String::from("a, b: {c}") },
            News::Dawn,
            News::Heavy,
            News::Sold { gain: -42 },
            News::Delivered,
            News::Founded,
        ] {
            assert_eq!(News::read(&n.json()), Some(n.clone()), "{}", n.json());
        }
        for bad in ["", "{}", "{\"kind\":\"other\"}", "{\"kind\":\"sold\"}", "{\"kind\":\"arr", "[1]"] {
            assert_eq!(News::read(bad), None, "{bad}");
        }
    }

    #[test]
    fn claims_and_companions_come_across() {
        let c = Claim { lead: 0xFBF1_DAE4_1545_B75D, model: String::from("Kraft.glb"), ready: true };
        assert_eq!(Claim::read(&c.json()), Some(c));
        for ped in [None, Some([1, u64::MAX])] {
            assert_eq!(read_companion(&companion_json(7, ped)), Some((7, ped)));
        }
    }

    unsafe extern "C" fn state(s: *mut WagonState) -> bool {
        unsafe { (*s).flags = OUT | DRIVEN };
        true
    }
    unsafe extern "C" fn load(_: f32, _: u8) {}
    unsafe extern "C" fn seat(p: *const u64, flags: u32) -> i32 {
        unsafe { *p as i32 + flags as i32 }
    }

    #[test]
    fn the_table_is_found_and_checked() {
        static GOOD: WagonApiV1 = WagonApiV1 { size: std::mem::size_of::<WagonApiV1>() as u32, version: 1, state, set_load: load, seat_passenger: seat };
        static OTHER: WagonApiV1 = WagonApiV1 { size: std::mem::size_of::<WagonApiV1>() as u32, version: 2, state, set_load: load, seat_passenger: seat };
        let w = Wagon::new();
        assert!(!w.is_there() && w.state().is_none() && w.seat([1, 2], SEAT_WANTED) == SEAT_NONE);
        for bad in ["{}", "{\"abi\":1,\"table\":\"0x0\"}", "{\"abi\":2,\"table\":\"0x10\"}", "{\"abi\":1,\"table\":\"no\"}"] {
            assert!(!w.ready(bad), "{bad}");
        }
        assert!(!w.ready(&ready_json(&OTHER)));
        // An older table, shorter than what this code would call.
        #[repr(C, align(8))]
        struct Short([u32; 2]);
        static SHORT: Short = Short([16, 1]);
        assert!(!w.ready(&format!("{{\"abi\":1,\"table\":\"{:#x}\"}}", &raw const SHORT as usize)));
        assert!(!w.is_there());
        assert!(w.ready(&ready_json(&GOOD)));
        // Another version's table doesn't take the place of one that works.
        assert!(!w.ready(&ready_json(&OTHER)) && w.is_there());
        assert!(w.state().is_some_and(|s| s.is(DRIVEN) && !s.is(MOUNTING)));
        assert_eq!(w.seat([5, 0], SEAT_WANTED), 6);
    }
}
