"""Measures and draws what tests/chains/main.rs wrote.

  measure.py table  <run.bin> [reference.bin]     numbers per chain group and phase
  measure.py patches <run.bin>                    legs through the skirt, also between columns
  measure.py paths  <run.bin> <out.png>           tip against time, new and old solver
  measure.py strip  <run.bin> <out.png> <tail|hair|cloth> t0 t1 n    side, back and top views
"""
import sys, os
import numpy as np
np.set_printoptions(suppress=True, precision=1, linewidth=170)
HERE = os.path.dirname(os.path.abspath(__file__))
chains = []
for l in open(HERE + '/rig.txt'):
    w = l.split()
    if w and w[0] == 'chain': chains.append([w[1], w[2], 0, []])
    elif w and w[0] == 'p': chains[-1][2] += 1; chains[-1][3].append(float(w[4]))
NC, NP = 16, sum(c[2] for c in chains)
off, o = {}, 0
for k, n, m, r in chains: off[k + ':' + n] = (o, m, np.array(r)); o += m
# phases by the recording's clock; everything else runs on game time
WALL = dict(stand=(2, 12), after=(16, 29), walk=(30.4, 33), run=(36.6, 39.6), stop=(39.6, 42), turns=(42, 47), steps=(48, 55), still=(58, 69))
def load(f):
    a = np.fromfile(f, '<f4').reshape(-1, 6 + NC * 7 + NP * 9)
    c = a[:, 6:6 + NC * 7].reshape(-1, NC, 7); p = a[:, 6 + NC * 7:].reshape(-1, NP, 3, 3)
    global PH
    t, wall = a[:, 0].astype('f8'), a[:, 1]
    PH = {k: tuple(np.interp(v, wall, t)) for k, v in WALL.items()}
    return t, a[:, 2], a[:, 3:6], c, p
def chain(p, n, who): o, m, r = off[n]; return p[:, o:o + m, who]
def hf(t, x, lo, hi):
    """RMS acceleration above 8 Hz, m/s2: median over windows of 0.8 s, because the recorder itself
    stalled the game for a moment every 1.2 s or so and the pose jumps there."""
    if hi - lo > 1.2: return float(np.median([hf1(t, x, a, a + .8) for a in np.arange(lo, hi - .8, .2)]))
    return hf1(t, x, lo, hi)
def hf1(t, x, lo, hi, cut=8.0):
    m = (t >= lo) & (t <= hi); tt, xx = t[m], x[m]; rate = min((len(tt) - 1) / (tt[-1] - tt[0]), 1 / np.median(np.diff(tt)))
    n = int((hi - lo) * rate); u = lo + np.arange(n) / rate; s = 0
    w = np.blackman(n)
    for k in range(3):
        y = np.interp(u, tt, xx[:, k]); y = (y - np.polyval(np.polyfit(u - lo, y, 1), u - lo)) * w
        F = np.fft.rfft(y); f = np.fft.rfftfreq(n, 1 / rate); g = f > cut
        s += (2 * np.abs(F[g]) ** 2 * (2 * np.pi * f[g]) ** 4).sum() / n / (w ** 2).sum()
    return s ** .5
def depth(c, x, r):
    """Deepest penetration of points into capsules, m; roots (first third) left out."""
    a, b = c[:, None, :, :3], c[:, None, :, 3:6]; ab = b - a; q = x[:, :, None]
    f = np.clip(((q - a) * ab).sum(-1) / np.maximum((ab ** 2).sum(-1), 1e-9), 0, 1)
    d = np.linalg.norm(q - a - f[..., None] * ab, axis=-1) - c[:, None, :, 6] - r[None, :, None]
    return -d.min(-1)
