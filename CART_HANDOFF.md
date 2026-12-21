# GTA VI horse and wagon handoff

Updated 2026-12-21 · PengVIn on Linux · Xbox build 1.0.2.1 · Holo Player Skin

## Start here

William wants a horse that leads into a turn, shafts and front wheels that turn with it, and a wagon that tracks behind like a hitched trailer. Lucia should sit naturally on the front bench. **The open issue is her left leg.** It looked attached to the turning assembly. The latest build gives it a separate lower step. The user has not yet confirmed the result in manual driving.

The working tree is `/home/william2/Holo-PengVIn`, branch `master`, HEAD `7998e4e` at handoff. **The cart changes are uncommitted, including new untracked source files.** A fresh checkout will miss them. Preserve the working tree, including unrelated hair and model edits. Nothing from this cart pass was pushed. Keep the private RDR2 assets and test captures local. See `HANDOFF.md` and `PENGVIN_PORT.md` for the broader character port. Hair work is paused.

**Installed now.** The normal release-profile library and matching CartAtlasV3 asset are installed. The temporary forced seating, velocity, heading and ankle logging from the road tests are absent. The live settings retain `debug = true` and `native_room_scale = 8`. Test autospawn and road teleport are off. Use **RightAlt** to spawn or remove the rig. For a manual test, start on a clear road with turning room. The toggle leaves Lucia where she is. Enter the caddy using the usual vehicle controls.

### First evidence to review

| Local file under the repo | What it shows |
|---|---|
| `private/cart-test38/shots/cart4.png` and `cart6.png` | Driver from the left, lower shoe, bench, footboard and shaft clearance |
| `private/cart-test38/shots/cart10.png` and `cart14.png` | Articulation and driver posture through the turn |
| `private/cart-test38/mod.log` and `run.txt` | Last scripted run, three body swaps, texture bindings, stock wheel hiding, seat and ankle samples |
| `private/cart-test28/shots/cart12.png` | Earlier failure where the hips reached the target but the torso folded into the seat |
| `private/cart-test34/shots/cart10.png` | Right foot on the upper step while the left leg still crossed the boards |

The last road run exited successfully. The screenshots came from a temporary scripted drive with the same seat and mesh changes. The normal installed build still needs a manual drive, entry and exit check. A successful process exit or an accurate hip position alone proves very little about the rendered pose.

## What works and what remains

- The wooden wagon has a texture atlas and four rolling wheels. The caddy's original rubber wheels and separate seat and steering meshes are hidden in the tested views. The yellow object seen at the old spawn was the deck umbrella. Leave the scenery alone.
- The horse, shafts and front wheels steer together. The wagon bed, bench and rear axle trail behind. The horse uses the game's locomotion animations. The underlying caddy still supplies propulsion, steering and collision. The hitch is a visual and kinematic approximation. There is no separate simulated trailer body or force transmitted by the horse.
- Lucia sits upright on the lowered front bench in the latest captures. The left shoe is visible on the recessed side. Her left knee still comes close to the seat edge, and shoe contact can vary. Her hands use the caddy animation, with no reins. Check sharp turns, braking, reversing, slopes and uneven ground before calling the fit finished.
- The visible wagon extends beyond the caddy collision volume. Shared drawable and bind-pose changes can affect other loaded caddies while this one is active. Verify restoration after removal, streaming and respawn.

## How the rig works

