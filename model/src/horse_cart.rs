//! A horse and cart: a small game vehicle (a golf cart by default) that the player drives as usual,
//! with one of the game's horses kept in its shafts and walking, trotting or galloping to match.
//!
//! GTA VI has no draft-horse system, so this fakes one. The cart is a real vehicle (its physics,
//! collisions, seats and wheels are the game's own); the horse is a ped held at the hitch point
//! every frame and given a go-to task straight ahead whose move blend follows the cart's speed,
//! so its legs are the game's own locomotion.
//!
//! Commands the VIper SDK doesn't wrap (no collision between two entities, ignoring events,
//! invincibility) go through PengVIn's native service, which only answers inside the mod's
//! `tick` callback: they are queued here and run there ([`run_queued`]).
//!
//! Settings (toml `[mod]`, read live): `cart_model`, `cart_horse_model`,
//! `cart_horse_offset = "right,forward,up"` (metres, in the cart's frame),
//! `cart_horse_follow = "set" | "task"` (how the horse is kept at the hitch).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};

use viper::Gait;
use viper::{Error, Game, Model, ScriptHandle, Vec3};

// --- Native calls run in the mod's tick ---------------------------------------------------------

/// One queued native call: its hash and argument cells.
pub struct QueuedCall {
    pub hash: u64,
    pub args: Vec<u64>,
}

struct Queue {
    lock: AtomicBool,
    calls: UnsafeCell<Vec<QueuedCall>>,
}

// SAFETY: `calls` is only touched while `lock` is held.
unsafe impl Sync for Queue {}

static QUEUE: Queue = Queue {
    lock: AtomicBool::new(false),
    calls: UnsafeCell::new(Vec::new()),
};

fn with_queue<R>(f: impl FnOnce(&mut Vec<QueuedCall>) -> R) -> R {
    while QUEUE
        .lock
        .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        core::hint::spin_loop();
    }
    // SAFETY: the lock is held.
    let r = f(unsafe { &mut *QUEUE.calls.get() });
    QUEUE.lock.store(false, Ordering::Release);
    r
}

pub(crate) fn queue(hash: u64, args: Vec<u64>) {
    with_queue(|q| q.push(QueuedCall { hash, args }));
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

/// Takes the queued calls (the mod's tick runs them).
pub fn take_queued() -> Vec<QueuedCall> {
    with_queue(core::mem::take)
}

// Hashes from the game's native table (ViceHook SDK's natives.h for GTA VI 1.0.2.1).
pub(crate) const SET_ENTITY_NO_COLLISION_ENTITY: u64 = 0x7DDC3C721FC840F9; // (Entity, Entity, BOOL)
const SET_ENTITY_COLLISION: u64 = 0xF6BAC47309907DF6; // (Entity, BOOL on, BOOL keep physics, BOOL)
pub(crate) const SET_BLOCKING_OF_NON_TEMPORARY_EVENTS: u64 = 0x9268240B607556B2; // (Ped, BOOL)
pub(crate) const SET_ENTITY_INVINCIBLE: u64 = 0x3BD903475A3C78C9; // (Entity, BOOL)
const SET_PED_KEEP_TASK: u64 = 0xF043FD1068E2C789; // (Ped, BOOL)
pub(crate) const SET_PED_CAN_RAGDOLL: u64 = 0xA95AB1D54ED7C88F; // (Ped, BOOL)
const SET_PED_CAN_RAGDOLL_FROM_PLAYER_IMPACT: u64 = 0x16F545DA2066C11A; // (Ped, BOOL)

pub(crate) const SET_ENTITY_CAN_BE_DAMAGED: u64 = 0x46F179E0F2F92ADD; // (Entity, BOOL)
const CLEAR_PED_BLOOD_DAMAGE: u64 = 0x5A5BA7E8701DD98A; // (Ped)
const SET_ENTITY_ROTATION: u64 = 0x0121BBE16337CEB2; // (Entity, Vector3 pitch roll yaw, int order, BOOL)
const SET_VEHICLE_GRAVITY: u64 = 0x588ADBCC60B33179; // (Vehicle, BOOL)
const SET_CONTROL_VALUE_NEXT_FRAME: u64 = 0x045C4FA1175DA798; // (int pad, Hash control, float)

pub(crate) fn h(e: ScriptHandle) -> [u64; 2] {
    e.0
}

pub(crate) fn args(parts: &[&[u64]]) -> Vec<u64> {
    parts.iter().flat_map(|p| p.iter().copied()).collect()
}

// --- Settings -------------------------------------------------------------------------------------

pub struct Settings {
    pub cart_model: String,
    pub horse_model: String,
    /// Hitch point in the cart's frame: right, forward, up (metres).
    pub offset: Vec3,
    /// true: the horse is moved to the hitch every frame; false: only its task steers it.
    pub set_each_frame: bool,
    /// Fallback pivot in metres for older meshes without a turntable.
    pub pivot: f32,
    /// Steering lead gain for the drawbar and horse.
    pub lead: f32,
    /// Seconds a full turn of the steering takes with the A and D keys (`cart_steer_time`; 0: the
    /// keys steer the cart directly, and only the horse is eased).
    pub steer_time: f32,
    /// The look written into the cart (`cart_glb`, in the models folder; empty: the game's own).
    pub glb: String,
    /// Where that model sits in the cart's frame: right, forward, up (metres).
    pub mesh_offset: [f32; 3],
    /// Seconds after the player is in control to bring the cart out by itself (0: only the key;
    /// for scripted tests).
    pub autospawn: f32,
    pub test_road: bool,
    /// Scripted tests only (`cart_test_drive`): seats the player and works the reins by itself.
    pub test_drive: bool,
    /// Scripted tests only: the vehicle gets its velocity a frame late, and every other 5 s the old
    /// full correction (it must shake then, and only then).
    pub test_late: bool,
    /// Scripted tests only (`cart_test_lag`): the harness a frame behind for four seconds in eight.
    pub test_lag: bool,
    /// RDR2's driver animation on the player (`cart_driver = false` keeps the game's own pose).
    pub driver: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            cart_model: String::from("caddy"),
            horse_model: String::from("crm_horse_generic_m_00"),
            offset: Vec3::new(0.0, 1.89, 0.45),
            set_each_frame: true,
            pivot: 1.3,
            lead: 0.5,
            steer_time: 1.0,
            glb: String::from("Cart06.glb"),
            mesh_offset: [0.0, -1.61, 0.68],
            autospawn: 0.0,
            test_road: false,
            test_drive: false,
            test_late: false,
            test_lag: false,
            driver: true,
        }
    }
}

impl Settings {
    /// Reads the cart keys from the mod's toml (`get` returns a key's raw value).
    pub fn read(&mut self, get: impl Fn(&str) -> Option<String>) {
        let unq = |v: String| String::from(v.trim().trim_matches('"'));
        if let Some(v) = get("cart_model").map(unq).filter(|v| !v.is_empty()) {
            self.cart_model = v;
        }
        if let Some(v) = get("cart_horse_model").map(unq).filter(|v| !v.is_empty()) {
            self.horse_model = v;
        }
        if let Some(v) = get("cart_horse_offset").map(unq) {
            let n: Vec<f32> = v.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            if n.len() == 3 {
                self.offset = Vec3::new(n[0], n[1], n[2]);
            }
        }
        if let Some(v) = get("cart_horse_follow").map(unq) {
            self.set_each_frame = v != "task";
        }
        if let Some(v) = get("cart_shaft_pivot").map(unq).and_then(|v| v.parse().ok()) {
            self.pivot = v;
        }
        if let Some(v) = get("cart_horse_lead").map(unq).and_then(|v| v.parse().ok()) {
            self.lead = v;
        }
        if let Some(v) = get("cart_steer_time").map(unq).and_then(|v| v.parse::<f32>().ok()) {
            self.steer_time = v.clamp(0.0, 5.0);
        }
        if let Some(v) = get("cart_glb").map(unq) {
            self.glb = if v == "off" {
                String::new()
            } else {
                String::from(v.trim_start_matches("glb:"))
            };
        }
        self.test_road = get("cart_test_road").map(unq).as_deref() == Some("true");
        self.test_drive = get("cart_test_drive").map(unq).as_deref() == Some("true");
        self.test_late = get("cart_test_late").map(unq).as_deref() == Some("true");
        self.test_lag = get("cart_test_lag").map(unq).as_deref() == Some("true");
        self.driver = get("cart_driver").map(unq).as_deref() != Some("false");
        if let Some(v) = get("cart_autospawn").map(unq).and_then(|v| v.parse().ok()) {
            self.autospawn = v;
        }
        if let Some(v) = get("cart_mesh_offset").map(unq) {
            let n: Vec<f32> = v.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            if n.len() == 3 {
                self.mesh_offset = [n[0], n[1], n[2]];
            }
        }
    }
}

// --- The cart ---------------------------------------------------------------------------------------

#[derive(Default)]
pub struct HorseCart {
    pub settings: Settings,
    /// What the wagon carries, 0 to 1 (`merchant.rs`).
    pub load: f32,
    /// How much of it there is to see, in eighths of a full bed.
    pub cargo: u8,
    autospawned: bool,
    alive_for: f32,
    cart: Option<ScriptHandle>,
    horse: Option<ScriptHandle>,
    /// A spawn was asked for and is waiting for the models to stream in.
    spawning: bool,
    spawn_tries: u32,
    /// The move blend the horse's task was last given, and when (seconds).
    gait: f32,
    retask_in: f32,
    setup_done: bool,
    log_in: f32,
    /// The cart's heading last frame, and its smoothed turn rate (radians a second).
    last_heading: Option<f32>,
    yaw_rate: f32,
    /// The eased steering, and whether the keys (not a stick) last moved it.
    steer: Steer,
    key_steer: bool,
    clean_in: f32,
    horse_health: i32,
    drive: Drive,
    /// The cart's look: the model written into the golf cart, and what it changed.
    mesh: CartMesh,
}

