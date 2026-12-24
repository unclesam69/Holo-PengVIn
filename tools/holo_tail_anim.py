#!/usr/bin/env python3
"""Takes the real Holo's tail movements out of the second Spice and Wolf VR game's clips (as exported by AssetRipper).

    holo_tail_anim.py scan ASSETS OUT.npz        every take's tail, 30 times a second, seen from her hips
    holo_tail_anim.py pack IN.npz OUT.anim       the passages below, for the chains (chains.rs)

HoloTail.anim (little endian): "HTAL", u16 version (1), u16 pieces of the tail, u16 takes, then per take: u16 mood, u16 frames
(30 a second), and per frame and piece, root to tip, which way it points, seen from her hips: 3 x i16 (/32767), x to her
right, y ahead, z up. Moods: 0 as usual (rests, swishes now and then), 1 happy (quick and high), 2 restless (lashing), 3 low
(hangs still), 4 held high. The owner's own files: nothing of them is in here or in git.
"""
import os, re, struct, sys
import numpy as np
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
FPS, JOINTS = 30, 9
# mood: takes of the VR game
TAKES = {0: (66, 36, 34, 120, 140, 149, 16), 1: (31, 51, 62, 15, 57), 2: (86, 90, 24, 83), 3: (118, 110, 141), 4: (27,)}


def pack(a, out):
    Z = np.load(a)
    h = Z["hips"]

    def ours(p):                    # out of the hips' own axes; Unity: y up, z ahead
        u = h[:3]
        t = 2 * np.cross(u, p)
        p = p + h[3] * t + np.cross(u, t)
        return np.stack([p[..., 0], p[..., 2], p[..., 1]], -1)
    body, n = b"", 0
    for mood, takes in TAKES.items():
        for k in takes:
            d = np.diff(ours(Z[f"t{k}"].astype(float)), axis=1)
            d /= np.linalg.norm(d, axis=2, keepdims=True)
            # Swinging right round to her front it would brush through her arms: held back there.
            d[..., 1] = np.where(d[..., 1] > 0, 0.3 * d[..., 1], d[..., 1]) - 0.12
            d /= np.linalg.norm(d, axis=2, keepdims=True)
            # In many takes it is held to one side throughout: turned back, most of the way, to behind her.
            tip = d.sum(1).mean(0)
            turn = -0.85 * np.arctan2(tip[0], -tip[1])
            c, s = np.cos(turn), np.sin(turn)
            d = np.stack([d[..., 0] * c - d[..., 1] * s, d[..., 0] * s + d[..., 1] * c, d[..., 2]], -1)
            assert np.isfinite(d).all() and d.shape[1] == JOINTS - 1
            body += struct.pack("<HH", mood, len(d)) + (d * 32767).round().astype("<i2").tobytes()
            n += 1
    open(out, "wb").write(b"HTAL" + struct.pack("<HHH", 1, JOINTS - 1, n) + body)
    print(out, n, "takes,", round(len(body) / 1e6, 2), "MB")


def curves(path, want):
    """{bone: (times, values xyzw)} of the rotation curves of the bones named in `want`, and the length."""
    s = open(path, errors="replace").read()
    if "path: Holo_Mitsuami_Reference/" not in s:
        return None, 0
    end = float(re.search(r"m_StopTime: ([-\d.e]+)", s)[1])
    a = s.find("\n  m_RotationCurves:")
    b = min(x for x in (s.find("\n  " + z + ":", a + 5) for z in ("m_CompressedRotationCurves", "m_EulerCurves", "m_PositionCurves")) if x > 0)
    out = {}
    for blk in s[a:b].split("\n  - curve:")[1:]:
        p = re.search(r"\n    path: (.*)", blk)[1].split("/")[-1]
        if p not in want:
            continue
        t = np.array(re.findall(r"\n        time: (\S+)", blk), float)
        v = np.array([[float(x) for x in re.findall(r"[xyzw]: ([^,}]+)", l)] for l in re.findall(r"\n        value: \{(.*)\}", blk)])
        if len(t) == len(v) and len(t):
            v = v * np.cumprod(np.concatenate([[1], np.where((v[1:] * v[:-1]).sum(1) < 0, -1, 1)]))[:, None]
            out[p] = (t, v)
    return out, end


