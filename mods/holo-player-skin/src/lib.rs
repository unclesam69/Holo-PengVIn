//! Holo in place of Lucia: on the player while Lucia is played, and along with the wagon while Jason is.
//! How that is done is in `holo_kit::character`; here is what is hers.

mod lines;

use std::path::Path;

use holo_kit::character::{self, Lead};
use holo_kit::files::{seed_defaults, Carry};
use holo_kit::{glue, voice, JASON, LUCIA};
use pengvin_mod::Host;
use viper::{Key, Mod};

holo_kit::pengvin_mod!("Holo Player Skin", crate::register, crate::files, crate::hooks, crate::stop);

static HOLO: Lead = Lead {
    name: "Holo",
    he: false,
    model: LUCIA,
    other: JASON,
    settings: "viper_model_replacement.toml",
    glb: "HoloFlow.glb",
    lines: lines::LINES,
    menu_key: Some(Key::L),
    // Her own animations go here: see `Lead::animate`.
    animate: None,
    style: Some("HoloStyle.anim"),
    tail: Some("HoloTail.anim"),
    outfits: &[
        ("Travelling clothes", "HoloBest.glb"),
        ("Travelling clothes, from the VR game", "HoloTravel.glb"),
        ("White dress and braid", "HoloDress.glb"),
        ("Bakery, with apron", "HoloBakery.glb"),
        ("Travelling clothes (older model)", "HoloFlow.glb"),
        ("Myuri, her daughter", "Myuri.glb"),
        ("Travelling clothes (finer)", "HoloBestFine.glb"),
        ("Travelling clothes, VR (finer)", "HoloTravelFine.glb"),
        ("White dress and braid (finer)", "HoloDressFine.glb"),
        ("Bakery, with apron (finer)", "HoloBakeryFine.glb"),
        ("Myuri (finer)", "MyuriFine.glb"),
    ],
};

fn files(host: &Host, data: &Path) {
    seed_defaults(host, data);
    // The same data folder as ever. Only what VIper itself keeps has moved, with the package's name.
    let mut old = Carry::begin(host, data);
    old.file("viper-model-replacement/settings.toml", "holo-player-skin/settings.toml");
    old.finish();
    voice::look(host, data, "Holo.voice");
}

fn hooks(host: &Host) -> Result<(), String> {
    character::hooks(host, &HOLO)
}

fn stop() {
    character::stop(&HOLO);
}

pub fn register(m: &mut Mod) {
    m.author("unclesam69").description("Play as Holo in place of Lucia.");
    character::register(m, &HOLO);
    // Passes the story mission in progress through the game's own mission-pass handler (bind it
    // under [keys] in viper.toml, e.g. `skip_mission = "F6"`).
    m.unbound_action("skip_mission", |g| {
        if glue::menu_elsewhere() {
            return Ok(());
        }
        match g.skip_mission() {
            Ok(true) => g.notify("Mission skipped: passing it now"),
            Ok(false) => g.notify("No story mission in progress to skip"),
            Err(e) => g.notify(&format!("Mission skip unavailable: {e:?}")),
        }
    });
}
