#!/usr/bin/env python3
"""Give a finished Holo model a blush that can be faded in: strokes on a soft flush under each eye.

    python3 tools/holo_blush.py IN/HoloDress OUT/HoloDress

Reads IN.glb, IN.morph and IN.tex and writes the same three as OUT. All that was there keeps its number
and place: new vertices and triangles come after the old ones. A model that has a blush is refused; make
a new one from the model without.

The game draws this mesh without transparency, so the marks are thin patches of the cheek itself:

* Strokes and flush are drawn on a plane that touches the cheek below the outer half of the eye, and cut
  along the edges of the skin's triangles. Every point thus lies on one triangle and has its joints,
  its normal and, in every face shape, its movement. The marks bend with the skin and never cross it.
* At rest they lie 0.8 to 2.6 mm inside the head. The new face shape `blush` pushes them out along the
  skin's normals, 0.45 to 1.1 mm over it. Middles lie less deep than ends: from 0.57 on the flush comes
  out, from 0.64 to 0.84 the strokes grow on it.
* The flush is a small picture that ends in the skin's own colour, so it has no edge; the strokes are one
  colour. Both go to a part of the texture sheet that no triangle uses, with skin colour around them.

The written files are read back and measured: how deep the marks lie with every face shape, and how far
they stand out.
"""
import io
import json
import os
import struct
import sys

import numpy as np
from PIL import Image, ImageDraw

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from phys_rig import GLB, WIDTH, accessor, components, read_glb, smooth, unit  # noqa: E402

# Where, from the middle of the iris: outwards and down. (All lengths for an iris 36 mm wide.)
PLACE = (7.5, 37.5)
IRIS = 36.0
# Half axes of the flush, and corners of its outline.
FLUSH, STEPS = (21.0, 10.5), 24
# Strokes: place outwards and up from the middle, length.
STROKES = ((-8.7, -0.7, 8.5), (-2.9, 0.3, 11.0), (2.9, 0.3, 11.0), (8.7, -0.7, 8.5))
THICK = 2.1
SLANT = 24.0
# Depth at rest and height at full blush.
FLUSH_MIDDLE, FLUSH_RIM = (0.8, 0.6), (0.8, 0.45)
STROKE_MIDDLE, STROKE_RIM, STROKE_END = (1.7, 1.1), (2.2, 1.0), (2.6, 0.95)
STROKE_COLOUR = (236, 122, 116)
FLUSH_COLOUR = (255, 180, 166)
# In the texture sheet: the flush's picture, the strokes' colour, skin around them.
PICTURE, SWATCH, MARGIN = 128, 64, 32


class Face:
    """A model with its shapes and its texture sheet."""

    def __init__(self, stem):
        self.j, self.b = read_glb(stem + ".glb")
        if len(self.j["meshes"]) != 1 or len(self.j["meshes"][0]["primitives"]) != 1:
            sys.exit("this isn't a model of one piece")
        self.prim = self.j["meshes"][0]["primitives"][0]
        get = lambda k: accessor(self.j, self.b, self.prim["attributes"][k])
        self.P, self.N, self.U = (get(k).astype(float) for k in ("POSITION", "NORMAL", "TEXCOORD_0"))
        self.J, self.W = get("JOINTS_0"), get("WEIGHTS_0")
        self.F = accessor(self.j, self.b, self.prim["indices"]).astype(int).reshape(-1, 3)
        self.lines = open(stem + ".morph").read().split("\n")
        self.shapes = {}
        for line in self.lines:
            w = line.split()
            if w and w[0] == "morph":
                v = np.array(w[2:], float).reshape(-1, 4)
                d = np.zeros_like(self.P)
                d[v[:, 0].astype(int)] = v[:, 1:]
                self.shapes[w[1]] = d
        size = np.fromfile(stem + ".tex", "<u4", 2)
        self.sheet = np.fromfile(stem + ".tex", "u1", offset=8).reshape(size[1], size[0], 4)

    def skin(self):
        """The triangles of the piece that moves most with the face's shapes, and every vertex' normal on
        it by the surface (the model's own shade the face flatter than it is)."""
        weld = np.unique(np.round(self.P / 1e-5).astype(np.int64), axis=0, return_inverse=True)[1].reshape(-1)
        piece = components(weld[self.F], weld.max() + 1)[weld]
        moves = np.any([np.abs(d).max(1) > 1e-4 for d in self.shapes.values()], axis=0)
        names, n = np.unique(piece[moves], return_counts=True)
        F = self.F[piece[self.F[:, 0]] == names[n.argmax()]]
        # (Where lids and eyeballs share points they are one piece; an eyeball goes on behind the cheek.)
        F = F[~(zone(*self.U[F].mean(1).T) == 2)]
        fn = np.cross(self.P[F[:, 1]] - self.P[F[:, 0]], self.P[F[:, 2]] - self.P[F[:, 0]])
        at = np.zeros((weld.max() + 1, 3))
        for k in range(3):
            np.add.at(at, weld[F[:, k]], fn)
        out = unit(at)[weld]
        return F, out if (out * self.N)[F].sum() > 0 else -out

    def irises(self):
        """Middle and width of both, by the shape that shrinks them."""
        v = np.abs(self.shapes["iris_small"]).max(1) > 1e-4
        for side in (1, -1):
            X = self.P[v & (self.P[:, 0] * side > 0)]
            lo, hi = X.min(0), X.max(0)
            yield side, (lo + hi) / 2, hi[0] - lo[0]


