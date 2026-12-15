"""パームミュートを録音（Guitar-TECHS）と比べる（docs/DESIGN.md §7.7）:
    python tools/compare/palm.py <P1_techniques のフォルダ> <作業フォルダ> [名前=値 ...]

録音は 6 → 1 弦の各フレットを約 4 秒おきに 1 音ずつ弾いたもの。モデルは同じ弦・同じフレットを Palm Mute で弾く。
末尾の `名前=値` は render の上書き（既定は palm_mute=0.8）。"""
import os
import subprocess
import sys

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from analyze import OPEN, db, envelope, find_partials, peak_near, read_wav, spectrum  # noqa: E402
from compare import EXE, PLAIN  # noqa: E402

FREQ_BANDS = [60, 200, 400, 800, 1600, 3200, 6400]
TIMES = [(0.0, 0.01), (0.01, 0.03), (0.03, 0.06), (0.06, 0.12), (0.12, 0.25)]
FRETS = range(0, 13)


def split(path):
    """録音を 1 音ずつに切る。{(弦, フレット): 波形}"""
    x, fs = read_wav(path)
    out = {}
    t = 0
    for s in range(6, 0, -1):
        for f in range(23):
            a, b = max(0, int((4.0 * t - 0.4) * fs)), int((4.0 * t + 1.2) * fs)
            seg = x[a:b]
            w = int(0.002 * fs)
            r = np.sqrt(np.convolve(seg**2, np.ones(w) / w, mode="same"))
            i = int(np.argmax(r > 0.1 * r.max()))
            out[s, f] = seg[max(0, i - w) : i + int(0.6 * fs)]
            t += 1
    return out, fs


def measure(x, fs, note):
    """帯と時間ごとの強さ [dB]（最初の 60 ms の全体を 0）、部分音の (次数, 周波数, T60)、T60 のばらつき"""
    n = 1 << 15
    fr = np.fft.rfftfreq(n, 1 / fs)
    power = lambda a, b: np.abs(np.fft.rfft(x[int(a * fs) : int(b * fs)] * np.hanning(int(b * fs) - int(a * fs)), n)) ** 2 / (b - a)
    ref = power(0, 0.06).sum()
    bands = [[10 * np.log10(p[(fr >= lo) & (fr < hi)].sum() / ref + 1e-12) for lo, hi in zip(FREQ_BANDS, FREQ_BANDS[1:])] for p in (power(*t) for t in TIMES)]
    f_nom = 440 * 2 ** ((note - 69) / 12)
    f0, b, _ = find_partials(np.concatenate([x, np.zeros(int(fs))]), fs, f_nom)
    spec, freqs = spectrum(x, fs, 0.0, 0.1, pad=8)
    rows = []
    for k in range(1, 25):
        f = k * f0 * np.sqrt(1 + b * k * k)
        if f > 4000:
            break
        p = peak_near(spec, freqs, f, 0.4 * f0)
        if not p:
            continue
        t, m = envelope(x, fs, p[0], f0)
        y = db(np.abs(m))
        floor = np.median(y[-10:]) + 8
        ok = (t < 0.5) & (y > max(floor, y[0] - 30))
        j = int(np.argmin(ok)) if not ok.all() else len(ok)
        if j >= 4:
            s = np.polyfit(t[:j], y[:j], 1)[0]
            if s < 0:
                rows.append((k, p[0], -60 / s, p[1]))
    late = []
    for k in range(1, 9):
        t, m = envelope(x, fs, k * f0 * np.sqrt(1 + b * k * k), f0)
        late.append(abs(m[int(np.argmin(abs(t - 0.2)))]))
    return np.array(bands), rows, f0 / f_nom, int(np.argmax(late)) + 1


def summarize(name, data):
    print(f"\n### {name}")
    b = np.median([d[0] for d in data], axis=0)
    print("| ms | " + " | ".join(f"{a}–{c}" for a, c in zip(FREQ_BANDS, FREQ_BANDS[1:])) + " |\n" + "|---" * 7 + "|")
    for (a, c), r in zip(TIMES, b):
        print(f"| {a * 1e3:.0f}–{c * 1e3:.0f} | " + " | ".join(f"{v:.0f}" for v in r) + " |")
    pts = np.array([(f, t) for d in data for _, f, t, _ in d[1]])
    print("T60 [s] " + "  ".join(f"{a}–{c}: {np.median(pts[(pts[:, 0] >= a) & (pts[:, 0] < c), 1]):.2f}" for a, c in zip(FREQ_BANDS, FREQ_BANDS[1:]) if ((pts[:, 0] >= a) & (pts[:, 0] < c)).sum() > 4))
    sp = []
    for d in data:
        if len(d[1]) >= 6:
            u, v = np.log([r[1] for r in d[1]]), np.log([r[2] for r in d[1]])
            sp.append(np.std(v - np.polyval(np.polyfit(u, v, 2), u)))
    print(f"T60 のばらつき {100 * np.median(sp):.0f} %   音程のずれ {1200 * np.log2(np.median([d[2] for d in data])):+.0f} セント   200 ms で最大の次数 {[d[3] for d in data]}")


def main():
    root, work = sys.argv[1:3]
    extra = sys.argv[3:]
    os.makedirs(work, exist_ok=True)
    real, fs = split(os.path.join(root, "audio", "directinput", "directinput_PalmMute.wav"))
    for strings in ((6,), (5,), (4,)):
        label = "・".join(map(str, strings)) + " 弦、0〜12 フレット"
        summarize("録音 " + label, [measure(real[s, f], fs, OPEN[s] + f) for s in strings for f in FRETS])
        syn = []
        for s in strings:
            for f in FRETS:
                out = os.path.join(work, f"palm_{s}-{f}.wav")
                subprocess.run([EXE, out, "note", str(OPEN[s] + f), "0.9", "1", f"string={s}", "gain=2", "palm_mute=0.8", *PLAIN, "humanize=1", *extra], check=True, stderr=subprocess.DEVNULL)
                x, fs2 = read_wav(out)
                from analyze import onset

                syn.append(measure(x[onset(x, fs2) :][: int(0.6 * fs2)], fs2, OPEN[s] + f))
        summarize("モデル " + label, syn)


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    main()