/// The RDR2-style drive: where the wagon's front axle stands and how it moves. The game's own
/// vehicle hangs hidden in the wagon, carried along, for its seat and its collision.
#[derive(Default)]
struct Drive {
    draft: Draft,
    /// The front axle on the ground.
    pivot: Option<Vec3>,
    heading: f32,
    pitch: f32,
    /// How far obstacles hold the horse from its place (right, forward, up).
    pushed: [f32; 3],
    /// For how many frames something solid has thrown the horse out of its place.
    thrown: u32,
    /// Where the horse was wedged in something solid: it doesn't collide until it is clear of it.
    wedged: Option<Vec3>,
    /// The shafts' tilt at their hinge.
    shafts: f32,
    roll: f32,
    travel: [f64; 4],
    /// Where the vehicle was sent last frame.
    sent: Option<Vec3>,
    /// Test only: the velocity held back for a frame.
    held: Vec3,
    /// Where the horse was put last frame, and the correction for its own movement since (both in
    /// the wagon's frame: right, forward).
    horse_at: Option<[f32; 3]>,
    drift: [f32; 2],
    wheels_off_in: f32,
    /// When the last frame was: the mod's own frame time is a fixed 1/60.
    last: Option<u64>,
    /// Frames the vehicle had to be put in place because it did not follow.
    placed: u32,
    /// How long the scripted test drive has run.
    test_for: f32,
    /// RDR2's driver animation: the clips, its clock, and the leans eased in (side, fore, back).
    clips: Option<Option<crate::driver::Clips>>,
    clock: f32,
    lean: [f32; 3],
    seated: f32,
    /// RDR2's getting on and off: the clips, and what is being played.
    mount_clips: Option<Option<crate::driver::Mount>>,
    mount: Option<Mounting>,
    /// While she climbs, and a moment after, the game can't knock her over: it takes the climb for
    /// a fall. Seconds left.
    steady: f32,
    /// The game's own size of the vehicle model (where it is, and what it was): it only draws what
    /// reaches into view, and the wagon is far bigger.
    size: Option<(usize, [[f32; 4]; 3])>,
    /// RDR2's gaits of a harness horse, what it is doing, and the slope it stands on.
    gaits: Option<Option<crate::gaits::Gaits>>,
    walk: crate::gaits::Walk,
    slope: f32,
    /// She wants to get off: the wagon stops first.
    halt: bool,
    was_speed: f32,
    /// Where the reins end (left, right) in the vehicle's frame.
    hands: Option<[[f32; 3]; 2]>,
    /// The horse won't go on: water, a drop or a wall ahead (or, backing up, behind).
    refused: bool,
    /// For how many frames running it has seen something ahead.
    doubt: u32,
    /// How much longer it stays refused, so that it doesn't dither.
    balk: f32,
    /// How long the wagon has hardly moved for its speed, and where the vehicle was last frame.
    stuck: f32,
    was_at: Option<Vec3>,
    /// The harness's matrices of last frame, to look one frame ahead.
    harness_was: Vec<viper::native_vehicle::BoneMatrix>,
    test_cam: Option<viper::Camera>,
    /// The harness bones: indices in the horse's skeleton, and their inverse rest pose.
    skel: usize,
    bones: Vec<(usize, [f32; 3], [f32; 4])>,
}

/// Getting on or off, as it is played.
struct Mounting {
    on: bool,
    /// The two clips, one after the other.
    clips: [usize; 2],
    t: f32,
    /// How far (place, heading) she started from the clip's start: made up on the way.
    off: ([f32; 3], f32),
    /// Seconds since the clips ended, once they have.
    after: Option<f32>,
}

/// The plain bay: the horse model's default look varies in colour and build, and the harness has to
/// fit.
const HORSE_LOOK: u32 = 0xD56D_8A3A;

/// The rotation matrix (rows) of a unit quaternion.
fn quat_rows(q: [f32; 4]) -> [[f32; 3]; 3] {
    let [x, y, z, w] = q;
    [
        [1. - 2. * (y * y + z * z), 2. * (x * y - z * w), 2. * (x * z + y * w)],
        [2. * (x * y + z * w), 1. - 2. * (x * x + z * z), 2. * (y * z - x * w)],
        [2. * (x * z - y * w), 2. * (y * z + x * w), 1. - 2. * (x * x + y * y)],
    ]
}

/// See [`HorseCart::bench`].
#[derive(Clone, Copy)]
pub struct Bench {
    pub cart: ScriptHandle,
    pub at: Vec3,
    pub right: Vec3,
    /// The player sits at the reins (and isn't getting on or off).
    pub driven: bool,
    pub speed: f32,
    /// How the wagon throws its people: side, fore, backing up.
    pub lean: [f32; 3],
}

/// The model written into the cart vehicle's body (every vehicle of that model shares it).
#[derive(Default)]
struct CartMesh {
    /// The settings it was installed with (glb, offset); a change reinstalls.
    installed_for: Option<(String, [f32; 3])>,
    swaps: Vec<viper::native_vehicle::VehicleMeshSwap>,
    tex: Option<viper::textures::RuntimeTexture>,
    atlas: bool,
    articulated: bool,
    low_seat: bool,
    /// The full-size wagon with the harness, driven as RDR2 drives it.
    draft: bool,
    trailer: Trailer,
    seat: viper::native_vehicle::CartSeat,
    retry_at: f32,
    retries: u8,
    /// Original material bindings to restore on removal.
    /// (body, the textures its shaders had)
    bound: Vec<(usize, viper::native_mesh::ShaderTextureBackup)>,
    /// Geometry shaders changed to one that samples a diffuse texture: (drawable, model, geometry, old).
    shaders: Vec<(usize, usize, usize, u16)>,
    /// Gave up for these settings (logged once).
    failed: bool,
    /// Per body (as in `hd`), how long since it was last seen drawn (s).
    drawn_for: Vec<f32>,
    /// High-detail drawables of the cart's skeleton seen drawn.
    hd: Vec<usize>,
    /// Seconds spent waiting for one.
    wait: f32,
    skipped: Vec<usize>,
    diag: Vec<(usize, usize)>,
    /// Draw handlers that drew a body of the cart's skeleton.
    handlers: Vec<usize>,
    /// Part geometries hidden (MeshletData, header).
    hidden: Vec<(usize, u64)>,
    asset: Option<viper::glb::GlbAsset>,
    bound_n: usize,
    spy_report: bool,
}

const CADDY: u64 = 0x7859_cdc2_6928_ce2d;

/// The shader of `drw` to draw the wagon with. On the close caddy body, shader 10 samples the atlas
/// without the stock vehicle detail pattern. Lower LODs use a different table.
fn atlas_shader(drw: usize, caddy: bool) -> Option<u16> {
    let diffuse = viper::native_vehicle::diffuse_shaders(drw);
    if caddy && diffuse.contains(&10) { Some(10) } else { diffuse.first().copied() }
}

impl CartMesh {
    /// Hides the fragment's other drawables (the golf cart's wheels and loose parts).
    fn hide_parts(&mut self, ft: usize) {
        let body = viper::native_vehicle::frag_type_drawable(ft).unwrap_or(0);
        let mut n = 0;
        let mut parts = 0;
        for (tag, d, verts) in viper::native_vehicle::frag_type_part_drawables(ft) {
            if d == body || self.hd.contains(&d) {
                continue;
            }
            let h = viper::native_vehicle::hide_geometries(d);
            viper::log!(
                "horse_cart: fragType {ft:#x}: part [{tag}] {d:#x} ({verts} vertices, {} bones): hid {} geometries",
                viper::native_vehicle::drawable_bone_count(d),
                h.len()
            );
            n += h.len();
            parts += 1;
            self.hidden.extend(h);
        }
        viper::log!("horse_cart: fragType {ft:#x}: hid {n} geometries in {parts} part drawable(s)");
    }

    fn restore(&mut self) {
        for (_, backup) in self.bound.drain(..) {
            backup.restore();
        }
        for (d, mi, gi, old) in self.shaders.drain(..) {
            let _ = viper::native_vehicle::set_geometry_shader(d, mi, gi, old);
        }
        for sw in self.swaps.iter_mut().rev() {
            sw.restore();
        }
        crate::draw_spy::WATCH.store(0, core::sync::atomic::Ordering::Relaxed);
        viper::native_vehicle::unhide_geometries(&self.hidden);
        self.hidden.clear();
        self.swaps.clear();
        self.tex = None;
        self.atlas = false;
        self.trailer = Trailer::default();
        self.seat.restore();
        self.retry_at = 0.;
        self.retries = 0;
        self.articulated = false;
        self.low_seat = false;
        self.draft = false;
        self.installed_for = None;
        self.failed = false;
        self.hd.clear();
        self.drawn_for.clear();
        self.skipped.clear();
        self.handlers.clear();
        self.wait = 0.0;
        self.asset = None;
        self.bound_n = 0;
        self.spy_report = false;
    }

