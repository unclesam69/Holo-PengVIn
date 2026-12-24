//! The mod's character as company: while the other lead is played and a wagon is out, they walk with the
//! player, sit beside them on the bench and have a word to say about the trade. They are an ordinary
//! ped of their lead's model with the mod's model built in, the same way as on the player; they are
//! not drawn before it is. On the bench it is the wagon that poses them (`wagon_api::Wagon::seat`).

use viper::native_mesh::{self, NativePedMeshSwap};
use viper::{Gait, Game, Ped, ScriptHandle, Vec3};
use wagon_api::{News, Wagon, WagonState};

use crate::character::Lead;
use crate::natives::{self, args, h, queue};
use crate::{look, INSTALL_HOLD_FRAMES};

/// Further from the player than this they are brought back.
const LOST: f32 = 45.0;
/// Seconds between two remarks, at the least, and between two about nothing in particular.
const QUIET: f32 = 14.0;
const IDLE: f32 = 150.0;

/// What a character says.
pub struct Lines {
    /// To a piece of news; `nth` counts what was said so far.
    pub about: fn(&News, usize) -> String,
    pub small_talk: &'static [&'static str],
}

#[derive(Default, Clone, Copy, PartialEq, Debug)]
enum Step {
    /// Waiting for the outfit to come in, and then to be on.
    #[default]
    Dress,
    /// Hair and skin layers off, and a moment for the game to redo them.
    Strip,
    /// Not drawn for a few frames, then the model goes in.
    Hold(u32),
    In,
}

#[derive(Default)]
pub struct Companion {
    /// toml `cart_companion`.
    pub wanted: bool,
    /// The model file they wear.
    glb: Option<String>,
    ped: Option<ScriptHandle>,
    outfit: Option<viper::appearance::ModelOutfit>,
    step: Step,
    /// Seconds in this step.
    since: f32,
    swap: Option<NativePedMeshSwap>,
    handler: usize,
    tries: u32,
    /// Not again for this pair until something changes.
    failed: bool,
    seq: u32,
    /// Frames left before they are taken away.
    leaving: Option<u32>,
    /// They leave, and come back built anew.
    again: bool,
    aboard: bool,
    /// How long their model has been off since the game redid the outfit (s).
    lost: f32,
    /// How much they are to be seen, 0 to 1, and what the game was last told.
    seen: f32,
    alpha: Option<u8>,
    task_in: f32,
    moving: Option<bool>,
    last: Option<u64>,
    quiet: f32,
    idle: f32,
    said: usize,
}

impl Companion {
    /// The ped, while there is one.
    pub fn handle(&self) -> Option<ScriptHandle> {
        self.ped
    }

    /// Their skeleton, while they wear the model and nobody else poses them.
    pub fn free_skeleton(&self, g: &Game<'_>) -> usize {
        if self.swap.is_none() || self.aboard {
            return 0;
        }
        self.get(g).map_or(0, |p| native_mesh::ped_skeleton(&p))
    }

    /// The settings of the model changed: has it built again.
    pub fn again(&mut self) {
        self.again = self.ped.is_some();
        (self.failed, self.tries) = (false, 0);
    }

    /// Whether their model is on.
    pub fn is_on(&self) -> bool {
        self.swap.is_some()
    }

    pub fn get<'g>(&self, g: &'g Game<'_>) -> Option<Ped<'g>> {
        g.entity_from_handle(self.ped?).ok()?.as_ped()
    }

    /// At once (the mod is going).
    pub fn remove(&mut self, g: &Game<'_>, wagon: &Wagon) {
        if let Some(id) = self.ped.filter(|_| self.aboard) {
            wagon.seat(id.0, 0);
        }
        if let Some(mut swap) = self.swap.take() {
            swap.restore(g);
        }
        if let Some(p) = self.get(g) {
            let _ = p.entity().delete();
        }
        *self = Self {
            wanted: self.wanted,
            glb: self.glb.take(),
            failed: self.failed,
            tries: self.tries,
            seq: self.seq,
            last: self.last,
            said: self.said,
            ..Self::default()
        };
    }