| Responsibility | Source |
|---|---|
| Spawn, removal, settings, mesh lifecycle, gait, seat placement and queued calls | `model/src/horse_cart.rs` |
| Trailer solver and three motion tests | `model/src/cart_hitch.rs` and `model/tests/cart_hitch.rs` |
| Per-frame dispatch, live settings, action and unload | `model/src/lib.rs` |
| PengVIn native service and fragment draw observation | `model/src/pengvin.rs` and `model/src/draw_spy.rs` |
| Vehicle mesh buffers, wheel discovery, `WheelStream`, `CartPose` and `CartSeat` | `holo-sdk/crates/viper/src/native_vehicle.rs` |
| Shared private-mesh implementation and texture decoding | `holo-sdk/crates/viper/src/native_mesh.rs` and `model/src/tex_decode.rs` |
| Asset conversion and `fit_footwell` | `tools/rdr2_vehicle_glb.py` |
| RightAlt handling | `holo-sdk/crates/viper-rt/src/keys.rs` |
| Spawn smoke test | `tests/cart-run.sh` and `tests/cart.txt` |

### Motion and coordinates

Vehicle offsets are metres in **right, forward, up** order. The exported model uses RDR2 axes. The converter emits glTF `(-x, z, y)`. The packed vehicle position stream uses **up, forward, right**. Mixing these conventions can look like a physics problem.

The host is `caddy` and the horse is `crm_horse_generic_m_00`. The cart spawns about five metres in front of the player, side-on. The horse is placed at the rotated hitch point every frame in the default `set` mode. A go-to task ahead drives its gait. Reissuing it continuously resets the gait. In reverse the horse stands while being repositioned, so expect sliding.

`Trailer::follow` projects the previous rear axle toward the new front pivot and maintains a 1.683 m wheelbase. Steering input leads the horse, with yaw rate as a fallback. Body angle relative to the caddy is limited to ±0.49 radians. Horse-to-body articulation is limited to ±0.62 radians, about 35.5°. Each wheel accumulates its own path length so inner and outer wheels roll different distances. Teleports over five metres reset tracking. For V3 the pivot comes from the asset plus the mesh offset. `cart_shaft_pivot` is a fallback for older meshes.

The atlas stores group IDs in the alpha byte of `COLOR_0`. Preserve those bytes when editing the GLB.

| ID | Motion |
|---|---|
| 250 | Turntable, drawbar, shafts and fittings follow the horse |
| 251 / 252 | Front left and right wheels follow the horse and spin |
| 253 / 254 | Rear left and right wheels follow the bed and spin |
| 255 | Body, bench and both footboard levels follow the bed |

The converter identifies the moving assembly from the dominant original skin joint, including `draft_yoke`, `draft_yoke_1`, `neckyoke_lf` and `neckyoke_rf`. The renderer rotates normals with positions and uses a wider packed position range to avoid clipping the turning shafts.

## What we learned about Lucia's pose

The following observations are specific to this caddy and game build. Other vehicles may use different skeletons and animation constraints.

1. **A mesh swap leaves the original driver animation active.** Hiding the visible seat and wheel left Lucia in the bed. Moving `seat_dside_f` alone placed her hips correctly while her head and shoulders folded sideways. Test 28 still had that problem after moving the steering target. Inspect close-ups.
2. **Seat placement and limb targets interact.** The stock driver anchor is approximately `(-0.256, -0.267, 0.543)`. The early full-height target was `(-0.307, 0.842, 1.383)`. Moving just the pedals changed the legs. A direct whole-body object-transform write did not persist in the rendered frame. Reducing the forward shift helped, but the full height still caused hunching in test 32.
3. **Move the wagon into reach.** The low-seat conversion scales height by 0.71 about the ground plane and scales wheel diameters on both axes. We moved the wagon and horse back together. V3's straight driver target is approximately `(-0.307, -0.093, 0.866)`. It rotates around the pivot with the bed. The seat adjustment runs only for the V3 mesh after a successful swap.
4. **The two feet behave differently.** Test 35 measured a seated left ankle roughly 0.76 m below the driver origin and a right ankle about 0.39 m below it. These are skeleton object-space measurements. Moving both pedals brought the right shoe up. The tested leg IK modes and explicit targets did not reliably bring the left ankle up. We have no evidence that the left leg is literally parented to the yoke. Its exact animation constraint is unresolved.
5. **The current solution is geometric.** `fit_footwell` shortens upper planks, adds a recessed left step and vertical riser, and lowers the turning frame underneath. The upper and lower boards are in group 255. A sweep of yoke vertices in the step footprint over ±0.62 radians gave about 6.6 cm minimum vertical clearance. This sampled check does not cover every triangle, shoe pose or road condition.

