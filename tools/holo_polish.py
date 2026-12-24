#!/usr/bin/env python3
"""Make the finished Holo model look right up close: geometry repairs, smoothed uvs, a 4096 atlas.

    python3 tools/holo_polish.py [IN/HoloPhys] [OUT/HoloBest] [--source MMD_FOLDER] [--atlas 4096]

Reads IN.glb and IN.morph (tools/phys_rig.py wrote them) and the original MMD model with its
textures, and writes OUT.glb, OUT.tex and OUT.morph. Without paths: the installed HoloPhys, and
private/models/HoloBest. Vertex count and order, triangles and joints stay as they are, so
the .morph file and the physics joints stay valid; the written files are read
back and compared to be sure.

What it does, and why:

 1. Uvs. The smoothing pass (Loop subdivision in tools/full_detail.py) moved the old vertices but
    left their uvs, so drawn seams ran in zigzags. The subdivision is found again in the triangle
    list and the uvs get the same smoothing inside every uv island.
 2. Belt cords, pouch and trouser cuffs. The release model has cords twice as thick as the
    original's, a crumpled pouch knot and slits at the hem. Their shapes come back from the MMD
    model, bent onto today's body, and go through the same subdivision.
 3. The cords take the shirt's weights and the moved pouch parts those of their height, so nothing
    tears when she moves. All other weights are untouched.
 4. The atlas, from the 4096 sources instead of 1024 quarters, with clean seam lines, painted hair
    and tail in a natural brown and a little warmth on the hands.

The gloss is not in these files: the mod binds a grey surface map (see native_mesh.rs).
"""
import os
import shutil
import struct
import sys

import numpy as np
from PIL import Image

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from phys_rig import ORIGINAL, Model, unit  # noqa: E402

HOME = os.path.expanduser("~")
REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
INSTALLED = HOME + "/.local/share/PengVIn/mods/.pengvin/data/holo-player-skin/mods/models/HoloPhys"
DRIVE = "/run/media/%s/ssd (sata 2)" % os.path.basename(HOME)
SOURCES = (
    DRIVE + "/Spice and Wolf/3D Models/MMD Spice Wolf  VR Holo (Ske7ch)",
    DRIVE + "/Apps/mate engine/MMD Spice Wolf  VR Holo (Ske7ch)",
)

# Pieces of the dress and necklace, by their lowest vertex number (phys_rig.components).
TORSO = (4572, 3722)
CORDS = (3975, 4038, 4145, 4184, 4315, 4349)
POUCH = (5170, 5194, 5218, 5253, 5293, 5317, 5341, 5353, 5394, 5402)
POUCH_BODY = (5170, 5194, 5218, 5253)
# Bands of another colour: hem, collar, knee bands. Their borders are drawn lines.
HEM = (3807, 3789)
TRIM = HEM + (4550, 4720, 3704, 3957)
TRIM += (3055, 3069, 3347, 3361, 3579, 3593, 3603, 3617)
CUFFS = ((2995, 3030), (3287, 3322))


# ---- the original MMD model ------------------------------------------------------------------------


