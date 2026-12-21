#!/usr/bin/env python3
"""Build a full-detail Holo: Holo.glb's rig and posing, with the original hair, ears and eyes.

    python3 tools/full_detail.py CONVERTER_DIR PMX Holo.glb OUT.glb [--release-hair] [--smooth-hair] [--smooth-body] [--fit-hair]

The release's Holo.glb (made by converter/build.py) re-meshed the hair, fox ears and eye pieces
more coarsely to fit the old budget: 15,745 of the PMX's 19,545 visible triangles remain. This
puts every original triangle back. The re-meshed parts' vertices are rebuilt from the PMX, placed
by the transform that maps the original face onto Holo.glb's (fitted on the head's untouched
vertices), with the converter's own UVs (Holo.tex is its atlas) and skin weights. Everything else
is Holo.glb's, unchanged. The original vertices keep their order.

--smooth-hair: one round of Loop subdivision on the hair (each hair triangle becomes four, the
strands rounded off; welded across UV seams so the strands don't crease there). New vertices are
appended after the original ones.

--fit-hair: soften the grooves of the MMD hair, taper it and fit the side locks around the
shoulders. Use with --smooth-hair --head-scale 0.87 --mouth-shift -0.017,-0.0096.
--hair-physics (with --release-hair): weight the release hair to the head only, for the mod's
hair physics (without physics, keep its own head/spine weights).
--release-hair: keep Holo.glb's own (re-meshed) hair instead of the PMX's; the eyes and ears are
still restored. --smooth-body: the same subdivision on the dress, arms, hands, legs, tail and
pendant (not the face, so its features stay sharp).
"""
import json
import runpy
import struct
import sys

import numpy as np

RESTORE = {"Head - highlight", "Head - pupil", "Material 1", "Foxy Ears"}

conv, pmx, src, dst = sys.argv[1:5]
SMOOTH = "--smooth-hair" in sys.argv[5:]
SMOOTH_BODY = "--smooth-body" in sys.argv[5:]
RELEASE_HAIR = "--release-hair" in sys.argv[5:]
ARGS = list(sys.argv[5:])  # sys.argv is replaced below for the converter
BODY = {"Dress", "Body -legs", "Body -hand", "Tails", "neckle-pocket"}


def opt(name, default=None):
    a = ARGS
    return a[a.index(name) + 1] if name in a and a.index(name) + 1 < len(a) else default


HEAD_SCALE = float(opt("--head-scale", "1"))
if "--fit-hair" in ARGS and not (not RELEASE_HAIR and SMOOTH and HEAD_SCALE == 0.87
        and tuple(map(float, opt("--mouth-shift", "0,0").split(","))) == (-0.017, -0.0096) and "--hair-physics" not in ARGS):
    sys.exit("--fit-hair requires the smoothed MMD hair and documented head settings without --release-hair or --hair-physics")


def is_hair_mat(m):
    return m.startswith("Hairs") or m == "Material 1"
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
# The head fit always leaves out every re-meshed part.
fit_exclude = affected.copy()
if RELEASE_HAIR:
    restore = {n for n in restore if not is_hair_mat(n)}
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
fit = head_joint & ~fit_exclude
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
N0 = len(new_pos)

if RELEASE_HAIR:
    # Holo.glb's hair triangles (all three corners on hair vertices) replace the PMX's.
    ia = j["accessors"][prim["indices"]]
    iv = j["bufferViews"][ia["bufferView"]]
    rel = np.frombuffer(bytes(b), dtype="<u2", count=ia["count"], offset=iv.get("byteOffset", 0) + ia.get("byteOffset", 0)).reshape(-1, 3)
    hv = np.array([is_hair_mat(m) for m in vmat])
    rel_hair = rel[hv[rel].all(1)]
    keep = [not is_hair_mat(m) for m in mat_of]
    faces = np.concatenate([faces[keep], rel_hair])
    mat_of = [m for m, k in zip(mat_of, keep) if k] + [vmat[t[0]] for t in rel_hair]
    print(f"release hair: {len(rel_hair)} triangles from {src}")


