#!/usr/bin/env python3
"""Turns an RDR2 vehicle exported by openRAGE (`openrage model <x.yft> --export x.glb`) into the
GLB for the vehicle mesh swap.

    python3 tools/rdr2_vehicle_glb.py IN.glb OUT.glb [--drop splinters,fragwood] [--blur 6] [--atlas] [--low-seat]

- Axes: openRAGE keeps RDR2's own (X right, Y forward, Z up); the output is plain glTF (Y up,
  facing +Z), which the mod's loader turns into vehicle space.
- Every mesh node is placed with its node matrix (the wheels are separate nodes), skinning ignored
  (the bind pose is the model's rest shape).
- Materials whose name contains one of `--drop` are left out (RDR2's broken-wagon pieces).
- With --atlas the cart uses embedded textures, an articulated yoke and four animated wheels.
- For Cart06 on a caddy, --atlas --low-seat lowers the bench into the driver's reach.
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
        gj["materials"] = [{"name": "CartAtlasV3" if low else "CartAtlasV2", "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}}]
        prim = gj["meshes"][0]["primitives"][0]
        prim["attributes"]["TEXCOORD_0"] = 4
        prim["material"] = 0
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