def read_pmx(path):
    """Positions, triangles and materials (name, alpha, triangle count) of a PMX 2.0 file."""
    d = open(path, "rb").read()
    o = 4

    def g(f):
        nonlocal o
        r = struct.unpack_from("<" + f, d, o)
        o += struct.calcsize("<" + f)
        return r

    if d[:4] != b"PMX ":
        sys.exit(f"{path} is not a PMX file")
    g("f")
    head = g(f"{g('B')[0]}B")
    enc, more_uv, sv, st, _, sb = head[:6]

    def text():
        nonlocal o
        n = g("i")[0]
        s = d[o : o + n].decode("utf-16le" if enc == 0 else "utf8", "replace")
        o += n
        return s

    for _ in range(4):
        text()
    P = np.zeros((g("i")[0], 3))
    for i in range(len(P)):
        P[i] = g("8f")[:3]
        o += 16 * more_uv
        kind = g("B")[0]
        o += {0: sb, 1: 2 * sb + 4, 2: 4 * sb + 16, 3: 2 * sb + 40, 4: 4 * sb + 16}[kind] + 4
    n = g("i")[0]
    F = np.frombuffer(d, {1: "u1", 2: "<u2", 4: "<i4"}[sv], n, o).astype(int).reshape(-1, 3)
    o += n * sv
    for _ in range(g("i")[0]):
        text()
    mats = []
    for _ in range(g("i")[0]):
        name, _ = text(), text()
        alpha = g("4f")[3]
        g("4f3fB4ff")
        o += 2 * st + 1
        shared = g("B")[0]
        o += 1 if shared else st
        text()
        mats.append((name, alpha, g("i")[0] // 3))
    return P, F, mats


def original_positions(folder):
    """The MMD position of each of the model's first 12,945 vertices, in glb axes (unfitted)."""
    P, F, mats = read_pmx(os.path.join(folder, "Holo PantsVer (Original Size).pmx"))
    ids, k = [], 0
    for _, alpha, n in mats:
        if alpha:
            ids.append(np.unique(F[k : k + n]))
        k += n
    ids = np.concatenate(ids)
    if len(ids) != ORIGINAL:
        sys.exit("the MMD model does not have the vertices this model was made from")
    return (P[ids] - [0.016, P[:, 1].min(), 0.08]) * [-1, 1, -1] * 0.108


# ---- subdivision -----------------------------------------------------------------------------------


class Loop:
    """The Loop subdivision round hidden in the triangle list, usable on any per-vertex data."""

    def __init__(self, m, parts):
        F, k, rows = m.F, 0, []
        want = m.is_part(*parts)
        a = F[:-3], F[1:-2], F[2:-1], F[3:]
        hit = (a[0][:, 1] == a[1][:, 0]) & (a[1][:, 0] == a[3][:, 0]) & (a[1][:, 2] == a[2][:, 1])
        hit &= (a[2][:, 1] == a[3][:, 1]) & (a[0][:, 2] == a[2][:, 0]) & (a[2][:, 0] == a[3][:, 2])
        while k < len(F):
            if k < len(hit) and hit[k]:
                if want[F[k, 0]]:
                    rows.append((F[k, 0], F[k + 1, 1], F[k + 2, 2], F[k, 1], F[k + 1, 2], F[k, 2]))
                k += 4
            else:
                k += 1
        t = np.array(rows)
        self.old = np.unique(t[:, :3])
        tri = t[:, :3]
        # Edges x-y with the corner opposite, and the vertex sitting on each.
        self.e = np.concatenate([tri[:, [0, 1]], tri[:, [1, 2]], tri[:, [2, 0]]])
        self.opp = np.concatenate([tri[:, 2], tri[:, 0], tri[:, 1]])
        self.mid = np.concatenate([t[:, 3], t[:, 4], t[:, 5]])
        self.tri = tri

    def rules(self, weld, crease=None, keep_rim=False):
        """The smoothing over welded points: `weld` names the point of each vertex.

        Where two uv islands meet and `crease` says so (from the seam's two ends, as vertex numbers),
        the seam is smoothed along itself, as its uvs are. Otherwise it is pulled to whichever side
        has the longer triangles and turns ragged.
        `keep_rim` leaves the open rims alone.
        """
        pts, local = np.unique(weld[self.old], return_inverse=True)
        local = local.reshape(-1)
        at = np.full(weld.max() + 1, -1)
        at[pts] = np.arange(len(pts))
        e = np.sort(at[weld[self.e]], 1)
        opp = at[weld[self.opp]]
        key = e[:, 0] * len(pts) + e[:, 1]
        uk, inv, cnt = np.unique(key, return_inverse=True, return_counts=True)
        inv = inv.reshape(-1)
        ue = np.stack([uk // len(pts), uk % len(pts)], 1)
        inner = two = cnt == 2
        if crease is not None:
            pair = np.sort(self.e, 1)
            lo, hi = np.full((2, len(uk)), 1 << 40), np.full((2, len(uk)), -1)
            for c in (0, 1):
                np.minimum.at(lo[c], inv, pair[:, c])
                np.maximum.at(hi[c], inv, pair[:, c])
            inner = two & ~((lo != hi).any(0) & crease(lo, hi))
        oo = np.zeros((len(uk), 2), int)
        order = np.argsort(inv, kind="stable")
        first = np.r_[0, np.cumsum(cnt)[:-1]]
        oo[:, 0] = opp[order[first]]
        oo[two, 1] = opp[order[first[two] + 1]]
        n = len(pts)
        V = np.zeros((n, n))
        deg = np.bincount(ue.reshape(-1), minlength=n)
        count = lambda e: np.bincount(ue[e].reshape(-1), minlength=n)
        rim, seam = count(~two), count(two & ~inner)
        # On an open rim the curve of the rim alone counts. Inside, a seam keeps its curve (two
        # that cross keep both), and where three seams meet the plain rule holds.
        along = np.where(rim == 2, 1, np.where((rim == 0) & ((seam == 2) | (seam > 3)), 2, 0))
        plain = (rim == 0) & (along == 0)
        beta = np.where(deg == 3, 3 / 16, 3 / (8 * np.maximum(deg, 1)))
        own = np.select([plain, along == 1, along == 2], [1 - deg * beta, 0.75, 1 - 0.125 * seam], 1)
        V[np.arange(n), np.arange(n)] = own
        for x, y in ((0, 1), (1, 0)):
            i = plain[ue[:, x]]
            V[ue[i, x], ue[i, y]] = beta[ue[i, x]]
            i = (along[ue[:, x]] == 1) & ~two | (along[ue[:, x]] == 2) & two & ~inner
            V[ue[i, x], ue[i, y]] = 0.125
        if keep_rim:
            i = rim > 0
            V[i] = np.eye(n)[i]
        return dict(pts=pts, local=local, V=V, ue=ue, oo=oo, inner=inner, inv=inv)

    def coarse(self, r, fine):
        """The values before the subdivision, one row per welded point."""
        b = np.zeros((len(r["pts"]), fine.shape[1]))
        b[r["local"]] = fine[self.old]
        return np.linalg.solve(r["V"], b)

    def apply(self, r, coarse, out):
        """Writes the subdivided values into `out` (old vertices and edge vertices)."""
        out[self.old] = (r["V"] @ coarse)[r["local"]]
        a, b = coarse[r["ue"][:, 0]], coarse[r["ue"][:, 1]]
        soft = 0.375 * (a + b) + 0.125 * (coarse[r["oo"][:, 0]] + coarse[r["oo"][:, 1]])
        out[self.mid] = np.where(r["inner"][:, None], soft, 0.5 * (a + b))[r["inv"]]


def weld_points(P):
    _, w = np.unique(np.round(P / 1e-5).astype(np.int64), axis=0, return_inverse=True)
    return w.reshape(-1)


# ---- shapes ----------------------------------------------------------------------------------------


def affine(a, b):
    """The affine map taking points `a` to `b` (least squares)."""
    x = np.linalg.lstsq(np.c_[a, np.ones(len(a))], b, rcond=None)[0]
    return lambda p: np.c_[p, np.ones(len(p))] @ x


def bend(a, b, p, radius):
    """Carries points `p` along with the surface that moved from `a` to `b` (moving least squares)."""
    out = np.empty_like(p)
    for i, q in enumerate(p):
        w = np.exp(-((a - q) ** 2).sum(1) / (2 * radius**2)) + 1e-9
        w /= w.sum()
        ca, cb = w @ a, w @ b
        A, B = a - ca, b - cb
        M = np.linalg.solve(A.T @ (A * w[:, None]) + 2e-5 * np.eye(3), A.T @ (B * w[:, None]) + 2e-5 * 1.18 * np.eye(3))
        out[i] = (q - ca) @ M + cb
    return out


def reach(p, axis, skin, tris):
    """How far the skin lies from the upright axis (x, z) in the direction of each point, or 0."""
    d = p - np.array([axis[0], 0, axis[1]])
    d[:, 1] = 0
    r = np.linalg.norm(d, axis=1)
    d /= r[:, None]
    A, E1, E2 = skin[tris[:, 0]], skin[tris[:, 1]] - skin[tris[:, 0]], skin[tris[:, 2]] - skin[tris[:, 0]]
    R = np.zeros(len(p))
    for i in range(len(p)):
        h = np.cross(d[i], E2)
        det = (E1 * h).sum(1)
        det[abs(det) < 1e-12] = 1e-12
        s = np.array([axis[0], p[i, 1], axis[1]]) - A
        u = (s * h).sum(1) / det
        q = np.cross(s, E1)
        v = (q @ d[i]) / det
        t = (E2 * q).sum(1) / det
        ok = (u > -1e-3) & (v > -1e-3) & (u + v < 1.001) & (t > 0)
        R[i] = t[ok].max() if ok.any() else 0
    return d, r, R


def snug(p, piece, skin, tris):
    """Pulls the belt cords to the shirt: their inner side ends up just above it."""
    d, r, R = reach(p, (0.5 * (skin.max(0) + skin.min(0)))[[0, 2]], skin, tris)
    out = p.copy()
    for i in range(len(p)):
        near = (piece == piece[i]) & (np.linalg.norm(p - p[i], axis=1) < 0.03) & (R > 0)
        if near.any():
            gap = (r[near] - R[near]).min()
            out[i] = p[i] - d[i] * 0.65 * max(gap - 0.003, 0)
    return out


def shapes(m, Q):
    """Repairs of the body's shape; returns the new positions."""
    loop = Loop(m, ("dress", "hands", "legs", "necklace"))
    weld = weld_points(m.P)
    r = loop.rules(weld)
    was = loop.coarse(r, m.P)
    old = m.P.copy()
    loop.apply(r, was, old)
    where = np.full(len(m.P), -1)
    where[loop.old] = r["local"]
    has = lambda pieces: np.nonzero(np.isin(m.piece[:ORIGINAL], pieces))[0]

    # From here on one row per original vertex.
    now = was[where[: ORIGINAL]]
    begin = now.copy()

    body = has(TORSO)
    low = body[begin[body, 1] < 1.2]
    v = has(CORDS)
    now[v] = bend(Q[low], begin[low], Q[v], 0.05)
    shirt = loop.tri[np.isin(m.piece[loop.tri[:, 0]], TORSO)]
    now[v] = snug(now[v], m.piece[v], begin, shirt)

    v, core = has(POUCH), has(POUCH_BODY)
    now[v] = affine(Q[core], begin[core])(Q[v])

    legs = np.nonzero(m.is_part("legs")[:ORIGINAL])[0]
    for cuff in CUFFS:
        v = has(cuff)
        p = begin[v]
        top, end = p[:, 1].max(), p[:, 1].min()
        ring = p[p[:, 1] > top - 0.02][:, [0, 2]].mean(0)
        calf = begin[legs][(np.sign(begin[legs, 0]) == np.sign(ring[0])) & (abs(begin[legs, 1] - end) < 0.04)][:, [0, 2]]
        calf = 0.5 * (calf.max(0) + calf.min(0))
        t = np.clip((top - p[:, 1]) / (top - end), 0, 1)
        c = ring + (calf - ring) * t[:, None]
        s = 1 - 0.17 * np.sin(0.5 * np.pi * np.clip(t / 0.6, 0, 1))
        now[np.ix_(v, [0, 2])] = c + (p[:, [0, 2]] - c) * s[:, None]
        # Room for the calf all the way round, inner and outer side of the hem moving together.
        skin = loop.tri[m.is_part("legs")[loop.tri[:, 0]] & (begin[loop.tri[:, 0], 0] * ring[0] > 0)]
        d, r, R = reach(now[v], calf, begin, skin)
        need = np.where(R > 0, np.clip(R + 0.005 - r, 0, None), 0)
        turn = np.arccos(np.clip(d @ d.T, -1, 1))
        push = np.where(turn < 0.35, need[None], 0).max(1)
        now[v] += d * (push * np.clip(t / 0.8, 0, 1))[:, None]

    # Front and back of the trousers part at the hips (the slits under the hem): vertices that were
    # one point in the MMD model are one point again.
    dress = np.nonzero(m.is_part("dress", "necklace")[:ORIGINAL])[0]
    same = weld_points(Q[dress])
    n = np.bincount(same).astype(float)
    for k in range(3):
        now[dress, k] = (np.bincount(same, now[dress, k]) / n)[same]

    # Subdivide again.
    weld2 = np.full(len(m.P), -1)
    weld2[loop.old] = weld_points(now[loop.old])
    trim, drawn = np.isin(m.piece, TRIM), np.isin(m.piece, TRIM + POUCH)
    at = np.zeros((len(m.P), 3))
    at[loop.old] = now[loop.old]

    def crease(lo, hi):
        # Lines are drawn along the bands, not where a band's front and back half meet: that upright
        # seam is smooth cloth. Treated as a crease it came out as a row of notches at the knees.
        d = at[lo[0]] - at[lo[1]]
        upright = abs(d[:, 1]) > 0.7 * np.linalg.norm(d, axis=1)
        return (drawn[lo[0]] | drawn[hi[0]]) & ~(trim[lo[0]] & trim[hi[0]] & upright)

    r2 = loop.rules(weld2, crease)
    c = np.zeros((len(r2["pts"]), 3))
    c[r2["local"]] = now[loop.old]
    out = m.P.copy()
    loop.apply(r2, c, out)
    return m.P + out - old  # what the subdivision doesn't explain (the head's own scaling) stays


def smooth_uvs(m, P):
    """Uvs that follow the smoothed surface `P`. The islands' borders stay: outlines are drawn on
    them. In the collar and the knee bands, one strip of triangles wide, the vertices between the
    borders sit as far across in the picture as they do on the body (at the point of the collar the
    outline ran 5 mm into the band otherwise)."""
    loop = Loop(m, ("dress", "hands", "legs", "necklace", "tail"))
    r = loop.rules(np.arange(len(m.P)), keep_rim=True)
    out = m.U.astype(float).copy()
    c = np.zeros((len(r["pts"]), 2))
    c[r["local"]] = out[loop.old]
    loop.apply(r, c, out)
    ends = r["pts"][r["ue"]]
    mid = np.zeros(len(ends), int)
    mid[r["inv"]] = loop.mid
    rim = np.zeros(len(out), bool)
    rim[ends[~r["inner"]]] = True
    k = r["inner"] & rim[ends].all(1) & np.isin(m.piece[ends[:, 0]], tuple(set(TRIM) - set(HEM)))
    a, b, mid = ends[k, 0], ends[k, 1], mid[k]
    t = ((P[mid] - P[a]) * (P[b] - P[a])).sum(1) / ((P[b] - P[a]) ** 2).sum(1)
    out[mid] = out[a] + (out[b] - out[a]) * np.clip(t, 0, 1)[:, None]
    return out


def weights(m, P):
    """The cords take the shirt's weights under them, and moved pouch parts those of their height."""
    v, shirt = np.nonzero(np.isin(m.piece, CORDS))[0], np.nonzero(np.isin(m.piece, TORSO))[0]
    for i in v:
        d = ((P[shirt] - P[i]) ** 2).sum(1)
        k = np.argsort(d)[:6]
        w = 1 / (d[k] + 1e-6)
        m.W[i] = w @ m.W[shirt[k]] / w.sum()
    bag, chest = m.names.index("phys_pouch_bag_0"), m.names.index("Spine3")
    pouch = np.isin(m.piece, POUCH)
    moved = pouch & (np.linalg.norm(P - m.P, axis=1) > 5e-4)
    still = np.nonzero(pouch & ~moved)[0]
    still = still[np.argsort(P[still, 1])]
    m.W[moved] = 0
    m.W[moved, bag] = np.interp(P[moved, 1], P[still, 1], m.W[still, bag])
    m.W[moved, chest] = 1 - m.W[moved, bag]


def normals(m, P):
    """Normals of the repaired parts from their final surface, one per point across uv seams."""
    s = m.is_part("dress", "necklace")
    w = weld_points(P)
    a, b, c = (P[m.F[:, k]] for k in range(3))
    n = np.cross(b - a, c - a)
    total = np.zeros((w.max() + 1, 3))
    for x, y, z, k in ((a, b, c, 0), (b, c, a, 1), (c, a, b, 2)):
        angle = np.arccos(np.clip((unit(y - x) * unit(z - x)).sum(1), -1, 1))
        np.add.at(total, w[m.F[:, k]], unit(n) * angle[:, None])
    out = m.N.copy()
    out[s] = unit(total)[w][s]
    return out


def hand_uvs(m, U):
    """Gives palms and backs of the hands a corner of the atlas each (the empty last sixteenth)."""
    U = U.copy()
    for i, piece in enumerate(np.unique(m.piece[m.is_part("hands")])):
        s = m.piece == piece
        lo, hi = U[s].min(0), U[s].max(0)
        cell = np.array([0.75 + 0.125 * (i % 2), 0.75 + 0.125 * (i // 2)])
        U[s] = cell + 0.0625 + (U[s] - 0.5 * (lo + hi)) * (0.117 / (hi - lo).max())
    return U


# ---- the atlas -------------------------------------------------------------------------------------

# sRGB. The source colour, and what goes in the atlas instead. The game's film curve and warm sun
# lift the source's orange to (234, 151, 69) on lit hair (measured in the game's pictures): the
# atlas is a little darker and less orange, which by that same curve gives about (213, 131, 70),
# without the hair turning black in shade.
HAIR = np.array([181.0, 102.0, 64.0])
FUR, FUR_NEW = np.array([208.0, 119.0, 57.0]), np.array([186.0, 107.0, 62.0])
CREAM, CREAM_NEW = np.array([252.0, 233.0, 215.0]), np.array([246.0, 230.0, 213.0])
LINEN, LINEN_NEW = np.array([254.0, 246.0, 239.0]), np.array([246.0, 240.0, 233.0])
INK = np.array([52.0, 37.0, 33.0])
SKIN = np.array([255.0, 237.0, 222.0])
BLACK = np.array([24.0, 13.0, 18.0])


def blur(a, across, along):
    """Gaussian blur of a wrapping image, sizes in texels."""
    fy = np.fft.fftfreq(a.shape[0])[:, None]
    fx = np.fft.rfftfreq(a.shape[1])[None]
    k = np.exp(-2 * np.pi**2 * ((fx * across) ** 2 + (fy * along) ** 2))
    return np.fft.irfft2(np.fft.rfft2(a) * k, a.shape)


def strands(n, seed):
    """Fine, medium and broad strands running down the image, each layer with deviation 1."""
    rng = np.random.default_rng(seed)
    out = []
    for across, along in ((1.1, 170), (4.5, 330), (17, 520)):
        x = blur(rng.standard_normal((n, n)), across * n / 2048, along * n / 2048)
        out.append(x / x.std())
    # A slow sideways drift, so strands aren't ruled lines.
    drift = blur(rng.standard_normal((n, n)), 120 * n / 2048, 300 * n / 2048)
    drift = (drift / drift.std() * 5 * n / 2048).round().astype(int)
    col = (np.arange(n)[None] + drift) % n
    return [np.take_along_axis(x, col, 1) for x in out]


def picture(folder, name, size, part=2):
    """A source texture as the atlas holds it: `size` texels for 1/`part` of the atlas, with the
    converter's margin (8.5 of 2048 texels) of repeated edge around it."""
    im = np.asarray(Image.open(os.path.join(folder, "tex", name + ".png")).convert("RGB"))
    n, margin = im.shape[0], 8.5 / 2048 * part
    pad = int(np.ceil(n * margin / (1 - 2 * margin))) + 2
    im = Image.fromarray(np.pad(im, ((pad, pad), (pad, pad), (0, 0)), "edge"))
    lo = pad - n * margin / (1 - 2 * margin)
    out = im.resize((size, size), Image.LANCZOS, box=(lo, lo, n + 2 * pad - lo, n + 2 * pad - lo))
    return np.asarray(out).astype(float)


def hair_quarter(n):
    fine, mid, broad = strands(n, 7)
    light = 0.020 * fine + 0.020 * mid + 0.010 * broad
    # Darker partings between locks, thin and soft-edged.
    light -= 0.07 * np.clip((mid - 1.5) / 0.9, 0, 1)
    # Dark strands turn redder, light ones more golden.
    return HAIR * (1 + light[..., None] * np.array([0.85, 1.05, 1.15]))


def tail_quarter(folder, n, ears):
    """`ears`: 1 where an ear uses the texel; the strokes of the tail would run across it."""
    src = picture(folder, "Holo_Tail_Ear", n)
    axis = CREAM - FUR
    t = np.clip((src - FUR) @ axis / (axis @ axis), 0, 1)[..., None]
    out = src + (1 - t) * (FUR_NEW - FUR) + t * (CREAM_NEW - CREAM)
    fine, mid, broad = strands(n, 11)
    light = (1 - ears) * (0.018 * fine + 0.020 * mid + 0.008 * broad)
    return out * (1 + light[..., None] * (1 - 0.45 * t) * np.array([0.85, 1.0, 1.1]))


def body_quarter(folder, n):
    src = picture(folder, "Holo_Body", n)
    # The shirt: everything between linen and black that has no colour of its own.
    grey = np.ptp(src, axis=2) < 26
    y, x = np.mgrid[0:n, 0:n] / n
    shirt = ((x < 0.64) & (y < 0.4) | (x < 0.43) & (y < 0.69)) & grey
    t = np.clip(1 - src.mean(2) / LINEN.mean(), 0, 1)
    t = np.clip(t * 1.25, 0, 1)[..., None]  # the hairlines a little fuller
    return np.where(shirt[..., None], LINEN_NEW * (1 - t) + INK * t, src)


def fill(tri, val, size):
    """Paints triangles (texel coordinates) with values per corner; returns the image and its mask."""
    img, hit = np.zeros((size, size, val.shape[2])), np.zeros((size, size), bool)
    for t, v in zip(tri, val):
        x0, y0 = np.maximum(np.floor(t.min(0) - 1), 0).astype(int)
        x1, y1 = np.minimum(np.ceil(t.max(0) + 1), size - 1).astype(int)
        gx, gy = np.meshgrid(np.arange(x0, x1 + 1), np.arange(y0, y1 + 1))
        a, b = t[1] - t[0], t[2] - t[0]
        det = a[0] * b[1] - a[1] * b[0]
        if abs(det) < 1e-9:
            continue
        px, py = gx + 0.5 - t[0, 0], gy + 0.5 - t[0, 1]
        u, w = (px * b[1] - py * b[0]) / det, (a[0] * py - a[1] * px) / det
        ok = (u >= -0.02) & (w >= -0.02) & (u + w <= 1.02)
        img[gy[ok], gx[ok]] = v[0] + u[ok, None] * (v[1] - v[0]) + w[ok, None] * (v[2] - v[0])
        hit[gy[ok], gx[ok]] = True
    return img, hit


def hands_corner(m, P, N, U, out):
    """Skin with warmth at finger tips, knuckles and palm, shade between the fingers, and nails."""
    n = out.shape[0]
    q = n // 4
    corner = np.broadcast_to(SKIN, (q, q, 3)).copy()
    at = dict(zip(m.names, m.pivot))
    for piece in np.unique(m.piece[m.is_part("hands")]):
        F = m.F[m.piece[m.F[:, 0]] == piece]
        side = "L" if P[F[0, 0], 0] * at["L_Hand"][0] > 0 else "R"
        img, hit = fill((U[F] - 0.75) * n, np.concatenate([P[F], N[F]], 2), q)
        p, nn = img[hit][:, :3], unit(img[hit][:, 3:])
        away = unit(np.array([np.sign(P[F[0, 0], 0]), 0.4, 0]))
        back = nn.mean(0) @ away > 0
        c = np.broadcast_to(SKIN, p.shape).copy()
        warm, shade, nail, rim = np.zeros((4, len(p)))
        near = lambda x, r: np.exp(-(((p - x) ** 2).sum(1)) / r**2)
        bones = [[at[f"SKEL_{side}_Finger{f}{i}"] for i in ((0, 1, 2) if f == 0 else (1, 2, 3))] for f in range(5)]
        for f, k in enumerate(bones):
            axis = unit(k[2] - k[1])
            own = np.linalg.norm(p - k[2], axis=1) < 0.05
            reach = np.where(own & (np.linalg.norm(np.cross(p - k[2], axis), axis=1) < 0.012), (p - k[2]) @ axis, -1)
            tip = k[2] + axis * reach.max()
            warm = np.maximum(warm, 0.50 * near(tip, 0.014))
            for j, much in ((k[2], 0.16), (k[1], 0.20), (k[0], 0.20 if f else 0)):
                warm = np.maximum(warm, much * near(j, 0.010))
            if back:
                # The nail lies just before the tip, on the side that looks away from the palm.
                up = unit(away - axis * (away @ axis))
                if f == 0:
                    d = nn[near(tip - axis * 0.006, 0.008) > 0.5].mean(0)
                    up = unit(d - axis * (d @ axis))
                across = np.cross(axis, up)
                x, y = (p - tip) @ axis / 0.0062 + 1.0, (p - tip) @ across / 0.0043
                r = np.hypot(x, y)
                r = np.where((nn @ up > 0.2) & (near(tip, 0.02) > 0.2), r, 9)
                nail = np.maximum(nail, np.clip((1.0 - r) / 0.12, 0, 1))
                rim = np.maximum(rim, np.clip(1 - abs(r - 1.04) / 0.13, 0, 1))
        roots = [b[0] + 0.25 * (b[1] - b[0]) for b in bones[1:]]
        for x, y in zip(roots, roots[1:]):
            shade = np.maximum(shade, 0.35 * near(0.5 * (x + y) + 0.6 * (bones[2][1] - bones[2][0]) * 0.5, 0.008))
        if not back:
            warm = np.maximum(warm, 0.22 * near(np.mean([b[0] for b in bones], axis=0) * 0.6 + at[side + "_Hand"] * 0.4, 0.035))
        c += (np.array([238.0, 176.0, 156.0]) - c) * warm[:, None]
        c += (np.array([214.0, 164.0, 146.0]) - c) * shade[:, None]
        c += (np.array([253.0, 218.0, 206.0]) - c) * nail[:, None]
        c += (np.array([196.0, 140.0, 124.0]) - c) * 0.55 * rim[:, None]
        corner[hit] = c
    out[3 * q :, 3 * q :] = corner


def atlas(m, P, N, U, folder, n):
    """The whole colour map: same places as the converter's 2048 atlas, plus the hands' corner."""
    h, q, e = n // 2, n // 4, n // 8
    out = np.full((n, n, 3), 255.0)
    out[:h, :h] = body_quarter(folder, h)
    ears = m.F[m.is_part("ears")[m.F[:, 0]]]
    _, on = fill((U[ears] - [0.5, 0]) * n, np.zeros((len(ears), 3, 1)), h)
    out[:h, h:] = tail_quarter(folder, h, np.clip(blur(on.astype(float), 6, 6) * 2, 0, 1))
    out[h:, :h] = hair_quarter(h)
    out[h : h + q, h : h + q] = picture(folder, "Holo_Face", q, 4)
    out[h : h + q, h + q :] = picture(folder, "Holo_Eye", q, 4)
    out[h + q : h + q + e, h : h + e] = picture(folder, "Holo_Mouth", e, 8)
    out[h + q : h + q + e, h + e : h + q] = BLACK
    hands_corner(m, P, N, U, out)
    return np.clip(out + 0.5, 0, 255).astype(np.uint8)


# ---- files -----------------------------------------------------------------------------------------


def write_tex(path, rgb):
    n = rgb.shape[0]
    px = np.full((n, n, 4), 255, np.uint8)
    px[..., :3] = rgb
    with open(path, "wb") as f:
        f.write(struct.pack("<II", n, n) + px.tobytes())


def check(src, dst, n):
    """Reads the written files back and compares what must not have changed."""
    a, b = Model(src + ".glb"), Model(dst + ".glb")
    bad = []
    say = lambda ok, text: bad.append(text) if not ok else None
    say(len(a.P) == len(b.P), "vertex count")
    say(np.array_equal(a.F, b.F), "triangles")
    say(a.names == b.names, "joint names or order")
    say(np.allclose(a.pivot, b.pivot, atol=1e-6), "joint places")
    j, w = b.JW
    say(j.max() < len(b.names) and np.allclose(w.sum(1), 1, atol=1e-5) and (w >= 0).all(), "weights")
    other = ~(np.isin(a.piece, CORDS) | np.isin(a.piece, POUCH))
    say(np.array_equal(a.JW[0][other], j[other]) and np.array_equal(a.JW[1][other], w[other]), "weights off the cords and pouch")
    say(np.isfinite(b.P).all() and np.allclose(np.linalg.norm(b.N, axis=1), 1, atol=1e-3), "normals")
    say((b.U >= 0).all() and (b.U <= 1).all(), "uvs outside the atlas")
    head = a.is_part("face", "mouth", "ears", "inner", "side", "front", "bang", "back", "tail")
    say(np.array_equal(a.P[head], b.P[head]), "head, hair and tail positions")
    phys = [i for i, x in enumerate(b.names) if x.startswith("phys_") and not x.endswith("_end")]
    pa, pb = (set(np.nonzero(x.W[:, phys].any(0))[0]) for x in (a, b))
    say(pa == pb, "which physics joints carry weight")
    text = open(dst + ".morph").read()
    say(text == open(src + ".morph").read(), ".morph copy")
    for line in text.splitlines()[1:]:
        t = line.split()
        ids = np.array(t[1:] if t[0] == "rigid" else t[2::4], int)
        say(ids.max() < len(b.P), f".morph {t[1]} vertex numbers")
        if t[0] == "morph":
            say(np.array_equal(a.P[ids], b.P[ids]), f".morph {t[1]} vertices moved")
    with open(dst + ".tex", "rb") as f:
        say(struct.unpack("<II", f.read(8)) == (n, n), "atlas size")
    say(os.path.getsize(dst + ".tex") == n * n * 4 + 8, "atlas length")
    if bad:
        sys.exit("the written model is broken: " + "; ".join(bad))
    print(f"read back: {len(b.P)} vertices, {len(b.F)} triangles, {len(b.names)} joints, {len(pb)} with physics weight, morphs fit")


def main():
    args = sys.argv[1:]
    opt = {}
    for name in ("--source", "--atlas"):
        if name in args:
            k = args.index(name)
            opt[name] = args[k + 1]
            del args[k : k + 2]
    src = args[0] if args else INSTALLED
    dst = args[1] if len(args) > 1 else REPO + "/private/models/HoloBest"
    folder = opt.get("--source") or next((f for f in SOURCES if os.path.isdir(f)), None)
    if not folder:
        sys.exit("the MMD model's folder wasn't found; give it with --source")
    n = int(opt.get("--atlas", 4096))
    if n not in (2048, 4096):
        sys.exit("--atlas is 2048 or 4096")

    m = Model(src + ".glb")
    P = shapes(m, original_positions(folder))
    U = hand_uvs(m, smooth_uvs(m, P))
    N = normals(m, P)
    weights(m, P)
    rgb = atlas(m, P, N, U, folder, n)
    moved = np.linalg.norm(P - m.P, axis=1)
    print(f"{(moved > 1e-4).sum()} vertices moved, the farthest {moved.max() * 1000:.0f} mm")

    os.makedirs(os.path.dirname(os.path.abspath(dst)), exist_ok=True)
    m.P, m.U, m.N = P, U, N
    m.write(dst + ".glb", [])
    write_tex(dst + ".tex", rgb)
    shutil.copyfile(src + ".morph", dst + ".morph")
    check(src, dst, n)
    print(dst + ".glb")


if __name__ == "__main__":
    main()
