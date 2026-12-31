# Handoff: Holo Player Skin on PengVIn

For a model (or person) picking this up cold. Read this first, then [PENGVIN_PORT.md](PENGVIN_PORT.md)
for the change list, open problems and goals. Everything here was learned by testing on this
machine on 2026-12-20; addresses and offsets are for the Xbox build of GTA VI 1.0.2.1.

---

## 0. Ground rules from the user (keep these)

- Port **the Holo mod**, not the separate "vicepeds" work.
- **Never modify Windows-side files.** The Windows drives are mounted read-only; treat them as
  reference only.
- Only the four HoloFlow runtime files in `mods/holo-player-skin/defaults/models/` are included. Keep the raw PMX,
  alternate models, saves, logs and backups out of Git.
- **Back up before overwriting** anything (models, settings).
- **Publish nothing** (no pushes, no releases) unless the user asks.
- **In-game runs take over the user's monitor** (PengVIn runs fullscreen). Tell them before
  starting one.
- **Stop only processes you started.**
- The user likes the MMD part but dislikes the cylindrical strand shading and the visible
  scalp patch on the release model. Retain the original release-haired model for comparison.
- The user wants Holo **built into the game**, never drawn as an overlay over the frame
  (`overlay_fallback = false`: better that she doesn't load than loads as an overlay).

---

## 0.1 State since 2026-12-23: four mods, exact bones, physics, a style of her own (read this first)

Where this section and the older ones differ, this one is right.

**Four mods**, each its own library with its own copy of the engine: `mods/holo-player-skin` (Holo on
Lucia), `mods/lawrence` (Lawrence on Jason), `wagon/horse-cart` (the wagon), `wagon/merchants-road` (trading,
music; needs horse-cart). Shared code is in `crates/holo-kit`, and what the mods say to each other in
`crates/wagon-api` (a versioned C table plus a few PengVIn events). `./install.sh [names]` builds and
installs. `model/` is the old single mod, kept as an unshipped tool. Engine switches are per library: a mod
that needs one sets it itself (the wagon needs `NATIVE_ROOM_SCALE` 8, or its mesh is refused).

**Two sources for PengVIn's launcher (2026-12-28).** The user wanted the wagon and the trading apart from the
characters. The repository's link lists Holo and Lawrence (`catalog.json`); the link with `/tree/master/wagon` lists
the wagon mods (`wagon/catalog.json`, a workspace of its own). The characters' menu names the wagon only while it is on.
`./install.sh` alone installs the characters. The launcher builds what `master` has, so **a change reaches the user there
only with a higher version in `catalog.json`, `mod.toml` and `Cargo.toml` (all three) and a push to `master`**: its other
test for an update looks at the mod's own folder, not at `crates/` or `holo-sdk/`.

**Exact bones** (`holo-sdk/crates/viper/src/skin_slots.rs`). The game skins a whole character from one list
of 3x4 matrices, one per skeleton bone that any outfit part names (380 for Lucia), filled in by
`0x0534_DBA0` (rcx skeleton, rdx list, r8d count, r9 bone numbers) just before drawing. Re-pointing a
part's palette later changes nothing. So every joint of ours gets a palette slot of its part, and right
after that function returns we overwrite the matrix behind it: `M` = how the bone moved from the rest pose,
in object space. That gave exact arms and legs, half-way and twist bones for elbows, shoulders, hips, knees
and forearms, and free bones for physics; `joint_fix`, the helper weights and the old hair code are off in
this mode (toml `skin_exact`, on). The rest pose faces the other way (X and Y negated) from the live one.

**From a distance** (`far_tables` in `native_mesh.rs`). Every part of an outfit has four levels: near, middle, a
simpler middle, far. All four have to lead to our mesh, or from about 14 m on she turns into Lucia's simple
body with Holo's colours: the drawable copy's further LOD pointers, MID and LOW in the outfit's list, and the
bone tables. Those stand one after the other in a single table; `*(render data + 0xA0)` holds four `u16`
beginnings per part, `render data + 0xB8` the number of matrices the game fills per level (380, 369, 190, 112;
built by `0x027B_AC00`). We set all four to the near one's, every frame, and put them back on `restore`.

**Memory for bodies** (`piece_room`, `release_private` in `native_mesh.rs`). The game's own pool for meshes is
small and it ends itself (int3 at `0x1_4221_9650`) when that runs out: that was the crash at the fifth change
of outfit. Bodies now give their memory back and the next one takes it again, in fixed sizes, half a second
later at the earliest. A piece always goes by its full size in the buffer's own record, however little of it
is filled: the renderer can still hold an earlier view of the same memory, and with exact sizes half of her
flickered in and out after changing from a small outfit to a bigger one (runs 273 to 278).

**Plain helper textures** (`Game::plain_texture` in `textures.rs`). The one-colour normal, gloss and surface maps
are made once and kept. Freed and made again with every outfit, the 4 x 4 pixel maps got each other's memory, and
the renderer went on showing what was there before: with the gloss map's grey as normal map she looked as if she
stood in the shade, lit from the wrong side (about one change in five; never the first outfit after loading).

**Physics** (`chains.rs`, toml `physics`, `tail_sway`). Joints in the `.glb` named
`phys_<hair|tail|ear|cloth|pouch>_<name>_<k>` plus a weightless `..._end` are chains; nothing else is
needed. Fixed 120 Hz, in the character's own space, no world coordinates. `tools/phys_rig.py` adds the
chains to HoloFlow. A tail over a skirt lies on it with some air (`off_the_skirt`, `SKIRT_*`). Try changes without the game: `tests/chains` runs the solver on her recorded motion
(toml `record_motion = true` writes `motion.f32` to the data folder).

**Her tail's own movements** (`Tails`, `Wag`, `tail_pose` in `chains.rs`, toml `own_tail`). Recorded passages of the
real Holo's tail from the VR game (`HoloTail.anim` beside the models, made by `tools/holo_tail_anim.py`, which also
turns passages held to one side back behind her: private, never in git) are the tail's style; the springs only
add what her own movement does to it. Every passage has a mood: usual (rests, swishes now and then), happy,
restless, low, high. The expression chosen in the menu picks it (`mood_of` in `style.rs`), and about once a minute
she is happy for no reason. Less of it while she runs, none in a car. Without the file the tail sways a little as
before (`tail_sway`). Three things made it look pinched and off centre at first: each piece was turned by itself,
so neighbours were twisted against each other (now each is turned from the one before); the first piece swung with
the rest although it grows out of her back; and "straight back" was taken from the curl the tail is modelled in.

