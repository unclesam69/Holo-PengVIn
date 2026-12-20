#!/usr/bin/env python3
"""Make a denser copy of a skinned GLB with the same shape, for testing mesh size limits.

    python3 -I tools/densify_glb.py IN.glb OUT.glb TARGET_TRIANGLES

The largest triangles are split in four at their edge midpoints (shared between neighbours)
until the triangle count reaches TARGET_TRIANGLES. New vertices blend their edge's normal, UV
and skin weights (top four influences, renormalised). Only single-primitive meshes with
POSITION, NORMAL, TEXCOORD_0, JOINTS_0 and WEIGHTS_0 are handled (as Holo.glb is).
"""
import json
import struct
import sys

import numpy as np


def read_glb(path):
    d = open(path, "rb").read()
    jl = struct.unpack_from("<I", d, 12)[0]
    j = json.loads(d[20 : 20 + jl])
    off = 20 + jl
    bl = struct.unpack_from("<I", d, off)[0]
    return j, bytearray(d[off + 8 : off + 8 + bl])


DT = {5126: np.float32, 5123: np.uint16, 5125: np.uint32, 5121: np.uint8}
N = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}


def accessor(j, b, i):
    a = j["accessors"][i]
    v = j["bufferViews"][a["bufferView"]]
    dt = np.dtype(DT[a["componentType"]])
    n = N[a["type"]]
    start = v.get("byteOffset", 0) + a.get("byteOffset", 0)
    stride = v.get("byteStride", 0) or dt.itemsize * n
    rows = np.frombuffer(bytes(b), dtype=np.uint8, count=stride * (a["count"] - 1) + dt.itemsize * n, offset=start)
    out = np.empty((a["count"], n), dtype=dt)
    for r in range(a["count"]):
        out[r] = np.frombuffer(rows[r * stride : r * stride + dt.itemsize * n].tobytes(), dtype=dt)
    return out


def main():
    src, dst, target = sys.argv[1], sys.argv[2], int(sys.argv[3])
    j, b = read_glb(src)
    prim = j["meshes"][0]["primitives"][0]
    at = prim["attributes"]
    pos = accessor(j, b, at["POSITION"]).astype(np.float64)
    nrm = accessor(j, b, at["NORMAL"]).astype(np.float64)
    uv = accessor(j, b, at["TEXCOORD_0"]).astype(np.float64)
    jnt = accessor(j, b, at["JOINTS_0"]).astype(np.int64)
    wgt = accessor(j, b, at["WEIGHTS_0"]).astype(np.float64)
    idx = accessor(j, b, prim["indices"]).reshape(-1, 3).astype(np.int64)

    tris = [tuple(t) for t in idx]
    need = max(0, (target - len(tris) + 2) // 3)
    area = np.linalg.norm(np.cross(pos[idx[:, 1]] - pos[idx[:, 0]], pos[idx[:, 2]] - pos[idx[:, 0]]), axis=1)
    split = set(np.argsort(-area)[:need].tolist())

    P, Nn, U, J, W = [list(x) for x in (pos, nrm, uv, jnt, wgt)]
    mid = {}

    def midpoint(a, c):
        key = (min(a, c), max(a, c))
        if key in mid:
            return mid[key]
        P.append((pos[a] + pos[c]) / 2)
        n = nrm[a] + nrm[c]
        Nn.append(n / (np.linalg.norm(n) or 1.0))
        U.append((uv[a] + uv[c]) / 2)
        inf = {}
        for v in (a, c):
            for k in range(4):
                if wgt[v][k] > 0:
                    inf[int(jnt[v][k])] = inf.get(int(jnt[v][k]), 0.0) + wgt[v][k] / 2
        top = sorted(inf.items(), key=lambda e: -e[1])[:4]
        s = sum(w for _, w in top) or 1.0
        J.append([t[0] for t in top] + [0] * (4 - len(top)))
        W.append([t[1] / s for t in top] + [0.0] * (4 - len(top)))
        mid[key] = len(P) - 1
        return mid[key]

    out = []
    for i, (a, c, e) in enumerate(tris):
        if i not in split:
            out.append((a, c, e))
            continue
        ac, ce, ea = midpoint(a, c), midpoint(c, e), midpoint(e, a)
        out += [(a, ac, ea), (ac, c, ce), (ea, ce, e), (ac, ce, ea)]
    if len(P) > 65535:
        sys.exit(f"{len(P)} vertices: over the 16-bit index limit")

    def add(arr, ctype, typ, minmax=False):
        data = np.ascontiguousarray(arr, dtype=DT[ctype]).tobytes()
        while len(b) % 4:
            b.append(0)
        j["bufferViews"].append({"buffer": 0, "byteOffset": len(b), "byteLength": len(data)})
        b.extend(data)
        acc = {"bufferView": len(j["bufferViews"]) - 1, "componentType": ctype, "count": len(arr) if typ != "SCALAR" else arr.size, "type": typ}
        if minmax:
            acc["min"] = np.min(arr, axis=0).tolist()
            acc["max"] = np.max(arr, axis=0).tolist()
        j["accessors"].append(acc)
        return len(j["accessors"]) - 1

    at["POSITION"] = add(np.array(P), 5126, "VEC3", True)
    at["NORMAL"] = add(np.array(Nn), 5126, "VEC3")
    at["TEXCOORD_0"] = add(np.array(U), 5126, "VEC2")
    at["JOINTS_0"] = add(np.array(J), 5123, "VEC4")
    at["WEIGHTS_0"] = add(np.array(W), 5126, "VEC4")
    prim["indices"] = add(np.array(out).reshape(-1), 5123, "SCALAR")
    j["buffers"][0]["byteLength"] = len(b)

    js = json.dumps(j, separators=(",", ":")).encode()
    js += b" " * (-len(js) % 4)
    while len(b) % 4:
        b.append(0)
    total = 12 + 8 + len(js) + 8 + len(b)
    with open(dst, "wb") as f:
        f.write(struct.pack("<III", 0x46546C67, 2, total))
        f.write(struct.pack("<II", len(js), 0x4E4F534A) + js)
        f.write(struct.pack("<II", len(b), 0x004E4942) + bytes(b))
    print(f"{dst}: {len(P)} vertices, {len(out)} triangles (from {len(pos)} / {len(tris)})")


if __name__ == "__main__":
    main()
