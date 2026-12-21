#!/usr/bin/env bash
# Builds Holo Player Skin for PengVIn and installs it into PengVIn's mods folder.
#
#   ./install.sh [optional folder containing legacy Holo.glb and Holo.tex]
# The tested HoloFlow model is included. Preserve existing settings and back up
# any locally modified model files before installing replacements.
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

install_model() {
  local src="$1" dst="$data/mods/models/${1##*/}"
  if [[ -f "$dst" ]]; then
    cmp -s "$src" "$dst" && return 0
    cp --backup=numbered -- "$dst" "$dst.bak"
  fi
  install -m 0644 "$src" "$dst"
}

for ext in glb tex hair morph; do
  install_model "$here/assets/models/HoloFlow.$ext"
done
if [ $# -ge 1 ]; then
  for f in Holo.glb Holo.tex; do
    install_model "$1/$f"
  done
fi

echo "Installed to $pkg"
echo "Model data in $data/mods/models"
echo "Switch it on in the PengVIn launcher: Mods tab, Holo Player Skin."