def blend_weights(x, y):
    acc = {}
    for jj, ww in list(zip(new_j[x], new_w[x])) + list(zip(new_j[y], new_w[y])):
        if ww > 0:
            acc[int(jj)] = acc.get(int(jj), 0.0) + ww / 2
    top = sorted(acc.items(), key=lambda e: -e[1])[:4]
    tot = sum(w for _, w in top) or 1.0
    return [k for k, _ in top] + [0] * (4 - len(top)), [w / tot for _, w in top] + [0.0] * (4 - len(top))


def loop_subdivide(pick):
    """One Loop subdivision round on the triangles whose material `pick` accepts (welded by position)."""
    global new_pos, new_nrm, new_uv, new_j, new_w, faces, mat_of, vmat
    from collections import defaultdict

    hair_face = np.array([pick(m) for m in mat_of])
    key = np.round(new_pos / 1e-5).astype(np.int64)
    _, weld = np.unique(key, axis=0, return_inverse=True)
    weld = weld.reshape(-1)
    nw = weld.max() + 1
    wpos = np.zeros((nw, 3))
    wpos[weld] = new_pos
    used_other = np.zeros(nw, bool)
    used_other[weld[faces[~hair_face].reshape(-1)]] = True
    opp = defaultdict(list)
    nbr = defaultdict(set)
    for a, bb, c in faces[hair_face]:
        for x, y, z in ((a, bb, c), (bb, c, a), (c, a, bb)):
            wx, wy = weld[x], weld[y]
            opp[(min(wx, wy), max(wx, wy))].append(weld[z])
            nbr[wx].add(wy)
            nbr[wy].add(wx)
    bnbr = defaultdict(list)
    for (wx, wy), o in opp.items():
        if len(o) != 2:
            bnbr[wx].append(wy)
            bnbr[wy].append(wx)
    # Smoothed positions of the existing (welded) hair vertices.
    moved = wpos.copy()
    for w, ns in nbr.items():
        if used_other[w]:
            continue
        if w in bnbr:
            if len(bnbr[w]) == 2:
                moved[w] = 0.75 * wpos[w] + 0.125 * (wpos[bnbr[w][0]] + wpos[bnbr[w][1]])
            continue
        n = len(ns)
        beta = 3 / 16 if n == 3 else 3 / (8 * n)
        moved[w] = (1 - n * beta) * wpos[w] + beta * wpos[list(ns)].sum(0)
    # New vertices on the edges, one per original vertex pair (UV seams stay split).
    P, Nn, Uv, Jt, Wt, Vm = [list(x) for x in (new_pos, new_nrm, new_uv, new_j, new_w, vmat)]
    edge_vert = {}

    def edge(x, y):
        k = (min(x, y), max(x, y))
        if k in edge_vert:
            return edge_vert[k]
        wx, wy = weld[x], weld[y]
        o = opp[(min(wx, wy), max(wx, wy))]
        if len(o) == 2:
            p = 0.375 * (wpos[wx] + wpos[wy]) + 0.125 * (wpos[o[0]] + wpos[o[1]])
        else:
            p = 0.5 * (wpos[wx] + wpos[wy])
        P.append(p)
        Nn.append(new_nrm[x] + new_nrm[y])
        Uv.append(0.5 * (new_uv[x] + new_uv[y]))
        jj, ww = blend_weights(x, y)
        Jt.append(jj)
        Wt.append(ww)
        Vm.append(vmat[x])
        edge_vert[k] = len(P) - 1
        return edge_vert[k]

    out_faces, out_mats = [], []
    for f, m, h in zip(faces, mat_of, hair_face):
        if not h:
            out_faces.append(f)
            out_mats.append(m)
            continue
        a, bb, c = (int(x) for x in f)
        ab, bc, ca = edge(a, bb), edge(bb, c), edge(c, a)
        for tri in ((a, ab, ca), (ab, bb, bc), (ca, bc, c), (ab, bc, ca)):
            out_faces.append(tri)
            out_mats.append(m)
    new_pos = np.array(P)
    hair_v = np.zeros(len(new_pos), bool)
    hair_v[np.array(out_faces)[[pick(m) for m in out_mats]].reshape(-1)] = True
    orig = np.arange(len(weld))
    new_pos[orig[hair_v[: len(weld)]]] = moved[weld[hair_v[: len(weld)]]]
    new_uv, new_j, new_w, vmat = np.array(Uv), np.array(Jt), np.array(Wt), np.array(Vm, dtype=object)
    faces, mat_of = np.array(out_faces), out_mats
    # Smooth normals on the hair from the new surface, keeping each vertex's side.
    old_n = np.array(Nn)
    key = np.round(new_pos / 1e-5).astype(np.int64)
    _, w2 = np.unique(key, axis=0, return_inverse=True)
    w2 = w2.reshape(-1)
    acc = np.zeros((w2.max() + 1, 3))
    hf = faces[[pick(m) for m in mat_of]]
    fn = np.cross(new_pos[hf[:, 1]] - new_pos[hf[:, 0]], new_pos[hf[:, 2]] - new_pos[hf[:, 0]])
    for k in range(3):
        np.add.at(acc, w2[hf[:, k]], fn)
    nn = acc[w2]
    nn /= np.maximum(np.linalg.norm(nn, axis=1, keepdims=True), 1e-12)
    side = np.sign(np.einsum("ij,ij->i", nn, old_n))
    side[side == 0] = 1
    nn *= side[:, None]
    old_n /= np.maximum(np.linalg.norm(old_n, axis=1, keepdims=True), 1e-12)
    new_nrm = np.where(hair_v[:, None], nn, old_n)
    print(f"smoothed: {hair_face.sum()} -> {hair_face.sum() * 4} triangles, {len(new_pos) - len(weld)} new vertices")