    /// Installs the settings' model into `veh` (a vehicle pointer) if it isn't yet, then binds its
    /// diffuse texture once the game has it.
    fn tick(&mut self, g: &Game<'_>, veh: usize, model: u64, settings: &Settings, dt: f32, mut drawn: Vec<(usize, usize, usize)>) {
        let want = (!settings.glb.is_empty()).then(|| (settings.glb.clone(), settings.mesh_offset));
        if self.installed_for != want && (!self.swaps.is_empty() || self.failed) {
            self.restore();
        }
        let Some(want) = want else { return };
        if self.failed {
            return;
        }
        let Some(base) = viper::native_vehicle::frag_drawable(veh) else {
            return;
        };
        let bones = viper::native_vehicle::drawable_bone_count(base);
        if self.asset.is_none() {
            let path = viper::replace::resolve_glb_path(&want.0);
            match crate::model_file::read(&path, "cart glb")
                .ok()
                .and_then(|b| viper::glb::GlbAsset::from_bytes_with_coords(&b, viper::glb::CoordSystem::GltfYUp).ok())
            {
                Some(a) => {
                    if let Some(mat) = a
                        .materials
                        .iter()
                        .find(|m| matches!(m.name.as_str(), "CartAtlasV1" | "CartAtlasV2" | "CartAtlasV3" | "CartAtlasV4"))
                    {
                        self.low_seat = mat.name == "CartAtlasV3";
                        self.draft = mat.name == "CartAtlasV4";
                        self.articulated = self.low_seat || self.draft || mat.name == "CartAtlasV2";
                        self.tex = mat.base_color_image.as_ref().and_then(|img| {
                            let decoded = crate::tex_decode::decode_png_rgba8(&img.bytes)?;
                            let name = alloc::format!("cart_atlas_{:x}", viper_rt::sys::now_ms());
                            g.create_texture(&name, decoded.width, decoded.height, decoded.pixels.as_flattened())
                                .ok()
                        });
                        if self.tex.is_none() {
                            viper::log!("horse_cart: failed to load cart atlas");
                            self.failed = true;
                            return;
                        }
                        self.atlas = true;
                    }
                    self.asset = Some(a);
                }
                None => {
                    viper::log!("horse_cart: could not read {path}");
                    self.failed = true;
                    return;
                }
            }
            self.installed_for = Some(want.clone());
            self.hd.push(base);
            if let Some(ft) = viper::native_vehicle::vehicle_frag_type(veh) {
                self.hide_parts(ft);
            }
            // Near the camera the game draws a high-detail fragment of the vehicle (same
            // skeleton, more vertices) instead of this one: watch the fragment draws for it.
            if let Err(e) = crate::draw_spy::install() {
                viper::log!("horse_cart: fragment draw hook: {e}");
            }
            if let Err(e) = crate::pair_guard::install() {
                viper::log!("horse_cart: collision hook: {e}");
            }
        }
        // The game unloads the near bodies when the player walks off, and loads them anew.
        for d in viper::native_vehicle::take_destroyed() {
            self.skipped.retain(|&s| s != d);
            self.shaders.retain(|s| s.0 != d);
            self.bound.retain(|b| b.0 != d);
            let Some(i) = self.hd.iter().position(|&b| b == d) else { continue };
            self.hd.remove(i);
            if i < self.drawn_for.len() {
                self.drawn_for.remove(i);
            }
            if i < self.swaps.len() {
                self.swaps.remove(i);
                if i < self.bound_n {
                    self.bound_n -= 1;
                }
            }
            viper::log!("horse_cart: the game unloaded body {d:#x}; {} left", self.hd.len());
        }
        // New high-detail bodies of this skeleton seen drawn.
        self.wait += dt;
        // (The vehicle replacement empties the hook's list first and hands on what was in it.)
        drawn.extend(crate::draw_spy::take());
        self.drawn_for.resize(self.hd.len(), 0.0);
        for t in &mut self.drawn_for {
            *t += dt;
        }
        for &(_, ft, _) in &drawn {
            if let Some(i) = viper::native_vehicle::frag_type_drawable(ft).and_then(|d| self.hd.iter().position(|&b| b == d)) {
                self.drawn_for[i] = 0.0;
            }
        }
        for &(h, ft, _m) in &drawn {
            let Some(d) = viper::native_vehicle::frag_type_drawable(ft) else {
                continue;
            };
            if viper::native_vehicle::drawable_bone_count(d) == bones && !self.handlers.contains(&h) {
                self.handlers.push(h);
            }
        }
        for &(h, ft, _m) in &drawn {
            let near = |a: usize, b: usize| a.abs_diff(b) < 0x8000;
            if (near(h, veh) || self.handlers.iter().any(|&c| near(h, c))) && !self.diag.contains(&(h, ft)) {
                self.diag.push((h, ft));
                let d = viper::native_vehicle::frag_type_drawable(ft).unwrap_or(0);
                viper::log!(
                    "horse_cart: diag draw handler {h:#x} (veh {veh:#x}) fragType {ft:#x} drawable {d:#x} {} verts {} bones",
                    viper::native_vehicle::drawable_lod0_verts(d),
                    viper::native_vehicle::drawable_bone_count(d)
                );
            }
        }
        for (h, ft, m) in drawn {
            let Some(d) = viper::native_vehicle::frag_type_drawable(ft) else {
                continue;
            };
            if self.hd.contains(&d) || self.skipped.contains(&d) {
                continue;
            }
            if self.handlers.contains(&h) && viper::native_vehicle::drawable_bone_count(d) != bones {
                viper::log!(
                    "horse_cart: also drawn with the cart: fragType {ft:#x} body {d:#x} ({} vertices, {} bones, mask {m:#x})",
                    viper::native_vehicle::drawable_lod0_verts(d),
                    viper::native_vehicle::drawable_bone_count(d)
                );
                // The stock seat and steering wheel are separate fragments.
                let hid = viper::native_vehicle::hide_geometries(d);
                viper::log!("horse_cart: hid {} accessory geometries", hid.len());
                self.hidden.extend(hid);
                self.skipped.push(d);
                crate::drawable_guard::watch(d);
                continue;
            }
            if self.handlers.is_empty() || viper::native_vehicle::drawable_bone_count(d) != bones {
                // Not (yet) known to be drawn with the cart: look again next time.
                continue;
            }
            if viper::native_vehicle::drawable_bone_count(d) == bones {
                viper::log!(
                    "horse_cart: the game draws body {d:#x} (fragType {ft:#x}, {} LOD0 vertices, {bones} bones)",
                    viper::native_vehicle::drawable_lod0_verts(d)
                );
                self.hd.push(d);
                self.hide_parts(ft);
            } else {
                self.skipped.push(d);
            }
        }
        // Once the bodies are found, record only the cart's own draws (the hook keeps 64 distinct
        // fragments a frame, and the rest of the world would crowd the wheels out).
        if false
            && self.wait > 4.0
            && self.handlers.len() == 1
            && crate::draw_spy::WATCH.load(core::sync::atomic::Ordering::Relaxed) == 0
        {
            crate::draw_spy::WATCH.store(self.handlers[0], core::sync::atomic::Ordering::Relaxed);
            viper::log!("horse_cart: watching draw handler {:#x} only", self.handlers[0]);
        }
        if self.wait > 5.0 && !self.spy_report {
            self.spy_report = true;
            viper::log!(
                "horse_cart: fragment draw hook saw {} draws; {} body(ies) of the cart's skeleton, {} draw handler(s); {} draws not kept",
                crate::draw_spy::CALLS.load(core::sync::atomic::Ordering::Relaxed),
                self.hd.len(),
                self.handlers.len(),
                crate::draw_spy::DROPPED.load(core::sync::atomic::Ordering::Relaxed)
            );
        }
        // Write the model into every body not done yet (each gets buffers of its own).
        while self.swaps.len() < self.hd.len() && self.wait >= self.retry_at {
            let drw = self.hd[self.swaps.len()];
            let Some(asset) = self.asset.as_ref() else { return };
            // Without this the game would free the swapped-in mesh as its own, and close.
            if !crate::drawable_guard::watch(drw) {
                viper::log!("horse_cart: body {drw:#x} can't be guarded");
                self.hd.remove(self.swaps.len());
                self.skipped.push(drw);
                continue;
            }
            let opts = viper::native_vehicle::VehicleMeshOptions {
                private_at: 1,
                offset: want.1,
                palette_uvs: !self.atlas,
                cart_wheels: self.atlas,
                collapse_lods: true,
                hide_others: true,
                ..Default::default()
            };
            match viper::native_vehicle::install_vehicle_mesh(drw, asset, &opts) {
                Some(sw) => {
                    viper::log!(
                        "horse_cart: {} written into body {drw:#x} ({} vertices, {} triangles)",
                        want.0,
                        sw.verts,
                        sw.tris
                    );
                    if self.tex.is_none() {
                        if let Some(pal) = sw.palette.as_ref() {
                            let mut px: Vec<u8> = Vec::with_capacity(256 * 2 * 4);
                            for _ in 0..2 {
                                for i in 0..256 {
                                    px.extend_from_slice(&pal.get(i).copied().unwrap_or([255, 255, 255, 255]));
                                }
                            }
                            let name = alloc::format!("horse_cart_pal_{:x}", viper_rt::sys::now_ms() & 0xFFFF_FFFF);
                            self.tex = g.create_texture(&name, 256, 2, &px).ok();
                        }
                    }
                    self.retries = 0;
                    self.swaps.push(sw);
                }
                None => {
                    viper::log!("horse_cart: {} could not be written into body {drw:#x}", want.0);
                    if self.retries < 3 {
                        self.retries += 1;
                        self.retry_at = self.wait + 0.75 * self.retries as f32;
                        break;
                    }
                    self.retries = 0;
                    let d = self.hd.remove(self.swaps.len());
                    self.skipped.push(d);
                    if self.swaps.is_empty() && self.hd.is_empty() {
                        self.failed = true;
                    }
                }
            }
        }
        // Road wheels stream separately from the body. Retry for late or reloaded LODs.
        if model == CADDY && !self.swaps.is_empty() && (self.wait <= dt || (self.wait * 10.0) as u32 != ((self.wait - dt) * 10.0) as u32) {
            for wheel in viper::native_vehicle::caddy_wheel_drawables(veh) {
                let hid = viper::native_vehicle::hide_geometries(wheel);
                if !hid.is_empty() {
                    viper::log!("horse_cart: hid {} road wheel geometries on {wheel:#x}", hid.len());
                    self.hidden.extend(hid);
                }
            }
        }
        if self.bound_n >= self.swaps.len() {
            return;
        }
        let Some(rt) = self.tex else { return };
        if !rt.is_ready(g) {
            return;
        }
        let Some(tp) = viper::native_mesh::resolve_runtime_texture_ptr(g, rt) else {
            return;
        };
        while self.bound_n < self.swaps.len() {
            let sw = &self.swaps[self.bound_n];
            self.bound_n += 1;
            let drw = sw.drawable();
            let shader = atlas_shader(drw, self.atlas && model == CADDY);
            for (mi, gi) in sw.host_slots() {
                if self.atlas || !viper::native_vehicle::geometry_shader_has_diffuse(drw, mi, gi) {
                    if let Some(sidx) = shader {
                        if let Some(old) = viper::native_vehicle::set_geometry_shader(drw, mi, gi, sidx) {
                            self.shaders.push((drw, mi, gi, old));
                        }
                    }
                }
            }
            if let Some(sg) = viper::native_vehicle::drawable_shader_group(drw) {
                let b = viper::native_mesh::TextureBindings {
                    diffuse: Some(tp),
                    bump: None,
                    spec: None,
                };
                let mut backup = viper::native_mesh::ShaderTextureBackup::default();
                let n = viper::native_mesh::bind_shader_group_textures(sg, b, &mut backup);
                viper::log!(
                    "horse_cart: diffuse bound on {drw:#x} ({n} texture slots, {} shaders changed)",
                    self.shaders.len()
                );
                self.bound.push((drw, backup));
            }
        }
    }
}

#[path = "cart_hitch.rs"]
mod cart_hitch;
use crate::driver::Mount;
use cart_hitch::{angle_diff, Draft, Reins, Steer, Trailer};

/// Move blend for a ground speed in m/s: 0 still, 1 walk (~1.7 m/s), 2 trot (~4.5), 3 gallop (~12).
fn blend_for(speed: f32) -> f32 {
    if speed < 0.25 {
        0.0
    } else if speed < 1.7 {
        speed / 1.7
    } else if speed < 4.5 {
        1.0 + (speed - 1.7) / 2.8
    } else {
        (2.0 + (speed - 4.5) / 7.5).min(3.0)
    }
}

impl HorseCart {
    pub fn is_out(&self) -> bool {
        self.cart.is_some() || self.spawning
    }

    /// Where the wagon stands, and how fast it goes.
    pub fn place(&self, g: &Game<'_>) -> Option<(Vec3, f32)> {
        let at = g.entity_from_handle(self.cart?).ok()?.position().ok()?;
        Some((at, self.drive.draft.speed))
    }

    /// What whoever sits beside the driver has to know.
    pub fn bench(&self, g: &Game<'_>) -> Option<Bench> {
        let cart = self.cart?;
        let ent = g.entity_from_handle(cart).ok()?;
        let on = g.player().ok()?.vehicle().ok().flatten().and_then(|v| v.handle().ok()) == Some(cart);
        Some(Bench {
            cart,
            at: ent.position().ok()?,
            right: ent.basis().ok()?[0],
            driven: on && self.drive.mount.is_none() && !self.drive.halt,
            speed: self.drive.draft.speed,
            lean: self.drive.lean,
        })
    }

    /// The other half of the bench is the vehicle's passenger seat: moves it there.
    pub fn ready_bench(&mut self, cart: &viper::Entity<'_>) -> bool {
        /// Between the middles of the two seats. (0.613 in RDR2, where elbows are narrower.)
        const GAP: f32 = 0.68;
        cart.as_vehicle()
            .and_then(|v| viper::native_vehicle::vehicle_ptr(&v))
            .is_some_and(|veh| self.mesh.seat.pair(veh, GAP).is_some())
    }

    /// The key: brings a horse and cart in front of the player, or sends them away.
    pub fn toggle(&mut self, g: &Game<'_>) {
        if self.is_out() {
            self.remove(g);
            let _ = g.notify("Horse and cart sent away");
        } else {
            self.spawning = true;
            self.spawn_tries = 0;
            let _ = g.notify("Bringing a horse and cart...");
        }
    }

