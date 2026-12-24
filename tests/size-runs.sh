#!/usr/bin/env bash
# Runs the size test once per model: tests/size-runs.sh OUTDIR MODEL...
set -u
out="$1"; shift
data=~/.local/share/PengVIn/mods/.pengvin/data/holo-player-skin
toml="$data/mods/viper_model_replacement.toml"
log=~/.local/share/PengVIn/mods/.pengvin/logs/holo-player-skin.log
cp "$toml" "$out/toml.orig"
for m in "$@"; do
  sed -e "s/^to = .*/to = \"glb:$m.glb\"/" -e '/^native_room_scale/d' "$out/toml.orig" > "$toml"
  echo "native_room_scale = ${ROOM_SCALE:-4}" >> "$toml"
  echo "model = \"$m.glb\"" >> "$toml"
  [ -n "${EXTRA_TOML:-}" ] && printf "%b\n" "$EXTRA_TOML" >> "$toml"
  [ -f "$log" ] && mv "$log" "$log.prev"
  echo "== $m start $(date +%T)"
  timeout -s TERM 420 ~/.local/share/PengVIn/current/pengvin run ${PENGVIN_ARGS:-} --scene ${SCENE:-tests/holo-size.txt} > "$out/$m.run.txt" 2>&1
  echo "== $m exit $? $(date +%T)"
  cp "$log" "$out/$m.mod.log" 2>/dev/null
  run=$(ls -td ~/.local/state/PengVIn/runs/*.shots 2>/dev/null | head -1); [ -n "$run" ] && cp -r "$run" "$out/$m.shots"
  grep -E "split over|grown vertex|Private mesh ready|built into|can't be built|refused|simplified" "$out/$m.mod.log" | cut -c1-260
  sleep 3
done
cp "$out/toml.orig" "$toml"
echo "== done, settings restored"