if SMOOTH:
    loop_subdivide(is_hair_mat)
if SMOOTH_BODY:
    loop_subdivide(lambda m: m in BODY)
if len(new_pos) > 65535:
    sys.exit(f"{len(new_pos)} vertices: over the 16-bit index limit")
# Hair rig for the mod's hair physics (written beside OUT.glb as OUT.hair): the PMX's hair bone
# chains (the converter put every hair bone on Head; the vertices stay on Head here, the mod bends
# them along the simulated chains). One chain per hair bone hanging off the head (the ears stay
# rigid): its bones' positions, extended to the farthest of its vertices. Each vertex goes to the
# chain carrying most of its weight, when hair bones carry at least half of it.
bones = g["bones"]
pmx_j = np.asarray(g["J"])[np.asarray(g["ids"])]
pmx_w = np.asarray(g["W"])[np.asarray(g["ids"])]
HEAD_BONE = 8
roots = [i for i, b in enumerate(bones) if b[3] == HEAD_BONE and 92 <= i <= 118]
family = {}
for r in roots:
    stack = [r]
    while stack:
        c = stack.pop()
        family[c] = r
        stack += [i for i, b in enumerate(bones) if b[3] == c]


def to_glb(p):
    return s * (R @ g["world"](np.asarray(p, dtype=np.float64))) + t


vchain = np.full(len(new_pos), -1)
for v in range(N0):
    acc = {}
    for jb, wb in zip(pmx_j[v], pmx_w[v]):
        if wb > 0 and int(jb) in family:
            acc[family[int(jb)]] = acc.get(family[int(jb)], 0.0) + wb
    if acc and sum(acc.values()) >= 0.5:
        vchain[v] = roots.index(max(acc, key=acc.get))

def chain_points(r):
    pts, c = [], r
    while True:
        pts.append(to_glb(bones[c][2]))
        kids = [i for i, b in enumerate(bones) if b[3] == c and i in family]
        if not kids:
            break
        c = kids[0]
    return pts