`CartSeat::apply` checks 141 skeleton bones, 142 active slots and the seat ID at slot 16. It updates bind and instance transforms, the hidden steering assembly at slots 21 and 25, and pedal parent/child pairs 4/5 and 12/13. Saved values are restored only if the current values still match the mod's last writes. Keep the validation and restore paths. Never apply these indices indiscriminately to other vehicles.

### Next pass, in priority order

1. Drive manually with the camera low on Lucia's left side. Compare stopped, accelerating, full left, full right and reversing. Look for the knee crossing the cushion, a floating heel, and any shaft passing through the shoe. Check whether the apparent leg movement follows the bed or the steering frame.
2. If the shoe still slides, compare ankle and toe positions in **bench space** across frames. Convert skeleton object positions through the ped's world transform and then into the rotated bed frame. Comparing raw skeleton coordinates directly to packed vertices gives misleading results. Tune the recess and seat edge before increasing seat height.
3. Test entering, exiting, toggling off, respawning and driving past another caddy. Check far and near views. If wheel meshes return, inspect the streamed parts and logs before changing the GLB.
4. For more convincing pulling, measure horse hoof slip and the rear axle path during real steering. The scripted heading changes bypass normal driver input. Revisit collision and the underlying drive model separately if visual lag is insufficient.
5. Keep the temporary automation out of the installed library. A repeatable opt-in driving test and a full triangle clearance test would make future adjustments easier.

## GTA VI rendering and PengVIn findings

These details were observed on build 1.0.2.1. Revalidate layouts, part IDs and drawables after an update.

- **Two execution contexts.** The VIper gameplay callback runs from the input hook. PengVIn's native service responds inside `HoloMod::tick` on the script thread. `horse_cart.rs` queues calls and `model/src/pengvin.rs` drains them. The setup requests collision exclusions, event blocking, invincibility, task retention and ragdoll suppression for the horse. Check the log for refused calls. A successful request alone does not establish how long a flag lasts.
- **The base drawable is too small.** The original caddy body had about 2,358 vertices and room for roughly 1,800 triangles in one geometry. V3 has 19,385 vertices and 12,853 triangles. Private buffers and redirecting the original drawable's LOD slots worked. Replacing the fragment's drawable pointer alone had no visible effect. A broad pointer scan stalled the game in an earlier run.
- **Preserve every model and geometry slot.** A shortened copy crashed because the renderer used its own geometry mask. Keep `keep_slots = true` and suppress unused meshlets. Preserve the original pointers and restore them on unload.
- **Near views stream separate bodies.** The two high-detail fragments observed had 52,311 and 34,461 vertices and the same 141-bone skeleton. Their useful geometry was model 0, geometry 2. The draw observer found bodies missed by the original scans. Test 38 logged three successful body writes and diffuse bindings. The observer records up to 64 fragment types per frame. Handler narrowing remains disabled in `horse_cart.rs`. Review that diagnostic path before any distribution.
- **Wheels stream independently.** The one-bone accessory fragments hid the stock steering wheel and seat. Stock tires remained until `caddy_wheel_drawables` followed the vehicle draw handler's part list and checked ownership, part IDs, skeleton counts and per-LOD vertex counts. The mod retries periodically for late streams. Avoid hiding every small drawable in the area.
- **Texture choice matters.** The early blurred palette produced stripes. The atlas path wraps repeated UVs, includes gutters, decodes the embedded PNG and waits for the runtime texture before binding. The close caddy body uses shader 10 when available. Keep the fallback paths for older assets.

## Reproduce or roll back