    /// Drawn or not. Never by halves: a see-through ped shows the game's own body, not our model.
    fn show(&mut self, p: &Ped<'_>, seen: f32) {
        self.seen = seen.clamp(0.0, 1.0);
        let a = if self.seen >= 1.0 { 255 } else { 0 };
        if self.alpha != Some(a) {
            self.alpha = Some(a);
            let _ = if a == 255 { p.reset_alpha() } else { p.set_alpha(a) };
        }
    }

    /// `with`: the model they are to wear, if they are to come along at all.
    pub fn tick(&mut self, g: &Game<'_>, lead: &Lead, wagon: &Wagon, news: Vec<News>, with: Option<&str>) {
        let now = viper_rt::sys::now_ms() as u64;
        let dt = self.last.replace(now).map_or(0.0, |was| now.saturating_sub(was) as f32 / 1000.0).min(0.1);
        if with.is_some() && self.glb.as_deref() != with {
            // Another model: from the start.
            self.remove(g, wagon);
            self.glb = with.map(String::from);
            (self.failed, self.tries) = (false, 0);
        }
        let state = wagon.state().filter(|_| with.is_some() && self.wanted && !self.failed && !self.again);
        let Some(b) = state else {
            if self.ped.is_some() {
                self.take_away(g, wagon);
            }
            return;
        };
        self.leaving = None;
        let Ok(me) = g.player() else { return };
        self.since += dt;
        if self.ped.is_none() {
            if self.since > 1.0 {
                self.since = 0.0;
                self.bring(g, lead, &b);
            }
            return;
        }
        let Some(p) = self.get(g) else {
            viper::log!("companion: gone");
            self.remove(g, wagon);
            return;
        };
        if self.step != Step::In {
            self.show(&p, 0.0);
            self.dress(g, &p);
            return;
        }
        self.keep_model(g, &p, now, dt);
        if self.swap.is_none() {
            return;
        }
        let near = self.walk_or_sit(wagon, &b, &me, &p, dt);
        self.talk(g, lead, news, near, &b, dt);
    }

    /// Not drawn first, so that nothing they are made of is in use when it is put back.
    fn take_away(&mut self, g: &Game<'_>, wagon: &Wagon) {
        let left = self.leaving.unwrap_or(INSTALL_HOLD_FRAMES);
        if left > 0 {
            if let Some(p) = self.get(g) {
                self.show(&p, 0.0);
            }
            self.leaving = Some(left - 1);
            return;
        }
        viper::log!("companion: leaves");
        self.remove(g, wagon);
    }

    fn bring(&mut self, g: &Game<'_>, lead: &Lead, b: &WagonState) {
        // On the far side of the wagon from the reins.
        let at = vec3(b.at) + vec3(b.right) * 2.2 + Vec3::new(0.0, 0.0, 0.6);
        let made = g.spawn_ped(lead.model, at, 0.0).and_then(|p| Ok((p.handle()?, p)));
        let (id, p) = match made {
            Ok(v) => v,
            Err(viper::Error::ModelStreaming) => return,
            Err(e) => {
                self.tries += 1;
                self.failed = self.tries >= 10;
                viper::log!("companion: can't come: {e:?}");
                return;
            }
        };
        self.ped = Some(id);
        self.show(&p, 0.0);
        let (on, off) = ([1u64], [0u64]);
        queue(natives::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, args(&[&h(id), &on]));
        queue(natives::SET_ENTITY_INVINCIBLE, args(&[&h(id), &on]));
        queue(natives::SET_ENTITY_CAN_BE_DAMAGED, args(&[&h(id), &off]));
        queue(natives::SET_PED_CAN_RAGDOLL, args(&[&h(id), &off]));
        self.outfit = viper::appearance::ModelOutfit::default_for(g, lead.model).ok();
        self.step = Step::Dress;
        self.since = 0.0;
    }

