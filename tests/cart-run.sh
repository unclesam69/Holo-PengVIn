#!/usr/bin/env bash
# One scripted cart run: tests/cart-run.sh OUTDIR  (settings restored at the end)
set -u
out="$1"; mkdir -p "$out"
data=~/.local/share/PengVIn/mods/.pengvin/data/holo-player-skin
toml="$data/mods/viper_model_replacement.toml"
log=~/.local/share/PengVIn/mods/.pengvin/logs/holo-player-skin.log
cp "$toml" "$out/toml.orig"
trap 'cp "$out/toml.orig" "$toml"' EXIT
sed -e '/^cart_autospawn/d' -e '/^cart_test_road/d' -e "s/^cart_model = .*/&\ncart_autospawn = ${AUTOSPAWN:-45}\ncart_test_road = true/" "$out/toml.orig" > "$toml"
# EXTRA: more settings for [mod], one per line; they replace the ones already there.
if [ -n "${EXTRA:-}" ]; then
  python3 - "$toml" "$EXTRA" <<'PY'
import sys
path, extra = sys.argv[1:]
add = [l for l in extra.splitlines() if l.strip()]
keys = {l.split("=")[0].strip() for l in add}
lines = [l for l in open(path).read().splitlines() if l.split("=")[0].strip() not in keys]
at = lines.index("[mod]") + 1
open(path, "w").write("\n".join(lines[:at] + add + lines[at:]) + "\n")
PY
fi
[ -f "$log" ] && mv "$log" "$log.prev"
echo "== start $(date +%T)"
timeout -s TERM ${LIMIT:-240} ~/.local/share/PengVIn/current/pengvin run --scene ${SCENE:-tests/cart.txt} > "$out/run.txt" 2>&1
echo "== exit $? $(date +%T)"
cp "$log" "$out/mod.log" 2>/dev/null
run=$(ls -td ~/.local/state/PengVIn/runs/*.shots 2>/dev/null | head -1); [ -n "$run" ] && cp -r "$run" "$out/shots"
cp "$out/toml.orig" "$toml"
grep -E "horse_cart|native_vehicle: (drawable|private)" "$out/mod.log" | grep -v "speed " | cut -c1-220
echo "== done, settings restored"