def patches(f):
    """Legs through the cloth between and along the columns: for every phase the share of frames in
    which a leg capsule comes out through the sheet spanned by neighbouring columns, and how far."""
    t, dt, w, c, p = load(f); ring = [n for n in off if n.startswith('cloth:')]
    X = np.stack([chain(p, n, 0) for n in ring], 1); S = np.stack([chain(p, n, 2) for n in ring], 1); mid = X[:, :, 0].mean(1)
    for ph, (lo, hi) in PH.items():
        k = (t >= lo) & (t <= hi); out = []
        for A in (X, S):
            B = np.roll(A, -1, 1); worst = np.zeros(k.sum()); by = {}
            for u in (0, .25, .5, .75):
                C = A * (1 - u) + B * u
                for v in (0, .5):
                    D = C[:, :, 1:-1] * (1 - v) + C[:, :, 2:] * v if v else C[:, :, 1:]
                    q = D[k][:, :, :, None]; a, b = c[k][:, None, None, 12:, :3], c[k][:, None, None, 12:, 3:6]; ab = b - a
                    g = np.clip(((q - a) * ab).sum(-1) / (ab ** 2).sum(-1), 0, 1); e = q - a - g[..., None] * ab
                    r = c[k][:, None, None, 12:, 6]; d = r - np.linalg.norm(e, axis=-1)
                    worst = np.maximum(worst, d.max((1, 2, 3)))
            out += [worst.mean() * 1e3, np.percentile(worst, 95) * 1e3, worst.max() * 1e3]
        print(f'{ph:6} sheet inside a leg, mm: mean {out[0]:4.0f} p95 {out[1]:4.0f} max {out[2]:4.0f}   | without physics {out[3]:4.0f} {out[4]:4.0f} {out[5]:4.0f}')
def table(f, ref=None):
    t, dt, w, c, p = load(f); R = load(ref) if ref else None
    print(f'{os.path.basename(f)}: {len(t)} frames, median dt {np.median(dt[1:])*1e3:.1f} ms')
    print('                 HF accel >8 Hz, m/s2         tip off the style, mm     deepest body mm     error to ref mm')
    print('group  phase   anchor     old     new new,abs   |  mean   p95   max   |   new    skin   old   | rms   max')
    for g in ('tail', 'back', 'side', 'front', 'bang', 'ear', 'cloth', 'pouch'):
        names = [n for n in off if n.startswith(g + ':') or n.startswith('hair:' + g)]
        for ph, (lo, hi) in PH.items():
            m = (t >= lo) & (t <= hi); H = np.zeros(4); D = []; pen = [0, 0, 0]; E = []
            for n in names:
                new, old, sty = (chain(p, n, k) for k in range(3)); o, k, r = off[n]
                H = np.maximum(H, [hf(t, sty[:, -1], lo, hi), hf(t, old[:, -1] - sty[:, -1], lo, hi), hf(t, new[:, -1] - sty[:, -1], lo, hi), hf(t, new[:, -1] - new[:, 0], lo, hi)])
                D.append(np.linalg.norm(new[m, -1] - sty[m, -1], axis=1)); b = max(2, int(k * .4)) if k > 2 else 1
                if g != 'ear':
                    pen = [max(pen[0], depth(c[m], new[m, b:], r[b:]).max()), max(pen[1], depth(c[m], new[m, b:], 0 * r[b:]).max()), max(pen[2], depth(c[m], old[m, b:], 0 * r[b:]).max())]
                if R:
                    q = chain(R[4], n, 0)[:, -1]; q = np.stack([np.interp(t[m], R[0], q[:, a]) for a in range(3)], 1); E.append(np.linalg.norm(new[m, -1] - q, axis=1))
            D = np.concatenate(D) * 1e3; pen = np.array(pen) * 1e3; e = np.concatenate(E) * 1e3 if E else np.zeros(1)
            print(f'{g:6} {ph:6} {H[0]:7.2f} {H[1]:7.2f} {H[2]:7.2f} {H[3]:7.2f}   | {D.mean():5.0f} {np.percentile(D,95):5.0f} {D.max():5.0f}   | {pen[0]:5.1f}  {pen[1]:5.1f} {pen[2]:5.1f}   | {np.sqrt((e**2).mean()):4.1f} {e.max():5.1f}')