def scan(a):
    path, tr, by, chain = a
    from holo_loco_anim import unit, mul, turned, conj
    names = [tr[i][0] for i in chain] + ["Hips", "LeftFoot", "RightFoot"]
    c, end = curves(path, set(names))
    if not c or end < 3:
        return None
    ts = np.arange(0, end, 1 / FPS)
    n = len(ts)
    local = lambda i: unit(np.stack([np.interp(ts, c[tr[i][0]][0], c[tr[i][0]][1][:, k]) for k in range(4)], 1)) if tr[i][0] in c else np.tile(tr[i][3], (n, 1))
    q = np.tile([0, 0, 0, 1.0], (n, 1))
    p, at = np.zeros((n, 3)), []
    for i in chain:                 # from below the hips to the tip, in the hips' own axes
        p = p + turned(q, np.tile(tr[i][2], (n, 1)) * 1.0)
        q = mul(q, local(i))
        at.append(p)
    keyed = sum(tr[i][0] in c for i in chain)
    return os.path.basename(path)[:-5].replace("Take 001_", ""), np.stack(at, 1).astype("f4"), keyed


if __name__ == "__main__" and sys.argv[1] == "pack":
    pack(*sys.argv[2:4])
elif __name__ == "__main__" and sys.argv[1] == "scan":
    from multiprocessing import Pool
    from holo_loco_anim import Takes
    A, out = sys.argv[2:4]

    class Bare(Takes):              # only her skeleton
        def __init__(self, assets):
            s = open(assets + "/Game/AddressableResources/Prefabs/Characters/Holo.prefab", encoding="utf8", errors="replace").read()
            docs = {m[2]: (int(m[1]), m[3]) for m in re.finditer(r"^--- !u!(\d+) &(-?\d+).*?\n(.*?)(?=^--- |\Z)", s, re.S | re.M)}
            ref = lambda b, k: (re.search(r"^  " + k + r": \{fileID: (-?\d+)", b, re.M) or [0, None])[1]
            vec = lambda b, k: np.array([float(x) for x in re.findall(r"[xyzw]: ([-\d.eE+]+)", re.search(r"^  " + k + r": (.*)$", b, re.M)[1])])
            name = {i: re.search(r"^  m_Name: (.*)$", b, re.M)[1] for i, (t, b) in docs.items() if t == 1}
            self.tr = {i: (name.get(ref(b, "m_GameObject"), "?"), ref(b, "m_Father"), vec(b, "m_LocalPosition"), vec(b, "m_LocalRotation"), vec(b, "m_LocalScale")[0]) for i, (t, b) in docs.items() if t == 4}
            self.by = {}
            for i, x in self.tr.items():
                self.by.setdefault(x[0], i)
    B = Bare(A)
    up, i = [], B.by["Tail_9"]
    while B.tr[i][0] != "Hips":
        up.append(i)
        i = B.tr[i][1]
    chain = up[::-1]
    print("from her hips:", [B.tr[i][0] for i in chain])
    F = sorted((A + "/AnimationClip/" + f for f in os.listdir(A + "/AnimationClip") if f.startswith("Take")), key=os.path.getsize)
    F = [f for f in F if 1e6 < os.path.getsize(f) < 3e8]
    with Pool(int(os.environ.get("JOBS", "2")), maxtasksperchild=8) as pool:
        R = [r for r in pool.imap_unordered(scan, [(f, {i: B.tr[i] for i in chain}, None, chain) for f in F]) if r]
    # her rest pose, the same way
    from holo_loco_anim import mul, turned
    q, p, at = np.array([[0, 0, 0, 1.0]]), np.zeros((1, 3)), []
    for i in chain:
        p = p + turned(q, B.tr[i][2][None])
        q = mul(q, B.tr[i][3][None])
        at.append(p[0])
    np.savez_compressed(out, names=[r[0] for r in R], keyed=[r[2] for r in R], rest=np.array(at), chain=[B.tr[i][0] for i in chain], hips=B.tr[B.by["Hips"]][3], **{"t" + r[0]: r[1] for r in R})
    print(len(R), "takes,", round(sum(len(r[1]) for r in R) / FPS / 60, 1), "minutes")
