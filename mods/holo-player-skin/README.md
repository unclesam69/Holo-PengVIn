# Holo Player Skin

Play as Holo (Spice and Wolf) in place of Lucia in GTA VI story mode. Holo is built into Lucia's
own character mesh, so she's lit and shadowed by the game and follows every animation, cutscenes
included. Her face blinks with Lucia's and her mouth opens when Lucia talks or drinks.

## Using it

- Switch the mod on here in the **Mods** tab, then start the game. Holo replaces Lucia once your
  save has loaded. The mod never changes who you play: as Jason you are Jason, until you switch. When Lucia is with him,
  in a scene or on a mission, she is Holo there too.
- The first start installs the bundled models and default settings into the mod's data
  folder: `~/.local/share/PengVIn/mods/.pengvin/data/holo-player-skin/mods/`. Your own changes to
  them are kept on updates.
- Settings are in `viper_model_replacement.toml` in that folder. Hotkeys go in `viper.toml` one
  level up (for example, a `[keys]` section with `skip_mission = "Ctrl+Shift+F9"`). L opens her menu.

## Outfits and movement

- L, then *Outfit*: her outfits and Myuri. *Deprecated* on the same page has the older models they
  replaced, and every other `.glb` in the mod's `models` folder.
- Hair, tail, ears and skirts move if the model has the bones for it (`tools/phys_rig.py` adds them).
  `physics = false` keeps them still, `tail_sway` (degrees, 5) is how much her tail wanders while she stands.
- `own_style = false` gives her Lucia's way of standing and walking back. Her own is in
  `HoloStyle.anim`.
- `own_tail = false` leaves her tail to physics alone. Its own movements are in
  `HoloTail.anim`; they follow the expression chosen in the menu.
- `tail_body` (1.3) is how thick the tail's fur is, 1 as modelled.
- She notices things: her ears turn to voices, engines and sirens, lie flat at gunfire, and her tail's fur stands on
  end when something frightens her. Rain and water soak the tail; she shakes it when she is out of it.
  `reactions = false` turns all of that off.
- What she eats and drinks goes to her own mouth, not to where Lucia's would be (`sips = false`: as the game has it).
  Food and drink make her tail wag.
- Food makes her ears turn and her tail wag: restaurants, bars and food shops as she walks up to them, fruit stalls,
  barbecues, a taco van, a burger on a table (`food = false`: no). The places are from "GTA VI Landmarks Data" (CC BY
  4.0) by gtadb.org and contributors, <https://map.gtadb.org>.
- A few beers show: she blushes, sways, giggles now and then, one ear hangs and the tail swings wide. It follows how
  drunk the game says she is (`tipsy = false`: no).
- Left standing with nothing to do she yawns, rocks from side to side, sighs, and after a minute and a half she
  sits down on the ground with her tail round her. Any control gets her up again. Not while someone talks to her, when
  she is wanted or when cars pass close by. `sits = false`, or the switch in her menu (L), keeps her on her feet;
  `bored = false` turns all of it off.
- L, then *Gestures*: a stretch, a teasing lean, a giggle and more, standing still with empty hands (they are in
  `HoloStyle.anim` too). She makes some of them by herself when nothing happens.
- Sitting there she takes her tail on her lap and combs it (`grooms = false`: no). Late at night she yawns more, her ears hang,
  and left sitting she nods off until something loud or a control wakes her (`sleepy = false`: no).
- Small sounds of her own: boots, the swish of her tail, sitting down, combing. The files are in `mods/sounds/holo` in the data folder
  (`tools/holo_sounds.py` made them). Needs `pw-cat` (PipeWire).
  `sounds = 0.6` is how loud, `sounds = false` or the switch in her menu turns them off; `steps = false` only her steps.
- Models may bring a relief (`<model>.norm`, a normal map: weave, seams, strands).
- *Miami mode* in her menu (`miami = true`): a look made for the game's light, with shine on the hair, warmer skin and soft shadows, for
  models that have the two files for it (`tools/holo_light.py`).
- Her daughter Myuri can be chosen under Outfit, if her model is there.
- On anything she sits astride, her tail and skirt are plain physics: weight, wind, and the shape of the vehicle.

## Known limits

- Holo needs Lucia in her usual outfit; in some outfits she doesn't load.
- Dark patches can show in shade, and hair may clip in some poses.

Port of Holo Player Skin 1.0.0 beta by unclesam69. Character and original model by SpicyTails,
MMD conversion by llske7chll, rigging by Aceyoen.