    pub fn remove(&mut self, g: &Game<'_>) {
        crate::driver::clear(g.player().map_or(0, |me| viper::native_mesh::ped_skeleton(&me)));
        if core::mem::take(&mut self.drive.steady) > 0.0 {
            if let Ok(me) = g.player().and_then(|me| me.handle()) {
                queue(SET_PED_CAN_RAGDOLL, args(&[&h(me), &[1]]));
            }
        }
        self.drive.mount = None;
        crate::driver::clear_horse(0);
        if let Some((at, was)) = self.drive.size.take() {
            // SAFETY: a model's data, which stays as long as the game runs one of its vehicles.
            unsafe { core::ptr::write_unaligned(at as *mut [[f32; 4]; 3], was) };
        }
        if let Some(cam) = self.drive.test_cam.take() {
            let _ = g.stop_rendering_cameras(0);
            cam.destroy();
        }
        self.mesh.seat.restore();
        for e in [self.horse.take(), self.cart.take()].into_iter().flatten() {
            if let Ok(ent) = g.entity_from_handle(e) {
                let _ = ent.delete();
            }
        }
        self.spawning = false;
        self.setup_done = false;
        self.mesh.restore();
    }

    fn try_spawn(&mut self, g: &Game<'_>) -> Result<(), Error> {
        let me = g.player()?;
        let [right, fwd, _] = me.basis()?;
        let heading = me.heading()?;
        // From the player's hips to the road, so the cart lands on its wheels.
        let at = me.position()? + fwd * 5.0 - Vec3::new(0.0, 0.0, 0.45);
        let cart_model = viper::native_vehicle::model_hash_from_name(&self.settings.cart_model)
            .map(Model::from_hash)
            .ok_or(Error::UnknownModel)?;
        let horse_model = viper::native_vehicle::model_hash_from_name(&self.settings.horse_model)
            .map(Model::from_hash)
            .ok_or(Error::UnknownModel)?;
        // The cart side-on to the player, so the seat is a step away.
        let cart_heading = heading + core::f32::consts::FRAC_PI_2;
        let cart = g.spawn_vehicle(cart_model, at, cart_heading)?;
        let cart_h = cart.handle()?;
        let [cr, cf, cu] = cart.basis()?;
        let o = self.settings.offset;
        let hitch = cart.position()? + cr * o.x + cf * o.y + cu * o.z;
        let horse = match g.spawn_ped_in(horse_model, hitch, cart_heading, Some(HORSE_LOOK)) {
            Ok(p) => p,
            Err(e) => {
                let _ = cart.delete();
                return Err(e);
            }
        };
        let _ = right;
        self.cart = Some(cart_h);
        self.horse = Some(horse.handle()?);
        self.setup_done = false;
        self.drive = Drive::default();
        self.steer = Steer::default();
        self.key_steer = false;
        self.clean_in = 0.0;
        self.horse_health = 0;
        self.last_heading = None;
        self.yaw_rate = 0.0;
        self.gait = -1.0;
        self.retask_in = 0.0;
        viper::log!(
            "horse_cart: spawned {} and {} at {:.1},{:.1},{:.1}",
            self.settings.cart_model,
            self.settings.horse_model,
            at.x,
            at.y,
            at.z
        );
        Ok(())
    }

    /// Queues the calls that keep the horse calm, unhurt and clear of the cart and the player.
    fn queue_setup(&mut self) {
        let Some(horse) = self.horse else {
            return;
        };
        let t = [1u64];
        queue(SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, args(&[&h(horse), &t]));
        queue(SET_ENTITY_INVINCIBLE, args(&[&h(horse), &t]));
        queue(SET_PED_KEEP_TASK, args(&[&h(horse), &t]));
        let f = [0u64];
        queue(SET_ENTITY_CAN_BE_DAMAGED, args(&[&h(horse), &f]));
        queue(SET_PED_CAN_RAGDOLL, args(&[&h(horse), &f]));
        queue(SET_PED_CAN_RAGDOLL_FROM_PLAYER_IMPACT, args(&[&h(horse), &f]));
        // The vehicle under the wagon isn't seen, so it must not break, burn or fall apart.
        if let Some(cart) = self.cart {
            queue(SET_ENTITY_INVINCIBLE, args(&[&h(cart), &t]));
            queue(SET_ENTITY_CAN_BE_DAMAGED, args(&[&h(cart), &f]));
        }
        self.setup_done = true;
    }

    /// Every tick: the horse stands inside the cart's collision, and the exemption doesn't last.
    /// Also wipes off blood, and logs a loss of health (it should never have one).
    fn keep_unhurt(&mut self, g: &Game<'_>, cart: ScriptHandle, horse: ScriptHandle, ped: &viper::Ped<'_>, dt: f32) {
        let t = [1u64];
        let me = g.player().and_then(|p| p.handle()).ok();
        for other in [Some(cart), me].into_iter().flatten() {
            queue(SET_ENTITY_NO_COLLISION_ENTITY, args(&[&h(horse), &h(other), &t]));
            queue(SET_ENTITY_NO_COLLISION_ENTITY, args(&[&h(other), &h(horse), &t]));
        }
        self.clean_in -= dt;
        if self.clean_in <= 0.0 {
            self.clean_in = 1.0;
            queue(CLEAR_PED_BLOOD_DAMAGE, args(&[&h(horse)]));
        }
        if let Ok(now) = ped.health() {
            if now < self.horse_health {
                viper::log!("horse_cart: the horse was hurt: health {} to {now}", self.horse_health);
            }
            self.horse_health = now;
        }
    }

