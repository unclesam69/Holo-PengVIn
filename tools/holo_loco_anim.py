#!/usr/bin/env python3
"""Packs Holo's way of standing, walking and running (HoloStyle.anim) for the style layer, loco.rs.

Everything comes from the owner's own files, nothing is in here:
- GTA VI's own locomotion clips (anim.rpf): a woman's walks and runs for the look, and the playable
  character's normal ones for comparison (the layer needs to know what the game would do anyway).
  They are taken out with OpenRAGE (`openrage extract`) and decoded by a small program built on its
  rage-formats crate.
- The real Holo: the clips of the second Spice and Wolf VR game, as exported by AssetRipper, for
  standing and small gestures.

Layout (little endian): "HLOC", u16 version (1), u16 bones, u16 clips, u16 steps per stride; per bone
its name's joaat (u32); per clip: u8 kind (0 her gait, 1 the game's gait, 2 calm standing, 3 a gesture,
4 the game's standing, one per foot in front; 16 more for a run), u8 strides, u16 frames, f32 speed (m/s), f32 stride (m), f32 length (s); then
its frames. Kind 5 is a gesture she makes only when asked to. After the last clip, for every gesture (3 and 5) in
order: its name and the face that goes with it (an expression's id or nothing), each a u8 length and UTF-8.
A frame: the hips' place, 3 x i16 (/16384 m), relative to the middle of the feet when
standing and to the character's origin when walking (there without drift, and x and y around 0); how far the left foot is ahead of the right one and
above it, 2 x i16 (/16384 m); per bone how it is turned from the rest pose, in object space (+X right,
+Y forward, +Z up; the rest pose faces +Y), 4 x i16 (/32767). Gaits run through `strides` strides of 32
frames, the left foot furthest forward at frame 0 and the right one at 16; the others are 30 a second.

usage: holo_loco_anim.py --vr2 <VR2 export>/Assets [--vr1 <VR1 export>/Assets] --out private/anim/HoloStyle.anim
         [--keep FILE]       a file made before: GTA's own clips are taken from it, the rest is made anew
         [--cd DIR]          the clip dictionaries, already extracted (or a place to extract them to)
         [--game DIR]        the game, to extract them from
         [--openrage DIR]    OpenRAGE's source tree with a release build (~/tools/openrage)
         [--skeleton JSON]   the game's skeleton (private/rdr2/tools/skeletons/v.json)
         [--work DIR]        for the decoder and what it reads (default: a temporary folder)
"""
import argparse, json, math, os, re, struct, subprocess, sys, tempfile
import numpy as np

BONES = ["SKEL_Pelvis", "SKEL_Spine0", "SKEL_Spine1", "SKEL_Spine2", "SKEL_Spine3", "SKEL_Neck0", "SKEL_Head"] + [
    f"SKEL_{s}_{b}" for s in "LR" for b in ("Clavicle", "UpperArm", "Forearm", "Hand")]
LEGS = [f"SKEL_{s}_{b}" for s in "LR" for b in ("Thigh", "Calf", "Foot")]
STEPS = 32

G = "gameplay@locomotion@"
LUCIA = "mega_female_character@lucia@normal@standing@"
FEMALE = G + "female_type@hotel_population@sugarbaby@var_02@normal@"
KAT = G + "female_character@kat@normal@standing@"
SN = "@stance_neutral"
# (kind, dictionary, clip, strides to keep)
GAITS = [
    (0, FEMALE + "walk_very_slow" + SN, "move", 4), (0, FEMALE + "walk_slow" + SN, "move", 4),
    (0, FEMALE + "walk" + SN, "move", 4), (0, FEMALE + "walk_fast" + SN, "move", 4),
    (0, KAT + "run_slow" + SN, "move", 3), (0, KAT + "run" + SN, "move", 3),
    (1, LUCIA + "pa@walk@neutral", "standing@walk_very_slow" + SN + "/move", 1), (1, LUCIA + "pa@walk@neutral", "standing@walk_slow" + SN + "/move", 1),
    (1, LUCIA + "pa@walk@neutral", "standing@walk" + SN + "/move", 1), (1, LUCIA + "pa@walk@neutral", "standing@walk_fast" + SN + "/move", 1),
    (1, LUCIA + "pa@run@neutral", "standing@run_slow" + SN + "/move", 1), (1, LUCIA + "pa@run@neutral", "standing@run" + SN + "/move", 1),
    (1, LUCIA + "pa@sprint@neutral", "standing@sprint" + SN + "/move", 1),
]
IDLE = [(LUCIA + "idle", "idle@stance_left/idle"), (LUCIA + "idle", "idle@stance_right/idle")]
# (kind, take, from, to): passages of the real Holo standing.
STANDING = [
    (2, 48, 17.9, 21.4), (2, 30, 10.9, 16.3), (2, 16, 14.0, 19.2),
    (3, 11, 1.2, 8.4, "Look about, hands on hips", ""),
    (3, 37, 13.6, 19.0, "Head to either side", ""),
    (3, 41, 3.0, 9.5, "Look over her shoulder", ""),
    (3, 16, 4.0, 13.6, "Hands behind her back", ""),
    (3, 41, 11.2, 23.5, "Arms folded", ""),
]
# The same from the first VR game, where the player can touch her: what she does there without a word. (A number instead
# of a clip's name: a take of the second game. New ones go to the end: gestures are asked for by their number.)
# After the way the arms are held: "slower" stretches the time, "arms" takes arms from another passage: which, the take,
# the second, the way they are held there, and how far they turn with the chest (1) or hang down as they did there (0).
FIRST = "/Resources/objects/character/holo_bakery_low/Holo_Bakery.prefab"
TOUCHED = [
    (3, "Fureai_05", 0.0, 6.6, "Stretch", "happy", "wide"),
    (3, "Fureai_07", 0.0, 4.95, "Tilt her head", "gentle", "hips"),
    (5, "Fureai_02", 0.0, 3.6, "Lean in, teasing", "smirk", "hips"),
    (5, "Fureai_06", 0.0, 4.95, "Alas!", "sad", "wide"),
    (5, "Fureai_25_1", 2.9, 7.0, "Giggle", "laughing", "wide"),
    # Her head goes right back at 11.0 s, a hand at her mouth. (The other one is held out there: she has just eaten.)
    (5, "Fureai_25_1", 9.5, 12.3, "Yawn behind her hand", "yawning", "wide", {"slower": 1.45, "arms": ("L", 48, 17.9, "stand", 0.35)}),
    # (Her arms dangle there.)
    (5, "Fureai_15", 0.0, 5.3, "Rock from side to side, bored", "unimpressed", "wide", {"arms": ("LR", 16, 7.0, "close behind", 1.0)}),
    (5, 11, 13.0, 18.9, "Sigh, arms folded", "sulking", "folded"),
]

