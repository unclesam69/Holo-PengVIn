//! A lead in a model of the mod's own: built into the player's own ped while that lead is played, and
//! otherwise on a companion that comes along with the wagon (`companion`). One mod, one lead: what other
//! mods do is only known from their events (`wagon_api`).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

use pengvin_mod::Host;
use viper::facial::{FacialController, FacialPose, FacialPreset};
use viper::native_mesh::{self, NativePedMeshSwap};
use viper::schedule::Flow;
use viper::{Error, Game, Key, Mod, Model, Ped, ScriptHandle, Vec3};
use wagon_api::{Claim, News, Wagon};

use crate::companion::{Companion, Lines};
use crate::look::read_look;
use crate::settings::{apply_native, Settings, Watched};
use crate::{glue, hair, model_file, skin_hook, INSTALL_HOLD_FRAMES, JASON, LUCIA};

/// How often the player's own ped is looked for beside them while they play as another model (s), for
/// how long after a change, and how near.
const PARK_POLL: f32 = 0.25;
const PARK_SCAN: f32 = 3.0;
const PARK_RADIUS: f32 = 4.0;
/// Frames without anything of them before an outfit comes off, and how many at most until the next is on.
const VEIL_FRAMES: u32 = 3;
const VEIL_MOST: u32 = 900;
/// The same in a scene: someone who takes longer to load is shown as the game has them, until the model can go on.
const VEIL_SCENE: u32 = 240;
/// So near the camera (m) the lead gets the model while someone else is played, and so far away they lose it again.
const GUEST_NEAR: f32 = 45.0;
const GUEST_FAR: f32 = 90.0;
/// How long the game has to redo a character whose hair came off, ms; and in a scene, where each moment of it is seen.
const REDO: u64 = 1500;
const REDO_SCENE: u64 = 500;

/// Who a character mod puts in whose place.
pub struct Lead {
    pub name: &'static str,
    /// The menu speaks of him, not of her.
    pub he: bool,
    /// The lead they replace, and the other one.
    pub model: Model,
    pub other: Model,
    /// The settings file in the data folder's `mods`, and the model it means if it names none.
    pub settings: &'static str,
    pub glb: &'static str,
    pub lines: Lines,
    pub menu_key: Option<Key>,
    /// **Animations of their own go here.** Called with the skeleton right before the game skins the
    /// body (`skin_hook::BODY`), on any thread: it may change the pose, best through a
    /// `pose::Slot`, which puts the game's own pose back at the next tick. Only called for the mod's own
    /// character, and not while the wagon poses them. (Note what `skin_hook` says about that moment:
    /// for the player the frame's animation may not be done yet.)
    pub animate: Option<skin_hook::Before>,
    /// The clips of a way of moving of their own, beside the model (`style`).
    pub style: Option<&'static str>,
    /// The movements of their tail, beside the model as well (`viper::chains::Tails`).
    pub tail: Option<&'static str>,
    /// What the model files of their outfits are called in the menu, the best first.
    pub outfits: &'static [(&'static str, &'static str)],
    /// The same for models that better ones have replaced. They have a page of their own, with every file no
    /// one has named.
    pub deprecated: &'static [(&'static str, &'static str)],
}

// --- What the other mods say (on another thread than the mod's frame) ------------------------------------

static WAGON: Wagon = Wagon::new();

/// Whether the horse and cart is switched on (a mod of its own, not one of the characters').
pub fn wagon_there() -> bool {
    WAGON.is_there()
}

#[derive(Default)]
struct Mail {
    news: Vec<News>,
    claims: Vec<Claim>,
    companions: Vec<(u64, Option<[u64; 2]>)>,
    /// Someone asked who has a model of their own.
    asked: bool,
}

static MAIL: Mutex<Mail> = Mutex::new(Mail { news: Vec::new(), claims: Vec::new(), companions: Vec::new(), asked: true });

fn mail() -> std::sync::MutexGuard<'static, Mail> {
    MAIL.lock().unwrap_or_else(|e| e.into_inner())
}

fn on_ready(json: &str) {
    let had = WAGON.is_there();
    if !WAGON.ready(json) {
        viper::log!("the horse and cart mod is of another version: {json}");
    } else if !had {
        viper::log!("the wagon mod is there");
    }
}

fn on_news(json: &str) {
    let mut m = mail();
    if let Some(n) = News::read(json).filter(|_| m.news.len() < 32) {
        m.news.push(n);
    }
}

fn on_claim(json: &str) {
    if let Some(c) = Claim::read(json) {
        mail().claims.push(c);
    }
}

fn on_companion(json: &str) {
    if let Some(c) = wagon_api::read_companion(json) {
        mail().companions.push(c);
    }
}

fn on_asked(_: &str) {
    mail().asked = true;
}

// --- The place for animations ----------------------------------------------------------------------------

static ANIMATE: AtomicUsize = AtomicUsize::new(0);
/// The mod's own character (on the player, on the companion), while nobody else poses them.
static FREE: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

fn before_body(skel: usize) {
    if FREE.iter().any(|f| f.load(Relaxed) == skel) {
        // SAFETY: only `hooks` stores here, a `Before`; the hook is only staged with one.
        let f: skin_hook::Before = unsafe { core::mem::transmute(ANIMATE.load(Relaxed)) };
        f(skel);
    }
}

/// The hooks and events of a character mod. While it is being loaded.
pub fn hooks(host: &Host, lead: &'static Lead) -> Result<(), String> {
    crate::style::set_files(lead.style, lead.tail);
    ANIMATE.store(lead.animate.map_or(0, |f| f as usize), Relaxed);
    let body = lead.animate.map(|_| before_body as skin_hook::Before);
    skin_hook::stage_or_warn(host, skin_hook::Wants { parts: None, body, matrices: true });
    glue::listen(host, wagon_api::READY, on_ready);
    glue::listen(host, wagon_api::NEWS, on_news);
    glue::listen(host, wagon_api::CLAIMS, on_claim);
    glue::listen(host, wagon_api::CHARACTERS, on_asked);
    glue::listen(host, wagon_api::COMPANION, on_companion);
    glue::emit(wagon_api::HELLO, "{}");
    glue::emit(wagon_api::CHARACTERS, "{}");
    Ok(())
}

/// The mod is stopped: the lead has no model of their own any more.
pub fn stop(lead: &Lead) {
    glue::emit(wagon_api::CLAIMS, &Claim { lead: lead.model.hash(), model: String::new(), ready: true }.json());
    glue::emit(wagon_api::COMPANION, &wagon_api::companion_json(lead.model.hash(), None));
}

/// The objects at a ped's hands.
fn held_by<'g>(g: &'g Game<'_>, ped: &Ped<'_>) -> Vec<viper::Object<'g>> {
    let skel = native_mesh::ped_skeleton(ped);
    let hands: Vec<usize> = ["SKEL_L_Hand", "SKEL_R_Hand"].iter()
        .filter_map(|n| native_mesh::skeleton_bone_index(skel, viper::glb::bones::joaat_lower(n)))
        .filter(|&i| i >= 0)
        .map(|i| i as usize)
        .collect();
    let (Some(at), Ok(p), Ok([r, f, u])) = (viper::bone_rig::posed_objects(skel, &hands), ped.position(), ped.entity().basis()) else {
        return Vec::new();
    };
    let hands: Vec<Vec3> = at.iter().map(|(t, _)| p + r * t[0] + f * t[1] + u * t[2]).collect();
    g.objects_near(p, 2.0).into_iter()
        .filter(|o| o.entity().position().is_ok_and(|o| hands.iter().any(|h| (o - *h).length() < 0.25)))
        .collect()
}

// --- The character -----------------------------------------------------------------------------------------

/// Getting out of clothes the game put on.
#[derive(Default)]
struct Costume {
    /// The outfit asked for, and since when (ms).
    wait: Option<(viper::appearance::ModelOutfit, u64)>,
    /// How often it was put on without our parts coming back, and when last.
    tries: u32,
    last: u64,
    /// How often they did come back of late, and since when that is counted: a scene may insist on its costume.
    backs: u32,
    since: u64,
}

/// An outfit said to be on may take this long until all its parts are loaded, ms. (Asking again begins that anew.)
const LOADS: u64 = 6000;
/// So many frames an outfit has for its parts to appear before it is taken for one without ours.
const PATIENCE: u32 = 30;
/// So often within `INSISTS` ms she gets out of a costume; then the scene has its way.
const BACKS: u32 = 6;
const INSISTS: u64 = 20_000;

impl Costume {
    /// Our parts are on again.
    fn done(&mut self, now: u64) {
        if self.wait.take().is_none() && self.tries == 0 {
            return;
        }
        if now.saturating_sub(self.since) > INSISTS {
            (self.backs, self.since) = (0, now);
        }
        (self.tries, self.last) = (0, 0);
        self.backs += 1;
    }

    fn given_up(&self, now: u64) -> bool {
        self.tries >= 2 || self.backs >= BACKS && now.saturating_sub(self.since) <= INSISTS
    }
}

