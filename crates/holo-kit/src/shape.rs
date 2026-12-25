//! The shape of what she sits astride, for whatever hangs off her to lie on: asked of the game's own collision,
//! ray by ray from above and below, whatever the vehicle is. Nothing is known about any of them beforehand.
//!
//! In the vehicle's own axes (x right, y ahead, z up, from its middle). A model is looked over once.

use std::sync::{Arc, Mutex};

use pengvin_mod::Host;
use viper::chains::Field;
use viper_rt::engine;

const PROBE: u64 = 0x5CE1_AA79_C886_F927; // START_EXPENSIVE_SYNCHRONOUS_SHAPE_TEST_LOS_PROBE
const RESULT: u64 = 0xAEF7_04E2_1217_5383; // GET_SHAPE_TEST_RESULT
const BONE: u64 = 0x3893_EDB1_4535_7016; // GET_ENTITY_BONE_INDEX_BY_NAME
const BONE_AT: u64 = 0xCB97_E35A_7D30_5AF1; // GET_WORLD_POSITION_OF_ENTITY_BONE
/// The grid: cells across and along, their size, and where it begins, m.
pub const ACROSS: usize = 25;
pub const ALONG: usize = 48;
pub const CELL: f32 = 0.05;
pub const FROM: [f32; 2] = [-0.6, -1.4];
const HIGH: f32 = 1.6;
const DEEP: f32 = -1.2;
/// Surfaces one above the other at one place (handlebars over a tank), and rays per frame.
pub const LAYERS: usize = 5;
const RAYS: usize = 150;
const WHEELS: [&str; 6] = ["wheel_lf", "wheel_rf", "wheel_lr", "wheel_rr", "wheel_f", "wheel_r"];
/// How many calls the wheels are watched for at most, and how many at rest are enough.
const SETTLE: u32 = 90;
const STILL: u32 = 12;

/// Where it is solid at a place: lowest and highest of each piece, from the top; `NONE` twice where there is no
/// (further) one.
pub const NONE: f32 = -9.0;
pub type Spans = Vec<[[f32; 2]; LAYERS]>;

struct Scan {
    model: u64,
    vehicle: [u64; 2],
    next: usize,
    spans: Spans,
    /// Calls since the grid was done, and each wheel: its middle and how far that is from the road.
    settling: u32,
    /// For how many of them no wheel has moved.
    still: u32,
    before: [f32; WHEELS.len()],
    wheels: [Option<[f32; 4]>; WHEELS.len()],
}

static SCAN: Mutex<Option<Scan>> = Mutex::new(None);

