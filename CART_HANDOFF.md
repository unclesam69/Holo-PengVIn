# RDR2 horse and wagon in GTA VI: handoff

Updated 2026-12-22. PengVIn on Linux, GTA VI Xbox build 1.0.2.1, mod `holo-player-skin`.
`HANDOFF.md` covers the character side of the mod. The previous version of this file, about the old low-seat wagon, is in `private/docs/CART_HANDOFF.before-rdr2.md`.

## Four mods since 2026-12-23

What was one mod (`model/`, kept as an unshipped dev tool) is four now, each a library of its own with its
own copy of the engine. File names below that start with `model/` mean the old place.

| Mod | From the old mod | Sources |
|---|---|---|
| `horse-cart` | wagon, horse, driver, the seat beside the driver | `wagon/horse-cart/src` (`horse_cart.rs`, `driver.rs`, `gaits.rs`, `cart_hitch.rs`, `draw_spy.rs`, `pair_guard.rs`, new: `passenger.rs`, `api.rs`) |
| `merchants-road` | trading, purse, music | `wagon/merchants-road/src` |
| `holo-player-skin`, `lawrence` | the leads' models, the companion | `mods/*/src` (name, model, lines), `crates/holo-kit/src/character.rs`, `companion.rs` |

- `crates/wagon-api` is all they know of each other: a table of functions of the wagon (`state`, `set_load`,
  `seat_passenger`), sent as an address in the event `wagon:ready`, and the events `merchant:news`,
  `character:claims` and `character:companion`.
- The two skinning hooks are PengVIn's staged ones (`crates/holo-kit/src/skin_hook.rs`): they chain, but can
  only be asked for while a mod is loaded. `draw_spy` and `pair_guard` are still plain detours, which only
  one mod can hold.
- Whoever sits on the wagon is posed by the wagon and nobody else. `Lead::animate` in `character.rs` is the place for a
  character's own animations; it isn't called for someone the wagon poses.
- Raise the version of every mod (`mod.toml` and `Cargo.toml`) when a shared crate changes.

## The goal

RDR2's `cart06`, in GTA VI, looking and working as it does in RDR2: its model, harness, handling and animations, not a reskinned golf cart.

## State of the tree

- Branch `master`. The first wagon commit, `139463f`, is **local only**. The commit after it holds everything described here, and is local too.
- Never commit the owner's own uncommitted edits to `holo-sdk/crates/viper/src/hair_sim.rs` and `tools/full_detail.py`. Stage files by name.
- RDR2 assets are for private use. They live in `private/` (git-ignored) and in the live models folder. Nothing gets pushed or published without asking.
- Windows drives are mounted read-only. Only read from them.

## What is implemented

| Part | How it works | Where |
|---|---|---|
| Wagon | RDR2's full-size model with textures. Shafts and front wheels steer, four wheels roll | `native_vehicle.rs`, `tools/rdr2_vehicle_glb.py` |
| Ride | The wagon has its own motion model with RDR2's handling numbers. A hidden `caddy` is carried along for its seat and collision | `horse_cart.rs`, `cart_hitch.rs` |
| Horse | Always the same bay horse, held between the shafts. It refuses water, walls and steep steps | `horse_cart.rs` |
| Horse's gaits | RDR2's draft-horse walk, trot, canter and gallop, with turning, pulling hard and backing up | `gaits.rs`, `driver.rs`, `tools/rdr2_horse_anim.py` |
| Harness and reins | RDR2's draft harness, skinned to the horse's bones. The reins run to the driver's hands | `horse_cart.rs` |
| Driver | RDR2's sitting, leaning, rein and reversing clips | `driver.rs`, `tools/rdr2_driver_anim.py` |
| Getting on and off | RDR2's clips, from either side and several angles | `driver.rs`, `tools/rdr2_mount_anim.py` |
| Crash guards | One for a race in the game's collision report, one for the game freeing our mesh | `pair_guard.rs`, `drawable_guard.rs` |

Controls: **RightAlt** brings the wagon out or removes it, **E** gets on and off, W/A/S/D drive, **T** opens the trade menu (arrows, Enter, Backspace).

