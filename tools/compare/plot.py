"""比較の図を描く: python tools/compare/plot.py <作業フォルダ> docs/comparison [修正前の作業フォルダ]"""
import json
import os
import sys

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np

INK, INK2, GRID_C = "#191919", "#666666", "#e6e6e6"
SERIES = [("録音", "", "#257de0"), ("モデル（ベロシティ 0.8）", "/v8", "#f47230")]
BEFORE = ("モデル（修正前）", "/v8", "#a3a3a3")
plt.rcParams.update({
    "font.family": ["Yu Gothic", "Meiryo", "sans-serif"], "font.size": 10, "text.color": INK, "axes.labelcolor": INK2,
    "xtick.color": INK2, "ytick.color": INK2, "axes.edgecolor": GRID_C, "axes.spines.top": False, "axes.spines.right": False,
    "axes.grid": True, "grid.color": GRID_C, "grid.linewidth": 0.8, "axes.axisbelow": True, "figure.facecolor": "white",
})


def freq_axis(ax, ticks):
    ax.set_xscale("log")
    ax.set_xticks(ticks, [f"{t / 1000:g}k" if t >= 1000 else str(t) for t in ticks])
    ax.minorticks_off()


def legend(fig):
    h = [plt.Line2D([], [], color=c, lw=2, marker="o", ms=5) for _, _, c in SERIES]
    fig.legend(h, [n for n, _, _ in SERIES], loc="upper right", ncol=3, frameon=False)


def t60(res, out):
    edges = 80 * 2 ** np.arange(0, 7.1, 0.5)
    fig, axs = plt.subplots(2, 3, figsize=(11, 6.6), sharex=True, sharey=True)
    for s, ax in zip(range(1, 7), axs.flat):
        for (name, v, c), r in zip(SERIES, res):
            p = np.array([(d[0], d[1]) for pu in ("Bridge", "Neck") for f in range(13) for d in r[f"{pu}{v}/{s}-{f}"]["decay"].values()])
            if name != BEFORE[0]:
                ax.plot(p[:, 0], p[:, 1], "o", ms=2.5, mew=0, color=c, alpha=0.18)
            m = [(np.sqrt(a * b), np.median(q)) for a, b in zip(edges, edges[1:]) if len(q := p[(p[:, 0] >= a) & (p[:, 0] < b), 1]) >= 5]
            ax.plot(*zip(*m), "-o", color=c, lw=2, ms=5, mec="white", mew=0.8)
        ax.set_title(f"{s} 弦", loc="left", color=INK, fontsize=10)
        ax.set_yscale("log")
        ax.set_ylim(0.3, 40)
        ax.set_yticks([0.5, 1, 2, 5, 10, 20], ["0.5", "1", "2", "5", "10", "20"])
        freq_axis(ax, [100, 300, 1000, 3000, 8000])
    fig.supxlabel("部分音の周波数 [Hz]", color=INK2, fontsize=10)
    fig.supylabel("T60 [s]", color=INK2, fontsize=10)
    fig.suptitle("部分音ごとの T60（0〜12 フレット、線は半オクターブごとの中央値）", x=0.01, ha="left", fontsize=12)
    legend(fig)
    fig.tight_layout(rect=(0, 0, 1, 0.97))
    fig.savefig(os.path.join(out, "t60.png"), dpi=110)


def spectrum(res, out):
    fig, axs = plt.subplots(1, 2, figsize=(11, 4.2), sharey=True)
    for pu, title, ax in zip(("Bridge", "Neck"), ("ブリッジ", "ネック"), axs):
        for (name, v, c), r in zip(SERIES, res):
            b = {}
            for s in range(1, 7):
                for f in range(23):
                    for k, x in r[f"{pu}{v}/{s}-{f}"]["bands"].items():
                        b.setdefault(int(k), []).append(x)
            k = sorted(k for k in b if len(b[k]) >= 10)
            ax.plot(k, [np.median(b[i]) for i in k], "-o", color=c, lw=2, ms=5, mec="white", mew=0.8)
        ax.set_title(title, loc="left", color=INK, fontsize=10)
        freq_axis(ax, [100, 300, 1000, 3000, 8000])
        ax.set_xlabel("周波数 [Hz]")
    axs[0].set_ylabel("部分音 1 本の強さ [dB]")
    fig.suptitle("弾いた直後のスペクトルの形（200〜2000 Hz の合計を 0 dB、全音の中央値）", x=0.01, ha="left", fontsize=12)
    legend(fig)
    fig.tight_layout(rect=(0, 0, 1, 0.97))
    fig.savefig(os.path.join(out, "spectrum.png"), dpi=110)


if __name__ == "__main__":
    work, out = sys.argv[1:3]
    before = sys.argv[3:4]
    os.makedirs(out, exist_ok=True)
    res = [json.load(open(os.path.join(work, f))) for f in ("real.json", "synth.json")]
    if before:  # いちばん下に描く
        SERIES.insert(0, BEFORE)
        res.insert(0, json.load(open(os.path.join(before[0], "synth.json"))))
    t60(res, out)
    spectrum(res, out)
