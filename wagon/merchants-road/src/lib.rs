//! Merchant's Road: a trading game played from the wagon of the horse-cart mod. The rules are in
//! `market.rs`, the menu, the map and the save in `merchant.rs`, the music in `ride_music.rs`. Whoever
//! rides along hears of what happens through the event `merchant:news`.

mod market;
mod merchant;
mod ride_music;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use holo_kit::files::{seed_defaults, Carry};
use holo_kit::glue;
use holo_kit::settings::Watched;
use pengvin_mod::Host;
use viper::schedule::Flow;
use viper::{Key, Mod};
use wagon_api::Wagon;

use merchant::{Merchant, TradeMenu};
use ride_music::Music;

holo_kit::pengvin_mod!("Merchant's Road", crate::register, crate::files, crate::hooks, crate::stop);

const SETTINGS: &str = "merchants_road.toml";

static WAGON: Wagon = Wagon::new();

fn files(host: &Host, data: &Path) {
    seed_defaults(host, data);
    let mut old = Carry::begin(host, data);
    old.file("viper-model-replacement/merchant.txt", "merchants-road/merchant.txt");
    old.folder("sounds", |_| true);
    old.folder("sounds/ride", |_| true);
    old.settings(SETTINGS, |k| k == "cart_music");
    old.keys(&["merchant"]);
    old.finish();
}

fn hooks(host: &Host) -> Result<(), String> {
    glue::listen(host, wagon_api::READY, |json| {
        if !WAGON.ready(json) {
            viper::log!("the horse and cart mod is of another version: {json}");
        }
    });
    glue::emit(wagon_api::HELLO, "{}");
    Ok(())
}

fn stop() {
    WAGON.set_load(0.0, 0);
}

pub fn register(m: &mut Mod) {
    m.author("unclesam69").description("Trade from the wagon: found posts, buy where a thing is made, sell where it is wanted.");
    let merchant = Rc::new(RefCell::new(Merchant::default()));
    let music = Rc::new(RefCell::new(Music::default()));

    let (trade, tunes) = (merchant.clone(), music.clone());
    m.on_start(move |g| {
        let (trade, tunes, mut file) = (trade.clone(), tunes.clone(), Watched::new(SETTINGS));
        g.every(0, move |g| {
            let (mut trade, mut music) = (trade.borrow_mut(), tunes.borrow_mut());
            if let Some(s) = file.poll(1.0 / 60.0) {
                viper::debug::set(s.get_bool("debug").unwrap_or(false));
                if file.reread() {
                    let _ = g.notify("Merchant's Road: settings applied");
                }
                music.volume = s.get_f32("cart_music").unwrap_or(0.35);
            }
            trade.tick(g, &WAGON);
            for n in trade.news.drain(..) {
                glue::emit(wagon_api::NEWS, &n.json());
            }
            music.tick(WAGON.state().is_some_and(|s| s.is(wagon_api::DRIVEN)));
            if core::mem::take(&mut trade.paid) {
                music.coin();
            }
            Ok(Flow::Continue)
        });
        Ok(())
    });
    let (trade, tunes) = (merchant.clone(), music.clone());
    m.on_unload(move |g| {
        trade.borrow_mut().remove(g);
        tunes.borrow_mut().end();
        WAGON.set_load(0.0, 0);
        Ok(())
    });
    m.named_menu("merchant", Key::T, TradeMenu::new(merchant.clone()));
}