## Fixed in the last session

1. **The violent shaking.** The hidden vehicle was given its whole position error as velocity every frame. In some sessions that velocity takes effect one frame late. The correction then overshoots and never settles: each error equals the last one minus the one before it. Measured fits were a = 1.00, b = -1.00 (run 108) and 0.97, -0.99 (run 109). The wagon now moves with the intended motion and makes up a quarter of the error per frame.
   With lateness forced (run 111), the old way threw it 0.75 m on average at a trot and 2.1 m at worst. The new way stayed within 5 mm at a trot and about 5 cm at a gallop.
   The size box and the horse's gaits were suspected first. Neither was the cause: runs 107 and 108 shook with each of them turned off in turn.
2. **Folded necks and collarbones.** The openRAGE reader assumed the missing quaternion component is always `w` in RDR2 clips. Two bits in the channel item say which one it is. This changed 357 of 6,020 horse joint tracks and some of the mounting clips; both `.anim` files were repacked. In the driver clips only an unused hand helper changed, so `Cart06Driver.anim` is as it was.
3. **RDR2's gaits never reached the horse's body.** An earlier note said they worked. That was wrong: only the harness followed them. A horse's body is skinned by a second function, `0x534DBA0`, just before the one that was hooked, `0x4E333F0`. Both are hooked now, the new one for the horse only.
4. **The horse's face stayed behind.** Ears and muzzle are a separate skeleton with no parent bone in the main one. `Target::carry_faces` moves it with the nearest animated bone.

**Last checks of the installed build.** Run 118, a scripted drive up the runway: walk to 13.7 m/s, stop and back up. The wagon stayed within 1.2 cm, a frame took 18.4 ms (median, about 54 fps), and in the pictures horse, face and harness move together. Run 119, real key presses: on, drive, off, on, off all worked, with no wedging and no crash.

## After commit 3e9c5af (not committed)

**Harness.** Three causes, three fixes:
- Straps followed only trunk bones, so moving thighs swallowed them. The converter now gives each strap the bones of the skin under it (32 bones).
- The horse's face is a separate skeleton without a parent. `carry_faces` in `driver.rs` now moves it rigidly with the head, so the bridle stays at the mouth. A standing horse is left to the game's own animation.
- The harness is written over a buffer the last frame may still be drawn from, so it could show a step early and sink into the back. It now gets the last frame's pose. The old timing sank in runs 123 and 125 but not in the side-by-side run 126, so the cause is likely, not proven; run 127 (40 pictures, new timing) shows no sinking. `cart_test_lag = true` alternates old and new every four seconds.

**A model for each lead.** `rules = "jason->glb:KraftJason.glb, lucia->glb:HoloFlow.glb"` is in the live settings (backup in `private/kraft/backup/`).
- The rule follows whoever is being played. When both leads have a model, `play_as` only picks who to begin as.
- Jason wears none of the parts Lucia's install needs. His legs are part 8 and his body part 7, the reverse of hers (`plain_pair` in `native_mesh.rs`). That path also gets a white surface map (`c1c01cc4`); with the grey one his clothes looked like wet leather.
- The model is fitted to Jason's recorded skeleton: `private/kraft/kraft_jason.py --skeleton private/kraft/jason.log`. It stays in `private/`, out of git.
- Run 127 changed Lucia to Jason through the settings file. The game's own character selector has not been tried. Known flaw: arms straight up pinch at the armpits.

## Merchant's Road (not committed)

The owner asked for "as fully fledged a spice and wolf mod as you can". Names, prices and lines are original; nothing is quoted from the books or the show.

