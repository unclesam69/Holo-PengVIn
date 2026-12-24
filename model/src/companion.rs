//! The other of the two leads, who comes along with the wagon: walks with the player, sits beside
//! them on the bench (RDR2's front passenger, `Cart06Rider.anim`) and has a word to say about the
//! trade. They are an ordinary ped of the lead's model with the `.glb` that lead has in `rules` built
//! in, the same way as the player's own; they are not drawn before it is.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use viper::native_mesh::{self, NativePedMeshSwap};
use viper::{Entity, Gait, Game, Model, Ped, ScriptHandle, Seat, Vec3};

use crate::driver::{self, Clips};
use crate::horse_cart::{self as cart, args, h, queue, Bench, HorseCart};
use crate::merchant::{Merchant, News};

/// Further from the player than this they are brought back.
const LOST: f32 = 45.0;
/// Seconds between two remarks, at the least, and between two about nothing in particular.
const QUIET: f32 = 14.0;
const IDLE: f32 = 150.0;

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
    who: Option<(Model, String)>,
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
    aboard: bool,
    /// How long their model has been off since the game redid the outfit (s).
    lost: f32,
    /// How often they were told to get off.
    off_tries: u8,
    /// How much of them is drawn, 0 to 1, and what was last asked for.
    seen: f32,
    alpha: Option<u8>,
    clips: Option<Option<Clips>>,
    clock: f32,
    sit: f32,
    look: f32,
    task_in: f32,
    moving: Option<bool>,
    last: Option<u64>,
    quiet: f32,
    idle: f32,
    said: usize,
}

impl Companion {
    pub fn is(&self, other: ScriptHandle) -> bool {
        self.ped == Some(other)
    }

    fn get<'g>(&self, g: &'g Game<'_>) -> Option<Ped<'g>> {
        g.entity_from_handle(self.ped?).ok()?.as_ped()
    }

    /// At once (the mod is going).
    pub fn remove(&mut self, g: &Game<'_>) {
        driver::clear_rider(self.get(g).map_or(0, |p| native_mesh::ped_skeleton(&p)));
        if let Some(mut swap) = self.swap.take() {
            swap.restore(g);
        }
        if let Some(p) = self.get(g) {
            let _ = p.entity().delete();
        }
        *self = Self {
            wanted: self.wanted,
            who: self.who.take(),
            failed: self.failed,
            tries: self.tries,
            seq: self.seq,
            clips: self.clips.take(),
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

    pub fn tick(&mut self, g: &Game<'_>, wagon: &mut HorseCart, trade: &mut Merchant, with: Option<(Model, String)>) {
        let now = viper_rt::sys::now_ms() as u64;
        let dt = self.last.replace(now).map_or(0.0, |was| now.saturating_sub(was) as f32 / 1000.0).min(0.1);
        let news = core::mem::take(&mut trade.news);
        if with.is_some() && self.who != with {
            // Someone else is played now (or in another model): the other one comes along.
            self.remove(g);
            self.who = with.clone();
            (self.failed, self.tries) = (false, 0);
        }
        let bench = wagon.bench(g).filter(|_| with.is_some() && self.wanted && !self.failed);
        let Some(b) = bench else {
            if self.ped.is_some() {
                self.take_away(g);
            }
            return;
        };
        self.leaving = None;
        let Ok(me) = g.player() else { return };
        self.since += dt;
        if self.ped.is_none() {
            if self.since > 1.0 {
                self.since = 0.0;
                self.bring(g, &b);
            }
            return;
        }
        let Some(p) = self.get(g) else {
            viper::log!("companion: gone");
            self.remove(g);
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
        let near = self.walk_or_sit(g, wagon, &b, &me, &p, dt);
        self.talk(g, news, near, &b, dt);
    }

    /// Not drawn first, so that nothing they are made of is in use when it is put back.
    fn take_away(&mut self, g: &Game<'_>) {
        let left = self.leaving.unwrap_or(crate::INSTALL_HOLD_FRAMES);
        if left > 0 {
            if let Some(p) = self.get(g) {
                self.show(&p, 0.0);
            }
            self.leaving = Some(left - 1);
            return;
        }
        viper::log!("companion: leaves");
        self.remove(g);
    }

    fn bring(&mut self, g: &Game<'_>, b: &Bench) {
        let Some((model, _)) = self.who.clone() else { return };
        // On the far side of the wagon from the reins.
        let at = b.at + b.right * 2.2 + Vec3::new(0.0, 0.0, 0.6);
        let made = g.spawn_ped(model, at, 0.0).and_then(|p| Ok((p.handle()?, p)));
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
        queue(cart::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, args(&[&h(id), &on]));
        queue(cart::SET_ENTITY_INVINCIBLE, args(&[&h(id), &on]));
        queue(cart::SET_ENTITY_CAN_BE_DAMAGED, args(&[&h(id), &off]));
        queue(cart::SET_PED_CAN_RAGDOLL, args(&[&h(id), &off]));
        self.outfit = viper::appearance::ModelOutfit::default_for(g, model).ok();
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
                    (self.step, self.since) = (Step::Hold(crate::INSTALL_HOLD_FRAMES), 0.0);
                }
            }
            Step::Hold(n) if n > 0 => self.step = Step::Hold(n - 1),
            Step::Hold(_) => self.install(g, p),
            Step::In => {}
        }
    }

