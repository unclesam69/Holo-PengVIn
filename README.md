# Holo Player Skin for PengVIn

Native Linux port of [Holo Player Skin](https://github.com/unclesam69/Holo-Player-Skin) v1.0.0-beta.1 for PengVIn. Holo uses Lucia’s in-game mesh, lighting and animation. The bundled HoloFlow model includes facial morphs, arm alignment, a smoothed crown and damped hair movement.

## Install

**From PengVIn's Mod Browser:** add `https://github.com/unclesam69/Holo-PengVIn` as a source, then
install **Holo Player Skin** and switch it on in the Mods tab. PengVIn builds it from source (Rust
needed), and the first start installs the bundled HoloFlow model and default settings into the
mod's data folder. If you installed it before with `./install.sh`, remove
`~/.local/share/PengVIn/mods/holo-player-skin` first: the browser won't overwrite a hand-installed
mod.

**From a checkout:** with PengVIn configured for the Xbox 1.0.2.1 build and Rust installed on Linux
x86-64, run `./install.sh holo-player-skin` from the repository root, then enable Holo Player Skin in the
PengVIn launcher. It copies the model files from `mods/holo-player-skin/defaults/models/` and keeps existing
settings. `./install.sh` alone installs all of the mods below.

For an older installation, set `to = "glb:HoloFlow.glb"` under `[mod]` in `~/.local/share/PengVIn/mods/.pengvin/data/holo-player-skin/mods/viper_model_replacement.toml`. Use `native_room_scale = 8`, `hair_sway = true`, `hair_physics = false` and `native_helper_weights = false`.

The swap requires compatible outfit parts. Dark patches can appear in shade and hair may clip in some poses. See [port status](PENGVIN_PORT.md) and [technical notes](HANDOFF.md).

## The other mods

Each is a mod of its own that PengVIn switches on and off by itself. They only talk to each other through
the small interface in `crates/wagon-api`; what they share as code is in `crates/holo-kit`.

| Mod | What it is | Needs |
| --- | --- | --- |
| [holo-player-skin](mods/holo-player-skin/README.md) | Holo in place of Lucia | |
| [lawrence](mods/lawrence/README.md) | Lawrence in place of Jason | his model, not included |
| [horse-cart](mods/horse-cart/README.md) | RDR2's horse and wagon, for any character | the wagon's files, not included |
| [merchants-road](mods/merchants-road/README.md) | trading from the wagon | horse-cart |

`cargo test` in the repository root runs their tests. `model/` is the old all-in-one mod they were made
from; it isn't shipped.

## Credits and rights

The upstream project credits SpicyTails for the character and original model, llske7chll for the MMD conversion and Aceyoen for rigging. See [upstream credits](reference/README.md), [model mod license](model/LICENSE) and [SDK license](holo-sdk/LICENSE). Code licenses do not grant redistribution rights to the character or model. Keep the bundled assets private unless you have permission to distribute them.
