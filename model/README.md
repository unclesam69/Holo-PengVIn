# The old all-in-one mod

This is what the four mods in `../mods` were made from. It isn't shipped any more and only stays for its
developer tools (other characters, vehicles, photo mode, tests). To try something with it, put its library
in place of Holo's and switch the other three off: it does what they do.

What follows describes it as it was.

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
  level up (for example, a `[keys]` section with `skip_mission = "Ctrl+Shift+F9"`).

## Known limits

- Holo needs Lucia in her usual outfit; in some outfits she doesn't load.
- Dark patches can show in shade, and hair may clip in some poses.

Port of Holo Player Skin 1.0.0 beta by unclesam69. Character and original model by SpicyTails,
MMD conversion by llske7chll, rigging by Aceyoen.
