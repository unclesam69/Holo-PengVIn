# RDR2 horse and wagon in GTA VI: handoff

Updated 2026-12-21. PengVIn on Linux, GTA VI Xbox build 1.0.2.1, mod `holo-player-skin`.
`HANDOFF.md` covers the character side of the mod. The previous version of this file, about the old low-seat wagon, is in `private/docs/CART_HANDOFF.before-rdr2.md`.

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

Controls: **RightAlt** brings the wagon out or removes it, **E** gets on and off, W/A/S/D drive.

## Fixed in the last session

1. **The violent shaking.** The hidden vehicle was given its whole position error as velocity every frame. In some sessions that velocity takes effect one frame late. The correction then overshoots and never settles: each error equals the last one minus the one before it. Measured fits were a = 1.00, b = -1.00 (run 108) and 0.97, -0.99 (run 109). The wagon now moves with the intended motion and makes up a quarter of the error per frame.
   With lateness forced (run 111), the old way threw it 0.75 m on average at a trot and 2.1 m at worst. The new way stayed within 5 mm at a trot and about 5 cm at a gallop.
   The size box and the horse's gaits were suspected first. Neither was the cause: runs 107 and 108 shook with each of them turned off in turn.
2. **Folded necks and collarbones.** The openRAGE reader assumed the missing quaternion component is always `w` in RDR2 clips. Two bits in the channel item say which one it is. This changed 357 of 6,020 horse joint tracks and some of the mounting clips; both `.anim` files were repacked. In the driver clips only an unused hand helper changed, so `Cart06Driver.anim` is as it was.
3. **RDR2's gaits never reached the horse's body.** An earlier note said they worked. That was wrong: only the harness followed them. A horse's body is skinned by a second function, `0x534DBA0`, just before the one that was hooked, `0x4E333F0`. Both are hooked now, the new one for the horse only.
4. **The horse's face stayed behind.** Ears and muzzle are a separate skeleton with no parent bone in the main one. `Target::carry_faces` moves it with the nearest animated bone.

**Last checks of the installed build.** Run 118, a scripted drive up the runway: walk to 13.7 m/s, stop and back up. The wagon stayed within 1.2 cm, a frame took 18.4 ms (median, about 54 fps), and in the pictures horse, face and harness move together. Run 119, real key presses: on, drive, off, on, off all worked, with no wedging and no crash.

## What we learned about the game

- **Skinning.** `0x4E333F0` takes a job whose first field is the skeleton. `0x534DBA0` takes the skeleton itself. A pose written there is seen and nothing else; the game's own transforms go back at the next tick (`give_back`). Writing the player's pose from `0x534DBA0` as well showed the golf-cart pose again (run 116), probably because it runs before her animation is finished. So that hook handles the horse only.
- **Order in a frame:** animation, then skinning, then our tick.
- **Skeletons.** GTA VI's horse (`crm_horse_generic_m_00`) has RDR2's horse skeleton (`meta_base_horse_01`) bone for bone, so RDR2 rotations go on unchanged. People match closely enough for the same.
- **Moving a vehicle.** `SET_ENTITY_ROTATION` wipes velocity, so queue the velocity after it. A resting vehicle's physics sleeps and ignores velocity: call `activate_physics`. Never correct a full error every frame.
- **Natives** only run in `HoloMod::tick`; `horse_cart.rs` queues them. The mod's `dt` is a fixed 1/60, so use `viper_rt::sys::now_us()` for real time.
- **Near bodies stream in and out.** The log's "the game unloaded body" is the game unloading and reloading the detailed vehicle body. Our mesh is written again each time.
- **Crash addresses.** `0x140115465` is the collision race that `pair_guard.rs` guards against. `0x140003BF4` was the game freeing our mesh.
- **RDR2 clips.** The horse's clips are in `anim_0.rpf/anim/megadictionaries/clip_mega_creatures_mammal.rpf/hash/`: `D7C4E80B` (normal), `260D7978` (draft, normal), `74B8F48B` (draft, straining). A clip has several layers, each moving bones of its own.

## Build, install, test

```bash
cd ~/Holo-PengVIn/model && cargo +1.100.1 build --release --target x86_64-unknown-linux-gnu
```

```bash
install -m 0755 ~/Holo-PengVIn/model/target/x86_64-unknown-linux-gnu/release/libholo_player_skin.so ~/.local/share/PengVIn/mods/holo-player-skin/
```

Install only with the game closed. Motion tests: `cargo +1.100.1 test --test cart_hitch` in `model/`.

In-game runs take over the monitor, so say so first. **Test on the runway** of Southpoint Airfield (`-2783 -4540 2 270`), never the old Key Lento road with its trees.

| Command | What it does |
|---|---|
| `LIMIT=130 bash private/cart-drive.sh N` | Scripted drive up the runway, with pictures, into `private/cart-testN/` |
| `bash private/mount.sh N` | Real key presses: on, drive, off, on, off |
| `MORE='cart_test_late = true' bash private/cart-drive.sh N` | Forces late corrections, old way and new way in turn. Only the old way may shake |
| `bash private/trace-horse.sh N` | Lists the game code that reads a horse bone. It waits for a `look: unwritten` log line that has since been removed: change what it waits for |

**The next run number is 120.** Look at the pictures as well as the log: the log was clean while the horse was showing the wrong animation.

The clip dumper, the patched openRAGE reader (`clip.rs.patched`, `openrage-rdr2.patch`), skeletons, dumped clips and analysis scripts are in `private/rdr2/tools/`. `~/tools/openrage` itself is **not** patched. Source backups from each step are in `private/rdr2/backup-reins/`.

Live settings are in `~/.local/share/PengVIn/mods/.pengvin/data/holo-player-skin/mods/viper_model_replacement.toml`; the models and `.anim` files are in `models/` beside it.

## Still open

- **Harness while moving** (the owner's note, 2026-12-21): it looks good except the mouthpiece and head part, and the flank and leg pieces. Not looked into yet. A lead: the harness is skinned to 12 bones only, pelvis, spine, neck and head. Nothing in it follows the jaw, the thighs or the muscle helper bones (`MH_*`).
- The wagon has not had a long drive by hand since the shaking fix.
- The horse sometimes stops on the open runway: for good at about `-2786, -4352` in run 116, briefly in runs 112 and 118. The cause was not looked into; small debris lies on the runway.
- The hoof sounds are still the game's own, so they can be out of step with RDR2's gaits.
- Never tested: a controller, long drives on hills, other vehicles hitting the wagon.
- Not ported: RDR2's wagon camera, and the springs of the seat and body.

## What's next, in order

1. Fix the harness at the horse's mouth, head, flanks and legs while it moves.
2. The owner drives it and says what else looks or feels wrong.
3. Find out why the horse stops on the open runway.
4. RDR2's wagon camera.
5. Hoof sounds in step, then seat and body springs.