pub struct Character {
    pub lead: &'static Lead,
    file: Watched,
    /// Whether the lead wears the model (toml `enabled`, the `toggle` key).
    pub enabled: bool,
    /// What the file last said about that: a file changed otherwise leaves the key's choice alone.
    file_enabled: Option<bool>,
    /// What the model is built with (`Settings::build_key`).
    build: Option<u64>,
    /// toml `native_mesh`.
    native: bool,
    /// The model file, and where it sits (only for the older way of one part, `native_multi = false`).
    pub glb: String,
    scale: f32,
    z_offset: f32,
    /// Test runs only (toml `test_lead`, with `debug`): who the player is turned into. Who is played is the
    /// game's business: the ped made here is none of the story's leads, and no switch works from it.
    test_lead: Option<Model>,
    test_lead_begun: bool,
    invincible: bool,
    no_ragdoll: bool,
    /// The ped last put in the lead's default outfit, the one being dressed (and since when), and whether
    /// it was done again right before this install.
    dressed: Option<ScriptHandle>,
    dress: Option<(ScriptHandle, viper::appearance::ModelOutfit, u64)>,
    redressed: bool,
    swap: Option<NativePedMeshSwap>,
    swap_key: Option<(usize, String)>,
    failed_ped: Option<usize>,
    tex_seq: u32,
    retries: u32,
    outfit_refusals: u32,
    retry_at: u64,
    /// Frames undrawn before the install, frames until drawn again after it, and frames spent
    /// waiting for a new outfit that fits.
    install_hold: u32,
    unhide_in: u32,
    /// Frames since they were made see-through for a change of outfit (None: they aren't).
    veiled: Option<u32>,
    /// Whom we made invisible.
    hidden: Option<ScriptHandle>,
    costume: Costume,
    follow_hold: u32,
    /// The files said to be unusable, each once.
    told: Vec<String>,
    frames: u32,
    /// The player's own ped, left standing while they play as another model.
    parked: Vec<ScriptHandle>,
    park_scan: f32,
    park_was: bool,
    park_timer: f32,
    pub facial: FacialController,
    facial_time: f32,
    pub companion: Companion,
    /// What the other lead's mod says about them.
    their_claim: Option<Claim>,
    their_companion: Option<ScriptHandle>,
    /// What was last said about ours.
    claimed: Option<Claim>,
    announced: Option<ScriptHandle>,
    cam_mode: u8,
    cam_far: f32,
    cam_turn: f32,
    cam_npc: usize,
    cam: Option<viper::Camera>,
    dump: bool,
    /// Counts down to the first look at the player's skeleton; the model goes in after it.
    probe_in: f32,
    probed: bool,
    /// Test runs only: `tick_debug_story`.
    story: (u32, u32),
    /// The lead beside the camera while someone else is played: in a scene, or along on a mission. The model is on them then.
    guest: Option<ScriptHandle>,
    /// Who was hidden for the model to go on, so that it is done once and they can't stay unseen.
    awaited: Option<ScriptHandle>,
    /// What the character was made of a frame ago (`native_mesh::outfit_now`), while the model waits to go on.
    made: Option<u64>,
}

impl Character {
    fn new(lead: &'static Lead) -> Self {
        Self {
            lead,
            file: Watched::new(lead.settings),
            enabled: false,
            file_enabled: None,
            build: None,
            native: true,
            glb: String::from(lead.glb),
            scale: 1.0,
            z_offset: 0.0,
            test_lead: None,
            test_lead_begun: false,
            invincible: false,
            no_ragdoll: false,
            dressed: None,
            dress: None,
            redressed: false,
            swap: None,
            swap_key: None,
            failed_ped: None,
            tex_seq: 0,
            retries: 0,
            outfit_refusals: 0,
            retry_at: 0,
            install_hold: 0,
            unhide_in: 0,
            veiled: None,
            hidden: None,
            costume: Costume::default(),
            follow_hold: 0,
            told: Vec::new(),
            frames: 0,
            parked: Vec::new(),
            park_scan: 0.0,
            park_was: false,
            park_timer: 0.0,
            facial: FacialController::new(),
            facial_time: 0.0,
            companion: Companion::default(),
            their_claim: None,
            their_companion: None,
            claimed: None,
            announced: None,
            cam_mode: 0,
            cam_far: 4.8,
            cam_turn: 0.0,
            cam_npc: 0,
            cam: None,
            dump: false,
            probe_in: 3.0,
            probed: false,
            story: (0, 0),
            guest: None,
            awaited: None,
            made: None,
        }
    }

    pub fn tick(&mut self, g: &Game<'_>, dt: f32) {
        let mail = core::mem::take(&mut *mail());
        self.read_mail(&mail);
        self.frames = self.frames.wrapping_add(1);
        self.probe(g, dt);
        self.find_guest(g);
        self.keep_player(g);
        self.tick_parked(g, dt);
        for note in model_file::take_notes() {
            let _ = g.notify(&note);
        }
        if core::mem::take(&mut self.dump) {
            if let Ok(me) = g.player() {
                native_mesh::dump_host_geometry(&me);
            }
        }
        if let Some(s) = self.file.poll(dt) {
            self.apply(g, &s);
        }
        if self.probed {
            self.tick_player_mesh(g);
        }
        if viper::debug::enabled() && self.frames % 60 == 0 {
            self.log_scene(g);
            tick_debug_story(g, &mut self.story.0, &mut self.story.1);
        }
        self.tick_facial(g, dt);
        self.tick_companion(g, mail.news);
        self.publish(g, mail.asked);
        self.tick_debug_camera(g);
        tick_debug_ride(g);
    }

    /// At once (the mod is going).
    pub fn remove(&mut self, g: &Game<'_>) {
        self.cam_mode = 0;
        self.tick_debug_camera(g);
        tick_debug_ride(g);
        self.companion.remove(g, &WAGON);
        self.show(g);
        self.restore(g);
        skin_hook::close();
    }

    /// Puts the model on or takes it off.
    pub fn set_enabled(&mut self, g: &Game<'_>, on: bool) {
        self.enabled = on;
        if !on {
            self.restore(g);
        } else {
            (self.failed_ped, self.retries) = (None, 0);
        }
    }

    /// Changes a setting in the file, which is then read again. (`value` as it stands there.)
    pub fn write_setting(&mut self, key: &str, value: &str) -> bool {
        self.file.write(key, value)
    }

    fn read_mail(&mut self, mail: &Mail) {
        for c in mail.claims.iter().filter(|c| c.lead == self.lead.other.hash()) {
            if self.their_claim.as_ref().map(|t| &t.model) != Some(&c.model) {
                viper::log!("{}: {}", model_label(self.lead.other), if c.model.is_empty() { "as the game has them" } else { &c.model });
            }
            self.their_claim = Some(c.clone()).filter(|c| !c.model.is_empty());
        }
        for (_, ped) in mail.companions.iter().filter(|c| c.0 == self.lead.other.hash()) {
            self.their_companion = ped.map(ScriptHandle);
            // Taken for the player's own ped before it was known who they are: they show themselves.
            self.parked.retain(|h| Some(*h) != self.their_companion);
        }
    }

    /// Tells the others what changed, or all of it if someone asked.
    fn publish(&mut self, g: &Game<'_>, asked: bool) {
        let mine = g.player().and_then(|me| me.model()).is_ok_and(|m| m.hash() == self.lead.model.hash());
        let claim = Claim {
            lead: self.lead.model.hash(),
            model: if self.enabled && self.native { self.glb.clone() } else { String::new() },
            ready: !mine || self.failed_ped.is_some() || self.swap.as_ref().is_some_and(|s| s.is_textured()),
        };
        if asked || self.claimed.as_ref() != Some(&claim) {
            glue::emit(wagon_api::CLAIMS, &claim.json());
            self.claimed = Some(claim);
        }
        let ped = self.companion.handle();
        if asked || self.announced != ped {
            glue::emit(wagon_api::COMPANION, &wagon_api::companion_json(self.lead.model.hash(), ped.map(|h| h.0)));
            self.announced = ped;
        }
        // Whom the mod's own animations may move.
        let posed = WAGON.state().is_some_and(|s| s.is(wagon_api::DRIVEN | wagon_api::MOUNTING));
        let wearer = self.wearer(g);
        let me = wearer.as_ref().filter(|_| self.swap.is_some() && !posed).map_or(0, |me| native_mesh::ped_skeleton(me));
        FREE[0].store(me, Relaxed);
        let theirs = self.companion.free_skeleton(g);
        FREE[1].store(theirs, Relaxed);
        let seen = g.player().ok().filter(|_| self.swap.is_some() && self.guest.is_none());
        let skel = seen.as_ref().map_or(0, |me| native_mesh::ped_skeleton(me));
        crate::style::eyes(g, seen.as_ref().map(|me| &**me), skel);
        // Who wears the model just now, for a way of moving of their own.
        if let Some(p) = wearer.filter(|_| me != 0) {
            crate::style::tick(g, Some(&p));
        } else {
            crate::style::tick(g, self.companion.get(g).filter(|_| theirs != 0).as_ref());
        }
        if self.swap.is_none() && !self.companion.is_on() {
            skin_hook::close();
        }
    }

