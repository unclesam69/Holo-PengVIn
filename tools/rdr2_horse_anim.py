#!/usr/bin/env python3
"""Packs RDR2's gaits of a harness horse (JSON from the clip dumper) for the mod.

GTA VI's horse has RDR2's horse skeleton bone for bone, so the local rotations go in as they are.
Layout (little endian): "CGAT", u16 bones, u16 clips; u32 bone name hash x bones; per clip: f32 speed
(m/s, forward), f32 turn (rad/s, left positive), u16 frames, u16 strides, u8 set (0 usual, 1 pulling
hard, 2 backwards), u8 gait (0 walk, 1 trot, 2 canter, 3 gallop), u8 way (0 straight, 1 left,
2 right), u8 0; then f32 x strides: the frames where the left hind foot is furthest forward; then per
frame (1/30 s): the root's place, 3 x f32, and rotation, 4 x i16 (x 32767), and a local rotation,
4 x i16, per bone. Clips are loops: the last frame is the first.
usage: rdr2_horse_anim.py RDR2_SKELETON.json GTA6_SKELETON.json OUT DUMP.json..."""
import json, math, struct, sys

# The dictionaries RDR2's own motions of a draft horse name (@draft_horse@normal and @strain).
# (set, gait, dictionary, speed if the clip's own path is not to be trusted)
STAGES = [
    (0, 0, "draft@normal@walk_slow", None), (0, 0, "draft@normal@walk", None), (0, 0, "draft@normal@walk_fast", None),
    (0, 1, "draft@normal@trot_slow", 2.35), (0, 1, "draft@normal@trot", 4.48), (0, 1, "normal@trot_fast", None),
    (0, 2, "normal@canter_l", None), (0, 2, "normal@canter_l_fast", None),
    (0, 3, "normal@gallop_l_fast", None),
    (1, 0, "draft@strain@walk_slow", None), (1, 0, "draft@strain@walk", None), (1, 0, "draft@strain@walk_fast", None),
    (1, 1, "draft@strain@trot_slow", None), (1, 1, "draft@strain@trot", None), (1, 1, "draft@strain@trot_fast", None),
    (1, 2, "draft@strain@canter_l_slow", None), (1, 2, "draft@strain@canter_l", None),
    (2, 0, "normal@walk_back_fast", None),
]


def joaat(s):
    h = 0
    for c in s.lower().encode():
        h = (h + c) & 0xFFFFFFFF
        h = (h + (h << 10)) & 0xFFFFFFFF
        h ^= h >> 6
    h = (h + (h << 3)) & 0xFFFFFFFF
    h ^= h >> 11
    return (h + (h << 15)) & 0xFFFFFFFF


def mul(a, b):
    ax, ay, az, aw = a
    bx, by, bz, bw = b
    return (aw * bx + ax * bw + ay * bz - az * by, aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw, aw * bw - ax * bx - ay * by - az * bz)


def unit(q):
    n = math.sqrt(sum(x * x for x in q)) or 1
    return tuple(x / n for x in q)


def turned(q, v):
    x, y, z, _ = mul(mul(q, (*v, 0)), (-q[0], -q[1], -q[2], q[3]))
    return (x, y, z)


def far(a, b):
    a, b = unit(a), unit(b)
    return math.dist(a, b if sum(x * y for x, y in zip(a, b)) > 0 else [-x for x in b])


def mended(v):
    """Without a frame that belongs to the next clip of the same animation (at the end) or stands
    out from both its neighbours."""
    v = list(v)
    if far(v[0], v[-1]) > 0.2:
        # Back to the last frame that is on its way to the first one.
        v[-1] = v[0]
        good = next(i for i in range(len(v) - 2, 0, -1) if far(v[i], v[i - 1]) < 0.3 and far(v[i], v[0]) < 0.3 * (len(v) - 1 - i) + 0.05)
        assert len(v) - good < 8
        for i in range(good + 1, len(v) - 1):
            k, a, b = (i - good) / (len(v) - 1 - good), unit(v[good]), unit(v[0])
            b = b if sum(x * y for x, y in zip(a, b)) > 0 else [-x for x in b]
            v[i] = unit([x + (y - x) * k for x, y in zip(a, b)])
    for i in range(1, len(v) - 1):
        if min(far(v[i], v[i - 1]), far(v[i], v[i + 1])) > 0.3 and far(v[i - 1], v[i + 1]) < 0.25:
            v[i] = v[i - 1]
    return v


