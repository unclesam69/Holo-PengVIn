#!/usr/bin/env python3
"""Packs RDR2's clips of getting on and off a cart (JSON from the clip dumper) for the mod.

Layout (little endian): "CMNT", u16 bones, u16 clips; u32 bone name hash x bones; u16 frames x clips;
then per clip and frame (1/30 s): the person's place, 3 x f32, and heading, f32; the hips' place,
3 x f32, and rotation, 4 x i16 (x 32767); then a local rotation, 4 x i16, per bone. Places are in
the cart's frame of the clips: on the ground, below the front of the seat.
usage: rdr2_mount_anim.py RDR2_SKELETON.json GTA6_SKELETON.json OUT FILE.json:CLIP_SUFFIX..."""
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


def mul(a, b):
    ax, ay, az, aw = a
    bx, by, bz, bw = b
    return (aw * bx + ax * bw + ay * bz - az * by, aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw, aw * bw - ax * bx - ay * by - az * bz)


def unit(q):
    n = math.sqrt(sum(x * x for x in q)) or 1
    return tuple(x / n for x in q)


rdr, gta, out, wanted = json.load(open(sys.argv[1])), json.load(open(sys.argv[2])), sys.argv[3], sys.argv[4:]
name = {b[1]: b[0] for b in rdr}
ours = {b[0] for b in gta}
clips = []
for w in wanted:
    path, suffix = w.split(":")
    d = json.load(open(path))
    hit = [c for n, c in d.items() if n.split("/")[-1] == suffix]
    assert len(hit) == 1, w
    clips.append({(t[0], t[1]): t[3] for t in hit[0]["tracks"]})
rot = [{name[b]: v for (b, k), v in c.items() if k == 1 and b in name and name[b].startswith("SKEL_") and name[b] in ours and name[b] != "SKEL_ROOT"} for c in clips]
bones = sorted(set.intersection(*(set(r) for r in rot)))
frames = [len(c[(0, 5)]) for c in clips]
pack = lambda q: struct.pack("<4h", *(round(x * 32767) for x in unit(q)))
data = b"CMNT" + struct.pack("<HH", len(bones), len(clips)) + b"".join(struct.pack("<I", joaat(b)) for b in bones)
data += struct.pack(f"<{len(frames)}H", *frames)
for c, r, n in zip(clips, rot, frames):
    for f in range(n):
        at, turn = c[(0, 5)][f][:3], unit(c[(0, 6)][f])
        x, y, z = c[(0, 0)][f][:3]
        h = 2 * math.atan2(turn[2], turn[3])
        hips = (at[0] + x * math.cos(h) - y * math.sin(h), at[1] + x * math.sin(h) + y * math.cos(h), at[2] + z)
        data += struct.pack("<7f", *at, h, *hips) + pack(mul(turn, c[(0, 1)][f]))
        data += b"".join(pack(r[b][f]) for b in bones)
open(out, "wb").write(data)
print(f"{out}: {len(bones)} bones, frames {frames}, {len(data)} bytes")
print(" ".join(bones))
