# How the mod works

This explains how Holo and Lawrence get into GTA VI: how the game draws a character, what we replace, and what moves them. It covers the two character mods, plus a short section on the horse cart.

- To install or play, see [README.md](README.md) and the [Holo mod's page](mods/holo-player-skin/README.md).
- For test history, failed attempts and open problems, see [HANDOFF.md](HANDOFF.md). Where the two disagree, this file is newer.

Checked against the code on 2026-12-31 (Holo 1.0.0-beta.8, Lawrence 1.0.7, PengVIn 0.3.3 nightly). Addresses are for the **Xbox build 1.0.2.1** and count from the game's base. The mod checks the build when it starts, and refuses to run on another one.

---

## 1. In short

Holo is not drawn over the picture. The game still thinks it is drawing Lucia. We change what it finds when it does:

1. **Mesh:** two parts of Lucia's outfit point to Holo's mesh. The other parts are hidden.
2. **Textures:** Holo's colours, surface and relief are put into Lucia's materials.
3. **Movement:** just before each frame is drawn, we overwrite the bone matrices with our own.

The game does the rest: light, shadows, cutscenes, and all of Lucia's animations. Lawrence works the same way on Jason.

The mod only changes how a character looks. It never decides who is played.

---

## 2. Where things are

| Folder | What it is |
|---|---|
| [mods/holo-player-skin](mods/holo-player-skin), [mods/lawrence](mods/lawrence) | The two mods. Little more than names, outfits and lines |
| [crates/holo-kit](crates/holo-kit/src) | What they share: the PengVIn side, putting a model on, menu, settings, moods, sounds |
| [holo-sdk/crates/viper](holo-sdk/crates/viper/src) | The engine: meshes, textures, bones, physics, faces |
| [holo-sdk/crates/viper-layout](holo-sdk/crates/viper-layout/src/game.rs) | The game's addresses and structures |
| [wagon](wagon) | The horse cart and trading game, separate mods |
| [tools](tools) | Python scripts that make model files |
| [tests](tests) | Physics, walking and sitting, tried outside the game |

Each mod is its own library with **its own copy of the engine**. They share no memory. They talk only through PengVIn's events ([crates/wagon-api](crates/wagon-api/src/lib.rs)).

---

## 3. From starting the game to seeing Holo

1. **PengVIn loads the mod.** It checks the build, puts the bundled models, sounds and settings into the data folder, and asks for its hooks ([glue.rs](crates/holo-kit/src/glue.rs), [files.rs](crates/holo-kit/src/files.rs)). Hooks can only be requested at this point.
2. **The world loads.** The mod's own frame runs from the game's input function, `0x01BAE8B0`.
3. **Who is to wear the model?** The player, if Lucia is played. Otherwise the Lucia nearest the camera, if there is one within 45 m (`find_guest`). Many story scenes put their own Lucia in the picture while the game has Jason as the player.
4. **Lucia gets her default outfit**, so the parts we need are there.
5. **Her hair comes off** ([hair.rs](crates/holo-kit/src/hair.rs)). The game draws hair strands separately from the mesh, and they would stay on Holo's head. Then we wait 1.5 seconds.
6. **She is hidden for 8 frames.** Frames already on their way to the graphics card may still use the old mesh. New sizes with old data make the card read too far, and the game closes.
7. **The model goes in** ([native_mesh.rs](holo-sdk/crates/viper/src/native_mesh.rs), `install_multi`).
8. **Textures follow** when the game has them ready, and 8 frames later she is shown.

If the outfit's parts aren't there yet, it tries again every 3 seconds, up to 20 times. An unexplained failure gets 5 tries. The reason is always in the log. Changing outfits repeats most of this, which is why it takes about 2 seconds.

All of this is in [character.rs](crates/holo-kit/src/character.rs), `tick_player_mesh`.

---

## 4. The mesh

### Which parts we use

A character is made of numbered outfit parts. Lucia usually wears 1, 5, 7, 8, 12 and 13. We use two:

- **Part 7:** from the hips down, up to about 31,000 triangles.
- **Part 8:** everything above, up to about 60,000.

On Jason they are the other way round. The rest are hidden. The game sometimes shows them again, so this is checked every tick.

### How the game stores it

```
entity +0x28   draw handler
  +0x158, +0x150   render data (two copies, both are changed)
    +0x1C   number of parts
    +0x20   parts, 0x110 bytes each
    +0x48   what is drawn: per part LOW, MID and HD drawable, each with its materials
    +0xA0   where each part's bones start, per distance level
    +0xB8   how many bones the game fills in, per distance level

drawable  +0x10 materials    +0x18 skeleton    +0x50 four LODs
LOD       +0x00 models       +0x08 count
model     +0x08 geometries   +0x14 palette length    +0x20 material per geometry    +0x28 palette
geometry  +0x08 vertices     +0x10 indices     +0x40 meshlets
buffer    +0x08 count   +0x0C stride   +0x18 CPU address   +0x28 view   +0x38 GPU address
```

### Vertices

A 128-byte header, then one block per kind of data (a "channel"):

| Channel | Content |
|---|---|
| 0 | Position, 8 bytes: 24, 24 and 16 bits |
| 4 | Normal, and the tangent when the model has a relief |
| 16, 20 | Four bone weights (sum exactly 255) and four bone slots |
| 24 | Vertex colour. White if the model has none |
| 28 to 31 | Texture coordinates |

Positions are stored as steps from an origin, both written in the header, and with **X and Z swapped**:

```
word0 = (x << 8) | (y & 0xFF)
word1 = (y >> 8) | (z << 16)
```

Anything outside that box is clamped to its edge. That is why some room is left around the model for face shapes.

**Texture coordinates are shifted by one whole texture** (u - 1, v - 1). Ours repeats, so it looks the same. The game's own skin details, dirt and blood only cover 0 to 1, so they miss Holo. Without this, a dark spot showed up in her hair.

### Triangles

The game reads triangles as **meshlets**: groups of at most 128 vertices and 128 triangles. Because of their 16-bit numbers, one part can have at most **65,535** vertices, triangles, and vertex references over all meshlets. We give each meshlet a radius of at least 2 m, so the game doesn't drop parts that move.

### Our own buffers

Lucia's buffers are too small, so we make private copies (`private_mesh`). `native_room_scale = 8` allows up to 8 times her size. Rules we learned the hard way:

- The game's pool for meshes is small. When it runs out, the game ends itself. A character takes about 4 MB, and each mod stops at 26 MB.
- We never found a safe way to give the memory back, so it is reused, half a second later at the earliest.
- Pieces come in fixed sizes and always state their full size. With exact sizes, half of her flickered after outfit changes.

### From far away

Every part has four distance levels. All of them, and their bone tables, must lead to our mesh (`far_tables`). Otherwise she turns into Lucia's simple body from about 14 m.

---

## 5. Textures and materials

**Making one** ([textures.rs](holo-sdk/crates/viper/src/textures.rs)): we hand the game an uncompressed DDS file from memory, up to 4096 x 4096, through its own manager for downloaded pictures. It is ready a few frames later. Every texture needs a new name.

**Putting it on:** `SetTextureByHash` at `0x00293E90`. We reuse Lucia's materials, and never make new ones.

| Slot | What goes there |
|---|---|
| `C8E8C282`, `0149D3C3` | Colour |
| `D7C38241` | Relief (normal map), or a flat one. Red leans right, green leans to the picture's top |
| `C1C01CC4` | Surface. **Green** is roughness: shiny below about 120. **Red** stays 0, or legs and fingers glow like a lamp against the light |
| `0CD27763`, `7C0055B9`, `50786037`, `F7589342`, `7190CD19` | Lucia's skin and cloth details, replaced by a flat map |

- Colours are turned from sRGB to linear first, or she looks washed out.
- Small one-colour maps are made once and kept. When they were made anew each time, they got each other's memory, and she sometimes looked as if she stood in shade.
- **There is no glow and no transparency.** The blush is real geometry on her cheeks for that reason.

**Miami mode** ([look.rs](crates/holo-kit/src/look.rs)) swaps in a second set of files, with toned-down colours, baked soft shadows, and a surface map for skin, hair and cloth.

---

## 6. Movement

### Bones

Lucia's skeleton has 812 bones. Just before drawing, the game's function `0x0534DBA0` turns the pose into one list of matrices: 380 of them for Lucia, one for each bone her outfit uses. A vertex points to a slot in its part's palette, the slot to a bone, and the bone to a place in that list.

**We let the function finish, then write our own matrices into the list** ([skin_slots.rs](holo-sdk/crates/viper/src/skin_slots.rs), `after`). A matrix is 3 rows of 4 numbers, and takes a point from the rest pose to the character's own space.

This is what gives Holo:
- **Clean elbows, knees and shoulders**, with extra in-between bones that Lucia's skeleton doesn't have.
- **Her own fingers**, which bend like Lucia's around whatever is in her hand.
- **Hair, tail, ears and skirts**, on bones of their own. Her outfits have 90 to 162 of these.

The game's own skeleton is never changed, so aiming, collisions and footing stay as they are.

Limits: two of our bones can't share one of the game's, changing a palette after loading does nothing, and one mod can do this for four characters at once.

### Physics

Joints named `phys_<hair|tail|ear|cloth|pouch>_<name>_<number>`, plus an `..._end`, become chains by themselves. [chains.rs](holo-sdk/crates/viper/src/chains.rs) runs them at a fixed 120 steps a second, in the character's own space, so the frame rate and teleports can't shake them. The body is a set of capsules they keep out of.

**Nothing is set per vehicle:**
- **On bikes,** the mod feels out the vehicle's shape with the game's own rays ([shape.rs](crates/holo-kit/src/shape.rs)). Tail and skirt then lie on it.
- **In cars,** her own pose tells where seat and floor are. The skirt goes over her lap, and the tail lies round her waist.

### Her own way of moving

[loco.rs](holo-sdk/crates/viper/src/loco.rs) turns her upper body with her own clips (`HoloStyle.anim`), and solves the legs back to where the game put her feet. It stands aside in vehicles, water, falls and cutscenes, and leaves her arms alone when she holds something. The tail has its own clips (`HoloTail.anim`), chosen by mood, and physics on top. Lawrence has no clips of his own.

### Face

Holo's face isn't attached to Lucia's face bones. [face_morph.rs](holo-sdk/crates/viper/src/face_morph.rs) reads what Lucia's face is doing and mixes Holo's own face shapes to match, by moving vertices each frame. An expression from the menu goes on top.

When she eats or drinks, her neck and head bend until her mouth is at the bottle, because Lucia's lips are a few centimetres away from Holo's.

---

## 7. Special cases

| When | What happens |
|---|---|
| **First person** | The player is skinned twice, for the picture and for the shadow. In the picture her head shrinks into her neck. The shadow keeps it |
| **Cutscenes and costumes** | If the game puts Lucia in clothes without our parts, we write no bones, and give her the default outfit back. So story costumes never show on Holo |
| **The game rebuilds the outfit** | We notice that the parts moved, and attach our mesh to the new ones |
| **Playing Jason** | Holo's mod puts the model on the Lucia near the camera, in scenes and on missions, and takes it off when she is gone. Lawrence's does the same the other way round. One Lucia at a time |
| **A scene starts before the model is on** | It is put on during the scene. She is hidden meanwhile, for about a second |
| **As company on the cart** | With the wagon mod, the lead you aren't playing comes along, in their model |

---

## 8. Moods, senses and sounds

These only decide what to show. The parts above do the showing.

- [senses.rs](crates/holo-kit/src/senses.rs): voices, shots, sirens, rain and water. Moves ears and fur.
- [temper.rs](crates/holo-kit/src/temper.rs): beer, boredom, food, late nights. Sitting down when bored is the **only** thing the mod really makes the character do.
- [style.rs](crates/holo-kit/src/style.rs): when her own movements may show, and the tail's mood.
- [sounds.rs](crates/holo-kit/src/sounds.rs): steps, tail, combing and sitting down, played beside the game through `pw-cat`.
- [voice.rs](crates/holo-kit/src/voice.rs): can swap spoken lines while the game reads them. Paused, and no voice file is included.

---

## 9. Model files

A model is a `.glb` with files of the same name beside it. Only the `.glb` is required.

| File | Content |
|---|---|
| `.glb` | Mesh, bones and weights. Up to 256 MB, 4 bones per vertex |
| `.tex` | Colours: width, height (u32 each), then RGBA. Up to 4096 x 4096 |
| `.norm` | Relief, same format, up to 2048 x 2048 |
| `.surf` | Surface, same format, up to 2048 x 2048 |
| `.miami.tex`, `.miami.surf`, `.miami.norm` | The same for Miami mode. It needs at least the first two |
| `.morph` | Face shapes, as text |
| `.hair` | Old hair physics. Only HoloFlow has one |

Current outfits (triangles, bones, physics bones):

| Outfit | File | Triangles | Bones | Physics |
|---|---|---|---|---|
| Travelling clothes | HoloTravelFine | 90,600 | 173 | 122 |
| White dress and braid | HoloDressFine | 90,600 | 141 | 90 |
| Bakery, with apron | HoloBakeryFine | 90,604 | 213 | 162 |
| Myuri | MyuriFine | 90,599 | 149 | 98 |
| Lawrence | Lawrence | 45,000 | 51 | 0 |

**To add an outfit:** put the files in the mod's `models` folder. It appears in the menu under *Deprecated* by its file name. To give it a proper name and place, add it to `outfits` in the mod's `src/lib.rs`.

**Useful tools:** `phys_rig.py` adds physics bones, `holo_light.py` makes the Miami files, `holo_blush.py` adds the blush, and `preview_glb.py` shows a model without the game.

---

## 10. The horse cart

The [cart](wagon/horse-cart/README.md) replaces the body of a hidden golf cart, which provides the seat and the collision. It differs from a character in three ways:

- **No bones.** Wheels, shafts and harness move by rewriting their vertices every frame ([native_vehicle.rs](holo-sdk/crates/viper/src/native_vehicle.rs)).
- **Every golf cart shares the mesh**, because the game keeps one per vehicle model.
- **The game unloads vehicle bodies by itself.** The original pointers have to go back first, or it frees our memory and crashes ([drawable_guard.rs](crates/holo-kit/src/drawable_guard.rs)).

---

## 11. Changing the code

**Where code may run**

| Where | Use it for |
|---|---|
| PengVIn's `tick` | Asking the game to do things (natives). Queue them with `natives::queue` |
| The mod's frame | Everything else |
| Skinning hooks | Bone matrices only. They run on several threads: keep them short |

**Rules that keep the game alive**
- Never change who the player is before `natives::world_up()` says yes. Doing it earlier froze the loading screen for good. (Only the test setting `test_lead` does this at all.)
- Hide the character before changing a mesh, and wait.
- After writing to a buffer the graphics card reads, call `gpu_refresh`.
- Never write matrices unless our parts are being worn.

**PengVIn and Vodka** describe buffers differently: PengVIn with a bare 16-byte record, Vodka with its own, tagged `vVIE`. The code handles both.

**Settings** are in the data folder, and are read again whenever the file changes:
`~/.local/share/PengVIn/mods/.pengvin/data/<mod>/mods/`, in `viper_model_replacement.toml` for Holo and `lawrence.toml` for Lawrence. `debug = true` writes more to the log.

**Logs:** `~/.local/share/PengVIn/mods/.pengvin/logs/<mod>.log`. When she doesn't load, the reason is there.

**Tests:** `cargo test` in the repository's root, and again in `wagon`.

**Releasing:** raise the version in `catalog.json`, `mod.toml` and `Cargo.toml`, all three, and push to `master`. Otherwise the launcher doesn't offer an update.

---

## 12. Addresses

Most are in [game.rs](holo-sdk/crates/viper-layout/src/game.rs), with the bytes each one is checked against. The two for bone matrices are in [skin_hook.rs](crates/holo-kit/src/skin_hook.rs), and the one for vehicle bodies in [draw_spy.rs](wagon/horse-cart/src/draw_spy.rs). After a game update, expect all of them to be wrong.

| Address | What |
|---|---|
| `0x01BAE8B0` | Input function: the mod's frame runs from here |
| `0x0534DBA0` | Bone matrices of a whole body |
| `0x04E333F0` | Bone matrices of one mesh |
| `0x04E258A0` | Get a character's skeleton |
| `0x000746E0` | Bone name to number |
| `0x00293E90` | Put a texture into a material |
| `0x0274DD60`, `0x0274D7F0` | Make and release a texture (manager at `0x078D5450`) |
| `0x006EBAA0`, `0x02474690` | Make a buffer, get memory for it |
| `0x027BAC00` | Builds the bone tables per distance |
| `0x04E51210` | Draws a vehicle body |
| `0x02219650` | Where the game ends itself when mesh memory runs out |

---

## 13. Known limits

- Dark patches can show in shade.
- Hair and skirts can clip in extreme poses. In one car, a piece of trim pokes through the tail on her lap.
- After a cut to a distant camera, the game's own body can show for some seconds.
- In first person, the cart usually turns white and see-through.
- Never checked: mirrors, headlights, jet skis, a passenger behind her, and most story cutscenes. Only those of the prologue were tried.
