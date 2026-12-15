"""EGFxSet の Clean と Variable Guitar の単音を、同じ指標で測って並べる（docs/DESIGN.md §8.8）。

使い方:
    cargo build --release --example render
    python tools/compare/compare.py <EGFxSet の Clean フォルダ> <作業フォルダ> [名前=値 ...]

`名前=値` は render に渡すパラメータの上書き（直したものを前と比べるとき）。
録音の解析結果は作業フォルダの real.json に残し、2 回目からは使い回す（analyze.py を変えたら消す）。
"""
import json
import os
import subprocess
import sys
from concurrent.futures import ProcessPoolExecutor, ThreadPoolExecutor

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from analyze import OPEN, analyze, read_wav  # noqa: E402

EXE = os.path.join("target", "release", "examples", "render.exe" if os.name == "nt" else "render")
FRETS = range(0, 23)
# ピックアップの切り替え: 録音のフォルダ名と、書き出しのパラメータ
PICKUPS = {"Bridge": ["pickup_mix=0"], "Neck": ["pickup_mix=1"]}
# 書き出しは 16 bit なので、弱い音は持ち上げておく（音量そのものは比べない）
VELS = {"v10": (1.0, 1), "v8": (0.8, 2), "v5": (0.5, 6)}
# 演奏の揺らぎと雑音を切り、DI のまま出す
PLAIN = ["amp=0", "hum=0", "humanize=0", "auto_vibrato=0"]


def job(a):
    key, path, note = a
    x, fs = read_wav(path)
    return key, analyze(x, fs, note)


def measure(jobs):
    with ProcessPoolExecutor() as ex:
        return dict(ex.map(job, jobs, chunksize=4))


def real_path(root, pickup, string, fret):
    return os.path.join(root, pickup, f"{string}-{fret}.wav")


def render(out, string, fret, vel, args):
    cmd = [EXE, out, "note", str(OPEN[string] + fret), str(vel), "5", f"string={string}", *PLAIN, *args]
    subprocess.run(cmd, check=True, stderr=subprocess.DEVNULL)


def main():
    root, work = sys.argv[1:3]
    extra = sys.argv[3:]
    os.makedirs(work, exist_ok=True)
    notes = [(s, f) for s in OPEN for f in FRETS]

    cache = os.path.join(work, "real.json")
    if not os.path.exists(cache):
        jobs = [(f"{p}/{s}-{f}", real_path(root, p, s, f), OPEN[s] + f) for p in PICKUPS for s, f in notes]
        json.dump(measure(jobs), open(cache, "w"))

    jobs = []
    with ThreadPoolExecutor(os.cpu_count()) as ex:
        runs = []
        for p, pargs in PICKUPS.items():
            for v, (vel, gain) in VELS.items():
                for s, f in notes:
                    out = os.path.join(work, f"{p}_{v}_{s}-{f}.wav")
                    runs.append(ex.submit(render, out, s, f, vel, [f"gain={gain}", *pargs, *extra]))
                    jobs.append((f"{p}/{v}/{s}-{f}", out, OPEN[s] + f))
        for r in runs:
            r.result()
    json.dump(measure(jobs), open(os.path.join(work, "synth.json"), "w"))
    from report import report

    report(work)


if __name__ == "__main__":
    main()