**The tail's skin** (`tail_skin.rs`, toml `tail_body`). On loading, the tail's painted weights are replaced: every
point follows a smooth curve through the joints, by three bones at a time, and the fur is made 1.3 times as thick.
The model files stay as they are.

**On bikes, scooters, quads** (`Lap`, `Field`, `rope` in `chains.rs`; `crates/holo-kit/src/shape.rs`). Nothing is known
or set per vehicle. When she gets on a model for the first time, `shape.rs` looks it over with the game's own rays,
from above and below on a 5 cm grid (vehicles only, flag 2; naming her as the one to ignore ignores her vehicle
too), adds the wheels, which rays miss, from the bones `wheel_*`, and turns that into distances on a grid
(`Field`). Vehicles are hollow shells: rooms of less than 30 cm between two pieces count as solid (`filled`), and until
the shape is known the tail stays up behind her (`UNKNOWN`); before that it once fell into a scooter and stayed in there
(run 321). Her body is fixed to the vehicle, so the grid moves with it. The tail is a rope there: weight, drag that
grows with the square of the speed (at 10 m/s about its weight), gusts, stiffness, friction where it lies on
something. The skirt's front goes over her thighs, past the knees, and falls; at the sides sooner; she sits on the
back. Both keep out of the vehicle. `style.rs` asks the game whether the model is a motorbike, bicycle, quad or
jet ski (IS_PED_ON_ANY_BIKE says no to a bicycle). In the rope, too few passes and any push without a counter-push
set it swinging for ever. Try it offline: record a ride (`private/ride-run.sh`, toml `record_motion`), then
`chains mesh ... ride=1 seat=shape_*.txt` and draw it on the real mesh (`private/work/tmp/show.py`). In the game: toml
`debug = true`, `debug_native = "ride:0x736d06980a834213"` puts her on that vehicle, `ride:?` logs them all.

**Her own way of moving** (`loco.rs`, `crates/holo-kit/src/style.rs`, toml `own_style`). Only what is drawn
changes: her clips turn the upper body, both legs are solved back to the game's feet. The clips
(`HoloStyle.anim` beside the models, made by `tools/holo_loco_anim.py`) come from the game and the VR game:
private, never in git. It stands aside in vehicles, water, falls, cutscenes, with a weapon (arms), and
whenever the game has her lean on or handle something.

Its gestures have names; the menu's *Gestures* page (`GESTURES`, `WISH`, `MAKES` in `skin_slots.rs`) lists them, and kind 5
in the file is one she makes only when asked. Five come from the first VR game's touch mode (`--vr1`; `--keep OLD.anim`
adds them to a file made before without the game's own clips at hand). Test: toml `debug_native = "gesture:5"`.

**What she notices** (`crates/holo-kit/src/senses.rs`, toml `reactions`). `tick` lists who and what is near five times a
second, `ask` puts questions to the game on its script thread: who is shooting (every frame), who speaks, sirens, alarms,
explosions, rain, water, whether the sky is open over her. Plain rules make something of it, each with a test:
`Ears` (which noise each ear turns to, and when it bores her), `Fright`, `Damp`, `Meal`. The engine gets it as `SENSES`
(`chains::Feel`): ears are turned about the head's axes before the springs (`listen`, `ear_turn`), the tail's thickness is a
scaling about each piece's middle line in its matrix (`girth`, `thicker`), so a frightened tail is a brush and a wet one
a rope. The moods of the tail follow (`style.rs`). Test: toml `debug_feel = "1/1/0"` (flat, fur, wet; `-` as it comes).

**Beer, boredom, food** (`crates/holo-kit/src/temper.rs`, toml `tipsy`, `bored`, `sits`, `food`). Rules with a test each:
`Tipsy` (follows _GET_PED_DRUNKNESS; drives `DRUNK`, the sway in `loco.rs`, `Feel::tipsy` for tail and left ear, `BLUSH`
and the face *Tipsy*), `Bored` (40 s: a quiet gesture every 22 s, 92 s: she sits down by the game's own scenario "Ground
Bored", 0x1C9DE9F9, the one thing in this mod that gives her a task ("Sit Ground", 0x889397D6, sometimes picks a pose for a
ledge: she sat in the air); any control, danger or police clears it), `Nose`
(food is news once in four minutes). What smells of food is in `food.rs`: 178 places (CC BY 4.0, see there), models by
name (the game's model hash is the first half of MurmurHash3 x64 128 of the name in small letters) and the taco van. The
game has no question "is a mission on", so nothing here depends on one. Test: toml `debug_temper = "0.9/10"` (how tipsy,
how many times faster bored; `-` as it comes), `private/temper-run.sh`.

**The blush** (`tools/holo_blush.py`, shape `blush`). Four strokes on a soft patch on each cheek, real geometry lying under the
skin and pushed out by the shape: the renderer has no transparency there. Its scale: nothing up to 550, all of it
at 1000. The marks move with every other face shape. Models without them simply don't blush.

**On the ground** (`Fallen`, `rests`, `curl` in `chains.rs`). The ground is just under her lowest part, asked for only while the game
says she stands, sits or lies on it (`GROUNDED`), never in water or on a ladder. Knocked down or dead, the skirt closes
round her legs like a blanket and lies on the ground. Sitting on it (the tail's root within 40 cm of it, not
face down) the tail is a rope she lays round her, to the side it is on, at no more than 1.8 m/s. Two things made it circle or
leap at first: "straight out of her back" has no direction along the ground once she leans back far, and what is drawn
is measured from the pose, which turned over with it; on the ground the pose is therefore the rope itself. And a tail a
metre long needs a wider nest than one of 85 cm (`ROUND_HER`), and must gain no speed from being pushed out of things, or it
hunts for ever. Getting down and up (`squats`: low, knees raised) the skirt follows the lap as on a bike, but her legs still
push it. Replay a recording: `chains rest motion.f32 FROM TO`, with `RIG=` the outfit's own chains and `TAILS=` HoloTail.anim:
with the standard rig alone the game's trouble didn't show.

**In cars, buses, boats** (`Seat`, `Lap::tucked`, `snuggle`, `seated` in `chains.rs`; `ABOARD`, `ENTERS` in `style.rs`). Skirt and tail used to
hang through the floor of low cars. Nothing is known per vehicle; her own pose says where things are: the seat is under her
thighs as far as just before the knees, the floor under her feet, both come up under her while she sits down (`SUNK`). The skirt
goes over her lap, at the sides and behind it lies on the seat and falls before the knees; the weight of all that (`seated`)
follows how level her thighs are, and when she gets up it is quicker than her legs (`rises`), or she would stand with the skirt
still gathered before her. The tail lies round her waist, along the top of one thigh, its tip across at the knees
(`ON_HER_LAP`), on the side away from the door; it is put there at once and only what is drawn goes over (`EASE_SEAT`): swimming
there it got lost behind her. In there no wind, no turning along with the bend, at most 3 m/s2 of what the car does.
`ABOARD` is only true when the game has answered that this very model isn't ridden astride (a bike would be a car for one
frame, and the tail fall into it), and from the open door on (GET_VEHICLE_PED_IS_ENTERING): "in a vehicle" comes 0.6 s
after she has begun to sit down. The mod's own horse cart doesn't use it (she isn't in the vehicle for the game's
functions there). Tests: `chains hard ... seat` prints distances with a limit each (`BAD` = too much); a recorded drive:
`chains car motion.f32`, `UP=1` while she gets up; in the game `private/car-run.sh` (put into cars) and `private/door-run.sh` (by the
door), cameras `debug_camera = "low"` and `"lap"`.