# The fastest a gesture may be: a wrist, m/s, and the head, degrees/s.
PACE = (1.45, 230)
# How the arms are brought in: from how far out (m), how much of the rest stays, how much of the wrist's bend.
ARMS_IN = {"walk": (0.27, 0.6, 0.55), "run": (0.30, 0.45, 0.5), "stand": (0.26, 0.6, 1.0), "hips": (0.25, 0.4, 1.0), "behind": (0.27, 0.8, 1.0, 0.05), "close behind": (0.27, 0.8, 1.0, 0.025),
           "folded": (0.26, 0.6, 1.0, 0.0, 0.05), "wide": (0.60, 1.0, 1.0)}


def joaat(s):
    h = 0
    for c in s.lower().encode():
        h = (h + c) & 0xFFFFFFFF
        h = (h + (h << 10)) & 0xFFFFFFFF
        h ^= h >> 6
    h = (h + (h << 3)) & 0xFFFFFFFF
    h ^= h >> 11
    return (h + (h << 15)) & 0xFFFFFFFF


# --------------------------------------------------------------------------- quaternions (x, y, z, w)
def mul(a, b):
    a, b = np.broadcast_arrays(a, b)
    ax, ay, az, aw = np.moveaxis(a, -1, 0)
    bx, by, bz, bw = np.moveaxis(b, -1, 0)
    return np.stack([aw * bx + ax * bw + ay * bz - az * by, aw * by - ax * bz + ay * bw + az * bx,
                     aw * bz + ax * by - ay * bx + az * bw, aw * bw - ax * bx - ay * by - az * bz], -1)


def conj(q):
    return q * np.array([-1.0, -1.0, -1.0, 1.0])


def unit(q):
    return q / np.linalg.norm(q, axis=-1, keepdims=True)


def turned(q, v):
    v = np.broadcast_to(v, q.shape[:-1] + (3,))
    u = q[..., :3]
    t = 2 * np.cross(u, v)
    return v + q[..., 3:] * t + np.cross(u, t)


def about(axis, deg):
    a = np.radians(np.asarray(deg, float)) / 2
    return np.concatenate([np.asarray(axis, float) * np.sin(a)[..., None], np.cos(a)[..., None]], -1)


def between(a, b):
    a, b = a / np.linalg.norm(a), b / np.linalg.norm(b)
    return unit(np.array([*np.cross(a, b), 1 + a @ b]))


def of_matrix(m):
    w = math.sqrt(max(0, 1 + m[0, 0] + m[1, 1] + m[2, 2])) / 2
    v = [math.copysign(math.sqrt(max(0, 1 + 2 * m[i, i] - np.trace(m))) / 2, m[(i + 2) % 3, (i + 1) % 3] - m[(i + 1) % 3, (i + 2) % 3]) for i in range(3)]
    return unit(np.array([*v, w]))


def smooth(x, n):
    k = np.hanning(2 * n + 1)
    return np.convolve(np.pad(x, n, "edge"), k / k.sum(), "valid")


# --------------------------------------------------------------------------------- the game's skeleton
HALF = np.array([0.0, 0.0, 1.0, 0.0])  # the rest pose faces -Y: half a turn about +Z


class Skeleton:
    def __init__(self, path):
        self.bones = json.load(open(path))
        self.index = {b[0]: i for i, b in enumerate(self.bones)}
        self.hash = [joaat(b[0]) for b in self.bones]
        self.rest = {n: self.place(n, {}, {}, 1, {}) for n in self.index}
        self.rest = {n: (turned(HALF, p[0]), mul(HALF, q[0])) for n, (p, q) in self.rest.items()}

    def place(self, name, rot, at, n, seen):
        i = self.index[name] if isinstance(name, str) else name
        if i not in seen:
            _, _, parent, t, q = self.bones[i][:5]
            q = rot.get(self.hash[i], np.tile(np.array(q, float), (n, 1)))
            t = at.get(self.hash[i], np.tile(np.array(t, float), (n, 1)))
            if parent >= 0:
                pt, pq = self.place(parent, rot, at, n, seen)
                q, t = mul(pq, q), pt + turned(pq, t)
            seen[i] = (t, q)
        return seen[i]