    /// One frame of the RDR2-style wagon: the reins move the horse, the horse pulls the front axle,
    /// and the wagon, its hidden vehicle, the horse and the harness are placed to match.
    fn drive_draft(&mut self, g: &Game<'_>, cart: &viper::Entity<'_>, cart_h: ScriptHandle, horse_h: ScriptHandle, horse: &viper::Ped<'_>, dt: f32) {
        use viper_rt::math::{forward, wrap_angle};
        // In the model's frame: the turntable, and the ground under the wheels.
        const PIVOT: [f32; 2] = [0.001511, 0.891194];
        const GROUND: f32 = -1.08;
        const HIP: f32 = 1.0; // the horse's origin above its hooves
        /// Where the reins are tied when nobody holds them: the wagon's `reins` bone.
        const REIN_REST: [f32; 3] = [-0.493, 2.096, 0.054];
        let hitch = viper::native_vehicle::CART_HITCH;
        let off = self.settings.mesh_offset;
        let (Ok(p), Ok([_, cf, _]), Ok(heading)) = (cart.position(), cart.basis(), cart.heading()) else { return };
        let right_of = |f: Vec3| Vec3::new(f.y, -f.x, 0.0);
        let d = &mut self.drive;
        let now = viper_rt::sys::now_us();
        let dt = d.last.replace(now).map_or(dt, |t| (now.saturating_sub(t) as f32 * 1e-6).clamp(1.0 / 240.0, 0.1));

        if self.settings.test_drive {
            viper::log!("tick: {dt:.4}");
            if let Some(sent) = d.sent {
                viper::log!("bounce: speed {:.1} up {:.3} side {:.3} tilt {:.3} at {:.1} {:.1} {:.2}", d.draft.speed, p.z - sent.z, (p - sent).dot(right_of(forward(d.heading))), cf.z, p.x, p.y, p.z);
            }
        }
        let driving = g.player().ok().and_then(|me| me.vehicle().ok().flatten()?.handle().ok()) == Some(cart_h);
        let mut reins = Reins::default();
        if driving {
            let keys = viper_rt::keys::read_game_keyboard();
            let key = |k: u8| keys.vk_down(k) as i32 as f32;
            let axis = |name| viper::controls::value(g, name).clamp(-1.0, 1.0);
            reins.throttle = axis(viper::control!("INPUT_VEH_ACCELERATE")).max(key(b'W'));
            reins.brake = axis(viper::control!("INPUT_VEH_BRAKE")).max(key(b'S'));
            let ad = key(b'D') - key(b'A');
            reins.steer = if ad != 0.0 { ad } else { axis(viper::control!("INPUT_VEH_MOVE_LR")) };
            // Shift urges the horse on, as does a full trigger on a controller.
            reins.gallop = keys.vk_down(0x10) || (key(b'W') == 0.0 && reins.throttle > 0.97);
            // Getting off: the wagon stops first.
            let exit = viper::control!("INPUT_VEH_EXIT");
            if self.settings.driver && !matches!(d.mount_clips, Some(None)) {
                if d.mount.is_none() && viper::controls::just_pressed(g, exit) {
                    d.halt = true;
                }
                // (Only then: a control that is off can't be seen going down.)
                if d.halt || d.mount.is_some() {
                    viper::controls::disable(g, exit);
                }
            }
            if d.halt || d.mount.is_some() {
                reins = Reins { brake: (d.draft.speed > 0.3) as i32 as f32, ..Reins::default() };
            }
        } else {
            d.halt = false;
        }

        if self.settings.test_drive {
            if d.test_for == 0.0 && !driving {
                if let (Ok(me), Some(v)) = (g.player(), cart.as_vehicle()) {
                    viper::log!("horse_cart: test drive: seating the player: {:?}", me.enter(&v));
                }
            }
            d.test_for += dt;
            let t = d.test_for - 4.0;
            // Down the runway: stand, walk, trot, weave, gallop, stop and back up.
            reins.throttle = if t > 9.0 { 1.0 } else { 0.25 } * (t > 2.0 && t < 40.0) as i32 as f32;
            reins.gallop = t > 32.0;
            reins.steer = match t {
                t if (22.0..22.5).contains(&t) || (23.5..24.0).contains(&t) => 0.7,
                t if (22.5..23.5).contains(&t) => -0.7,
                _ => 0.0,
            };
            reins.brake = (t > 40.0 && t < 47.0) as i32 as f32;
            if t > 48.0 && driving && t % 3.0 < dt {
                viper::log!("horse_cart: test drive: getting off: {:?}", g.player().and_then(|me| me.leave_any_vehicle(0, false).map(|_| ())));
            }
        }

        // The start: the wagon stands where the vehicle does.
        let old = match d.pivot {
            Some(v) => v,
            None => {
                d.heading = heading;
                let f = forward(heading);
                let v = p + right_of(f) * (off[0] + PIVOT[0]) + f * (off[1] + PIVOT[1]);
                let _ = cart.activate_physics();
                Vec3::new(v.x, v.y, p.z)
            }
        };
        // Something solid held the vehicle back: the wagon stops there too.
        let mut old = old;
        if let Some(sent) = d.sent {
            let miss = p - sent;
            let along = miss.dot(forward(d.heading)) * d.draft.speed.signum();
            let flat = (miss.x * miss.x + miss.y * miss.y).powf(0.5);
            // (Further than that it was not held back but never moved: it is put in place below.)
            if flat < 1.5 && flat > 0.35 + d.draft.speed.abs() * 0.04 {
                old = old + Vec3::new(miss.x, miss.y, 0.0);
                d.sent = Some(sent + Vec3::new(miss.x, miss.y, 0.0));
                if along < 0.0 {
                    d.draft.speed *= 0.4;
                }
            }
        }

        // Caught on something for a while: the horse gives up pulling and stands, then may try again.
        let moved = d.was_at.replace(p).map(|was| (p - was).dot(forward(d.heading)) * d.draft.speed.signum());
        let pace = d.draft.speed.abs();
        if pace > 0.8 && moved.is_some_and(|m| m < 0.25 * pace * dt) {
            d.stuck += dt;
        } else {
            d.stuck = (d.stuck - 2.0 * dt).max(0.0);
        }
        if d.stuck > 0.5 {
            viper::log!("horse_cart: the wagon is stuck at {:.1} m/s", d.draft.speed);
            d.stuck = 0.0;
            if d.draft.speed > 0.0 {
                d.balk = 1.2;
            }
            d.draft.speed = 0.0;
            d.draft.accel = 0.0;
        }

        // The horse looks where it is going: it stops for water, a drop or a wall.
        let ground_at = |v: Vec3, z: f32| viper_rt::engine::ground_z(Vec3::new(v.x, v.y, z + 1.6)).filter(|n| z - n < 1.5);
        let speed = d.draft.speed;
        let onward = reins.throttle > 0.0 || speed > 0.05;
        let was = d.refused;
        d.refused = false;
        if d.pivot.is_some() && (onward || reins.brake > 0.0) {
            // Once it has refused it wants to see a bit further before it goes on.
            let more = if was { 2.0 } else { 0.0 };
            let (from, dir, near, far) = if onward {
                let dir = forward(d.heading + d.draft.yoke);
                (old + dir * (hitch[1] - PIVOT[1]), dir, 1.5, 3.0 + more + speed * 0.4 + speed * speed / 16.0)
            } else {
                let back = forward(d.heading) * -1.0;
                (old + back * Draft::BASE, back, 1.4, 1.4)
            };
            // From the ground it stands on, in short steps: no steeper than a bank (stairs are).
            let stands = ground_at(from, old.z).unwrap_or(old.z);
            let (mut z, mut at, mut step) = (stands, near, near);
            // How far ahead of the horse's middle it is clear.
            let mut free = f32::MAX;
            let mut why = String::new();
            loop {
                let spot = from + dir * at;
                match viper_rt::engine::ground_z(Vec3::new(spot.x, spot.y, z + 1.6)) {
                    Some(n) if z - n < 1.5 && n - z < 0.12 + 0.35 * step => z = n,
                    // Far off there may be no ground yet because the game hasn't loaded it.
                    None if at > 8.0 => {}
                    n => {
                        d.refused = true;
                        free = at - step;
                        why = match n {
                            Some(n) => format!("the ground goes {:+.2} m in {step:.1} m, {at:.1} m ahead", n - z),
                            None => format!("no ground {at:.1} m ahead"),
                        };
                    }
                }
                if d.refused || at >= far {
                    break;
                }
                step = (far - at).min(1.5);
                at += step;
            }
            if onward && !d.refused {
                // The chest, and the shafts either side of it.
                let across = right_of(dir);
                for s in [0.0, -0.5, 0.5] {
                    let side = from + across * s;
                    let chest = Vec3::new(side.x, side.y, stands + 1.3);
                    let to = Vec3::new(side.x + dir.x * far, side.y + dir.y * far, z + 1.3);
                    if let Ok(Some(hit)) = g.raycast(chest, to, viper::query::Hits::MAP, None) {
                        d.refused = true;
                        free = free.min((hit.position - chest).length());
                        why = format!("something solid {free:.1} m ahead");
                    }
                }
            }
            // One odd look is not enough, however near: what is really there was seen from further off.
            d.doubt = if d.refused { d.doubt + 1 } else { 0 };
            if d.refused && !was && d.doubt < 4 {
                d.refused = false;
            }
            if d.refused && !was {
                viper::log!("horse_cart: ahead of ({:.0}, {:.0}): {why}", from.x, from.y);
            }
            // Its mind made up, it stops for a moment even if the way looks clear again.
            d.balk = if d.refused { d.balk.max(0.5) } else { (d.balk - dt).max(0.0) };
            d.refused |= onward && d.balk > 0.0;
            if d.refused {
                if onward {
                    // It can always stop before it gets there: its nose is 1.5 m ahead.
                    let most = (2.0 * 8.0 * (free - 1.7).max(0.0)).powf(0.5);
                    if speed > most {
                        d.draft.speed = most;
                        d.draft.accel = d.draft.accel.min(0.0);
                    }
                    reins.throttle = 0.0;
                    reins.brake = (speed > 0.3) as i32 as f32;
                    if speed <= 0.3 {
                        d.draft.speed = 0.0;
                    }
                } else {
                    reins.brake = 0.0;
                    d.draft.speed = 0.0;
                }
            }
        }
        if d.refused != was {
            viper::log!("horse_cart: the horse {} at {speed:.1} m/s", if d.refused { "refuses to go on" } else { "is willing again" });
        }

        let (rein, yoke) = (d.draft.rein, d.draft.yoke);
        d.draft.load = self.load;
        let turn = d.draft.step(reins, dt);
        let swing = d.draft.yoke - yoke;
        if d.pivot.is_some() && swing.abs() > 1e-4 {
            // It doesn't swing its shoulder into a wall or onto steps either.
            let dir = forward(d.heading + yoke);
            let from = old + dir * (hitch[1] - PIVOT[1]);
            let to = from - right_of(dir) * (0.8 * swing.signum());
            let stands = ground_at(from, old.z).unwrap_or(old.z);
            let steep = !matches!(ground_at(to, stands), Some(n) if n - stands < 0.4);
            let up = Vec3::new(0.0, 0.0, stands + 1.3);
            let flat = |v: Vec3| Vec3::new(v.x, v.y, 0.0) + up;
            if steep || matches!(g.raycast(flat(from), flat(to), viper::query::Hits::MAP, None), Ok(Some(_))) {
                d.draft.rein = rein;
                d.draft.yoke = yoke;
            }
        }
        let yoke_was = d.heading + d.draft.yoke;
        let next = old + forward(yoke_was) * (d.draft.speed * dt);
        d.heading = wrap_angle(d.heading + turn);
        let (f, r) = (forward(d.heading), right_of(forward(d.heading)));
        let yaw_horse = d.heading + d.draft.yoke;
        let hf = forward(yaw_horse);
        for (i, side) in [-0.944, 0.944, -0.865, 0.865].into_iter().enumerate() {
            let roll = if i < 2 { d.draft.speed * dt } else { d.draft.speed * dt * forward(d.draft.yoke).y };
            // Turning left, the right wheel goes further.
            d.travel[i] += (roll + side * turn) as f64;
        }

        // The ground under the axles, both sides, and under the horse.
        let ground = |v: Vec3| viper_rt::engine::ground_z(Vec3::new(v.x, v.y, old.z + 1.6)).filter(|z| (z - old.z).abs() < 3.0);
        let front = ground(next).unwrap_or(old.z);
        let rear_at = next - f * Draft::BASE;
        let rear = ground(rear_at).unwrap_or(front);
        let mid = next - f * (Draft::BASE * 0.5);
        let (lz, rz) = (ground(mid - r * 0.9).unwrap_or(front), ground(mid + r * 0.9).unwrap_or(front));
        let ease = (dt / 0.10).min(1.0);
        let first = d.pivot.is_none();
        let to = |now: f32, want: f32| if first { want } else { now + (want - now) * ease };
        d.pitch = to(d.pitch, ((front - rear) / Draft::BASE).clamp(-0.5, 0.5));
        d.roll = to(d.roll, ((lz - rz) / 1.8).clamp(-0.35, 0.35));
        let z = to(old.z, front);
        let pivot = Vec3::new(next.x, next.y, z);
        d.pivot = Some(pivot);

        // The wagon's axes, tilted with the ground, and where that puts the hidden vehicle.
        let unit = |v: Vec3| v * (1.0 / v.length().max(1e-6));
        let wf = unit(f + Vec3::new(0.0, 0.0, d.pitch));
        let wr = unit(r - Vec3::new(0.0, 0.0, d.roll) - wf * (r - Vec3::new(0.0, 0.0, d.roll)).dot(wf));
        let wu = Vec3::new(wr.y * wf.z - wr.z * wf.y, wr.z * wf.x - wr.x * wf.z, wr.x * wf.y - wr.y * wf.x);
        let at = [off[0] + PIVOT[0], off[1] + PIVOT[1], off[2] + GROUND];
        let target = pivot - wr * at[0] - wf * at[1] - wu * at[2];
        let go = target - p;
        let mut velocity = None;
        if first || go.length() > 1.5 + d.draft.speed.abs() * 0.1 {
            d.placed += 1;
            let _ = cart.set_position(target);
            let _ = cart.set_velocity(Vec3::ZERO);
        } else {
            // Standing still puts its physics to sleep, and a sleeping body ignores its velocity.
            if d.draft.speed != 0.0 || go.length() > 0.01 {
                let _ = cart.activate_physics();
            }
            // It goes as the wagon goes, and makes up a quarter of what it is off by. The velocity
            // can take effect a frame late: making up all of it each frame then overshoots, back and
            // forth without end (the whole wagon shook, and hurt whoever sat on it).
            let should = d.sent.unwrap_or(p);
            let full = self.settings.test_late && (d.test_for / 5.0) as usize % 2 == 1;
            let part = if full { 1.0 } else { 0.25 };
            let mut v = (target - should + (should - p) * part) * (1.0 / dt);
            if self.settings.test_late {
                viper::log!("late: old {full}");
                core::mem::swap(&mut v, &mut d.held);
            }
            velocity = Some(v);
        }
        d.sent = Some(target);
        let pitch = d.pitch.atan2(1.0);
        let roll = -d.roll.atan2(1.0);
        let bits = |v: f32| v.to_bits() as u64;
        // A vector is two cells of two floats.
        let turned = [bits(pitch) | bits(-roll) << 32, bits(d.heading)];
        // Turning it stops it dead, so its velocity has to come after that: both go to the same place,
        // in this order. (Set right here it was wiped out in some sessions, whichever thread ran last.)
        queue(SET_ENTITY_ROTATION, args(&[&h(cart_h), &turned, &[2, 1]]));
        if let Some(v) = velocity {
            queue(SET_VELOCITY, args(&[&h(cart_h), &[bits(v.x), bits(v.y), bits(v.z)]]));
        }
        d.wheels_off_in -= dt;
        if d.wheels_off_in <= 0.0 {
            d.wheels_off_in = 1.0;
            queue(SET_VEHICLE_GRAVITY, args(&[&h(cart_h), &[0]]));
        }

        // The horse, between the shafts. It moves by itself until the frame is drawn, so correct
        // for how far it had strayed (in the wagon's frame) since it was last put there.
        let hr = right_of(hf);
        let lead = hitch[1] - PIVOT[1];
        let spot = pivot + hf * lead + hr * (hitch[0] - PIVOT[0]);
        let hz = ground(spot).unwrap_or(z);
        let horse_to = Vec3::new(spot.x, spot.y, hz + HIP);
        let rel = |v: Vec3, o: Vec3| [(v - o).dot(r), (v - o).dot(f), v.z - o.z];
        let mut stray = [0.0; 3];
        if let (Some(was), Ok(now)) = (d.horse_at, horse.position()) {
            let now = rel(now, p);
            stray = [now[0] - was[0], now[1] - was[1], now[2] - was[2]];
            for k in 0..2 {
                // (Pulling against something solid only throws it about more.)
                if stray[k].abs() < 0.4 {
                    d.drift[k] = (d.drift[k] - stray[k] * 0.25).clamp(-0.8, 0.8);
                }
            }
        }
        d.horse_at = Some(rel(horse_to, target));
        // Put inside something solid it is thrown out again every frame, up and down and from side
        // to side. So it stops colliding there, until the wagon has taken it a few steps away.
        let worst = stray.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        d.thrown = if (0.4..4.0).contains(&worst) { d.thrown + 1 } else { 0 };
        if let Some(there) = d.wedged {
            let gone = horse_to - there;
            if Vec3::new(gone.x, gone.y, 0.0).length() > 2.5 {
                d.wedged = None;
                d.thrown = 0;
                queue(SET_ENTITY_COLLISION, args(&[&h(horse_h), &[1, 1, 0]]));
                viper::log!("horse_cart: the horse is clear again");
            }
        } else if d.thrown >= 3 {
            d.wedged = Some(horse_to);
            d.drift = [0.0; 2];
            queue(SET_ENTITY_COLLISION, args(&[&h(horse_h), &[0, 1, 0]]));
            viper::log!("horse_cart: the horse is wedged ({:.2},{:.2},{:.2} off)", stray[0], stray[1], stray[2]);
        }
        // Something solid holds the horse: it can't pull the wagon past itself.
        if d.wedged.is_none() && stray[1] * d.draft.speed < 0.0 && (0.5..4.0).contains(&stray[1].abs()) {
            d.draft.speed *= 0.5;
        }
        // The harness and the shafts go with the horse the game shows, not the one meant to be
        // there. (Within a hand's width that is only the step between two frames.)
        for k in 0..3 {
            let off = stray[k].clamp(-2.5, 2.5);
            let past = off.signum() * (off.abs() - 0.15).max(0.0);
            d.pushed[k] = to(d.pushed[k], past);
        }
        let shown = horse_to + r * d.pushed[0] + f * d.pushed[1] + Vec3::new(0.0, 0.0, d.pushed[2]);
        let _ = horse.set_position(horse_to + r * d.drift[0] + f * d.drift[1]);
        let _ = horse.set_heading(yaw_horse);
        let speed = d.draft.speed;
        let blend = blend_for(speed.max(0.0));

        // The harness: from the horse's rest pose through its live bones to the vehicle's frame.
        let skel = viper::native_mesh::ped_skeleton(horse);
        if skel != d.skel || d.bones.is_empty() {
            d.skel = skel;
            d.bones.clear();
            let names = self.mesh.asset.as_ref().map(|a| a.joint_names.clone()).unwrap_or_default();
            let (bp, bq) = (viper::bone_rig::bind_object_positions(skel), viper::bone_rig::bind_object_rotations(skel));
            for n in &names {
                let found = viper::native_mesh::skeleton_bone_index(skel, viper::glb::bones::joaat_lower(n))
                    .and_then(|i| Some((i as usize, (*bp.get(i as usize)?)?, (*bq.get(i as usize)?)?)));
                match found {
                    Some(b) => d.bones.push(b),
                    None => {
                        viper::log!("horse_cart: the horse has no {n}");
                        d.bones.clear();
                        break;
                    }
                }
            }
            viper::log!("horse_cart: harness on {} bones of skeleton {skel:#x}: {:?}", d.bones.len(), d.bones.first());
        }
        let idx: Vec<usize> = d.bones.iter().map(|b| b.0).collect();
        // RDR2's horse walks, trots and canters as the wagon goes, and leans into it to get it moving
        // or uphill.
        let gaits = d.gaits.get_or_insert_with(|| {
            let path = viper::replace::resolve_glb_path("Cart06Horse.anim");
            let gaits = crate::model_file::read(&path, "cart horse").ok().and_then(|b| crate::gaits::Gaits::parse(&b));
            viper::log!("horse_cart: horse animation {path}: {}", if gaits.is_some() { "loaded" } else { "not there" });
            if let (true, Err(e)) = (gaits.is_some(), crate::driver::install()) {
                viper::log!("horse_cart: skinning hook: {e}");
                return None;
            }
            gaits
        });
        let (fore, hind) = (ground(spot + hf * 0.75), ground(spot - hf * 0.75));
        let rise = if let (Some(a), Some(b)) = (fore, hind) { ((a - b) / 1.5).clamp(-0.4, 0.4) } else { 0.0 };
        d.slope = to(d.slope, rise);
        if self.settings.test_drive {
            viper::log!("horse: off {:.3} {:.3} {:.3}", stray[0], stray[1], stray[2]);
        }
        let pull = ((d.draft.accel - 0.8) / 2.5).max((d.slope - 0.05) / 0.1);
        let step = gaits.as_ref().filter(|_| skel != 0).and_then(|g| {
            let (pose, much) = g.step(&mut d.walk, speed, (turn + d.draft.yoke - yoke) / dt, pull, dt)?;
            // Standing, it is the game's: it looks about and tosses its head.
            if much < 0.01 {
                return None;
            }
            crate::driver::set_horse(skel, &g.bones, pose.tilted(d.slope.atan2(1.0)), much, &idx)
        });
        let walks = step.is_some();
        if !walks {
            crate::driver::clear_horse(skel);
        }
        let posed = step.or_else(|| viper::bone_rig::posed_objects(skel, &idx));
        let harness = posed.filter(|v| !v.is_empty()).map(|posed| {
            let col = |v: Vec3| [v.dot(wr), v.dot(wf), v.dot(wu)];
            let (ex, ey, ez, eo) = (col(hr), col(hf), col(Vec3::new(0.0, 0.0, 1.0)), col(shown - target));
            posed
                .iter()
                .zip(&d.bones)
                .map(|(&(pos, rot), &(_, bind, bind_rot))| {
                    let (a, b) = (quat_rows(rot), quat_rows(bind_rot));
                    let mut m = [[0.0f32; 4]; 3];
                    for i in 0..3 {
                        // Row i of (entity axes) x (posed) x (rest inverse).
                        let e = [ex[i], ey[i], ez[i]];
                        let ea = [0, 1, 2].map(|k| e[0] * a[0][k] + e[1] * a[1][k] + e[2] * a[2][k]);
                        for k in 0..3 {
                            m[i][k] = ea[0] * b[k][0] + ea[1] * b[k][1] + ea[2] * b[k][2];
                        }
                        m[i][3] = eo[i] + e[0] * pos[0] + e[1] * pos[1] + e[2] * pos[2]
                            - (m[i][0] * bind[0] + m[i][1] * bind[1] + m[i][2] * bind[2]);
                    }
                    m
                })
                .collect::<Vec<_>>()
        });
        // The horse's bones are as they were last drawn: the next frame shows them one step further
        // (at a gallop the head bobs by centimetres in that time). RDR2's gaits are this frame's own,
        // but the harness is written over the buffer the last frame is still drawn from, so it would
        // show a step before the horse does and sink into its back: it gets the last frame's pose.
        let hold = !self.settings.test_lag || (d.test_for / 4.0) as usize % 2 == 1;
        if self.settings.test_lag && walks {
            viper::log!("harness: held {hold}");
        }
        let harness = harness.map(|now| {
            let ahead = if !walks && d.harness_was.len() == now.len() {
                now.iter().zip(&d.harness_was).map(|(a, b)| {
                    core::array::from_fn(|i| core::array::from_fn(|k| a[i][k] + (a[i][k] - b[i][k]).clamp(-0.08, 0.08)))
                }).collect()
            } else if walks && hold && d.harness_was.len() == now.len() {
                d.harness_was.clone()
            } else {
                now.clone()
            };
            d.harness_was = now;
            ahead
        });
        // The shafts hang on the horse: over uneven ground they tilt at their hinge to stay beside it.
        let high = (shown - pivot - wu * HIP).dot(wu);
        let arm = hitch[1] - viper::native_vehicle::SHAFT_HINGE[0];
        d.shafts = to(d.shafts, high.atan2(arm).clamp(-0.45, 0.45));
        let pose = viper::native_vehicle::CartPose {
            shafts: d.shafts,
            travel: d.travel,
            body: 0.0,
            yoke: d.draft.yoke,
            pivot: [at[0], at[1]],
            cargo: self.cargo,
        };
        // The reins end in her hands, or are tied to the footboard.
        let held = if driving && d.seated > 0.0 { crate::driver::hands() } else { None };
        let hands = held.and_then(|hands| {
            let me = g.player().ok()?;
            let (at, [mr, mf, mu], [cr, cf, cu]) = (me.position().ok()?, me.basis().ok()?, cart.basis().ok()?);
            Some(hands.map(|v| {
                let w = at + mr * v[0] + mf * v[1] + mu * v[2] - p;
                [w.dot(cr), w.dot(cf), w.dot(cu)]
            }))
        });
        let rest = [-0.02, 0.02].map(|x| [off[0] + REIN_REST[0] + x, off[1] + REIN_REST[1], off[2] + REIN_REST[2]]);
        let want = hands.unwrap_or(rest);
        let k = if hands.is_some() && d.seated >= 1.0 { 1.0 } else { (dt / 0.2).min(1.0) };
        let hands = d.hands.get_or_insert(want);
        for (now, want) in hands.iter_mut().flatten().zip(want.iter().flatten()) {
            *now += (want - *now) * k;
        }
        let hands = *hands;
        // Only the bodies the game draws (it has one each for near and far): writing them all costs
        // several milliseconds a frame.
        let any = self.mesh.drawn_for.iter().any(|&t| t < 0.5);
        for (i, swap) in self.mesh.swaps.iter_mut().enumerate() {
            if !any || self.mesh.drawn_for.get(i).is_none_or(|&t| t < 0.5) {
                swap.pose_cart(pose, harness.as_deref(), &hands);
            }
        }

        // RDR2's driver: sits, leans with the wagon, works the reins and looks back to reverse.
        let clips = d.clips.get_or_insert_with(|| {
            let path = viper::replace::resolve_glb_path("Cart06Driver.anim");
            let clips = crate::model_file::read(&path, "cart driver").ok().and_then(|b| crate::driver::Clips::parse(&b));
            viper::log!("horse_cart: driver animation {path}: {}", if clips.is_some() { "loaded" } else { "not there" });
            if let Err(e) = crate::driver::install() {
                viper::log!("horse_cart: skinning hook: {e}");
                return None;
            }
            clips
        });
        let accel = (speed - d.was_speed) / dt;
        d.was_speed = speed;
        d.clock += dt;
        let lean = [
            (-turn / dt * speed / 5.0).clamp(-1.0, 1.0),
            (-accel / 6.0).clamp(-1.0, 1.0),
            (speed < -0.2) as i32 as f32,
        ];
        for (now, want) in d.lean.iter_mut().zip(lean) {
            *now += (want - *now) * (dt / 0.35).min(1.0);
        }
        let mut pose_off = None;
        if d.size.is_none() {
            // In the model's data at +0x20: a sphere (centre, radius), then the least and greatest
            // corner (whose fourth numbers are draw distances and stay).
            if let Some(at) = cart.model().ok().map(|m| viper_rt::engine::archetype_ptr(m.hash())).filter(|&a| a != 0).map(|a| a + 0x20) {
                // SAFETY: the live vehicle's model data, longer than this.
                let was = unsafe { core::ptr::read_unaligned(at as *const [[f32; 4]; 3]) };
                let [ball, low, high] = was;
                if (1.0..3.5).contains(&ball[3]) && (0..3).all(|i| low[i] < high[i] && (-4.0..4.0).contains(&low[i]) && (-4.0..4.0).contains(&high[i])) {
                    // The bed's end to the horse's nose.
                    let now = [[0.0, -0.3, 0.6, 4.8], [-1.3, -4.4, low[2].min(-0.4), low[3]], [1.3, 3.8, 2.2, high[3]]];
                    // SAFETY: as above.
                    unsafe { core::ptr::write_unaligned(at as *mut [[f32; 4]; 3], now) };
                    d.size = Some((at, was));
                } else {
                    viper::log!("horse_cart: the vehicle's size reads {was:?}: left alone");
                    d.size = Some((at, was));
                }
            }
        }
        let mount_clips = d.mount_clips.get_or_insert_with(|| {
            let path = viper::replace::resolve_glb_path("Cart06Mount.anim");
            let clips = crate::model_file::read(&path, "cart mount").ok().and_then(|b| crate::driver::Mount::parse(&b));
            viper::log!("horse_cart: getting on and off {path}: {}", if clips.is_some() { "loaded" } else { "not there" });
            clips
        });
        let mut mounting = false;
        if let (true, Some(moves), Some(clips), Ok(me)) = (self.settings.driver, mount_clips.as_ref(), clips.as_ref(), g.player()) {
            // The clips' frame: on the ground, below the front of the seat.
            let origin = target + wr * off[0] + wf * (off[1] + 1.937) + wu * (off[2] - 1.08);
            let world = |v: [f32; 3]| origin + wr * v[0] + wf * v[1] + wu * v[2];
            let place = me.position().unwrap_or(origin) - origin;
            let place = [place.dot(wr), place.dot(wf), place.dot(wu)];
            let facing = wrap_angle(me.heading().unwrap_or(0.0) - d.heading);
            if d.mount.is_none() && !driving && speed.abs() < 0.3 && place[0].hypot(place[1]) < 7.5 && place[2].abs() < 2.5 {
                let enter = viper::controls::ENTER;
                if viper::controls::just_pressed(g, enter) {
                    // The way up that starts nearest to where and how she stands.
                    let side = if place[0] < 0.0 { 0 } else { Mount::SIDE };
                    let from = |c: usize| {
                        let s = moves.first(c);
                        ([place[0] - s.at[0], place[1] - s.at[1], 0.0], wrap_angle(facing - s.heading))
                    };
                    let cost = |c: usize| {
                        let (p, h) = from(c);
                        p[0].hypot(p[1]) + 0.5 * h.abs()
                    };
                    let way = (side..side + Mount::WAYS).min_by(|&a, &b| cost(a).total_cmp(&cost(b))).unwrap_or(side);
                    viper::log!("horse_cart: getting on by way {way} from {place:.2?} facing {facing:.2}, off {:.2?}", from(way));
                    d.mount = Some(Mounting { on: true, clips: [way, side + Mount::WAYS], t: 0.0, off: from(way), after: None });
                }
                if d.mount.is_some() {
                    viper::controls::disable(g, enter);
                }
            }
            if d.halt && d.mount.is_none() && speed.abs() < 0.35 {
                d.halt = false;
                d.draft.speed = 0.0;
                if let Some(v) = cart.as_vehicle() {
                    viper::log!("horse_cart: getting off: {:?}", me.leave_vehicle_warp(&v).map(|_| ()));
                    d.mount = Some(Mounting { on: false, clips: [Mount::OFF, Mount::OFF + 1], t: 0.0, off: ([0.0; 3], 0.0), after: None });
                }
            }
            if let Ok(id) = me.handle() {
                if d.mount.is_some() {
                    if d.steady <= 0.0 {
                        queue(SET_PED_CAN_RAGDOLL, args(&[&h(id), &[0]]));
                    }
                    d.steady = 1.5;
                } else if d.steady > 0.0 {
                    d.steady -= dt;
                    if d.steady <= 0.0 {
                        queue(SET_PED_CAN_RAGDOLL, args(&[&h(id), &[1]]));
                    }
                }
            }
            let mut done = false;
            if let Some(m) = d.mount.as_mut() {
                mounting = true;
                viper::controls::disable(g, viper::controls::ENTER);
                let (one, two) = (moves.seconds(m.clips[0]), moves.seconds(m.clips[1]));
                m.t += dt;
                let mut s = if m.t < one { moves.at(m.clips[0], m.t) } else { moves.at(m.clips[1], m.t - one) };
                // From where she stood onto the clip's way.
                let k = 1.0 - (m.t / (one * 0.7)).clamp(0.0, 1.0);
                let k = k * k * (3.0 - 2.0 * k);
                let turned = m.off.1 * k;
                let arm = [s.hips[0] - s.at[0], s.hips[1] - s.at[1]];
                let (sin, cos) = (crate::libm_sin(turned), crate::libm_cos(turned));
                s.hips[0] = s.at[0] + arm[0] * cos - arm[1] * sin;
                s.hips[1] = s.at[1] + arm[0] * sin + arm[1] * cos;
                // From the right she ends on the passenger's side, and moves over.
                let over = if m.on && m.clips[0] >= Mount::SIDE { -0.62 * ((m.t - one - two * 0.6) / (two * 0.4)).clamp(0.0, 1.0) } else { 0.0 };
                for i in 0..2 {
                    let by = m.off.0[i] * k + if i == 0 { over } else { 0.0 };
                    s.at[i] += by;
                    s.hips[i] += by;
                }
                // On the ground, the real ground.
                let mut lift = 0.0;
                if s.at[2] < 1.35 {
                    let flat = world([s.at[0], s.at[1], 0.0]);
                    if let Some(n) = viper_rt::engine::ground_z(Vec3::new(flat.x, flat.y, flat.z + 1.0)).filter(|n| (n - flat.z).abs() < 0.8) {
                        lift = (n - flat.z) * ((1.35 - s.at[2]) / 0.35).clamp(0.0, 1.0);
                    }
                }
                let up = Vec3::new(0.0, 0.0, lift);
                let (at, hips) = (world(s.at) + up, world(s.hips) + up - Vec3::new(0.0, 0.0, 0.07)); // her legs are shorter
                let yaw = (d.heading + turned) * 0.5;
                let turn = viper::facial::quat_mul([0.0, 0.0, crate::libm_sin(yaw), crate::libm_cos(yaw)], s.turn);
                if m.after.is_none() {
                    if !driving {
                        if let Ok(id) = me.handle() {
                            queue(SET_ENTITY_NO_COLLISION_ENTITY, args(&[&h(id), &h(cart_h), &[1]]));
                            queue(SET_ENTITY_NO_COLLISION_ENTITY, args(&[&h(cart_h), &h(id), &[1]]));
                        }
                        let _ = me.set_position(at);
                        let _ = me.set_heading(wrap_angle(d.heading + s.heading + turned));
                        let _ = me.set_velocity(Vec3::ZERO);
                    }
                    if m.t >= one + two {
                        m.after = Some(0.0);
                        if let (true, false, Some(v)) = (m.on, driving, cart.as_vehicle()) {
                            viper::log!("horse_cart: on: {:?}", me.put_in_vehicle(&v, viper::Seat::Driver));
                        }
                    }
                }
                // Into and out of what comes before and after: RDR2's driver, or the game's own.
                let sit = clips.pose(d.clock, d.draft.rein, d.lean[0], d.lean[1], d.lean[2]);
                let rest = |bone: &u32| clips.bones.iter().position(|b| b == bone).map(|i| sit[i]);
                let start = (m.t / 0.25).min(1.0);
                let end = m.after.map_or(0.0, |t| (t / 0.35).min(1.0));
                let skel = viper::native_mesh::ped_skeleton(&me);
                let ped = me.handle().map_or(0, |id| viper_rt::engine::entity_from_script_handle(id.0));
                if skel != 0 && ped != 0 {
                    let much = if m.on { start * (1.0 - end) } else { 1.0 - end };
                    let pose = moves.bones.iter().zip(&s.pose).map(|(b, &q)| match rest(b) {
                        Some(r) if m.on && end > 0.0 => crate::driver::mix(q, r, end),
                        Some(r) if !m.on && start < 1.0 => crate::driver::mix(r, q, start),
                        _ => q,
                    }).collect();
                    let blend = if m.on { start } else { 1.0 - end };
                    crate::driver::set(skel, &moves.bones, pose, blend, Some((ped, [hips.x, hips.y, hips.z], turn, much)));
                }
                if let Some(t) = m.after.as_mut() {
                    *t += dt;
                    done = *t > 0.36;
                }
            }
            if self.settings.test_road && viper::debug::enabled() {
                // For the test pictures: from the side she gets on.
                if d.mount.is_some() && !done {
                    if d.test_cam.is_none() {
                        d.test_cam = g.create_camera(target, g.rendered_camera().rotation, 50.0).ok();
                    }
                    if let Some(cam) = d.test_cam {
                        let _ = cam.look_at(world([-4.2, 2.6, 2.1]), world([-0.8, 0.0, 1.3]));
                        let _ = g.render_cameras(&cam, 0);
                    }
                } else if done {
                    let _ = g.stop_rendering_cameras(0);
                }
            }
            if done {
                d.seated = d.mount.take().is_some_and(|m| m.on) as i32 as f32;
                if d.seated == 0.0 {
                    crate::driver::clear(viper::native_mesh::ped_skeleton(&me));
                }
            }
        }
        if mounting {
            // (She is where the clip has her, not in the game's seat pose.)
        } else if let (true, Some(clips), Ok(me)) = (driving && self.settings.driver, clips.as_ref(), g.player()) {
            // Ease in once the game has her seated.
            d.seated = (d.seated + dt / 0.6).min(1.0);
            let skel = viper::native_mesh::ped_skeleton(&me);
            if skel != 0 {
                let pose = clips.pose(d.clock, d.draft.rein, d.lean[0], d.lean[1], d.lean[2]);
                pose_off = crate::driver::set(skel, &clips.bones, pose, d.seated, None);
            }
        } else if d.seated > 0.0 {
            d.seated = 0.0;
            crate::driver::clear(g.player().map_or(0, |me| viper::native_mesh::ped_skeleton(&me)));
        }
        if self.settings.test_drive {
            // Side, front quarter, close front, and the game's own view, in turn.
            let views = [(4.6, 2.6, 0.7), (3.2, 6.5, 1.0), (1.6, 3.1, 0.9)];
            let k = (d.test_for / 2.5) as usize % 4;
            if d.test_cam.is_none() {
                d.test_cam = g.create_camera(target, g.rendered_camera().rotation, 50.0).ok();
            }
            if let Some(cam) = d.test_cam {
                if let Some(&(side, ahead, up)) = views.get(k) {
                    let seat = target + wf * 0.6 + Vec3::new(0.0, 0.0, 0.6);
                    let from = target - r * side + f * ahead + Vec3::new(0.0, 0.0, up);
                    let _ = cam.look_at(from, if k == 0 { seat + f * 1.2 } else { seat });
                    let _ = g.render_cameras(&cam, 0);
                } else {
                    let _ = g.stop_rendering_cameras(0);
                }
            }
        }

        self.retask_in -= dt;
        if (blend - self.gait).abs() > 0.15 || self.retask_in <= 0.0 {
            let _ = if blend < 0.05 {
                horse.stand_still(None).map(|_| ())
            } else {
                horse.go_to(spot + hf * 30.0, Gait::Blend(blend)).map(|_| ())
            };
            self.gait = blend;
            self.retask_in = 1.0;
        }
        self.log_in -= dt;
        if (self.settings.test_drive || viper::debug::enabled()) && self.log_in <= 0.0 {
            self.log_in = 0.5;
            viper::log!(
                "horse_cart: at {:.2},{:.2},{:.2} to {:.2},{:.2},{:.2} axle {:.2},{:.2},{:.2} ground {:.2} {:.2} {:.2} {:.2} horse {:.2} placed {} dt {:.3}",
                p.x, p.y, p.z, target.x, target.y, target.z, pivot.x, pivot.y, pivot.z, front, rear, lz, rz, hz, self.drive.placed, dt
            );
            viper::log!(
                "horse_cart: draft speed {speed:.1} (contacts lost {}) rein {:.2} yoke {:.2} blend {blend:.2}; vehicle missed by {:.2} m; horse strayed {:.2},{:.2},{:.2} gait {:.2?} strain {:.2} slope {:.2} corrected {:.2},{:.2}; shafts {:.2} pitch {:.2} roll {:.2} (vehicle fwd z {:.2}); heading {:.2} want {:.2}; harness {}; driver off by {:?} after {} writes; hands {:.2?}",
                crate::pair_guard::SAVED.load(core::sync::atomic::Ordering::Relaxed),
                self.drive.draft.rein,
                self.drive.draft.yoke,
                go.length() - speed.abs() * dt,
                stray[0], stray[1], stray[2],
                self.drive.walk.state(), self.drive.walk.strain, self.drive.slope,
                self.drive.drift[0], self.drive.drift[1],
                self.drive.shafts, pitch, roll, cf.z,
                heading, self.drive.heading,
                harness.is_some(),
                pose_off,
                crate::driver::WRITES.load(core::sync::atomic::Ordering::Relaxed),
                hands,
            );
        }
    }