**Under the skirt** (`skirt_lining.rs`). The dresses are modelled to be seen from outside; inside, cloth and body are partly
missing. On loading, a skirt (`cloth` chains) gets a plain inside along its hem and a shallow dome a hand above it, in
the dress's own light cloth and on the same bones. The files stay as they are.

**Eating and drinking** (`Sip` in `skin_slots.rs`, `lips_to` in `senses.rs`, toml `sips`). The game brings a can to the
original's lips; Holo's mouth is 3 cm lower and 2 cm further forward, so the can was at her eyes. The thing cannot be moved
(it is drawn by the game), so neck and head bend until her mouth is there: `reach_for`, two joints, one after the
other. When: how far the thing's own box (GET_MODEL_DIMENSIONS and its place) is from the original's lips, and whether
it is in front of them. The hand's distance is no use: she also holds a can up to look at it. Where a model's mouth is comes
from its mouth shapes (`MOUTH` in `face_morph.rs`). The game's own animations for tests: `private/eat-run.sh`.

**Fingers** (`Source::Joint`, `fingers` in `skin_slots.rs`). Joints of a model named like the game's finger bones
(`SKEL_<L|R>_Finger00` to `43`) bend as those do, each about the middle of her own finger; the knuckles sit where
the game's are, so her hand closes round what the game puts in it. Before, they were stiff extras riding on
the hand. Nothing has to be set.

**Things she holds** (`HELD` in `style.rs`). The game hangs a bottle or the phone on its own hand, and her own way of
moving took the arm elsewhere: the thing floated beside her. While the game says there is something in either
hand, or that she carries something, the arms are the game's; legs and body stay hers.

**Face** (`face_morph.rs`, the menu's *Facial expression*, toml `facial_preset`). Her mesh doesn't hang on the
game's face bones, so posing those did nothing. Now two things move her own face shapes (`.morph` beside the
model): the game's face, read from its face bones each frame (`read_face`; measured on the selfie camera's seven
faces), and the expression chosen in the menu (`EXPRESSIONS`), which stays until another is chosen while she goes
on blinking and talking. Every model uses one set of shape names (`Ch`); what one lacks is left out, and the menu
offers only what the model can show. `tools/vr_holo_rig.py ... --morph-only` makes the file for the VR
models, `tools/pmx_face_shapes.py` adds the missing shapes to the MMD ones. Old files still work, with less in them.

**Another voice** (`crates/holo-kit/src/voice.rs`). Every spoken line in the game's archives is one uncompressed
block of Opus packets. If `mods/voice/Holo.voice` is in Holo's data folder, its blocks (same size, same packets) are
laid over the game's while it reads them, through PengVIn's file watcher; no game file changes. It follows
`enabled`, so plain Lucia has her own voice; toml `voice = false` turns only that off. The file isn't part of the
mod and must never be: it is made at home. The format is at the top of `voice.rs`. Lines in cutscenes are mixed
with everything else and aren't covered. Paused since 2026-12-24; the notes are in `private/voice/VOICE_HANDOFF.md`.

**The dark spot on her head** (`p_uv` in `native_mesh.rs`). The game lays details of the original's bare skin over
whatever is drawn with her body, by the mesh's own texture coordinates, from 0 to 1 only. One of them landed in
the hair on Holo's sheet. Our coordinates are therefore written one sheet to the side and one up (u - 1, v - 1): her
texture repeats and looks the same there, the game's details don't. They go on with their edge instead: with u - 1 alone
the sheet's whole left column was drawn out over her, dark bands straight across the tail ("soot", the user's pictures of
2026-12-24) and stripes on the skirt. Past the corner it is one point. Test: `private/soot-run.sh N MODEL`, runs 376
(before), 377 (after), 378 (all outfits).

**Models.** `HoloPhys` = HoloFlow with chains and clean hair normals; `HoloBest` = that, polished
(`tools/holo_polish.py`: straight seams, thin cords, 4096 atlas). Matte cloth and hair: the surface
map on sampler `c1c01cc4` is plain green (red = light shining through and gloss, green = roughness; toml
`native_surface`).

**Outfits.** L (her menu; F3 is PengVIn's performance display, F4 and F6 to F9 are Kerosene's), then *Outfit*: `HoloBest`, `HoloDress` (second
VR game), `HoloBakery` (first VR game, apron), `HoloTravel` (first VR game, the travelling clothes; `HoloBest` is the MMD
model's). The three VR ones are private; `tools/vr_holo_rig.py` (`dress`, `bakery`, `travel`) makes them
from the glbs in `private/work/understand/vr2-holo/`. The game's shoulders are 4 cm lower than the VR model's:
the head has to come down with them, or the neck gets long. A change of outfit takes about two seconds in
which she isn't drawn (the game is redoing Lucia without her hair). Skirt columns are `cloth` chains round the hips (40
joints there at most).