def strides(y):
    """The frames (fractional) of a loop where the foot is furthest forward, once a stride."""
    n = len(y) - 1
    mean = sum(y[:n]) / n
    w = [v - mean for v in y[:n]]
    # How many strides the loop holds: the strongest whole number of waves in it.
    power = lambda k: math.hypot(sum(v * math.cos(math.tau * k * i / n) for i, v in enumerate(w)),
                                 sum(v * math.sin(math.tau * k * i / n) for i, v in enumerate(w)))
    k = max((k for k in range(1, 20) if 0.3 <= n / 30 / k <= 2.6), key=power)
    a = sum(v * math.cos(math.tau * k * i / n) for i, v in enumerate(w))
    b = sum(v * math.sin(math.tau * k * i / n) for i, v in enumerate(w))
    first = math.atan2(b, a) / math.tau * n / k
    out = []
    for s in range(k):
        mid, reach = first + s * n / k, n / k / 4
        i = max(range(math.ceil(mid - reach), math.floor(mid + reach) + 1), key=lambda i: w[i % n])
        l, c, r = w[(i - 1) % n], w[i % n], w[(i + 1) % n]
        out.append(i + (0.5 * (l - r) / (l - 2 * c + r) if l - 2 * c + r else 0))
    return out


if __name__ == "__main__":
    rdr, gta, out = json.load(open(sys.argv[1])), json.load(open(sys.argv[2])), sys.argv[3]
    dumps = {}
    for f in sys.argv[4:]:
        dumps.update(json.load(open(f)))
    name = {b[1]: b[0] for b in rdr}
    tag = {b[0]: b[1] for b in rdr}
    index = {b[0]: i for i, b in enumerate(gta)}
    clips = []
    for kind, gait, d, speed in STAGES:
        for way, clip in enumerate(("move", "turn_l1", "turn_r1")):
            hit = [c for n, c in dumps.items() if n.split("creatures_mammal@horse@")[-1] == f"{d}/{clip}"]
            assert len(hit) == 1, (d, clip)
            t = {(x[0], x[1]): mended(x[3]) if x[1] == 1 else x[3] for x in hit[0]["tracks"]}
            at, head, secs = t[(0, 5)], [2 * math.atan2(q[2], q[3]) for q in t[(0, 6)]], hit[0]["end"]
            fwd = sum((b[1] - a[1]) * math.cos(h) - (b[0] - a[0]) * math.sin(h) for a, b, h in zip(at, at[1:], head)) / secs
            turn = sum((b - a + math.pi) % math.tau - math.pi for a, b in zip(head, head[1:])) / secs
            clips.append((kind, gait, way, d + "/" + clip, speed or fwd, turn if way else 0.0, t))
    moved = lambda t: {name[b] for b, k in t if k == 1 and b in name and name[b].startswith("SKEL_") and name[b] in index}
    bones = sorted(set.intersection(*(moved(c[-1]) for c in clips)) - {"SKEL_ROOT"}, key=index.get)
    pack = lambda q: struct.pack("<4h", *(round(x * 32767) for x in unit(q)))
    data = b"CGAT" + struct.pack("<HH", len(bones), len(clips)) + b"".join(struct.pack("<I", joaat(b)) for b in bones)
    chain = []
    i = index["SKEL_L_Toe1"]
    while i >= 0:
        chain.append(i)
        i = gta[i][2]
    for kind, gait, way, label, speed, turn, t in clips:
        n = len(t[(0, 0)])
        foot = []
        for f in range(n):
            p = (0, 0, 0)
            for i in chain:
                b = gta[i]
                q = unit(t[(tag[b[0]], 1)][f]) if (tag.get(b[0]), 1) in t else b[4]
                o = t[(0, 0)][f][:3] if b[0] == "SKEL_ROOT" else b[3]
                p = tuple(x + y for x, y in zip(turned(q, p), o))
            foot.append(p[1])
        marks = strides(foot)
        root = t[(0, 0)]
        mean = [sum(r[k] for r in root) / n for k in range(3)]
        gap = max(far(t[(tag[b], 1)][0], t[(tag[b], 1)][-1]) for b in bones)
        jump = max(far(t[(tag[b], 1)][f], t[(tag[b], 1)][f + 1]) for b in bones for f in range(n - 1))
        print(f"{label:34} set {kind} gait {gait} {speed:6.2f} m/s {math.degrees(turn):7.1f} deg/s {n:4} frames {len(marks)} strides of {(n - 1) / 30 / len(marks):.2f} s, {speed * (n - 1) / 30 / len(marks):.2f} m; root {[round(x, 3) for x in mean]}; loop gap {gap:.3f}, step {jump:.2f}")
        data += struct.pack("<ffHHBBBB", speed, turn, n, len(marks), kind, gait, way, 0) + struct.pack(f"<{len(marks)}f", *marks)
        for f in range(n):
            data += struct.pack("<3f", *root[f][:3]) + pack(t[(0, 1)][f]) + b"".join(pack(t[(tag[b], 1)][f]) for b in bones)
    open(out, "wb").write(data)
    print(f"{out}: {len(bones)} bones, {len(clips)} clips, {len(data)} bytes")
    print(" ".join(bones))
