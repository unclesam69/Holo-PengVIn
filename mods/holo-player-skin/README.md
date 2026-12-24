# Holo Player Skin

Play as Holo (Spice and Wolf) in place of Lucia in GTA VI story mode. Holo is built into Lucia's
own character mesh, so she's lit and shadowed by the game and follows every animation, cutscenes
included. Her face blinks with Lucia's and her mouth opens when Lucia talks or drinks.

## Using it

- Switch the mod on here in the **Mods** tab, then start the game. Holo replaces Lucia once your
  save has loaded.
- The first start installs the bundled HoloFlow model and default settings into the mod's data
  folder: `~/.local/share/PengVIn/mods/.pengvin/data/holo-player-skin/mods/`. Your own changes to
  them are kept on updates.
- Settings are in `viper_model_replacement.toml` in that folder. Hotkeys go in `viper.toml` one
  level up (for example, a `[keys]` section with `skip_mission = "Ctrl+Shift+F9"`). L opens her menu.
- While you play Jason and the Horse and Cart mod is on, she comes along with the wagon
  (`cart_companion = false` keeps her at home).

## Outfits and movement

- L, then *Outfit*: every model in the mod's `models` folder. Only the travelling clothes come with the
  mod.
- Hair, tail, ears and skirts move if the model has the bones for it (`tools/phys_rig.py` adds them).
  `physics = false` keeps them still, `tail_sway` (degrees, 5) is how much her tail wanders while she stands.
- `own_style = false` gives her Lucia's way of standing and walking back. Her own needs a clip file
  (`HoloStyle.anim`) that isn't part of the mod.
- `own_tail = false` leaves her tail to physics alone. Its own movements need a clip file too
  (`HoloTail.anim`, not part of the mod); they follow the expression chosen in the menu.
- `tail_body` (1.3) is how thick the tail's fur is, 1 as modelled.
- On anything she sits astride, her tail and skirt are plain physics: weight, wind, and the shape of the vehicle.

## Known limits

- Holo needs Lucia in her usual outfit; in some outfits she doesn't load.
- Dark patches can show in shade, and hair may clip in some poses.

Port of Holo Player Skin 1.0.0 beta by unclesam69. Character and original model by SpicyTails,
MMD conversion by llske7chll, rigging by Aceyoen.