/// Looks on (a part of it each call) and keeps what it finds. Whether it is done.
///
/// # Safety
/// On the script thread; `vehicle` is a script handle.
pub unsafe fn look(host: &Host, vehicle: [u64; 2], model: u64) -> bool {
    let mut scan = SCAN.lock().unwrap_or_else(|e| e.into_inner());
    if scan.as_ref().is_none_or(|s| s.model != model || s.vehicle != vehicle) {
        *scan = Some(Scan { model, vehicle, next: 0, spans: vec![[[NONE; 2]; LAYERS]; ACROSS * ALONG], settling: 0, still: 0, before: [0.0; WHEELS.len()], wheels: [None; WHEELS.len()] });
    }
    let Some(s) = scan.as_mut() else { return true };
    let e = engine::entity_from_script_handle(vehicle);
    if e == 0 {
        return false;
    }
    // SAFETY: the game just resolved the handle to a live entity.
    let (at, [r, f, u]) = unsafe { (engine::position(e), engine::basis(e)) };
    let world = |v: [f32; 3]| at + r * v[0] + f * v[1] + u * v[2];
    let cells = |v: viper::Vec3| [v.x.to_bits() as u64 | (v.y.to_bits() as u64) << 32, v.z.to_bits() as u64];
    // One ray along her side of the world: where it meets the vehicle, as a height in its own axes.
    // (`kind` 2: vehicles only, 1: the world. To leave her out would leave out what she sits on too.)
    let hit = |kind: u64, x: f32, y: f32, from: f32, to: f32| -> Option<f32> {
        let (a, b) = (cells(world([x, y, from])), cells(world([x, y, to])));
        // SAFETY: the caller's; two places, flags, an entity and a number, as the game's scripts pass them.
        let id = unsafe { host.natives().call::<1>(PROBE, &[a[0], a[1], b[0], b[1], kind, 0, 0, 7]) }?[0];
        #[repr(align(16))]
        struct Out([u64; 2]);
        let mut o = [(); 4].map(|()| Out([0; 2]));
        let p: Vec<u64> = o.iter_mut().map(|o| o.0.as_mut_ptr() as u64).collect();
        // SAFETY: as above; four places for the answers: whether, where, which way it faces, what.
        let done = unsafe { host.natives().call::<1>(RESULT, &[id & 0xffff_ffff, p[0], p[1], p[2], p[3], 0]) }?[0] & 0xffff_ffff;
        if done != 2 || o[0].0[0] & 0xff == 0 || (kind == 2 && o[3].0 != vehicle) {
            return None;
        }
        let f = |v: u64| f32::from_bits(v as u32);
        let q = viper::Vec3::new(f(o[1].0[0]), f(o[1].0[0] >> 32), f(o[1].0[1])) - at;
        Some(q.x * u.x + q.y * u.y + q.z * u.z).filter(|h| h.is_finite())
    };
    let mut left = RAYS;
    while left > 0 && s.next < s.spans.len() {
        let (i, k) = (s.next % ACROSS, s.next / ACROSS);
        let (x, y) = (FROM[0] + i as f32 * CELL, FROM[1] + k as f32 * CELL);
        // The tops from above, the undersides from below. (A ray that begins inside a piece doesn't see it.)
        let mut tops: Vec<f32> = Vec::new();
        let mut z = HIGH;
        // (One piece is left for a wheel.)
        while tops.len() < LAYERS - 1 {
            left = left.saturating_sub(1);
            let Some(h) = hit(2, x, y, z, DEEP).filter(|h| *h < z + 0.01) else { break };
            tops.push(h);
            z = h - 0.03;
        }
        let mut unders: Vec<f32> = Vec::new();
        let mut z = DEEP;
        while !tops.is_empty() && unders.len() < 2 * LAYERS {
            left = left.saturating_sub(1);
            let Some(h) = hit(2, x, y, z, HIGH).filter(|h| *h > z - 0.01) else { break };
            unders.push(h);
            z = h + 0.03;
        }
        for (n, top) in tops.iter().enumerate() {
            let under = unders.iter().copied().filter(|b| *b < top - 0.004).fold(NONE, f32::max);
            s.spans[s.next][n] = [if under > NONE { under } else { top - 0.04 }, *top];
        }
        s.next += 1;
    }
    if s.next < s.spans.len() {
        return false;
    }
    if s.settling == 0 {
        // Good enough for the moment; the wheels are still to come.
        known(model, &s.spans, false);
    }
    s.settling += 1;
    s.still += 1;
    // Rays go through wheels: those are where the vehicle's bones of that name are, down to the ground. It
    // may still be falling or bouncing: the least counts, until they rest or two seconds are over. (Names on bikes, on four wheels.)
    for (k, name) in WHEELS.into_iter().enumerate() {
        let hash = viper::glb::bones::joaat_lower(name) as u64;
        // SAFETY: the caller's; an entity and a name's hash, then an entity and a bone's number.
        let Some([bone]) = (unsafe { host.natives().call::<1>(BONE, &[vehicle[0], vehicle[1], hash]) }) else { continue };
        if bone as i32 <= 0 {
            continue;
        }
        let Some(w) = (unsafe { host.natives().call::<2>(BONE_AT, &[vehicle[0], vehicle[1], bone & 0xffff_ffff]) }) else { continue };
        let g = |v: u64| f32::from_bits(v as u32);
        let q = viper::Vec3::new(g(w[0]), g(w[0] >> 32), g(w[1])) - at;
        let c = [r, f, u].map(|a| q.x * a.x + q.y * a.y + q.z * a.z);
        if !c.iter().all(|v| v.abs() < 3.0) {
            continue;
        }
        if let Some(h) = hit(1, c[0], c[1], c[2], c[2] - 1.2) {
            let down = c[2] - h;
            if (down - s.before[k]).abs() > 0.004 {
                s.still = 0;
            }
            s.before[k] = down;
            if (0.08..0.9).contains(&down) && s.wheels[k].is_none_or(|w| down < w[3]) {
                s.wheels[k] = Some([c[0], c[1], c[2], down]);
            }
        }
    }
    if s.settling < SETTLE && s.still < STILL {
        return false;
    }
    let Some(Scan { mut spans, wheels, .. }) = scan.take() else { return true };
    for (name, w) in WHEELS.into_iter().zip(wheels) {
        let Some([cx, cy, cz, round]) = w else { continue };
        // (Further from the road than any such wheel is big: it never touched down.)
        let round = if round > 0.45 { 0.32 } else { round };
        viper::dlog!("a wheel, {name}: at {cx:.2} {cy:.2} {cz:.2}, {round:.2} across half");
        let wide = if round < 0.4 && cx.abs() < 0.1 { 0.06 } else { 0.10 };
        for (n, s) in spans.iter_mut().enumerate() {
            let (x, y) = (FROM[0] + (n % ACROSS) as f32 * CELL, FROM[1] + (n / ACROSS) as f32 * CELL);
            let half = round * round - (y - cy) * (y - cy);
            if (x - cx).abs() > wide || half <= 0.0 {
                continue;
            }
            if let Some(free) = s.iter_mut().find(|p| p[1] <= NONE) {
                *free = [cz - half.sqrt(), cz + half.sqrt()];
            }
        }
    }
    known(model, &spans, true);
    let there = spans.iter().filter(|t| t[0][1] > NONE).count();
    viper::log!("what she sits on, {model:#x}: surface found at {there} of {} places", spans.len());
    if viper::debug::enabled() {
        write(&format!("shape_{model:x}.txt"), &spans);
    }
    true
}

