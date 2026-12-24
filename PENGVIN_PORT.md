# Holo Player Skin on PengVIn: port status

This repository ports **Holo Player Skin v1.0.0-beta.1** (GitHub `unclesam69/Holo-Player-Skin`,
commit 952abf9) from the patched Vodka emulator to **PengVIn**, the native Linux runtime for the
Xbox build of GTA VI 1.0.2.1. Commit `a7f7842` holds the release source unchanged; everything
after it is the port.

State as of 2026-12-20.

For how the game and PengVIn work, where everything is, and how to test, see the technical
handoff: [HANDOFF.md](HANDOFF.md).

---

## 1. What changed compared to the GitHub release

### Runtime and loading

| Area | Release (Vodka) | Now (PengVIn) | Commit |
|---|---|---|---|
| Mod format | VIper DLL for Vodka | Native PengVIn mod (`pengvin-mod` ABI v1, `declare_mod!`) | `4d2da4b` |
| When VIper runs | Every tick | From the game's cheat-input handler through PengVIn hooks, plus an early hook at movie creation. Fixes the endless loading screen. | `169b801` |
| Vertex buffer descriptors | Vodka's `vVIE`-tagged records | Also accepts PengVIn's bare hardware descriptors. Without this, Holo fell back to the overlay drawn over the frame. | `fffcbca` |
| Overlay fallback | Drawn over the frame when the in-game swap fails | Off (`overlay_fallback = false`): Holo is built into the character or doesn't load | `7643ac2` |
| Build/install | Windows | `install.sh` builds for `x86_64-unknown-linux-gnu` and installs into `~/.local/share/PengVIn/mods` | `80e1d1b` |

### Mesh size limits

- **Bigger meshes.** `native_room_scale` (1 to 8) gives Holo private GPU buffers larger than
  Lucia's, so the model no longer has to be cut down to fit her outfit parts (`7643ac2`, `cee231b`).
  The installed setting is `native_room_scale = 8`, the default model has 65,793 triangles,
  and each part is still capped at 65,535 vertices and 65,535 triangles.

### The model (`tools/full_detail.py`)

The release `Holo.glb` was simplified for Vodka's limits. The build tool now rebuilds it from the
original MMD model (Ske7ch's *Holo PantsVer (Original Size).pmx*):

- **Restored from the MMD model:** ears, eyes and eye highlights (`a445a9b`).
- **Smoothed body:** one round of Loop subdivision on the dress, legs, hands, tail and necklace
  (`--smooth-body`), which removes the visible low-poly facets under light (`338f082`).
- **Hair:** continuous MMD strands, tapered toward the release silhouette.
  - `--smooth-hair --fit-hair` subdivides the hair, softens strand grooves and highlights
    across a 45 mm neighbourhood, and guides the side locks around the shoulders. Upper-back influence peaks
    at 85% near the shoulders and drops to 55% at the tips. Sway remains enabled.
- **Head size:** `--head-scale 0.87 --mouth-shift -0.017,-0.0096`.
  - This puts the head at the MMD model's own head-to-body proportion. The release head was about
    1.15× too big for the stretched body.
  - The scaling centre is chosen so her mouth lands on Lucia's, to within 1 mm, which makes
    drinking line up.
  - The hair keeps its length.
- **Face shapes:** the MMD blink, vowels, smile and winks are exported to `<model>.morph`, along
  with the list of necklace vertices.

Current installed model: `HoloFlow` (`.glb`, `.tex`, `.hair`, `.morph`), included in
`mods/holo-player-skin/defaults/models/`. Rebuild command:

```bash
python3 tools/full_detail.py CONVERTER_DIR "Holo PantsVer (Original Size).pmx" Holo.glb HoloFlow.glb --smooth-hair --fit-hair --smooth-body --head-scale 0.87 --mouth-shift -0.017,-0.0096
```

### Animation added on top of the game's skinning

| Feature | What it does | Setting | State |
|---|---|---|---|
| Face animation | Blink follows Lucia's eyelid bones continuously, with random blinks only when the game isn't blinking her. The mouth opens with the game's jaw (talking, drinking). | `face_animation` (on); `face_hold` for tests | **On** (`1ce841b`) |
| Joint correction | Each frame, pre-moves vertices shared by two bones so elbows, shoulders, wrists and knees don't pinch (the game's skinning collapses bent joints). Skips the necklace and face. | `joint_fix` (on) | **On** (`6225481`) |
| Helper-bone weights | Holo borrows Lucia's helper-bone weights (the game's own shoulder and arm correctives) from her nearest vertices | `native_helper_weights` | **Off**: stretched and darkened the raised arm (`05f963f`) |
| Hair sway | Damped springs move the lower hair during head and body turns, after joint correction | `hair_sway` | **On** by default |
| Hair physics | Verlet strands on the MMD hair chains, with body collision | `hair_physics` | **Off**: looked bad in play (`a8625bd`, `1c03217`) |

