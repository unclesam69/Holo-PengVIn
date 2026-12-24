#!/usr/bin/env python3
"""More face shapes for the models made from the MMD Holo (HoloFlow, HoloPhys, HoloBest).

    python3 tools/pmx_face_shapes.py "Holo PantsVer (Original Size).pmx" IN.glb IN.morph OUT.morph

IN.morph is what tools/full_detail.py wrote beside the model: ten shapes. The MMD model has more: brows,
half closed and wide eyes, a smirk. They come over the way those ten did: which vertex is which is known,
and the turn and scale is fitted to the ten. OUT.morph has the ten first, unchanged, then the others under
the names every model uses (`face_shapes` in tools/vr_holo_rig.py; `face_morph.rs` mixes them).

The model itself is only read.
"""
import json
import struct
import sys

import numpy as np

ORIGINAL = 12945
# The ten as full_detail.py names them, for the fit.
KNOWN = {"まばたき": "blink", "ウィンク": "wink_l", "ウィンク右": "wink_r", "あ": "a", "い": "i", "う": "u", "え": "e", "お": "o",
         "にっこり": "smile", "笑い": "eye_smile"}
# Shapes for one side each, or for both (then cut in two at the middle of the face). "+": added up, with shares.
NEW = {
    "blink_l": {"ウィンク２": 1}, "blink_r": {"ｳｨﾝｸ２右": 1},
    "eye_smile_l": {"ウィンク": 1}, "eye_smile_r": {"ウィンク右": 1},
    "eye_half_*": {"じと目": 1}, "eye_soft_*": {"悲しむ": 1}, "eye_wide_*": {"びっくり": 1},
    "iris_small": {"瞳小": 1},
    "brow_down_*": {"下": 1}, "brow_sad_*": {"動揺": 1}, "brow_worry_*": {"困る": 1}, "brow_angry_*": {"怒り": 1}, "brow_up_*": {"にこり": 1.6},
    "smug": {"にやり": 1}, "frown": {"口すぼめる": 1, "Mouth -up": 0.5},
}
FRINGE = ("Hairs 0", "Hairs 1", "Hairs 2", "Hairs 3", "Hairs 4", "Hairs 5", "Hairs 6", "Hairs 7", "Hairs 8", "Hairs 9", "Hairs 10")


