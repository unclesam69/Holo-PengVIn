#!/usr/bin/env python3
"""Turns an RDR2 vehicle exported by openRAGE (`openrage model <x.yft> --export x.glb`) into the
GLB for the vehicle mesh swap.

    python3 tools/rdr2_vehicle_glb.py IN.glb OUT.glb [--drop splinters,fragwood] [--blur 6] [--atlas] [--low-seat]
        [--harness HARNESS.glb BODY.glb] [--cargo CARGO.glb]

- Axes: openRAGE keeps RDR2's own (X right, Y forward, Z up); the output is plain glTF (Y up,
  facing +Z), which the mod's loader turns into vehicle space.
- Every mesh node is placed with its node matrix (the wheels are separate nodes), skinning ignored
  (the bind pose is the model's rest shape).
- Materials whose name contains one of `--drop` are left out (RDR2's broken-wagon pieces).
- With --atlas the cart uses embedded textures, an articulated yoke and four animated wheels.
- For Cart06 on a caddy, --atlas --low-seat lowers the bench into the driver's reach.
- --harness (with --atlas) adds RDR2's draft harness as group 249, skinned to the horse. BODY is the
  body of GTA VI's horse (the same shape as RDR2's), whose weights the straps take.
- --cargo (with --harness) adds a load for the bed, in RDR2's axes: groups 240 to 247 (COLOR_0.a) are
  the stages it is loaded in, which the mod shows one after the other.
- Otherwise each vertex gets the colour of its material's base texture around its UV (box-blurred by
  `--blur` pixels, so a vertex doesn't pick up one dark grain line), as COLOR_0.
"""
import math
import json
import struct
import sys

from PIL import Image, ImageFilter
import io


def read_glb(path):
    b = open(path, "rb").read()
    n = struct.unpack_from("<I", b, 12)[0]
    j = json.loads(b[20:20 + n])
    bin0 = 20 + n + 8
    return j, b, bin0


def accessor(j, b, bin0, idx):
    a = j["accessors"][idx]
    bv = j["bufferViews"][a["bufferView"]]
    comp = {5126: ("f", 4), 5123: ("H", 2), 5125: ("I", 4), 5121: ("B", 1), 5122: ("h", 2)}[a["componentType"]]
    ncomp = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}[a["type"]]
    stride = bv.get("byteStride", comp[1] * ncomp)
    off = bin0 + bv.get("byteOffset", 0) + a.get("byteOffset", 0)
    out = []
    for i in range(a["count"]):
        v = struct.unpack_from("<" + comp[0] * ncomp, b, off + i * stride)
        out.append(v if ncomp > 1 else v[0])
    return out


def mat_mul_point(m, p):  # column-major 4x4
    x, y, z = p
    return (m[0] * x + m[4] * y + m[8] * z + m[12], m[1] * x + m[5] * y + m[9] * z + m[13], m[2] * x + m[6] * y + m[10] * z + m[14])


def mat_mul_dir(m, d):
    x, y, z = d
    return (m[0] * x + m[4] * y + m[8] * z, m[1] * x + m[5] * y + m[9] * z, m[2] * x + m[6] * y + m[10] * z)


def mat_mul(a, b):
    r = [0.0] * 16
    for c in range(4):
        for rr in range(4):
            r[c * 4 + rr] = sum(a[k * 4 + rr] * b[c * 4 + k] for k in range(4))
    return r


IDENT = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]


def node_matrix(nd):
    if "matrix" in nd:
        return [float(v) for v in nd["matrix"]]
    m = list(IDENT)
    t = nd.get("translation", [0, 0, 0])
    m[12], m[13], m[14] = t
    return m  # (rotation/scale not used by openRAGE's export)