### Diagnostics added (off by default)

- `native_white_tex`: binds a white texture to chosen leftover material slots of Lucia's, for
  shading tests (`b5b14de`).
- Bone survey with `debug = true`: logs every bone of Lucia's 812-bone skeleton, with its parent,
  bind position and how much it moves (`0f2bf33`). This showed there are no hair or cloth bones.
- `tools/compare_to_pmx.py`, `tools/preview_glb.py`, `tests/size-runs.sh` (scripted runs, with
  `SCENE`, `ROOM_SCALE` and `EXTRA_TOML`), plus the `tests/holo-size.txt` and
  `tests/holo-shade.txt` scenes.

---

## 2. Needs fixing (known problems)

1. **Dark smudges in shade.** Dark blotches show on her chest and along her arms and hands in
   ambient light, but not in direct sun. They were already visible in the Vodka build.
   - Ruled out: the hair (no-hair model has them too) and the low-poly surface (smoothing didn't
     remove them).
   - Dusk test: whitening specular slot `c1c01cc4` reduced the bright forearm streak but
     left the dark patches. The two-part path already replaces the original specular map
     with solid grey and the bump map (`d7c38241`) with a flat normal. See HANDOFF.md.
2. **Arms in strong poses.** The raised arm and wrist looked good in the user's drinking
   test after aligning the arm pivots and correcting the palette used by joint correction.
   Check the earlier hand-on-hip pinch and crossed arms in play. Keep helper weights off.
3. **Outfit-dependent loading.** The in-game swap needs Lucia's usual outfit (parts 1/5/7/8/12/13).
   The mod checks for that layout before mesh simplification and reapplies the default outfit
   once on the first missing-pair retry. This recovered the HoloFlow test at 30 seconds.
   Alternate outfits still need those parts to become available.
4. **Hair in motion.** Check that the new spring motion settles after a turn and doesn't sink into
   her shoulders or back during head turns.
5. **Blink rate.** It follows Lucia's eyelids, which also move when her eyes look around, so
   Holo may half-blink more often than natural. Needs a check in play.
6. **Chest pushed out in side view.** Reported early on, not investigated.

---

## 3. Needs changing or deciding

- **Head size.** 0.87 is the MMD proportion. Adjust `--head-scale` to taste; the mouth stays
  aligned automatically.
- **Mouth shapes.** Only "a" and "o" are used, driven by how far the jaw opens. Lucia's lip bones
  could pick the vowel (wide for "i"/"e", round for "u"/"o").
- **Which outfit parts can host Holo.** Accepting more of Lucia's outfits would fix item 3 above.
- **Clean up the settings files.** `mods/holo-player-skin/defaults/viper_model_replacement.toml` carries many
  experimental `native_*` keys from the Vodka days; most could be dropped or documented.
- **Debug logging.** The mouth comparison and face logs run every session; fold them under
  `debug` once tuning is done.

---

## 4. Goals

1. **Holo is part of the game, not an overlay.** She's built into Lucia's own mesh, lit and
   shadowed by the game, and follows every animation, including cutscenes. *(Done.)*
2. **Full detail.** The original MMD look (hair, ears, eyes, smooth body), with no
   cut-down model. *(Done.)*
3. **Moves naturally.** No pinched joints, no stretched arms, and hair that follows her head.
   *(In progress.)*
4. **Expressive face.** Blinks, talking and drinking, and later expressions such as smiling.
   *(Blink and jaw done.)*
5. **Correct shading.** No dark smudges in shade. *(Open.)*
6. **Loads every time.** Works whatever outfit Lucia spawns in. *(Open.)*
7. **Ships cleanly.** Only the four tested HoloFlow model files are bundled with the port.
   The source PMX, game files, local test captures and backups stay out of Git.
