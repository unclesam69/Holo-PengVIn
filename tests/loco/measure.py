#!/usr/bin/env python3
"""Measures what loco.rs makes of a recording of the real skeleton.

    rustc -O --edition 2021 -o /tmp/loco tests/loco/main.rs
    /tmp/loco run private/anim/HoloStyle.anim private/cart-test151/motion.f32 /tmp/o.f32 [rate=60]
    tests/loco/measure.py /tmp/o.f32 [from] [to]        (seconds from the start of the recording)

Prints the foot error, leg and arm lengths, the largest turn from one frame to the next of each bone,
the shaking above 8 Hz (even frame times only: rate=...), the joints' ranges and how far hands and
elbows get into the body, each for the game's own pose and for the layer's.
"""
import sys
import numpy as np

B = ("Pelvis Spine0 Spine1 Spine2 Spine3 Neck0 Head L_Clavicle L_UpperArm L_Forearm L_Hand R_Clavicle R_UpperArm "
     "R_Forearm R_Hand L_Thigh L_Calf L_Foot R_Thigh R_Calf R_Foot").split()
X = {b: i for i, b in enumerate(B)}
PAR = [-1, 0, 1, 2, 3, 4, 5, 4, 7, 8, 9, 4, 11, 12, 13, 0, 15, 16, 0, 18, 19]


def load(path, lo=0.0, hi=1e9):
    a = np.fromfile(path, "<f4").reshape(-1, 3 + 42 * 7)
    a = a[(a[:, 0] >= lo) & (a[:, 0] <= hi)]
    return a[:, 0].astype(float), a[:, 2], a[:, 3:150].reshape(-1, 21, 7).astype(float), a[:, 150:].reshape(-1, 21, 7).astype(float)


def angle(a, b):
    return np.degrees(2 * np.arccos(np.clip(np.abs((a * b).sum(-1)), 0, 1)))


def bend(p, a, b, c):
    """Degrees between a-b and b-c: 0 is a straight joint."""
    u, v = p[:, X[b], :3] - p[:, X[a], :3], p[:, X[c], :3] - p[:, X[b], :3]
    return np.degrees(np.arccos(np.clip((u * v).sum(1) / np.linalg.norm(u, axis=1) / np.linalg.norm(v, axis=1), -1, 1)))


def depth(pt, a, b, r):
    """How deep points are in a capsule, metres."""
    d = b - a
    t = np.clip(((pt - a) * d).sum(1) / (d * d).sum(1), 0, 1)[:, None]
    return r - np.linalg.norm(pt - a - d * t, axis=1)


def shake(x, rate):
    """RMS above 8 Hz, per bone (a filter rather than a spectrum: the ends of a recording don't meet)."""
    n = np.arange(-(m := int(rate * 0.4)), m + 1)
    low = np.sinc(2 * 8 / rate * n) * np.blackman(len(n) + 2)[1:-1]
    low /= low.sum()
    flat = x.reshape(len(x), -1)
    high = np.stack([flat[m:-m, k] - np.convolve(flat[:, k], low, "valid") for k in range(flat.shape[1])], 1)
    return np.sqrt((high.reshape(-1, *x.shape[1:]) ** 2).sum(-1).mean(0))


def main():
    t, w, g, s = load(sys.argv[1], *(float(x) for x in sys.argv[2:4]))
    dt = np.diff(t)
    print(f"{len(t)} frames, {t[-1] - t[0]:.1f} s, style on screen: mean {w.mean():.2f}")
    for f in ("L_Foot", "R_Foot"):
        e, q = np.linalg.norm(g[:, X[f], :3] - s[:, X[f], :3], axis=1), angle(g[:, X[f], 3:], s[:, X[f], 3:])
        print(f"{f}: off by at most {e.max() * 1e3:.4f} mm, {q.max():.3f} deg")
    for n, (a, b) in {"thigh": ("Thigh", "Calf"), "calf": ("Calf", "Foot"), "upper arm": ("UpperArm", "Forearm"), "forearm": ("Forearm", "Hand")}.items():
        e = max(np.abs(np.linalg.norm(s[:, X[k + b], :3] - s[:, X[k + a], :3], axis=1) - np.linalg.norm(g[:, X[k + b], :3] - g[:, X[k + a], :3], axis=1)).max() for k in ("L_", "R_"))
        print(f"{n}: length changes by at most {e * 1e3:.3f} mm")
    ok = (dt > 0.004) & (dt < 0.05)
    print("largest turn between frames (deg; 99.9th percentile of deg/s), game | layer")
    for i, b in enumerate(B):
        a, c = angle(g[1:, i, 3:], g[:-1, i, 3:])[ok], angle(s[1:, i, 3:], s[:-1, i, 3:])[ok]
        m = np.linalg.norm(np.diff(s[:, i, :3], axis=0), axis=1)[ok]
        mg = np.linalg.norm(np.diff(g[:, i, :3], axis=0), axis=1)[ok]
        print(f"  {b:11s} {a.max():6.1f} {np.percentile(a / dt[ok], 99.9):6.0f} | {c.max():6.1f} {np.percentile(c / dt[ok], 99.9):6.0f}    moves {mg.max() * 1e3:5.1f} | {m.max() * 1e3:5.1f} mm")
    if dt.std() < 1e-4:
        r = 1 / dt.mean()
        a, c = shake(g[..., :3], r), shake(s[..., :3], r)
        print("shaking above 8 Hz (RMS mm), game | layer: " + ", ".join(f"{b} {a[i] * 1e3:.2f}|{c[i] * 1e3:.2f}" for i, b in enumerate(B)))
    print("joints (deg from straight, 0.1..99.9 %), game | layer")
    for n, j in {"L knee": ("L_Thigh", "L_Calf", "L_Foot"), "R knee": ("R_Thigh", "R_Calf", "R_Foot"), "L elbow": ("L_UpperArm", "L_Forearm", "L_Hand"), "R elbow": ("R_UpperArm", "R_Forearm", "R_Hand"),
                 "waist": ("Pelvis", "Spine1", "Spine3"), "neck": ("Spine3", "Neck0", "Head")}.items():
        print(f"  {n:8s}" + " |".join("%6.0f ..%5.0f" % tuple(np.percentile(bend(p, *j), [0.1, 99.9])) for p in (g, s)))
    print("inside the body (mm, 0 = clear), game | layer")
    for side in "LR":
        for n, r in (("Hand", 0.035), ("Forearm", 0.035)):
            row = []
            for p in (g, s):
                pt = p[:, X[f"{side}_{n}"], :3]
                P = lambda b: p[:, X[b], :3]
                d = np.maximum.reduce([depth(pt, P("L_Thigh"), P("R_Thigh"), 0.08 + r), depth(pt, P("Pelvis"), P("Spine3"), 0.09 + r),
                                       depth(pt, P("L_Thigh"), P("L_Calf"), 0.07 + r), depth(pt, P("R_Thigh"), P("R_Calf"), 0.07 + r)])
                row.append(f"{max(0, d.max()) * 1e3:5.0f} ({(d > 0.02).mean() * 100:4.1f} % over 20)")
            print(f"  {side} {n:8s}" + " |".join(row))


if __name__ == "__main__":
    main()
