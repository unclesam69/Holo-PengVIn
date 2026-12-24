#!/usr/bin/env python3
"""Add physics joints (hair, tail, ears, pouch) to a finished Holo model and repair its normals.

    python3 tools/phys_rig.py models/HoloFlow OUT/HoloPhys [--no-normals] [--test]

Reads HoloFlow.glb (and copies its .tex and .morph) and writes OUT.glb, OUT.tex and OUT.morph.
Positions, uvs, triangles, vertex order and the 51 body joints stay as they are. Only the skin
weights of hair, tail, ears and pouch change, some normals, and joints are added:

    phys_<kind>_<name>_<k>    k = 0, 1, 2 ... from the root, each at a chain point
    phys_<kind>_<name>_end    the last point, without weight

Segment k runs from joint k to the next one. Joint 0 hangs off a body joint (Head, Hips, Spine3),
and the vertices near it fade into that joint, so roots don't move.

How the weights are made: a lock of hair is a connected piece of the mesh and gets one place on
the row of chains around the head (between two neighbouring chains, both weigh in). Along the chain
every vertex blends two neighbouring segments with a smoothstep, which keeps the bent curve's
direction continuous. That is at most 2 chains x 2 segments, the engine's 4 influences. The thick
tail is one chain and blends three segments.

--test bends every chain hard and prints edge stretch and gaps between pieces.
"""
import json
import shutil
import struct
import sys

import numpy as np

# Vertex ranges of the original model's materials (tools/full_detail.py keeps this order; the
# vertices it adds follow at the end and are found through the triangles they share).
RANGES = {
    "face": (0, 2285), "dress": (2285, 4742), "legs": (4742, 5006), "necklace": (5006, 5426),
    "hands": (5426, 7068), "inner": (7068, 7456), "side": (7456, 8041), "bang2": (8041, 8054),
    "front": (8054, 8934), "bang": (8934, 9500), "ears": (9500, 10077), "back": (10077, 11496),
    "mouth": (11496, 11540), "tail": (11540, 12945),
}
HAIR = ("inner", "side", "bang", "front", "back")
ORIGINAL = 12945
GLB = {5121: "u1", 5123: "<u2", 5125: "<u4", 5126: "<f4"}
WIDTH = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}


# ---- glb -------------------------------------------------------------------------------------------


def read_glb(path):
    d = open(path, "rb").read()
    n = struct.unpack_from("<I", d, 12)[0]
    j = json.loads(d[20 : 20 + n])
    return j, d[28 + n :]


def accessor(j, b, i):
    a = j["accessors"][i]
    v = j["bufferViews"][a["bufferView"]]
    w = WIDTH[a["type"]]
    r = np.frombuffer(b, GLB[a["componentType"]], a["count"] * w, v.get("byteOffset", 0) + a.get("byteOffset", 0))
    return r.reshape(-1, w) if w > 1 else r