    fn probe(&mut self, g: &Game<'_>, dt: f32) {
        self.probe_in -= dt;
        if self.probed {
            // Now and then while debugging.
            if viper::debug::enabled() && self.probe_in <= -20.0 {
                self.probe_in = 0.0;
                if let Ok(me) = g.player() {
                    viper::bone_rig::BoneRig::log_skeleton(&me);
                }
            }
        } else if self.probe_in <= 0.0 {
            self.probed = true;
            if let Ok(me) = g.player() {
                viper::bone_rig::BoneRig::log_skeleton(&me);
                if self.native {
                    native_mesh::probe_ped(g, &me);
                }
            }
        }
    }

    /// `test_lead`, the outfit the model needs, and the player's safety for tests.
    fn keep_player(&mut self, g: &Game<'_>) {
        // Kept on: loading a save (or a story switch) puts the story character back, so the
        // player is switched again whenever it isn't the chosen model, outside cutscenes and loading.
        if let Some(want) = self.test_lead.filter(|_| self.frames % 20 == 0 && crate::natives::world_up() && !g.cutscene_active()) {
            match g.player().and_then(|me| me.entity().model()) {
                Ok(m) if m.hash() == want.hash() => self.test_lead_begun = true,
                // The other lead with a model of their own: `test_lead` only chose who to begin as.
                Ok(m) if self.test_lead_begun && self.has_own_model(m) => {}
                Ok(_) => match g.set_player_model(want) {
                    Ok(()) => {
                        viper::log!("playing as {}", model_label(want));
                    }
                    Err(Error::ModelStreaming) => {}
                    Err(e) => {
                        viper::log!("play as {}: {e}", model_label(want));
                        self.test_lead = None;
                    }
                },
                Err(_) => {}
            }
        }
        self.tick_dress(g);
        if self.frames % 30 != 0 {
            return;
        }
        if let Ok(me) = g.player() {
            if self.invincible {
                let _ = me.set_invincible(true);
            }
            if self.no_ragdoll {
                let _ = me.set_can_ragdoll(false);
            }
        }
    }

    /// Who is to wear the model: the player, if the lead is played, and else the one near the camera.
    fn wearer<'g>(&self, g: &'g Game<'_>) -> Option<Ped<'g>> {
        let who = match self.guest {
            Some(h) => h,
            None => g.player().ok()?.entity().handle().ok()?,
        };
        g.entity_from_handle(who).ok()?.as_ped().filter(|p| p.model().is_ok_and(|m| m.hash() == self.lead.model.hash()))
    }

    /// The game's scenes are often played by people of their own: the lead in the picture isn't the player then. Looks for
    /// that one, and changes over when it is another.
    fn find_guest(&mut self, g: &Game<'_>) {
        let there = self.guest.is_none() || self.wearer(g).is_some();
        if there && self.frames % 6 != 0 {
            return;
        }
        let Ok(me) = g.player() else { return };
        let played = me.model().is_ok_and(|m| m.hash() == self.lead.model.hash());
        // (On the wagon they come along by themselves: `companion`.)
        let wanted = self.probed && self.enabled && self.native && !played && WAGON.state().is_none() && self.companion.handle().is_none();
        let mut now = None;
        if wanted {
            let cam = g.rendered_camera().position;
            let mut near: Vec<(f32, ScriptHandle)> = g.peds().iter().filter_map(|p| {
                let e = p.entity();
                e.model().ok().filter(|m| m.hash() == self.lead.model.hash())?;
                let h = e.handle().ok()?;
                let d = (e.position().ok()? - cam).length();
                (d.is_finite() && !self.parked.contains(&h) && self.their_companion != Some(h)).then_some((d, h))
            }).collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            let kept = near.iter().find(|n| Some(n.1) == self.guest && n.0 < GUEST_FAR).copied();
            let first = near.first().filter(|n| n.0 < GUEST_NEAR).copied();
            now = match (kept, first) {
                // (Two of them near each other: the first stays, unless the other is clearly the one that is looked at.)
                (Some(k), Some(f)) if f.0 + 10.0 < k.0 => Some(f.1),
                (Some(k), _) => Some(k.1),
                (None, f) => f.map(|f| f.1),
            };
        }
        if now == self.guest {
            return;
        }
        viper::log!("{}: the model is for {}", self.lead.name, match now {
            Some(_) => "the one in the picture, who isn't played",
            None if played => "the player again",
            None => "nobody just now",
        });
        self.show(g);
        self.restore(g);
        self.guest = now;
        (self.awaited, self.dress, self.retries, self.retry_at) = (None, None, 0, 0);
    }

    /// Whether the menu key is meant for this one: not while the other lead is played and has a mod of their own for it.
    pub fn is_meant(&self, g: &Game<'_>) -> bool {
        self.their_claim.is_none() || !g.player().and_then(|me| me.model()).is_ok_and(|m| m.hash() == self.lead.other.hash())
    }

    /// Whether `m` is a lead with a model of their own, from this mod or another.
    fn has_own_model(&self, m: Model) -> bool {
        if m.hash() == self.lead.model.hash() {
            return self.enabled && self.native;
        }
        m.hash() == self.lead.other.hash() && self.their_claim.is_some()
    }

    /// Whether the player is dressed for the mesh as this model.
    fn dresses(&self, m: Model) -> bool {
        m.hash() == self.lead.model.hash() && self.enabled && self.native
    }

    /// Puts the lead in their model's default outfit once per ped.
    fn tick_dress(&mut self, g: &Game<'_>) {
        let Some(me) = self.wearer(g) else { return };
        let (Ok(want), Ok(h)) = (me.entity().model(), me.entity().handle()) else { return };
        // (In a scene only where the model is still to come.)
        if !self.dresses(want) || self.dressed == Some(h) || self.swap.is_some() && g.cutscene_active() {
            return;
        }
        let now = viper_rt::sys::now_ms();
        match self.dress {
            Some((dh, mo, started)) if dh == h => {
                if matches!(mo.apply_now(&me), Ok(true)) {
                    viper::log!("{} put in the model's default outfit", model_label(want));
                    self.dressed = Some(h);
                    self.dress = None;
                } else if now.saturating_sub(started) > 15_000 {
                    viper::log!("{}'s default outfit didn't load; left as is", model_label(want));
                    self.dressed = Some(h);
                    self.dress = None;
                }
            }
            _ => match viper::appearance::ModelOutfit::default_for(g, want) {
                Ok(mo) => self.dress = Some((h, mo, now)),
                Err(e) => {
                    viper::log!("{}'s default outfit: {e}", model_label(want));
                    self.dressed = Some(h);
                }
            },
        }
    }

    /// Whether the player is still being dressed (the mesh swap waits for it).
    fn dressing(&self, me: &Ped<'_>) -> bool {
        let (Ok(m), Ok(h)) = (me.entity().model(), me.entity().handle()) else { return false };
        self.dresses(m) && self.dressed != Some(h)
    }

    /// While the player plays as another model, the game leaves their own ped standing beside
    /// them as an ordinary character, where it can end up overlapping the new one. Draws it
    /// invisible for the length of the swap, and normally again once the player is back.
    fn tick_parked(&mut self, g: &Game<'_>, dt: f32) {
        self.park_timer -= dt;
        if self.park_timer > 0.0 {
            return;
        }
        self.park_timer = PARK_POLL;
        let changed = g.player_model_changed();
        if changed && !self.park_was {
            self.park_scan = PARK_SCAN;
        }
        self.park_was = changed;
        if !changed {
            if !self.parked.is_empty() {
                for h in core::mem::take(&mut self.parked) {
                    if let Ok(e) = g.entity_from_handle(h) {
                        let _ = e.reset_alpha();
                    }
                }
            }
            return;
        }
        if viper::debug::enabled() && self.frames % 30 == 0 {
            if let Some(at) = g.player().ok().and_then(|me| me.position().ok()) {
                let cam = g.rendered_camera();
                viper::log!("she is at {at:?}, the camera at {:?}, turned {:?}, {} degrees", cam.position, cam.rotation, cam.fov);
            }
        }
        if viper::debug::enabled() && self.frames % 600 < 15 {
            if let Ok(me) = g.player() {
                for p in g.peds().iter() {
                    let d = p.entity().distance_to(&me.entity()).unwrap_or(1e9);
                    if d < 6.0 {
                        viper::log!("around her: ped {:?} model {:?} at {d:.1} m, kept hidden {}", p.entity().handle().ok(), p.entity().model().ok(), p.entity().handle().is_ok_and(|h| self.parked.contains(&h)));
                    }
                }
                if let Ok(at) = me.position() {
                    for o in g.objects_near(at, 12.0) {
                        viper::log!("around her: object {:?} at {:?}", o.entity().model().ok(), o.entity().position().ok().map(|x| x - at));
                    }
                }
            }
        }
        // What the hidden ped holds (Jason his phone) would hang in the air beside the player.
        for i in 0..self.parked.len() {
            let Some(p) = g.entity_from_handle(self.parked[i]).ok().and_then(|e| e.as_ped()) else { continue };
            for o in held_by(g, &p) {
                let e = o.entity();
                if let Ok(h) = e.handle() {
                    if !self.parked.contains(&h) && e.set_alpha(0).is_ok() {
                        viper::log!("hid what the player's other self holds");
                        self.parked.push(h);
                    }
                }
            }
        }
        if self.park_scan <= 0.0 {
            return;
        }
        self.park_scan -= PARK_POLL;
        let Ok(me) = g.player() else { return };
        let Ok(my_handle) = me.entity().handle() else { return };
        for p in g.peds().iter() {
            let e = p.entity();
            let Ok(h) = e.handle() else { continue };
            if h == my_handle || self.parked.contains(&h) || self.companion.handle() == Some(h) || self.their_companion == Some(h) {
                continue;
            }
            // Only the two playable characters can be the player's own ped, standing right beside.
            let is_lead = e.model().map(|m| m.hash() == JASON.hash() || m.hash() == LUCIA.hash());
            if !matches!(is_lead, Ok(true)) {
                continue;
            }
            if !matches!(e.distance_to(&me.entity()), Ok(d) if d <= PARK_RADIUS) {
                continue;
            }
            if e.set_alpha(0).is_ok() {
                self.parked.push(h);
                viper::dlog!("hid the player's own ped while playing as another model");
            }
        }
    }

