# Handoff: Holo Player Skin on PengVIn

For a model (or person) picking this up cold. Read this first, then [PENGVIN_PORT.md](PENGVIN_PORT.md)
for the change list, open problems and goals. Everything here was learned by testing on this
machine on 2026-12-20; addresses and offsets are for the Xbox build of GTA VI 1.0.2.1.

---

## 0. Ground rules from the user (keep these)

- Port **the Holo mod**, not the separate "vicepeds" work.
- **Never modify Windows-side files.** The Windows drives are mounted read-only; treat them as
  reference only.
- **Private model assets stay out of git** (`.glb`, `.tex`, `.hair`, `.morph`; `private/` is
  gitignored). The code and tools are fine to commit.
- **Back up before overwriting** anything (models, settings).
- **Publish nothing** (no pushes, no releases) unless the user asks. The repo has no remote.
- **In-game runs take over the user's monitor** (PengVIn runs fullscreen). Tell them before
  starting one.
- **Stop only processes you started.**
- The user prefers the **release (Vodka-build) hair** over the MMD hair and over other Holo
  models' hair ("doesn't fit her").
- The user wants Holo **built into the game**, never drawn as an overlay over the frame
  (`overlay_fallback = false`: better that she doesn't load than loads as an overlay).

---

## 1. Where things are

| What | Where |
|---|---|
| This repo (git, branch `master`, no remote) | `~/Holo-PengVIn` |
| Release source on Windows (read-only reference) | GitHub `unclesam69/Holo-Player-Skin` v1.0.0-beta.1, commit 952abf9; imported unchanged as commit `a7f7842` |
| Game | `/run/media/william2/Nvme/gta6/GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe` (from `~/.config/PengVIn/config.toml`) |
| PengVIn binary | `~/.local/share/PengVIn/current/pengvin` |
| Installed mod | `~/.local/share/PengVIn/mods/holo-player-skin` (enabled in `mods/state.toml`; backup `state.toml.bak-holo`) |
| Mod data: settings and models | `~/.local/share/PengVIn/mods/.pengvin/data/holo-player-skin/mods/` (`viper_model_replacement.toml`, `models/`) |
| Mod log | `~/.local/share/PengVIn/mods/.pengvin/logs/holo-player-skin.log` |
| Run logs and screenshots | `~/.local/state/PengVIn/runs/<run>.log` and `<run>.shots/` |
| Save backup taken before the port | `~/.local/share/PengVIn/saves-backup-before-holo-20261220` |
| Original MMD model | `/run/media/william2/ssd (sata 2)/Apps/mate engine/MMD Spice Wolf  VR Holo (Ske7ch)/Holo PantsVer (Original Size).pmx` |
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
SCENE=tests/holo-size.txt ROOM_SCALE=8 EXTRA_TOML='debug = true' tests/size-runs.sh private/OUTDIR HoloSmoothBody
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
- **About 1 run in 3, Holo doesn't load:** Lucia spawns in a different outfit, or the mod runs
  before her outfit is complete (log: `can't be built ... refused` or `simplified`). Just rerun;
  the scripts loop up to 3 tries.

### Rebuilding the model

```bash
python3 tools/full_detail.py CONV_DIR "Holo PantsVer (Original Size).pmx" models/Holo.glb models/HoloSmoothBody.glb --release-hair --smooth-body --head-scale 0.87 --mouth-shift -0.017,-0.0096
```

- It writes `HoloSmoothBody.glb`, plus `.hair` (the hair physics rig) and `.morph` (face shapes and
  the list of rigid necklace vertices) beside it.
- The `.tex` texture is reused unchanged.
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
- **Hooks** (`model/src/pengvin.rs`):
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
  model is 28,548 vertices and 44,902 triangles over the two parts.
- If Lucia spawns in another outfit (seen: parts 2, 3, 4, 5, 9, 10, 12, 13), the motion-pair check
  fails and Holo doesn't load.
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

### Materials and shading

- Holo's material reuses Lucia's shader instances.
- The mod binds Holo's texture to the colour samplers, and a flat normal map and a neutral
  specular map to the detail samplers (`0cd27763`, `7c0055b9` and others).
- Lucia's other texture slots stay bound: `c1c01cc4`, `d7c38241`, `cdb6a6b5`, `c8e8c282`,
  `0149d3c3`, `f7589342`, `7190cd19`, `50786037`.
- **Dark blotches in shade** (chest, arms) remain:
  - **Not the cause:** hair occlusion (the no-hair model has them too) or low poly (smoothing
    didn't remove them).
  - `native_white_tex = "<hash,...>"` binds a white texture to chosen slots for testing.
  - `c8e8c282` is a colour map. Whitening `d7c38241` was inconclusive.
  - **`c1c01cc4` is the next one to test.**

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
- **Hair weights without physics:** the head only above Y = 1.40 (glb), blending to at most 55%
  Spine3 at the tips (Y = 1.02). The release's own weights made the lower half follow her back,
  which looked "glued" when she turned her head.
- **The necklace** (PMX material `neckle-pocket`, 1,375 vertices after smoothing) is listed as
  `rigid` in `.morph`: no helper weights, no joint correction. Borrowed weights crumpled it.

---

## 6. Settings that matter (installed `viper_model_replacement.toml`)

```toml
to = "glb:HoloSmoothBody.glb"
native_room_scale = 8         # private buffers up to 8x Lucia's
overlay_fallback = false      # never draw over the frame
hair_physics = false          # user: physics looked bad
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
  - The user still judged it bad and wants it off unless something native exists. Nothing native
    does.
- **Other Holo models on the drives** (VR rip, `Holo.vrm`, Codex-made models): the hair doesn't
  fit the MMD body, per the user.
- **Borrowing Lucia's helper-bone weights:** shoulders looked fine at idle, but the arm stretched
  and darkened in a drinking pose. It also crumpled the necklace until the necklace was excluded.
- **Scaling the head to exactly the converted PMX size:** too small on the stretched body.

---

## 8. Suggested next steps

1. Ask the user how the arms, drinking, hair turning and blinking feel in play (none of these
   can be scripted).
2. Shading: test `native_white_tex = "c1c01cc4"` in `tests/holo-shade.txt`, and compare the chest
   with and without it.
3. Loading reliability: let Holo install into other outfit-part combinations, or retry when the
   outfit settles.
4. Pick mouth vowels from Lucia's lip bones, and maybe add the smile.
5. Before any release: drop the Vodka-era keys, move the tuning logs under `debug`, and ask the
   user before pushing anywhere.