class Model:
    def __init__(self, path):
        self.j, self.b = read_glb(path)
        p = self.j["meshes"][0]["primitives"][0]
        get = lambda k: accessor(self.j, self.b, p["attributes"][k])
        self.P = get("POSITION").astype(float)
        self.N = get("NORMAL").astype(float)
        self.U = get("TEXCOORD_0")
        self.F = accessor(self.j, self.b, p["indices"]).astype(int).reshape(-1, 3)
        skin = self.j["skins"][0]
        self.names = [self.j["nodes"][k]["name"] for k in skin["joints"]]
        self.W = np.zeros((len(self.P), len(self.names)))
        self.JW = get("JOINTS_0").astype(int), get("WEIGHTS_0").astype(float)
        np.add.at(self.W, (np.arange(len(self.P))[:, None], self.JW[0]), self.JW[1])
        self.W0 = self.W.copy()
        ibm = accessor(self.j, self.b, skin["inverseBindMatrices"]).reshape(-1, 4, 4)
        self.pivot = np.array([np.linalg.inv(m.T)[:3, 3] for m in ibm])
        self.piece = components(self.F, len(self.P))
        self.part = np.empty(len(self.P), dtype=object)
        for name, (a, z) in RANGES.items():
            self.part[(self.piece >= a) & (self.piece < z)] = "bang" if name == "bang2" else name
        if len(self.P) < ORIGINAL or any(x is None for x in self.part):
            sys.exit("this isn't a model of the HoloFlow series (vertex layout)")
        own = self.part[self.F]
        if not (own == own[:, :1]).all():
            sys.exit("a triangle joins two parts of the model")

    def is_part(self, *names):
        return np.isin(self.part.astype(str), names)

    def skin_names(self, chains):
        """The written file's joint list: the body's, then every chain with its _end."""
        return self.names + [n for c in chains for n in c.joint_names() + [c.end_name()]]

    def write(self, path, chains):
        """The mesh with today's arrays and the chains' joints; unused old data is left out."""
        j = json.loads(json.dumps(self.j))
        prim = j["meshes"][0]["primitives"][0]
        out, views, accs = bytearray(), [], []

        def add(data, target=None):
            while len(out) % 4:
                out.append(0)
            v = {"buffer": 0, "byteOffset": len(out), "byteLength": len(data)}
            if target:
                v["target"] = target
            views.append(v)
            out.extend(data)
            return len(views) - 1

        def acc(a, dt, comp, typ, target=None, **more):
            a = np.ascontiguousarray(a, dtype=dt)
            view = add(a.tobytes(), target)
            accs.append({"bufferView": view, "componentType": comp, "count": a.size // WIDTH[typ], "type": typ, **more})
            return len(accs) - 1

        for im in j.get("images", []):
            v = self.j["bufferViews"][im["bufferView"]]
            im["bufferView"] = add(self.b[v.get("byteOffset", 0) : v.get("byteOffset", 0) + v["byteLength"]])
        js, ws = top4(self.W)
        # Columns of W to places in the skin's joint list, where each chain's _end joint sits between.
        cols, listed = self.names + [n for c in chains for n in c.joint_names()], self.skin_names(chains)
        js = np.array([listed.index(n) for n in cols])[js]
        js[ws == 0] = 0
        n0 = len(self.names)  # whatever wasn't touched keeps its very numbers
        same = (self.W[:, :n0] == self.W0).all(1) & ~self.W[:, n0:].any(1)
        js[same], ws[same] = self.JW[0][same], self.JW[1][same]
        P = self.P.astype("<f4")
        prim["attributes"] = {
            "POSITION": acc(P, "<f4", 5126, "VEC3", 34962, min=P.min(0).tolist(), max=P.max(0).tolist()),
            "NORMAL": acc(self.N, "<f4", 5126, "VEC3", 34962),
            "TEXCOORD_0": acc(self.U, "<f4", 5126, "VEC2", 34962),
            "JOINTS_0": acc(js, "<u2", 5123, "VEC4", 34962),
            "WEIGHTS_0": acc(ws, "<f4", 5126, "VEC4", 34962),
        }
        prim["indices"] = acc(self.F.reshape(-1), "<u2", 5123, "SCALAR", 34963)
        skin, nodes = j["skins"][0], j["nodes"]
        at = {n: skin["joints"][k] for k, n in enumerate(self.names)}
        place = dict(zip(self.names, self.pivot))
        for c in chains:
            up = c.parent
            for name, p in zip(c.joint_names() + [c.end_name()], c.pts):
                nodes.append({"name": name, "translation": (p - place[up]).tolist()})
                k = len(nodes) - 1
                nodes[at[up]].setdefault("children", []).append(k)
                at[name], place[name] = k, p
                skin["joints"].append(k)
                up = name
        order = {k: n for n, k in at.items()}
        ibm = np.zeros((len(skin["joints"]), 4, 4))
        old = accessor(self.j, self.b, self.j["skins"][0]["inverseBindMatrices"]).reshape(-1, 4, 4)
        ibm[: len(old)] = old
        for i, k in enumerate(skin["joints"][len(old) :], len(old)):
            m = np.eye(4)
            m[3, :3] = -place[order[k]]  # stored by columns
            ibm[i] = m
        skin["inverseBindMatrices"] = acc(ibm.reshape(-1, 16), "<f4", 5126, "MAT4")
        j["accessors"], j["bufferViews"] = accs, views
        while len(out) % 4:
            out.append(0)
        j["buffers"] = [{"byteLength": len(out)}]
        text = json.dumps(j, separators=(",", ":")).encode()
        text += b" " * (-len(text) % 4)
        with open(path, "wb") as f:
            f.write(struct.pack("<III", 0x46546C67, 2, 28 + len(text) + len(out)))
            f.write(struct.pack("<II", len(text), 0x4E4F534A) + text)
            f.write(struct.pack("<II", len(out), 0x004E4942) + bytes(out))


def top4(W):
    """The four largest influences, summing to 1."""
    js = np.argsort(-W, axis=1, kind="stable")[:, :4]
    ws = np.take_along_axis(W, js, 1)
    ws[ws < 1e-4] = 0
    js[ws == 0] = 0
    return js, ws / ws.sum(1, keepdims=True)


# ---- geometry --------------------------------------------------------------------------------------


def components(F, n):
    """Connected pieces by shared vertices: every vertex gets its piece's lowest vertex number."""
    p = np.arange(n)
    while True:
        q = p.copy()
        m = q[F].min(1)
        for k in range(3):
            np.minimum.at(q, F[:, k], m)
        q = q[q]
        if (q == p).all():
            return p
        p = q


def smooth(t):
    t = np.clip(t, 0, 1)
    return t * t * (3 - 2 * t)


def unit(v):
    return v / np.maximum(np.linalg.norm(v, axis=-1, keepdims=True), 1e-12)


def sections(X, heights, width):
    """Centre of the points near each height."""
    w = np.exp(-0.5 * ((X[:, 1][None] - heights[:, None]) / width) ** 2) + 1e-30
    c = (w @ X) / w.sum(1, keepdims=True)
    c[:, 1] = heights
    return c


def along(poly):
    return np.r_[0, np.cumsum(np.linalg.norm(np.diff(poly, axis=0), axis=1))]


def resample(poly, n):
    s = along(poly)
    q = np.linspace(0, s[-1], n)
    return np.stack([np.interp(q, s, poly[:, i]) for i in range(3)], 1)


class Chain:
    def __init__(self, kind, name, parent, pts, top=None):
        self.kind, self.name, self.parent, self.pts = kind, name, parent, np.asarray(pts, float)
        self.n = len(self.pts) - 1
        self.seg = along(self.pts)[-1] / self.n
        # Where the fade from the parent joint begins and ends, along the chain.
        self.fade = top if top is not None else (-0.5 * self.seg, 0.5 * self.seg)
        self.wide = False  # blend three segments instead of two (thick chains with room for it)

    def joint_names(self):
        return [f"phys_{self.kind}_{self.name}_{k}" for k in range(self.n)]

    def end_name(self):
        return f"phys_{self.kind}_{self.name}_end"

    def weights(self, s):
        """Columns: parent joint, segment 0, 1, ... for places `s` along the chain."""
        a, z = self.fade
        f = [np.ones_like(s), smooth((s - a) / (z - a))]
        for k in range(1, self.n):
            x = np.clip(s / self.seg - k, -1, 1)
            step = np.where(x < 0, 0.5 * (1 + x) ** 2, 1 - 0.5 * (1 - x) ** 2) if self.wide else smooth(x + 0.5)
            f.append(step * f[1])
        f.append(np.zeros_like(s))
        return np.stack([f[k] - f[k + 1] for k in range(self.n + 1)], 1)

    def by_height(self, y):
        """Place along the chain at height `y` (the hair hangs, so height never turns back)."""
        s, h = along(self.pts), self.pts[:, 1]
        t = np.interp(-y, -h, s)
        return np.where(y > h[0], h[0] - y, np.where(y < h[-1], s[-1] + h[-1] - y, t))


def put(m, col, sel, chain, s, share):
    """Adds `share` of the chain's weights to the vertices `sel`."""
    w = chain.weights(s) * share[:, None]
    m.W[sel, m.names.index(chain.parent)] += w[:, 0]
    for k in range(chain.n):
        m.W[sel, col[chain.name] + k] += w[:, k + 1]


# ---- chains ----------------------------------------------------------------------------------------


def lock_list(m, part):
    v = np.flatnonzero(m.is_part(part))
    return [v[m.piece[v] == p] for p in np.unique(m.piece[v])]


def hanging(m, name, locks, root, count):
    """A chain down the middle of some locks, from height `root` to their tips."""
    tips = np.array([m.P[v][m.P[v][:, 1].argmin()] for v in locks])
    tip = tips.mean(0)
    line = np.mean([sections(m.P[v], np.maximum(np.linspace(root, tip[1], 60), m.P[v][:, 1].min() + 0.01), 0.02) for v in locks], 0)
    line[:, 1] = np.linspace(root, tip[1], 60)
    line[-1] = 0.5 * line[-1] + 0.5 * tip
    for _ in range(30):  # iron out the steps between slices
        line[1:-1] = (line[:-2] + 2 * line[1:-1] + line[2:]) / 4
    return Chain("hair", name, "Head", resample(line, count + 1))


def build_hair(m):
    chains, plan = [], []  # plan: (vertices, first chain, second chain, share of the second)
    mid = lambda v, h: m.P[v][np.argsort(abs(m.P[v][:, 1] - h))[:12]].mean(0)

    # The sheet over the back: nine chains for eighteen locks, and one at each side of the head.
    # Position u on this row: 0 left side, 1..9 back, 10 right side.
    back = sorted(lock_list(m, "back"), key=lambda v: mid(v, 1.3)[0])
    side = lock_list(m, "side")
    left = sorted((v for v in side if m.P[v][:, 0].mean() < 0), key=lambda v: -mid(v, 1.6)[2])
    right = sorted((v for v in side if m.P[v][:, 0].mean() > 0), key=lambda v: -mid(v, 1.6)[2])
    assert len(back) == 18 and len(left) == len(right) == 4
    names = ["backL4", "backL3", "backL2", "backL1", "back0", "backR1", "backR2", "backR3", "backR4"]
    row = [hanging(m, "sideL", left[:3], 1.72, 3)]
    row += [hanging(m, n, back[2 * i : 2 * i + 2], 1.71, 6) for i, n in enumerate(names)]
    row += [hanging(m, "sideR", right[:3], 1.72, 3)]
    chains += row
    SIDE = (0.15, 0.2, 0.35, 0.5)
    ring = [(v, u) for v, u in zip(left, SIDE)]
    ring += [(v, 0.75 + 0.5 * i) for i, v in enumerate(back)]
    ring += [(v, 10 - u) for v, u in zip(right, SIDE)]
    # Near the scalp the locks lie against each other: there the place across the row also follows
    # the vertex inside its lock, so the sheet stays closed. Toward the tips each lock is whole.
    angle = lambda p: np.degrees(np.arctan2(p[:, 0], 0.02 - p[:, 2]))
    levels = np.linspace(1.0, 1.9, 46)
    for v, u in ring:
        X = m.P[v]
        centre = np.interp(X[:, 1], levels, angle(sections(X, np.clip(levels, X[:, 1].min(), None), 0.02)))
        off = np.clip((angle(X) - centre) / 12.0, -1, 1)
        keep = 0.08 + 0.17 * smooth((X[:, 1] - 1.25) / 0.4)
        plan.append((v, row, np.clip(u + off * keep, 0, 10)))

    # Locks in front of the shoulders: an outer and an inner chain on each side.
    front = lock_list(m, "front")
    for tag, sign in (("L", -1), ("R", 1)):
        locks = sorted((v for v in front if sign * mid(v, 1.7)[0] > 0), key=lambda v: mid(v, 1.7)[2])
        cut = 2
        pair = [hanging(m, f"frontOut{tag}", locks[:cut], 1.72, 3),
                hanging(m, f"frontIn{tag}", [v for v in locks[cut:] if m.P[v][:, 1].min() < 1.56], 1.72, 3)]
        chains += pair
        for i, v in enumerate(locks):
            plan.append((v, pair, np.full(len(v), (0.0, 0.3, 0.7, 1.0, 1.0)[i])))

    # Fringe: five short chains, every lock placed by where it stands.
    bang = sorted(lock_list(m, "bang"), key=lambda v: m.P[v][:, 0].mean())
    fringe = [hanging(m, n, [v for v in g], 1.815, 1)
              for n, g in zip(("bangL2", "bangL1", "bang0", "bangR1", "bangR2"), (bang[0:3], bang[3:6], bang[6:9], bang[9:12], bang[12:15]))]
    chains += fringe
    at = np.array([c.pts[-1][0] for c in fringe])
    for v in bang:
        x = m.P[v][:, 0]
        u = np.interp(0.7 * mid(v, 1.75)[0] + 0.3 * x, at, np.arange(5.0))
        plan.append((v, fringe, u))
    return chains, plan, row


def build_tail(m):
    """One chain down the middle of the whole tail (its locks lie around one curve)."""
    X = m.P[m.is_part("tail")]
    root, tip = np.array([0, 1.012, -0.070]), np.array([0.031, 0.206, -0.232])
    ax = tip - root
    s = (X - root) @ ax / (ax @ ax)
    q = np.linspace(0.03, 0.97, 25)
    w = np.exp(-0.5 * ((s[None] - q[:, None]) / 0.04) ** 2)
    mid = (w @ X) / w.sum(1, keepdims=True)
    t, pts = np.r_[0, q, 1], np.vstack([root, mid, tip])
    fit = [np.polyfit(t, pts[:, i], 3, w=np.r_[30, np.ones(25), 6]) for i in range(3)]
    line = np.stack([np.polyval(c, np.linspace(0, 1, 400)) for c in fit], 1)
    pts = resample(line, 9)
    seg = along(pts)[-1] / 8
    c = Chain("tail", "main", "Hips", pts, top=(0.0, 0.5 * seg))
    c.wide = True
    return c, line


def ear_chains(m):
    """Two joints an ear, and for every ear vertex its height above the hair it grows out of."""
    out = []
    v = np.flatnonzero(m.is_part("ears"))
    around = np.flatnonzero(m.is_part("front", "side", "bang", "back"))
    for tag, sign in (("L", -1), ("R", 1)):
        e = v[np.sign(m.P[v][:, 0]) == sign]
        X = m.P[e]
        tip = X[X[:, 1].argmax()]
        base = X[np.argsort(X[:, 1])[:20]].mean(0)
        # The hair there is nearly round: a sphere through its outer surface.
        H = m.P[around]
        near = np.linalg.norm(H[:, None] - X[None], axis=2).min(1) < 0.02
        near &= (m.N[around] * (H - [0, 1.74, 0.01])).sum(1) > 0
        A = np.c_[2 * H[near], np.ones(near.sum())]
        q = np.linalg.lstsq(A, (H[near] ** 2).sum(1), rcond=None)[0]
        centre, r = q[:3], np.sqrt(q[3] + q[:3] @ q[:3])
        high = np.linalg.norm(X - centre, axis=1) - r
        line = np.linspace(base, tip, 200)
        root = line[(np.linalg.norm(line - centre, axis=1) >= r + 0.004).argmax()]
        out.append((Chain("ear", tag, "Head", [root, (root + tip) / 2, tip]), e, high))
    return out


def add_rig(m):
    hair, plan, row = build_hair(m)
    tail, line = build_tail(m)
    ears = ear_chains(m)
    neck = np.flatnonzero(m.is_part("necklace"))
    # The bag and its knot: every necklace piece below the cord's end.
    cord = [p for p in np.unique(m.piece[neck]) if m.P[m.piece == p][:, 1].max() > 1.5]
    bag = neck[~np.isin(m.piece[neck], cord)]
    X = m.P[bag]
    knot = X[X[:, 1] > 1.345].mean(0)
    low = X[X[:, 1] < 1.275].mean(0)
    low = knot + (low - knot) * (knot[1] - X[:, 1].min()) / (knot[1] - low[1])
    pouch = Chain("pouch", "bag", "Spine3", [knot, low], top=(0.0, 0.03))
    chains = hair + [tail] + [c for c, _, _ in ears] + [pouch]

    n0 = m.W.shape[1]
    col = {}
    for c in chains:
        col[c.name] = m.W.shape[1]
        m.W = np.hstack([m.W, np.zeros((len(m.P), c.n))])
    m.joint_cols = m.names + [n for c in chains for n in c.joint_names()]

    m.W[m.is_part(*HAIR)] = 0
    for v, cs, u in plan:
        lo = np.clip(np.floor(u).astype(int), 0, len(cs) - 2)
        f = smooth(u - lo)
        y = m.P[v][:, 1]
        for k in np.unique(lo):
            q = lo == k
            put(m, col, v[q], cs[k], cs[k].by_height(y[q]), 1 - f[q])
            put(m, col, v[q], cs[k + 1], cs[k + 1].by_height(y[q]), f[q])
    # The short hair under it, against the neck: it goes part of the way with the chain outside it.
    ang = lambda p: np.arctan2(p[0], 0.02 - p[2])
    head = m.names.index("Head")
    for v in lock_list(m, "inner"):
        X = m.P[v]
        c = min(row, key=lambda c: abs(ang(c.pts[1]) - ang(X[X[:, 1] < 1.62].mean(0))))
        share = 0.6 * smooth((1.70 - X[:, 1]) / 0.11)
        put(m, col, v, c, c.by_height(X[:, 1]), share)
        m.W[v, head] += 1 - share

    v = np.flatnonzero(m.is_part("tail"))
    d = np.linalg.norm(m.P[v][:, None] - line[None, ::4], axis=2)
    s = along(line[::4])[d.argmin(1)]
    m.W[v] = 0
    put(m, col, v, tail, s, np.ones(len(v)))

    for c, e, high in ears:
        ax = (c.pts[-1] - c.pts[0]) / np.linalg.norm(c.pts[-1] - c.pts[0])
        s = (m.P[e] - c.pts[0]) @ ax
        free = smooth((high + 0.004) / 0.028)
        up = smooth(s / c.seg - 0.5)
        m.W[e] = 0
        m.W[e, head] = 1 - free
        m.W[e, col[c.name]] = free * (1 - up)
        m.W[e, col[c.name] + 1] = free * up

    m.W[bag] = 0
    ax = (low - knot) / np.linalg.norm(low - knot)
    put(m, col, bag, pouch, (m.P[bag] - knot) @ ax, np.ones(len(bag)))
    assert abs(m.W.sum(1) - 1).max() < 1e-5
    most = (m.W > 1e-4).sum(1).max()
    assert most <= 4, f"{most} influences"
    assert m.W.shape[1] - n0 == sum(c.n for c in chains)
    return chains


# ---- normals ---------------------------------------------------------------------------------------


def surface_normals(P, F, piece, rounds=0):
    """Angle-weighted normals of each piece by itself (its own uv seams closed), facing the side the
    triangles face. `rounds` of averaging with neighbours that face the same way."""
    key = np.unique(np.c_[piece, np.round(P / 1e-5).astype(np.int64)], axis=0, return_inverse=True)[1].reshape(-1)
    a, b, c = (P[F[:, k]] for k in range(3))
    fn = unit(np.cross(b - a, c - a))
    acc = np.zeros((key.max() + 1, 3))
    for x, y, z, k in ((a, b, c, 0), (b, c, a, 1), (c, a, b, 2)):
        ang = np.arccos(np.clip((unit(y - x) * unit(z - x)).sum(1), -1, 1))
        np.add.at(acc, key[F[:, k]], fn * ang[:, None])
    n = unit(acc)
    E = key[np.r_[F[:, [0, 1]], F[:, [1, 2]], F[:, [2, 0]]]]
    E = np.unique(np.sort(E[E[:, 0] != E[:, 1]], 1), axis=0)
    for _ in range(rounds):
        w = np.clip((n[E[:, 0]] * n[E[:, 1]]).sum(1) - 0.5, 0, None)[:, None]
        s, t = np.zeros_like(n), np.full((len(n), 1), 1e-9)
        for x, y in ((0, 1), (1, 0)):
            np.add.at(s, E[:, x], w * n[E[:, y]])
            np.add.at(t, E[:, x], w)
        n = unit(n + s / t)
    return n[key]


def corner_check(P, N, F, sel):
    """Of the triangles `sel`: share of corners facing away, and share with corners facing both ways."""
    f = F[sel]
    fn = np.cross(P[f[:, 1]] - P[f[:, 0]], P[f[:, 2]] - P[f[:, 0]])
    ok = np.linalg.norm(fn, axis=1) > 1e-10
    d = np.einsum("ijk,ik->ij", unit(N[f[ok]]), unit(fn[ok]))
    return 100 * (d < 0).mean(), 100 * ((d.min(1) < -0.1) & (d.max(1) > 0.1)).mean()


def fix_normals(m):
    """Hair: new normals lock by lock, then flattened a little toward the shape all the locks make
    together, so the hair shades as one head of hair and not as a row of tubes. Other parts: only
    vertices whose normal points away from their own triangles."""
    sel = m.is_part("side", "bang", "front", "back")
    F = m.F[sel[m.F[:, 0]]]
    n = surface_normals(m.P, F, m.piece, 1)
    v = np.flatnonzero(sel)
    X, L = m.P[v], n[v]
    # Outward direction of the common shape: average of the outer faces nearby.
    axis = np.stack([0 * X[:, 0], np.minimum(X[:, 1], 1.74), 0 * X[:, 0] + 0.01], 1)
    out = unit(X - axis)
    side = np.clip((L * out).sum(1), 0, None)
    env = np.zeros_like(X)
    for i in range(0, len(v), 1000):
        d2 = ((X[i : i + 1000, None] - X[None]) ** 2).sum(2)
        w = np.clip(1 - d2 / 0.05**2, 0, None) ** 2 * side[None]
        env[i : i + 1000] = w @ L
    env = unit(env)
    d = (L * env).sum(1, keepdims=True)
    # Flattening fades out at a lock's rims (d turns there), and backs off wherever a triangle's
    # corner would come to face away from the triangle.
    fn = unit(np.cross(m.P[F[:, 1]] - m.P[F[:, 0]], m.P[F[:, 2]] - m.P[F[:, 0]]))
    amount = np.full((len(m.P), 1), 3.0)
    for _ in range(6):
        m.N[v] = unit(L + amount[v] * d * abs(d) * env)
        low = np.ones(len(m.P))
        for k in range(3):
            np.minimum.at(low, F[:, k], (m.N[F[:, k]] * fn).sum(1))
        amount[low < 0.05] *= 0.5
    changed = {"hair": len(v)}

    for part in ("dress", "necklace", "ears", "tail", "legs", "hands"):
        q = m.is_part(part)
        F = m.F[q[m.F[:, 0]]]
        n = surface_normals(m.P, F, m.piece)
        fn = unit(np.cross(m.P[F[:, 1]] - m.P[F[:, 0]], m.P[F[:, 2]] - m.P[F[:, 0]]))
        low = np.ones(len(m.P))
        new = np.ones(len(m.P))
        for k in range(3):
            np.minimum.at(low, F[:, k], (m.N[F[:, k]] * fn).sum(1))
            np.minimum.at(new, F[:, k], (n[F[:, k]] * fn).sum(1))
        bad = q & (low < -0.05) & (new > low + 0.05)
        m.N[bad] = n[bad]
        changed[part] = int(bad.sum())
    return changed


# ---- test ------------------------------------------------------------------------------------------


def turn(axis, deg):
    a = np.asarray(axis, float) / np.linalg.norm(axis)
    K = np.array([[0, -a[2], a[1]], [a[2], 0, -a[0]], [-a[1], a[0], 0]])
    r = np.radians(deg)
    return np.eye(3) + np.sin(r) * K + (1 - np.cos(r)) * K @ K


def bend(m, chains, angles):
    """Skins the mesh with `angles[chain name] = [(axis, degrees) per joint]` (each turn carries the
    rest of the chain). Returns positions and normals."""
    P, N = np.zeros_like(m.P), np.zeros_like(m.P)
    n0 = len(m.names)
    base = m.W[:, :n0].sum(1, keepdims=True)
    P += base * m.P
    N += base * m.N
    c0 = n0
    for c in chains:
        R, p = np.eye(3), c.pts[0].copy()
        for k in range(c.n):
            axis, deg = angles.get(c.name, [((0, 0, 1), 0)] * c.n)[k]
            R = R @ turn(axis, deg)
            w = m.W[:, c0 + k : c0 + k + 1]
            P += w * ((m.P - c.pts[k]) @ R.T + p)
            N += w * (m.N @ R.T)
            p = p + R @ (c.pts[k + 1] - c.pts[k])
        c0 += c.n
    return P, unit(N)


def poses(chains):
    """The test poses: name -> angles."""
    hair = [c for c in chains if c.kind == "hair"]
    # The same wind on all: the angle depends on how far below the scalp a segment's middle is.
    def split(c, total):
        reach = smooth((1.78 - (c.pts[:-1, 1] + c.pts[1:, 1]) / 2) / 0.45)
        return np.diff(np.r_[0, total * reach])

    X, Z = (1, 0, 0), (0, 0, 1)
    throw = lambda ax, t: {c.name: [(ax, a) for a in split(c, t)] for c in hair}
    root = lambda ax, t: {c.name: [(ax, t if k == 0 else 0) for k in range(c.n)] for c in hair if c.name[:4] != "bang"}
    out = {
        "tail S-curve, 25 deg a joint": {"main": [(Z, 25 if k < 4 else -25) for k in range(8)]},
        "tail curl up, 25 deg a joint": {"main": [(X, 25) for k in range(8)]},
        "hair sideways 60": throw(Z, 60),
        "hair forward 60": throw(X, -60),
        "hair back 60": throw(X, 60),
        "hair sideways 60, all at the root": root(Z, 60),
        "hair forward 60, all at the root": root(X, -60),
        "neighbour chains apart (+-10 at the root)": {c.name: [(Z, (10 if i % 2 else -10) if k == 0 else 0) for k in range(c.n)] for i, c in enumerate(hair)},
        "ears 20 a joint": {"L": [(Z, 20)] * 2, "R": [(Z, 20)] * 2},
        "ears 20 a joint, back": {"L": [(X, 20)] * 2, "R": [(X, 20)] * 2},
        "pouch 25": {"bag": [(Z, 25)]},
    }
    return out


def test(m, chains):
    key = np.unique(np.round(m.P, 5), axis=0, return_inverse=True)[1].reshape(-1)
    E = np.unique(np.sort(np.r_[m.F[:, [0, 1]], m.F[:, [1, 2]], m.F[:, [2, 0]]], 1), axis=0)
    rest = np.linalg.norm(m.P[E[:, 0]] - m.P[E[:, 1]], axis=1)
    moved = m.W[:, len(m.names) :].sum(1) > 1e-6
    # Vertices of different pieces that touch (2 mm), one of them moving.
    mv = np.flatnonzero(m.is_part(*HAIR, "tail", "ears", "necklace"))
    ta, tb = [], []
    for i in range(0, len(mv), 800):
        a = mv[i : i + 800]
        d = ((m.P[a][:, None] - m.P[mv][None]) ** 2).sum(2)
        x, y = np.nonzero((d < 0.002**2) & (m.piece[a][:, None] < m.piece[mv][None]))
        ta.append(a[x]), tb.append(mv[y])
    ta, tb = np.concatenate(ta), np.concatenate(tb)
    near = np.linalg.norm(m.P[ta] - m.P[tb], axis=1)
    same = np.flatnonzero(moved)
    first = np.full(key.max() + 1, -1)
    first[key[same]] = same
    print(f"edge length after bending / before (edges over 2 mm); gaps between {len(ta)} touching vertex pairs, mm")
    for name, ang in poses(chains).items():
        P, _ = bend(m, chains, ang)
        shift = np.linalg.norm(P - m.P, axis=1)
        q = (rest > 0.002) & ((shift[E] > 1e-5).any(1))
        r = np.linalg.norm(P[E[q, 0]] - P[E[q, 1]], axis=1) / rest[q]
        g = np.linalg.norm(P[ta] - P[tb], axis=1) - near
        g = g[(shift[ta] > 1e-5) | (shift[tb] > 1e-5)] * 1000
        # Seams: vertices of one piece at one place.
        o = first[key[same]]
        s = np.linalg.norm(P[same] - P[o], axis=1)[m.piece[same] == m.piece[o]].max() * 1000
        print(f"  {name:44s} edges {q.sum():6d} median {np.median(r):.3f} 1% {np.percentile(r, 1):.3f} 99% {np.percentile(r, 99):.3f} worst {r.min():.2f}..{r.max():.2f}"
              + (f" | gaps median {np.median(g):.2f} 99% {np.percentile(g, 99):.1f} worst {g.max():.1f}" if len(g) else "") + f" | seams {s:.3f}")


def check_file(m, chains, path):
    """Reads the written file back: every weight must sit on the joint it was made for."""
    f = Model(path)
    if f.names != m.skin_names(chains):
        sys.exit(f"{path}: wrong joint list")
    W = np.zeros_like(f.W)
    W[:, [f.names.index(n) for n in m.names + [n for c in chains for n in c.joint_names()]]] = m.W
    points = np.vstack([c.pts for c in chains])
    off = abs(f.W - W).max(), abs(f.pivot[len(m.names) :] - points).max()
    if off[0] > 2e-3 or off[1] > 1e-5 or (f.F != m.F).any():
        sys.exit(f"{path}: doesn't hold what was made (weights off by {off[0]:.4f}, joints by {off[1]:.6f} m)")
    print(f"read back: weights within {off[0]:.5f}, joints within {off[1] * 1000:.5f} mm")


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if len(args) != 2:
        sys.exit(__doc__)
    src, dst = (a[:-4] if a.endswith(".glb") else a for a in args)
    if src == dst:
        sys.exit("the output must not replace the input")
    m = Model(src + ".glb")
    before = m.N.copy()
    chains = add_rig(m)
    for parent in ("Head", "Spine3", "Hips"):
        cs = [c for c in chains if c.parent == parent]
        print(f"{parent}: {sum(c.n for c in cs)} weighted joints in {len(cs)} chains")
    for c in chains:
        w = m.W[:, [m.joint_cols.index(n) for n in c.joint_names()]]
        print(f"  {c.kind:5s} {c.name:10s} {c.n} segments of {c.seg * 100:.1f} cm, {(w.sum(1) > 1e-3).sum():5d} vertices, root {np.round(c.pts[0], 3).tolist()} tip {np.round(c.pts[-1], 3).tolist()}")
    if "--no-normals" not in sys.argv:
        print("normals changed:", fix_normals(m))
        turned = np.degrees(np.arccos(np.clip((unit(before) * unit(m.N)).sum(1), -1, 1)))
        print(f"triangles with corners facing both ways / corners facing away; mean turn of the normals")
        for part in dict.fromkeys(m.part):
            sel = m.part[m.F[:, 0]] == part
            (a0, x0), (a1, x1) = corner_check(m.P, before, m.F, sel), corner_check(m.P, m.N, m.F, sel)
            print(f"  {part:9s} {x0:6.2f}% -> {x1:5.2f}%   {a0:5.2f}% -> {a1:5.2f}%   {turned[m.part == part].mean():5.1f} deg")
    m.write(dst + ".glb", chains)
    check_file(m, chains, dst + ".glb")
    for ext in (".tex", ".morph"):
        shutil.copyfile(src + ext, dst + ext)
    print(f"{dst}.glb: {len(m.P)} vertices, {len(m.F)} triangles, {len(m.names)} + {sum(c.n + 1 for c in chains)} joints")
    if "--test" in sys.argv:
        test(m, chains)
    return m, chains


if __name__ == "__main__":
    main()
