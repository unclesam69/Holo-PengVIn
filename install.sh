#!/usr/bin/env bash
# Builds Holo Player Skin for PengVIn and installs it into PengVIn's mods folder.
#
#   ./install.sh [folder with Holo.glb and Holo.tex]
#
# The model folder is needed the first time (Setup's local/models on Windows holds them). The
# model and textures go to the mod's private data folder, never into this repository.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
mods="${PENGVIN_MODS:-${XDG_DATA_HOME:-$HOME/.local/share}/PengVIn/mods}"
pkg="$mods/holo-player-skin"
data="$mods/.pengvin/data/holo-player-skin"

# Built from model/ so its .cargo/config.toml (the Linux target) applies.
(cd "$here/model" && cargo build --release --target x86_64-unknown-linux-gnu)
so="$here/model/target/x86_64-unknown-linux-gnu/release/libholo_player_skin.so"

mkdir -p "$pkg" "$data/mods/models"
install -m 0755 "$so" "$pkg/libholo_player_skin.so"
install -m 0644 "$here/package/mod.toml" "$pkg/mod.toml"
[ -f "$here/package/README.md" ] && install -m 0644 "$here/package/README.md" "$pkg/README.md"

# Settings: installed once, then left alone so in-game changes stick.
if [ ! -f "$data/mods/viper_model_replacement.toml" ]; then
  install -m 0644 "$here/package/viper_model_replacement.toml" "$data/mods/viper_model_replacement.toml"
fi

if [ $# -ge 1 ]; then
  for f in Holo.glb Holo.tex; do
    install -m 0644 "$1/$f" "$data/mods/models/$f"
  done
fi
for f in Holo.glb Holo.tex; do
  [ -f "$data/mods/models/$f" ] || { echo "missing $data/mods/models/$f: pass the folder holding it" >&2; exit 1; }
done

echo "Installed to $pkg"
echo "Model data in $data/mods/models"
echo "Switch it on in the PengVIn launcher: Mods tab, Holo Player Skin."
