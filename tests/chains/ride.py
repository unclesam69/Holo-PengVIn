"""Draws what `chains ride` (all its moments) or ride.rs (one of five per pose) wrote:

  python3 ride.py <ride.txt> <out.png> [moment of each pose, 0-4]
"""
import sys, ast
import numpy as np
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

poses = []
for l in open(sys.argv[1]):
    kind, rest = l.split(" ", 1)
    if kind == "pose":
        poses.append((rest.strip(), [], [], [], []))
    elif kind in ("leg", "body"):
        poses[-1][1 if kind == "leg" else 4].append(np.array(ast.literal_eval("[" + rest.replace("] [", "], [") + "]")))
    else:
        poses[-1][2 if kind == "cloth" else 3].append(np.array(ast.literal_eval(rest)))
k = int(sys.argv[3]) if len(sys.argv) > 3 else 4
names = []
for p in poses:
    n = p[0].split("|")[0]
    if n not in names:
        names.append(n)
pick = [[p for p in poses if p[0].split('|')[0] == n][min(k, sum(p[0].split('|')[0] == n for p in poses) - 1)] for n in names]
fig, ax = plt.subplots(3, len(pick), figsize=(4.6 * len(pick), 13))
views = [("side (ahead is right)", 1, 2), ("front", 0, 2), ("top", 0, 1)]
hue = plt.cm.hsv(np.linspace(0, 1, 9))
for c, (name, legs, cloth, tail, body) in enumerate(pick):
    for r, (v, x, y) in enumerate(views):
        a = ax[r][c]
        for i, leg in enumerate(legs):
            a.plot(leg[:, x], leg[:, y], color="0.75" if i else "0.55", lw=22, solid_capstyle="round", zorder=1)
        for b in body:
            a.plot(b[:, x], b[:, y], color="0.9", lw=26, solid_capstyle="round", zorder=0)
        ring = np.array(cloth)
        for j in range(ring.shape[1]):
            q = np.vstack([ring[:, j], ring[:1, j]])
            a.plot(q[:, x], q[:, y], color="0.3", lw=0.6, zorder=2)
        for i, col in enumerate(cloth):
            a.plot(col[:, x], col[:, y], "-o", ms=3, color=hue[i], lw=1.8, label=str(i), zorder=3)
        for t in tail:
            a.plot(t[:, x], t[:, y], "-o", ms=4, color="saddlebrown", lw=3, zorder=3)
        a.set_aspect("equal"); a.set_title(f"{name}: {v}", fontsize=9); a.grid(alpha=0.3)
        if r == 0 and c == 0:
            a.legend(fontsize=7, ncol=4)
plt.tight_layout(); plt.savefig(sys.argv[2], dpi=62)