def extend(pts, vs):
    d = (pts[-1] - pts[-2]) if len(pts) > 1 else (vs.mean(0) - pts[0])
    d = d / max(np.linalg.norm(d), 1e-9)
    reach = float(((vs - pts[-1]) @ d).max())
    return pts + [pts[-1] + d * (reach + 0.01)] if reach > 0.01 else pts


def poly_dist(v, pts):
    best = 1e9
    for k in range(len(pts) - 1):
        a, b = pts[k], pts[k + 1]
        ab = b - a
        f = np.clip(((v - a) @ ab) / max(ab @ ab, 1e-12), 0, 1)
        best = min(best, np.linalg.norm(v - (a + ab * f)))
    return best


# Hair glued to the head in the PMX (the shell down to the shoulders, the strands' upper parts)
# joins the nearest chain below the chin; the mod keeps it rigid near the scalp.
CHIN = 1.62
first = [extend(chain_points(r), new_pos[vchain == ci]) if (vchain == ci).any() else chain_points(r) for ci, r in enumerate(roots)]
is_hair = np.array([m.startswith("Hairs") or m == "Material 1" for m in vmat])
for v in np.nonzero(is_hair & (vchain < 0) & (new_pos[:, 1] < CHIN))[0]:
    d = [poly_dist(new_pos[v], pts) if len(pts) > 1 else 1e9 for pts in first]
    if min(d) < 0.25:
        vchain[v] = int(np.argmin(d))

left = is_hair & (vchain < 0) & (new_pos[:, 1] < CHIN)
print(f"unassigned hair below the chin: {left.sum()}", np.round(np.percentile(new_pos[left], [0, 50, 100], axis=0), 2).tolist() if left.any() else "")
hair_lines = ["holo-hair 1"]
for ci, r in enumerate(roots):
    vs = new_pos[vchain == ci]
    if len(vs) == 0:
        continue
    pts = extend(chain_points(r), vs)
    # Resample to points about 6 cm apart along the chain.
    seg = [np.linalg.norm(pts[k + 1] - pts[k]) for k in range(len(pts) - 1)]
    total = sum(seg)
    n = int(np.clip(round(total / 0.06), 2, 12)) + 1
    out_pts = []
    for q in np.linspace(0, total, n):
        k, run = 0, 0.0
        while k < len(seg) - 1 and run + seg[k] < q:
            run += seg[k]
            k += 1
        f = (q - run) / max(seg[k], 1e-9)
        out_pts.append(pts[k] + (pts[k + 1] - pts[k]) * min(f, 1.0))
    hair_lines.append(f"chain {bones[r][1]} " + " ".join(f"{x:.5f}" for p in out_pts for x in p))
    hair_lines.append("v " + " ".join(str(i) for i in np.nonzero(vchain == ci)[0]))
open(dst[: -len(".glb")] + ".hair", "w").write("\n".join(hair_lines) + "\n")
print(f"hair rig: {len(roots)} chains, {(vchain >= 0).sum()} hair vertices -> {dst[:-4]}.hair")


# Face shapes (blink, vowels, smile, winks) from the PMX's vertex morphs, as glb-space offsets on
# the glb's vertices (each glb vertex is PMX vertex ids[k]; the head is the PMX's scaled by s, R).
FACE_MORPHS = {"まばたき": "blink", "ウィンク": "wink_l", "ウィンク右": "wink_r", "あ": "a", "い": "i",
               "う": "u", "え": "e", "お": "o", "にっこり": "smile", "笑い": "eye_smile"}
