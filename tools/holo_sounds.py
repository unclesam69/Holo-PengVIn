#!/usr/bin/env python3
"""Holo's small sounds (steps, tail, comb, sitting down, eating, drinking) out of the two Spice and Wolf VR games' sound
effects (as exported by AssetRipper), cut and evened out for sounds.rs.

    holo_sounds.py --vr1 ASSETS --vr2 ASSETS --out DIR

ASSETS is each export's ExportedProject/Assets. Either may be left out. Needs numpy and ffmpeg. Writes 48 kHz mono 16-bit files
<class>_<n>.wav; they go into mods/sounds/holo in the mod's data folder. Only the folders of sound effects are read, never those
of voices, and what sounds like a voice all the same is left out. The owner's own files: nothing of them is in here or in git.

Each file: rumble below `low` Hz taken out; begun where the sound itself begins; several strokes in one file taken apart; brought to
the same loudness (the loudest tenth of a second, K-weighted as in ITU-R BS.1770, at LOUD dB); eased in and out.
"""
import argparse, glob, os, subprocess, sys
import numpy as np

RATE = 48000
LOUD = -27.0  # dB
PEAK = 0.8    # what sticks out further is rounded off
STEP, SOFT = "hit", "soft"
SE2, SE1 = "Game/AddressableResources/Sounds/SE/", "Resources/sounds/se/"
# class: how it begins, the rumble's limit (Hz), the longest it may be (s), files of the second game, files of the first
CLASSES = {
    "step_soil": (STEP, 45, 0.45, ["FootStep/Soil/se_foot_soil_0?"], []),
    "step_soil_run": (STEP, 45, 0.45, ["FootStep/Soil/se_foot_soil_run_0?"], []),
    "step_stone": (STEP, 45, 0.45, ["FootStep/Stone/se_foot_stone_0?"], ["footstep/stone/footstepStone?"]),
    "step_stone_run": (STEP, 45, 0.45, [], ["footstep/stone/footstepStoneRun?"]),
    "step_wood": (STEP, 45, 0.45, ["FootStep/Wood/se_foot_wood_0?"], ["footstep/wood/FootStepWood?"]),
    "step_wood_run": (STEP, 45, 0.45, [], ["footstep/wood/FootStepWoodRun?"]),
    "step_bare": (STEP, 45, 0.45, ["FootStep/BareFoot/se_foot_barefoot_0?"], []),
    "tail": (SOFT, 140, 1.2, ["Action/se_action_ho014_ho_tail", "Action/se_action_ho015_tail", "Action/se_action_ho021_tail"],
             ["se_action_ho0*_tail", "se_minigame_ho0*_tail"]),
    "comb": (SOFT, 140, 1.2, [], ["se_action_ho036_foley", "se_minigame_ho006_foley"]),
    "sit": (STEP, 45, 1.2, ["Action/se_action_ho003_sit"], ["se_action_ho012_foley_down", "se_action_ho013_chair"]),
    "eat": (STEP, 80, 0.6, ["Anim/se_anime_005_food", "Anim/se_anime_008_eat"], []),
    "drink": (STEP, 80, 0.6, ["Anim/se_anime_00[234]_cup"], ["se_action_ho033_water"]),
}


def read(path, low):
    cmd = ["ffmpeg", "-v", "error", "-i", path, "-af", f"aresample={RATE},highpass=f={low},highpass=f={low}", "-ac", "1", "-ar", str(RATE), "-f", "f32le", "-"]
    return np.frombuffer(subprocess.run(cmd, check=True, stdout=subprocess.PIPE, stdin=subprocess.DEVNULL).stdout, "<f4").astype(float)


def level(x, ms):
    """How loud it is from moment to moment (RMS over `ms`)."""
    n = max(1, int(RATE * ms / 1000))
    return np.sqrt(np.maximum(np.convolve(x * x, np.ones(n) / n, "same"), 0))


