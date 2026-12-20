#!/usr/bin/env python3
"""Flat-shaded orthographic previews of a single-primitive GLB, coloured from a Holo .tex atlas.

    python3 -I tools/preview_glb.py MODEL.glb MODEL.tex OUT.png [front|side|back|three-quarter]...

Each triangle takes the atlas colour at its centroid UV, darkened by its normal; triangles are
painted far to near. Good enough to spot missing, misplaced or stretched geometry.
"""
import json
import struct
import sys

import numpy as np
from PIL import Image, ImageDraw


def load(path):
    d = open(path, "rb").read()
    jl = struct.unpack_from("<I", d, 12)[0]
    j = json.loads(d[20 : 20 + jl])
    b = d[20 + jl + 8 :]
    p = j["meshes"][0]["primitives"][0]

    def acc(i, dt, n):
        a = j["accessors"][i]
        v = j["bufferViews"][a["bufferView"]]
        cnt = a["count"] * n
        return np.frombuffer(b, dtype=dt, count=cnt, offset=v.get("byteOffset", 0) + a.get("byteOffset", 0)).reshape(-1, n)

    at = p["attributes"]
    pos = acc(at["POSITION"], "<f4", 3).astype(np.float64)
    uv = acc(at["TEXCOORD_0"], "<f4", 2).astype(np.float64)
    ia = j["accessors"][p["indices"]]
    idx = acc(p["indices"], "<u2" if ia["componentType"] == 5123 else "<u4", 1).reshape(-1, 3)
    return pos, uv, idx


VIEWS = {"front": 0.0, "three-quarter": 45.0, "side": 90.0, "back": 180.0}


def render(pos, uv, idx, atlas, yaw, size=(600, 1000)):
    a = np.radians(yaw)
    rot = np.array([[np.cos(a), 0, np.sin(a)], [0, 1, 0], [-np.sin(a), 0, np.cos(a)]])
    p = pos @ rot.T
    w, h = size
    lo, hi = p.min(0), p.max(0)
    s = 0.92 * min(w / (hi[0] - lo[0] + 1e-9), h / (hi[1] - lo[1] + 1e-9))
    xy = np.stack([(p[:, 0] - (lo[0] + hi[0]) / 2) * s + w / 2, h - 20 - (p[:, 1] - lo[1]) * s], 1)
    tri = p[idx]
    n = np.cross(tri[:, 1] - tri[:, 0], tri[:, 2] - tri[:, 0])
    n /= np.maximum(np.linalg.norm(n, axis=1, keepdims=True), 1e-12)
    shade = 0.45 + 0.55 * np.abs(n[:, 2])
    c = uv[idx].mean(1)
    tw, th = atlas.shape[1], atlas.shape[0]
    px = atlas[np.clip((c[:, 1] * th).astype(int), 0, th - 1), np.clip((c[:, 0] * tw).astype(int), 0, tw - 1), :3]
    col = (px * shade[:, None]).astype(np.uint8)
    img = Image.new("RGB", size, (235, 235, 240))
    dr = ImageDraw.Draw(img)
    for k in np.argsort(tri[:, :, 2].mean(1)):  # far (small z) first
        dr.polygon([tuple(xy[v]) for v in idx[k]], fill=tuple(int(x) for x in col[k]))
    return img


def main():
    glb, tex, out = sys.argv[1:4]
    views = sys.argv[4:] or ["front", "side"]
    raw = open(tex, "rb").read()
    tw, th = struct.unpack_from("<II", raw, 0)
    atlas = np.frombuffer(raw, dtype=np.uint8, count=tw * th * 4, offset=8).reshape(th, tw, 4)
    pos, uv, idx = load(glb)
    imgs = [render(pos, uv, idx, atlas, VIEWS[v]) for v in views]
    sheet = Image.new("RGB", (sum(i.width for i in imgs), imgs[0].height), (255, 255, 255))
    x = 0
    for i in imgs:
        sheet.paste(i, (x, 0))
        x += i.width
    sheet.save(out)
    print(f"{out}: {len(idx)} triangles, views {', '.join(views)}")


if __name__ == "__main__":
    main()
