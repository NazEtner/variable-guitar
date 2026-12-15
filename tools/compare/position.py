"""部分音の強さの谷から、弾いた位置とピックアップの位置を推定する: python tools/compare/position.py <作業フォルダ>

log A = log|sin(nπp/l)| + log|sin(nπx/l)| +（周波数の 3 次式）+（音ごとの定数）に、同じ弦の全フレットをまとめて当てはめる
（x は弦ごとに 1 か所、p は音ごと。表示は中央値[四分位]）。
p と x は入れ替えても同じなので、ストラトの寸法（ブリッジ約 4 cm、ネック約 16 cm）に近いほうをピックアップとみなす。"""
import json
import os
import sys

import numpy as np

SCALE = 0.648
GRID = np.arange(0.02, 0.32, 0.002)


def notes(res, prefix, string):
    for f in range(0, 18):
        e = res[f"{prefix}/{string}-{f}"]["early"]
        ns = np.array([int(k) for k in e])
        fr, a = np.array(list(e.values())).T
        yield f, ns, fr, a


def fit(res, prefix, string, x_range):
    """(音ごとの弾いた位置 [m], ピックアップの位置 [m], 残差 [dB])。ピックアップは弦ごとに 1 か所、弾く位置は音ごとに違うとする"""
    rows = list(notes(res, prefix, string))
    idx = np.concatenate([np.full(len(n), i) for i, (_, n, _, _) in enumerate(rows)])
    n = np.concatenate([r[1] for r in rows])
    fr = np.concatenate([r[2] for r in rows])
    a = np.concatenate([r[3] for r in rows])
    length = SCALE * 2 ** (-np.array([r[0] for r in rows])[idx] / 12)
    u = np.log(fr / 1000)
    basis = np.hstack([np.eye(len(rows))[idx], np.stack([u, u**2, u**3], 1)])
    q, _ = np.linalg.qr(basis)
    # 谷の深さは偏波や雑音で埋まるので −20 dB で止める
    comb = np.array([10 * np.log10(np.sin(n * np.pi * p / length) ** 2 + 0.01) for p in GRID])
    best = (np.inf, None, 0)
    for k in np.where((GRID >= x_range[0]) & (GRID <= x_range[1]))[0]:
        # 全部の音で同じ位置とした最良から始めて、音ごとの位置となめらかな曲線を交互に直す
        r0 = a - comb[k] - comb
        r0 = r0 - (r0 @ q) @ q.T
        pick = np.full(len(rows), int(np.argmin(np.mean(r0**2, axis=1))))
        for _ in range(6):
            r = a - comb[k] - comb[pick[idx], np.arange(len(n))]
            smooth = q @ (q.T @ r)
            for i in range(len(rows)):
                m = idx == i
                d = (a - comb[k] - smooth)[m] - comb[:, m]
                d -= d.mean(axis=1, keepdims=True)
                pick[i] = int(np.argmin(np.mean(np.minimum(np.abs(d), 15), axis=1)))
        r = a - comb[k] - comb[pick[idx], np.arange(len(n))]
        e = np.mean(np.minimum(np.abs(r - q @ (q.T @ r)), 15))
        if e < best[0]:
            best = (e, GRID[pick].copy(), GRID[k])
    return best[1], best[2], best[0]


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    work = sys.argv[1]
    real = json.load(open(os.path.join(work, "real.json")))
    syn = json.load(open(os.path.join(work, "synth.json")))
    for name, res, v in (("録音", real, ""), ("モデル 0.8（正解 78 / 39・162 mm）", syn, "/v8")):
        for pu, rng in (("Bridge", (0.02, 0.07)), ("Neck", (0.13, 0.19))):
            out = [fit(res, pu + v, s, rng) for s in range(1, 7)]
            print(f"{name} {pu}: 弾いた位置 / ピックアップ [mm]（残差 dB） " + "  ".join(f"{np.median(p) * 1e3:.0f}[{np.percentile(p, 25) * 1e3:.0f}–{np.percentile(p, 75) * 1e3:.0f}]/{x * 1e3:.0f}({e:.1f})" for p, x, e in out))