# ---- drawing on the cheek ----------------------------------------------------------------------------


def crossed(poly, a, b, way):
    """A convex outline (rows of numbers, place on the plane first), cut off at the line a-b."""
    side = way * ((b[0] - a[0]) * (poly[:, 1] - a[1]) - (b[1] - a[1]) * (poly[:, 0] - a[0]))
    out = []
    for i in range(len(poly)):
        p, q, s, t = poly[i - 1], poly[i], side[i - 1], side[i]
        if (s >= 0) != (t >= 0):
            out.append(p + (q - p) * s / (s - t))
        if t >= 0:
            out.append(q)
    return np.array(out).reshape(-1, poly.shape[1])


def area(p):
    """Of an outline; negative if it runs clockwise."""
    x, y = p[:, 0], p[:, 1]
    return 0.5 * (x * np.roll(y, -1) - y * np.roll(x, -1)).sum()


def shared(J, W):
    """The four strongest joints of points between three vertices, from the vertices' joints and shares."""
    joints, col = np.unique(J, return_inverse=True)
    n = len(J)
    every = np.zeros((n, max(len(joints), 4)))
    np.add.at(every, (np.repeat(np.arange(n), J[0].size), col.reshape(-1)), W.reshape(-1))
    k = np.argsort(-every, axis=1, kind="stable")[:, :4]
    w = np.take_along_axis(every, k, 1)
    j = np.append(joints, [0] * 4)[k]
    j[w == 0] = 0
    return j, w / w.sum(1, keepdims=True)