    fn install(&mut self, g: &Game<'_>, p: &Ped<'_>) {
        let Some((_, path)) = self.who.clone() else { return };
        self.seq += 1;
        let name = format!("viper_nc_{:x}_{}", viper_rt::sys::now_ms() & 0xFFFF_FFFF, self.seq);
        self.swap = match crate::read_look(&path) {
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
    fn walk_or_sit(&mut self, g: &Game<'_>, wagon: &mut HorseCart, b: &Bench, me: &Ped<'_>, p: &Ped<'_>, dt: f32) -> bool {
        self.clock += dt;
        self.task_in -= dt;
        let ready = self.lost <= 0.0 && self.swap.as_ref().is_some_and(|s| s.is_textured());
        let Ok(cart) = g.entity_from_handle(b.cart) else { return false };
        // Up or down goes unseen: off, move, on again.
        let step = dt / 0.25;
        if !ready || self.aboard != b.driven {
            self.show(p, self.seen - step);
            if ready && self.seen <= 0.0 {
                self.change_place(wagon, b, &cart, p);
            }
        } else {
            self.show(p, self.seen + step);
        }
        let (Ok(at), Ok(mine)) = (p.position(), me.position()) else { return false };
        if self.aboard {
            if b.driven {
                self.sit(wagon, b, &cart, p, dt);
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
            for (x, y) in [(id, b.cart), (b.cart, id)] {
                queue(cart::SET_ENTITY_NO_COLLISION_ENTITY, args(&[&h(x), &h(y), &[1]]));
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

    fn change_place(&mut self, wagon: &mut HorseCart, b: &Bench, cart: &Entity<'_>, p: &Ped<'_>) {
        let Some(v) = cart.as_vehicle() else { return };
        if b.driven {
            let seat = wagon.ready_bench(cart);
            match p.put_in_vehicle(&v, Seat::Passenger(0)) {
                Ok(()) => {
                    viper::log!("companion: on the bench (seat moved: {seat})");
                    (self.aboard, self.sit) = (true, 0.0);
                }
                Err(e) if self.task_in <= 0.0 => {
                    viper::log!("companion: can't sit: {e:?}");
                    self.task_in = 1.0;
                }
                Err(_) => {}
            }
        } else {
            driver::clear_rider(native_mesh::ped_skeleton(p));
            // Getting off is a task of theirs: any other order before it is done would leave them sitting.
            if p.vehicle().ok().flatten().is_some() {
                if self.task_in <= 0.0 {
                    self.off_tries += 1;
                    if self.off_tries > 4 {
                        let _ = p.clear_tasks();
                    }
                    let off = p.leave_vehicle_warp(&v).map(|_| ());
                    viper::log!("companion: getting off the bench (try {}): {off:?}", self.off_tries);
                    self.task_in = 0.6;
                }
                return;
            }
            self.off_tries = 0;
            let to = b.at + b.right * 2.0;
            let z = viper_rt::engine::ground_z(Vec3::new(to.x, to.y, to.z + 1.5)).unwrap_or(to.z);
            let _ = p.set_position(Vec3::new(to.x, to.y, z + 1.0));
            viper::log!("companion: off the bench");
            (self.aboard, self.moving, self.task_in) = (false, None, 0.0);
        }
    }

    /// Sits as RDR2's passenger does, leans with the wagon, and looks over at the driver now and then.
    fn sit(&mut self, wagon: &mut HorseCart, b: &Bench, cart: &Entity<'_>, p: &Ped<'_>, dt: f32) {
        wagon.ready_bench(cart);
        let clips = self.clips.get_or_insert_with(|| {
            let path = viper::replace::resolve_glb_path("Cart06Rider.anim");
            let clips = crate::model_file::read(&path, "cart rider").ok().and_then(|b| Clips::parse(&b));
            viper::log!("companion: {path}: {}", if clips.is_some() { "loaded" } else { "not there" });
            clips
        });
        let inside = p.vehicle().ok().flatten().is_some();
        if !inside && self.sit > 0.0 {
            viper::log!("companion: fell off the bench");
            driver::clear_rider(native_mesh::ped_skeleton(p));
            self.aboard = false;
            return;
        }
        let Some(clips) = clips.as_ref().filter(|_| inside) else { return };
        self.sit = (self.sit + dt / 0.2).min(1.0);
        // Five seconds in every twenty, and while they speak.
        let glance = self.clock % 20.0 > 15.0 || self.quiet > QUIET - 4.0;
        self.look += (glance as i32 as f32 - self.look) * (dt / 0.5).min(1.0);
        let skel = native_mesh::ped_skeleton(p);
        if skel != 0 {
            // (Where the driver backs up, the rider's clips look to the left.)
            driver::set_rider(skel, &clips.bones, clips.pose(self.clock, 0.0, b.lean[0], b.lean[1], self.look), self.sit);
        }
    }

    fn talk(&mut self, g: &Game<'_>, news: Vec<News>, near: bool, b: &Bench, dt: f32) {
        self.quiet -= dt;
        self.idle += dt;
        let Some((_, path)) = &self.who else { return };
        let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let (name, voice) = if file.starts_with("Holo") { ("Holo", 0) } else if file.starts_with("Kraft") { ("Lawrence", 1) } else { return };
        if !near || self.quiet > 0.0 {
            return;
        }
        // The latest is what matters.
        let line = match news.last() {
            Some(n) => about(n, voice, self.said),
            None if self.idle > IDLE && b.driven && b.speed > 1.0 => {
                let own = &SMALL_TALK[voice];
                String::from(own[self.said % own.len()])
            }
            None => return,
        };
        self.said += 1;
        (self.quiet, self.idle) = (QUIET, 0.0);
        let _ = g.subtitle(&format!("{name}: {line}"), 5000);
    }
}

/// What the one (0: quick and teasing) or the other (1: careful, always counting) says to that.
fn about(n: &News, voice: usize, nth: usize) -> String {
    let pick = |a: [&str; 2], b: [&str; 2]| String::from([a, b][voice][nth % 2]);
    match n {
        News::Arrived { due: true, .. } => pick(
            ["They have been waiting for what we carry. Let them wait one breath longer.", "Someone here owes us coin. My favourite kind of someone."],
            ["We have an order to hand over here. Let's do that first.", "Good, we're in time. I'd hate to break my word over a day."],
        ),
        News::Arrived { place, .. } => match (voice, nth % 2) {
            (0, 0) => format!("{place} already? I had only just got comfortable."),
            (0, _) => format!("{place}. I can smell supper from here."),
            (_, 0) => format!("Here we are, {place}. Prices first, supplies after."),
            _ => format!("{place}. Let me hear what people are asking for before we unload."),
        },
        News::Tip { good, to } => match (voice, nth % 2) {
            (0, 0) => format!("{good} are cheap here. They sounded hungry for them at {to}, did they not?"),
            (0, _) => format!("If you do not carry {good} to {to}, someone duller will."),
            (_, 0) => format!("I'd load {good} here and take them to {to}. The margin looks sound."),
            _ => format!("{good}, bought here and sold at {to}. That should pay for the road."),
        },
        News::Dawn => pick(
            ["A new day, and new prices. Do not look so worried.", "Morning. The market has moved, and I have not."],
            ["New day. Yesterday's prices are only a rumour now.", "Another market day. Let's not sit on this load too long."],
        ),
        News::Heavy => pick(
            ["The horse is giving you a look. I would listen to the horse.", "Any more on this wagon and I shall be walking. I shall not be walking."],
            ["We're heavy. Give the horse room, and brake early.", "A full wagon is a slow wagon. No galloping downhill."],
        ),
        News::Sold { gain } if *gain > 0 => pick(
            ["Did you see that face? You could have asked for more.", "Well sold. I accept my share in food."],
            ["That's a fair profit. Small ones add up.", "Sold, and nobody feels cheated. That's how you get to come back."],
        ),
        News::Sold { .. } => pick(
            ["You sold that for less than you gave. Generous of you.", "We shall call that a lesson, and lessons cost."],
            ["A loss. Better now than after it sat another week.", "That one's on me. I misread the market."],
        ),
        News::Delivered => pick(
            ["Paid in full. Say it slowly, I like the sound.", "A promise kept, and a heavier purse."],
            ["Delivered as agreed. A good name is worth more than the coin.", "That settles the order. I'll look at who else is asking."],
        ),
        News::Founded => pick(
            ["So this is ours now? It could use a softer place to sit.", "A post of our own. I shall inspect the food myself."],
            ["A new post. One more place that knows our name.", "This spot will do. Traffic, shade, and room to turn the wagon."],
        ),
    }
}

const SMALL_TALK: [[&str; 6]; 2] = [
    [
        "Must every road here be so straight? A bend would be a kindness.",
        "Wake me if something interesting happens. Or if there is food.",
        "Those iron carts make such a noise, and still they all stand in one long line.",
        "You are counting in your head again. Your lips move.",
        "The wind has salt in it. Is it always this warm here?",
        "I would trade you one apple for the reins. No? Then I keep the apple.",
    ],
    [
        "If the axle holds until the next post, I'll call it a good day.",
        "Funny. Everyone overtakes us, and nobody carries anything.",
        "I keep thinking there's a better price one town further on. There usually is.",
        "The horse is pulling evenly. That's worth more than speed.",
        "Glass, salt, cloth. Every load has its own way of going wrong.",
        "Quiet road. I'll take that over an exciting one.",
    ],
];