/// The shapes known so far.
struct Known {
    model: u64,
    /// All of it, with the wheels.
    done: bool,
    field: Option<Arc<Field>>,
}

static KNOWN: Mutex<Vec<Known>> = Mutex::new(Vec::new());

pub fn is_known(model: u64) -> bool {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|k| k.model == model && k.done)
}

/// Keeps a model's shape. (Working out the distances takes some milliseconds: on a thread of its own.)
fn known(model: u64, spans: &Spans, done: bool) {
    {
        let mut all = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        match all.iter_mut().find(|k| k.model == model) {
            Some(k) => k.done = done,
            None => all.push(Known { model, done, field: None }),
        }
    }
    let spans: Vec<[[f32; 2]; LAYERS]> = spans.iter().map(|s| filled(s.map(|p| if p[1] > NONE { p } else { [f32::NAN; 2] }))).collect();
    std::thread::spawn(move || {
        let field = Field::new(&spans, ACROSS, CELL, FROM).map(Arc::new);
        for k in KNOWN.lock().unwrap_or_else(|e| e.into_inner()).iter_mut().filter(|k| k.model == model && k.done == done) {
            k.field.clone_from(&field);
        }
    });
}

/// A vehicle is made of shells: under a scooter's panels there is room, and a tail that got in there stayed. So
/// what is hollow, or has less than this between one piece and the next, counts as solid.
const HOLLOW: f32 = 0.30;

fn filled(mut s: [[f32; 2]; LAYERS]) -> [[f32; 2]; LAYERS] {
    s.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut out = [[f32::NAN; 2]; LAYERS];
    let mut n = 0;
    for p in s.into_iter().filter(|p| p[0].is_finite() && p[1].is_finite()) {
        if n > 0 && p[0] - out[n - 1][1] < HOLLOW {
            out[n - 1][1] = out[n - 1][1].max(p[1]);
        } else {
            out[n] = p;
            n += 1;
        }
    }
    out
}

/// What she sits astride now (0: nothing), every frame.
pub fn show(model: u64) {
    let now = KNOWN.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|k| k.model == model).and_then(|k| k.field.clone());
    *viper::skin_slots::SHAPE.lock() = now;
}

/// For the test: writes a shape down as text.
fn write(name: &str, spans: &Spans) {
    let Some(d) = crate::glue::data_dir() else { return };
    let line = |t: &[[f32; 2]; LAYERS]| t.iter().map(|p| format!("{:.3} {:.3}", p[1], p[0])).collect::<Vec<_>>().join(" ");
    let _ = std::fs::write(d.join(name), spans.iter().map(line).collect::<Vec<_>>().join("\n"));
}
/// Whether nothing is over someone's head but the sky (as far as 30 m).
pub fn open_sky(host: &Host, ped: [u64; 2]) -> bool {
    let e = engine::entity_from_script_handle(ped);
    if e == 0 {
        return false;
    }
    // SAFETY: the game just resolved the handle to a live entity.
    let at = unsafe { engine::position(e) };
    let cells = |up: f32| [at.x.to_bits() as u64 | (at.y.to_bits() as u64) << 32, (at.z + up).to_bits() as u64];
    let (a, b) = (cells(1.1), cells(30.0));
    // SAFETY: on the script thread; two places, flags (the world), an entity to leave out and a number.
    let Some([id]) = (unsafe { host.natives().call::<1>(PROBE, &[a[0], a[1], b[0], b[1], 1, 0, 0, 7]) }) else { return true };
    #[repr(align(16))]
    struct Out([u64; 2]);
    let mut o = [(); 4].map(|()| Out([0; 2]));
    let p: Vec<u64> = o.iter_mut().map(|o| o.0.as_mut_ptr() as u64).collect();
    // SAFETY: as above; four places for the answers.
    let done = unsafe { host.natives().call::<1>(RESULT, &[id & 0xffff_ffff, p[0], p[1], p[2], p[3], 0]) }.map_or(0, |r| r[0] & 0xffff_ffff);
    done != 2 || o[0].0[0] & 0xff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hollows_are_filled_and_the_room_under_handlebars_is_not() {
        let no = [f32::NAN; 2];
        // Out of order: a seat over a floor pan 20 cm lower, handlebars half a metre above.
        let s = filled([[0.90, 0.95], [0.30, 0.40], no, [0.05, 0.10], no]);
        assert_eq!((s[0], s[1]), ([0.05, 0.40], [0.90, 0.95]));
        assert!(s[2..].iter().all(|p| p[0].is_nan()));
        assert!(filled([no; LAYERS]).iter().all(|p| p[0].is_nan()));
    }
}