class Cheek:
    """The plane on one cheek, and the skin's triangles seen along its normal."""

    def __init__(self, m, F, normal, side, iris, width):
        self.m, self.unit = m, width / IRIS
        aim = iris[:2] + np.array([side * PLACE[0], -PLACE[1]]) * self.unit
        k, l = self.hit(m.P[F][:, :, :2], aim)
        front = (m.P[F[k]][:, :, 2] * l).sum(1).argmax()
        self.at = l[front] @ m.P[F[k[front]]]
        near = np.linalg.norm(m.P[F].mean(1) - self.at, axis=1)
        self.n = unit(normal[F[near < 14 * self.unit]].sum((0, 1)))
        self.right = unit(np.cross([0, 1, 0], self.n)) * side
        self.up = np.cross(self.n, self.right) * side
        self.F = F[(near < 60 * self.unit) & ((normal[F] @ self.n).min(1) > 0.1)]
        self.normal = normal
        self.flat = np.stack([(m.P[self.F] - self.at) @ self.right, (m.P[self.F] - self.at) @ self.up], 2) / self.unit
        self.points, self.tris = [], []

    @staticmethod
    def hit(T, p):
        """Triangles of the plane that hold a point, and its shares of their corners."""
        a, b, c = T[:, 0], T[:, 1], T[:, 2]
        cross = lambda u, v: u[..., 0] * v[..., 1] - u[..., 1] * v[..., 0]
        d = cross(b - a, c - a)
        d = np.where(np.abs(d) < 1e-15, 1e-15, d)
        l1, l2 = cross(p - a, c - a) / d, cross(b - a, p - a) / d
        k = np.flatnonzero((l1 >= 0) & (l2 >= 0) & (l1 + l2 <= 1))
        return k, np.stack([1 - l1 - l2, l1, l2], 1)[k]

    def draw(self, poly):
        """Lays a convex outline on the skin: rows of place (2), depth, height, texture place (2)."""
        seen = 0
        lo, hi = poly[:, :2].min(0), poly[:, :2].max(0)
        for t in np.flatnonzero((self.flat.max(1) > lo).all(1) & (self.flat.min(1) < hi).all(1)):
            a, b, c = self.flat[t]
            way = np.sign(area(self.flat[t]))
            p = poly if way else poly[:0]
            for x, y in ((a, b), (b, c), (c, a)):
                if len(p):
                    p = crossed(p, x, y, way)
            if len(p) < 3 or abs(area(p)) < 1e-4:
                continue
            seen += area(p)
            first = len(self.points)
            M = np.linalg.inv(np.stack([np.r_[a, 1], np.r_[b, 1], np.r_[c, 1]], 1))
            for q in p:
                self.points.append((t, np.clip(M @ [q[0], q[1], 1], 0, 1), q[2:]))
            turn = 1 if area(p) * way > 0 else -1
            for i in range(1, len(p) - 1):
                self.tris.append([first, first + i, first + i + 1][::turn])
        if abs(seen / area(poly) - 1) > 0.01:
            sys.exit("the cheek has a hole or a fold under the marks")

    def result(self):
        """New vertices (places at rest, way out, all shapes) and triangles, without doubles."""
        T = self.F[[p[0] for p in self.points]]
        L = np.array([p[1] for p in self.points])
        L /= L.sum(1, keepdims=True)
        extra = np.array([p[2] for p in self.points])
        mix = lambda a: np.einsum("vk,vkd->vd", L, a[T])
        n = unit(mix(self.normal))
        deep, high = extra[:, :1] * self.unit, extra[:, 1:2] * self.unit
        P = mix(self.m.P) - n * deep
        J, W = shared(self.m.J[T], self.m.W[T] * L[..., None])
        key = np.round(np.c_[P / 1e-6, extra[:, 1:] * 1e5]).astype(np.int64)
        _, keep, new = np.unique(key, axis=0, return_index=True, return_inverse=True)
        F = new.reshape(-1)[np.array(self.tris)]
        F = F[(F[:, 0] != F[:, 1]) & (F[:, 1] != F[:, 2]) & (F[:, 2] != F[:, 0])]
        return {
            "P": P[keep], "N": unit(mix(self.m.N))[keep], "U": extra[keep, 2:], "J": J[keep], "W": W[keep],
            "blush": (n * (deep + high))[keep], "shapes": {k: mix(d)[keep] for k, d in self.m.shapes.items()}, "F": F,
        }


def flush(cheek, picture):
    """An oval in rings; `picture`: middle and half width of its picture in the sheet."""
    turn = np.linspace(0, 2 * np.pi, STEPS, endpoint=False)
    ring = np.stack([np.cos(turn), np.sin(turn)], 1)
    row = lambda r, q, depth: np.r_[ring[q % STEPS] * r * FLUSH, depth, picture[0] + ring[q % STEPS] * r * picture[1]]
    inner = 0.8
    cheek.draw(np.array([row(inner, q, FLUSH_MIDDLE) for q in range(STEPS)]))
    for q in range(STEPS):
        cheek.draw(np.array([row(inner, q, FLUSH_MIDDLE), row(1, q, FLUSH_RIM), row(1, q + 1, FLUSH_RIM), row(inner, q + 1, FLUSH_MIDDLE)]))


def strokes(cheek, colour):
    """Slanted strokes with pointed ends, each in two halves along its middle."""
    a = np.radians(SLANT)
    along, across = np.array([np.sin(a), np.cos(a)]), np.array([np.cos(a), -np.sin(a)])
    s = np.sin(np.linspace(-np.pi / 2, np.pi / 2, 9))
    wide = np.clip(1 - s**2, 0, 1) ** 0.7 * THICK / 2
    for x, y, length in STROKES:
        mid = np.array([x, y]) + along * s[:, None] * length / 2
        e = np.abs(s)[:, None] ** 2
        spine = np.c_[mid, STROKE_MIDDLE + (np.array(STROKE_END) - STROKE_MIDDLE) * e]
        for way in (1, -1):
            edge = np.c_[mid + across * way * wide[:, None], STROKE_RIM + (np.array(STROKE_END) - STROKE_RIM) * e]
            for i in range(len(s) - 1):
                quad = [spine[i], edge[i], edge[i + 1], spine[i + 1]]
                quad = quad[1:] if i == 0 else quad[:2] + quad[3:] if i == len(s) - 2 else quad
                cheek.draw(np.c_[np.array(quad), np.tile(colour, (len(quad), 1))])