pm = runpy.run_path(f"{conv}/pmx.py", run_name="pmxlib")
pf, pval, ptxt, pget = pm["f"], pm["val"], pm["txt"], pm["get"]
morphs = []
for _ in range(pval()):
    name, _en = ptxt(), ptxt()
    _panel, typ = pget("2B")
    cnt = pval()
    if typ == 1:
        ent = [(pval({1: "B", 2: "H", 4: "i"}[pm["v"]]), *pget("3f")) for _ in range(cnt)]
    elif typ == 0:
        ent = [(pval({1: "b", 2: "h", 4: "i"}[pm["mo"]]), pval("f")) for _ in range(cnt)]
    else:
        size = {2: pm["b"] + 28, 3: pm["v"] + 16, 4: pm["v"] + 16, 5: pm["v"] + 16, 6: pm["v"] + 16, 7: pm["v"] + 16,
                8: pm["m"] + 1 + 28 * 4, 9: pm["mo"] + 4, 10: pm["rb"] + 1 + 24}[typ]
        pf.read(cnt * size)
        ent = []
    morphs.append((name, typ, ent))


def morph_offsets(mi, w=1.0, depth=0):
    name, typ, ent = morphs[mi]
    out = {}
    if typ == 1:
        for vi, x, y, z in ent:
            out[vi] = out.get(vi, 0) + np.array([x, y, z]) * w
    elif typ == 0 and depth < 4:
        for sub_i, sw in ent:
            for vi, d in morph_offsets(sub_i, w * sw, depth + 1).items():
                out[vi] = out.get(vi, 0) + d
    return out


ids = np.asarray(g["ids"])
by_pmx = {}
for k, pv in enumerate(ids):
    by_pmx.setdefault(int(pv), []).append(k)
flip = np.array([-1.0, 1.0, -1.0])
lines = ["holo-morph 1"]
morph_data = []
for mi, (name, typ, _) in enumerate(morphs):
    if name not in FACE_MORPHS:
        continue
    offs = morph_offsets(mi)
    parts = []
    for pv, d in offs.items():
        dg = s * (R @ (d * flip * 0.108))
        if np.linalg.norm(dg) < 1e-5:
            continue
        for k in by_pmx.get(pv, []):
            parts.append((k, dg))
    morph_data.append((FACE_MORPHS[name], parts))
    print(f"face shape {FACE_MORPHS[name]}: {len(parts)} vertices")
# Vertices the mod leaves on their own bones (no borrowed helper weights or joint correction):
# the necklace pouch and its strap.
rigid = [k for k in range(len(vmat)) if vmat[k] == "neckle-pocket"]
print(f"rigid (necklace): {len(rigid)} vertices")



def append(arr, dt, ctype, typ, target):
    data = np.ascontiguousarray(arr, dtype=dt).tobytes()
    while len(b) % 4:
        b.append(0)
    j["bufferViews"].append({"buffer": 0, "byteOffset": len(b), "byteLength": len(data), "target": target})
    b.extend(data)
    count = len(arr) if typ != "SCALAR" else np.asarray(arr).size
    j["accessors"].append({"bufferView": len(j["bufferViews"]) - 1, "componentType": ctype, "count": count, "type": typ})
    return len(j["accessors"]) - 1


if (RELEASE_HAIR or "--fit-hair" in ARGS) and "--hair-physics" not in ARGS:
    # Without physics: the hair turns with the head down to the shoulders, and below them shares
    # its weight with the upper back more and more (55% at the tips), so a head turn carries the
    # whole hair instead of leaving the lower half glued to the back.
    hv = np.array([is_hair_mat(m) for m in vmat])
    y = new_pos[: len(vmat), 1]
    t = np.clip((1.40 - y) / (1.40 - 1.02), 0.0, 1.0)
    spine = 0.55 * t * t * (3 - 2 * t)
    new_j[hv] = [4, 3, 0, 0]
    new_w[hv] = np.stack([1 - spine, spine, np.zeros_like(spine), np.zeros_like(spine)], 1)[hv]
    print(f"weighted hair: {hv.sum()} vertices on the head, blending to the upper back below the shoulders")