    pub fn tick(&mut self, g: &Game<'_>, dt: f32, drawn: Vec<(usize, usize, usize)>) {
        if self.settings.autospawn > 0.0 && !self.autospawned && g.player().is_ok() {
            self.alive_for += dt;
            if self.alive_for >= self.settings.autospawn {
                // The save can put Lucia back on the deck after the scene's early teleport.
                // Only the road test requests this. Never move the player on a manual spawn.
                if self.settings.test_road {
                    let Ok(player) = g.player() else { return };
                    let Ok(pos) = player.position() else { return };
                    // Southpoint Airfield, beside the south end of the runway.
                    let road = Vec3::new(-2783.0, -4540.0, 2.3);
                    if (pos.x - road.x).abs() > 4.0 || (pos.y - road.y).abs() > 4.0 || (pos.z - road.z).abs() > 2.0 {
                        viper::log!("horse_cart: moving player to road before test spawn");
                        let _ = player.teleport(road);
                        self.alive_for = self.settings.autospawn - 3.0;
                        return;
                    }
                    viper::log!("horse_cart: road test player at {:.1},{:.1},{:.1}", pos.x, pos.y, pos.z);
                }
                self.autospawned = true;
                viper::log!("horse_cart: cart_autospawn");
                self.toggle(g);
            }
        }
        if self.spawning {
            match self.try_spawn(g) {
                Ok(()) => self.spawning = false,
                Err(Error::ModelStreaming) if self.spawn_tries < 600 => self.spawn_tries += 1,
                Err(e) => {
                    self.spawning = false;
                    viper::log!("horse_cart: spawn failed: {e:?}");
                    let _ = g.notify(&alloc::format!("Horse and cart unavailable: {e:?}"));
                }
            }
            return;
        }
        let (Some(cart_h), Some(horse_h)) = (self.cart, self.horse) else {
            return;
        };
        let (Ok(cart), Ok(horse)) = (g.entity_from_handle(cart_h), g.entity_from_handle(horse_h)) else {
            viper::log!("horse_cart: the cart or the horse is gone");
            self.remove(g);
            return;
        };
        let Some(horse) = horse.as_ped() else { return };
        let dt = dt.clamp(1.0 / 240.0, 0.1);
        self.keep_unhurt(g, cart_h, horse_h, &horse, dt);
        if !self.setup_done {
            self.queue_setup();
        }
        if let Some(veh) = cart.as_vehicle().and_then(|v| viper::native_vehicle::vehicle_ptr(&v)) {
            let model = cart.model().map(|m| m.hash()).unwrap_or(0);
            self.mesh.tick(g, veh, model, &self.settings, dt, drawn);
        }
        let (Ok(p), Ok([cr, cf, cu]), Ok(heading), Ok(vel)) = (cart.position(), cart.basis(), cart.heading(), cart.velocity()) else {
            return;
        };
        if self.mesh.draft && !self.mesh.swaps.is_empty() {
            self.drive_draft(g, &cart, cart_h, horse_h, &horse, dt);
            return;
        }
        let o = self.settings.offset;
        // Forward speed only: backing up, the horse stands (it can't walk backwards).
        let fwd_speed = vel.x * cf.x + vel.y * cf.y + vel.z * cf.z;
        let offset = self.settings.mesh_offset;
        let px = offset[0] + 0.001511;
        let py = if self.mesh.articulated {
            offset[1] + 0.891194
        } else {
            self.settings.pivot
        };
        let pivot = p + cr * px + cf * py;
        let rig = &mut self.mesh.trailer;
        let reset = rig.pivot.is_none_or(|prev| prev.distance(pivot) > 5.0);
        if reset {
            rig.body_heading = heading;
            rig.horse_heading = heading;
            rig.pivot = Some(pivot);
            self.yaw_rate = 0.0;
            self.last_heading = None;
            self.steer = Steer::default();
        }
        if let Some(last) = self.last_heading {
            let rate = angle_diff(heading, last) / dt;
            self.yaw_rate += (rate - self.yaw_rate) * (dt / 0.14).min(1.0);
        }
        self.last_heading = Some(heading);
        let driving = g.player().ok().and_then(|me| me.vehicle().ok().flatten()?.handle().ok()) == Some(cart_h);
        let lr = viper::control!("INPUT_VEH_MOVE_LR");
        // A key is full lock at once. Ease it, and hand the game the eased value too, so the cart
        // turns in as it would on a stick. A stick's own input reaches the game untouched.
        let mut target = 0.0;
        if driving {
            let keys = viper_rt::keys::read_game_keyboard();
            let (a, d) = (keys.vk_down(b'A'), keys.vk_down(b'D'));
            if a || d {
                self.key_steer = true;
                target = (d as i32 - a as i32) as f32;
            } else if self.key_steer && self.steer.value.abs() < 0.02 {
                self.key_steer = false;
            }
            // While the keys steer, the control reads back what was set here: don't follow that.
            if !self.key_steer {
                target = viper::controls::value(g, lr).clamp(-1., 1.);
            }
        } else {
            self.key_steer = false;
            // Pushed, towed or rolling: lean the way the cart turns.
            target = (-self.yaw_rate * fwd_speed.signum() * 0.72).clamp(-1.0, 1.0);
        }
        let time = if self.key_steer { self.settings.steer_time } else { 0.35 };
        let eased = self.steer.step(target, if time > 0.0 { time } else { 1.0 }, dt);
        if self.key_steer && time > 0.0 {
            queue(SET_CONTROL_VALUE_NEXT_FRAME, args(&[&[0, lr.hash() as u64, eased.to_bits() as u64]]));
        }
        let steer = -eased * 0.50 * (fwd_speed.abs() / 0.45).min(1.0);
        rig.pose.pivot = [px, py];
        rig.follow(pivot, heading, steer * self.settings.lead, dt);
        if !self.mesh.articulated {
            rig.pose.body = 0.0;
            rig.pose.yoke = 0.0;
        }
        for swap in &mut self.mesh.swaps {
            swap.pose_cart(rig.pose, None, &[[0.0; 3]; 2]);
        }
        let horse_heading = rig.horse_heading;
        let s = crate::libm_sin(rig.pose.yoke);
        let c = crate::libm_cos(rig.pose.yoke);
        let hdir = cf * c - cr * s;
        let hitch = pivot + hdir * (o.y - py) + (cr * c + cf * s) * (o.x - px) + cu * o.z;
        let blend = blend_for(fwd_speed.max(0.0));
        if self.mesh.low_seat && !self.mesh.swaps.is_empty() {
            if let Some(veh) = cart.as_vehicle().and_then(|v| viper::native_vehicle::vehicle_ptr(&v)) {
                // Source seat_dside_f in wagon space, rotated with the bed.
                let s = crate::libm_sin(rig.pose.body);
                let c = crate::libm_cos(rig.pose.body);
                let dx = offset[0] - 0.306566 - px;
                let dy = offset[1] + 1.516614 - py;
                let target = [px + c * dx - s * dy, py + s * dx + c * dy, offset[2] + 0.186016];
                let _ = self.mesh.seat.apply(veh, target, rig.pose.body);
            }
        }
        if self.settings.set_each_frame {
            let _ = horse.set_position(hitch);
            let _ = horse.set_heading(horse_heading);
        }
        // A new task resets the gait, so only when the gait changes or now and then.
        self.retask_in -= dt;
        if (blend - self.gait).abs() > 0.15 || self.retask_in <= 0.0 {
            let ahead = hitch + hdir * 30.0;
            let _ = if blend < 0.05 {
                horse.stand_still(None).map(|_| ())
            } else {
                horse.go_to(ahead, Gait::Blend(blend)).map(|_| ())
            };
            self.gait = blend;
            self.retask_in = 1.0;
        }
        self.log_in -= dt;
        if self.log_in <= 0.0 {
            self.log_in = 2.0;
            let hp = horse.position().unwrap_or(hitch);
            viper::log!(
                "horse_cart: speed {fwd_speed:.1} m/s blend {blend:.2}; steer {target:.2} eased {eased:.2} game {:.2} yaw {:.2} rad/s; horse {:.2} m from the hitch",
                viper::controls::value(g, lr),
                self.yaw_rate,
                ((hp.x - hitch.x).powi(2) + (hp.y - hitch.y).powi(2)).sqrt()
            );
        }
    }
}