    fn restore(&mut self, g: &Game<'_>) {
        if let Some(mut swap) = self.swap.take() {
            swap.restore(g);
        }
        self.swap_key = None;
        self.failed_ped = None;
        self.follow_hold = 0;
        self.costume = Costume::default();
        self.redressed = false;
    }

    /// Between two outfits nothing of them is drawn, from before the old one comes off until the new one
    /// is on: otherwise the original flashes up.
    fn veil(&mut self, g: &Game<'_>, me: &Ped<'_>) {
        self.hide(g, me);
        self.veiled = Some(self.veiled.map_or(0, |n| n.saturating_add(1)));
    }

    /// Nothing of `me` is drawn until [`show`](Self::show), whoever is played by then.
    fn hide(&mut self, g: &Game<'_>, me: &Ped<'_>) {
        let Ok(h) = me.entity().handle() else { return };
        if self.hidden.is_some_and(|was| was != h) {
            self.show(g);
        }
        if me.set_alpha(0).is_ok() {
            self.hidden = Some(h);
        }
    }

    fn show(&mut self, g: &Game<'_>) {
        (self.veiled, self.unhide_in, self.install_hold) = (None, 0, 0);
        // (The player's other self beside them is kept from sight for another reason.)
        if let Some(h) = self.hidden.take().filter(|h| !self.parked.contains(h)) {
            if let Ok(e) = g.entity_from_handle(h) {
                let _ = e.reset_alpha();
            }
        }
    }

    /// Logs, and shows once per file, that `path` can't be used.
    fn not_on(&mut self, g: &Game<'_>, path: &str, why: &str) {
        viper::log!("'{path}' can't be built into the character: {why}");
        if !self.told.iter().any(|t| t == path) {
            self.told.push(path.to_string());
            let _ = g.notify(&format!("{} can't be put on: {why}", self.lead.name));
        }
    }

    /// The game has put something on the character that our parts aren't in, as it does for some scenes: back into
    /// the outfit they are in. Nothing of them is drawn meanwhile. Where that doesn't help they stay as the game has them.
    fn tick_costume(&mut self, g: &Game<'_>, me: &Ped<'_>) {
        let now = viper_rt::sys::now_ms();
        let c = &mut self.costume;
        if c.wait.is_none() && !c.given_up(now) && now.saturating_sub(c.last) > LOADS {
            match viper::appearance::ModelOutfit::default_for(g, self.lead.model) {
                Ok(o) => c.wait = Some((o, now)),
                Err(e) => {
                    viper::log!("a costume; the default outfit: {e}");
                    (c.tries, c.last) = (2, now);
                }
            }
        }
        if let Some((o, since)) = c.wait {
            let done = matches!(o.apply_now(me), Ok(true));
            if done || now.saturating_sub(since) > 2500 {
                viper::log!("a costume without room for the model: {}", if done { "back into the default outfit" } else { "the default outfit didn't load" });
                c.wait = None;
                (c.tries, c.last) = (if done { c.tries + 1 } else { 2 }, now);
            }
        }
        // (Once; if that wasn't enough they are to be seen while it is tried again.)
        if c.wait.is_some() && c.tries == 0 || c.tries == 1 && now.saturating_sub(c.last) <= LOADS {
            self.veil(g, me);
        } else {
            self.show(g);
        }
    }

    /// Looks after the model that is on, whatever the game does with the character's clothes. Whether it is on and
    /// whole now. `scene`: one plays, and may insist on a costume.
    fn follow(&mut self, g: &Game<'_>, me: &Ped<'_>, dh: usize, scene: bool) -> bool {
        let now = viper_rt::sys::now_ms();
        let Some(swap) = self.swap.as_mut() else { return false };
        let worn = swap.is_worn(me);
        if !swap.render_data_moved() && self.swap_key.as_ref().is_none_or(|k| k.0 == dh) {
            self.follow_hold = 0;
            return true;
        }
        self.follow_hold = self.follow_hold.saturating_add(1);
        let held = self.follow_hold;
        if held == 1 || held % 300 == 0 {
            viper::log!("waiting for a matching outfit, frame {held}");
        }
        // (Most outfits have room for ours, as soon as they are loaded: until then nothing, rather than the original.)
        if held < PATIENCE && !worn && !self.costume.given_up(now) {
            self.veil(g, me);
        }
        if held < 3 || (held > PATIENCE && held % 15 != 0 && self.hidden.is_none()) {
            return false;
        }
        let Some(swap) = self.swap.as_mut() else { return false };
        if swap.rebind_outfit(me).is_some() && swap.is_worn(me) {
            if let Some(k) = &mut self.swap_key {
                k.0 = dh;
            }
            self.follow_hold = 0;
            self.costume.done(now);
            // The original's hair came with the clothes. Taking it off changes them once more: not seen, if she isn't.
            if hair::strip(g, me) > 0 && self.hidden.is_some() {
                self.unhide_in = INSTALL_HOLD_FRAMES;
            } else if self.unhide_in == 0 {
                self.show(g);
            }
            return true;
        }
        if held < PATIENCE {
            return false;
        }
        if worn {
            // (Ours is on, only something about it can't be set right.)
            self.show(g);
            return false;
        }
        // Another body, or its parts have been loaded anew: this one can't come back, only a new one can.
        let lost = !self.swap.as_ref().is_some_and(|s| s.can_return(me));
        if !lost && !self.costume.given_up(now) {
            self.tick_costume(g, me);
        } else if lost || !scene && self.costume.tries >= 2 && now.saturating_sub(self.costume.last) > LOADS {
            viper::log!("the model can't be put back on ({}): it is built anew", if lost { "the character's parts are new ones" } else { "another costume" });
            self.show(g);
            self.restore(g);
            self.awaited = None;
        } else {
            self.show(g);
        }
        false
    }

    /// The model is on: what is to be done for it each frame.
    fn wear(&mut self, g: &Game<'_>, me: &Ped<'_>) {
        if self.unhide_in > 0 {
            self.unhide_in -= 1;
        }
        if self.unhide_in == 0 && (self.hidden.is_some() || self.veiled.is_some()) {
            self.show(g);
        }
        // The game puts the lead's own hair back on now and then (getting out of a vehicle does).
        if self.frames % 60 == 0 {
            hair::strip(g, me);
        }
        let Some(swap) = self.swap.as_mut() else { return };
        swap.tick_texture(g);
        swap.tick_flex(me, viper_rt::sys::now_ms() as u64);
    }

    /// With `debug`: about once a second of a scene, which it is, who of the two leads is there, and what is on them.
    fn log_scene(&self, g: &Game<'_>) {
        if !g.cutscene_active() {
            return;
        }
        let scenes: Vec<String> = g.cutscenes().iter().map(|c| format!("{:08x} {:.0}/{:.0} s", c.name_hash, c.time, c.duration)).collect();
        let me = g.player().ok();
        let mine = me.as_ref().and_then(|p| p.entity().handle().ok());
        let leads: Vec<String> = g.peds().iter().filter_map(|p| {
            let model = p.entity().model().ok().filter(|m| m.hash() == JASON.hash() || m.hash() == LUCIA.hash())?;
            let id = p.entity().handle().ok()?;
            let far = me.as_ref().and_then(|m| p.entity().distance_to(&m.entity()).ok()).unwrap_or(-1.0);
            Some(format!("{}{} {far:.0} m, handler {:x}", model_label(model), if Some(id) == mine { " (player)" } else if Some(id) == self.guest { " (guest)" } else { "" }, native_mesh::ped_draw_handler(&p)))
        }).collect();
        viper::log!(
            "scene: [{}] {}; on: {}, frames waiting {}, hidden {}, tries {}",
            scenes.join(", "), leads.join(" | "), self.swap.is_some(), self.follow_hold, self.hidden.is_some(), self.costume.tries
        );
    }