# ---- the texture sheet -------------------------------------------------------------------------------


def zone(u, v):
    """The mod divides a head by places in the sheet (`native_mesh.rs`): eyes, face, the rest."""
    return np.where((u > 0.78) & (u < 0.98) & (v > 0.5) & (v < 0.75), 2, np.where((u > 0.5) & (u < 0.76) & (v > 0.5), 1, 0))


def find_room(m, w, h, near):
    """The corner of w x h texels of one colour that no triangle uses, with as much again round them as
    keeps smaller copies of the sheet from mixing them with others; in the zone of the place `near` (0 to
    1) and as close to it as there is."""
    w, h = w + 2 * MARGIN, h + 2 * MARGIN
    H, W = m.sheet.shape[:2]
    im = Image.new("1", (W, H))
    draw = ImageDraw.Draw(im)
    for t in (m.U[m.F] * [W, H]).reshape(-1, 6).tolist():
        draw.polygon(t, fill=1, outline=1)
    step = 16
    bad = np.array(im)
    px = m.sheet[..., :3].astype(np.int16)
    bad[:, 1:] |= (px[:, 1:] != px[:, :-1]).any(2)
    bad[1:] |= (px[1:] != px[:-1]).any(2)
    total = np.zeros((H + 1, W + 1), np.int64)
    total[1:, 1:] = bad.cumsum(0).cumsum(1)
    y, x = np.mgrid[0 : H - h + 1 : step, 0 : W - w + 1 : step]
    free = total[y + h, x + w] - total[y, x + w] - total[y + h, x] + total[y, x] == 0
    for a in (0, w):
        for b in (0, h):
            free &= zone((x + a) / W, (y + b) / H) == zone(*near)
    if not free.any():
        sys.exit("no room in the texture sheet for the blush's colours")
    far = np.hypot(x + w / 2 - near[0] * W, y + h / 2 - near[1] * H)
    far[~free] = np.inf
    k = far.argmin()
    return x.flat[k] + MARGIN, y.flat[k] + MARGIN


def colours(m, skin, near):
    """Paints both colours into the sheet; gives the flush's picture (middle, half width) and the place
    of the strokes' colour."""
    w, h = PICTURE + SWATCH + 3 * MARGIN, PICTURE + 2 * MARGIN
    H, W = m.sheet.shape[:2]
    x, y = find_room(m, w, h, near)
    block = np.tile(np.array(skin, float), (h, w, 1))
    c = np.arange(PICTURE) + 0.5 - PICTURE / 2
    r = np.hypot(c[None], c[:, None]) / (PICTURE / 2 - 2)
    share = smooth(1 - r)[..., None]
    block[MARGIN : MARGIN + PICTURE, MARGIN : MARGIN + PICTURE] += share * (np.array(FLUSH_COLOUR) - skin)
    sx, sy = 2 * MARGIN + PICTURE, (h - SWATCH) // 2
    block[sy : sy + SWATCH, sx : sx + SWATCH] = STROKE_COLOUR
    m.sheet[y : y + h, x : x + w, :3] = np.clip(block + 0.5, 0, 255).astype("u1")
    size = np.array([W, H])
    picture = (np.array([x, y]) + MARGIN + PICTURE / 2) / size, (PICTURE / 2) / size
    print(f"colours: {w} x {h} texels at {x}, {y}")
    return picture, (np.array([x + sx, y + sy]) + SWATCH / 2) / size, (x, y, w, h)


# ---- files -------------------------------------------------------------------------------------------