if RELEASE_HAIR and "--hair-physics" in ARGS:
    # The release hair is partly weighted to the upper spine; the mod's hair physics needs every
    # hair vertex to ride the head alone (it moves the strands itself), so it gets the head only.
    hv = np.array([is_hair_mat(m) for m in vmat])
    new_j[hv] = [4, 0, 0, 0]
    new_w[hv] = [1.0, 0.0, 0.0, 0.0]
    print(f"weighted hair: {hv.sum()} vertices weighted to the head only")


# --head-scale S: the head (everything on the head bone, by its weight) scaled by S about a point
# chosen so the mouth moves by --mouth-shift DY,DZ (glb units; the game's mouth minus ours).
factor = np.ones(len(new_pos))
if HEAD_SCALE != 1.0:
    dy, dz = (float(x) for x in opt("--mouth-shift", "0,0").split(","))
    a_verts = [k for name, parts in morph_data if name == "a" for k, _ in parts]
    mouth = new_pos[a_verts].mean(0)
    target = mouth + np.array([0.0, dy, dz])
    pivot = (target - HEAD_SCALE * mouth) / (1 - HEAD_SCALE)
    wh = np.zeros(len(new_pos))
    for slot in range(4):
        wh += np.where(new_j[:, slot] == 4, new_w[:, slot], 0.0)
    moved = pivot + HEAD_SCALE * (new_pos - pivot)
    disp = wh[:, None] * (moved - new_pos)
    # Hair keeps its length and width: above eye level it scales with the head; below, each strand
    # follows the scalp above it, blending to the move of the head's centre 25 cm further down.
    hair = np.zeros(len(new_pos), bool)
    hair[: len(vmat)] = [is_hair_mat(m) for m in vmat]
    eyes = [k for name, parts in morph_data if name == "blink" for k, _ in parts]
    ycap = new_pos[eyes, 1].mean()
    cap = new_pos.copy()
    cap[:, 1] = np.maximum(cap[:, 1], ycap)
    cap_disp = (HEAD_SCALE - 1) * (cap - pivot)
    centre = new_pos[hair & (new_pos[:, 1] > ycap)].mean(0)
    centre_disp = (HEAD_SCALE - 1) * (centre - pivot)
    u = np.clip((ycap - new_pos[:, 1]) / 0.25, 0.0, 1.0)[:, None]
    hair_disp = (1 - u) * cap_disp + u * centre_disp
    disp[hair] = hair_disp[hair]
    new_pos = new_pos + disp
    wh = np.where(hair, 1.0, wh)  # face-shape offsets: none on hair
    factor = 1 - wh + wh * HEAD_SCALE
    print(f"head scaled by {HEAD_SCALE} about {np.round(pivot, 3).tolist()}: mouth {np.round(mouth, 3).tolist()} -> {np.round(new_pos[a_verts].mean(0), 3).tolist()} ({(wh > 0.01).sum()} vertices)")
