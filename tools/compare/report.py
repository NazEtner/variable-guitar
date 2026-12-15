"""compare.py の解析結果を表にする: python tools/compare/report.py <作業フォルダ>"""
import json
import os
import sys

import numpy as np

STRINGS = [1, 2, 3, 4, 5, 6]
FRETS = range(0, 23)
BANDS = [(80, 160), (160, 320), (320, 640), (640, 1250), (1250, 2500), (2500, 5000), (5000, 10000)]


def load(work):
    real = json.load(open(os.path.join(work, "real.json")))
    syn = json.load(open(os.path.join(work, "synth.json")))
    return real, syn


def series(real, syn):
    """表の行: (名前, (ピックアップ, 弦, フレット) → 解析結果)"""
    return [
        ("録音", lambda p, s, f: real[f"{p}/{s}-{f}"]),
        ("モデル 1.0", lambda p, s, f: syn[f"{p}/v10/{s}-{f}"]),
        ("モデル 0.8", lambda p, s, f: syn[f"{p}/v8/{s}-{f}"]),
        ("モデル 0.5", lambda p, s, f: syn[f"{p}/v5/{s}-{f}"]),
    ]


def med(v, d=1):
    v = [x for x in v if x is not None and np.isfinite(x)]
    return f"{np.median(v):.{d}f}" if v else "—"


def table(title, head, rows):
    print(f"\n### {title}\n")
    print("| | " + " | ".join(map(str, head)) + " |")
    print("|---" * (len(head) + 1) + "|")
    for name, cells in rows:
        print(f"| {name} | " + " | ".join(cells) + " |")


def decays(r):
    """[(周波数, T60, 揺れ)]"""
    return [(v[0], v[1], v[2]) for v in r["decay"].values()]


def spread(r):
    """log10 T60 から、周波数の 2 次式を引いた残りの標準偏差 [%]"""
    d = [(f, t) for f, t, _ in decays(r) if 0 < t < 60]
    if len(d) < 8:
        return None
    x, y = np.log(np.array([a for a, _ in d])), np.log(np.array([b for _, b in d]))
    return float(100 * np.std(y - np.polyval(np.polyfit(x, y, 2), x)) * np.sqrt(len(d) / (len(d) - 3)))


def report(work):
    real, syn = load(work)
    rows = series(real, syn)
    allp = [(p, s, f) for p in ("Bridge", "Neck") for s in STRINGS for f in FRETS]
    sname = [f"{s} 弦" for s in STRINGS]

    # 押さえると弦長が縮んで B は 2^(f/6) 倍になるので、開放弦に直してから全フレットの中央値を取る
    table("非調和性 B ×1e-5（開放弦に直した値、0〜12 フレットの中央値）", sname,
          [(n, [med([g(p, s, f)["B"] * 2 ** (-f / 6) * 1e5 for p in ("Bridge", "Neck") for f in range(13)], 2) for s in STRINGS]) for n, g in rows])
    table("音量の時間変化 [dB]（0.1 s から。0〜12 フレットの中央値、ブリッジ。0.5 / 1 / 2 / 2.8 s）", sname,
          [(n, [" / ".join(med([g("Bridge", s, f)["level"].get(t) for f in range(13)], 0) for t in ("0.5", "1", "2", "2.8")) for s in STRINGS]) for n, g in rows])
    for lo, hi, what in ((0, 0, "開放弦"), (1, 12, "1〜12 フレット"), (13, 22, "13〜22 フレット")):
        table(f"部分音の T60 [s]（帯ごとの中央値、{what}、両ピックアップ）", [f"{a}–{b} Hz" for a, b in BANDS],
              [(n, [med([t for p, s, f in allp if lo <= f <= hi for q, t, _ in decays(g(p, s, f)) if a <= q < b], 2) for a, b in BANDS]) for n, g in rows])
    for s in STRINGS:
        table(f"T60 [s]（{s} 弦、0〜12 フレット）", [f"{a}–{b} Hz" for a, b in BANDS],
              [(n, [med([t for p in ("Bridge", "Neck") for f in range(13) for q, t, _ in decays(g(p, s, f)) if a <= q < b], 2) for a, b in BANDS]) for n, g in rows])
    table("T60 のばらつき [%]（なめらかな曲線からの残り、0〜12 フレットの中央値）", sname,
          [(n, [med([spread(g(p, s, f)) for p in ("Bridge", "Neck") for f in range(13)], 0) for s in STRINGS]) for n, g in rows])
    table("部分音の揺れ [dB]（第 1〜8 部分音の中央値、0〜12 フレット）", sname,
          [(n, [med([v[2] for p in ("Bridge", "Neck") for f in range(13) for k, v in g(p, s, f)["decay"].items() if int(k) <= 8], 2) for s in STRINGS]) for n, g in rows])
    table("ピッチの落ち込み [セント]（基本音、0.03〜0.15 s と 1〜1.5 s の差、0〜12 フレットの中央値）", sname,
          [(n, [med([g(p, s, f).get("glide") for p in ("Bridge", "Neck") for f in range(13)]) for s in STRINGS]) for n, g in rows])
    for p in ("Bridge", "Neck"):
        keys = ["79", "99", "125", "157", "198", "250", "315", "397", "500", "630", "794", "1000", "1260", "1587", "2000", "2520", "3175", "4000", "5040", "6350", "8000"]
        table(f"スペクトルの形 [dB]（部分音 1 本あたり、200〜2000 Hz の合計を 0、全音の中央値、{p}）", keys,
              [(n, [med([g(p, s, f)["bands"].get(k) for s in STRINGS for f in FRETS]) for k in keys]) for n, g in rows])
    table("開放弦と 1〜4 フレットの T60 の比（300〜3000 Hz の中央値どうし）", sname, [
        (n, [f"{np.median([t for p in ('Bridge', 'Neck') for q, t, _ in decays(g(p, s, 0)) if 300 < q < 3000]) / np.median([t for p in ('Bridge', 'Neck') for f in range(1, 5) for q, t, _ in decays(g(p, s, f)) if 300 < q < 3000]):.2f}" for s in STRINGS]) for n, g in rows])
    table("基本音の T60 [s] のフレットごとの値（ネックとブリッジの平均、0〜17 フレット）", list(range(18)),
          [(f"{s} 弦 {n}", [med([g(p, s, f)["decay"].get("1", [None, None])[1] for p in ("Bridge", "Neck")]) for f in range(18)]) for s in STRINGS for n, g in [rows[0], rows[2]]])
    table("アタックの雑音 [dB]（1.5〜10 kHz、部分音の間 / 全体）", sname,
          [(n, [med([g(p, s, f)["attack_noise"] for p in ("Bridge", "Neck") for f in FRETS]) for s in STRINGS]) for n, g in rows])


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    report(sys.argv[1])