**Tested in the game on 2026-12-23** (hidden runs 151 to 173): Holo alone, all four together, the wagon with
both on the bench, the trading menu, changing outfits, wagon in the dress, the cart with plain Lucia,
Lawrence as the player. Not tested: long play, weapons, swimming, cutscenes, dying, stairs, switching leads by
the game's own wheel, buying and selling again after the split.
Runs 175 to 193 (same evening): thirteen bodies in one session with all four mods, the three VR outfits near
and far (3 to 45 m), the tail over both skirts, the menu on L, the setup as installed.

Runs 202 to 205 and 230 to 234 (same evening): hands folded on a railing, the selfie poses in three outfits, the
phone in her hand standing and walking, every expression, the menu picking them, the selfie camera's faces,
Lawrence unchanged. Run 260: her spoken lines exchanged (a tone instead of her voice). Not tested: a bottle in her
hand, Lawrence's expressions (he has no menu key). Selfie from the keyboard: up, right, right, Enter, then C; right =
next face, mouse wheel = pose.

Runs 262 to 286 (2026-12-24): the dark spot (gone in all four outfits, from both sides), her tail's own movements
standing and with each mood, the white dress on a BMX and a sport bike, the bakery dress on a cruiser, sixteen
changes of outfit in a row (whole and lit every time). Scripts: `private/ride-run.sh`, `spot-run.sh`, `chain-run.sh` (outfits one after the other).
Runs 290 to 309 (same day, after the user's remarks): the tail as a rope and the loose skirt on a scooter, a BMX, a
sport bike, a big motorbike and a quad. Not tested: jet skis, a passenger behind her (the tail would go through them).

Runs 310 to 321 (same day): the can and the burger at her mouth (312, 313), fright, wet fur and ears by `debug_feel` and a
real explosion (314), the gestures (315, 318), heavy rain (319: weather `am_heavyrain`; plain `rain` only clouds over, and
SET_RAIN does nothing), into the sea and out again (317), the menu's gesture page as installed (320), the scooter (321, tail stuck inside it) and with that mended scooter, sport
bike and BMX (322 to 324). Not
tested: somebody else shooting at her, food and drink bought in the game (the tests play the game's ambient
animations), eating while driving.

**Known oddities.** Now and then a phone hangs in the air about 1.5 m from the player: a person the game keeps
there unseen (model 0xb7b4fc806678d5d2) holds it. Plain Lucia's shirt front is missing up close even with none
of our mods on. A leg can still show at the back hem of a skirt for a moment in a sprint.

**The machine's limits.** 30 GB of memory, `/tmp` is in memory, 16 GB on the card, of which a run takes about
11. On 2026-12-23 Linux killed the desktop app for lack of memory, and later garbage showed on the desktop
during a run. So: one heavy thing at a time, big work in `private/work/`, runs at 1920x1080 only
(`private/ghost.sh` checks both kinds of memory first). `private/shrink.py` turns old shots into JPEGs.

**Testing** without touching the user's screen: `private/ghost.sh bash private/play.sh N` (hidden desktop,
own keyboard; KEYS, MODS, MODEL, GO, SHOTS by environment), then `private/sheet.py`. Settings and what is
switched on are put back afterwards. Still tell the user, since the graphics card is shared.
### First person (2026-12-24, night)

- PengVIn puts the game's own first person on V / View (`title.first_person`, on by default). The camera sat in our heads: hair and mouth filled the picture.
- In first person the game skins the player TWICE a frame: for the picture with their skeleton, then for the shadow from a passing copy of it on the
  stack, with the same list of bones (`skin_slots::stands_in`, `Body::aside`). Both get our matrices now; before, the shadow was torn.
- Picture: all that hangs on the head goes into the neck (`gone`). No shadow pose seen for 0.2 s: the head goes behind the camera instead (`BEHIND`).
  On a bike the shoulders are level with the camera and before it: they go back and down to where they are when standing, hands stay (`sit_up`, `drawn_from`).
