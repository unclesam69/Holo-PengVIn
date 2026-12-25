#!/usr/bin/env python3
"""Make a playable Holo with physics joints out of a rigged VR model of her.

    python3 tools/vr_holo_rig.py dress  vr2_holo.glb        private/models/HoloDress  [--skeleton JSON]
    python3 tools/vr_holo_rig.py bakery vr1_Holo_Bakery.glb private/models/HoloBakery [--skeleton JSON]
    python3 tools/vr_holo_rig.py travel vr1_Holo.glb        private/models/HoloTravel [--skeleton JSON]
    python3 tools/vr_holo_rig.py myuri  vr2_myuri.glb       private/models/Myuri      [--skeleton JSON]

Writes OUT.glb, OUT.tex (4096 x 4096 colours) and OUT.morph (the face's shapes, see `face_shapes`;
--morph-only writes that one alone). Nothing of a game is in
here: the source is the owner's own export of a VR game he has (one glb per character, as an
AssetRipper prefab converts to: Unity bone names, blend shapes as morph targets), the skeleton is the
game character's, a list of [name, id, parent, place, rotation (xyzw), scale], parents first
(default: private/rdr2/tools/skeletons/v.json).

What happens to the model:
* She is brought into the game skeleton's rest pose, joint on joint, fingers and palms included, so the
  mod has nothing left to correct when it installs her. Trunk and skirt go through one smooth map of
  heights; arms, legs and fingers turn and stretch along their bones; the head keeps its shape.
  The game's shoulders are lower than hers: the head comes down with them, so her neck stays as long
  as the VR game drew it. The head's joint stays on the game's bone, a little higher in her head.
* Every triangle becomes four (but for eyes and mouth), with the new points on the curve the normals describe (curved PN
  triangles), so coarse silhouettes lose their corners. Points of the original stay where they are.
* Normals are made anew from the surface (the toon ones light half the face), hard edges stay hard.
* Bones of hair, tail, ears and pouch become chains, phys_<kind>_<name>_<k> with a weightless
  ..._end, and keep their weights. The skirt gets eight even columns of its own, numbered round the
  body, weighted by angle and length; whatever lies on it (sash, apron) moves with the same weights.
* Under the skirt the legs are thinner than the ones the cloth keeps clear of, and end above the knee.
* Myuri, Holo's daughter, has the same bones at 0.91 times the size: she is brought to Holo's first. The
  ends of her sash hang on chains, and she has no skirt.
* The apron, a picture on the skirt in the original, becomes a layer with an edge of its own; single
  sheets of cloth get an inside; a line closes the lips, as the VR game's outline did.
"""
import argparse
import io
import json
import os
import struct
import sys

import numpy as np
from PIL import Image

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from phys_rig import GLB, WIDTH, components, smooth, unit  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
MORPH_ONLY = False
Image.MAX_IMAGE_PIXELS = None

# ---- names -----------------------------------------------------------------------------------------

FINGERS = {"Thumb": ("00", "01", "02"), "Index": ("11", "12", "13"), "Middle": ("21", "22", "23"),
           "Ring": ("31", "32", "33"), "Pinky": ("41", "42", "43")}
ARM = (("Shoulder", "Clavicle"), ("Arm", "UpperArm"), ("ForeArm", "Forearm"), ("Hand", "Hand"))
LEG = (("UpLeg", "Thigh"), ("Leg", "Calf"), ("Foot", "Foot"), ("ToeBase", "Toe"))
PARENT = {"Hips": None, "Spine": "Hips", "Spine2": "Spine", "Spine3": "Spine2", "Head": "Spine3"}
GAME = {"Hips": "SKEL_Pelvis", "Spine": "SKEL_Spine0", "Spine2": "SKEL_Spine2", "Spine3": "SKEL_Spine3", "Head": "SKEL_Head"}
SOURCE = {"Head": "Head"}
# Which joints of ours take the weight of a source bone.
FOLD = {"Hips": {"Hips": 1}, "Spine": {"Spine": 1}, "Spine1": {"Spine": 0.5, "Spine2": 0.5}, "Spine2": {"Spine2": 1},
        "Spine3": {"Spine3": 1}, "Neck": {"Spine3": 0.6, "Head": 0.4}, "Neck1": {"Spine3": 0.2, "Head": 0.8}, "Head": {"Head": 1},
        "LeftPectoral": {"Spine3": 1}, "RightPectoral": {"Spine3": 1}}
for S, s in (("Left", "L"), ("Right", "R")):
    for names, first in ((ARM, "Spine3"), (LEG, "Hips")):
        up = first
        for a, b in names:
            SOURCE[f"{s}_{b}"] = S + a
            FOLD[S + a] = {f"{s}_{b}": 1}
            FOLD[f"Leaf{S}{a}Roll1"] = {f"{s}_{b}": 1}
            PARENT[f"{s}_{b}"] = up
            GAME[f"{s}_{b}"] = f"SKEL_{s}_{b}" + ("0" if b == "Toe" else "")
            up = f"{s}_{b}"
    for f, tags in FINGERS.items():
        up = f"{s}_Hand"
        FOLD[f"{S}InHand{f}"] = {up: 1}
        for k, t in enumerate(tags):
            j = f"SKEL_{s}_Finger{t}"
            SOURCE[j], GAME[j], PARENT[j] = f"{S}Hand{f}{k + 1}", j, up
            FOLD[f"{S}Hand{f}{k + 1}"] = {j: 1}
            up = j
for n in ("Brow_Left", "Brow_Right", "Tongue", "Tooth_Under", "Tooth_Upper"):
    FOLD["Face_" + n] = {"Head": 1}
BODY = list(PARENT)

SIDES = (("Left", "L"), ("Right", "R"))


def chain(kind, name, parent, bones, more=()):
    """`bones`: source bones that become joints; `more`: {source bone: joint number} for others."""
    return dict(kind=kind, name=name, parent=parent, bones=list(bones), more=dict(more))


def ears_and_tail():
    c = [chain("tail", "main", "Hips", [f"Tail_{k}" for k in range(1, 9)], {"Tail_9": 7})]
    c += [chain("ear", s, "Head", [f"Kemo_Ear_{S}_{k}" for k in (1, 2, 3)], {f"Kemo_Ear_{S}_4": 2}) for S, s in SIDES]
    return c + [chain("pouch", "bag", "Spine3", ["Mugi_Pouch_5"], {"Mugi_Pouch_6": 0})]


# `skirt`: she wears one (columns of its own, legs hidden under it); `sheet`: the picture that has skin, eyes,
# mouth and fur together (None: one picture each); `hair`: its colour, `strands`: how much lighter and darker,
# and warmer and colder, the strands in it are (coloured ones make white hair look dirty); `row`: long locks
# that hang side by side.
MODELS = {
    "dress": dict(
        skirt=True, sheet="Holo_Face", body="Holo_Body", hair=(214, 117, 63.0), strands=(0.045, 0.02),
        chains=ears_and_tail()
        + [chain("hair", f"bang{t}", "Head", [f"Hair_Front_{b}_{k}" for k in (1, 2)])
           for t, b in (("L2", "Left1"), ("L1", "Left2"), ("0", "Center"), ("R1", "Right2"), ("R2", "Right1"))]
        + [chain("hair", f"side{s}", "Head", [f"Hair_Side_{S}1_{k}" for k in (1, 2, 3)]) for S, s in SIDES]
        + [chain("hair", "braid", "Head", [f"Hair_Back_Center_{k}" for k in range(1, 8)], {"Hair_Back_Left_3": 0, "Hair_Back_Right_3": 0})],
        fold={"Mugi_Pouch_1": "Spine3", "Mugi_Pouch_2": "Spine3", "Mugi_Pouch_3": "Spine3", "Mugi_Pouch_4": "Spine3"},
        blink=("Eye_Close_Blink_L", "Eye_Close_Blink_R"), a=("Mouth_LipSync_Large",), o=("Mouth_LipSync_Medium",),
        extra={"i": ("Mouth_LipSync_Small",), "smile": ("Mouth_Smile_Close",), "eye_smile": ("Eye_Close_Smile_L", "Eye_Close_Smile_R")},
    ),
    "bakery": dict(
        # (The hair has no picture in the VR game either, one colour, 204 119 72; this is her ears' and tail's.)
        skirt=True, sheet=None, body="Holo_Bakery", hair=(208, 119, 60.0), strands=(0.045, 0.02),
        chains=ears_and_tail()
        + [chain("hair", f"bang{t}", "Head", [f"Hair_Front_{b}_1", f"Hair_Front_{b}_3"], {f"Hair_Front_{b}_2": 0, f"Hair_Front_{b}_4": 1})
           for t, b in (("L2", "Left1"), ("L1", "Left2"), ("0", "Center"), ("R1", "Right2"), ("R2", "Right1"))]
        + [chain("hair", f"front{s}", "Head", [f"Hair_Side_{S}1_{k}" for k in range(1, 6)]) for S, s in SIDES]
        + [chain("hair", f"side{s}", "Head", [f"Hair_Side_{S}2_{k}" for k in range(1, 7)]) for S, s in SIDES]
        + [chain("hair", f"back{t}", "Head", [f"Hair_Back_{b}_{k}" for k in range(1, 8)])
           for t, b in [("0", "Center")] + [(f"{s}{i}", f"{S}{i}") for S, s in SIDES for i in (1, 2, 3, 4)]],
        fold={"Hair_Back_Root": "Head", "Hair_Side_Root": "Head", "Hair_Front_Root": "Head",
              "Mugi_Pouch_1": "Spine3", "Mugi_Pouch_2": "Spine3", "Mugi_Pouch_3": "Spine3", "Mugi_Pouch_4": "Spine3"},
        blink=("Eye_Close_Blink_L", "Eye_Close_Blink_R"), a=("Mouth_SALSA_Large",), o=("Mouth_SALSA_Medium",),
        extra={"i": ("Mouth_SALSA_Small",), "smile": ("Mouth_Smile_Close",), "eye_smile": ("Eye_Close_Smile_L", "Eye_Close_Smile_R")},
    ),
    "myuri": dict(
        skirt=False, sheet="Myuri_Face", body="Myuri_Body", hair=(232, 232, 232.0), strands=(0.022, 0.002), parts=0.03, parted=True, resize=True,
        row=[f"back{s}{i}" for s, i in (*(("R", i) for i in (1, 2, 3, 4)), *(("L", i) for i in (4, 3, 2, 1)))],
        chains=ears_and_tail()
        + [chain("hair", f"bang{t}", "Head", [f"Hair_Front_{b}_{k}" for k in (1, 2, 3)])
           for t, b in (("L2", "Left1"), ("L1", "Left2"), ("0", "Center"), ("R1", "Right2"), ("R2", "Right1"))]
        + [chain("hair", f"side{s}", "Head", [f"Hair_Side_{S}_{k}" for k in (1, 2, 3, 4)]) for S, s in SIDES]
        + [chain("hair", f"back{s}{i}", "Head", [f"Hair_Back_{S}{i}_{k}" for k in range(1, 7)]) for S, s in SIDES for i in (1, 2, 3, 4)]
        + [chain("pouch", f"sash{s}", "Hips", [f"Ribbon_{S}_0{k}" for k in (1, 3, 5)], {f"Ribbon_{S}_02": 0, f"Ribbon_{S}_04": 1}) for S, s in SIDES],
        fold={"Hair_Back_Root": "Head", "Hair_Side_Root": "Head", "Hair_Front_Root": "Head",
              "Mugi_Pouch_1": "Spine3", "Mugi_Pouch_2": "Spine3", "Mugi_Pouch_3": "Spine3", "Mugi_Pouch_4": "Spine3"},
        blink=("Eye_Close_Blink_L", "Eye_Close_Blink_R"), a=("Mouth_LipSync_Large",), o=("Mouth_LipSync_Medium",),
        extra={"i": ("Mouth_LipSync_Small",), "smile": ("Mouth_Smile_Close",), "eye_smile": ("Eye_Close_Smile_L", "Eye_Close_Smile_R")},
    ),
}
# The same head, hair and tail; shirt and trousers need no chains.
MODELS["travel"] = dict(MODELS["bakery"], skirt=False, body="Holo_Body")