def write_glb(path, m, arrays, spot):
    """The model with new vertex arrays; all else goes over as it is. The preview picture inside gets
    the new colours too."""
    j = json.loads(json.dumps(m.j))
    prim = j["meshes"][0]["primitives"][0]
    at = {prim["attributes"][k]: v for k, v in arrays.items() if k != "indices"}
    at[prim["indices"]] = arrays["indices"].reshape(-1, 1)
    out, views = bytearray(), []

    def view(data, old):
        while len(out) % 4:
            out.append(0)
        views.append({"buffer": 0, "byteOffset": len(out), "byteLength": len(data), **({"target": old["target"]} if "target" in old else {})})
        out.extend(data)
        return len(views) - 1

    for i, a in enumerate(j["accessors"]):
        old = m.j["bufferViews"][a["bufferView"]]
        v = at.get(i, accessor(m.j, m.b, i))
        if a["componentType"] == 5123 and v.max() > 65535:
            sys.exit("too many vertices for this model's triangle list")
        v = np.ascontiguousarray(v, GLB[a["componentType"]])
        if i in at:
            a["count"] = v.size // WIDTH[a["type"]]
            if "min" in a:
                a["min"], a["max"] = v.min(0).tolist(), v.max(0).tolist()
        a.pop("byteOffset", None)
        a["bufferView"] = view(v.tobytes(), old)
    for im in j.get("images", []):
        old = m.j["bufferViews"][im["bufferView"]]
        data = m.b[old.get("byteOffset", 0) :][: old["byteLength"]]
        pic = Image.open(io.BytesIO(data)).convert("RGB")
        f = m.sheet.shape[1] / pic.width
        x, y, w, h = spot
        part = Image.fromarray(m.sheet[y : y + h, x : x + w, :3]).resize((round(w / f), round(h / f)), Image.BOX)
        pic.paste(part, (round(x / f), round(y / f)))
        png = io.BytesIO()
        pic.save(png, "PNG")
        im["bufferView"], im["mimeType"] = view(png.getvalue(), old), "image/png"
    while len(out) % 4:
        out.append(0)
    j["bufferViews"], j["buffers"] = views, [{"byteLength": len(out)}]
    text = json.dumps(j, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 4)
    with open(path, "wb") as f:
        f.write(struct.pack("<III", 0x46546C67, 2, 28 + len(text) + len(out)))
        f.write(struct.pack("<II", len(text), 0x4E4F534A) + text)
        f.write(struct.pack("<II", len(out), 0x004E4942) + bytes(out))


def entries(d, first):
    return "".join(f" {i + first} {x[0]:.5f} {x[1]:.5f} {x[2]:.5f}" for i, x in enumerate(d) if np.abs(x).max() > 1e-5)


def write_morph(path, m, new, first):
    out, last = [], max(i for i, l in enumerate(m.lines) if l.startswith("morph "))
    for i, line in enumerate(m.lines):
        w = line.split(maxsplit=2)
        if w and w[0] == "morph":
            line = line.rstrip() + entries(new["shapes"][w[1]], first)
        out.append(line)
        if i == last:
            out.append("morph blush" + entries(new["blush"], first))
    with open(path, "w") as f:
        f.write("\n".join(out))


# ---- measuring ---------------------------------------------------------------------------------------


def over_skin(X, T):
    """How far points are over a surface of triangles (below it: negative), by the nearest place on it."""
    a, b, c = T[:, 0], T[:, 1], T[:, 2]
    n = np.cross(b - a, c - a)
    n = n / np.maximum(np.linalg.norm(n, axis=1, keepdims=True), 1e-15)
    out = np.zeros(len(X))
    for i, x in enumerate(X):
        h = ((x - a) * n).sum(1)
        q = x - h[:, None] * n
        inside = np.ones(len(T), bool)
        best = np.full(len(T), np.inf)
        for p, r in ((a, b), (b, c), (c, a)):
            e = r - p
            inside &= (np.cross(e, q - p) * n).sum(1) >= -1e-12
            t = np.clip(((x - p) * e).sum(1) / np.maximum((e * e).sum(1), 1e-18), 0, 1)
            best = np.minimum(best, np.linalg.norm(x - p - t[:, None] * e, axis=1))
        far = np.where(inside, np.abs(h), best)
        near = far < far.min() + 1e-7
        k = np.flatnonzero(near)[np.abs(h[near]).argmax()]
        out[i] = np.sign(h[k]) * far[k]
    return out