    /// While a scene plays: what is on is looked after.
    fn tick_scene(&mut self, g: &Game<'_>) {
        let Some(me) = self.wearer(g) else {
            // Someone else's turn.
            self.show(g);
            self.costume = Costume::default();
            return;
        };
        let dh = native_mesh::ped_draw_handler(&me);
        // (Another model chosen meanwhile is put on after the scene.)
        if dh != 0 && self.follow(g, &me, dh, true) {
            self.wear(g, &me);
        }
    }

    /// Returns whether the player wears the model.
    fn tick_player_mesh(&mut self, g: &Game<'_>) -> bool {
        if self.native && self.enabled && self.swap.is_some() && (g.cutscene_active() || AS_SCENE.load(Relaxed)) {
            self.tick_scene(g);
            return self.swap.is_some();
        }
        let scene = g.cutscene_active();
        if !self.native || !self.enabled {
            self.show(g);
            if self.swap.is_some() && !(self.native && self.enabled) {
                self.restore(g);
            }
            return self.swap.is_some();
        }
        if self.guest.is_none() && g.player().and_then(|me| me.model()).is_err() {
            return false;
        }
        // Someone else is played now, and the lead isn't about.
        let Some((me, cur_model)) = self.wearer(g).and_then(|me| { let m = me.model().ok()?; Some((me, m)) }) else {
            self.show(g);
            self.costume = Costume::default();
            if self.swap.is_some() {
                self.restore(g);
            }
            return false;
        };
        let glb_path = self.glb.clone();
        let (scale, z_offset) = (self.scale, self.z_offset);
        let dh = native_mesh::ped_draw_handler(&me);
        if dh == 0 {
            return false;
        }
        let ped_ptr = dh;

        if self.swap.is_some() {
            if self.swap_key.as_ref().is_some_and(|k| k.1 == glb_path) {
                if self.follow(g, &me, dh, false) {
                    // Installed: the next install dresses the character again.
                    self.redressed = false;
                    self.install_hold = 0;
                    self.wear(g, &me);
                    if skin_hook::RECORD_MOTION.load(Relaxed) {
                        skin_hook::record_of(me.handle().map_or(0, |id| viper_rt::engine::entity_from_script_handle(id.0)));
                    }
                }
                return self.swap.is_some();
            }
            // Another outfit: a few frames without anything of them first.
            self.veil(g, &me);
            if self.veiled < Some(VEIL_FRAMES) {
                return true;
            }
            self.restore(g);
        }

        if self.failed_ped == Some(ped_ptr) {
            self.show(g);
            return false;
        }
        // In the middle of a scene the original isn't to be seen until the model is on.
        let id = me.entity().handle().ok();
        if scene && id.is_some() && self.awaited != id {
            self.awaited = id;
            self.veil(g, &me);
        }
        // (Something that keeps the new one from coming mustn't leave them unseen.)
        match self.veiled {
            Some(n) if n < if scene { VEIL_SCENE } else { VEIL_MOST } => self.veil(g, &me),
            Some(_) => self.show(g),
            None => {}
        }
        if viper_rt::sys::now_ms() < self.retry_at {
            return false;
        }
        // Dress the character again right before each install: a loaded save puts its own
        // outfit back on a ped the game may hand the same handle.
        if !self.redressed {
            self.dressed = None;
            self.dress = None;
            self.redressed = true;
            return false;
        }
        if self.dressing(&me) {
            return false;
        }
        // The original's hair strands (grooms) draw on the head bones whatever mesh is there:
        // take the hair pieces off first and give the game a moment to redo the character.
        if hair::strip(g, &me) > 0 {
            return false;
        }
        if viper_rt::sys::now_ms().saturating_sub(hair::STRIPPED_AT.load(Relaxed)) < if scene { REDO_SCENE } else { REDO } {
            return false;
        }
        // The install rewrites the character's buffers in place while the game may have frames
        // of it in flight on the GPU (old counts with new data read past the buffers: a GPU page
        // fault and the game closing). Draw nothing of the character for a few frames first.
        // And the outfit has to be all there, and the same for as long: in the middle of being made anew it is no ground to build on.
        let made = native_mesh::outfit_now(dh);
        if made.is_none() || made != self.made {
            if self.install_hold > 0 {
                viper::log!("the outfit is still being made ({}): waiting", if made.is_some() { "changed" } else { "not all there" });
            }
            (self.made, self.install_hold) = (made, 0);
            // (Nobody is hidden for as long as that takes.)
            if made.is_none() {
                if self.veiled.is_none() {
                    self.show(g);
                }
                return false;
            }
        }
        if self.install_hold < INSTALL_HOLD_FRAMES {
            self.hide(g, &me);
            self.install_hold += 1;
            return false;
        }

        viper::log!("native_mesh: {} is {} ({})", if self.guest.is_some() { "the one in the picture" } else { "player" }, model_label(cur_model), cur_model);
        let look = match read_look(&glb_path) {
            Ok(l) => l,
            Err(why) => {
                if let Some(why) = why {
                    self.not_on(g, &glb_path, &why);
                }
                self.failed_ped = Some(ped_ptr);
                return false;
            }
        };
        self.tex_seq = self.tex_seq.wrapping_add(1);
        // Unique per load: a dictionary name that is still loaded (e.g. from a previous hot-reload
        // generation) is refused, which would leave the old texture bound.
        let tex_name = format!("viper_nm_{:x}_{}", viper_rt::sys::now_ms() & 0xFFFF_FFFF, self.tex_seq);
        let (asset, baked) = (&look.asset, look.colours());
        if viper::skin_slots::EXACT.load(Relaxed) && !skin_hook::open() {
            viper::log!("skin slots: no hook on the game's skinning: the older way is used");
        }
        let installed = if native_mesh::NATIVE_MULTI.load(Relaxed) {
            native_mesh::NativePedMeshSwap::install_multi(g, &me, asset, &tex_name, baked)
        } else {
            native_mesh::NativePedMeshSwap::install(g, &me, asset, &tex_name, scale, z_offset, baked)
        };
        match installed {
            Some(swap) => {
                // Shown again a few frames from now (see `install_hold`).
                self.unhide_in = INSTALL_HOLD_FRAMES;
                let note = native_mesh::last_install_note();
                viper::log!(
                    "'{glb_path}' is built into the character's own mesh and follows the game's animation{}",
                    if note.is_empty() { String::new() } else { format!(" ({note})") }
                );
                (self.retries, self.awaited) = (0, None);
                self.outfit_refusals = 0;
                self.swap = Some(swap);
                self.swap_key = Some((ped_ptr, glb_path));
                true
            }
            None => {
                self.show(g);
                let note = native_mesh::last_install_note();
                let unexplained = note.is_empty();
                let why = if unexplained { String::from("the in-game mesh swap was refused") } else { note };
                // Something was not in place yet: usually it is on the next try.
                if unexplained && self.retries < 5 {
                    self.retries += 1;
                    self.retry_at = viper_rt::sys::now_ms() + if scene { 500 } else { 3000 };
                    viper::log!("the mesh was refused; trying again ({}/5)", self.retries);
                    return false;
                }
                // Right after a save loads or an outfit change the parts may not be in yet:
                // try again for a while before giving up.
                if why.contains("no skinned outfit part") && self.retries < 20 {
                    // A save may finish equipping Lucia after the initial redress. Re-run the normal
                    // outfit step after the retry delay: at the first refusal over the outfit itself
                    // (earlier ones may have been about a character still loading) and now and then after.
                    if why.contains("pair for private Holo") {
                        if self.outfit_refusals % 4 == 0 {
                            self.redressed = false;
                        }
                        self.outfit_refusals += 1;
                    }
                    self.retries += 1;
                    self.retry_at = viper_rt::sys::now_ms() + if scene { 500 } else { 3000 };
                    viper::log!("outfit parts not ready; trying again ({}/20)", self.retries);
                    return false;
                }
                self.outfit_refusals = 0;
                self.not_on(g, &glb_path, &why);
                self.failed_ped = Some(ped_ptr);
                false
            }
        }
    }

    /// Poses the original's face bones, for a model without face shapes of its own (one with some has
    /// them mixed by `face_morph`, and doesn't follow these bones).
    fn tick_facial(&mut self, g: &Game<'_>, dt: f32) {
        self.facial_time += dt;
        if viper::face_morph::has_shapes() || !self.facial.enabled || self.swap.is_none() || self.facial.effective_pose(self.facial_time).is_neutral() {
            return;
        }
        if let Some(me) = self.wearer(g) {
            self.facial.apply_to_ped(&me, self.facial_time);
        }
    }

    /// Brings the character along with the wagon while the other lead is played, once the player's
    /// own model is on.
    fn tick_companion(&mut self, g: &Game<'_>, news: Vec<News>) {
        let theirs = g.player().and_then(|me| me.model()).is_ok_and(|m| m.hash() == self.lead.other.hash());
        let ready = self.probed && self.enabled && self.native && theirs && self.their_claim.as_ref().is_none_or(|c| c.ready) && !g.cutscene_active();
        let with = ready.then_some(self.glb.as_str());
        self.companion.tick(g, self.lead, &WAGON, news, with);
    }