    fn dress(&mut self, g: &Game<'_>, p: &Ped<'_>) {
        match self.step {
            Step::Dress => {
                let on = self.outfit.is_some_and(|o| matches!(o.apply_now(p), Ok(true)));
                if on || self.since > 15.0 {
                    viper::log!("companion: dressed {on} after {:.1} s", self.since);
                    (self.step, self.since) = (Step::Strip, 0.0);
                }
            }
            Step::Strip => {
                if self.since > 1.0 && crate::hair::strip(g, p) > 0 {
                    self.since = 0.0;
                } else if self.since > 2.5 {
                    (self.step, self.since) = (Step::Hold(INSTALL_HOLD_FRAMES), 0.0);
                }
            }
            Step::Hold(n) if n > 0 => self.step = Step::Hold(n - 1),
            Step::Hold(_) => self.install(g, p),
            Step::In => {}
        }
    }

    fn install(&mut self, g: &Game<'_>, p: &Ped<'_>) {
        let Some(path) = self.glb.clone() else { return };
        self.seq += 1;
        let name = format!("viper_nc_{:x}_{}", viper_rt::sys::now_ms() & 0xFFFF_FFFF, self.seq);
        crate::skin_hook::open();
        self.swap = match look::read_look(&path) {
            Ok(look) => NativePedMeshSwap::install_multi(g, p, &look.asset, &name, look.colours()),
            Err(why) => {
                viper::log!("companion: {path}: {}", why.as_deref().unwrap_or("not there"));
                self.failed = true;
                return;
            }
        };
        self.since = 0.0;
        if self.swap.is_some() {
            viper::log!("companion: '{path}' is on");
            self.handler = native_mesh::ped_draw_handler(p);
            (self.step, self.quiet, self.tries) = (Step::In, 3.0, 0);
            return;
        }
        self.tries += 1;
        viper::log!("companion: refused ({}/8): {}", self.tries, native_mesh::last_install_note());
        self.failed = self.tries >= 8;
        self.step = Step::Dress;
    }

    /// The colours, the moving parts, and the model again when the game has redone the outfit.
    fn keep_model(&mut self, g: &Game<'_>, p: &Ped<'_>, now: u64, dt: f32) {
        let Some(swap) = self.swap.as_mut() else { return };
        let handler = native_mesh::ped_draw_handler(p);
        if handler == 0 {
            return;
        }
        if swap.render_data_moved() || handler != self.handler {
            // (Not drawn meanwhile: the game shows its own character's arms and legs. See `walk_or_sit`.)
            self.lost += dt;
            if self.lost > 1.0 {
                // Its parts are new ones, so there is nothing to put the model back on: from the start.
                viper::log!("companion: the game made the outfit anew; the model goes on again");
                if let Some(mut swap) = self.swap.take() {
                    swap.restore(g);
                }
                (self.step, self.since, self.lost) = (Step::Dress, 0.0, 0.0);
                return;
            }
            if self.since < 0.1 {
                return;
            }
            self.since = 0.0;
            if swap.rebind_outfit(p).is_none() {
                return;
            }
            viper::log!("companion: model back on after an outfit change");
            self.handler = handler;
        }
        self.lost = 0.0;
        swap.tick_texture(g);
        swap.tick_flex(p, now);
    }