- When: `style::eyes` (the game's first person and the camera within 0.5 m, or any camera within 0.17 m of the head). toml `hide_head = false` to compare.
- `Rotation` is in RADIANS: `sounds::hear` took it for degrees, so left and right of her sounds were wrong. Fixed.
- Tests: `private/work/tmp/fp.sh N holo|law STEM` (`CAM=off`; the key step `fp:MOD` presses V until the log says so), runs 411 to 433. Seen: on foot,
  sprint, phone, car, dirt bike. Not seen: weapons, swimming, scenes, other bikes, mirrors, conversations.

### Lawrence brought up to Holo (2026-12-24, night)

- `Lawrence.*` is the user's `KraftJason.*` corrected: fingers laid as Jason's lie at rest (his were straight, Jason's bend by 45 degrees: they pinched
  into a claw), slimmer, head 7.5 % larger (`private/work/law/fit.py`), then rounded, with Miami look and relief (`private/work/law/fine/make.sh`).
  `KraftJason.glb` stays as "Merchant (as he was)". Jason's finger bones are in the debug log now (`bone_rig: skel SKEL_L_Finger..`).
- Hands, second go (the first version's fingers went in waves; the user saw it at once): his whole hand sat 13 degrees sideways of Jason's at the
  wrist. `fit.py` now turns the hand onto Jason's palm first, then lays each finger along one smooth curve in the plane its joints hinge in, with
  new joint places and weights. `private/work/law/pose.py` and `round.py` draw the hands from a log's bones, but judge them in the game, close up (`debug_camera = "hand"`).
  Input is `private/work/law/c/`; the wavy version is in `private/backup-law/wavy-hands/`. Runs 409 (still wavy) and 410 (right).
- L opens the menu of whoever is played (`Character::is_meant`); `Lead::he` for its wording; `temper::TAILED` keeps him from combing a tail.
- Moods, dozing, reactions and sounds are the shared code. No gestures, no walk of his own, 8 face shapes.
- The mods never decide who is played (the user, 2026-12-28). `play_as` is gone and ignored in old settings: the ped it made was
  none of the story's leads, so the game's own switch and Kerosene's refused it. Test runs have `test_lead`, only with `debug = true`.
- PengVIn 0.3.3 nightly (04279a08, 2026-12-27) goes straight into the newest save and loads it in 5 to 10 s. `play_as` (now `test_lead`) then gave the player another
  ped in the middle of the load, and the loading screen never ended (3 of 4 starts). `natives::world_up` now has to say yes first: no loading screen,
  load scene or player switch, and the picture faded in, for 60 frames. Runs 435 to 437 hang, 439 to 444 load; `private/load-run.sh N` is the check.
- Tests: `private/law-run.sh N [STEM]`, runs 404 to 410. Not seen: weapons, cars, scenes, dozing, switching leads in the game.

### The finer models (2026-12-24, night)

- `<Model>Fine.*`: the user's five models refined, as outfits of their own ("(finer)" in the menu); the ones they come from are untouched, as
  the user asked. Put together by `private/make-fine.sh`: rounder meshes from `private/work/finer/finer.py` (at the limits: 31,000 triangles
  from the hips down, 60,000 above), relief from `private/work/relief/all.sh` (strengths at the top of `relief.rs`).
- Relief: `<stem>.norm` / `.miami.norm`, 2048, red to the picture's right, green to its TOP (measured, run 398). `RELIEF_MAP`; the
  vertices carry tangents only for a model that has one; it alone gets smaller copies for afar (`kept_texture(.., true)`).
- A skirt gives up to 38 % at the front over raised knees (`Chain::long`, `GIVES`, `stretch`), only for models with a relief (`chains::GIVING`).
- Runs 399 to 403. Car, dirt bike (all four VR ones, runs 469 to 473, `private/veh.sh N MODEL`) and the opening scene (the dress, run 474): fine.
- Since 2026-12-28 the four finer VR models are *the* outfits in the menu, without the word finer; the less detailed ones, the MMD models and
  every file without a name are on its page *Deprecated* (`Lead::deprecated`, the user's wish). The VR games' own had 15,400 to 19,700 triangles.

### Miami mode (2026-12-24, night)

- A second look per model, made for the game's light: `<stem>.miami.tex` (colours toned down, soft shadows baked in) and `<stem>.miami.surf`
  (what she is made of). toml `miami` (off), a switch in her menu; flipping it builds her anew (2 s). `look.rs`, `SURFACE_MAP`.
- The surface map (sampler `c1c01cc4`), measured with a chart on the skirt (run 387): green = roughness, shines below about 120; red = the
  game's skin, only at high values, and then legs and fingers glow like a lamp against the light: left at 0; blue, alpha: nothing seen.
- `tools/holo_light.py STEM BAKE OUT` makes both files. BAKE comes from `private/work/light/bake.sh` (short rays, half a minute a model).
- Pictures in the same lights: `private/light-run.sh N STEM`. Not tried: car headlights.

### The lead in the picture (2026-12-31)

- Reported: in some scenes she was plain Lucia. Seen in the prologue (run 475: the police car, the counsellor): the game has JASON as the
  player there, and the Lucia in the picture is a ped made for the scene, thousands of metres from him. The mod only knew the player.
- `Character::find_guest` picks who wears the model: the player if the lead is played, else the lead nearest the CAMERA (45 m, kept up to 90).
  `wearer` is asked everywhere the player was. One at a time: the engine's physics, face and style are one set per library.
- Things are built in scenes now (`awaited`: hidden from the start, `REDO_SCENE`). Before, a scene that began without the model stayed so.
- Tests: `private/scenes.sh N SECONDS SEEN MODS` plays a new game forward by itself (toml `debug_native = "story:12"`); with `debug` the log has
  a line a second of every scene (`scene:`). Run 475 before; 476 after with Holo alone, 480 with Lawrence as well.
- Run 477 ended the game: an outfit the game is making anew already says how many parts it has while the pointer to them is still null.
  `render_data_ptrs` leaves such a one out now, and a model only goes on once `outfit_now` was the same for 8 frames. A lead who isn't near
  can take 7 s to load; in a scene nobody is hidden for longer than `VEIL_SCENE`.
- Not seen: scenes after the prologue, missions with both leads side by side. Two of the same lead in one picture: only one gets the model.

### Scenes and costumes (2026-12-24, night)

- The new game's opening put Lucia in a costume without our parts while `tick_player_mesh` stood still for the scene, but
  `skin_slots::after` went on writing Holo's bones into the list: eyes and teeth floating, arms in shreds.
- `after` writes nothing now unless all our bones have a place in the list and `Body::worn` says our parts are on her (`is_worn`, asked every
  frame, also in scenes). A list of bones not seen before waits for one such answer (`trusted`).
- `Character::follow` looks after what is on, in scenes too: finds our parts in the new outfit (`rebind_outfit`), and for a costume without
  them puts on the model's default outfit (`tick_costume`, `Costume`). In scenes nothing is built. If the parts are new ones it is
  built anew (`can_return`; since 2026-12-31 also while the scene goes on). She is hidden meanwhile: `hide`/`show` keep the one record of whom.
- So story costumes and bought clothes never show on her.
- Tests: `debug_native = "costume:N"` (one of Lucia's 272 outfits, `costume:N/scene` as in a scene); a new game on the hidden desktop, see
  runs 383, 384, 386 (`private/soot-run.sh` with KEYS_: esc, down, enter, down, down, enter, enter, enter). Test runs use a copy of the saves.
  Not seen: scenes later in the story. Before this: `private/backup-night/*.before-costume.rs`.

### Sitting, nights, sounds, Myuri (2026-12-24, evening)

- `viper/src/sitting.rs`: her arms, head and back over the game's sitting pose: she combs the tail on her lap, or dozes. Wishes come
  from `temper::Rest` through `sitting::GROOM` / `DOZE` (0 or 1000, 0 at once when a control is touched); `STROKES` and `JERKS` count
  back. The tail comes over her lap in `chains.rs` (`Feel::groom`, `over_her_lap`). Her hands wait for it (`laid`), at most 5 s.
  The arm goes from the game's pose to hers about the shoulder (`mix`), not joint by joint: that wound round itself.
  Bench: `tests/sitting`, scripts `private/work/sitting/{b,all,ut}.sh`, `sum.py`. One jump is left in 126 cases, when the wish is
  switched at random moments (cart-test346, 144 Hz).
- Night: `temper::late(hour)`; from ten on she yawns more and her ears hang; sitting, she looks after her tail for a moment, then nods
  off. Shots and loud things nearby wake her. Expression "asleep" (not in the menu). An expression can shut her eyes only since now:
  the blinking used to overwrite it, for the yawn too.
- `holo-kit/src/sounds.rs`: steps, tail, combing, sitting down, through one `pw-cat` process beside the game's audio. Files: 48 kHz mono
  wav in the data folder, `mods/sounds/holo/<class>_<n>.wav`, made by `tools/holo_sounds.py` from the player's own copies of the VR
  games; not in git. `skin_slots::MOVED` tells how she moved. The game has none of the calls for a ground material: always "stone".
  Eating and drinking have files, but are not wired up (the game has its own). Nobody has listened to it yet. In tests
  `private/work/fakebin` (first in PATH) records it in place of `pw-cat`.
- Myuri: `tools/vr_holo_rig.py myuri`, `private/work/myuri/make.sh`; an outfit in the menu. Model private, like the others.
- A skirt over raised knees (the second in which she sits down or gets up) is too short to reach the ground and stands open ahead.
  Closing it round her legs like for a fall was worse: a tube with its mouth to the front.
- toml: `grooms`, `sleepy`, `steps` (true), `sounds` (0.6, or false). Test: `debug_temper = "tipsy/times faster/hour"`.
- Before all this: `private/backup-night/` (sources, and `installed/`). Runs 367-375.


## 1. Where things are

| What | Where |
|---|---|
| This repo (git, branch `master`) | `~/Holo-PengVIn` |
| Release source on Windows (read-only reference) | GitHub `unclesam69/Holo-Player-Skin` v1.0.0-beta.1, commit 952abf9; imported unchanged as commit `a7f7842` |
| Game | `/run/media/<user>/Nvme/gta6/GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe` (from `~/.config/PengVIn/config.toml`) |
| PengVIn binary | `~/.local/share/PengVIn/current/pengvin` |
| Installed mod | `~/.local/share/PengVIn/mods/holo-player-skin` (enabled in `mods/state.toml`; backup `state.toml.bak-holo`) |
| Mod data: settings and models | `~/.local/share/PengVIn/mods/.pengvin/data/holo-player-skin/mods/` (`viper_model_replacement.toml`, `models/`) |
| Mod log | `~/.local/share/PengVIn/mods/.pengvin/logs/holo-player-skin.log` |
| Run logs and screenshots | `~/.local/state/PengVIn/runs/<run>.log` and `<run>.shots/` |
| Save backup taken before the port | `~/.local/share/PengVIn/saves-backup-before-holo-20261220` |
| Original MMD model | `/run/media/<user>/ssd (sata 2)/Apps/mate engine/MMD Spice Wolf  VR Holo (Ske7ch)/Holo PantsVer (Original Size).pmx` |
| PMX→glb converter scratch copy (used by `tools/full_detail.py`) | `/tmp/claude-1000/s/675714543348/scratchpad/conv` (`prepare.py` patched for backslash texture paths, its texture check commented out; `pmx.py` checks the PMX's SHA-256). **Scratch: may be wiped; it was copied from the release's converter.** |
| Backups of earlier model variants | `private/bak-face/` (`.bighead`, `.mmdhead`, toml before hair-off), `private/bak-hairweights/`, toml `.bak-before-full`, `.bak-before-smoothbody` |

Repo layout: `model/` (the mod crate and PengVIn glue), `holo-sdk/crates/viper/` (the VIper engine:
`native_mesh.rs`, `hair_sim.rs`, `joint_fix.rs`, `face_morph.rs`, `facial.rs`, `bone_rig.rs`),
`holo-sdk/crates/viper-layout/` (game offsets and RVAs), `tools/`, `tests/`, `package/` (the settings
file that ships), `reference/`, `private/` (ignored).

---

## 2. Build, install, test

```bash
cd ~/Holo-PengVIn && ./install.sh
```

`install.sh` runs `cargo build --release --target x86_64-unknown-linux-gnu` in `model/` and copies
the library into the mods folder. **Pitfall:** without `--target`, cargo output went to
`target/release` while install copied a stale file. The script now always passes it.

Toolchain: `cargo +1.100.1`.

### Scripted in-game test

```bash
SCENE=tests/holo-size.txt ROOM_SCALE=8 EXTRA_TOML='debug = true' tests/size-runs.sh private/OUTDIR HoloFlow
```

- `size-runs.sh` copies the settings file, sets `to = "glb:<MODEL>.glb"` and `native_room_scale`,
  appends `EXTRA_TOML`, runs `pengvin run --scene ...` (killed after 420 s), copies the mod log to
  `OUTDIR/<MODEL>.mod.log` and the run's shots to `OUTDIR/<MODEL>.shots`, and **restores the
  settings at the end**.
- **Pitfall:** don't edit the installed settings file while a run is going; the restore at the
  end overwrites your edit.
- **Pitfall:** if `OUTDIR/<MODEL>.shots` already exists, the new shots land in a subfolder
  (`<MODEL>.shots/<run>.shots/`). Take the newest subfolder.
- Scene scripts support only `go`, `clock`, `weather`, `wait`, `shot`, `freeze`, `player` and empty
  lines. **There is no input or animation control**, so a test can't make her raise her arms,
  drink or turn her head. Strong poses have to be checked by the user in play.
- Scenes: `tests/holo-size.txt` (13:00, sunny, two shots) and `tests/holo-shade.txt` (20:30 dusk,
  for shading).
- **Earlier tests failed to load about 1 run in 3:** Lucia spawns in a different outfit, or the mod runs
  before her outfit is complete (log: `can't be built ... refused` or `simplified`). Just rerun;
  the scripts loop up to 3 tries.

### Rebuilding the model

```bash
python3 tools/full_detail.py CONV_DIR "Holo PantsVer (Original Size).pmx" models/Holo.glb models/HoloFlow.glb --smooth-hair --fit-hair --smooth-body --head-scale 0.87 --mouth-shift -0.017,-0.0096
```

- It writes `HoloFlow.glb`, plus `.hair` (the hair physics rig) and `.morph` (face shapes and
  the list of rigid necklace vertices) beside it.
- Copy `Holo.tex` to `HoloFlow.tex` unchanged. The earlier `HoloSmoothBody` is the fallback.
- **Pitfall:** the side files are named from the output path minus `.glb`, so writing to
  `X.glb.new` produces `X.glb.hair` and `X.glb.morph`.
- **Pitfall (fixed):** the tool replaces `sys.argv` for the converter; its own flags are read from
  `ARGS`, saved first.
- Preview without the game: `python3 tools/preview_glb.py MODEL.glb MODEL.tex out.png front side back`.
  It shades every triangle flat, so it always looks faceted.

---

## 3. How PengVIn runs mods

- **Mod ABI v1** (`pengvin-mod` crate, `declare_mod!`, the `NativeMod` trait). The host gives the
  mod logging, memory access (writes notify VRAM), hooks and GPU extras.
- **Hooks** (`crates/holo-kit/src/glue.rs`, `skin_hook.rs`):
  - `hooks.stage_entry` on the game's cheat-input handler, `CHEAT_PROCESS_PAD_INPUT` at RVA
    `0x01BAE8B0`, using its first 7 prologue bytes.
  - `hooks.stage_call` at `STREAMED_MOVIE_CREATE_CALL` → `GFX_CREATE_MOVIE`, for early
    registration.
  - VIper does its per-frame work from the input handler. `tick` is empty.
  - **Why:** running from tick during loading hung the loading screen forever. The input handler
    still fires during loading under PengVIn, but it's safe.
- **Overlay:** `gpu_ext().set_external_overlay` exists, which is how the release's fallback drew
  Holo over the finished frame. It's off now.
- **Emulated D3D12X buffer descriptors** differ from Vodka's:
  - **PengVIn** keeps bare hardware descriptors: word 0 = base address low; word 1 low 16 bits =
    base high, upper bits = stride; word 2 = size in bytes when stride is 0.
  - **Vodka** used `vVIE`-tagged records.
  - `native_mesh.rs` (`rec`/`make` in `player_mesh`) handles both. Without this, the in-game swap
    failed and the release silently fell back to the overlay.

---

## 4. How the game draws and animates Lucia (what VIper relies on)

### Outfit parts and buffers

- The player ped's drawable is split into **outfit components** ("comps"). With Lucia's usual
  outfit, parts **1, 5, 7, 8, 12, 13** are present.
- The mod hides Lucia's parts and puts Holo into parts **7 and 8** (the "motion pair"; log:
  `comp[7] ... comp[8] ...`).
- Holo gets **private buffers** (`xmem_alloc_gpu_memory`), sized by `native_room_scale` (1–8),
  so they can be bigger than Lucia's.
- The 16-bit index format caps each part at **65,535 vertices and 65,535 triangles**. The current
  model is 38,259 source vertices and 65,793 triangles over the two parts.
- If Lucia spawns in another outfit (seen: parts 2, 3, 4, 5, 9, 10, 12, 13), the motion-pair check
  fails. The mod retries and repeats the outfit step once. This does not support alternate layouts.
- The game sometimes re-shows the original parts; the mod logs `the game showed the original
  character again ... hidden again (#N)` and re-hides them. That's normal.

### Vertex buffer layout (SoA)

- A 128-byte header, then one stream per channel.
- Header words 0..22 are the GPU channel table: `(offset >> 1) << 8 | format`.
- Words 24..26 are the position quantization origin (f32) and words 28..30 its scale.
- **Position** (channel 0): a packed u64 decoded as `q0 = (r >> 8) & 0xffffff`,
  `q1 = (r & 255) | ((r >> 24) & 0xffff00)`, `q2 = r >> 48`, then `origin + q * scale`.
- **Vertex space = bind object space with X and Z swapped** (`bind_to_vertex_space`).
- **Channel 16:** blend weights, u8 × 4.
- **Channel 20:** blend indices, u8 × 4 (or u32 × 4). These are **palette slots**, and the palette
  maps slots to skeleton bones (`model_palette`). The mod rewrites the palette in place for Holo's
  bones (the "exact palette" and "helper slots" logs).
- **Channels 17/21** (second weight set) and **33** are zero-filled. **Channel 24** is colour/AO:
  model colours or white. Channel 28 holds the UVs.
- Per-frame vertex edits (hair, face, joint correction) write packed positions into the CPU copy
  of the private buffer, over a contiguous "flex range" of built vertices (the `Flex` struct in
  `native_mesh.rs`).

### Skeleton (Lucia, 812 bones)

- Bone IDs are lowercase JOAAT hashes (`joaat_lower`). Index lookup uses the game function
  `SKEL_CONVERT_BONE_ID_TO_IDX`. Live transforms are read through `SkeletonBufferView` (local,
  object and bind-local arrays). The bone survey (`debug = true`) logs them all.
- **Standard body bones:** `SKEL_Head` is index 224 (`0x34c53e77`). The hair is skinned through
  `0x89ea2ed6`. Neck0 = 217, Neck1 = 218, L_Clavicle = 114.
- **There are no named roll or twist bones** (`RB_*ArmRoll`, `RB_*ForeArmRoll`, `MH_*Elbow` are
  absent).
- **There are unnamed helper/corrective bones** the game drives itself:
  - 12 under each clavicle (around indices 199–207 and 424–432), turning up to about 70°.
  - Many more around the arms and legs, among the bones with no parent link (583–811).
  - Lucia's own mesh is weighted to them. Borrowing those weights for Holo
    (`native_helper_weights`) stretched her raised arm, so it's off.
- **No hair or cloth bones:** no bone chains trail from the head or shoulders, and only 3 bones
  under the head sit more than 13 cm from it. So the game has no native hair physics to hook
  into; any hair motion is ours.
- **Facial rig:** about 230 face bones. The ones used:
  - `FB_Jaw` (index 252): its rotation from bind is the "mouth open" signal. It stays under about
    3° at idle and opens a lot when drinking.
  - `FB_Retargeting_L_EyeLid` / `FB_Retargeting_R_EyeLid`: these sit 30–45° from bind all the
    time, so a blink is detected as a quick move away from their recent average, not from bind.
    That gives about 10–17 detected blinks per 25 s.
  - Lip bones `FB_Retargeting_C_LipUpper` / `C_LipLower`: their positions are only meaningful
    from the **live object transforms** (the parent table doesn't link them).
- **Mouth position:** measured in the head bone's frame, Lucia's mouth is at about
  `(-0.019, 0.102, 0)` m. The release Holo's mouth was 1.6 cm higher and 0.9 cm further forward,
  which is why bottles went into her chin. The `--mouth-shift` fixes that.

### Skinning behaviour

- The game blends bone matrices linearly, so bent joints collapse ("candy-wrapper" pinching at
  elbows and shoulders).
- `joint_fix.rs` pre-moves every two-bone vertex each frame, so the game's linear blend lands it
  where a smooth rotation about the joint would.
- The model is re-posed into the game's rest pose at install (`native_repose`).
- glb → bind fit: scale 0.9396, glb Y up → bind Z, mirrored.

### Arm alignment

- The tested two-part build uses spare slots 51 and 177 on part 8 for the upper arms.
  The fitter selected them by matching rest transforms. Slot numbers can vary by outfit.
- With both legacy retarget options off, align the shoulder, elbow and wrist after the
  rest-pose rotation. The measured offsets were approximately 29, 36 and 34 mm.
  Fingers follow the wrist offset. Joint correction uses the remapped palette.
- The user confirmed the drinking pose looked good. Check crossed arms and hand on hip
  separately. Leave helper weights off.

### Materials and shading

- Holo's material reuses Lucia's shader instances.
- On the two-part player path, `tick_texture` binds Holo's colour to `c8e8c282` and
  `0149d3c3`, flat normals to `d7c38241` and the detail slots (`0cd27763`, `7c0055b9`,
  `50786037`, `f7589342`, `7190cd19`), and solid grey (40,40,40) to specular `c1c01cc4`.
  Check `viper-layout/src/game.rs` for the main texture hashes.
- `native_white_tex` overrides the main slots after binding. Its log counts newly backed-up
  slots. A previously saved slot can report zero and still change visibly. The last three
  detail slots above get rebound after the white test.
- Dusk test (20:30, am_sunny, HoloSmoothBody, room scale 8): whitening `c1c01cc4` reduced
  the bright forearm streak but left dark patches on the torso and arm. Before arm alignment, the wrist
  pinched in both runs when the hand rests on the hip. Poses vary between runs.
  Earlier no-hair and smoothed models also showed blotches.

---

## 5. The model's relation to the MMD original

- MMD Holo is about **1.26 m** tall (15.69 units at 8 cm per unit). In game, Holo is about
  **1.87 m**: the release `Holo.glb` was stretched to Lucia's adult skeleton.
- The converter maps PMX → glb as `(p - [0.016, minY, 0.08]) * [-1, 1, -1] * 0.108`. glb vertex
  `k` is PMX vertex `ids[k]`, with vertices duplicated per material.
- The release body is about 1.18× the converted PMX, but the release head was 1.356× (a
  similarity fit on head vertices, about 7 mm mean residual). That made the head about 1.15× too
  big for the body.
  - `--head-scale 0.87` restores the MMD head-to-body proportion.
  - 0.7375 ("1:1 with the converted PMX") looked far too small: the user rejected it.
- **Face shapes** (PMX vertex morphs, `.morph` file): blink (a group of the two winks), あ い う え お,
  smile, eye smile and winks.
  - Offsets are `s * R * (d * flip * 0.108)`, then multiplied by the head scale on head vertices.
  - The runtime uses `blink`, `a` and `o`.
- **Original HoloSmoothBody weights:** the head only above Y = 1.40 (glb), blending to at most 55%
  Spine3 at the tips (Y = 1.02). The release's own weights made the lower half follow her back,
  which looked "glued" when she turned her head.
- **The necklace** (PMX material `neckle-pocket`, 1,375 vertices after smoothing) is listed as
  `rigid` in `.morph`: no helper weights, no joint correction. Borrowed weights crumpled it.

---

## 6. Settings that matter (installed `viper_model_replacement.toml`)

```toml
to = "glb:HoloFlow.glb"
native_room_scale = 8         # private buffers up to 8x Lucia's
overlay_fallback = false      # never draw over the frame
hair_physics = false          # old Verlet solver, requires head-only weights
# hair_sway = true            # default, damped springs on the weighted hair
native_helper_weights = false # stretched the raised arm
# defaults (unset = on): joint_fix, face_animation
# tests: face_hold = 1 (eyes shut) / 2 (mouth open) / 3; native_white_tex = "hash,..."; debug = true
```

Many other `native_*` keys come from the Vodka-era experiments and are left as they were.

---

## 7. Things tried that didn't work (don't repeat blindly)

- **Running VIper from tick:** hung the loading screen.
- **Hair physics:**
  - Reweighting hair as a "split" looked like a split, not physics.
  - A real Verlet sim was too wiggly at first, then jittery from fighting body collisions
    (fixed by keeping targets outside the body).
  - Keep that solver off for HoloFlow and HoloSmoothBody. The new `hair_sway` spring pass uses the
    existing head/spine weights and the .hair vertex list. It runs after joint correction.
    Head angular velocity, body turns and movement drive three damped springs. There is no
    body collision in this mode. Check the back and shoulders during turns.
  - HoloFlow has 2,808 moving hair vertices. Its shoulder clearance comes from rest shape
    and weighting. In extreme poses clipping remains possible.
  - The earlier HoloSmoothBody mesh uses 323 of the 867 rig vertices below GLB Y=1.48. The others have
    no triangles. The first daytime run logged a peak spring offset of 44.9 mm over 600 frames.
- **Other Holo models on the drives** (VR rip, `Holo.vrm`, Codex-made models): the hair doesn't
  fit the MMD body, per the user.
- **Borrowing Lucia's helper-bone weights:** shoulders looked fine at idle, but the arm stretched
  and darkened in a drinking pose. It also crumpled the necklace until the necklace was excluded.
- **Scaling the head to exactly the converted PMX size:** too small on the stretched body.

---

## 8. Suggested next steps

1. Check crossed arms, hand on hip, hair turning and blinking in play (none of these
   can be scripted).
2. Shading: test the remaining slots individually (`0814a7fc`, `12f4ebeb`, `cdb6a6b5`)
   in `tests/holo-shade.txt`. Verify each binding before drawing conclusions.
3. Loading reliability: let Holo install into other outfit-part combinations, or retry when the
   outfit settles.
4. Pick mouth vowels from Lucia's lip bones, and maybe add the smile.
5. Before any release: drop the Vodka-era keys, move the tuning logs under `debug`, and ask the
   user before pushing anywhere.
