#!/usr/bin/env python3
"""Packs RDR2 driver clips (JSON from the clip dumper: {clip: {tracks: [[tag, track, format, [xyzw per
1/30 s]], ...]}}) with the names of an RDR2 skeleton (JSON [[name, tag, ...], ...]) for the mod.

Layout (little endian): "CDRV", u16 bones, u16 clips; u32 bone name hash x bones; per clip: u16
frames; then for every clip, frame and bone a quaternion as 4 x i16 (x 32767).
usage: rdr2_driver_anim.py CLIPS.json SKELETON.json OUT CLIP..."""
import json, math, struct, sys


def joaat(s):
    h = 0
    for c in s.lower().encode():
        h = (h + c) & 0xFFFFFFFF
        h = (h + (h << 10)) & 0xFFFFFFFF
        h ^= h >> 6
    h = (h + (h << 3)) & 0xFFFFFFFF
    h ^= h >> 11
    return (h + (h << 15)) & 0xFFFFFFFF


clips, skel, out, names = json.load(open(sys.argv[1])), json.load(open(sys.argv[2])), sys.argv[3], sys.argv[4:]
tag = {b[1]: b[0] for b in skel}
# The body only: the seat places the driver, and the game keeps the head and the fingers. (The root
# carries how far the hips tilt back.)
tag[0] = "SKEL_ROOT"
keep = lambda n: n.startswith("SKEL_") and n not in ("SKEL_Pelvis", "SKEL_Spine_Root")
tracks = [{tag[t[0]]: t[3] for t in clips[c]["tracks"] if t[1] == 1 and keep(tag.get(t[0], ""))} for c in names]
bones = sorted(set.intersection(*(set(t) for t in tracks)))
data = b"CDRV" + struct.pack("<HH", len(bones), len(names))
data += b"".join(struct.pack("<I", joaat(b)) for b in bones)
frames = [len(t[bones[0]]) for t in tracks]
data += struct.pack(f"<{len(frames)}H", *frames)
for t, n in zip(tracks, frames):
    for f in range(n):
        for b in bones:
            q = t[b][f]
            k = 32767 / (math.sqrt(sum(x * x for x in q)) or 1)
            data += struct.pack("<4h", *(round(x * k) for x in q))
open(out, "wb").write(data)
print(f"{out}: {len(bones)} bones, {dict(zip(names, frames))}, {len(data)} bytes")