def fit_footwell(pos, col, uv, nrm, idx):
    """Fit a recessed left footboard to the caddy's non-pedal leg."""
    # The steering frame must pass below the recess even at full lock.
    # Preserve axle height, then slope the shafts back up toward the horse.
    for i, (x, z, y) in enumerate(pos):
        if col[i][3] == 250:
            drop = 0.37 * max(0, min(1, (y - 1.03) / 0.52, (4.76 - y) / 2.48))
            pos[i] = (x, z - drop, y)
    # Isolate complete planks across the two forward rows. Weld UV seams
    # only for connectivity, preserving the original vertex attributes.
    parent = list(range(len(pos)))
    def root(i):
        while parent[i] != i:
            i = parent[i]
        return i
    seen = {}
    for i, v in enumerate(pos):
        parent[i] = seen.setdefault(v, i)
    for i in range(0, len(idx), 3):
        a, b, c = idx[i:i+3]
        parent[root(b)] = root(a)
        parent[root(c)] = root(a)
    parts = {}
    for i in range(len(pos)):
        parts.setdefault(root(i), []).append(i)
    original = list(idx)
    for part in parts.values():
        xs, zs, ys = zip(*(pos[i] for i in part))
        if not (min(xs) < -0.50 and max(xs) > 0.50 and min(ys) > 1.54
                and max(ys) < 2.1 and min(zs) > -0.33 and max(zs) < -0.25):
            continue
        # Shorten the upper planks. Reuse their material for the lower step.
        copies = {}
        riser = {}
        for i in part:
            x, z, y = pos[i]
            copies[i] = len(pos)
            pos.append((0.27 + (x - min(xs)) * 0.29, z - 0.397, y))
            uv.append(uv[i])
            col.append(col[i])
            nrm.append(nrm[i])
            # A vertical riser connects the two levels of the fixed step.
            if max(zs) > -0.29:
                riser[i] = len(pos)
                pos.append((0.27 + z - max(zs), min(zs) - (x - min(xs)) * 0.36, y))
                uv.append(uv[i])
                col.append(col[i])
                nx, nz, ny = nrm[i]
                nrm.append((nz, -nx, ny))
            pos[i] = (min(x, 0.27), z, y)
        idx.extend(riser[i] for i in original if i in riser)
        idx.extend(copies[i] for i in original if i in copies)


# Where RDR2 stands the horse: draft_animal_attach_lr in cart06's skeleton, its hooves (1 m below
# the horse's origin) on the ground the wheels touch.
HITCH = (0.0, 3.88, -0.08)
# The reins in the horse's bind pose (left side): the bit's ring, the collar's ring, and about where
# the driver's hands are. Rings along a rein, and the one at the collar.
REIN_BIT, REIN_RING, REIN_HAND = (0.075, -1.375, 0.645), (0.15, -0.545, 0.80), (0.08, 2.3, 1.0)
REIN_RINGS, REIN_BEND = 25, 8
# The collar and the bridle follow these; the straps also follow the other bones of the skin they lie on
# (JOINTS, filled by read_harness).
TRUNK = ["SKEL_Pelvis", "SKEL_Spine0", "SKEL_Spine1", "SKEL_Spine2", "SKEL_Spine3", "SKEL_Neck0", "SKEL_Neck1",
         "SKEL_Neck2", "SKEL_Neck3", "SKEL_Neck4", "SKEL_Neck5", "SKEL_Head"]
JOINTS = list(TRUNK)


