#!/usr/bin/env python3
"""Build a full-detail Holo: Holo.glb's rig and posing, with the original hair, ears and eyes.

    python3 tools/full_detail.py CONVERTER_DIR PMX Holo.glb OUT.glb

The release's Holo.glb (made by converter/build.py) re-meshed the hair, fox ears and eye pieces
more coarsely to fit the old budget: 15,745 of the PMX's 19,545 visible triangles remain. This
puts every original triangle back. The re-meshed parts' vertices are rebuilt from the PMX, placed
by the transform that maps the original face onto Holo.glb's (fitted on the head's untouched
vertices), with the converter's own UVs (Holo.tex is its atlas) and skin weights. Everything else
is Holo.glb's, unchanged. The vertex count and order stay the same.
"""
import json
import runpy
import struct
import sys

import numpy as np

RESTORE = {"Head - highlight", "Head - pupil", "Material 1", "Foxy Ears"}

conv, pmx, src, dst = sys.argv[1:5]
sys.argv = ["prepare.py", pmx]
sys.path.insert(0, conv)
g = runpy.run_path(f"{conv}/prepare.py")
ref_pos = np.asarray(g["pos"], dtype=np.float64)
ref_nrm = np.asarray(g["norm"], dtype=np.float64)
ref_uv = np.asarray(g["coords"], dtype=np.float64)
ref_j, ref_w = np.asarray(g["jw"]), np.asarray(g["ww"])
faces = np.asarray(g["faces"])

mat_of = [name for name, tid, diff, flags, face in g["mats"] if diff[3] != 0 for _ in range(len(face))]
restore = {n for n in set(mat_of) if n in RESTORE or n.startswith("Hairs")}
vmat = np.full(len(ref_pos), "", dtype=object)
for t, m in zip(faces, mat_of):
    vmat[t] = m
affected = np.array([m in restore for m in vmat])

d = open(src, "rb").read()
jl = struct.unpack_from("<I", d, 12)[0]
j = json.loads(d[20 : 20 + jl])
b = bytearray(d[20 + jl + 8 :])
prim = j["meshes"][0]["primitives"][0]


def view(i, dt, n):
    a = j["accessors"][i]
    v = j["bufferViews"][a["bufferView"]]
    off = v.get("byteOffset", 0) + a.get("byteOffset", 0)
    return np.frombuffer(b, dtype=dt, count=a["count"] * n, offset=off).reshape(-1, n).copy(), off


at = prim["attributes"]
pos, pos_off = view(at["POSITION"], "<f4", 3)
nrm, nrm_off = view(at["NORMAL"], "<f4", 3)
uv, uv_off = view(at["TEXCOORD_0"], "<f4", 2)
jt, jt_off = view(at["JOINTS_0"], "<u2", 4)
wt, wt_off = view(at["WEIGHTS_0"], "<f4", 4)
assert len(pos) == len(ref_pos), "vertex count differs from the PMX reference"

# Similarity transform (scale, rotation, offset) of the head, fitted on the head's own vertices
# that the re-mesh left alone (face skin, mouth, teeth, nose...).
head_joint = ref_j[:, 0] == 4
fit = head_joint & ~affected
P, Q = ref_pos[fit], pos[fit].astype(np.float64)
pc, qc = P.mean(0), Q.mean(0)
U, S, Vt = np.linalg.svd((P - pc).T @ (Q - qc))
D = np.diag([1, 1, np.sign(np.linalg.det(U @ Vt))])
R = (U @ D @ Vt).T
s = np.trace(np.diag(S) @ D) / ((P - pc) ** 2).sum()
t = qc - s * (R @ pc)
resid = np.linalg.norm((s * (R @ P.T)).T + t - Q, axis=1)
print(f"head fit on {fit.sum()} vertices: scale {s:.4f}, residual mean {resid.mean() * 1000:.1f} mm, max {resid.max() * 1000:.1f} mm")

new_pos = pos.astype(np.float64).copy()
new_nrm = nrm.astype(np.float64).copy()
new_pos[affected] = (s * (R @ ref_pos[affected].T)).T + t
n = (R @ ref_nrm[affected].T).T
new_nrm[affected] = n / np.maximum(np.linalg.norm(n, axis=1, keepdims=True), 1e-9)
new_uv = uv.astype(np.float64).copy()
new_uv[affected] = ref_uv[affected]
new_j, new_w = jt.copy(), wt.copy()
new_j[affected] = ref_j[affected]
new_w[affected] = ref_w[affected]


def put(off, arr, dt):
    data = np.ascontiguousarray(arr, dtype=dt).tobytes()
    b[off : off + len(data)] = data


put(pos_off, new_pos, "<f4")
put(nrm_off, new_nrm, "<f4")
put(uv_off, new_uv, "<f4")
put(jt_off, new_j, "<u2")
put(wt_off, new_w, "<f4")
pa = j["accessors"][at["POSITION"]]
pa["min"], pa["max"] = new_pos.min(0).tolist(), new_pos.max(0).tolist()

# The full original index buffer (the converter's winding), appended as a new view.
idx = np.ascontiguousarray(faces.reshape(-1), dtype="<u2").tobytes()
while len(b) % 4:
    b.append(0)
j["bufferViews"].append({"buffer": 0, "byteOffset": len(b), "byteLength": len(idx), "target": 34963})
b.extend(idx)
j["accessors"].append({"bufferView": len(j["bufferViews"]) - 1, "componentType": 5123, "count": faces.size, "type": "SCALAR"})
prim["indices"] = len(j["accessors"]) - 1
while len(b) % 4:
    b.append(0)
j["buffers"][0]["byteLength"] = len(b)

js = json.dumps(j, separators=(",", ":")).encode()
js += b" " * (-len(js) % 4)
with open(dst, "wb") as f:
    f.write(struct.pack("<III", 0x46546C67, 2, 12 + 8 + len(js) + 8 + len(b)))
    f.write(struct.pack("<II", len(js), 0x4E4F534A) + js)
    f.write(struct.pack("<II", len(b), 0x004E4942) + bytes(b))
print(f"{dst}: {len(pos)} vertices, {len(faces)} triangles; {affected.sum()} vertices rebuilt from the PMX ({', '.join(sorted(restore))})")