    fn tick_debug_camera(&mut self, g: &Game<'_>) {
        if self.cam_mode == 0 {
            if let Some(cam) = self.cam.take() {
                let _ = g.stop_rendering_cameras(0);
                cam.destroy();
            }
            return;
        }
        let Ok(me) = g.player() else { return };
        let ent = me.entity();
        let (Ok(pos), Ok([r, f, u])) = (ent.position(), ent.basis()) else { return };
        let (from, to) = if self.cam_mode == 7 {
            // `debug_camera = "face"`: the face from `cam_far` away, `cam_turn` degrees round to the side.
            let skel = native_mesh::ped_skeleton(&me);
            let head = native_mesh::skeleton_bone_index(skel, viper::facial::bones::HEAD);
            let Some(at) = head.and_then(|h| viper::bone_rig::posed_objects(skel, &[h as usize])) else { return };
            let Some((t, q)) = at.first() else { return };
            // (The head bone's own axes: x up, y forward, z to the left.)
            let world = |v: [f32; 3]| r * v[0] + f * v[1] + u * v[2];
            let turned = |v: [f32; 3]| world(viper::facial::quat_rotate_vec3(*q, v));
            let (up, ahead, left) = (turned([1.0, 0.0, 0.0]), turned([0.0, 1.0, 0.0]), turned([0.0, 0.0, 1.0]));
            let face = pos + world([t[0], t[1], t[2]]) + up * 0.035 + ahead * 0.07;
            let turn = self.cam_turn.to_radians();
            (face + (ahead * turn.cos() + left * turn.sin()) * self.cam_far, face)
        } else if self.cam_mode == 4 {
            // `debug_camera = "npc"`: frame the Nth nearest ped (`cam_npc`, 0 = nearest) full
            // body, from the player's side of it.
            let mut near: Vec<(f32, Vec3)> = g
                .peds_near(pos, 80.0)
                .into_iter()
                .filter_map(|p| p.position().ok())
                .map(|p| ((p - pos).length(), p))
                .filter(|(d, _)| *d > 1.5)
                .collect();
            near.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(core::cmp::Ordering::Equal));
            // cam_npc >= 100: the same ped (n - 100) seen from its far side.
            let (idx, flip) = if self.cam_npc >= 100 { (self.cam_npc - 100, -1.0) } else { (self.cam_npc, 1.0) };
            let Some(&(_, np)) = near.get(idx.min(near.len().saturating_sub(1))) else { return };
            let mut away = (pos - np) * flip;
            away.z = 0.0;
            let away = if away.length() > 0.01 { away * (1.0 / away.length()) } else { f };
            // Behind the player, looking past them at the ped.
            if flip < 0.0 {
                (np + away * 5.0 + Vec3::new(0.0, 0.0, 1.2), np + Vec3::new(0.0, 0.0, -0.1))
            } else {
                (pos + away * 3.5 + Vec3::new(0.0, 0.0, 1.4), np + Vec3::new(0.0, 0.0, -0.1))
            }
        } else if self.cam_mode == 8 {
            // `debug_camera = "above"`: down on her from beside and above, whichever way she lies.
            let hips = viper::bone_rig::posed_objects(native_mesh::ped_skeleton(&me), &[0]).and_then(|v| v.first().map(|h| h.0)).unwrap_or([0.0; 3]);
            let at = pos + r * hips[0] + f * hips[1] + u * hips[2];
            let turn = self.cam_turn.to_radians();
            (at + Vec3::new(turn.cos(), turn.sin(), 1.1) * (self.cam_far * 0.67), at)
        } else if self.cam_mode == 9 || self.cam_mode == 10 {
            // `debug_camera = "low"`: from beside a vehicle, close to the road; `"lap"`: from ahead of her, in the cabin.
            let hips = viper::bone_rig::posed_objects(native_mesh::ped_skeleton(&me), &[0]).and_then(|v| v.first().map(|h| h.0)).unwrap_or([0.0; 3]);
            let at = pos + r * hips[0] + f * hips[1] + u * hips[2];
            let turn = self.cam_turn.to_radians();
            if self.cam_mode == 9 {
                (at + (r * turn.cos() + f * turn.sin()) * self.cam_far - u * 0.30, at - u * 0.25)
            } else {
                (at + f * (0.78 * turn.cos()) + r * (0.78 * turn.sin()) + u * 0.62, at + f * 0.22)
            }
        } else if self.cam_mode >= 5 {
            // `debug_camera = "hand"` (`"hand_l"`: the left one): that hand from half a metre away.
            let left = self.cam_mode == 6;
            let hand = native_mesh::skeleton_bone_index(native_mesh::ped_skeleton(&me), viper::glb::bones::joaat_lower(if left { "PH_L_Hand" } else { "PH_R_Hand" }));
            let Some(at) = hand.and_then(|h| viper::bone_rig::posed_objects(native_mesh::ped_skeleton(&me), &[h as usize])) else { return };
            let Some((t, _)) = at.first() else { return };
            let hand = pos + r * t[0] + f * t[1] + u * t[2];
            let out = f * 0.8 + r * if left { -0.55 } else { 0.55 } + Vec3::new(0.0, 0.0, 0.25);
            (hand + out * 0.55, hand)
        } else {
            let dir = match self.cam_mode {
                1 => f,
                2 => r,
                _ => f * -1.0,
            };
            // Far enough and aimed low enough to frame the whole body, feet included.
            (pos + dir * self.cam_far + Vec3::new(0.0, 0.0, 0.1 + 0.2 * (self.cam_far - 4.8)), pos + Vec3::new(0.0, 0.0, -0.35))
        };
        if self.cam.is_none() {
            let view = g.rendered_camera();
            match g.create_camera(from, view.rotation, 50.0) {
                Ok(cam) => {
                    let r = g.render_cameras(&cam, 0);
                    viper::log!("debug camera {} -> render {:?}", self.cam_mode, r.err());
                    self.cam = Some(cam);
                }
                Err(e) => {
                    viper::log!("debug camera failed: {e}");
                    self.cam_mode = 0;
                }
            }
        }
        if let Some(cam) = self.cam {
            let _ = cam.set_position(from);
            let _ = cam.look_at(from, to);
            // Loading a save or switching character puts the game camera back: take over again.
            if self.frames % 90 == 45 {
                let _ = g.render_cameras(&cam, 0);
            }
        }
    }

    /// Takes the settings from the file.
    fn apply(&mut self, g: &Game<'_>, s: &Settings) {
        let debug = s.get_bool("debug").unwrap_or(false);
        viper::debug::set(debug);
        apply_native(s);
        self.companion.wanted = s.get_bool("cart_companion").unwrap_or(true);
        let glb = glb_of(s, self.lead).unwrap_or_else(|| String::from(self.lead.glb));
        let enabled = s.get_bool("enabled").unwrap_or(true);
        // Her voice comes and goes with her; `voice = false` leaves only that out.
        crate::voice::set(enabled && s.get_bool("voice").unwrap_or(true));
        self.native = s.get_bool("native_mesh").unwrap_or(true);
        self.scale = s.get_f32("scale").map_or(1.0, |v| v.clamp(0.05, 50.0));
        self.z_offset = s.get_f32("z_offset").map_or(0.0, |v| v.clamp(-10.0, 10.0));
        if glb != self.glb {
            self.glb = glb;
            (self.failed_ped, self.retries) = (None, 0);
        }
        // The look is only read when a model is built: build it again, as the old mod did.
        let build = s.build_key();
        if self.build.replace(build).is_some_and(|was| was != build) {
            viper::log!("{}: other settings for the model: it is built again", self.lead.name);
            // (`tick_player_mesh` takes it off, as for another outfit.)
            (self.swap_key, self.failed_ped) = (None, None);
            self.retries = 0;
            self.companion.again();
        }
        if self.file_enabled.replace(enabled) != Some(enabled) {
            self.set_enabled(g, enabled);
        }
        self.test_lead = s.get("test_lead").filter(|_| debug).and_then(model_of);
        self.invincible = s.get_bool("invincible").unwrap_or(false);
        self.no_ragdoll = s.get_bool("no_ragdoll").unwrap_or(false);
        self.dump = s.get_bool("native_dump").unwrap_or(false);
        if let Some(h) = s.get("clock").and_then(|v| v.trim().parse::<u32>().ok()) {
            let _ = g.set_clock(h.min(23), 0);
        }
        self.facial.enabled = !s.get("facial_target").is_some_and(|v| v.eq_ignore_ascii_case("off"));
        let preset = s.get("facial_preset").filter(|_| self.facial.enabled).unwrap_or("neutral");
        let single = single_values(s, FacialPose::NEUTRAL);
        viper::face_morph::show(preset, single.intensity);
        viper::face_morph::add(&if self.facial.enabled { single } else { FacialPose::NEUTRAL });
        // For a model without face shapes: the original's bones.
        self.facial.preset = FacialPreset::from_name(preset);
        self.facial.pose = single_values(s, self.facial.preset.to_pose());
        self.facial.clear_cache();
        viper::bone_rig::DEBUG_AXES.store(debug && s.get_bool("debug_axes").unwrap_or(false), Relaxed);
        viper::bone_rig::USE_SKEL_PARENT.store(s.get_bool("rig_skel_parent").unwrap_or(false), Relaxed);
        viper::bone_rig::POSE_FROM_LOCALS.store(s.get("rig_source").is_some_and(|v| v.trim().eq_ignore_ascii_case("locals")), Relaxed);
        self.cam_mode = match s.get("debug_camera").filter(|_| debug).map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("face") => 7,
            Some("front") => 1,
            Some("side") => 2,
            Some("back") => 3,
            Some("npc") => 4,
            Some("above") => 8,
            Some("low") => 9,
            Some("lap") => 10,
            Some("hand") => 5,
            Some("hand_l") => 6,
            _ => 0,
        };
        if let Some(v) = s.get("debug_native").filter(|_| debug) {
            debug_native(g, v);
        }
        self.cam_npc = s.get("cam_npc").and_then(|v| v.trim().parse().ok()).unwrap_or(0);
        self.cam_far = s.get_f32("cam_far").unwrap_or(4.8).clamp(if self.cam_mode == 7 { 0.2 } else { 1.0 }, 200.0);
        self.cam_turn = s.get_f32("cam_turn").unwrap_or(0.0);
        viper::log!(
            "{}: {} for {}, {}",
            self.lead.name,
            self.glb,
            model_label(self.lead.model),
            if self.enabled { "on" } else { "off" }
        );
        if self.file.reread() {
            let _ = g.notify(&format!("{}: settings applied", self.lead.name));
        }
    }

    /// For the log and the `status` key.
    fn status(&self) -> String {
        let on = match (&self.swap, self.enabled) {
            (_, false) => "off",
            (Some(_), _) => "on the player",
            (None, _) if self.companion.is_on() => "comes along",
            _ => "not on",
        };
        format!("{}: {on} ({})", self.lead.name, self.glb)
    }
}