def face_shapes(have):
    """The .morph's names for the source's face shapes: {name: source shapes added up}. One set of names
    for every model (the mod's `face_morph.rs` mixes them; what a game's model lacks is left out). Sides
    are her own."""
    out = {}

    def put(name, *choices):
        for parts in choices:
            if all(p in have for p in parts):
                out[name] = parts
                return

    for S in "LR":
        s = "_" + S.lower()
        put("blink" + s, ("Eye_Close_Blink_" + S,))
        put("eye_smile" + s, ("Eye_Close_Smile_" + S,))
        put("eye_half" + s, ("Eye_Half_" + S,), ("Eye_Close_Half_" + S,))
        put("eye_soft" + s, ("Eye_Sad_" + S,))
        put("eye_wide" + s, (f"Eye_Surprised_{S}_Upper", f"Eye_Surprised_{S}_Under"), ("Eye_Surprised_" + S,))
        put("eye_sharp" + s, ("Eye_Corner_Up_" + S,))
        for name, of in (("angry", "Angry"), ("sad", "Sad"), ("worry", "Trouble"), ("sulk", "Sulk"), ("down", "Move_Down"), ("up", "Move_Up")):
            put(f"brow_{name}{s}", (f"Brow_{of}_{S}",), (f"Brow_{of.upper()}_{S}",), (f"Brow_{of.replace('Up', 'UP')}_{S}",))
        put("corner_up" + s, ("Mouth_Corner_Up_" + S,))
        put("corner_down" + s, ("Mouth_Corner_Down_" + S,))
    for d in ("left", "right", "up", "down"):
        put("look_" + d, (f"Eye_Move_{d.title()}", f"EyeLight_Move_{d.title()}"))
    put("iris_small", ("Eye_Move_Small",))
    put("smile_open", ("Mouth_Smile_Open02",), ("Mouth_Smild_Open02",))
    put("grin", ("Mouth_Smile_Open01",), ("Mouth_Smild_Open01",))
    put("smug", ("Mouth_Smile_DOYA",))
    put("frown", ("Mouth_Bad",))
    put("shout", ("Mouth_Angry",))
    put("gasp", ("Mouth_Surprised",))
    put("mouth_sad", ("Mouth_Sad",))
    put("mouth_shy", ("Mouth_Shy",))
    put("u", ("Mouth_Circle_Small",))
    put("e", ("Mouth_Horizon_Small",))
    return out
COLUMNS, SEGMENTS = 8, 4


# ---- the source ------------------------------------------------------------------------------------


class Source:
    def __init__(self, path, resize=False):
        """`resize`: bring her to the size of the Holo models, whatever her own and her file's unit."""
        d = open(path, "rb").read()
        n = struct.unpack_from("<I", d, 12)[0]
        self.j, self.b = json.loads(d[20 : 20 + n]), d[28 + n :]
        nodes = self.j["nodes"]
        self.up = {c: i for i, x in enumerate(nodes) for c in x.get("children", [])}
        self.root = np.eye(4)
        self.places()
        if resize:
            self.root[:3] *= SPAN / (self.at["Head"][1] - self.at["LeftFoot"][1])
            self.places()

    def places(self):
        self.done = {}
        self.at = {x.get("name"): self.world(i)[:3, 3] for i, x in enumerate(self.j["nodes"])}

    def acc(self, i):
        a = self.j["accessors"][i]
        v = self.j["bufferViews"][a["bufferView"]]
        w = WIDTH[a["type"]]
        r = np.frombuffer(self.b, GLB[a["componentType"]], a["count"] * w, v.get("byteOffset", 0) + a.get("byteOffset", 0))
        return r.reshape(-1, w) if w > 1 else r

    def world(self, i):
        if i not in self.done:
            n = self.j["nodes"][i]
            m = np.eye(4)
            if "matrix" in n:
                m = np.array(n["matrix"], float).reshape(4, 4).T
            else:
                m[:3, :3] = matrix(n.get("rotation", [0, 0, 0, 1])) * n.get("scale", [1, 1, 1])
                m[:3, 3] = n.get("translation", [0, 0, 0])
            self.done[i] = (self.world(self.up[i]) if i in self.up else self.root) @ m
        return self.done[i]

    def image(self, k):
        v = self.j["bufferViews"][self.j["images"][k]["bufferView"]]
        o = v.get("byteOffset", 0)
        return Image.open(io.BytesIO(self.b[o : o + v["byteLength"]])).convert("RGB")

    def surfaces(self):
        """Every primitive in the rest pose, in metres, without the vertices it doesn't use."""
        for i, n in enumerate(self.j["nodes"]):
            if "mesh" not in n:
                continue
            skin, mesh = self.j["skins"][n["skin"]], self.j["meshes"][n["mesh"]]
            ibm = self.acc(skin["inverseBindMatrices"]).reshape(-1, 4, 4).transpose(0, 2, 1)
            M = np.array([self.world(k) for k in skin["joints"]]) @ ibm
            names = [self.j["nodes"][k]["name"] for k in skin["joints"]]
            shapes = (mesh.get("extras") or {}).get("targetNames") or []
            for p in mesh["primitives"]:
                a = p["attributes"]
                used, F = np.unique(self.acc(p["indices"]).astype(int), return_inverse=True)
                J, W = self.acc(a["JOINTS_0"]).astype(int)[used], self.acc(a["WEIGHTS_0"]).astype(float)[used]
                W = W / W.sum(1, keepdims=True)
                X = np.einsum("vk,vkij->vij", W, M[J])
                put = lambda v: np.einsum("vij,vj->vi", X[:, :3, :3], self.acc(v).astype(float)[used])
                image = self.j["materials"][p["material"]]
                t = image["pbrMetallicRoughness"].get("baseColorTexture")
                yield dict(mesh=mesh["name"], mat=image["name"].split("-")[-1], image=None if t is None else self.j["textures"][t["index"]]["source"],
                           P=put(a["POSITION"]) + X[:, :3, 3], N=unit(put(a["NORMAL"])), U=self.acc(a["TEXCOORD_0"]).astype(float)[used],
                           F=F.reshape(-1, 3), J=J, W=W, names=names,
                           shapes={shapes[k]: put(q["POSITION"]) for k, q in enumerate(p.get("targets", [])) if k < len(shapes)})