def paths(f, out):
    import matplotlib; matplotlib.use('Agg'); import matplotlib.pyplot as plt
    t, dt, w, c, p = load(f); v = np.linalg.norm(np.diff(w[:, :2], axis=0), axis=1) / np.maximum(dt[1:], 1e-3); v[v > 12] = 0
    rows = ['tail:tail', 'hair:back4', 'hair:sideL', 'cloth:Center_Front', 'cloth:Center_Back', 'ear:L']
    fig, ax = plt.subplots(len(rows) * 2 + 1, 1, figsize=(26, 30), sharex=True)
    k = np.ones(9) / 9; ax[0].plot(t[1:], np.convolve(v, k, 'same'), 'k', lw=1); ax[0].plot(t, np.unwrap(w[:, 2]), 'b', lw=.8); ax[0].set_ylabel('speed, yaw')
    for i, n in enumerate(rows):
        for a, l in ((0, 'x right'), (1, 'y forward')):
            q = ax[1 + 2 * i + a]
            for who, col, lw in ((2, '0.6', .7), (1, 'tab:red', .6), (0, 'tab:blue', 1)):
                if who == 1 and not n.startswith('hair'): continue
                q.plot(t, chain(p, n, who)[:, -1, a], color=col, lw=lw)
            q.set_ylim(*np.percentile(np.r_[chain(p, n, 0)[:, -1, a], chain(p, n, 2)[:, -1, a]], [.05, 99.9]) + [-.04, .04]); q.set_ylabel(n.split(':')[1] + ' ' + l); q.grid(alpha=.3)
    ax[-1].set_xlim(0, t[-1]); ax[-1].set_xticks(range(0, 70, 2)); fig.tight_layout(); fig.savefig(out, dpi=60)
def strip(f, out, what, t0, t1, n):
    from PIL import Image, ImageDraw
    t, dt, w, c, p = load(f); n = int(n); T = np.linspace(float(t0), float(t1), n); W, Hh = 150, 330; S = 165
    im = Image.new('RGB', (W * n, Hh * 2 + 190), 'white'); d = ImageDraw.Draw(im)
    names = {'tail': ['tail:tail'], 'hair': [k for k in off if k.startswith('hair')] + ['ear:L', 'ear:R'], 'cloth': [k for k in off if k.startswith('cloth')]}[what]
    for i, u in enumerate(T):
        j = np.searchsorted(t, u); x0 = W * i
        for view, (ax, ay, oy, oz) in enumerate(((1, 2, 0, .85), (0, 2, Hh, .85), (0, 1, 2 * Hh, .55))):
            P = lambda q: (x0 + W / 2 + q[ax] * S * (1 if view != 1 else -1) - (0 if view else -25 if what == 'x' else 0), oy + (oz - q[ay]) * S)
            for k in range(NC):
                if what == 'hair' and view == 2 and k >= 12: continue
                a, b, r = P(c[j, k, :3]), P(c[j, k, 3:6]), c[j, k, 6] * S
                d.line([a, b], fill='#dddddd', width=int(2 * r))
                for q in (a, b): d.ellipse([q[0] - r, q[1] - r, q[0] + r, q[1] + r], fill='#dddddd')
            for nme in names:
                o, m, r = off[nme]
                for who, col in ((2, '#e0a030'), (0, '#1040c0')):
                    q = [P(z) for z in chain(p, nme, who)[j]]
                    if who == 0 and what == 'tail':
                        for z, rr in zip(q, r): rr *= S; d.ellipse([z[0] - rr, z[1] - rr, z[0] + rr, z[1] + rr], outline='#80a0e0')
                    d.line(q, fill=col, width=2 if who == 0 else 1)
            d.line([(x0, oy), (x0 + W, oy)], fill='black')
        d.text((x0 + 4, 4), '%.2f s' % u, fill='black')
    d.text((60, 4), 'side, forward ->', fill='red'); d.text((60, Hh + 4), 'back view', fill='red'); d.text((60, 2 * Hh + 4), 'top, forward up', fill='red')
    im.save(out)
if __name__ == '__main__':
    globals()[sys.argv[1]](*sys.argv[2:])
