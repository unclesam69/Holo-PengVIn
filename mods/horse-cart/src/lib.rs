//! RDR2's horse and wagon, for whoever is being played. Other mods load it, ride along or put things on
//! it through `wagon-api` (`api.rs`); it knows none of them.

mod api;
mod cart_hitch;
mod draw_spy;
mod driver;
mod gaits;
mod horse_cart;
mod pair_guard;
mod passenger;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use holo_kit::files::{seed_defaults, Carry};
use holo_kit::settings::Watched;
use holo_kit::{drawable_guard, glue, skin_hook};
use pengvin_mod::Host;
use viper::schedule::Flow;
use viper::{Game, Key, Mod};

use horse_cart::HorseCart;
use passenger::Passenger;

// Last in the frame. At its start the wagon gives the driver and the passenger the game's own pose back, and
// whoever wears a model of a mod's needs to see the one they were drawn in (hair, face, elbows). It also
// hears of the load and of who wants to sit in the same frame then.
holo_kit::pengvin_mod!("Horse and Cart", crate::register, crate::files, crate::hooks, crate::stop, last);

const SETTINGS: &str = "horse_cart.toml";

fn files(host: &Host, data: &Path) {
    seed_defaults(host, data);
    let mut old = Carry::begin(host, data);
    old.folder("models", |n| n.starts_with("Cart06"));
    old.settings(SETTINGS, |k| k.starts_with("cart_") && k != "cart_music" && k != "cart_companion");
    old.keys(&["horse_cart"]);
    old.finish();
}

fn hooks(host: &Host) -> Result<(), String> {
    skin_hook::stage_or_warn(host, driver::WANTS);
    api::open(host);
    Ok(())
}

fn stop() {
    api::publish(None);
}

struct Wagon {
    cart: HorseCart,
    passenger: Passenger,
    file: Watched,
}

impl Wagon {
    fn tick(&mut self, g: &Game<'_>, dt: f32) {
        if let Some(s) = self.file.poll(dt) {
            viper::debug::set(s.get_bool("debug").unwrap_or(false));
            self.cart.settings.read(|k| s.get(k).map(String::from));
            if self.file.reread() {
                let _ = g.notify("Horse and Cart: settings applied");
            }
        }
        if let Some((load, cargo)) = api::take_load() {
            (self.cart.load, self.cart.cargo) = (load, cargo);
        }
        // The hooks on the skinning only cost something while there is a wagon.
        if self.cart.is_out() {
            skin_hook::open();
        } else {
            skin_hook::close();
        }
        // (Taken every frame, wagon or not: what was drawn long ago may be gone by the time it is looked at.)
        let drawn = draw_spy::take();
        self.cart.tick(g, dt, drawn);
        let state = self.cart.state(g);
        self.passenger.tick(g, &mut self.cart, state.as_ref());
        api::publish(state);
    }
}

/// The engine's switches for the wagon's mesh and texture. Every mod library has its own engine, so what the
/// player skin sets for itself does not reach this one: at the engine's own values the wagon is refused, being
/// bigger than the mesh of the vehicle that carries it, and its texture has no smaller versions for a distance.
fn engine() {
    use std::sync::atomic::Ordering::Relaxed;
    viper::native_mesh::NATIVE_ROOM_SCALE.store(8f32.to_bits(), Relaxed);
    viper::native_mesh::NATIVE_CH31_MODE.store(1, Relaxed);
    viper::textures::DDS_MIPS.store(true, Relaxed);
}

pub fn register(m: &mut Mod) {
    engine();
    m.author("unclesam69").description("RDR2's horse and wagon: drive it, ride along, load it.");
    // The wagon's mesh is far bigger than the car's it goes into: room of its own.
    viper::native_mesh::NATIVE_ROOM_SCALE.store(8.0f32.to_bits(), std::sync::atomic::Ordering::Relaxed);
    let shared = Rc::new(RefCell::new(Wagon { cart: HorseCart::default(), passenger: Passenger::default(), file: Watched::new(SETTINGS) }));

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
        api::publish(None);
        draw_spy::uninstall();
        pair_guard::uninstall();
        driver::uninstall();
        drawable_guard::uninstall();
        let mut w = st.borrow_mut();
        w.passenger.over(0);
        w.cart.remove(g);
        Ok(())
    });
    m.action("horse_cart", Key::RightAlt, move |g| {
        if glue::menu_elsewhere() {
            return Ok(());
        }
        shared.borrow_mut().cart.toggle(g);
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_engine_has_room_for_the_wagon() {
        super::engine();
        assert_eq!(viper::native_mesh::room_scale(), 8.0);
    }
}