# ------------------------------------------------------------------------------- the game's own clips
DUMPER = r"""
fn main() {
    let keep: std::collections::HashSet<u32> = std::env::var("KEEP").unwrap().split(',').map(|x| x.parse().unwrap()).collect();
    let mut out = String::from("{");
    for f in std::env::args().skip(1) {
        let r = rage_resource::Resource { version: 0, system: std::fs::read(&f).unwrap(), graphics: vec![] };
        let d = rage_formats::clip6::parse(&r).expect(&f);
        for c in &d.clips {
            let n = ((c.parts[0].end - c.parts[0].start) * 30.0).round().max(0.0) as usize + 1;
            if out.len() > 1 { out.push(','); }
            out += &format!("\n\"{}|{}\":[", std::path::Path::new(&f).file_stem().unwrap().to_str().unwrap(), c.name);
            let mut first = true;
            for p in &c.parts {
                let a = &d.animations[p.animation];
                for (t, tr) in a.tracks.iter().enumerate().filter(|(_, tr)| keep.contains(&tr.bone_hash)) {
                    let v: Vec<String> = (0..n).map(|k| format!("{:?}", a.value(t, a.frame_at(p.start + k as f32 / 30.0 * p.rate)).unwrap_or([0.0; 4]))).collect();
                    if !first { out.push(','); }
                    first = false;
                    out += &format!("[{},{},[{}]]", tr.bone_hash, tr.kind_hash, v.join(","));
                }
            }
            out.push(']');
        }
    }
    println!("{out}}}");
}
"""


def game_clips(a, sk, work):
    """{(dictionary, clip): (places and turns per bone, the character's own way)}"""
    want = sorted({g[1] for g in GAITS + [(4, *i) for i in IDLE]})
    cd = a.cd or os.path.join(work, "cd")
    os.makedirs(cd, exist_ok=True)
    lost = [w for w in want if not os.path.exists(f"{cd}/{w}.#cd")]
    if lost:
        if not a.game:
            sys.exit("not extracted yet, give --game: " + ", ".join(lost))
        base = "anim.rpf/anim/ingame/gameplay/locomotion/"
        mega = "anim.rpf/anim/megadictionaries/gameplay/locomotion/clip_mega_female_character.rpf/"
        where = lambda w: mega if w.startswith("mega") else base + ("clip_female_character.rpf/" if "female_character" in w else "clip_female_type.rpf/")
        subprocess.run([a.openrage + "/target/release/openrage", "extract", "--game", a.game, "-o", cd] + [where(w) + w + ".#cd" for w in lost], check=True)
    crate = os.path.join(work, "dump")
    os.makedirs(crate + "/src", exist_ok=True)
    open(crate + "/src/main.rs", "w").write(DUMPER)
    open(crate + "/Cargo.toml", "w").write(
        '[package]\nname="dump"\nversion="0.1.0"\nedition="2021"\n[dependencies]\n'
        + "".join(f'{c}={{path="{a.openrage}/crates/{c}"}}\n' for c in ("rage-formats", "rage-resource")) + "[profile.release]\nopt-level=1\n[workspace]\n")
    subprocess.run(["cargo", "build", "--release", "--offline", "-q"], cwd=crate, check=True, env={**os.environ, "CARGO_TARGET_DIR": crate + "/target"})
    need = set()
    for n in BONES + LEGS:
        i = sk.index[n]
        while i >= 0:
            need.add(sk.hash[i])
            i = sk.bones[i][2]
    out = subprocess.run([crate + "/target/release/dump"] + [f"{cd}/{w}.#cd" for w in want], check=True, capture_output=True,
                         env={**os.environ, "KEEP": ",".join(map(str, need | {0}))}).stdout
    clips = {}
    for k, tracks in json.loads(out).items():
        dic, clip = k.split("|")
        rot, at, way = {}, {}, None
        for b, kind, v in tracks:
            v = np.array(v, float)
            if kind == 0x98E1750C and b:
                rot[b] = unit(v)
            elif kind == 0xF791A95F and b:
                at[b] = v[:, :3]
            elif kind == 0x7E58C0A0 and b == 0:
                way = v[:, :3]
        n, seen = len(tracks[0][2]), {}
        clips[dic, clip] = ({b: sk.place(b, rot, at, n, seen) for b in BONES + LEGS}, way)
    return clips


def sampled(pose, f, n):
    """A loop's pose at the fractional frames f (n: frames in the loop)."""
    f = np.asarray(f) % n
    i = f.astype(int)
    u = (f - i)[:, None]
    out = {}
    for b, (t, q) in pose.items():
        a, c = q[i], q[i + 1]
        c = c * np.where((a * c).sum(1) < 0, -1, 1)[:, None]
        out[b] = (t[i] + (t[i + 1] - t[i]) * u, unit(a + (c - a) * u))
    return out