| Part | How it works | Where |
|---|---|---|
| Trading | Twelve goods, five kinds of post, up to eight posts at least 350 m apart. The player founds the posts, so they lie wherever the player likes to drive. Prices drift every market day (300 s with the wagon out) and move as you buy and sell. Orders pay more but have a last day | `market.rs` (rules, no game calls), `tests/market.rs` |
| Menu, map, save | T opens it. Trading needs the wagon standing within 30 m of a post and of the player. Saved to `mods/viper-model-replacement/merchant.txt` in the data folder; a damaged save is refused, never overwritten. The purse is the mod's own: the game's money is never touched | `merchant.rs` |
| Cargo | Its weight slows the start, top speed and braking (`Draft.load`). It also shows in the bed as sacks and barrels, in eighths of a full load: vertex groups 240 to 247, shrunk to nothing when not aboard (`CartPose.cargo`) | `cart_hitch.rs`, `native_vehicle.rs`, `private/props/make_cargo.py` |
| Companion | The lead you aren't playing walks with you, rides on the bench with RDR2's passenger clips and comments on the trade. `cart_companion = false` turns it off | `companion.rs`, `driver.rs` (RIDER slot) |
| Music | `mods/sounds/ride/*.ogg` while driving, `mods/sounds/coin.ogg` on a trade, through `pw-play`. `cart_music = 0.35` is the volume, 0 is off. The files come from the owner's own game export and stay private | `ride_music.rs` |