def pieces(x):
    """The strokes in one file, parted where it all but falls silent."""
    e = level(x, 20)
    loud = np.concatenate([[0], (e > 0.12 * e.max()).astype(int), [0]])
    begins, ends = np.flatnonzero(np.diff(loud) == 1), np.flatnonzero(np.diff(loud) == -1)
    runs = []
    for a, b in zip(begins, ends):
        if runs and a - runs[-1][1] < 0.03 * RATE:
            runs[-1][1] = b
        else:
            runs.append([a, b])
    runs = [r for r in runs if r[1] - r[0] > 0.12 * RATE and e[r[0]:r[1]].max() > 0.25 * e.max()]
    # Each keeps its quiet beginning and end, as far as the middle of the gap.
    cuts = [0] + [(a[1] + b[0]) // 2 for a, b in zip(runs, runs[1:])] + [len(x)]
    return [x[a:b] for a, b in zip(cuts, cuts[1:])]


def cut(x, how, longest, step=False):
    """`step`: a foot is down where it is loud, not at the scrape before that."""
    e = level(x, 1.5 if how == STEP else 8)
    share, lead, fade = (0.25, 0.002, 0.0015) if how == STEP else (0.12, 0.0, 0.012)
    share = 0.5 if step else share
    a = max(0, np.argmax(e > share * e.max()) - int(lead * RATE))
    b = min(np.flatnonzero(e > 0.004 * e.max())[-1] + 1, a + int(longest * RATE))
    x = x[a:b].copy()
    n, m = int(fade * RATE), min(int(0.08 * RATE), len(x) // 3)
    x[:n] *= 0.5 - 0.5 * np.cos(np.pi * np.arange(n) / n)
    x[-m:] *= 0.5 + 0.5 * np.cos(np.pi * np.arange(1, m + 1) / m)
    return x


def weighted(x):
    """As loud as the ear takes it: the K curve of BS.1770, whose two filters are given for 48 kHz."""
    n = 2 * len(x) + 4096
    z = np.exp(-2j * np.pi * np.fft.rfftfreq(n))
    shelf = (1.53512485958697 - 2.69169618940638 * z + 1.19839281085285 * z**2) / (1 - 1.69065929318241 * z + 0.73248077421585 * z**2)
    high = (1 - 2 * z + z**2) / (1 - 1.99004745483398 * z + 0.99007225036621 * z**2)
    return np.fft.irfft(np.fft.rfft(x, n) * shelf * high, n)[:len(x) + 2400]


def loudness(x):
    return 20 * np.log10(level(weighted(np.pad(x, 2400)), 100).max() + 1e-12)


def even(x):
    for _ in range(4):
        x = x * 10 ** ((LOUD - loudness(x)) / 20)
        over = np.abs(x) > 0.75 * PEAK
        x = np.where(over, np.sign(x) * PEAK * (0.75 + 0.25 * np.tanh((np.abs(x) / PEAK - 0.75) / 0.25)), x)
    return x


def voice(x):
    """The longest stretch (s) that holds a pitch of 150 to 700 Hz with overtones, gliding at most: a voice's mark. Cloth, fur and
    knocks have none."""
    n, hop, held, best, was = 2048, 480, 0, 0, 0.0
    e = level(x, 20)
    for i in range(0, len(x) - n, hop):
        w = x[i:i + n] * np.hanning(n)
        r = np.fft.irfft(np.abs(np.fft.rfft(w, 2 * n)) ** 2)[:n]
        lag = np.arange(RATE // 700, RATE // 150)
        c = r[lag] / max(r[0], 1e-12) * n / (n - lag)
        f = RATE / lag[c.argmax()]
        steady = c.max() > 0.6 and e[i + n // 2] > 0.1 * e.max()
        held = held + 1 if steady and (held == 0 or abs(f / was - 1) < 0.06) else int(steady)
        was, best = f, max(best, held)
    return best * hop / RATE


def same(a, b, how):
    n = len(a) + len(b)
    c = np.fft.irfft(np.fft.rfft(a, n) * np.conj(np.fft.rfft(b, n)), n)
    return np.abs(c).max() > (0.9 if how == STEP else 0.7) * np.sqrt((a @ a) * (b @ b))


def write(path, x):
    cmd = ["ffmpeg", "-v", "error", "-y", "-f", "f32le", "-ar", str(RATE), "-ac", "1", "-i", "-", "-map_metadata", "-1", "-fflags", "+bitexact", "-c:a", "pcm_s16le", path]
    subprocess.run(cmd, input=x.astype("<f4").tobytes(), check=True)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--vr1")
    p.add_argument("--vr2")
    p.add_argument("--out", required=True)
    a = p.parse_args()
    if not (a.vr1 or a.vr2):
        p.error("--vr1 or --vr2 is needed")
    os.makedirs(a.out, exist_ok=True)
    print("file                   length   hit   loud  peak  ends    from")
    for name, (how, low, longest, second, first) in CLASSES.items():
        # (Two games' steps in turn on one floor would sound like two people: the first game's, where it has any.)
        second = second if not a.vr1 or name not in ("step_stone", "step_wood") else []
        found = [f for root, sub, want in ((a.vr2, SE2, second), (a.vr1, SE1, first)) if root
                 for w in want for f in sorted(glob.glob(os.path.join(glob.escape(os.path.join(root, sub)), w + ".ogg")))]
        # (Only this class's own files of an earlier run: "step_soil_1.wav", not "step_soil_run_1.wav".)
        for old in glob.glob(os.path.join(glob.escape(a.out), name + "_*.wav")):
            if os.path.basename(old)[len(name) + 1:-4].isdigit():
                os.remove(old)
        made = []
        for f in found:
            x = read(f, low)
            for s in pieces(x) if how == SOFT else [x]:
                s = cut(s, how, longest, name.startswith("step"))
                short = os.path.basename(f)
                if how == SOFT and 20 * np.log10(np.abs(s).max()) - loudness(s) > 13:
                    print(f"  left out, something knocks in it: {short}", file=sys.stderr)
                elif (v := voice(s)) > 0.07:
                    print(f"  left out, {v:.2f} s of it hold a pitch like a voice: {short}", file=sys.stderr)
                elif any(same(s, m, how) for m in made):
                    print(f"  left out, there already: {short}", file=sys.stderr)
                else:
                    made.append(s)
                    s = even(s)
                    file = f"{name}_{len(made)}.wav"
                    write(os.path.join(a.out, file), s)
                    e = level(s, 1.5)
                    hit = np.argmax(e > (0.5 if name.startswith("step") else 0.25) * e.max()) / RATE * 1000
                    print(f"{file:21s} {len(s) / RATE:5.2f} s {hit:4.0f} ms {loudness(s):5.1f} {20 * np.log10(np.abs(s).max()):5.1f} {max(abs(s[0]), abs(s[-1])):.5f} {short}")
        if not made:
            print(f"  nothing for {name}", file=sys.stderr)


if __name__ == "__main__":
    main()