def strides(pose):
    """Where each foot is furthest forward: the loop's frames, and per stride (left, right, next left)."""
    y = pose["SKEL_L_Foot"][0][:-1, 1] - pose["SKEL_R_Foot"][0][:-1, 1]
    n = len(y)
    f = np.fft.rfft(y - y.mean())
    k = int(np.abs(f).argmax())
    f[4 * k + 1:] = 0
    fine = np.fft.irfft(f, 16 * n) * 16
    first = np.fft.irfft(np.where(np.arange(len(f)) == k, f, 0), 16 * n)
    top = int(first.argmax()) % (16 * n // k)
    L = 16 * n / k

    def best(at, s):
        w = np.arange(int(at - L / 5), int(at + L / 5))
        return w[(s * fine[w % (16 * n)]).argmax()] / 16

    marks = [(best(top + i * L, 1), best(top + (i + 0.5) * L, -1), best(top + (i + 1) * L, 1)) for i in range(k)]
    return n, marks


def gait(pose, way, keep):
    n, marks = strides(pose)
    keep = min(keep, len(marks))
    speed = float(np.linalg.norm((way[-1] - way[0])[:2]) / (n / 30))
    u = np.arange(STEPS // 2) / (STEPS // 2)
    at = np.concatenate([np.concatenate([a + (b - a) * u, b + (c - b) * u]) for a, b, c in marks])
    s = sampled(pose, at, n)
    k = len(marks)
    if keep < k:  # one stride: the mean of all; more: the first few, led back into the first
        s2 = {}
        for b, (t, q) in s.items():
            t, q = t.reshape(k, STEPS, 3), q.reshape(k, STEPS, 4)
            q = q * np.where((q * q[:1]).sum(-1) < 0, -1, 1)[..., None]
            if keep == 1:
                s2[b] = (t.mean(0), unit(q.mean(0)))
            else:
                t, q = t[:keep].reshape(-1, 3), q[:keep].reshape(-1, 4)
                # What is missing to the first frame again, spread over the last half stride.
                m = STEPS // 2
                w = np.arange(1, m + 1) / m
                w = (w * w * (3 - 2 * w))[:, None] * (m / (m + 1))
                extra_t, extra_q = s[b][0][keep * STEPS], s[b][1][keep * STEPS]
                t[-m:] += w * (t[0] - extra_t)
                e = q[0] * (1 if q[0] @ extra_q > 0 else -1) - extra_q
                q[-m:] = unit(q[-m:] + w * e)
                s2[b] = (t, q)
        s, k = s2, keep
    return s, k, speed, speed * n / 30 / len(marks)


# ------------------------------------------------------------------------------------- the real Holo
class Takes:
    """The VR game's Holo: her clips on the game's skeleton."""
    MAP = {"SKEL_Pelvis": "Hips", "SKEL_Spine0": "Spine", "SKEL_Spine1": "Spine1", "SKEL_Spine2": "Spine2", "SKEL_Spine3": "Spine3",
           "SKEL_Neck0": "Neck", "SKEL_Head": "Head"}
    for _s, _S in (("L", "Left"), ("R", "Right")):
        for _b, _B in (("Clavicle", "Shoulder"), ("UpperArm", "Arm"), ("Forearm", "ForeArm"), ("Hand", "Hand"), ("Thigh", "UpLeg"), ("Calf", "Leg"), ("Foot", "Foot")):
            MAP[f"SKEL_{_s}_{_b}"] = _S + _B

    def __init__(self, assets, sk, prefab="/Game/AddressableResources/Prefabs/Characters/Holo.prefab", clips="/AnimationClip/Take 001_%s.anim"):
        self.clips, self.sk = assets + clips, sk
        s = open(assets + prefab, encoding="utf8", errors="replace").read()
        docs = {m[2]: (int(m[1]), m[3]) for m in re.finditer(r"^--- !u!(\d+) &(-?\d+).*?\n(.*?)(?=^--- |\Z)", s, re.S | re.M)}
        ref = lambda b, k: (re.search(r"^  " + k + r": \{fileID: (-?\d+)", b, re.M) or [0, None])[1]
        vec = lambda b, k: np.array([float(x) for x in re.findall(r"[xyzw]: ([-\d.eE+]+)", re.search(r"^  " + k + r": (.*)$", b, re.M)[1])])
        name = {i: re.search(r"^  m_Name: (.*)$", b, re.M)[1] for i, (t, b) in docs.items() if t == 1}
        self.tr = {i: (name.get(ref(b, "m_GameObject"), "?"), ref(b, "m_Father"), vec(b, "m_LocalPosition"), vec(b, "m_LocalRotation"), vec(b, "m_LocalScale")[0])
                   for i, (t, b) in docs.items() if t == 4}
        self.by = {}
        for i, x in self.tr.items():
            self.by.setdefault(x[0], i)
        w = self.world({}, 1)
        self.rp = {k: self.point(v[0][0]) for k, v in w.items()}
        self.rq = {k: self.quat(v[1][0]) for k, v in w.items()}
        # Both rest poses stretch the arms differently: how to turn the one's bones into the other's.
        self.align = {}
        g, v = (lambda b: sk.rest[b][0]), (lambda b: self.rp[b])
        for s, S in (("L", "Left"), ("R", "Right")):
            for b, c, vb, vc in (("Clavicle", "UpperArm", "Shoulder", "Arm"), ("UpperArm", "Forearm", "Arm", "ForeArm"), ("Forearm", "Hand", "ForeArm", "Hand"),
                                 ("Thigh", "Calf", "UpLeg", "Leg"), ("Calf", "Foot", "Leg", "Foot")):
                self.align[f"SKEL_{s}_{b}"] = between(g(f"SKEL_{s}_{c}") - g(f"SKEL_{s}_{b}"), v(S + vc) - v(S + vb))

            def frame(a, b):
                x = a / np.linalg.norm(a)
                z = np.cross(x, b)
                z /= np.linalg.norm(z)
                return np.stack([x, np.cross(z, x), z], 1)
            f = lambda k: g(f"SKEL_{s}_Finger{k}1")
            self.align[f"SKEL_{s}_Hand"] = of_matrix(
                frame(v(S + "HandMiddle1") - v(S + "Hand"), v(S + "HandIndex1") - v(S + "HandPinky1")) @ frame(f(2) - g(f"SKEL_{s}_Hand"), f(1) - f(4)).T)
        legs = lambda p, *n: sum(np.linalg.norm(p(a) - p(b)) for a, b in zip(n, n[1:]))
        self.scale = legs(g, "SKEL_L_Thigh", "SKEL_L_Calf", "SKEL_L_Foot") / legs(v, "LeftUpLeg", "LeftLeg", "LeftFoot")
        self.cache = {}

    # Unity's axes are left-handed (+Y up, +Z forward), ours right-handed (+Z up, +Y forward).
    quat = staticmethod(lambda q: np.stack([-q[..., 0], -q[..., 2], -q[..., 1], q[..., 3]], -1))
    point = staticmethod(lambda p: np.stack([p[..., 0], p[..., 2], p[..., 1]], -1))

    def world(self, curves, n):
        seen = {}

        def go(i):
            if i not in seen:
                name, parent, t, q, s = self.tr[i]
                q = unit(curves.get((name, "r"), np.tile(q, (n, 1))))
                t = curves.get((name, "t"), np.tile(t, (n, 1)))
                if parent in self.tr:
                    pt, pq, ps = go(parent)
                    t, q, s = pt + turned(pq, t * ps), mul(pq, q), s * ps
                seen[i] = (t, q, s)
            return seen[i]
        extra = [S + "Hand" + f + "1" for S in ("Left", "Right") for f in ("Middle", "Index", "Pinky")]
        return {k: go(self.by[k])[:2] for k in list(self.MAP.values()) + extra}

    def take(self, k):
        if k in self.cache:
            return self.cache[k]
        s = open(self.clips % k, errors="replace").read()
        ts = np.arange(0, float(re.search(r"m_StopTime: ([-\d.e]+)", s)[1]), 1 / 30)
        curves = {}
        for sec, c in (("m_RotationCurves", "r"), ("m_PositionCurves", "t")):
            a = s.find("\n  " + sec + ":")
            b = min(x for x in (s.find("\n  " + z + ":", a + 5) for z in ("m_CompressedRotationCurves", "m_EulerCurves", "m_PositionCurves", "m_ScaleCurves", "m_FloatCurves")) if x > 0)
            for blk in s[a:b].split("\n  - curve:")[1:]:
                p = re.search(r"\n    path: (.*)", blk)[1].split("/")[-1]
                if re.search("Tail|Skirt|Hair|Ear|Pouch|Face", p):
                    continue
                t = np.array(re.findall(r"\n        time: (\S+)", blk), float)
                v = np.array([[float(x) for x in re.findall(r"[xyzw]: ([^,}]+)", l)] for l in re.findall(r"\n        value: \{(.*)\}", blk)])
                if len(t) != len(v) or not len(t):
                    continue
                if c == "r":
                    v = v * np.cumprod(np.concatenate([[1], np.where((v[1:] * v[:-1]).sum(1) < 0, -1, 1)]))[:, None]
                curves[p, c] = np.stack([np.interp(ts, t, v[:, i]) for i in range(v.shape[1])], 1)
        w = self.world(curves, len(ts))
        pose = {}
        parent = dict(zip(BONES[1:7], BONES[:6]))
        for s in "LR":
            for c in (("Spine3", s + "_Clavicle", s + "_UpperArm", s + "_Forearm", s + "_Hand"), ("Pelvis", s + "_Thigh", s + "_Calf", s + "_Foot")):
                parent.update({"SKEL_" + b: "SKEL_" + p for p, b in zip(c, c[1:])})
        for b in BONES + LEGS:
            rt, rq = self.sk.rest[b]
            q = mul(mul(self.quat(w[self.MAP[b]][1]), conj(self.rq[self.MAP[b]])), mul(self.align.get(b, np.array([0, 0, 0, 1.0])), rq))
            if b in parent:
                p = parent[b]
                pt, pq = self.sk.rest[p]
                t = pose[p][0] + turned(pose[p][1], turned(conj(pq), rt - pt))
            else:
                t = self.point(w["Hips"][0]) * self.scale
            pose[b] = (t, unit(q))
        self.cache[k] = pose
        return pose

    def standing(self, k, a, b):
        """Seen from the feet: their middle and mean direction (slowly followed: she shifts them now and then)."""
        pose = self.take(k)
        feet = [pose[f"SKEL_{s}_Foot"] for s in "LR"]
        mid = np.stack([smooth((feet[0][0][:, i] + feet[1][0][:, i]) / 2, 20) for i in (0, 1)] + [np.zeros(len(feet[0][0]))], 1)
        yaw = 0
        for s, (_, q) in zip("LR", feet):
            d = turned(mul(q, conj(self.sk.rest[f"SKEL_{s}_Foot"][1])), np.array([0, 1.0, 0]))
            yaw = yaw + np.unwrap(np.arctan2(-d[:, 0], d[:, 1])) / 2
        back = about([0, 0, 1.0], np.degrees(-smooth(yaw, 20)))
        i = slice(int(a * 30), int(b * 30) + 1)
        return {n: (turned(back[i], t[i] - mid[i]), mul(back[i], q[i])) for n, (t, q) in pose.items()}


# ------------------------------------------------------------------------------------------ the file
def put(sk, pose, kind, k, speed, stride, length, hips):
    n = len(hips)
    lift = [pose["SKEL_L_Foot"][0][:, i] - pose["SKEL_R_Foot"][0][:, i] for i in (1, 2)]
    d = [np.concatenate([hips, np.stack(lift, 1)], 1) * 16384]
    for b in BONES:
        q = unit(mul(pose[b][1], conj(sk.rest[b][1])))
        q = q * np.cumprod(np.concatenate([[1 if q[0, 3] >= 0 else -1], np.where((q[1:] * q[:-1]).sum(1) < 0, -1, 1)]))[:, None]
        d.append(q * 32767)
    d = np.concatenate(d, 1).round()
    assert np.abs(d).max() <= 32767 and np.isfinite(d).all()
    return struct.pack("<BBHfff", kind, k, n, speed, stride, length) + d.astype("<i2").tobytes()


def calmly(sk, pose, slower=1.0):
    """The makers of the VR games let her move very briskly. Where a wrist is faster than PACE[0] (m/s, seen from her
    hips) or her head turns faster than PACE[1] (degrees/s), the passage takes longer, with no jump in its pace.
    All of it takes `slower` times as long."""
    t, q = pose["SKEL_Pelvis"]
    back = conj(mul(q, conj(sk.rest["SKEL_Pelvis"][1])))
    speed = lambda x: np.linalg.norm(np.gradient(x, axis=0), axis=1) * 30
    wrist = np.maximum(*[speed(turned(back, pose[f"SKEL_{s}_Hand"][0] - t)) for s in "LR"])
    h = pose["SKEL_Head"][1]
    d = np.abs((h[1:] * h[:-1]).sum(1)).clip(0, 1)
    head = np.degrees(2 * np.arccos(d)) * 30
    head = np.maximum(np.r_[head, head[-1]], np.r_[head[0], head])
    k = np.maximum(np.maximum(wrist / PACE[0], head / PACE[1]), slower)
    wide = np.array([k[max(i - 3, 0):i + 4].max() for i in range(len(k))])
    g = np.exp(-0.5 * (np.arange(-6, 7) / 2.5) ** 2)
    k = np.convolve(np.pad(wide, 6, "edge"), g / g.sum(), "valid")
    at = np.r_[0, np.cumsum((k[1:] + k[:-1]) / 2)]
    u = np.interp(np.arange(int(at[-1]) + 1), at, np.arange(len(k)))
    i = np.minimum(u.astype(int), len(k) - 2)
    f = (u - i)[:, None]
    out = {}
    for b, (t, q) in pose.items():
        q = q * np.cumprod(np.concatenate([[1], np.where((q[1:] * q[:-1]).sum(1) < 0, -1, 1)]))[:, None]
        out[b] = (t[i] + (t[i + 1] - t[i]) * f, unit(q[i] + (q[i + 1] - q[i]) * f))
    return out


def upright(sk, pose, kind):
    """Some takes were played bent over something, or facing it. What such a passage leans and looks aside
    on the whole is lessened, its movement stays. The arms hang as they did."""
    of = lambda b, v: turned(mul(pose[b][1], conj(sk.rest[b][1])), np.array(v))
    lean = lambda b: np.degrees(np.arcsin(np.clip(of(b, [0.0, 0.0, 1.0])[:, 1], -1, 1))).mean()
    def yaw(b):
        f = of(b, [0.0, 1.0, 0.0])
        return np.degrees(np.arctan2(-f[:, 0], f[:, 1])).mean()
    back = max(lean("SKEL_Spine3") - 6, 0) * (1.0 if kind == 2 else 0.5)
    chest, head = (yaw("SKEL_Spine3") * 0.4, yaw("SKEL_Head") * 0.55) if kind == 2 else (0.0, 0.0)
    out = dict(pose)
    for b, (up, look) in {"Spine0": (0.25, 0.25), "Spine1": (0.5, 0.5), "Spine2": (0.75, 0.75), "Spine3": (1, 1), "Neck0": (0.8, 1.0), "Head": (0.35, None),
                          **{f"{s}_{n}": (u, 1) for s in "LR" for n, u in (("Clavicle", 1), ("UpperArm", 0.3), ("Forearm", 0.3), ("Hand", 0.3))}}.items():
        t, q = pose["SKEL_" + b]
        aside = head if look is None else chest * look
        out["SKEL_" + b] = (t, unit(mul(mul(about([0.0, 0.0, 1.0], -aside), about([1.0, 0.0, 0.0], back * up)), q)))
    return out


def between_all(a, b):
    a, b = a / np.linalg.norm(a, axis=1)[:, None], b / np.linalg.norm(b, axis=1)[:, None]
    return unit(np.concatenate([np.cross(a, b), 1 + (a * b).sum(1)[:, None]], 1))


def arms_in(sk, pose, clear, keep, wrist=1.0, back=0.0, fold=0.0):
    """Holds the arms closer: what a wrist is further out from the middle of the hips than `clear` (m) is
    lessened to `keep` of it, by turning the whole arm at the shoulder and bending the elbow to suit.
    The hands' own bend is lessened to `wrist` of it; hands behind her go `back` further, clear of her
    clothes, and hands in front of her `fold` nearer. She is slimmer than those the clips were made for,
    and the walks and runs hold the arms out like someone balancing."""
    out = dict(pose)
    hips_t, hips_q = pose["SKEL_Pelvis"]
    straight = lambda b: mul(pose[b][1], conj(sk.rest[b][1]))
    for s, side in (("L", -1.0), ("R", 1.0)):
        u, f, h = (f"SKEL_{s}_{b}" for b in ("UpperArm", "Forearm", "Hand"))
        (at, aq), (bt, bq), (ct, cq) = pose[u], pose[f], pose[h]
        across = turned(mul(hips_q, conj(sk.rest["SKEL_Pelvis"][1])), np.array([side, 0.0, 0.0]))
        far = ((ct - hips_t) * across).sum(1) - clear
        far = 0.5 * (far + np.sqrt(far * far + 0.03 ** 2))  # (without a corner)
        to = ct - across * (far * (1 - keep))[:, None]
        ahead = turned(mul(hips_q, conj(sk.rest["SKEL_Pelvis"][1])), np.array([0.0, 1.0, 0.0]))
        behind = np.clip((0.06 - ((ct - hips_t) * ahead).sum(1)) / 0.1, 0, 1)
        front = np.clip((((ct - hips_t) * ahead).sum(1) - 0.08) / 0.1, 0, 1)
        to = to - ahead * (back * behind * behind * (3 - 2 * behind) + fold * front * front * (3 - 2 * front))[:, None]
        a, b = np.linalg.norm(bt - at, axis=1), np.linalg.norm(ct - bt, axis=1)
        d = to - at
        r = np.clip(np.linalg.norm(d, axis=1), np.abs(a - b) + 1e-3, (a + b) * 0.9995)
        way = d / np.linalg.norm(d, axis=1)[:, None]
        pole = turned(between_all(ct - at, d), bt - at)
        pole -= way * (pole * way).sum(1)[:, None]
        pole /= np.maximum(np.linalg.norm(pole, axis=1), 1e-6)[:, None]
        along = (a * a + r * r - b * b) / (2 * r)
        elbow = at + way * along[:, None] + pole * np.sqrt(np.maximum(a * a - along * along, 0))[:, None]
        to = at + way * r[:, None]
        fore = between_all(ct - bt, to - elbow)
        # How the hand is bent against the forearm, compared with the rest pose.
        bent = mul(conj(straight(f)), straight(h))
        bent = bent * np.where(bent[:, 3:] < 0, -1, 1)
        less = unit(np.concatenate([bent[:, :3] * wrist, 1 - (1 - bent[:, 3:]) * wrist], 1))
        out[u] = (at, unit(mul(between_all(bt - at, elbow - at), aq)))
        out[f] = (elbow, unit(mul(fore, bq)))
        out[h] = (to, unit(mul(mul(mul(fore, straight(f)), less), sk.rest[h][1])))
    return out


def arms_of(sk, pose, sides, like, follow):
    """The arms (`sides`: L, R or both) as at the first moment of the passage `like`. They turn with the chest as far as
    `follow` says; what is left of 1 stays as it was there against the ground, as an arm does that just hangs."""
    out = dict(pose)
    turn = mul(pose["SKEL_Spine3"][1], conj(like["SKEL_Spine3"][1][0]))
    for s in sides:
        last = "SKEL_Spine3"
        for b, f in ((f"SKEL_{s}_Clavicle", 1.0), *((f"SKEL_{s}_{b}", follow) for b in ("UpperArm", "Forearm", "Hand"))):
            t, q = like[b][0][0], like[b][1][0]
            along = mul(turn, q)
            still = q * np.where((along * q).sum(1) < 0, -1, 1)[:, None]
            place = out[last][0] + turned(out[last][1], turned(conj(like[last][1][0]), t - like[last][0][0]))
            out[b] = (place, unit(still + (along - still) * f))
            last = b
    return out


def kept(path):
    """GTA's own clips out of a file made before: they are the first in it, and their number is known."""
    d = open(path, "rb").read()
    n, at, out = struct.unpack_from("<H", d, 8)[0], 12 + 4 * len(BONES), []
    assert d[:4] == b"HLOC" and struct.unpack_from("<2H", d, 4) == (1, len(BONES))
    for _ in range(min(n, len(GAITS) + len(IDLE))):
        size = 16 + struct.unpack_from("<H", d, at + 2)[0] * (10 + 8 * len(BONES))
        out.append(d[at:at + size])
        at += size
    return out


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    repo = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    p.add_argument("--vr2", required=True)
    p.add_argument("--vr1")
    p.add_argument("--out", required=True)
    p.add_argument("--keep")
    p.add_argument("--cd")
    p.add_argument("--game")
    p.add_argument("--openrage", default=os.path.expanduser("~/tools/openrage"))
    p.add_argument("--skeleton", default=repo + "/private/rdr2/tools/skeletons/v.json")
    p.add_argument("--work")
    a = p.parse_args()
    if not os.path.abspath(a.out).startswith(repo + "/private/") and os.path.abspath(a.out).startswith(repo + "/"):
        sys.exit("this file is made of game data: keep it under private/")
    sk = Skeleton(a.skeleton)
    tmp = tempfile.TemporaryDirectory()
    work = os.path.abspath(a.work or tmp.name)
    out = kept(a.keep) if a.keep else []
    clips = {} if a.keep else game_clips(a, sk, work)
    find = lambda dic, clip: next(v for (d, c), v in clips.items() if d == dic and (c == clip or c.endswith("@" + clip)))
    for kind, dic, clip, keep in [] if a.keep else GAITS:
        pose, way = find(dic, clip)
        s, k, speed, stride = gait(pose, way, keep)
        if kind == 0:
            s = arms_in(sk, s, *ARMS_IN["run" if "run" in dic else "walk"])
        # The hips' sway within a stride counts, not that the character's origin runs ahead of them or
        # that she drifts over several: the clips are mixed by speed and don't agree about that.
        hips = s["SKEL_Pelvis"][0].copy()
        far = np.concatenate([hips] * 3)
        run = np.stack([np.convolve(far[:, i], np.r_[0.5, np.ones(STEPS - 1), 0.5] / STEPS, "same") for i in range(3)], 1)[len(hips):2 * len(hips)]
        hips -= run - [0, 0, hips[:, 2].mean()]
        out.append(put(sk, s, kind + 16 * bool(re.search("@(run|sprint)", dic + clip)), k, speed, stride, stride / speed, hips))
        print(f"{'her' if kind == 0 else 'the game'}: {dic.replace(G, '')} {clip}: {speed:.2f} m/s, stride {stride:.2f} m, {k} strides")
    takes = Takes(a.vr2, sk)
    rest = ([] if a.keep else [(find(*i)[0], 4, "the game's " + i[1]) for i in IDLE]) + [(takes.standing(k, x, y), kind, f"take {k}, {x} to {y} s") for kind, k, x, y, *_ in STANDING]
    names = [n[4:6] for n in STANDING if n[0] == 3]
    hold, other = {}, {}
    if a.vr1:
        first = Takes(a.vr1, sk, FIRST, "/Resources/animations/minigame/%s.anim")
        for kind, k, x, y, name, face, how, *more in TOUCHED:
            rest.append(((takes if isinstance(k, int) else first).standing(k, x, y), kind, f"{k}, {x} to {y} s"))
            hold[rest[-1][2]] = how
            other[rest[-1][2]] = more[0] if more else {}
            names.append((name, face))
    for pose, kind, what in rest:
        if kind != 4:
            if kind != 5:
                pose = upright(sk, pose, kind)
            how = [hold[what]] if what in hold else [k for k, v in {"hips": "take 11,", "behind": "take 16, 4.0", "folded": "take 41, 11.2"}.items() if v in what]
            pose = arms_in(sk, pose, *ARMS_IN[(how + ["stand"])[0]])
            more = other.get(what, {})
            if "arms" in more:
                sides, k, x, how, follow = more["arms"]
                like = arms_in(sk, upright(sk, takes.standing(k, x, x + 0.1), 2), *ARMS_IN[how])
                pose = arms_of(sk, pose, sides, like, follow)
            if kind in (3, 5):
                pose = calmly(sk, pose, more.get("slower", 1.0))
        feet = (pose["SKEL_L_Foot"][0] + pose["SKEL_R_Foot"][0]) / 2
        hips = pose["SKEL_Pelvis"][0] - feet
        if kind == 4:  # its mean is all that is needed
            hips = np.tile(hips.mean(0), (2, 1))
            pose = {b: (np.tile(t.mean(0), (2, 1)), np.tile(unit((q * np.where((q * q[:1]).sum(1) < 0, -1, 1)[:, None]).mean(0)), (2, 1))) for b, (t, q) in pose.items()}
        out.append(put(sk, pose, kind, 0, 0.0, 0.0, (len(hips) - 1) / 30, hips))
        print(f"standing ({kind}): {what}: hips {hips.mean(0).round(3)} from the feet")
    data = b"HLOC" + struct.pack("<4H", 1, len(BONES), len(out), STEPS) + b"".join(struct.pack("<I", joaat(b)) for b in BONES) + b"".join(out)
    data += b"".join(bytes([len(s.encode())]) + s.encode() for n in names for s in n)
    os.makedirs(os.path.dirname(os.path.abspath(a.out)), exist_ok=True)
    open(a.out, "wb").write(data)
    print(a.out, len(data), "bytes")


if __name__ == "__main__":
    main()