class Pmx:
    """Vertices, triangles, materials and vertex shapes of a PMX file."""

    def __init__(self, path):
        self.d, self.o = open(path, "rb").read(), 4
        assert self.d[:4] == b"PMX "
        self.g("f")
        n = self.g("B")[0]
        self.wide, extra, v, t, m, b, mo, r = self.g(f"{n}B")[:8]
        index = lambda s, sign=True: {1: "b" if sign else "B", 2: "h" if sign else "H", 4: "i"}[s]
        for _ in range(4):
            self.text()
        nv = self.g("i")[0]
        self.P, self.J = np.zeros((nv, 3)), np.full(nv, -1)  # (J: the bone, where there is only one)
        for i in range(nv):
            self.P[i] = self.g("3f")
            self.o += 20 + 16 * extra
            kind = self.g("B")[0]
            if kind == 0:
                self.J[i] = self.g(index(b))[0]
            self.o += {0: 0, 1: 2 * b + 4, 2: 4 * b + 16, 3: 2 * b + 40, 4: 4 * b + 16}[kind] + 4
        nf = self.g("i")[0]
        self.F = np.frombuffer(self.d, {1: "u1", 2: "<u2", 4: "<i4"}[v], nf, self.o).reshape(-1, 3).astype(int)
        self.o += nf * v
        for _ in range(self.g("i")[0]):
            self.text()
        self.materials = []
        for _ in range(self.g("i")[0]):
            name, _ = self.text(), self.text()
            alpha = self.g("4f")[3]
            self.g("4f3fB4ff")
            self.o += 2 * t + 1
            shared = self.g("B")[0]
            self.o += 1 if shared else t
            self.text()
            self.materials.append((name, alpha, self.g("i")[0] // 3))
        self.bones = []
        for _ in range(self.g("i")[0]):
            name, _ = self.text(), self.text()
            self.bones.append((name, np.array(self.g("3f"))))
            self.o += b + 4
            fl = self.g("H")[0]
            self.o += b if fl & 1 else 12
            self.o += (b + 4 if fl & 0x300 else 0) + (12 if fl & 0x400 else 0) + (24 if fl & 0x800 else 0) + (4 if fl & 0x2000 else 0)
            if fl & 0x20:
                self.o += b + 8
                for _ in range(self.g("i")[0]):
                    self.o += b
                    limits = self.g("B")[0]
                    self.o += 24 if limits else 0
        self.raw = []
        for _ in range(self.g("i")[0]):
            name, _ = self.text(), self.text()
            _, kind = self.g("2B")
            count = self.g("i")[0]
            if kind == 1:
                e = [(self.g(index(v, False))[0], self.g("3f")) for _ in range(count)]
            elif kind == 0:
                e = [(self.g(index(mo))[0], self.g("f")[0]) for _ in range(count)]
            else:
                e = []
                self.o += count * {2: b + 28, 3: v + 16, 4: v + 16, 5: v + 16, 6: v + 16, 7: v + 16, 8: m + 113, 9: mo + 4, 10: r + 25}[kind]
            self.raw.append((name, kind, e))

    def g(self, f):
        r = struct.unpack_from("<" + f, self.d, self.o)
        self.o += struct.calcsize("<" + f)
        return r

    def text(self):
        n = self.g("i")[0]
        s = self.d[self.o : self.o + n].decode("utf8" if self.wide else "utf-16le", "replace")
        self.o += n
        return s

    def look(self, axis, way, far):
        """Offsets with both eyes turned by their bones, so that the irises go `far` along `way`."""
        out = np.zeros_like(self.P)
        for i in [i for i, b in enumerate(self.bones) if b[0] in ("左目", "右目")]:
            v, at = self.J == i, self.bones[i][1]
            x = self.P[v] - at
            turned = lambda a: x * np.cos(a) + np.cross(axis, x) * np.sin(a) + np.outer(x @ axis, axis) * (1 - np.cos(a)) - x
            angles = np.radians(np.linspace(-45, 45, 361))
            out[v] = turned(min(angles, key=lambda a: abs((turned(a) @ way).mean() - far)))
        return out

    def shape(self, name):
        """Offsets of all vertices."""
        out = np.zeros_like(self.P)
        for n, kind, e in self.raw:
            if n == name:
                for i, x in e:
                    out[i] += x if kind == 1 else 0
                    if kind == 0:
                        out += x * self.shape(self.raw[i][0])
                break
        else:
            sys.exit(f"the MMD model has no shape {name}")
        return out


def read_glb(path):
    """The vertices' places, and on which side of the file her left is (-1: it is mirrored; the mod
    mirrors it back)."""
    d = open(path, "rb").read()
    n = struct.unpack_from("<I", d, 12)[0]
    j = json.loads(d[20 : 20 + n])

    def get(i, width):
        a = j["accessors"][i]
        v = j["bufferViews"][a["bufferView"]]
        at = 28 + n + v.get("byteOffset", 0) + a.get("byteOffset", 0)
        return np.frombuffer(d, "<f4", a["count"] * width, at).reshape(-1, width).astype(float)

    skin = j["skins"][0]
    hand = [j["nodes"][i].get("name") for i in skin["joints"]].index("L_Hand")
    bind = np.linalg.inv(get(skin["inverseBindMatrices"], 16)[hand].reshape(4, 4).T)
    return get(j["meshes"][0]["primitives"][0]["attributes"]["POSITION"], 3), np.sign(bind[0, 3])


def main():
    if len(sys.argv) != 5:
        sys.exit(__doc__)
    pmx, glb, src, dst = sys.argv[1:]
    p = Pmx(pmx)
    P, left = read_glb(glb)
    ids, of, k = [], [], 0
    for name, alpha, n in p.materials:
        if alpha:
            u = np.unique(p.F[k : k + n])
            ids.append(u)
            of += [name] * len(u)
        k += n
    ids, of = np.concatenate(ids), np.array(of)
    if len(ids) != ORIGINAL:
        sys.exit("the MMD model does not have the vertices this model was made from")
    old = open(src).read().split("\n")
    have = {}
    for l in old:
        w = l.split()
        if w and w[0] == "morph":
            v = np.array(w[2:], float).reshape(-1, 4)
            have[w[1]] = (v[:, 0].astype(int), v[:, 1:])
    A, B = [], []
    for name, ours in KNOWN.items():
        i, d = have[ours]
        assert i.max() < ORIGINAL
        A.append(p.shape(name)[ids[i]])
        B.append(d)
    A, B = np.concatenate(A), np.concatenate(B)
    M = np.linalg.lstsq(A, B, rcond=None)[0]
    print("her left is at", "+x" if left > 0 else "-x")
    print(f"fit to the ten shapes it has: off by {1000 * np.abs(A @ M - B).max():.3f} mm at most")
    q, x = {}, left * P[:ORIGINAL, 0]
    for name, mix in NEW.items():
        d = sum(w * p.shape(n) for n, w in mix.items())[ids] @ M
        if name.endswith("_*"):
            # (Her nose is at 0; what lies on the middle belongs to neither side.)
            q[name[:-1] + "l"], q[name[:-1] + "r"] = d * (x > 0)[:, None], d * (x < 0)[:, None]
        else:
            q[name] = d
    mm = 0.001 / np.linalg.norm(M, axis=1).mean()  # in the MMD model's unit
    for name, axis, way, far in (("left", (0, 1, 0), (1, 0, 0), 9.5), ("right", (0, 1, 0), (-1, 0, 0), 9), ("up", (1, 0, 0), (0, 1, 0), 7.5), ("down", (1, 0, 0), (0, -1, 0), 6.5)):
        q["look_" + name] = p.look(np.array(axis, float), np.array(way, float), far * mm)[ids] @ M
        assert np.abs(q["look_" + name]).max() > 0.004
    for s, sign in (("l", 1), ("r", -1)):
        v = np.abs(q["blink_" + s]).max(1) > 1e-4
        assert (sign * x[v] > 0).all(), "a wink on the wrong side"
    # Brows come to the front of the fringe with an expression.
    lines = np.abs(q["brow_down_l"] + q["brow_down_r"]).max(1) > 1e-4
    hair = P[:ORIGINAL][np.isin(of, FRINGE)]
    ahead = []
    for y in P[:ORIGINAL][lines]:
        h = hair[(np.abs(hair[:, 0] - y[0]) < 0.012) & (np.abs(hair[:, 1] - y[1]) < 0.02) & (hair[:, 2] > y[2])]
        if len(h):
            ahead.append(h[:, 2].max() - y[2])
    ahead = np.percentile(ahead, 75)
    q["brow_front"] = lines[:, None] * np.array([0, 0, ahead + 0.0015])
    print(f"brows come {1000 * ahead:.0f} mm forward to the front of the fringe")
    new = []
    for name, d in q.items():
        v = np.flatnonzero(np.abs(d).max(1) > 1e-5)
        new.append(f"morph {name} " + " ".join(f"{i} {d[i][0]:.5f} {d[i][1]:.5f} {d[i][2]:.5f}" for i in v))
    at = max(i for i, l in enumerate(old) if l.startswith("morph ")) + 1
    open(dst, "w").write("\n".join(old[:at] + new + old[at:]))
    print(f"{dst}: {len(have) + len(new)} face shapes")


if __name__ == "__main__":
    main()
