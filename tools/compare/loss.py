"""部分音の減衰率 σ = 6.91 / T60 を、周波数のべきの和に当てはめる: python tools/compare/loss.py <作業フォルダ>

σ = c0 + 空気（physics.rs と同じ式）+ c1 (f / 1 kHz) + c2 (f / 1 kHz)²。係数は 0 以上、絶対値の残差を最小にする。"""
import json
import os
import sys

import numpy as np
from scipy.optimize import minimize

GAUGE = {1: 0.254e-3, 2: 0.330e-3, 3: 0.432e-3, 4: 0.660e-3, 5: 0.914e-3, 6: 1.168e-3}


def air(s, f):
    d = GAUGE[s]
    mu = 7850 * np.pi * d * d / 4 * (0.82 if s > 3 else 1.0)
    return (2 * np.pi * 1.8e-5 + 2 * np.pi * d * np.sqrt(np.pi * 1.8e-5 * 1.2 * f)) / (2 * mu)


def points(res, v, s, frets):
    out = []
    for p in ("Bridge", "Neck"):
        for f in frets:
            for q, t, *_ in res[f"{p}{v}/{s}-{f}"]["decay"].values():
                out.append((q, 6.908 / t))
    return np.array(out).T


def fit(s, f, y):
    k = f / 1000
    g = lambda c: c[0] ** 2 + air(s, f) + c[1] ** 2 * k + c[2] ** 2 * k**2
    cost = lambda c: np.mean(np.abs(np.log(g(c) / y)))
    best = min((minimize(cost, x0, method="Nelder-Mead", options={"maxiter": 4000}) for x0 in ([0.7, 1, 0.1], [0.7, 0.1, 1], [1, 1, 1])), key=lambda r: r.fun)
    return best.x**2, best.fun


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    real = json.load(open(os.path.join(sys.argv[1], "real.json")))
    syn = json.load(open(os.path.join(sys.argv[1], "synth.json")))
    for what, frets in (("開放弦と 1〜12 フレット", range(13)), ("13〜22 フレット", range(13, 23))):
        print(f"\n### 減衰率の当てはめ [1/s]（{what}。一定の分 + 空気 + c1·f + c2·f²、f は kHz）\n\n| 弦 | 録音 一定 | c1 | c2 | 残差 | モデル 一定 | c1 | c2 | 残差 |\n" + "|---" * 9 + "|")
        for s in range(1, 7):
            cells = []
            for res, v in ((real, ""), (syn, "/v8")):
                c, e = fit(s, *points(res, v, s, frets))
                cells += [f"{c[0]:.2f}", f"{c[1]:.2f}", f"{c[2]:.2f}", f"{100 * (np.exp(e) - 1):.0f} %"]
            print(f"| {s} | " + " | ".join(cells) + " |")
