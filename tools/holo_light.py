#!/usr/bin/env python3
"""How a model takes the light: its colours toned down to what the game's lamps are made for, soft shadows where things meet, and a map
of what it is made of.

    holo_light.py STEM BAKE OUT [NAME=VALUE ...]

STEM: a model's files (.glb .tex .morph). BAKE: its .ao (how open to the light each texel is) and .part (what it is). OUT: gets a
.miami.tex and a .miami.surf (2048 square, red: the game's skin, green: roughness), which the mod takes in "Miami mode" (toml `miami`,
or her menu) when they lie beside the model. The values are in WITH below.

White paper sends back four fifths of the light, pale skin two thirds. The models' pictures were painted to be shown as they are, not
to be lit: their skin was as bright as their shirts, and both flat white in the sun.
"""
import struct
import sys

import numpy as np

NOTHING, SKIN, HAIR, FUR, EYES, CLOTH, LEATHER, LINES, STOCKINGS = range(9)
WITH = dict(
    # What is left of red, green and blue of the skin, and of all else that is nearly white.
    skin=(0.87, 0.74, 0.675), white=0.66, fur=0.76,
    # How much of the soft shadows is taken.
    shadow=1.1,
    # The game's own skin, 0 to 255.
    glow=0,
    # Roughness: 255 is chalk, below 120 it begins to shine.
    r_skin=155, r_hair=98, r_fur=175, r_eyes=12, r_cloth=235, r_leather=120, r_lines=200, r_stockings=215,
)
# What colour the light has that still comes into a corner: what it met there is mostly the same thing.
TINT = {SKIN: (0.52, 0.27, 0.20), HAIR: (0.42, 0.24, 0.16), FUR: (0.45, 0.32, 0.25), CLOTH: (0.36, 0.33, 0.36), LEATHER: (0.3, 0.26, 0.24), STOCKINGS: (0.38, 0.34, 0.36)}


def linear(c):
    c = c / 255.0
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


def srgb(c):
    c = np.clip(c, 0, 1)
    return np.where(c <= 0.0031308, c * 12.92, 1.055 * c ** (1 / 2.4) - 0.055) * 255.0


def read(path, deep):
    raw = open(path, "rb").read()
    w, h = struct.unpack("<II", raw[:8])
    return np.frombuffer(raw, "u1", offset=8).reshape(h, w, deep) if deep > 1 else np.frombuffer(raw, "u1", offset=8).reshape(h, w)


def write(path, a):
    with open(path, "wb") as f:
        f.write(struct.pack("<II", a.shape[1], a.shape[0]) + a.tobytes())


def main():
    stem, bake, out = sys.argv[1:4]
    v = dict(WITH)
    for a in sys.argv[4:]:
        k, x = a.split("=")
        v[k] = tuple(map(float, x.split(","))) if "," in x else float(x)
    tex, ao, part = read(stem + ".tex", 4), read(bake + ".ao", 1), read(bake + ".part", 1)
    assert tex.shape[:2] == ao.shape == part.shape
    new = np.empty_like(tex)
    # (In strips: the whole sheet as floats would be 800 MB.)
    for a in range(0, tex.shape[0], 512):
        s = np.s_[a:a + 512]
        c, p, o = linear(tex[s][..., :3].astype("f4")), part[s], ao[s].astype("f4") / 255
        bright = c.min(-1)
        c[p == SKIN] *= np.array(v["skin"], "f4")
        # The rest: the whiter, the more is taken; colours stay.
        k = np.clip((bright - 0.35) / 0.4, 0, 1)
        k = 1 - (1 - np.where(p == FUR, v["fur"], v["white"])) * k * k * (3 - 2 * k)
        rest = np.isin(p, (CLOTH, FUR, LEATHER, STOCKINGS))
        c[rest] *= k[rest][:, None]
        c[p == EYES] *= (0.5 + 0.5 * k)[p == EYES][:, None]
        for kind, tint in TINT.items():
            here = p == kind
            open_ = 1 - v["shadow"] * (1 - o[here])
            t = np.array(tint, "f4")
            c[here] *= t + (1 - t) * open_[:, None]
        new[s][..., :3] = np.round(srgb(c))
        new[s][..., 3] = tex[s][..., 3]
    write(out + ".miami.tex", new)
    rough = np.full(9, v["r_cloth"], "f4")
    for kind, name in ((SKIN, "skin"), (HAIR, "hair"), (FUR, "fur"), (EYES, "eyes"), (LEATHER, "leather"), (LINES, "lines"), (STOCKINGS, "stockings")):
        rough[kind] = v["r_" + name]
    # (Nothing shines out of a corner.)
    g = rough[part] + (255 - rough[part]) * 0.6 * (1 - ao.astype("f4") / 255)
    r = np.where(part == SKIN, v["glow"], 0).astype("f4")
    half = lambda x: x.reshape(x.shape[0] // 2, 2, x.shape[1] // 2, 2).mean((1, 3))
    surf = np.zeros((tex.shape[0] // 2, tex.shape[1] // 2, 4), "u1")
    surf[..., 0], surf[..., 1], surf[..., 3] = np.round(half(r)), np.round(half(g)), 255
    write(out + ".miami.surf", surf)


if __name__ == "__main__":
    main()