Learned while building it:
- **F7 belongs to Kerosene** (first person), F4, F6, F8 and F9 too. PengVIn's own keys are in `build/KEYBINDS.txt`. T is free. The game remembers first person from one start to the next, so a test must press F7 an even number of times.
- **The golf cart's stickers: open, first person only.** In first person the wagon is usually drawn white and see-through with lettering, the golf cart's sticker material (runs 131, 132, 135, 136, 138, 142 to 144; runs 130 and 140 were fine). It is right again as soon as first person ends, and was never seen wrong in third person. Tried without effect: taking off the cart's livery parts, putting the atlas back whenever the game replaced it (it never did), binding the atlas again six times, and setting the mesh's shader before it is shown. No second copy of the shader group was found within two hops of the draw handler (that search takes over 5 s: don't leave it in). The hook says the near body (52311 vertices, shader 10) is the one drawn, in good runs and bad.
- **Getting off is a task.** The companion stayed on the bench (run 133) because the next order replaced it. `companion.rs` now waits until they are out of the vehicle before it gives another. Leaving the seat can also make the game build the outfit anew, with new parts: then `rebind_outfit` finds nothing to hold on to and Jason's bare arms and legs show (run 142). After a second of that the model is installed from the start.
- The golf cart's tyres load later than its body, so they are looked for ten times a second, not once.
- **Two leads at once.** Installs share globals, so the companion's waits until the player's model is textured.
- A half-transparent ped may show the game's own body, so the companion is switched off and on, never faded.
- The horse logs why it stops ("ahead of (x, y): ..."). Ground missing more than 8 m ahead counts as not loaded yet.

Rebuild the wagon with cargo: `python3 -I private/props/make_cargo.py`, then the `tools/rdr2_vehicle_glb.py` command with `--cargo private/props/cargo.glb`. The props are decoded from the owner's export by `private/props/unity_mesh.py`.

Test with real keys: `SAVE=private/merchant-test2.txt bash private/trade.sh N t:0.12 wait:1 down:0.08 ...`. It swaps in a save of its own and puts the owner's back.

`bash private/final.sh N` gets on, drives and gets off twice, with cargo and the companion (run 145: all as it should be). `bash private/three.sh N1 N2 N3` looks at the wagon in first person. `python3 -I private/sheet.py SHOTS OUT.jpg STEP` makes one sheet of a run's pictures.

## What we learned about the game

- **Skinning.** `0x4E333F0` takes a job whose first field is the skeleton. `0x534DBA0` takes the skeleton itself. A pose written there is seen and nothing else; the game's own transforms go back at the next tick (`give_back`). Writing the player's pose from `0x534DBA0` as well showed the golf-cart pose again (run 116), probably because it runs before her animation is finished. So that hook handles the horse only.
- **Order in a frame:** animation, then skinning, then our tick. Of our mods horse-cart ticks last (`last` in its `pengvin_mod!`): it gives the driver and passenger the game's pose back, and the characters must have read the drawn one before that.
- **Skeletons.** GTA VI's horse (`crm_horse_generic_m_00`) has RDR2's horse skeleton (`meta_base_horse_01`) bone for bone, so RDR2 rotations go on unchanged. People match closely enough for the same.
- **Moving a vehicle.** `SET_ENTITY_ROTATION` wipes velocity, so queue the velocity after it. A resting vehicle's physics sleeps and ignores velocity: call `activate_physics`. Never correct a full error every frame.
- **Natives** only run in `HoloMod::tick`; `horse_cart.rs` queues them. The mod's `dt` is a fixed 1/60, so use `viper_rt::sys::now_us()` for real time.
- **Near bodies stream in and out.** The log's "the game unloaded body" is the game unloading and reloading the detailed vehicle body. Our mesh is written again each time.
- **Crash addresses.** `0x140115465` is the collision race that `pair_guard.rs` guards against. `0x140003BF4` was the game freeing our mesh.
- **RDR2 clips.** The horse's clips are in `anim_0.rpf/anim/megadictionaries/clip_mega_creatures_mammal.rpf/hash/`: `D7C4E80B` (normal), `260D7978` (draft, normal), `74B8F48B` (draft, straining). A clip has several layers, each moving bones of its own.

## Build, install, test

```bash
cd ~/Holo-PengVIn && ./install.sh              # all four, or name them: ./install.sh horse-cart lawrence
```

Install only with the game closed. Tests: `cargo +1.100.1 test` in the repo's root.

In-game runs take over the monitor, so say so first. **Test on the runway** of Southpoint Airfield (`-2783 -4540 2 270`), never the old Key Lento road with its trees.

| Command | What it does |
|---|---|
| `LIMIT=130 bash private/cart-drive.sh N` | Scripted drive up the runway, with pictures, into `private/cart-testN/` |
| `bash private/mount.sh N` | Real key presses: on, drive, off, on, off |
| `MORE='cart_test_late = true' bash private/cart-drive.sh N` | Forces late corrections, old way and new way in turn. Only the old way may shake |
| `bash private/trace-horse.sh N` | Lists the game code that reads a horse bone. It waits for a `look: unwritten` log line that has since been removed: change what it waits for |

**The next run number is 146.** Look at the pictures as well as the log: the log was clean while the horse was showing the wrong animation.

The clip dumper, the patched openRAGE reader (`clip.rs.patched`, `openrage-rdr2.patch`), skeletons, dumped clips and analysis scripts are in `private/rdr2/tools/`. `~/tools/openrage` itself is **not** patched. Source backups from each step are in `private/rdr2/backup-reins/`.

Live settings are in `~/.local/share/PengVIn/mods/.pengvin/data/<mod>/mods/`: `horse_cart.toml` for the wagon, `viper_model_replacement.toml` for Holo, `lawrence.toml`, `merchants_road.toml`; the models and `.anim` files are in `models/` beside each. The folders of the three new mods appear at their first start.

## Still open

- **Harness, small flaws left:** the strap over the rump rides a little high, with a visible gap at the top (run 127, d62 and d70), and the blinkers stand slightly off the head when it is low.
- The wagon has not had a long drive by hand since the shaking fix.
- The horse used to stop on the open runway (runs 112, 116, 118, and 142 for "no ground 3.0 m ahead"): one odd ground reading was enough. It now takes four frames in a row. It did not stop in run 145 (two short drives), but a long haul has not been driven since. The log says why it stops ("ahead of").
- After a cut to a distant camera the game shows its own bodies, or a blotchy Holo, for five to ten seconds while the detailed ones load again (run 131).
- In first person Holo's hair, lashes and teeth cover the view.
- The hoof sounds are still the game's own, so they can be out of step with RDR2's gaits.
- Never tested: a controller, long drives on hills, other vehicles hitting the wagon.
- Not ported: RDR2's wagon camera, and the springs of the seat and body.

## What's next, in order

1. Close the gap under the rump strap, if the owner minds it (`lift_harness` in `tools/rdr2_vehicle_glb.py`).
2. The owner drives it and says what else looks or feels wrong.
3. RDR2's wagon camera.
5. Hoof sounds in step, then seat and body springs.