def lift_harness(P, body, clear=0.014):
    """Lifts the harness off the horse's skin: RDR2's horse is a little slimmer than this one, so the
    straps on the back lie in its coat. Every point moves out by the most any neighbour needs, so
    straps keep their thickness."""
    import numpy as np
    j, b, bin0 = read_glb(body)
    p = j["meshes"][0]["primitives"][0]
    V, N, I = (np.array(accessor(j, b, bin0, i), dtype=np.float32) for i in (p["attributes"]["POSITION"], p["attributes"]["NORMAL"], p["indices"]))
    tri = I.astype(np.int64).reshape(-1, 3)
    r = np.random.default_rng(1).dirichlet((1, 1, 1), 16).astype(np.float32)
    S, SN = (np.einsum("sk,tkd->std", r, a[tri]).reshape(-1, 3) for a in (V, N))
    SN /= np.linalg.norm(SN, axis=1, keepdims=True) + 1e-9
    Q = np.array(P, dtype=np.float32)
    on = np.flatnonzero(Q[:, 1] >= -1.03)  # not the bridle
    out = np.zeros((len(on), 3), np.float32)
    need = np.zeros(len(on), np.float32)
    for k in range(0, len(on), 256):
        q = Q[on[k:k + 256]]
        d = (q * q).sum(1)[:, None] + (S * S).sum(1)[None] - 2 * q @ S.T
        n = d.argmin(1)
        depth = ((q - S[n]) * SN[n]).sum(1)
        out[k:k + 256] = SN[n]
        need[k:k + 256] = np.where(depth > -0.04, np.clip(clear - depth, 0, 0.03), 0)
    A = Q[on]
    for reduce in (np.max, np.mean):
        new = need.copy()
        for k in range(len(on)):
            near = ((A - A[k]) ** 2).sum(1) < 0.03 ** 2
            new[k] = reduce(need[near])
        need = new
    Q[on] += out * need[:, None]
    print(f"harness lifted {need.mean() * 1000:.0f} mm on average, {need.max() * 1000:.0f} mm at most")
    return [tuple(float(c) for c in v) for v in Q]


def read_cargo(path):
    """Positions, normals, uvs, colours (whose alpha is the group), indices and the image."""
    j, b, bin0 = read_glb(path)
    p = j["meshes"][0]["primitives"][0]
    bv = j["bufferViews"][j["images"][0]["bufferView"]]
    o = bin0 + bv.get("byteOffset", 0)
    img = Image.open(io.BytesIO(b[o:o + bv["byteLength"]])).convert("RGB")
    return *(accessor(j, b, bin0, p["attributes"][k]) for k in ("POSITION", "NORMAL", "TEXCOORD_0", "COLOR_0")), accessor(j, b, bin0, p["indices"]), img


