# Horse and Cart

RDR2's horse and wagon in GTA VI's story mode, for whoever you play. RightAlt brings it and sends it
away. Get on with the game's own key for getting into a car; W and S drive and back up, A and D steer.

The wagon's files aren't part of the mod, because they come from RDR2. They belong in
`~/.local/share/PengVIn/mods/.pengvin/data/horse-cart/mods/models/`: `Cart06Full.glb` (without it the
wagon doesn't come, and a message says so) and the clips `Cart06Horse.anim`, `Cart06Driver.anim`,
`Cart06Mount.anim` and `Cart06Rider.anim` (without one of them the game's own motion is used).
The scripts in `tools/` make them from your own copy of RDR2. If you had them in the folder of Holo Player
Skin, the first start takes them over from there.

Settings are in `horse_cart.toml` in the folder `mods` of that data folder. The hotkey goes into
`viper.toml` one level up: `[keys]` with `horse_cart = "RightAlt"`.

Other mods can load the wagon and take the seat beside the driver: see `crates/wagon-api`.
