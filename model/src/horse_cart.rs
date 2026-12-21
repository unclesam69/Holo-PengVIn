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

fn queue(hash: u64, args: Vec<u64>) {
    with_queue(|q| q.push(QueuedCall { hash, args }));
}

/// Takes the queued calls (the mod's tick runs them).
pub fn take_queued() -> Vec<QueuedCall> {
    with_queue(core::mem::take)
}

// Hashes from the game's native table (ViceHook SDK's natives.h for GTA VI 1.0.2.1).
const SET_ENTITY_NO_COLLISION_ENTITY: u64 = 0x7DDC3C721FC840F9; // (Entity, Entity, BOOL)
const SET_BLOCKING_OF_NON_TEMPORARY_EVENTS: u64 = 0x9268240B607556B2; // (Ped, BOOL)
const SET_ENTITY_INVINCIBLE: u64 = 0x3BD903475A3C78C9; // (Entity, BOOL)
const SET_PED_KEEP_TASK: u64 = 0xF043FD1068E2C789; // (Ped, BOOL)
const SET_PED_CAN_RAGDOLL: u64 = 0xA95AB1D54ED7C88F; // (Ped, BOOL)
const SET_PED_CAN_RAGDOLL_FROM_PLAYER_IMPACT: u64 = 0x16F545DA2066C11A; // (Ped, BOOL)

fn h(e: ScriptHandle) -> [u64; 2] {
    e.0
}

fn args(parts: &[&[u64]]) -> Vec<u64> {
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
    /// The look written into the cart (`cart_glb`, in the models folder; empty: the game's own).
    pub glb: String,
    /// Where that model sits in the cart's frame: right, forward, up (metres).
    pub mesh_offset: [f32; 3],
    /// Seconds after the player is in control to bring the cart out by itself (0: only the key;
    /// for scripted tests).
    pub autospawn: f32,
    pub test_road: bool,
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
            glb: String::from("Cart06.glb"),
            mesh_offset: [0.0, -1.61, 0.68],
            autospawn: 0.0,
            test_road: false,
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
        if let Some(v) = get("cart_glb").map(unq) {
            self.glb = if v == "off" {
                String::new()
            } else {
                String::from(v.trim_start_matches("glb:"))
            };
        }
        self.test_road = get("cart_test_road").map(unq).as_deref() == Some("true");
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
    /// The cart's look: the model written into the golf cart, and what it changed.
    mesh: CartMesh,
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
    trailer: Trailer,
    seat: viper::native_vehicle::CartSeat,
    retry_at: f32,
    retries: u8,
    /// Original material bindings to restore on removal.
    bound: Vec<(usize, viper::native_mesh::ShaderTextureBackup)>,
    /// Geometry shaders changed to one that samples a diffuse texture: (drawable, model, geometry, old).
    shaders: Vec<(usize, usize, usize, u16)>,
    /// Gave up for these settings (logged once).
    failed: bool,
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
        for (sg, backup) in self.bound.drain(..) {
            let _ = sg;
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
        self.installed_for = None;
        self.failed = false;
        self.hd.clear();
        self.skipped.clear();
        self.handlers.clear();
        self.wait = 0.0;
        self.asset = None;
        self.bound_n = 0;
        self.spy_report = false;
    }

    /// Installs the settings' model into `veh` (a vehicle pointer) if it isn't yet, then binds its
    /// diffuse texture once the game has it.
    fn tick(&mut self, g: &Game<'_>, veh: usize, model: u64, settings: &Settings, dt: f32) {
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
                        .find(|m| matches!(m.name.as_str(), "CartAtlasV1" | "CartAtlasV2" | "CartAtlasV3"))
                    {
                        self.low_seat = mat.name == "CartAtlasV3";
                        self.articulated = self.low_seat || mat.name == "CartAtlasV2";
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
        }
        // New high-detail bodies of this skeleton seen drawn.
        self.wait += dt;
        let drawn = crate::draw_spy::take();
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
                "horse_cart: fragment draw hook saw {} draws; {} body(ies) of the cart's skeleton, {} draw handler(s)",
                crate::draw_spy::CALLS.load(core::sync::atomic::Ordering::Relaxed),
                self.hd.len(),
                self.handlers.len()
            );
        }
        // Write the model into every body not done yet (each gets buffers of its own).
        while self.swaps.len() < self.hd.len() && self.wait >= self.retry_at {
            let drw = self.hd[self.swaps.len()];
            let Some(asset) = self.asset.as_ref() else { return };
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
        const CADDY: u64 = 0x7859_cdc2_6928_ce2d;
        if model == CADDY && !self.swaps.is_empty() && (self.wait <= dt || self.wait as u32 != (self.wait - dt) as u32) {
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
            let diffuse = viper::native_vehicle::diffuse_shaders(drw);
            // On the close caddy body, shader 10 samples the atlas without the
            // stock vehicle detail pattern. Lower LODs use a different table.
            let shader = if self.atlas && model == CADDY && diffuse.contains(&10) {
                Some(10)
            } else {
                diffuse.first().copied()
            };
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
                self.bound.push((sg, backup));
            }
        }
    }
}