def read_harness(path, body):
    """The harness in the horse's bind pose (facing -Y): positions, normals, uvs, indices, image, and
    per vertex four (JOINTS index, weight) pairs."""
    j, b, bin0 = read_glb(path)
    p = j["meshes"][0]["primitives"][0]
    P, N, T, I = (accessor(j, b, bin0, i) for i in (*(p["attributes"][k] for k in ("POSITION", "NORMAL", "TEXCOORD_0")), p["indices"]))
    bv = j["bufferViews"][j["images"][0]["bufferView"]]
    o = bin0 + bv.get("byteOffset", 0)
    img = Image.open(io.BytesIO(b[o:o + bv["byteLength"]])).convert("RGB")

    P = lift_harness(P, body)
    # The horse's body: every bone stands for the trunk bone it hangs from.
    j, b, bin0 = read_glb(body)
    parent = {c: i for i, nd in enumerate(j["nodes"]) for c in nd.get("children", [])}
    def trunk(n):
        while n is not None and j["nodes"][n].get("name") not in TRUNK:
            n = parent.get(n)
        return TRUNK.index(j["nodes"][n]["name"]) if n is not None else 0
    slots = [trunk(n) for n in j["skins"][0]["joints"]]
    own = []
    for n in j["skins"][0]["joints"]:
        name = j["nodes"][n]["name"]
        if name not in JOINTS:
            JOINTS.append(name)
        own.append(JOINTS.index(name))
    p = j["meshes"][0]["primitives"][0]["attributes"]
    BP, BJ, BW = (accessor(j, b, bin0, p[k]) for k in ("POSITION", "JOINTS_0", "WEIGHTS_0"))

    def body_weights(v, strap):
        # The eight nearest skin points, the nearest counting most. A strap goes with the very bones of
        # the skin under it, or a moving thigh swallows it; what hangs clear of the skin does not swing
        # with the leg.
        near = sorted((sum((a - c) ** 2 for a, c in zip(v, q)), i) for i, q in enumerate(BP))[:8]
        out = {}
        lies = min(max((0.16 - near[0][0] ** 0.5) / 0.08, 0.0), 1.0) if strap else 0.0
        for d, i in near:
            total = sum(BW[i]) or 1
            for s, w in zip(BJ[i], BW[i]):
                for bone, part in ((own[s], lies), (slots[s], 1 - lies)):
                    if w * part:
                        out[bone] = out.get(bone, 0) + w * part / total / (d + 0.0004)
        return out

    def four(w):
        top = sorted(w.items(), key=lambda kv: -kv[1])[:4]
        total = sum(v for _, v in top)
        return ([(k, v / total) for k, v in top] + [(0, 0.0)] * 4)[:4]

    # Separate pieces: buckles, straps, the collar. UV seams are welded for this only.
    up = list(range(len(P)))
    def root(i):
        while up[i] != i:
            up[i] = up[up[i]]
            i = up[i]
        return i
    seen = {}
    for i, v in enumerate(P):
        up[root(i)] = root(seen.setdefault(tuple(round(c, 4) for c in v), i))
    for k in range(0, len(I), 3):
        up[root(I[k + 1])] = up[root(I[k + 2])] = root(I[k])
    parts = {}
    for i in range(len(P)):
        parts.setdefault(root(i), []).append(i)
    skin = [None] * len(P)
    collar = {}
    rigid = []
    cache = {}
    for part in parts.values():
        xs, ys, zs = zip(*(P[i] for i in part))
        if min(ys) < -1.03:
            for i in part:  # the bridle
                x, y, z = P[i]  # (its cheek straps lie in the coat otherwise)
                P[i] = (x + math.copysign(min(abs(x) / 0.04, 1.0) * 0.008, x), y, z)
                skin[i] = [(TRUNK.index("SKEL_Head"), 1.0)] + [(0, 0.0)] * 3
        elif max(ys) < -0.42 and min(zs) > 0.08:
            rigid.append(part)  # the collar and hames move as one
        for i in part:
            if skin[i] is None:
                solid = bool(rigid) and part is rigid[-1]
                key = (tuple(round(c, 2) for c in P[i]), not solid)
                w = cache.get(key) or cache.setdefault(key, body_weights(*key))
                skin[i] = four(w)
                if solid:
                    for k, v in skin[i]:
                        collar[k] = collar.get(k, 0) + v
    for part in rigid:
        for i in part:
            skin[i] = four(collar)
    used = sorted({k for v in skin for k, w in v if w} - set(range(len(TRUNK))))
    JOINTS[len(TRUNK):] = [JOINTS[k] for k in used]
    place = {k: len(TRUNK) + i for i, k in enumerate(used)}
    skin = [[(place.get(k, k) if w else 0, w) for k, w in v] for v in skin]
    print("straps also follow", " ".join(JOINTS[len(TRUNK):]))
    print("collar follows", ", ".join(f"{TRUNK[k]} {v:.2f}" for k, v in four(collar)))
    return P, N, T, I, img, skin