def matrix(q):
    x, y, z, w = np.asarray(q, float) / np.linalg.norm(q)
    return np.array([[1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
                     [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
                     [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)]])


def game_skeleton(path):
    """Rest places of the game's bones, Y up, facing +Z, with the ground under her soles at 0."""
    out, all_ = {}, []
    for name, _, up, p, q, *_ in json.load(open(path)):
        m = np.eye(4)
        m[:3, :3], m[:3, 3] = matrix(q), p
        all_.append(all_[up] @ m if up >= 0 else m)
        x, y, z = all_[-1][:3, 3]
        out[name] = np.array([x, z + SOLE, -y])
    return {j: out[GAME[j]] for j in BODY}


# Her origin stands this far above her soles (measured on HoloFlow in the game).
SOLE = 0.9878
# From the VR model's metres to the game's: ankle to head joint of both skeletons.
SCALE = 1.161
# The same in the VR model, from the ankle up (m).
SPAN = 1.26947
# How far the head goes forward with the shoulders (m); they go twice as far, her neck is upright then.
HEAD_FORWARD = 0.030
# How much further back long hair hangs than in the VR model (m).
BEHIND = 0.012


# ---- the mesh --------------------------------------------------------------------------------------


class Mesh:
    """One indexed mesh. W is dense: a column per source bone at first, per joint of ours later."""

    # B: the place that decides a vertex' share of the skirt's columns (P, but for raised layers).
    FIELDS = ("P", "B", "N", "U", "W", "part", "image", "col")

    def __init__(self, src):
        self.bones = []
        for s in src:
            self.bones += [n for n in s["names"] if n not in self.bones]
        got = {k: [] for k in self.FIELDS}
        F, shapes, base = [], {}, 0
        for s in src:
            n = len(s["P"])
            W = np.zeros((n, len(self.bones)))
            at = np.array([self.bones.index(b) for b in s["names"]])
            np.add.at(W, (np.arange(n)[:, None], at[s["J"]]), s["W"])
            weld = places(s["P"])
            piece = components(weld[s["F"]], weld.max() + 1)[weld]
            part = np.empty(n, object)
            for p in np.unique(piece):
                part[piece == p] = self.kind(s, W[piece == p])
            for k, v in (("P", s["P"]), ("B", s["P"]), ("N", s["N"]), ("U", s["U"]), ("W", W), ("part", part),
                         ("image", np.full(n, -1 if s["image"] is None else s["image"])), ("col", np.full(n, s["mat"], object))):
                got[k].append(v)
            F.append(s["F"] + base)
            for name, d in s["shapes"].items():
                shapes.setdefault(name, []).append((base, d))
            base += n
        for k, v in got.items():
            setattr(self, k, np.concatenate(v))
        self.F = np.concatenate(F)
        self.shapes = {}
        for name, l in shapes.items():
            d = np.zeros((base, 3))
            for b, v in l:
                d[b : b + len(v)] = v
            self.shapes[name] = d

    def kind(self, s, W):
        """What a connected piece is, by the bones it hangs on."""
        share = W.mean(0)
        of = lambda *words: sum(share[i] for i, b in enumerate(self.bones) if any(w in b for w in words))
        if s["mesh"] == "Face":
            if of("Tooth", "Tongue") > 0.5 or "Mouth" in s["mat"]:
                return "mouth"
            return "face" if s["mat"].endswith("_Face") else "eyes"
        for part, words in (("tail", ("Tail_",)), ("ears", ("Kemo",)), ("pouch", ("Mugi",)), ("hands", ("Hand",)), ("legs", ("Foot", "Toe", "LeftLeg", "RightLeg"))):
            if of(*words) > 0.5:
                return part
        if s["mesh"] == "Hair":
            return "hair"
        return "sash" if of("Skirt_") > 0.5 and len(W) < 100 else "cloth"

    def weight(self, *words):
        return self.W[:, [any(w in b for w in words) for b in self.bones]].sum(1)

    def take(self, v):
        """New vertices as copies of old ones; returns their numbers."""
        n = len(self.P)
        for k in self.FIELDS:
            a = getattr(self, k)
            setattr(self, k, np.concatenate([a, a[v]]))
        self.shapes = {k: np.concatenate([d, d[v]]) for k, d in self.shapes.items()}
        return np.arange(n, n + len(v))

    def keep(self, tri):
        """Only these triangles, and the vertices they use."""
        used, F = np.unique(self.F[tri], return_inverse=True)
        self.F = F.reshape(-1, 3)
        for k in self.FIELDS:
            setattr(self, k, getattr(self, k)[used])
        self.shapes = {k: d[used] for k, d in self.shapes.items()}

    def pixel(self, picture):
        """The colour of a picture at every vertex."""
        px = np.asarray(picture)
        x, y = (np.clip(self.U[:, k] * px.shape[1 - k], 0, px.shape[1 - k] - 1).astype(int) for k in (0, 1))
        return px[y, x]

    def of(self, *parts):
        """Triangles of these parts."""
        return np.isin(self.part[self.F[:, 0]].astype(str), parts)


def places(P, eps=1e-5):
    return np.unique(np.round(P / eps).astype(np.int64), axis=0, return_inverse=True)[1].reshape(-1)


def surface(m, key):
    """Angle-weighted normals over vertices that share a key."""
    P, F = m.P, m.F
    fn = unit(np.cross(P[F[:, 1]] - P[F[:, 0]], P[F[:, 2]] - P[F[:, 0]]))
    acc = np.zeros((key.max() + 1, 3))
    for k in range(3):
        a, b, c = (P[F[:, (k + i) % 3]] for i in range(3))
        ang = np.arccos(np.clip((unit(b - a) * unit(c - a)).sum(1), -1, 1))
        np.add.at(acc, key[F[:, k]], fn * ang[:, None])
    return unit(acc)


def smooth_groups(m):
    """Vertices that shade as one: same place, same piece, and not divided by a hard edge of the
    original (its normals differ there by more than 50 degrees)."""
    weld = places(m.P)
    piece = components(weld[m.F], weld.max() + 1)[weld]
    out = np.arange(len(m.P))
    order = np.lexsort((np.arange(len(m.P)), piece, weld))
    i = 0
    while i < len(order):
        j = i
        while j < len(order) and weld[order[j]] == weld[order[i]] and piece[order[j]] == piece[order[i]]:
            j += 1
        reps = []
        for v in order[i:j]:
            r = next((r for r in reps if m.N[r] @ m.N[v] > 0.64 or m.part[v] in ("face", "hair")), None)
            if r is None:
                reps.append(v)
            else:
                out[v] = r
        i = j
    return np.unique(out, return_inverse=True)[1]


def subdivide(m, pick, N, share):
    """Splits the triangles `pick` in four. A new point lies on the curve that leaves both ends of
    its edge at right angles to their normals `N` (a `share` of the way there); copies of an edge
    (texture seams, hard edges) share one place, so nothing opens."""
    T = m.F[pick]
    E = np.sort(np.r_[T[:, [0, 1]], T[:, [1, 2]], T[:, [2, 0]]], 1)
    edges, of = np.unique(E, axis=0, return_inverse=True)
    of = of.reshape(3, -1).T
    a, b = edges.T
    d = m.P[b] - m.P[a]
    bow = -((d * N[a]).sum(1)[:, None] * N[a] - (d * N[b]).sum(1)[:, None] * N[b]) / 8
    size = np.linalg.norm(d, axis=1, keepdims=True)
    bow *= np.minimum(share[a], share[b])[:, None]
    bow *= np.minimum(1, 0.16 * size / np.maximum(np.linalg.norm(bow, axis=1, keepdims=True), 1e-12))
    weld = places(m.P)
    same = np.unique(np.sort(weld[edges], 1), axis=0, return_inverse=True)[1].reshape(-1)
    total, count = np.zeros((same.max() + 1, 3)), np.zeros(same.max() + 1)
    np.add.at(total, same, bow)
    np.add.at(count, same, 1)
    mid = m.take(a)
    for k in ("P", "B", "U", "W"):
        v = getattr(m, k)
        v[mid] = (v[a] + v[b]) / 2
    m.P[mid] += (total / count[:, None])[same]
    m.B[mid] += (total / count[:, None])[same]
    m.N[mid] = unit(N[a] + N[b])
    for s in m.shapes.values():
        s[mid] = (s[a] + s[b]) / 2
    ab, bc, ca = (mid[of[:, k]] for k in range(3))
    x, y, z = T.T
    m.F = np.concatenate([m.F[~pick]] + [np.stack(t, 1) for t in ((x, ab, ca), (ab, y, bc), (ca, bc, z), (ab, bc, ca))])


# ---- face, mouth and hair --------------------------------------------------------------------------


def moved(m, names):
    return np.max([np.linalg.norm(m.shapes[n], axis=1) for n in names], axis=0)


def soft_face(m, head):
    """Normals for the face as if it had no lips and lids: her features are drawn, not modelled, and
    every small fold round the mouth would catch the light like a scar. Averages along the surface,
    leaving out what points into the head."""
    face = m.part == "face"
    weld = places(m.P)
    n = np.zeros((weld.max() + 1, 3))
    F = m.F[face[m.F[:, 0]]]
    fn = np.cross(m.P[F[:, 1]] - m.P[F[:, 0]], m.P[F[:, 2]] - m.P[F[:, 0]])
    at = np.zeros_like(n)
    at[weld] = m.P
    out = unit(at - np.stack([0 * at[:, 0], np.minimum(at[:, 1], head[1] + 0.06), 0 * at[:, 0] + head[2] + 0.02], 1))
    tri = fn * np.clip((unit(fn) * out[weld[F[:, 0]]]).sum(1), 0, 1)[:, None]
    for k in range(3):
        np.add.at(n, weld[F[:, k]], tri)
    n = unit(n)
    E = weld[np.r_[F[:, [0, 1]], F[:, [1, 2]], F[:, [2, 0]]]]
    E = np.unique(np.sort(E, 1), axis=0)
    for _ in range(int(8 * len(F) / 1700)):
        w = np.clip((n * out).sum(1), 0.02, 1)[:, None]
        t = n * w
        for x, y in ((0, 1), (1, 0)):
            np.add.at(t, E[:, x], (n * w)[E[:, y]])
        n = unit(t)
    # What is left of nose and cheekbones still makes clouds in shade: the front of the face shades
    # mostly as one egg, flatter than the head, like the even face the VR game draws.
    n, X = n[weld], m.P
    egg = unit((X - head - [0, 0.035, 0]) / np.array([0.125, 0.165, 0.115]) ** 2)
    chin = X[face & (X[:, 2] > X[face][:, 2].max() - 0.05)][:, 1].min()
    share = 0.8 * smooth(n[:, 2] / 0.45) * smooth((X[:, 1] - chin) / 0.02)
    return unit(n + (egg - n) * share[:, None]), face


def one_head_of_hair(m, N, head, parts=None):
    """Turns the normals of locks part of the way to the shape all the locks make together, so the
    hair shades as hair and not as a bundle of pipes. `parts`: how far over the head's joint the back of
    a smooth head parts into locks. The points there belong to the narrow gaps between them too and
    would be a row of dark spots, so down to there all of the way, and the locks begin little by little."""
    v = np.flatnonzero(m.part == "hair")
    X, L = m.P[v].astype("f4"), N[v].astype("f4")
    axis = np.stack([0 * X[:, 0], np.minimum(X[:, 1], head[1] + 0.08), 0 * X[:, 0] + head[2]], 1)
    side = np.clip((L * unit(X - axis)).sum(1), 0, None)
    env = np.zeros_like(X)
    order = np.argsort(X[:, 1])
    X1, L1, s1 = X[order], L[order], side[order]
    for i in range(0, len(v), 500):
        q = X1[i : i + 500]
        a, b = np.searchsorted(X1[:, 1], [q[0, 1] - 0.04, q[-1, 1] + 0.04])
        d2 = ((q[:, None] - X1[None, a:b]) ** 2).sum(2)
        env[order[i : i + 500]] = (np.clip(1 - d2 / 0.04**2, 0, None) ** 2 * s1[None, a:b]) @ L1[a:b]
    env = unit(env)
    d = (L * env).sum(1, keepdims=True)
    F = m.F[m.of("hair")]
    fn = unit(np.cross(m.P[F[:, 1]] - m.P[F[:, 0]], m.P[F[:, 2]] - m.P[F[:, 0]]))
    amount = np.full((len(m.P), 1), 1.6)
    for _ in range(6):  # less where a corner would come to face away from its triangle
        N[v] = unit(L + amount[v] * d * abs(d) * env)
        low = np.ones(len(m.P))
        for k in range(3):
            np.minimum.at(low, F[:, k], (N[F[:, k]] * fn).sum(1))
        amount[low < 0.05] *= 0.5
    if parts is not None:
        share = smooth((X[:, 1] - head[1] - parts + 0.09) / 0.07) * np.maximum(smooth((head[2] + 0.05 - X[:, 2]) / 0.04), smooth((X[:, 1] - head[1] - 0.17) / 0.02))
        # (The inside of the hair, where no triangle faces out, keeps its own.)
        out, e = np.full(len(m.P), -1.0), np.zeros_like(N)
        e[v] = env
        for k in range(3):
            np.maximum.at(out, F[:, k], (e[F[:, k]] * fn).sum(1))
        share[out[v] <= 0] = 0
        N[v] = unit(N[v] + (env - N[v]) * share[:, None])


def thicker_strands(m, radius, ring=0.0035):
    """Single hairs that stand off, thinner than this, get this thick: a line thinner than a pixel breaks up
    into dots. A strand is a tube of small rings; its pointed ends stay pointed."""
    weld = places(m.P)
    piece = components(weld[m.F], weld.max() + 1)[weld]
    done = 0
    for p in np.unique(piece[m.part == "hair"]):
        v = np.flatnonzero(piece == p)
        if len(v) > 80:
            continue
        at, of = np.unique(weld[v], return_inverse=True)
        X = np.stack([m.P[v[of == i][0]] for i in range(len(at))])
        near = np.linalg.norm(X[:, None] - X[None], axis=2) < ring
        c = near @ X / near.sum(1, keepdims=True)
        wide = np.linalg.norm(X - c, axis=1)
        thin = (wide > 1e-5) & (wide < radius) & (near.sum(1) > 2)
        X[thin] = c[thin] + (X - c)[thin] * (radius / wide[thin])[:, None]
        m.P[v] = m.B[v] = X[of]
        done += thin.any()
    print(f"hair: {done} strands made thicker")


def laces_out(m, small=60):
    """Little sheets of cloth that show the body their front, as the slanting laces of her bodice do, are turned
    over: the game draws fronts only."""
    piece = components(m.F, len(m.P))
    A, B, C = (m.P[m.F[:, k]] for k in range(3))
    n, mid = np.cross(B - A, C - A), (A + B + C) / 3
    out = (n * mid)[:, [0, 2]].sum(1)
    turned = 0
    for p in np.unique(piece[m.part == "cloth"]):
        f = piece[m.F[:, 0]] == p
        if f.sum() < small and np.ptp(mid[f, 0]) > 0.005 and abs(m.P[piece == p][:, 0]).max() < 0.03 and out[f].sum() < -0.5 * (np.linalg.norm(n[f], axis=1) * np.hypot(mid[f, 0], mid[f, 2])).sum():
            m.F[f] = m.F[f][:, ::-1]
            m.N[piece == p] *= -1
            turned += 1
    print(f"cloth: {turned} little sheets turned to face out")


def join_lips(m, near=0.0005):
    """Where the inside of the mouth is a hair's breadth off the lips' edge, it is put on it, with all its
    movements. (Shut, upper and lower lip lie on each other: what moves alike belongs together.) A strip
    between the two has no width then and goes."""
    weld = places(m.P)
    e = borders(m, m.of("face"))[:, 0]
    e = e[np.unique(weld[e], return_index=True)[1]]
    other = np.flatnonzero((m.part == "mouth") | (m.part == "eyes"))
    far = lambda a: np.linalg.norm(a[other][:, None] - a[e][None], axis=2)
    k = sum((far(d) for d in m.shapes.values()), far(m.P)).argmin(1)
    close = np.linalg.norm(m.P[other] - m.P[e[k]], axis=1) < near
    v, to = other[close], e[k[close]]
    m.P[v] = m.B[v] = m.P[to]
    for s in m.shapes.values():
        s[v] = s[to]
    F = places(m.P)[m.F]
    m.keep((F[:, 0] != F[:, 1]) & (F[:, 1] != F[:, 2]) & (F[:, 2] != F[:, 0]))
    print(f"lips: {len(v)} points of the inside put on their edge")


def close_mouth(m, spec):
    """What lies behind the lips goes back a little, and the line between them, which the VR game
    draws as an outline, becomes a thin strip on the upper lip that moves with it."""
    opened = m.shapes[spec["a"][0]]
    weld = places(m.P)
    F = weld[m.F[m.of("face")]]
    edges, n = np.unique(np.sort(np.r_[F[:, [0, 1]], F[:, [1, 2]], F[:, [2, 0]]], 1), axis=0, return_counts=True)
    inside = m.part == "mouth"
    rim = np.intersect1d(np.unique(edges[n == 1]), weld[inside & (np.linalg.norm(opened, axis=1) > 1e-5)])
    line = {}
    for v in np.flatnonzero((m.part == "face") & np.isin(weld, rim)):
        line.setdefault(weld[v], v)
    v = np.array(sorted(line.values(), key=lambda v: m.P[v, 0]))
    ends = [v[0], v[-1]]
    under = m.P[[k for k in v if opened[k, 1] < 0 or k in ends]]
    v = np.array([k for k in v if opened[k, 1] > 0 or k in ends])
    back = inside & ~np.isin(weld, rim)
    m.P[back, 2] -= 0.006
    k = len(v)
    new = m.take(np.r_[v, v])
    t = np.interp(m.P[v, 0], [m.P[v[0], 0], 0, m.P[v[-1], 0]], [0.35, 1, 0.35])
    m.P[new[:k]] += [0, 0.0003, 0.0006]
    m.P[new[k:]] += np.stack([0 * t, -0.0010 * t, 0 * t + 0.0006], 1)
    if spec.get("parted"):  # her lips don't quite meet: the line goes on down to the lower one
        m.P[new[k:], 1] = np.minimum(m.P[new[k:], 1], np.interp(m.P[v, 0], under[:, 0], under[:, 1]) - 0.0003)
    m.N[new] = [0, 0, 1]
    m.part[new], m.col[new] = "eyes", "lip line"
    i = np.arange(k - 1)
    a, b = new[:k], new[k:]
    m.F = np.r_[m.F, np.stack([a[i], b[i], b[i + 1]], 1), np.stack([a[i], b[i + 1], a[i + 1]], 1)]
    return k


# ---- clothes ---------------------------------------------------------------------------------------


def borders(m, tri):
    """Directed edges of these triangles that no other of them shares (by place), as vertex pairs."""
    weld = places(m.P)
    F = m.F[tri]
    e = np.r_[F[:, [0, 1]], F[:, [1, 2]], F[:, [2, 0]]]
    key, of, n = np.unique(np.sort(weld[e], 1), axis=0, return_inverse=True, return_counts=True)
    return e[n[of.reshape(-1)] == 1]


def raise_apron(m, height):
    """The apron is only a picture on the skirt: it becomes a layer of its own, with an edge, and the
    skirt goes on under it."""
    q = m.weight("Skirt_") if m.bones[-1] != "skirt" else m.W[:, -1]
    island = components(m.F, len(m.P))
    tri = np.zeros(len(m.F), bool)
    for c in np.unique(island[m.part == "cloth"]):
        v = island == c
        if q[v].mean() > 0.5 and m.U[v][:, 0].max() < 0.27:
            tri |= v[m.F[:, 0]]
    under, edge = m.F[tri], borders(m, tri)
    group = smooth_groups(m)
    N = surface(m, group)[group]
    v = np.unique(under)
    low = m.take(v)  # the skirt below it
    m.col[low] = "under"
    to = np.zeros(len(m.P), int)
    to[v] = low
    top = m.P[v][:, 1].max()
    lift = height * smooth((top - m.P[v][:, 1]) / 0.12)[:, None]
    m.P[v] += N[v] * lift
    # Its edge: from the raised border down to the skirt.
    side = unit(np.cross(m.P[edge[:, 1]] - m.P[edge[:, 0]], N[edge[:, 0]]))
    a, b = m.take(edge[:, 0]), m.take(edge[:, 1])
    c, d = m.take(to[edge[:, 0]]), m.take(to[edge[:, 1]])
    for x in (a, b, c, d):
        m.N[x], m.col[x] = side, "edge"
    # (Right under the belt there is no room for two, nor a need.)
    under = under[m.P[to[under]][:, :, 1].max(1) < top - 0.05]
    m.F = np.r_[m.F, to[under], np.stack([a, c, d], 1), np.stack([a, d, b], 1)]


def lining(m, tri, depth):
    """An inside for cloth that has none: the same triangles the other way round, a little further in,
    joined along the open edges."""
    F, edge, open_ = m.F[tri], borders(m, tri), borders(m, m.of("cloth"))
    weld = places(m.P)
    pair = lambda e: np.sort(weld[e], 1) @ [len(weld), 1]
    edge = edge[np.isin(pair(edge), pair(open_))]
    v = np.unique(F)
    new = m.take(v)
    to = np.zeros(len(m.P), int)
    to[v] = new
    weld = places(m.P)
    n = np.zeros((weld.max() + 1, 3))
    np.add.at(n, weld[v], m.N[v])
    m.P[new] -= unit(n)[weld[v]] * depth
    m.N[new] = -m.N[new]
    m.col[new] = np.where(m.col[v] == "trousers", "trousers' lining", "lining")
    a, b = edge.T
    m.F = np.r_[m.F, to[F][:, ::-1], np.stack([a, to[a], to[b]], 1), np.stack([a, to[b], b], 1)]
    return len(F)


# ---- into the game's rest pose ---------------------------------------------------------------------


def turn_to(a, b):
    """The shortest rotation from direction a to direction b."""
    a, b = unit(np.asarray(a, float)), unit(np.asarray(b, float))
    v = np.cross(a, b)
    K = np.array([[0, -v[2], v[1]], [v[2], 0, -v[0]], [-v[1], v[0], 0]])
    return np.eye(3) + K + K @ K / (1 + a @ b)


def about(axis, angle):
    x, y, z = unit(np.asarray(axis, float))
    K = np.array([[0, -z, y], [z, 0, -x], [-y, x, 0]])
    return np.eye(3) + np.sin(angle) * K + (1 - np.cos(angle)) * K @ K


def frame(along, across):
    x = unit(along)
    y = unit(across - x * (across @ x))
    return np.stack([x, y, np.cross(x, y)], 1)


def monotone(x, y):
    """A smooth rising curve through points (Fritsch-Carlson)."""
    h, d = np.diff(x), np.diff(y) / np.diff(x)
    t = np.r_[d[0], [2 * a * b / (a + b) for a, b in zip(d[:-1], d[1:])], d[-1]]

    def f(q):
        i = np.clip(np.searchsorted(x, q) - 1, 0, len(h) - 1)
        u = (q - x[i]) / h[i]
        inside = ((2 * u**3 - 3 * u**2 + 1) * y[i] + (u**3 - 2 * u**2 + u) * h[i] * t[i]
                  + (3 * u**2 - 2 * u**3) * y[i + 1] + (u**3 - u**2) * h[i] * t[i + 1])
        return np.where(q < x[0], y[0] + (q - x[0]) * t[0], np.where(q > x[-1], y[-1] + (q - x[-1]) * t[-1], inside))

    return f


class Pose:
    """Where a point goes that hangs on a source bone, from the VR model's rest pose to the game's."""

    def __init__(self, at, T):
        S = {j: SCALE * at[SOURCE[j]] for j in BODY if j in SOURCE}
        self.S, self.T = S, T
        both = lambda j, a: (S["L_" + j][a] + S["R_" + j][a]) / 2
        goal = lambda j, a: (T["L_" + j][a] + T["R_" + j][a]) / 2
        # The trunk and all that hangs on it: heights through one curve, and the lean of her back.
        head = np.array([0, goal("UpperArm", 1) - both("UpperArm", 1), HEAD_FORWARD])
        ys = np.array([0, both("Foot", 1), both("Calf", 1), both("Thigh", 1), both("UpperArm", 1), S["Head"][1]])
        yt = np.array([0, both("Foot", 1), goal("Calf", 1), goal("Thigh", 1), goal("UpperArm", 1), S["Head"][1] + head[1]])
        self.height = monotone(ys, yt)
        z = [goal("Thigh", 2) - both("Thigh", 2), goal("UpperArm", 2) - both("UpperArm", 2), head[2]]
        self.lean = lambda y: np.interp(y, ys[3:], z)
        # Limbs: each joint's linear map and where its pivot goes.
        self.A = {"Head": (np.eye(3), S["Head"], S["Head"] + head)}
        self.note = []
        for s in "LR":
            self.limb(s, ["Clavicle", "UpperArm", "Forearm", "Hand"], {})
            # The ankle keeps its height over the sole; only turning about it uses the game's.
            foot = T[s + "_Foot"] * [1, 0, 1] + S[s + "_Foot"] * [0, 1, 0]
            self.limb(s, ["Thigh", "Calf", "Foot"], {s + "_Foot": foot})
            self.feet(s, foot)
            self.hand(s)

    def limb(self, s, names, other):
        R = np.eye(3)
        for a, b in zip(names, names[1:]):
            j, k = f"{s}_{a}", f"{s}_{b}"
            d0, d1 = self.S[k] - self.S[j], other.get(k, self.T[k]) - self.T[j]
            R = turn_to(R @ d0, d1) @ R
            u, f = unit(d0), np.linalg.norm(d1) / np.linalg.norm(d0)
            self.A[j] = (R @ (np.eye(3) + (f - 1) * np.outer(u, u)), self.S[j], self.T[j])
            if s == "L":
                self.note.append(f"{a} {np.degrees(np.arccos(np.clip((np.trace(R) - 1) / 2, -1, 1))):.0f} deg x{f:.2f}")
        self.last = R

    def feet(self, s, foot):
        d0, d1 = (p[s + "_Toe"] - p[s + "_Foot"] for p in (self.S, self.T))
        R = about([0, 1, 0], np.arctan2(d1[0], d1[2]) - np.arctan2(d0[0], d0[2]))
        self.A[s + "_Foot"] = (R, self.S[s + "_Foot"], foot)
        self.A[s + "_Toe"] = (R, self.S[s + "_Toe"], foot + R @ d0)

    def hand(self, s):
        """The palm as the game's, then every finger bone along the game's."""
        g = lambda p, t: p[f"SKEL_{s}_Finger{t}"]
        R = [frame(g(p, "21") + g(p, "31") - 2 * p[s + "_Hand"], g(p, "41") - g(p, "11")) for p in (self.S, self.T)]
        R = R[1] @ R[0].T
        j = s + "_Hand"
        self.A[j] = (R, self.S[j], self.T[j])
        # What the wrist is turned about the forearm's length: its skin shares that.
        u = unit(self.T[j] - self.T[s + "_Forearm"])
        Q = R @ self.last.T
        w = np.array([Q[2, 1] - Q[1, 2], Q[0, 2] - Q[2, 0], Q[1, 0] - Q[0, 1]])
        self.twist = getattr(self, "twist", {})
        self.twist[s] = (u, 2 * np.arctan2(w @ u, 1 + np.trace(Q)))
        for tags in FINGERS.values():
            at, L = self.T[j] + R @ (g(self.S, tags[0]) - self.S[j]), R
            for k, t in enumerate(tags):
                n = f"SKEL_{s}_Finger{t}"
                if k + 1 < len(tags):
                    d0, d1 = (g(p, tags[k + 1]) - g(p, t) for p in (self.S, self.T))
                    L = turn_to(L @ d0, d1) @ L
                self.A[n] = (L, self.S[n], at)
                if k + 1 < len(tags):
                    at = at + L @ d0

    def trunk(self, X):
        out = X.copy()
        out[:, 1] = self.height(X[:, 1])
        out[:, 2] += self.lean(X[:, 1])
        return out

    def __call__(self, X, W):
        """`W`: columns of BODY joints. (Metres of the VR model, scaled.)"""
        out = np.zeros_like(X)
        for i, j in enumerate(BODY):
            w = W[:, i : i + 1]
            if not w.any():
                continue
            if j not in self.A:
                out += w * self.trunk(X)
                continue
            M, a, b = self.A[j]
            Y = (X - a) @ M.T
            if j[2:] == "Forearm":
                u, turn = self.twist[j[0]]
                d = self.S[j[0] + "_Hand"] - a
                t = np.clip((X - a) @ d / (d @ d), 0, 1)
                c, s = np.cos(turn * t)[:, None], np.sin(turn * t)[:, None]
                Y = Y * c + np.cross(u, Y) * s + u * (Y @ u)[:, None] * (1 - c)
            out += w * (Y + b)
        return out


# ---- skirt -----------------------------------------------------------------------------------------


class Skirt:
    """Eight columns round the body, number 0 in front, on towards her left."""

    def __init__(self, m, tri, top):
        v = np.unique(m.F[tri])
        X = m.P[v]
        # The hem is not level: sections begin where the cloth goes all the way round.
        self.top, low = top, X[:, 1].min()
        self.levels = np.linspace(low + 0.03, top, 40)
        # The middle of the cloth at each height, and how far out it is in 72 directions.
        A = m.P[m.F[tri]]
        mid = []
        for y in self.levels:
            c = cut(A, y)
            mid.append([0, y, (c[:, 2].min() + c[:, 2].max()) / 2])
        self.mid = np.array(mid)
        self.mid[:, 2] = np.polyval(np.polyfit(self.mid[:, 1], self.mid[:, 2], 2), self.mid[:, 1])
        self.dirs = np.radians(np.arange(0, 360, 5.0))
        self.out = np.zeros((len(self.levels), len(self.dirs)))
        for i, y in enumerate(self.levels):
            c = cut(A, y) - self.mid[i]
            a, r = np.arctan2(c[:, 0], c[:, 2]), np.hypot(c[:, 0], c[:, 2])
            for k, t in enumerate(self.dirs):
                near = np.abs((a - t + np.pi) % (2 * np.pi) - np.pi) < np.radians(6)
                self.out[i, k] = r[near].max() if near.any() else np.nan
            bad = np.isnan(self.out[i])
            if bad.any():
                self.out[i, bad] = np.interp(self.dirs[bad], self.dirs[~bad], self.out[i, ~bad], period=2 * np.pi)
        self.columns = []
        for c in range(COLUMNS):
            k = round(c * 360 / COLUMNS / 5)
            line = self.mid[::-1] + self.out[::-1, k][:, None] * [np.sin(self.dirs[k]), 0, np.cos(self.dirs[k])]
            line = np.vstack([line, line[-1] + (line[-1] - line[-5]) * (line[-1, 1] - low) / (line[-5, 1] - line[-1, 1])])
            s = np.r_[0, np.cumsum(np.linalg.norm(np.diff(line, axis=0), axis=1))]
            self.columns.append(np.stack([np.interp(np.linspace(0, s[-1], SEGMENTS + 1), s, line[:, i]) for i in range(3)], 1))

    def angle(self, X):
        z = np.interp(X[:, 1], self.mid[:, 1], self.mid[:, 2])
        return np.arctan2(X[:, 0], X[:, 2] - z) % (2 * np.pi)

    def weights(self, X):
        """Columns x segments, and the share that stays with the hips."""
        u = self.angle(X) / (2 * np.pi) * COLUMNS
        lo = np.floor(u).astype(int) % COLUMNS
        f = smooth(u - np.floor(u))
        out = np.zeros((len(X), COLUMNS, SEGMENTS))
        hips = np.zeros(len(X))
        for c, share in ((lo, 1 - f), ((lo + 1) % COLUMNS, f)):
            for k in range(COLUMNS):
                q = np.flatnonzero((c == k) & (share > 0))
                if not len(q):
                    continue
                y = self.columns[k][:, 1]
                # Place along the column, in segments; above the root it goes negative.
                s = np.interp(-X[q, 1], -y, np.arange(SEGMENTS + 1.0))
                s = np.where(X[q, 1] > y[0], (y[0] - X[q, 1]) / (y[0] - y[1]), s)
                step = [np.ones(len(q)), smooth((s + 0.15) / 0.55)]
                step += [smooth(s - i + 0.5) * step[1] for i in range(1, SEGMENTS)] + [np.zeros(len(q))]
                hips[q] += share[q] * (1 - step[1])
                for i in range(SEGMENTS):
                    out[q, k, i] += share[q] * (step[i + 1] - step[i + 2])
        return out, hips


def thin_legs(m, hem, T):
    """Legs keep their shape as far up as they are ever seen; above that they get thinner than the ones
    the cloth keeps clear of, and run out to a point a hand above the knee: nobody sees a thigh under
    a long skirt, but one that comes through it."""
    leg = m.part == "legs"
    knee = T["L_Calf"][1]
    end = knee + 0.13
    for side, s in ((-1, "R"), (1, "L")):
        v = np.flatnonzero(leg & (np.sign(m.P[:, 0]) == side) & (m.P[:, 1] > hem + 0.03))
        X = m.P[v]
        ys = np.linspace(hem + 0.03, X[:, 1].max(), 24)
        w = np.exp(-0.5 * ((X[:, 1][None] - ys[:, None]) / 0.03) ** 2)
        mid = (w @ X) / w.sum(1, keepdims=True)
        c = np.stack([np.interp(X[:, 1], ys, mid[:, 0]), X[:, 1], np.interp(X[:, 1], ys, mid[:, 2])], 1)
        # Up there round the bone, or a little behind it: cloth meets a leg in front.
        up = smooth((X[:, 1] - hem - 0.08) / (knee - hem))[:, None]
        h, k = T[s + "_Thigh"], T[s + "_Calf"]
        bone = k + (h - k) * ((X[:, 1:2] - k[1]) / (h[1] - k[1])) - [0, 0, 0.012]
        X = X + (bone - c) * up * [1, 0, 1]
        c = c + (bone - c) * up * [1, 0, 1]
        f = (1 - 0.5 * smooth((X[:, 1] - hem - 0.08) / (knee + 0.02 - hem - 0.08))) * (1 - 0.9 * smooth((X[:, 1] - knee) / (end - knee)))
        m.P[v] = c + (X - c) * f[:, None]
    m.keep(~(leg[m.F].any(1) & (m.P[m.F][:, :, 1].min(1) > end)))


def cut(A, y):
    """Points where triangles cross a height."""
    out = []
    for k in range(3):
        a, b = A[:, k], A[:, (k + 1) % 3]
        q = (a[:, 1] - y) * (b[:, 1] - y) < 0
        t = ((y - a[q, 1]) / (b[q, 1] - a[q, 1]))[:, None]
        out.append(a[q] + (b[q] - a[q]) * t)
    return np.concatenate(out)


# ---- output ----------------------------------------------------------------------------------------


def write_glb(path, m, names, parents, at, preview):
    out, views, accs = bytearray(), [], []

    def view(data, target=None):
        while len(out) % 4:
            out.append(0)
        views.append({"buffer": 0, "byteOffset": len(out), "byteLength": len(data), **({"target": target} if target else {})})
        out.extend(data)
        return len(views) - 1

    def acc(a, comp, typ, target=None, **more):
        a = np.ascontiguousarray(a, GLB[comp])
        accs.append({"bufferView": view(a.tobytes(), target), "componentType": comp, "count": a.size // WIDTH[typ], "type": typ, **more})
        return len(accs) - 1

    P = m.P.astype("<f4")
    attributes = {"POSITION": acc(P, 5126, "VEC3", 34962, min=P.min(0).tolist(), max=P.max(0).tolist()), "NORMAL": acc(m.N, 5126, "VEC3", 34962),
                  "TEXCOORD_0": acc(m.U, 5126, "VEC2", 34962), "JOINTS_0": acc(m.J, 5123, "VEC4", 34962), "WEIGHTS_0": acc(m.w, 5126, "VEC4", 34962)}
    index = acc(m.F.reshape(-1), 5123 if len(P) < 65536 else 5125, "SCALAR", 34963)
    ibm = np.tile(np.eye(4), (len(names), 1, 1))
    ibm[:, 3, :3] = -at
    ibm = acc(ibm.reshape(-1, 16), 5126, "MAT4")
    png = io.BytesIO()
    preview.save(png, "PNG")
    image = view(png.getvalue())
    nodes = []
    for i, n in enumerate(names):
        p = parents[i]
        nodes.append({"name": n, "translation": (at[i] - (at[p] if p is not None else 0)).tolist()})
        if p is not None:
            nodes[p].setdefault("children", []).append(i)
    nodes.append({"name": "Holo", "mesh": 0, "skin": 0})
    j = {"asset": {"version": "2.0", "generator": "vr_holo_rig.py"}, "scene": 0, "scenes": [{"nodes": [0, len(names)]}], "nodes": nodes,
         "meshes": [{"name": "Holo", "primitives": [{"attributes": attributes, "indices": index, "material": 0}]}],
         "skins": [{"joints": list(range(len(names))), "skeleton": 0, "inverseBindMatrices": ibm}],
         "materials": [{"name": "Holo", "doubleSided": True, "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicFactor": 0, "roughnessFactor": 0.9}}],
         "textures": [{"source": 0}], "images": [{"mimeType": "image/png", "bufferView": image}], "accessors": accs, "bufferViews": views}
    while len(out) % 4:
        out.append(0)
    j["buffers"] = [{"byteLength": len(out)}]
    text = json.dumps(j, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 4)
    with open(path, "wb") as f:
        f.write(struct.pack("<III", 0x46546C67, 2, 28 + len(text) + len(out)))
        f.write(struct.pack("<II", len(text), 0x4E4F534A) + text)
        f.write(struct.pack("<II", len(out), 0x004E4942) + bytes(out))


ATLAS = 4096


def colours(m, src, which, spec):
    """The atlas, and every vertex' place in it. The mod tells the eyes from the rest of the head by
    their place: 0.78 to 0.98 across and 0.5 to 0.75 down is theirs alone."""
    atlas = np.full((ATLAS, ATLAS, 3), 200, "u1")
    uv = m.U.copy()
    blocks = []
    named = {x["name"].split(".")[0]: k for k, x in enumerate(src.j["images"])}

    def put(k, box, x, y, w, h, who, change=None):
        """Part `box` of an image (0..1) to a place in the atlas; `who`: the vertices that use it."""
        im = src.image(k)
        if change:
            im = Image.fromarray(change(np.array(im)))
        px = [round(box[0] * im.width), round(box[1] * im.height), round(box[2] * im.width), round(box[3] * im.height)]
        blocks.append((x, y, np.asarray(im.crop(px).resize((w, h), Image.LANCZOS))))
        inset = np.array([1.5 / w, 1.5 / h])
        t = (m.U[who] - [box[0], box[1]]) / [box[2] - box[0], box[3] - box[1]]
        uv[who] = (np.array([x, y]) + np.clip(t, inset, 1 - inset) * [w, h]) / ATLAS

    def plain(k, colour, who):
        blocks.append((3200 + 200 * (k % 4), 200 * (k // 4), np.full((200, 200, 3), colour, "u1")))
        uv[who] = ((3300 + 200 * (k % 4)) / ATLAS, (100 + 200 * (k // 4)) / ATLAS)

    hair = m.part == "hair"
    m.keep_uv = np.zeros(len(m.P), int)
    body, colour = named[spec["body"]], np.array(spec["hair"])
    if spec["sheet"]:
        face = named[spec["sheet"]]
        eye = (m.image == face) & (m.part == "eyes") & (m.U[:, 0] > 0.576) & (m.U[:, 1] < 0.51)

        if which == "dress":
            m.keep_uv[hair & (m.U[:, 1] < 0.738)] = 1  # the ribbon round the braid's end

        def no_painted_shadow(px):
            """The sash's shadow is painted on the skirt; the game casts its own."""
            n = px.shape[0]
            q = px[int(0.243 * n) : int(0.513 * n), int(0.283 * n) : int(0.445 * n)]
            q[(q.min(2) > 185)] = (255, 246, 236)
            return px

        put(body, (0, 0, 1, 1), 0, 0, 3072, 3072, m.image == body, no_painted_shadow if which == "dress" else None)
        put(face, (0, 0, 1, 1), 0, 3072, 1024, 1024, (m.image == face) & ~eye)
        put(face, (0.578, 0, 1, 0.508), 3216, 2064, 768, 924, eye)
    else:
        put(body, (0, 0, 1, 1), 0, 0, 3072, 3072, m.image == body)
        put(named["Holo_Eye"], (0, 0, 1, 1), 3216, 2064, 768, 924, m.image == named["Holo_Eye"])
        put(named["Holo_Tail_Ear"], (0, 0, 1, 1), 1024, 3072, 1024, 1024, m.image == named["Holo_Tail_Ear"])
        put(named["Holo_Face"], (0, 0, 1, 1), 0, 3072, 1024, 1024, m.image == named["Holo_Face"])
        put(named["Holo_Mouth"], (0, 0, 1, 1), 3200, 800, 256, 256, m.image == named["Holo_Mouth"])
        plain(1, (52, 22, 12), m.col == "Holo_Face_Parts")
        plain(2, (200, 122, 97), m.col == "under")
        plain(3, (236, 226, 212), m.col == "edge")
        skirt = (m.P[:, 1] < 1.1) & (which == "bakery")
        plain(4, (150, 88, 70), (m.col == "lining") & skirt)
        plain(5, (225, 217, 205), (m.col == "lining") & ~skirt)
        plain(6, (84, 38, 33), m.col == "trousers' lining")
    plain(0, (118, 56, 42), m.col == "lip line")
    m.U = uv
    # First every picture with its rim drawn on outwards (smaller copies of the atlas mix neighbours).
    for x, y, px in blocks:
        r = 48
        l, t = min(r, x), min(r, y)
        wide = np.pad(px, ((t, r), (l, r), (0, 0)), mode="edge")[: ATLAS - y + t, : ATLAS - x + l]
        atlas[y - t : y - t + wide.shape[0], x - l : x - l + wide.shape[1]] = wide
    for x, y, px in blocks:
        atlas[y : y + px.shape[0], x : x + px.shape[1]] = px
    comb(m, atlas, colour, hair, *spec["strands"])
    return atlas


def comb(m, atlas, colour, hair, bright, warm):
    """Hair colour with fine strands: the model has one flat colour. They run down from the crown."""
    x0, y0, w, h = 2048, 3072, 2048, 1024
    r = np.random.default_rng(7)
    u = np.arange(w) / w
    streak = np.zeros((h, w))
    # Waves that fit the width a whole number of times, so the strands close round the head.
    for cycles, size in ((23, 0.30), (47, 0.35), (97, 0.5), (190, 0.55), (331, 0.5), (590, 0.35)):
        for _ in range(4):
            k = cycles + r.integers(-cycles // 6, cycles // 6 + 1)
            v = np.arange(h)[:, None] / h
            sway = 0.12 * np.sin(2 * np.pi * (v * r.uniform(0.6, 2.2) + r.uniform()))
            streak += size * np.sin(2 * np.pi * (k * u[None] + r.uniform()) + sway) * (0.6 + 0.4 * np.sin(2 * np.pi * (v * r.uniform(1, 3) + r.uniform())))
    streak /= streak.std()
    light = 1 + bright * np.clip(streak, -2.2, 2.2)
    tint = colour * light[..., None] * (1 + warm * streak[..., None] * [0.3, 0.1, -1.0])
    atlas[y0 : y0 + h, x0 : x0 + w] = np.clip(tint, 0, 255)
    # Round the head by angle about its upright axis, down by height; the seam lies in front.
    keep = hair & (m.keep_uv == 0)
    top = m.P[hair][:, 1].max()
    low = m.P[hair][:, 1].min()
    c = m.crown
    a = np.arctan2(m.P[:, 0] - c[0], c[2] - m.P[:, 2]) / (2 * np.pi) + 0.5
    drop = np.clip((top - m.P[:, 1]) / (top - low), 0, 1)
    tri = np.flatnonzero(keep[m.F].all(1))
    q = a[m.F[tri]]
    wrap = (q.max(1) - q.min(1)) > 0.5
    # Half the strip is one round, so a triangle across the seam runs on into the second half.
    F = m.F[tri]
    over = wrap[:, None] & (q < 0.5)
    old = np.unique(F[over])
    if len(old):
        new = m.take(old)
        a, drop, keep = np.r_[a, a[old] + 1], np.r_[drop, drop[old]], np.r_[keep, keep[old]]
        m.keep_uv = np.r_[m.keep_uv, m.keep_uv[old]]
        to = np.full(len(m.P), -1)
        to[old] = new
        F[over] = to[F[over]]
        m.F[tri] = F
    s = keep
    m.U[s] = np.stack([(x0 + 4 + a[s] / 2 * (w - 8)) / ATLAS, (y0 + 4 + drop[s] * (h - 8)) / ATLAS], 1)


# ---- the work --------------------------------------------------------------------------------------


def build(which, path, dst, skeleton):
    spec = MODELS[which]
    src = Source(path, spec.get("resize", False))
    m = Mesh(list(src.surfaces()))
    T = game_skeleton(skeleton)
    pose = Pose(src.at, T)
    print("limbs:", ", ".join(pose.note))
    if which == "dress":  # the inside of her mouth is part of the face there, on colours of its own
        m.part[(m.part == "face") & (m.U[:, 1] > 0.945) & (m.U[:, 0] < 0.23)] = "mouth"
        # Two single hairs that stand off like wires and sink into the rest.
        wire = np.isin(m.bones, ("Hair_Back_Left_3", "Hair_Back_Right_3"))
        weld = places(m.P)
        piece = components(weld[m.F], weld.max() + 1)[weld]
        for p in np.unique(piece[m.W[:, wire].sum(1) > 0.5]):
            if (piece == p).sum() < 60:
                m.part[piece == p] = "wire"
        m.keep(~m.of("wire"))
    if which == "myuri":  # there too, and so are the lines under her eyes
        dark = (m.part == "face") & (m.U[:, 1] > 0.945)
        m.part[dark] = np.where(m.U[dark, 0] < 0.115, "eyes", "mouth")
        join_lips(m)
        thicker_strands(m, 0.0015)
        laces_out(m)
    count = {p: int(m.of(p).sum()) for p in dict.fromkeys(m.part)}
    print(f"source: {len(m.P)} vertices, {len(m.F)} triangles:", ", ".join(f"{k} {v}" for k, v in count.items()))

    # Weights of the source on our joints. Chains come after the 51 of the body.
    names, parents, at = list(BODY), [None if PARENT[j] is None else BODY.index(PARENT[j]) for j in BODY], [T[j] for j in BODY]
    fold = {b: dict(v) for b, v in FOLD.items()}
    fold.update({b: {j: 1} for b, j in spec["fold"].items()})
    trunk = lambda p: pose.trunk(np.atleast_2d(SCALE * p))[0]
    top = lambda p: SCALE * p + (pose.A["Head"][2] - pose.A["Head"][1])
    shoulder = T["L_UpperArm"][1]

    def off_back(X):
        """Long hair hangs a little further back than in the VR game: the game's shoulders are broader
        and stand further back. One map for the locks and their joints."""
        X = X.copy()
        X[:, 2] -= BEHIND * smooth((shoulder + 0.10 - X[:, 1]) / 0.09) * smooth((0.02 - X[:, 2]) / 0.05)
        return X

    chains = []
    for c in spec["chains"]:
        bones = c["bones"]
        go = top if c["parent"] == "Head" else trunk
        used = lambda k: m.W[:, [m.bones.index(b) for b in [bones[k]] + [b for b, i in c["more"].items() if i == k] if b in m.bones]].sum(1)
        end = src.at["Tail_9"] if c["kind"] == "tail" else None
        while used(len(bones) - 1).max() < 0.05:  # a last bone without weight only marks the tip
            end = src.at[bones.pop()]
        pts = [src.at[b] for b in bones]
        if end is None:  # as far as the last bone's own vertices reach along it
            last = used(len(bones) - 1)
            X = m.P[last > min(0.4, 0.5 * last.max())]
            d = pts[-1] - pts[-2] if len(pts) > 1 else X.mean(0) - pts[-1]
            end = pts[-1] + unit(d) * max(((X - pts[-1]) @ unit(d)).max(), 0.02)
        joints = [f"phys_{c['kind']}_{c['name']}_{k}" for k in range(len(bones))]
        for b, j in zip(bones, joints):
            fold[b] = {j: 1}
        for b, k in c["more"].items():
            fold[b] = {joints[k]: 1}
        pts = np.array([go(p) for p in pts] + [go(end)])
        chains.append((joints + [joints[0][:-1] + "end"], c["parent"], off_back(pts) if c["kind"] == "hair" else pts))
    hold_together([next(p for js, _, p in chains if js[0] == f"phys_hair_{n}_0") for n in spec.get("row", ())])
    for js, parent, pts in chains:
        up = names.index(parent)
        for j, p in zip(js, pts):
            names.append(j)
            parents.append(up)
            at.append(p)
            up = len(names) - 1
    skirt_bones = [b for b in m.bones if b.startswith("Skirt_")]
    q = m.weight("Skirt_")
    W = np.zeros((len(m.P), len(names)))
    for i, b in enumerate(m.bones):
        if b in skirt_bones or not m.W[:, i].any():
            continue
        for j, v in fold[b].items():
            W[:, names.index(j)] += m.W[:, i] * v

    # Everything the face shapes move is the head's alone (the mod needs that).
    moves = np.zeros(len(m.P), bool)
    for d in m.shapes.values():
        moves |= np.abs(d).max(1) > 1e-6
    moves |= np.isin(m.part.astype(str), ("eyes", "mouth"))
    W[moves] = 0
    W[moves, names.index("Head")] = 1

    n = len(m.P)
    close_mouth(m, spec)
    more = len(m.P) - n
    W, moves, q = (np.concatenate([x, x[-more:]]) for x in (W, moves, q))
    W[n:] = 0
    W[n:, names.index("Head")] = 1
    q[n:] = 0

    # Into the game's pose: chains go with what they hang on.
    body = W[:, : len(BODY)].copy()
    for js, parent, _ in chains:
        body[:, BODY.index(parent)] += W[:, [names.index(j) for j in js]].sum(1)
    body[:, BODY.index("Hips")] += q
    m.P = pose(SCALE * m.P, body / body.sum(1, keepdims=True))
    m.P[m.part == "hair"] = off_back(m.P[m.part == "hair"])
    m.shapes = {k: SCALE * d for k, d in m.shapes.items()}
    m.crown = top(src.at["Head"])
    m.W, m.bones = np.c_[W, q], names + ["skirt"]

    finish(m, which, spec, src, names, parents, at, dst)


def hold_together(row, most=0.085):
    """The mod ties locks that hang side by side if their ends are near each other (9 cm, `skin_slots.rs`).
    A lock's end only marks how far its last piece reaches: those of a row of locks that spread out move
    towards each other until they are that near."""
    for _ in range(300):
        for a, b in zip(row, row[1:]):
            d = b[-1] - a[-1]
            far = np.linalg.norm(d)
            if far > most:
                a[-1] += d * (far - most) / far / 2
                b[-1] -= d * (far - most) / far / 2


def add_skirt(m, q, names, parents, at):
    """The skirt's columns, from its own surface; `q`: each vertex' share of the skirt. Returns where
    it begins."""
    cloth = np.isin(m.part.astype(str), ("cloth",))
    tri = (cloth & (q > 0.35))[m.F].all(1)
    root = m.P[cloth & (q > 0.35)][:, 1].max() - 0.01
    s = Skirt(m, tri, root)
    w, hips = s.weights(m.B)
    w, hips = w * q[:, None, None], hips * q
    m.W[:, names.index("Hips")] += hips
    for c in range(COLUMNS):
        up = names.index("Hips")
        for k in range(SEGMENTS + 1):
            names.append(f"phys_cloth_skirt{c}_{k if k < SEGMENTS else 'end'}")
            parents.append(up)
            at.append(s.columns[c][k])
            up = len(names) - 1
        m.W = np.c_[m.W, w[:, c], np.zeros(len(m.P))]
    return s.top


def finish(m, which, spec, src, names, parents, at, dst):
    skirt = spec["skirt"]
    if skirt:
        thin_legs(m, m.P[(m.W[:, -1] > 0.5) & (m.part == "cloth")][:, 1].min(), dict(zip(names, at)))
    m.B = m.P.copy()
    if which == "bakery":
        raise_apron(m, 0.007)
    group = smooth_groups(m)
    N = surface(m, group)[group]
    soft, face = soft_face(m, m.crown)
    N[face] = soft[face]
    share = np.ones(len(m.P))
    lids = moved(m, spec["blink"] + spec["a"])
    share[face] = np.clip(1 - lids[face] / 0.003, 0, 1)
    # (Eyes and lashes are flat. The apron model has far more hair; with finer hands as well one outfit
    # part would near its limit.)
    subdivide(m, ~m.of("mouth", "eyes", *([] if spec["sheet"] else ["hands"])), N, share)

    q = m.W[:, -1].copy()
    m.W = m.W[:, :-1]
    waist = add_skirt(m, q, names, parents, at) if skirt else None

    group = smooth_groups(m)
    N = surface(m, group)[group]
    soft, face = soft_face(m, m.crown)
    k = 0.9 + 0.1 * np.clip(moved(m, spec["a"]) / 0.002, 0, 1)[:, None]
    N[face] = unit(N * (1 - k) + soft * k)[face]
    one_head_of_hair(m, N, m.crown, spec.get("parts"))
    m.N = N
    if not spec["sheet"]:
        # The skirt, and sleeves, trousers and shirt near their edges, are single sheets.
        open_ = np.zeros(len(m.P), bool)
        open_[borders(m, m.of("cloth"))] = True
        X = m.P[open_]
        cloth = m.part == "cloth"
        sheet = np.zeros(len(m.P), bool)
        sheet[cloth] = [((X - p) ** 2).sum(1).min() < 0.06**2 for p in m.P[cloth]]
        if skirt:
            sheet = sheet & (m.P[:, 1] > 1.15) | (q > 0.02) & (m.P[:, 1] < waist - 0.05)
        else:  # the cords round her waist are thinner than two layers
            body = next(k for k, x in enumerate(src.j["images"]) if x["name"].startswith("Holo_Body"))
            light = m.pixel(src.image(body)).max(1)
            weld = places(m.P)
            piece = components(weld[m.F], weld.max() + 1)[weld]
            mostly = lambda q: (np.bincount(piece, q) > 0.5 * np.bincount(piece))[piece]
            sheet &= ~mostly(light < 90)
            m.col[cloth & mostly(light < 140)] = "trousers"
        lining(m, m.of("cloth") & sheet[m.F].all(1) & ~(m.col == "under")[m.F].any(1) & ~(m.col == "edge")[m.F].any(1), 0.004)
    atlas = colours(m, src, which, spec)

    flat = np.linalg.norm(m.N, axis=1) < 0.5  # only used by triangles without any area
    m.N[flat] = [0, 0, 1]
    m.N = unit(m.N)

    # Four influences.
    m.J = np.argsort(-m.W, 1, kind="stable")[:, :4]
    m.w = np.take_along_axis(m.W, m.J, 1)
    m.w[m.w < 0.004] = 0
    m.w /= m.w.sum(1, keepdims=True)
    m.J[m.w == 0] = 0

    at = np.array(at)
    os.makedirs(os.path.dirname(os.path.abspath(dst)), exist_ok=True)
    if not MORPH_ONLY:
        write_glb(dst + ".glb", m, names, parents, at, Image.fromarray(atlas).resize((1024, 1024), Image.LANCZOS))
        with open(dst + ".tex", "wb") as f:
            f.write(struct.pack("<II", ATLAS, ATLAS) + np.dstack([atlas, np.full(atlas.shape[:2], 255, "u1")]).tobytes())
    write_morph(dst + ".morph", m, spec, names.index("Head"))
    weighted = lambda up: sum(1 for i, n in enumerate(names) if n.startswith("phys_") and not n.endswith("_end") and anchor(names, parents, i) == up)
    print(f"{dst}.glb: {len(m.P)} vertices, {len(m.F)} triangles, height {m.P[:, 1].max():.3f} m;",
          "chain joints under " + ", ".join(f"{b} {weighted(b)}" for b in ("Head", "Spine3", "Hips")))


def write_morph(path, m, spec, head):
    """The face's shapes: vertex numbers and offsets."""
    eyes = (m.part == "eyes") & (m.col != "lip line")
    shut = moved(m, spec["blink"]) > 1e-4
    brow = m.P[shut & eyes][:, 1].max()
    nose = np.abs(m.P[:, 0]) < 0.012
    # (The first six are what older builds of the mod know.)
    shapes = {"blink": spec["blink"], "a": spec["a"], "o": spec["o"], **spec["extra"], **face_shapes(m.shapes)}
    out = {}
    for name, parts in shapes.items():
        d = sum(m.shapes[p] for p in parts)
        if name.startswith("blink") or name[:-1] == "eye_smile_":  # shut lids lie flat: what they cover goes back
            side = {"_l": m.P[:, 0] > 0, "_r": m.P[:, 0] < 0}.get(name[-2:], True)
            d[eyes & (np.linalg.norm(d, axis=1) < 1e-5) & (m.P[:, 1] < brow) & side & ~nose] += [0, 0, -0.005]
        out[name] = d
    # Her brows lie behind the fringe. An expression brings them to its front, as they are drawn in the
    # pictures: this far, along the way she looks.
    lines = eyes & ~shut & (np.linalg.norm(out["brow_up_l"] + out["brow_up_r"], axis=1) > 1e-3)
    hair = m.P[m.part == "hair"]
    X = m.P[lines]
    near = [hair[(np.abs(hair[:, 0] - x[0]) < 0.012) & (np.abs(hair[:, 1] - x[1]) < 0.02) & (hair[:, 2] > x[2])] for x in X]
    ahead = np.percentile([h[:, 2].max() - x[2] for h, x in zip(near, X) if len(h)], 75)
    out["brow_front"] = lines[:, None] * np.array([0, 0, ahead + 0.0015])
    print(f"brows come {1000 * ahead:.0f} mm forward to the front of the fringe")
    with open(path, "w") as f:
        f.write("holo-morph 1\n")
        for name, d in out.items():
            v = np.flatnonzero(np.abs(d).max(1) > 1e-5)
            assert (m.J[v, 0] == head).all() and (m.w[v, 0] == 1).all()
            f.write(f"morph {name} " + " ".join(f"{i} {d[i][0]:.5f} {d[i][1]:.5f} {d[i][2]:.5f}" for i in v) + "\n")
    print(f"{path}: {len(out)} face shapes:", " ".join(out))


def anchor(names, parents, i):
    while names[i].startswith("phys_"):
        i = parents[i]
    return names[i]


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("model", choices=sorted(MODELS))
    p.add_argument("source")
    p.add_argument("out")
    p.add_argument("--skeleton", default=os.path.join(HERE, "../private/rdr2/tools/skeletons/v.json"))
    p.add_argument("--morph-only", action="store_true")
    a = p.parse_args()
    global MORPH_ONLY
    MORPH_ONLY = a.morph_only
    build(a.model, a.source, a.out[:-4] if a.out.endswith(".glb") else a.out, a.skeleton)


if __name__ == "__main__":
    main()