/// `debug_native = "story:N"`: the seconds of a scene to be seen (0: it is left to the player).
static STORY: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Called once a second.
fn tick_debug_story(g: &Game<'_>, scene: &mut u32, quiet: &mut u32) {
    let seen = STORY.load(Relaxed);
    if seen == 0 {
        return;
    }
    if g.cutscene_active() {
        (*scene, *quiet) = (*scene + 1, 0);
        if *scene >= seen {
            if let Ok(true) = g.skip_cutscene() {
                viper::log!("story: the rest of the scene is skipped");
                *scene = 0;
            }
        }
    } else {
        (*scene, *quiet) = (0, *quiet + 1);
        if *quiet >= 20 {
            *quiet = 0;
            viper::log!("story: on to what comes next: {:?}", g.skip_mission());
        }
    }
}

/// `debug_native = "ride:..."`: what she is to be put on, as soon as it is loaded.
static RIDE_WISH: std::sync::Mutex<Option<viper::Model>> = std::sync::Mutex::new(None);

/// `debug_native = "park:KEY/SEAT"`: set down before her, and she gets in by the door (seat -1: the driver's, 0: beside).
static PARK_SEAT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
static PARKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn tick_debug_ride(g: &Game<'_>) {
    let mut wish = RIDE_WISH.lock().unwrap_or_else(|e| e.into_inner());
    let Some(model) = *wish else { return };
    let Ok(me) = g.player() else { return };
    let (Ok(at), Ok(heading)) = (me.ahead(3.0), me.heading()) else { return };
    match g.spawn_vehicle(model, at, heading) {
        Err(viper::Error::ModelStreaming) => {}
        Ok(v) => {
            if PARKED.load(std::sync::atomic::Ordering::Relaxed) {
                // TASK_ENTER_VEHICLE: for ever, that seat, walking, by the door.
                let (Ok(p), Ok(v)) = (me.entity().handle(), v.entity().handle()) else { return };
                let seat = PARK_SEAT.load(std::sync::atomic::Ordering::Relaxed) as i64 as u64;
                crate::natives::queue(0xB92F_6357_3DF1_AF55, vec![p.0[0], p.0[1], v.0[0], v.0[1], -1i64 as u64, seat, 1.0f32.to_bits() as u64, 1]);
                viper::log!("debug_native: {model} stands there, she gets in");
            } else {
                viper::log!("debug_native: on {model}: {:?}", me.enter(&v));
            }
            *wish = None;
        }
        Err(e) => {
            viper::log!("debug_native: no {model}: {e}");
            *wish = None;
        }
    }
}

/// toml `debug_native` (test): calls one of the game's functions whenever the line changes. Its hash, then the
/// arguments: `ped` the player, `n:NAME` a name's hash, `f1.5` a number with a point, `v:0/0/1.5` a vector,
/// `bone:NAME` which bone of the player's that is, `spawn:KEY` a new prop of a model that is about, else a
/// whole number. A bottle for her right hand (ATTACH_ENTITY_TO_ENTITY):
/// `0x54F86920946442C7, spawn:<key>, ped, bone:PH_R_Hand, v:0/0/0, v:0/0/0, 0, 0, 0, 0, 2`.
/// `visit:<key>/0.7` alone instead puts the player 0.7 m in front of the nearest prop of that model, and
/// `gesture:N` has her make one (counted from 0; `N/anything` to ask again), and
/// `ride:NAME` on a new vehicle of that name (or `0x` key; `ride:?` logs them all).
/// `costume:N` (test): from now on it goes as in a scene.
static AS_SCENE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn debug_native(g: &Game<'_>, line: &str) {
    static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if *last == line {
        return;
    }
    *last = line.to_string();
    let whole = |w: &str| w.strip_prefix("0x").map_or_else(|| w.parse::<i64>().ok().map(|v| v as u64), |h| u64::from_str_radix(h, 16).ok());
    if let Some(v) = line.strip_prefix("visit:") {
        let (key, far) = v.split_once('/').unwrap_or((v, "0.7"));
        let (Some(key), Ok(far), Ok(me)) = (whole(key), far.parse::<f32>(), g.player()) else { return };
        let Ok(at) = me.position() else { return };
        let prop = g.objects_near(at, 60.0).into_iter().find(|o| o.entity().model().is_ok_and(|m| m.hash() == key));
        let Some(to) = prop.and_then(|o| o.entity().position().ok()) else { return viper::log!("debug_native: no prop {key:#x} about") };
        let (x, y) = (at.x - to.x, at.y - to.y);
        let l = (x * x + y * y).sqrt().max(0.01);
        let stand = to + Vec3::new(x / l * far, y / l * far, 1.0);
        let done = me.entity().set_position(stand).and_then(|()| me.entity().set_heading(x.atan2(-y)));
        return viper::log!("debug_native: the prop {key:#x} is at {to:?}, she at {stand:?} now ({done:?})");
    }
    if let Some(n) = line.strip_prefix("gesture:").and_then(|n| n.split('/').next()?.parse::<u32>().ok()) {
        viper::log!("debug_native: gesture {n}, {:?}", viper::skin_slots::GESTURES.lock().get(n as usize));
        viper::skin_slots::WISH.store(n + 1, Relaxed);
        return;
    }
    // `story:N`: plays the story forward by itself: N seconds of each scene, then the rest of it is skipped, and a mission when
    // no scene has come for a while. `story:0` stops that.
    if let Some(n) = line.strip_prefix("story:") {
        STORY.store(n.trim().parse().unwrap_or(0), Relaxed);
        return;
    }
    if let Some(n) = line.strip_prefix("costume:") {
        // `costume:N` puts the player into that one of the model's outfits, `costume:N/scene` as in a scene, `costume:?` logs them.
        let Ok(model) = g.player().and_then(|p| p.model()) else { return };
        let all = viper::outfit_drawables::ped_model_outfit_presets(model.hash());
        let (n, how) = n.split_once('/').unwrap_or((n, ""));
        AS_SCENE.store(how == "scene", Relaxed);
        let Some(p) = n.parse::<usize>().ok().and_then(|n| all.get(n)) else {
            return viper::log!("debug_native: {} outfits: {:x?}", all.len(), all.iter().map(|p| p.hash).collect::<Vec<_>>());
        };
        let o = viper::appearance::ModelOutfit::asset_for(g, model, p.hash);
        viper::log!("debug_native: into outfit {n} of {}, {:#x}: {}", all.len(), p.hash, o.is_ok());
        if let Ok(o) = o {
            fn on(g: &Game<'_>, o: viper::appearance::ModelOutfit, left: u32) {
                let done = g.player().and_then(|p| o.apply_now(&p));
                if left > 0 && !matches!(done, Ok(true)) {
                    g.after(100, move |g| { on(g, o, left - 1); Ok(()) });
                } else {
                    viper::log!("debug_native: the outfit is on: {done:?}");
                }
            }
            on(g, o, 60);
        }
        return;
    }
    if line.starts_with("fall") {
        // (Test runs have her unhurtable.)
        if let Some(h) = g.player().ok().and_then(|p| p.entity().handle().ok()) {
            crate::natives::queue(crate::natives::SET_ENTITY_INVINCIBLE, vec![h.0[0], h.0[1], 0]);
            crate::natives::queue(crate::natives::SET_ENTITY_CAN_BE_DAMAGED, vec![h.0[0], h.0[1], 1]);
        }
        g.after(400, |g| {
            viper::log!("debug_native: she falls: {:?}", g.player().and_then(|p| p.kill()));
            Ok(())
        });
        return;
    }
    PARKED.store(line.starts_with("park:"), std::sync::atomic::Ordering::Relaxed);
    if let Some(name) = line.strip_prefix("ride:").or(line.strip_prefix("park:")) {
        let (name, seat) = name.split_once('/').unwrap_or((name, "-1"));
        PARK_SEAT.store(seat.trim().parse().unwrap_or(-1), std::sync::atomic::Ordering::Relaxed);
        if name == "?" {
            for v in g.vehicle_models() {
                viper::log!("vehicle {:#x} {}", v.model.hash(), v.label());
            }
            return;
        }
        let model = whole(name).filter(|_| name.starts_with("0x")).map(viper::Model::from_hash).or_else(|| g.find_vehicle_models(name).first().map(|v| v.model));
        viper::log!("debug_native: to ride {name}: {model:?}");
        *RIDE_WISH.lock().unwrap_or_else(|e| e.into_inner()) = model;
        return;
    }
    let mut cells: Vec<u64> = Vec::new();
    for w in line.split(',').map(str::trim) {
        if w == "ped" {
            let Some(h) = g.player().ok().and_then(|p| p.entity().handle().ok()) else { return };
            cells.extend(h.0);
        } else if let Some(n) = w.strip_prefix("n:") {
            cells.push(viper::glb::bones::joaat_lower(n) as u64);
        } else if let Some(v) = w.strip_prefix('f').and_then(|v| v.parse::<f32>().ok()) {
            cells.push(v.to_bits() as u64);
        } else if let Some(v) = w.strip_prefix("v:") {
            let v: Vec<f32> = v.split('/').filter_map(|x| x.parse().ok()).collect();
            let &[x, y, z] = &v[..] else { return };
            cells.extend([x.to_bits() as u64 | (y.to_bits() as u64) << 32, z.to_bits() as u64]);
        } else if let Some(n) = w.strip_prefix("bone:") {
            let bone = g.player().ok().and_then(|p| native_mesh::skeleton_bone_index(native_mesh::ped_skeleton(&p), viper::glb::bones::joaat_lower(n)));
            let Some(b) = bone else { return viper::log!("debug_native: no bone '{n}'") };
            cells.push(b as u64);
        } else if let Some(key) = w.strip_prefix("spawn:").and_then(whole) {
            let at = g.player().and_then(|p| p.position()).unwrap_or(Vec3::ZERO);
            match g.spawn_object(viper::Model::from_hash(key), at + Vec3::new(0.0, 0.0, 1.0), 0.0).and_then(|o| o.entity().handle()) {
                Ok(h) => cells.extend(h.0),
                Err(e) => return viper::log!("debug_native: no prop {key:#x}: {e}"),
            }
        } else if let Some(v) = whole(w) {
            cells.push(v);
        } else {
            viper::log!("debug_native: what is '{w}'?");
            return;
        }
    }
    if cells.len() > 1 {
        viper::log!("debug_native: {line} -> {:#x} {:x?}", cells[0], &cells[1..]);
        crate::natives::queue(cells[0], cells[1..].to_vec());
    }
}