def check(src, dst, count):
    """Reads the written files back: what must not have changed, and where the marks are."""
    a, b = Face(src), Face(dst)
    n, f = len(a.P), len(a.F)
    for k in ("P", "N", "U", "J", "W"):
        if not np.array_equal(getattr(a, k), getattr(b, k)[:n]):
            sys.exit(f"the written model is broken: {k} of old vertices")
    if not np.array_equal(a.F, b.F[:f]) or b.F[f:].min() < n or b.F.max() >= len(b.P) or len(b.P) != n + count:
        sys.exit("the written model is broken: triangles")
    if any(not np.array_equal(d, b.shapes[k][:n]) for k, d in a.shapes.items()) or b.shapes["blush"][:n].any():
        sys.exit("the written model is broken: face shapes")
    head = [a.j["nodes"][k]["name"] for k in a.j["skins"][0]["joints"]].index("Head")
    if ((b.W * (b.J == head)).sum(1)[n:] < 0.95).any():
        sys.exit("the skin under the marks doesn't hang on the head")
    F, normal = a.skin()
    new = np.arange(n, len(b.P))
    close = np.linalg.norm(b.P[F].mean(1)[:, None] - b.P[new][None, ::9], axis=2).min(1) < 0.03
    F = F[close]
    way = np.sign((np.cross(b.P[F[:, 1]] - b.P[F[:, 0]], b.P[F[:, 2]] - b.P[F[:, 0]]) * normal[F[:, 0]]).sum())
    mixes = {"at rest": ()} | {k: (k,) for k in a.shapes} | {"smiling eyes and mouth": ("eye_smile_l", "eye_smile_r", "smile")}
    low, high = {}, {}
    for name, parts in mixes.items():
        if name != "at rest" and not any(b.shapes[p][F].any() for p in parts):
            low[name], high[name] = low["at rest"], high["at rest"]
            continue
        P = b.P + sum((b.shapes[p] for p in parts), np.zeros_like(b.P))
        low[name] = (over_skin(P[new], P[F]) * way).max() * 1000
        Q = P + b.shapes["blush"]
        high[name] = (over_skin(Q[new], Q[F]) * way).min() * 1000
    deep, out = max(low, key=low.get), min(high, key=high.get)
    print(f"without blush every point of the marks is under the skin: by {-low['at rest']:.2f} mm or more at rest, "
          f"{-low[deep]:.2f} mm in the worst of {len(mixes)} faces ({deep})")
    print(f"with it they are out by {high['at rest']:.2f} mm or more, {high[out]:.2f} mm in the worst ({out})")
    if low[deep] > -0.1 or high[out] < 0.1:
        sys.exit("the marks cross the skin")


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    src, dst = (p[:-4] if p.endswith(".glb") else p for p in sys.argv[1:])
    if os.path.abspath(src) == os.path.abspath(dst):
        sys.exit("write to another place than the model's own")
    m = Face(src)
    if "blush" in m.shapes:
        sys.exit("this model has a blush already")
    F, normal = m.skin()
    cheeks = [Cheek(m, F, normal, *eye) for eye in m.irises()]
    k = np.concatenate([c.F[((c.flat.max(1) > -np.array(FLUSH)) & (c.flat.min(1) < FLUSH)).all(1)] for c in cheeks])
    texel = lambda uv: m.sheet[tuple((uv[::-1] * m.sheet.shape[:2]).astype(int))][:3]
    found = np.array([texel(m.U[t].mean(0)) for t in k], float)
    skin = np.median(found, axis=0)
    if np.abs(found - skin).max() > 6:
        print("the cheeks are not of one colour: the flush may show an edge")
    picture, colour, spot = colours(m, skin, m.U[k].mean((0, 1)))
    parts = []
    for c in cheeks:
        flush(c, picture)
        strokes(c, colour)
        parts.append(c.result())
    first = np.cumsum([len(m.P)] + [len(p["P"]) for p in parts])
    new = {k: np.concatenate([p[k] for p in parts]) for k in ("P", "N", "U", "J", "W", "blush")}
    new["shapes"] = {k: np.concatenate([p["shapes"][k] for p in parts]) for k in m.shapes}
    G = np.concatenate([p["F"] + a for p, a in zip(parts, first)])
    os.makedirs(os.path.dirname(os.path.abspath(dst)), exist_ok=True)
    names = {"POSITION": "P", "NORMAL": "N", "TEXCOORD_0": "U", "JOINTS_0": "J", "WEIGHTS_0": "W"}
    arrays = {k: np.concatenate([getattr(m, v), new[v]]) for k, v in names.items()}
    write_glb(dst + ".glb", m, {**arrays, "indices": np.concatenate([m.F, G])}, spot)
    write_morph(dst + ".morph", m, new, len(m.P))
    with open(dst + ".tex", "wb") as f:
        f.write(struct.pack("<II", m.sheet.shape[1], m.sheet.shape[0]))
        m.sheet.tofile(f)
    print(f"{dst}: {len(new['P'])} vertices and {len(G)} triangles more")
    check(src, dst, len(new["P"]))


if __name__ == "__main__":
    main()