def main():
    args = sys.argv[1:]
    src, dst = args[0], args[1]
    drop = ["splinters", "fragwood"]
    blur = 6
    if "--drop" in args:
        drop = [d for d in args[args.index("--drop") + 1].split(",") if d]
    if "--blur" in args:
        blur = int(args[args.index("--blur") + 1])
    j, b, bin0 = read_glb(src)

    # With --atlas keep the original UV repeats, including negative coordinates.
    # Each material occupies a contiguous rectangle with a wrapped 2px gutter.
    atlas = Image.new("RGB", (1024, 2048)) if "--atlas" in args else None
    low = "--low-seat" in args
    if low and not atlas:
        raise SystemExit("--low-seat requires --atlas")
    harness = cargo = None
    if "--harness" in args:
        if not atlas or low:
            raise SystemExit("--harness requires --atlas and the full height")
        k = args.index("--harness")
        harness = read_harness(args[k + 1], args[k + 2])
        atlas = Image.new("RGB", (2048, 2048))
        if "--cargo" in args:
            cargo = read_cargo(args[args.index("--cargo") + 1])
    placements, images, uv = {}, {}, []
    if atlas:
        blur = 0
    texs = {}
    for mi, mt in enumerate(j["materials"]):
        t = mt.get("pbrMetallicRoughness", {}).get("baseColorTexture")
        if t is None:
            continue
        im = j["images"][j["textures"][t["index"]]["source"]]
        bv = j["bufferViews"][im["bufferView"]]
        o = bin0 + bv.get("byteOffset", 0)
        img = Image.open(io.BytesIO(b[o:o + bv["byteLength"]])).convert("RGB")
        if blur > 0:
            img = img.filter(ImageFilter.BoxBlur(blur))
        images[mi] = img
        texs[mi] = (img.size, img.load())

    if atlas:
        ranges = {}
        for mesh in j["meshes"]:
            for prim in mesh["primitives"]:
                mi = prim.get("material", -1)
                if mi not in images or any(d in j["materials"][mi]["name"] for d in drop):
                    continue
                coords = accessor(j, b, bin0, prim["attributes"]["TEXCOORD_0"])
                ranges.setdefault(mi, []).extend(coords)
        if harness:
            images["harness"] = harness[4]
            ranges["harness"] = harness[2]
        if cargo:
            images["cargo"] = cargo[5]
            ranges["cargo"] = cargo[2]
        # Pack tallest materials first, choosing the lowest available skyline.
        heights = [0] * atlas.width
        for mi, coords in sorted(ranges.items(), key=lambda pair: -max(v for u, v in pair[1])):
            img = images[mi]
            w, h = img.size
            left = math.floor(min(u for u, v in coords)*w) - 2
            top = math.floor(min(v for u, v in coords)*h) - 2
            width = math.ceil(max(u for u, v in coords)*w) + 2 - left
            height = math.ceil(max(v for u, v in coords)*h) + 2 - top
            y, x = min((max(heights[x:x+width]), x) for x in range(atlas.width-width+1))
            if y+height > atlas.height:
                raise ValueError("material exceeds cart atlas")
            heights[x:x+width] = [y+height]*width
            placements[mi] = (x-left, y-top)
            for a in range(left//w*w, left+width, w):
                for c in range(top//h*h, top+height, h):
                    l, t = max(a,left), max(c,top)
                    tile = img.crop((l-a,t-c,min(w,left+width-a),min(h,top+height-c)))
                    atlas.paste(tile, (x+l-left,y+t-top))

    # Opaque material. Reserve COLOR_0.a for the four rigid wheel groups.
    groups = {"wheel_lf": 251, "wheel_rf": 252, "wheel_lr": 253, "wheel_rr": 254}
    pos, nrm, col, idx = [], [], [], []
    stats = {}

    def walk(ni, parent):
        nd = j["nodes"][ni]
        m = mat_mul(parent, node_matrix(nd))
        if "mesh" in nd:
            for p in j["meshes"][nd["mesh"]]["primitives"]:
                mi = p.get("material", -1)
                name = j["materials"][mi].get("name", "") if mi >= 0 else ""
                if any(d in name for d in drop):
                    continue
                P = accessor(j, b, bin0, p["attributes"]["POSITION"])
                N = accessor(j, b, bin0, p["attributes"]["NORMAL"]) if "NORMAL" in p["attributes"] else [(0, 0, 1)] * len(P)
                T = accessor(j, b, bin0, p["attributes"]["TEXCOORD_0"]) if "TEXCOORD_0" in p["attributes"] else [(0, 0)] * len(P)
                I = accessor(j, b, bin0, p["indices"]) if "indices" in p else list(range(len(P)))
                # Keep the turntable, drawbar, shafts and fittings as one hitch.
                # The GLB holds joint-table indices, not scene node indices.
                tags = [groups.get(nd.get("name"), 255)] * len(P)
                if atlas and "skin" in nd and "JOINTS_0" in p["attributes"]:
                    joints = j["skins"][nd["skin"]]["joints"]
                    indices = accessor(j, b, bin0, p["attributes"]["JOINTS_0"])
                    weights = accessor(j, b, bin0, p["attributes"]["WEIGHTS_0"])
                    for k, (slots, influence) in enumerate(zip(indices, weights)):
                        joint = joints[slots[max(range(4), key=influence.__getitem__)]]
                        if j["nodes"][joint]["name"] in ("draft_yoke", "draft_yoke_1", "neckyoke_lf", "neckyoke_rf"):
                            tags[k] = 250
                base = len(pos)
                tex = texs.get(mi)
                for k in range(len(P)):
                    x, y, z = mat_mul_point(m, P[k])
                    nx, ny, nz = mat_mul_dir(m, N[k])
                    if low:
                        # Compress the body about the ground plane. Scale wheel
                        # diameters on both axes around each hub to keep them round.
                        scale = 0.71
                        if tags[k] in (251,252,253,254):
                            axle = 0.879 if tags[k] in (251,252) else -0.804
                            y = axle + scale*(y-axle)
                            ny /= scale
                        z = -1.08 + scale*(z+1.08)
                        nz /= scale
                    # RDR2 (right, forward, up) -> glTF (x, y up, z forward), facing +Z:
                    # the loader maps glTF back to vehicle space as (-gx, gz, gy).
                    pos.append((-x, z, y))
                    nl = max((nx * nx + ny * ny + nz * nz) ** 0.5, 1e-6)
                    nrm.append((-nx / nl, nz / nl, ny / nl))
                    u, v = T[k]
                    if atlas:
                        if mi not in placements:
                            raise ValueError(f"missing base texture for {name}")
                        w, h = images[mi].size
                        dx, dy = placements[mi]
                        uv.append(((dx + u*w) / atlas.width, (dy + v*h) / atlas.height))
                        col.append((255, 255, 255, tags[k]))
                    else:
                        c = (160, 160, 160)
                        if tex:
                            (w, h), px = tex
                            c = px[int((u % 1.0) * w) % w, int((v % 1.0) * h) % h]
                        col.append((*c, 255))
                # Mirrored node matrix (negative determinant) flips winding.
                det = m[0] * (m[5] * m[10] - m[9] * m[6]) - m[4] * (m[1] * m[10] - m[9] * m[2]) + m[8] * (m[1] * m[6] - m[5] * m[2])
                for t in range(0, len(I) - 2, 3):
                    a_, b_, c_ = I[t], I[t + 1], I[t + 2]
                    if det < 0:
                        b_, c_ = c_, b_
                    idx.extend((base + a_, base + b_, base + c_))
                stats[name] = stats.get(name, 0) + len(P)
        for c in nd.get("children", []):
            walk(c, m)

    # The scene root only turns RDR2's Z-up into glTF's Y-up (facing -Z); skip it and map the
    # axes here instead (facing +Z, as the loader wants).
    for root in j["scenes"][0]["nodes"]:
        for c in j["nodes"][root].get("children", []):
            walk(c, IDENT)

    if low:
        fit_footwell(pos, col, uv, nrm, idx)
    skin = []
    if harness:
        P, N, T, I, img, weights = harness
        skin = [[(0, 0.0)] * 4] * len(pos) + weights
        base = len(pos)
        (w, h), (dx, dy) = img.size, placements["harness"]
        for (x, y, z), (nx, ny, nz), (u, v) in zip(P, N, T):
            # The horse's bind pose faces -Y: turn it round, stand it at the hitch, then to glTF.
            pos.append((x - HITCH[0], z + HITCH[2], HITCH[1] - y))
            nrm.append((nx, nz, -ny))
            uv.append(((dx + u * w) / atlas.width, (dy + v * h) / atlas.height))
            col.append((255, 255, 255, 249))
        idx.extend(base + i for i in I)
        stats["harness"] = len(P)
        # The reins, group 248: left then right, each REIN_RINGS rings of four corners. The mod lays
        # them from the bit through the collar's ring to the driver's hands every frame; at rest
        # they are straight.
        for side in (1, -1):
            start = len(pos)
            (bx, by, bz), (cx, cy, cz), (hx, hy, hz) = REIN_BIT, REIN_RING, REIN_HAND
            for k in range(REIN_RINGS):
                if k < REIN_BEND:
                    t = k / REIN_BEND
                    p = (bx + (cx - bx) * t, by + (cy - by) * t, bz + (cz - bz) * t)
                else:
                    t = (k - REIN_BEND) / (REIN_RINGS - 1 - REIN_BEND)
                    p = (cx + (hx - cx) * t, cy + (hy - cy) * t, cz + (hz - cz) * t)
                for a, c in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
                    x, y, z = side * p[0] + a * 0.004, p[1], p[2] + c * 0.010
                    pos.append((x - HITCH[0], z + HITCH[2], HITCH[1] - y))
                    nrm.append((a * 0.707, c * 0.707, 0.0))
                    uv.append(((dx + 0.06 * w) / atlas.width, (dy + 0.69 * h) / atlas.height))
                    col.append((255, 255, 255, 248))
            for k in range(REIN_RINGS - 1):
                for c in range(4):
                    a, b2 = start + 4 * k + c, start + 4 * k + (c + 1) % 4
                    idx.extend((a, b2, a + 4, b2, b2 + 4, a + 4))
            skin += [[(0, 0.0)] * 4] * (4 * REIN_RINGS)
        stats["reins"] = 8 * REIN_RINGS
    if cargo:
        P, N, T, C, I, img = cargo
        base = len(pos)
        (w, h), (dx, dy) = img.size, placements["cargo"]
        for (x, y, z), (nx, ny, nz), (u, v), c in zip(P, N, T, C):
            pos.append((-x, z, y))
            nrm.append((-nx, nz, ny))
            uv.append(((dx + u * w) / atlas.width, (dy + v * h) / atlas.height))
            col.append(c)
        idx.extend(base + i for i in I)
        skin += [[(0, 0.0)] * 4] * len(P)
        stats["cargo"] = len(P)

    # Bounds in RDR2 axes for the report (x right, y forward, z up).
    xs = [-p[0] for p in pos]
    ys = [p[2] for p in pos]
    zs = [p[1] for p in pos]
    print(f"{len(pos)} vertices, {len(idx) // 3} triangles")
    print(f"bounds: right {min(xs):.2f}..{max(xs):.2f}, forward {min(ys):.2f}..{max(ys):.2f}, up {min(zs):.2f}..{max(zs):.2f}")
    for k, v in stats.items():
        print(f"  {v:6d} {k}")

    # Write the glb: positions, normals, colours (u8 normalized), u32 indices.
    blob = bytearray()

    def add(data):
        while len(blob) % 4:
            blob.append(0)
        o = len(blob)
        blob.extend(data)
        return o, len(data)

    pb = add(b"".join(struct.pack("<3f", *p) for p in pos))
    nb = add(b"".join(struct.pack("<3f", *n) for n in nrm))
    cb = add(b"".join(struct.pack("<4B", *c) for c in col))
    ib = add(struct.pack(f"<{len(idx)}I", *idx))
    mn = [min(p[i] for p in pos) for i in range(3)]
    mx = [max(p[i] for p in pos) for i in range(3)]
    gj = {
        "asset": {"version": "2.0", "generator": "rdr2_vehicle_glb.py"},
        "scenes": [{"nodes": [0]}],
        "scene": 0,
        "nodes": [{"mesh": 0, "name": "body"}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1, "COLOR_0": 2}, "indices": 3}]}],
        "buffers": [{"byteLength": len(blob)}],
        "bufferViews": [
            {"buffer": 0, "byteOffset": pb[0], "byteLength": pb[1], "target": 34962},
            {"buffer": 0, "byteOffset": nb[0], "byteLength": nb[1], "target": 34962},
            {"buffer": 0, "byteOffset": cb[0], "byteLength": cb[1], "target": 34962},
            {"buffer": 0, "byteOffset": ib[0], "byteLength": ib[1], "target": 34963},
        ],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": len(pos), "type": "VEC3", "min": mn, "max": mx},
            {"bufferView": 1, "componentType": 5126, "count": len(nrm), "type": "VEC3"},
            {"bufferView": 2, "componentType": 5121, "normalized": True, "count": len(col), "type": "VEC4"},
            {"bufferView": 3, "componentType": 5125, "count": len(idx), "type": "SCALAR"},
        ],
    }
    if atlas:
        png = io.BytesIO()
        atlas.save(png, format="PNG")
        ub = add(b"".join(struct.pack("<2f", *t) for t in uv))
        image = add(png.getvalue())
        gj["buffers"][0]["byteLength"] = len(blob)
        gj["bufferViews"].extend([
            {"buffer": 0, "byteOffset": ub[0], "byteLength": ub[1], "target": 34962},
            {"buffer": 0, "byteOffset": image[0], "byteLength": image[1]},
        ])
        gj["accessors"].append({"bufferView": 4, "componentType": 5126, "count": len(uv), "type": "VEC2"})
        gj["images"] = [{"bufferView": 5, "mimeType": "image/png"}]
        gj["textures"] = [{"source": 0}]
        gj["materials"] = [{"name": "CartAtlasV4" if harness else "CartAtlasV3" if low else "CartAtlasV2", "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}}]
        prim = gj["meshes"][0]["primitives"][0]
        prim["attributes"]["TEXCOORD_0"] = 4
        prim["material"] = 0
        if skin:
            jb = add(b"".join(struct.pack("<4H", *(k for k, _ in v)) for v in skin))
            wb = add(b"".join(struct.pack("<4f", *(w for _, w in v)) for v in skin))
            gj["buffers"][0]["byteLength"] = len(blob)
            gj["bufferViews"].extend({"buffer": 0, "byteOffset": o, "byteLength": n, "target": 34962} for o, n in (jb, wb))
            gj["accessors"].extend([
                {"bufferView": 6, "componentType": 5123, "count": len(skin), "type": "VEC4"},
                {"bufferView": 7, "componentType": 5126, "count": len(skin), "type": "VEC4"},
            ])
            prim["attributes"].update(JOINTS_0=5, WEIGHTS_0=6)
            # Names only: the mod reads the bones' rest pose from the live horse.
            gj["nodes"].extend({"name": n} for n in JOINTS)
            gj["nodes"][0]["skin"] = 0
            gj["skins"] = [{"joints": list(range(1, len(JOINTS) + 1))}]
            gj["scenes"][0]["nodes"] = list(range(len(JOINTS) + 1))
    js = json.dumps(gj, separators=(",", ":")).encode()
    while len(js) % 4:
        js += b" "
    while len(blob) % 4:
        blob.append(0)
    total = 12 + 8 + len(js) + 8 + len(blob)
    with open(dst, "wb") as f:
        f.write(struct.pack("<III", 0x46546C67, 2, total))
        f.write(struct.pack("<II", len(js), 0x4E4F534A) + js)
        f.write(struct.pack("<II", len(blob), 0x004E4942) + bytes(blob))
    print("wrote", dst)


if __name__ == "__main__":
    main()
