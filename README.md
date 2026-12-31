# Holo Player Skin for PengVIn

Native Linux port of [Holo Player Skin](https://github.com/unclesam69/Holo-Player-Skin) v1.0.0-beta.1 for PengVIn. Holo uses Lucia’s in-game mesh, lighting and animation. The bundled HoloFlow model includes facial morphs, arm alignment, a smoothed crown and damped hair movement.

## Install

**From PengVIn's launcher:** Mods, Browse, Sources, and add

```
https://github.com/unclesam69/Holo-PengVIn
```

It lists **Holo Player Skin** and **Lawrence**. Install one and PengVIn builds it from source (it needs Rust)
and switches it on. When a new version is here, the launcher offers it as an update. The first start puts the
bundled models (Holo's outfits, Myuri, Lawrence), their movements and sounds, and the default settings into the mod's data folder. Models and settings that are
already there stay as they are.

- While this repository is private, the launcher reads it with your own GitHub sign-in: `gh auth login`, once.
- The launcher won't overwrite a mod that was put there with `./install.sh`. Remove its folder in
  `~/.local/share/PengVIn/mods/` first (not the one under `.pengvin/data`, where models and settings are).

**From a checkout:** with PengVIn configured for the Xbox 1.0.2.1 build and Rust installed on Linux
x86-64, run `./install.sh` (or `./install.sh holo-player-skin`) from the repository root, then switch the mods
on in the PengVIn launcher. It keeps existing settings.

For an older installation, set `to = "glb:HoloFlow.glb"` under `[mod]` in `~/.local/share/PengVIn/mods/.pengvin/data/holo-player-skin/mods/viper_model_replacement.toml`. Use `native_room_scale = 8`, `hair_sway = true`, `hair_physics = false` and `native_helper_weights = false`.

The swap requires compatible outfit parts. Dark patches can appear in shade and hair may clip in some poses. See [port status](PENGVIN_PORT.md) and [technical notes](HANDOFF.md).

**On Windows:** with EngineHook instead of PengVIn, see [enginehook](enginehook/README.md).

## The mods here

| Mod | What it is | Needs |
| --- | --- | --- |
| [holo-player-skin](mods/holo-player-skin/README.md) | Holo in place of Lucia | |
| [lawrence](mods/lawrence/README.md) | Lawrence in place of Jason | |

The horse and cart and the trading game aren't part of these. They live in [`wagon`](wagon/README.md), with a
source link of their own, and the characters don't need them.

The shared code is in `crates/holo-kit`; `crates/wagon-api` is how the mods talk to each other. `cargo test` in the
repository root and in `wagon` runs the tests. `model/` is the old all-in-one mod they were made from; it isn't
shipped.

## Credits and rights

The upstream project credits SpicyTails for the character and original model, llske7chll for the MMD conversion and Aceyoen for rigging. See [upstream credits](reference/README.md), [model mod license](model/LICENSE) and [SDK license](holo-sdk/LICENSE). Code licenses do not grant redistribution rights to the character or model. Keep the bundled assets private unless you have permission to distribute them.