if "--fit-hair" in ARGS:
    def ramp(a, b, x):
        u = np.clip((x - a) / (b - a), 0, 1)
        return u * u * (3 - 2 * u)

    # Keep continuous PMX strands from the part to the ends. Pull the flared
    # back locks in to the release silhouette and taper them toward the waist.
    x, y, z = new_pos[hv].T.copy()
    lower = ramp(1.56, 1.08, y)
    x *= 1 - 0.27 * lower
    z *= 1 - 0.18 * lower
    y -= 0.025 * lower
    # The side locks straddle the shoulder. Guide the front locks forward
    # and the rear locks behind the sleeve, fading back to the original tips.
    shoulder = ramp(1.775, 1.46, y) * ramp(1.11, 1.49, y)
    rear = ((vmat[hv] == "Hairs 0") | np.char.startswith(vmat[hv].astype(str), "Hairs -Back")).astype(float)
    side = ramp(0.055, 0.165, abs(x))
    z += shoulder * (1 - rear) * (0.023 + 0.028 * side)
    # Ease the sweep back from the temples. Let the outer layer keep its
    # depth behind the shoulder instead of flattening the locks together.
    depth = ramp(-0.035, -0.15, z)
    z -= shoulder * rear * (0.072 - 0.019 * depth - 0.037 * ramp(1.54, 1.39, y) * side)
    z -= lower * rear * (0.062 - 0.055 * depth)
    new_pos[hv] = np.stack([x, y, z], axis=1)
    # Let the head lead above the neck and preserve some motion at the ends.
    back = ramp(1.750, 1.455, y) * (0.635 + 0.215 * side)
    back += (0.55 - back) * ramp(1.32, 1.03, y)
    new_w[hv, 0] = 1 - back
    new_w[hv, 1] = back

    # Fit a shared local surface across neighbouring strands. Move only along
    # the surface normal, keeping UV seams together and preserving tip length.
    from itertools import product
    from collections import defaultdict
    locks = np.flatnonzero(hv & (vmat != "Material 1"))
    pts = new_pos[locks].copy()
    radius = 0.045
    cells = defaultdict(list)
    for i, cell in enumerate(np.floor(pts / radius).astype(int)):
        cells[tuple(cell)].append(i)
    for cell, members in cells.items():
        near = [k for d in product((-1, 0, 1), repeat=3)
                for k in cells.get(tuple(a + b for a, b in zip(cell, d)), ())]
        group = pts[near]
        for k in members:
            dp = group - pts[k]
            weight = np.maximum(0, 1 - np.einsum("ij,ij->i", dp, dp) / radius**2)**2
            mean = weight @ dp / weight.sum()
            rel = dp - mean
            vals, axes = np.linalg.eigh((rel * weight[:, None]).T @ rel)
            if vals[1] < 1e-8:
                continue
            normal = axes[:, 0]
            i = locks[k]
            old = new_nrm[i]
            dot = normal @ old
            if dot < 0:
                normal = -normal
            amount = 0.83 * ramp(0.75, 0.20, vals[0] / vals[1])
            new_pos[i] += normal * np.clip(mean @ normal, -0.006, 0.006) * amount
            n = old + (normal - old) * amount
            new_nrm[i] = n / max(np.linalg.norm(n), 1e-9)


for name, parts in morph_data:
    lines.append(f"morph {name} " + " ".join(f"{k} {dg[0] * factor[k]:.5f} {dg[1] * factor[k]:.5f} {dg[2] * factor[k]:.5f}" for k, dg in parts))
lines.append("rigid " + " ".join(str(k) for k in rigid))
open(dst[: -len(".glb")] + ".morph", "w").write("\n".join(lines) + "\n")


# Every attribute and the full index buffer (the converter's winding) as new views.
at["POSITION"] = append(new_pos, "<f4", 5126, "VEC3", 34962)
j["accessors"][at["POSITION"]].update(min=new_pos.min(0).tolist(), max=new_pos.max(0).tolist())
at["NORMAL"] = append(new_nrm, "<f4", 5126, "VEC3", 34962)
at["TEXCOORD_0"] = append(new_uv, "<f4", 5126, "VEC2", 34962)
at["JOINTS_0"] = append(new_j, "<u2", 5123, "VEC4", 34962)
at["WEIGHTS_0"] = append(new_w, "<f4", 5126, "VEC4", 34962)
prim["indices"] = append(faces.reshape(-1), "<u2", 5123, "SCALAR", 34963)
while len(b) % 4:
    b.append(0)
j["buffers"][0]["byteLength"] = len(b)

js = json.dumps(j, separators=(",", ":")).encode()
js += b" " * (-len(js) % 4)
with open(dst, "wb") as f:
    f.write(struct.pack("<III", 0x46546C67, 2, 12 + 8 + len(js) + 8 + len(b)))
    f.write(struct.pack("<II", len(js), 0x4E4F534A) + js)
    f.write(struct.pack("<II", len(b), 0x004E4942) + bytes(b))
print(f"{dst}: {len(new_pos)} vertices, {len(faces)} triangles; {affected.sum()} vertices rebuilt from the PMX ({', '.join(sorted(restore))})")