/// The model file the settings name for `lead`: `model`, else the rule for them in `rules`
/// (`"jason->glb:A.glb, lucia->glb:B.glb"`), else `to` if `from` is them.
pub fn glb_of(s: &Settings, lead: &Lead) -> Option<String> {
    let file = |v: &str| {
        // (Several to choose from, as the old mod had it: the first.)
        let v = v.trim().trim_start_matches("glb:").split('|').next().unwrap_or("").trim();
        (v.to_ascii_lowercase().ends_with(".glb") || v.to_ascii_lowercase().ends_with(".vrm")).then(|| v.to_string())
    };
    let is_them = |v: &str| model_of(v).is_some_and(|m| m.hash() == lead.model.hash());
    s.get("model")
        .and_then(file)
        .or_else(|| s.get("rules")?.split(',').filter_map(|r| r.split_once("->")).find(|(from, _)| is_them(from)).and_then(|(_, to)| file(to)))
        .or_else(|| s.get("from").filter(|f| is_them(f)).and_then(|_| file(s.get("to")?)))
}

/// `pose` with the settings file's single values (`facial_smile` and so on) in it.
fn single_values(s: &Settings, mut pose: FacialPose) -> FacialPose {
    for (key, v) in [
        ("facial_jaw", &mut pose.jaw_open),
        ("facial_smile", &mut pose.smile),
        ("facial_brow", &mut pose.brow_raise),
        ("facial_blink_l", &mut pose.blink_left),
        ("facial_blink_r", &mut pose.blink_right),
        ("facial_eye_yaw", &mut pose.eye_yaw),
        ("facial_eye_pitch", &mut pose.eye_pitch),
        ("facial_cheek", &mut pose.cheek_puff),
        ("facial_pucker", &mut pose.lip_pucker),
        ("facial_intensity", &mut pose.intensity),
    ] {
        *v = s.get_f32(key).unwrap_or(*v);
    }
    pose.additive = s.get_bool("facial_additive").unwrap_or(pose.additive);
    pose.clamped()
}

fn model_of(name: &str) -> Option<Model> {
    let v = name.trim();
    match v.to_ascii_lowercase().as_str() {
        "jason" => Some(JASON),
        "lucia" => Some(LUCIA),
        v => u64::from_str_radix(v.strip_prefix("0x")?, 16).ok().map(Model::from_hash),
    }
}

pub fn model_label(m: Model) -> String {
    match m.hash() {
        h if h == JASON.hash() => String::from("Jason"),
        h if h == LUCIA.hash() => String::from("Lucia"),
        h => format!("{h:#x}"),
    }
}

/// Everything a character mod does in the game. Returns the character for keys of the mod's own.
pub fn register(m: &mut Mod, lead: &'static Lead) -> Rc<RefCell<Character>> {
    let shared = Rc::new(RefCell::new(Character::new(lead)));

    let st = shared.clone();
    m.on_start(move |g| {
        let tick = st.clone();
        g.every(0, move |g| {
            tick.borrow_mut().tick(g, 1.0 / 60.0);
            Ok(Flow::Continue)
        });
        Ok(())
    });
    let st = shared.clone();
    m.on_unload(move |g| {
        st.borrow_mut().remove(g);
        Ok(())
    });

    let menu = crate::menu::CharacterMenu::new(shared.clone());
    match lead.menu_key {
        Some(key) => m.menu(key, menu),
        None => m.mod_menu(menu),
    };
    let st = shared.clone();
    m.unbound_action("toggle", move |g| {
        if glue::menu_elsewhere() {
            return Ok(());
        }
        let mut c = st.borrow_mut();
        let on = !c.enabled;
        c.set_enabled(g, on);
        g.notify(&format!("{} {}", c.lead.name, if on { "on" } else { "off" }))
    });
    let st = shared.clone();
    m.unbound_action("restore_all", move |g| {
        if glue::menu_elsewhere() {
            return Ok(());
        }
        let mut c = st.borrow_mut();
        c.set_enabled(g, false);
        g.notify(&format!("{} is back as the game has them", model_label(c.lead.model)))
    });
    let st = shared.clone();
    m.unbound_action("status", move |g| {
        let text = st.borrow().status();
        viper::log!("{text}");
        g.notify(&text)
    });
    m.unbound_action("probe_native_mesh", |g| {
        let me = g.player()?;
        native_mesh::probe_ped(g, &me);
        g.notify("Written to the log")
    });
    shared
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const HOLO: Lead = Lead {
        he: false,
        name: "Holo",
        model: LUCIA,
        other: JASON,
        settings: "x.toml",
        glb: "HoloFlow.glb",
        lines: Lines { about: |_, _| String::new(), small_talk: &[] },
        menu_key: Some(Key::F8),
        animate: None,
        style: None,
        tail: None,
        outfits: &[],
        deprecated: &[],
    };

    #[test]
    fn finds_the_leads_own_model_in_old_and_new_settings() {
        let of = |t: &str| glb_of(&Settings::parse(&format!("[mod]\n{t}")), &HOLO);
        assert_eq!(of("rules = \"jason->glb:Kraft.glb, lucia->glb:Mine.glb\"\nto = \"glb:Other.glb\"").as_deref(), Some("Mine.glb"));
        assert_eq!(of("rules = \"jason->glb:Kraft.glb\"\nfrom = \"lucia\"\nto = \"glb:A.glb|B.glb\"").as_deref(), Some("A.glb"));
        assert_eq!(of("rules = \"lucia->glb:Mine.glb\"\nmodel = \"New.glb\"").as_deref(), Some("New.glb"));
        assert_eq!(of("from = \"jason\"\nto = \"glb:Kraft.glb\""), None);
        assert_eq!(of("from = \"lucia\"\nto = \"mandy\""), None);
        assert_eq!(of(""), None);
    }
}
