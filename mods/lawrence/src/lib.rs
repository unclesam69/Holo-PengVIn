//! Lawrence in place of Jason: on the player while Jason is played, and along with the wagon while Lucia
//! is. How that is done is in `holo_kit::character`; here is what is his. His model is in
//! `defaults/models`, from where the first start copies it.

mod lines;

use std::path::Path;

use holo_kit::character::{self, Lead};
use holo_kit::files::{seed_defaults, Carry};
use holo_kit::{JASON, LUCIA};
use pengvin_mod::Host;
use viper::{Key, Mod};

holo_kit::pengvin_mod!("Lawrence", crate::register, crate::files, crate::hooks, crate::stop);

static LAWRENCE: Lead = Lead {
    name: "Lawrence",
    he: true,
    model: JASON,
    other: LUCIA,
    settings: "lawrence.toml",
    glb: "Lawrence.glb",
    lines: lines::LINES,
    // The same as Holo's: it opens the menu of whoever is played.
    menu_key: Some(Key::L),
    animate: None,
    style: None,
    tail: None,
    outfits: &[("Merchant", "Lawrence.glb")],
    deprecated: &[("Merchant (as he was)", "KraftJason.glb")],
};

/// The old mod's settings that were for both leads. (Not `rules`, `from`, `to` and `play_as`: those said
/// who is who, and stay with Holo.)
fn shared(key: &str) -> bool {
    ["native_", "hair_", "face_"].iter().any(|p| key.starts_with(p)) || ["skin_exact", "physics", "joint_fix", "cart_companion"].contains(&key)
}

fn files(host: &Host, data: &Path) {
    seed_defaults(host, data);
    let mut old = Carry::begin(host, data);
    old.folder("models", |n| n.starts_with("KraftJason."));
    old.settings(LAWRENCE.settings, shared);
    old.finish();
}

fn hooks(host: &Host) -> Result<(), String> {
    character::hooks(host, &LAWRENCE)
}

fn stop() {
    character::stop(&LAWRENCE);
}

pub fn register(m: &mut Mod) {
    m.author("unclesam69").description("Play as Lawrence in place of Jason.");
    character::register(m, &LAWRENCE);
}
