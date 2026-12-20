#!/usr/bin/env python3
"""Compare a converted Holo.glb with the original PMX it came from, vertex by vertex.

    python3 tools/compare_to_pmx.py CONVERTER_DIR PMX Holo.glb OUT_DIR

CONVERTER_DIR holds the release's converter (pmx.py, prepare.py). The reference positions are
the PMX's, transformed exactly as the converter does before its delta (offset, mirror, x0.108),
so any difference is what the delta changed. Writes side and front silhouettes of both to OUT_DIR
and prints the displacement by body region.
"""
import json
import runpy
import struct
import sys

import numpy as np
from PIL import Image, ImageDraw

conv, pmx, glb, out = sys.argv[1:5]
sys.argv = ["prepare.py", pmx]
sys.path.insert(0, conv)
g = runpy.run_path(f"{conv}/prepare.py")
ref = np.asarray(g["pos"], dtype=np.float64)
faces = np.asarray(g["faces"])
jw, ww = g["jw"], g["ww"]
order_names = {i: g["names"].get(j, str(j)) for i, j in enumerate(g["order"])}

d = open(glb, "rb").read()
jl = struct.unpack_from("<I", d, 12)[0]
j = json.loads(d[20 : 20 + jl])
binary = d[20 + jl + 8 :]
acc = j["accessors"][j["meshes"][0]["primitives"][0]["attributes"]["POSITION"]]
view = j["bufferViews"][acc["bufferView"]]
start = view.get("byteOffset", 0) + acc.get("byteOffset", 0)
pos = np.frombuffer(binary, dtype="<f4", count=acc["count"] * 3, offset=start).reshape(-1, 3).astype(np.float64)
assert pos.shape == ref.shape, (pos.shape, ref.shape)

delta = pos - ref
dist = np.linalg.norm(delta, axis=1)
main = jw[:, 0]
print(f"vertices {len(pos)}; moved > 1 mm: {(dist > 0.001).sum()}; max {dist.max() * 100:.1f} cm")
print(f"axes: y up; x and z horizontal. Mean delta (cm) per main bone, for bones with movement:")
for b in np.unique(main):
    sel = main == b
    if dist[sel].max() < 0.002:
        continue
    m = delta[sel].mean(0) * 100
    print(f"  {order_names.get(int(b), b):>16}: n={sel.sum():5d} mean dx={m[0]:+.2f} dy={m[1]:+.2f} dz={m[2]:+.2f}  max {dist[sel].max() * 100:.1f} cm")


def silhouette(p, ax_h, ax_v, path, color):
    w, h = 700, 1000
    img = Image.new("RGB", (w, h), (255, 255, 255))
    dr = ImageDraw.Draw(img)
    lo, hi = np.minimum(ref.min(0), pos.min(0)), np.maximum(ref.max(0), pos.max(0))
    s = 0.92 * min(w / (hi[ax_h] - lo[ax_h]), h / (hi[ax_v] - lo[ax_v]))
    xy = np.stack([(p[:, ax_h] - lo[ax_h]) * s + 20, h - 20 - (p[:, ax_v] - lo[ax_v]) * s], 1)
    for f in faces:
        dr.polygon([tuple(xy[k]) for k in f], fill=color)
    img.save(path)
    return img


for name, ax in (("side", 2), ("front", 0)):
    a = silhouette(ref, ax, 1, f"{out}/pmx-{name}.png", (40, 90, 200))
    b = silhouette(pos, ax, 1, f"{out}/glb-{name}.png", (200, 60, 40))
    mix = Image.blend(a, b, 0.5)
    mix.save(f"{out}/overlay-{name}.png")
print(f"silhouettes in {out}: blue = PMX, red = Holo.glb")