#[path = "cart_hitch.rs"]
mod cart_hitch;
use cart_hitch::{angle_diff, Trailer};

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
        let horse = match g.spawn_ped(horse_model, hitch, cart_heading) {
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
    fn queue_setup(&mut self, g: &Game<'_>) {
        let (Some(cart), Some(horse)) = (self.cart, self.horse) else {
            return;
        };
        let Ok(me) = g.player().and_then(|p| p.handle()) else { return };
        let t = [1u64];
        queue(SET_ENTITY_NO_COLLISION_ENTITY, args(&[&h(horse), &h(cart), &t]));
        queue(SET_ENTITY_NO_COLLISION_ENTITY, args(&[&h(cart), &h(horse), &t]));
        queue(SET_ENTITY_NO_COLLISION_ENTITY, args(&[&h(horse), &h(me), &t]));
        queue(SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, args(&[&h(horse), &t]));
        queue(SET_ENTITY_INVINCIBLE, args(&[&h(horse), &t]));
        queue(SET_PED_KEEP_TASK, args(&[&h(horse), &t]));
        let f = [0u64];
        queue(SET_PED_CAN_RAGDOLL, args(&[&h(horse), &f]));
        queue(SET_PED_CAN_RAGDOLL_FROM_PLAYER_IMPACT, args(&[&h(horse), &f]));
        self.setup_done = true;
    }

    pub fn tick(&mut self, g: &Game<'_>, dt: f32, _seen_frag_types: &[usize]) {
        if self.settings.autospawn > 0.0 && !self.autospawned && g.player().is_ok() {
            self.alive_for += dt;
            if self.alive_for >= self.settings.autospawn {
                // The save can put Lucia back on the deck after the scene's early teleport.
                // Only the road test requests this. Never move the player on a manual spawn.
                if self.settings.test_road {
                    let Ok(player) = g.player() else { return };
                    let Ok(pos) = player.position() else { return };
                    let road = Vec3::new(-2302.4, -5552.7, 3.442);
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
        if !self.setup_done {
            self.queue_setup(g);
        }
        if let Some(veh) = cart.as_vehicle().and_then(|v| viper::native_vehicle::vehicle_ptr(&v)) {
            let model = cart.model().map(|m| m.hash()).unwrap_or(0);
            self.mesh.tick(g, veh, model, &self.settings, dt);
        }
        let (Ok(p), Ok([cr, cf, cu]), Ok(heading), Ok(vel)) = (cart.position(), cart.basis(), cart.heading(), cart.velocity()) else {
            return;
        };
        let o = self.settings.offset;
        // Forward speed only: backing up, the horse stands (it can't walk backwards).
        let fwd_speed = vel.x * cf.x + vel.y * cf.y + vel.z * cf.z;
        let dt = dt.clamp(1.0 / 240.0, 0.1);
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
        }
        if let Some(last) = self.last_heading {
            let rate = angle_diff(heading, last) / dt;
            self.yaw_rate += (rate - self.yaw_rate) * (dt / 0.14).min(1.0);
        }
        self.last_heading = Some(heading);
        let input = if g.player().ok().and_then(|me| me.vehicle().ok().flatten()?.handle().ok()) == Some(cart_h) {
            viper::controls::value(g, viper::control!("INPUT_VEH_MOVE_LR")).clamp(-1., 1.)
        } else {
            0.0
        };
        let steer = if input.abs() > 0.04 {
            -input * 0.50
        } else {
            self.yaw_rate * fwd_speed.signum() * 0.36
        };
        let steer = steer * (fwd_speed.abs() / 0.45).min(1.0);
        rig.pose.pivot = [px, py];
        rig.follow(pivot, heading, steer * self.settings.lead, dt);
        if !self.mesh.articulated {
            rig.pose.body = 0.0;
            rig.pose.yoke = 0.0;
        }
        for swap in &mut self.mesh.swaps {
            swap.pose_cart(rig.pose);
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
                "horse_cart: speed {fwd_speed:.1} m/s blend {blend:.2}; horse {:.2} m from the hitch",
                ((hp.x - hitch.x).powi(2) + (hp.y - hitch.y).powi(2)).sqrt()
            );
        }
    }
}
