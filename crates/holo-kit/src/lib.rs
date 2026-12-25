//! What the Holo mods share. Each mod is a library of its own with its own copy of this and of the engine
//! (`holo-sdk`), so nothing in here is shared while the game runs: the mods talk through `wagon-api`.
//!
//! - [`glue`]: the PengVIn side of a mod; [`files`]: what it brings into its data folder; [`settings`];
//! - [`skin_hook`]: the game's skinning, hooked for several mods; [`pose`]: poses written there;
//! - [`style`]: a character's own way of moving, and when it shows;
//! - [`natives`]: commands of the game's script engine;
//! - [`character`]: a lead in a model of the mod's own, on the player or as [`companion`]; with [`look`],
//!   [`hair`], [`model_file`], [`tex_decode`] and [`menu`];
//! - [`voice`]: a lead's spoken lines, exchanged as the game reads them;
//! - [`drawable_guard`]: the game's own meshes, changed and put back safely.

pub mod character;
pub mod companion;
#[allow(dead_code)]
pub mod drawable_guard;
pub mod files;
pub mod food;
pub mod glue;
pub mod hair;
pub mod look;
pub mod menu;
pub mod model_file;
pub mod natives;
pub mod pose;
pub mod senses;
pub mod settings;
pub mod skin_hook;
pub mod shape;
pub mod sounds;
pub mod style;
pub mod temper;
pub mod tex_decode;
pub mod voice;

use viper::Model;

pub const JASON: Model = Model::from_hash(0xFBF1_DAE4_1545_B75D);
pub const LUCIA: Model = Model::from_hash(0x6B13_B6B4_3F95_9856);

/// Frames a character stays undrawn before and after a native mesh install (GPU frames in
/// flight finish meanwhile).
pub const INSTALL_HOLD_FRAMES: u32 = 8;
