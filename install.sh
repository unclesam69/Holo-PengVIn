#!/usr/bin/env bash
# Builds the mods for PengVIn and installs them into PengVIn's mods folder.
#
#   ./install.sh [MOD...] [folder containing legacy Holo.glb and Holo.tex]
#
# MOD: holo-player-skin, lawrence; none means both. The wagon mods, horse-cart and merchants-road, are only
# installed when they are named; "all" means all four.
# Existing settings are kept, and model files that were changed are backed up before they are replaced.
# Which mods are on is PengVIn's business: this doesn't change it.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
mods="${PENGVIN_MODS:-${XDG_DATA_HOME:-$HOME/.local/share}/PengVIn/mods}"
all=(horse-cart holo-player-skin lawrence merchants-road)

wanted=()
legacy=""
for a in "$@"; do
  if [ "$a" = all ]; then
    wanted=("${all[@]}")
  elif [[ " ${all[*]} " == *" $a "* ]]; then
    wanted+=("$a")
  elif [ -d "$a" ] && [ -z "$legacy" ]; then
    legacy="$a"
  else
    echo "Neither a mod (${all[*]}) nor a folder: $a" >&2
    exit 1
  fi
done
[ ${#wanted[@]} -gt 0 ] || wanted=(holo-player-skin lawrence)
has() { [[ " ${wanted[*]} " == *" $1 "* ]]; }
if has merchants-road && ! has horse-cart && [ ! -f "$mods/horse-cart/mod.toml" ]; then
  echo "merchants-road needs horse-cart, so that is installed too."
  wanted+=(horse-cart)
fi
if [ -n "$legacy" ] && ! has holo-player-skin; then
  echo "The folder $legacy is for Holo's model, but holo-player-skin isn't among the mods to install." >&2
  exit 1
fi

target=x86_64-unknown-linux-gnu
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$here/target}"
# The characters and the wagon mods are workspaces of their own.
folder() { case "$1" in horse-cart | merchants-road) echo wagon ;; *) echo mods ;; esac; }
characters=() wagon=()
for m in "${wanted[@]}"; do
  if [ "$(folder "$m")" = wagon ]; then wagon+=(-p "$m"); else characters+=(-p "$m"); fi
done
build() { (cd "$1" && shift && cargo build --release --locked --target "$target" "$@"); }
[ ${#characters[@]} -eq 0 ] || build "$here" "${characters[@]}"
[ ${#wagon[@]} -eq 0 ] || build "$here/wagon" "${wagon[@]}"
out="$CARGO_TARGET_DIR/$target/release"

install_model() {
  local src="$1" dst="$mods/.pengvin/data/holo-player-skin/mods/models/${1##*/}"
  if [[ -f "$dst" ]]; then
    cmp -s "$src" "$dst" && return 0
    cp --backup=numbered -- "$dst" "$dst.bak"
  fi
  install -m 0644 "$src" "$dst"
}

for m in "${wanted[@]}"; do
  src="$here/$(folder "$m")/$m"
  pkg="$mods/$m"
  data="$mods/.pengvin/data/$m"
  lib="lib${m//-/_}.so"
  mkdir -p "$pkg" "$data/mods/models"
  install -m 0755 "$out/$lib" "$pkg/$lib"
  install -m 0644 "$src/mod.toml" "$src/README.md" "$src/LICENSE" "$pkg/"
  # Settings: installed once, then left alone so in-game changes stick. The mod's first start copies its
  # own, and takes over what Holo Player Skin had when it was all of this.
  mkdir -p "$pkg/defaults"
  # (New files in place of the old: a model there may be the very file the data folder has.)
  cp -r --remove-destination --reflink=auto "$src/defaults/." "$pkg/defaults/"
  if [ "$m" = holo-player-skin ]; then
    if [ ! -f "$data/mods/viper_model_replacement.toml" ]; then
      install -m 0644 "$src/defaults/viper_model_replacement.toml" "$data/mods/viper_model_replacement.toml"
    fi
    for ext in glb tex hair morph; do
      install_model "$src/defaults/models/HoloFlow.$ext"
    done
    if [ -n "$legacy" ]; then
      for f in Holo.glb Holo.tex; do
        install_model "$legacy/$f"
      done
    fi
  fi
  echo "Installed $m to $pkg (its files: $data/mods)"
done

echo "Switch them on in the PengVIn launcher, Mods tab."
