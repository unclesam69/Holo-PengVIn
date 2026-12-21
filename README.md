# Holo Player Skin for PengVIn

Native Linux port of [Holo Player Skin](https://github.com/unclesam69/Holo-Player-Skin) v1.0.0-beta.1 for PengVIn. Holo uses Lucia’s in-game mesh, lighting and animation. The bundled HoloFlow model includes facial morphs, arm alignment, a smoothed crown and damped hair movement.

## Install

With PengVIn configured for the Xbox 1.0.2.1 build and Rust installed on Linux x86-64, run `./install.sh` from the repository root. Enable Holo Player Skin in the PengVIn launcher. The installer builds from source and copies the four model files from `assets/models/`. It preserves existing settings.

For an older installation, set `to = "glb:HoloFlow.glb"` under `[mod]` in `~/.local/share/PengVIn/mods/.pengvin/data/holo-player-skin/mods/viper_model_replacement.toml`. Use `native_room_scale = 8`, `hair_sway = true`, `hair_physics = false` and `native_helper_weights = false`.

The swap requires compatible outfit parts. Dark patches can appear in shade and hair may clip in some poses. See [port status](PENGVIN_PORT.md) and [technical notes](HANDOFF.md).

## Credits and rights

The upstream project credits SpicyTails for the character and original model, llske7chll for the MMD conversion and Aceyoen for rigging. See [upstream credits](reference/README.md), [model mod license](model/LICENSE) and [SDK license](holo-sdk/LICENSE). Code licenses do not grant redistribution rights to the character or model. Keep the bundled assets private unless you have permission to distribute them.