The repo and local installation are separate. Use the normal library together with its matching asset and offsets. The unconverted input is lowercase `cart06.glb`. The generated output is uppercase `Cart06.glb`. Use a case-sensitive filesystem and never overwrite the source.

```bash
set -e
cd /home/william2/Holo-PengVIn
mods="$HOME/.local/share/PengVIn/mods"
data="$mods/.pengvin/data/holo-player-skin"
settings="$data/mods/viper_model_replacement.toml"
asset="$data/mods/models/Cart06.glb"
library="$mods/holo-player-skin/libholo_player_skin.so"
backup=$(mktemp -d "$PWD/private/cart-backup.XXXXXX")
cp "$library" "$asset" "$settings" "$backup/"
printf 'Backup saved in %s\n' "$backup"

python3 tools/rdr2_vehicle_glb.py private/rdr2/cart06.glb private/rdr2/Cart06.glb --atlas --low-seat
(
  cd model
  cargo +1.100.1 test --test cart_hitch
  cargo +1.100.1 build --release --target x86_64-unknown-linux-gnu
)
```

With PengVIn closed, in the same shell, install the verified pair.

```bash
built=model/target/x86_64-unknown-linux-gnu/release/libholo_player_skin.so
install -m 0755 "$built" "$library"
install -m 0644 private/rdr2/Cart06.glb "$asset"
cmp "$built" "$library"
cmp private/rdr2/Cart06.glb "$asset"
```

Check these existing values under `[mod]` in `$settings`. Preserve other keys. The key binding is `horse_cart = "RightAlt"` under `[keys]` in `$data/viper.toml`.

```toml
cart_model = "caddy"
cart_mesh_offset = "0,-1.61,0.68"
cart_horse_offset = "0,1.89,0.45"
native_room_scale = 8
```

Defaults include `cart_glb = "Cart06.glb"`, `cart_horse_model = "crm_horse_generic_m_00"`, `cart_horse_follow = "set"` and `cart_horse_lead = 0.5`. The old mesh and horse offsets of −0.6 and 2.9 metres forward belong to earlier geometry. Do not mix them with V3.

**Rollback.** With the game closed, restore all three backup files to `$library`, `$asset` and `$settings` respectively. If a new shell is in use, recover the backup directory printed above. `private/libholo_player_skin.so.browser-install` is the older Mod Browser library, not a matching V3 backup.

### Tests and limits

The isolated integration target passed straight motion, stop and reverse, inside tracking and straightening, and heading wrap in three tests. The broader `cargo test --lib` target previously failed on missing VIper dispatch/link symbols in test builds. It has not been validated. The integration target does not exercise game rendering or limb animation.

For a **spawn smoke test**, close the game first. This starts a fullscreen session for about two minutes and temporarily edits the live settings. Run from the repo root.

```bash
out=$(mktemp -d "$PWD/private/cart-smoke.XXXXXX")
AUTOSPAWN=45 bash tests/cart-run.sh "$out"
grep -E 'horse_cart|native_vehicle: (drawable|private)' "$out/mod.log"
```

The runner restores the settings on normal exit and saves `toml.orig`. Check the printed game exit code, `run.txt`, `mod.log` and `shots/` even when the wrapper succeeds. After a hard interruption compare the live settings to `toml.orig`. The scene requests a road near `(-2302.4, -5552.7)`. A save load can put Lucia back on the deck, so test-only `cart_test_road` verifies the position and retries before spawning. The stock scene does **not** seat Lucia or reproduce test 38's S-turn. Its captures alone cannot verify her legs.

### Installed snapshot at handoff

SHA-256 values identify this local build. Rebuilds can differ.

| File | SHA-256 |
|---|---|
| `libholo_player_skin.so` | `24314bc497a12b7a9a1ab443b7e2933db428908b84c82e300eb2e47f9c2a4f59` |
| `Cart06.glb` | `16dbb813094d6d06881f823aa44f0b77b1beb28e5bada2224e123bddcaec4164` |