    /// Returns whether they are near enough to talk.
    fn walk_or_sit(&mut self, wagon: &Wagon, b: &WagonState, me: &Ped<'_>, p: &Ped<'_>, dt: f32) -> bool {
        self.task_in -= dt;
        let ready = self.lost <= 0.0 && self.swap.as_ref().is_some_and(|s| s.is_textured());
        let driven = b.is(wagon_api::DRIVEN);
        // Up or down goes unseen: off, move, on again.
        let step = dt / 0.25;
        if !ready || self.aboard != driven {
            self.show(p, self.seen - step);
            if ready && self.seen <= 0.0 {
                self.change_place(wagon, b, p, driven);
            }
        } else {
            self.show(p, self.seen + step);
        }
        let (Ok(at), Ok(mine)) = (p.position(), me.position()) else { return false };
        if self.aboard {
            if driven {
                self.sit(wagon);
            }
            return true;
        }
        let far = (at - mine).length();
        if far > LOST {
            let _ = p.set_position(mine - me.basis().map_or(Vec3::new(0.0, 1.0, 0.0), |b| b[1]) * 2.5);
            self.task_in = 0.0;
        }
        // The wagon's hidden vehicle would be in the way of someone walking round it.
        if let Ok(id) = p.handle() {
            for (x, y) in [(id.0, b.cart), (b.cart, id.0)] {
                queue(natives::SET_ENTITY_NO_COLLISION_ENTITY, args(&[&x, &y, &[1]]));
            }
        }
        let go = far > if self.moving == Some(true) { 2.2 } else { 3.2 };
        if self.moving != Some(go) || self.task_in <= 0.0 {
            self.moving = Some(go);
            self.task_in = if go { 1.5 } else { 6.0 };
            let gait = if far > 12.0 { Gait::Sprint } else if far > 6.0 { Gait::Run } else { Gait::Walk };
            let _ = if go { p.follow(&me.entity(), Vec3::new(1.1, -0.9, 0.0), gait, None) } else { p.face(&me.entity(), None) };
        }
        far < 12.0
    }

    /// Asks the wagon for the seat, or to be let off, until it is done. Undrawn meanwhile.
    fn change_place(&mut self, wagon: &Wagon, b: &WagonState, p: &Ped<'_>, up: bool) {
        let Some(id) = self.ped else { return };
        let said = wagon.seat(id.0, if up { wagon_api::SEAT_WANTED } else { 0 });
        if up && said == wagon_api::SEAT_TAKEN {
            viper::log!("companion: on the bench");
            self.aboard = true;
        } else if !up && said == wagon_api::SEAT_NONE {
            let to = vec3(b.at) + vec3(b.right) * 2.0;
            let z = viper_rt::engine::ground_z(Vec3::new(to.x, to.y, to.z + 1.5)).unwrap_or(to.z);
            let _ = p.set_position(Vec3::new(to.x, to.y, z + 1.0));
            viper::log!("companion: off the bench");
            (self.aboard, self.moving, self.task_in) = (false, None, 0.0);
        }
    }

    /// Stays seated: the wagon wants to hear it every frame.
    fn sit(&mut self, wagon: &Wagon) {
        let Some(id) = self.ped else { return };
        // They look over at the driver while they speak.
        let speaking = if self.quiet > QUIET - 4.0 { wagon_api::SEAT_SPEAKING } else { 0 };
        if wagon.seat(id.0, wagon_api::SEAT_WANTED | speaking) != wagon_api::SEAT_TAKEN {
            viper::log!("companion: fell off the bench");
            self.aboard = false;
        }
    }

    fn talk(&mut self, g: &Game<'_>, lead: &Lead, news: Vec<News>, near: bool, b: &WagonState, dt: f32) {
        self.quiet -= dt;
        self.idle += dt;
        if !near || self.quiet > 0.0 {
            return;
        }
        // The latest is what matters.
        let line = match news.last() {
            Some(n) => (lead.lines.about)(n, self.said),
            None if self.idle > IDLE && b.is(wagon_api::DRIVEN) && b.speed > 1.0 && !lead.lines.small_talk.is_empty() => {
                lead.lines.small_talk[self.said % lead.lines.small_talk.len()].to_string()
            }
            None => return,
        };
        self.said += 1;
        (self.quiet, self.idle) = (QUIET, 0.0);
        let _ = g.subtitle(&format!("{}: {line}", lead.name), 5000);
    }
}

fn vec3(v: [f32; 3]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}
