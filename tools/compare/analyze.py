"""ギターの単音 1 つを測る（docs/DESIGN.md §8.8）。録音にも書き出しにも同じ関数を使う。"""
import struct

import numpy as np
from scipy.ndimage import maximum_filter1d, median_filter
from scipy.optimize import least_squares

# 標準チューニングの開放弦（1 弦 = E4 … 6 弦 = E2）
OPEN = {1: 64, 2: 59, 3: 55, 4: 50, 5: 45, 6: 40}
HOP = 0.01  # 包絡の刻み [s]
DUR = 2.95  # 測る長さ [s]。EGFxSet はどの音も 3.0 s から 5 s にかけて編集でフェードアウトしている
RANGE = 55.0  # いちばん強い部分音からこの範囲 [dB] にある部分音だけを使う


def db(v):
    return 20 * np.log10(np.maximum(v, 1e-12))


def read_wav(path):
    """16 / 24 bit の PCM をモノラルで読む。EGFxSet にはデータの長さがサンプルの境目で終わらない
    ファイルがあって scipy では読めないので、チャンクを自分でたどって端数を捨てる"""
    d = open(path, "rb").read()
    if d[:4] != b"RIFF" or d[8:12] != b"WAVE":
        raise ValueError(f"{path}: WAV ではない")
    pos, fmt, data = 12, None, None
    while pos + 8 <= len(d):
        cid, size = d[pos : pos + 4], struct.unpack("<I", d[pos + 4 : pos + 8])[0]
        body = d[pos + 8 : pos + 8 + size]
        if cid == b"fmt ":
            fmt = struct.unpack("<HHIIHH", body[:16])
        elif cid == b"data":
            data = body
        pos += 8 + size + (size & 1)
    _, ch, fs, _, _, bits = fmt
    n = len(data) // (ch * bits // 8) * ch
    if bits == 16:
        x = np.frombuffer(data, "<i2", n) / 32768.0
    elif bits == 24:
        b = np.frombuffer(data, np.uint8, n * 3).reshape(-1, 3).astype(np.int32)
        x = ((b[:, 0] << 8 | b[:, 1] << 16 | b[:, 2] << 24) >> 8) / 8388608.0
    else:
        raise ValueError(f"{path}: {bits} bit は読めない")
    return x.reshape(-1, ch).mean(axis=1), float(fs)


def onset(x, fs):
    """弾いた瞬間: 2 ms の RMS が最大の 1/10 を初めて超えるところ"""
    w = int(0.002 * fs)
    r = np.sqrt(np.convolve(x**2, np.ones(w) / w, mode="same"))
    return max(0, int(np.argmax(r > 0.1 * r.max())) - w)


def spectrum(x, fs, t0, dur, pad=4):
    seg = x[int(t0 * fs) : int((t0 + dur) * fs)]
    w = np.hanning(len(seg))
    n = len(seg) * pad
    return np.abs(np.fft.rfft(seg * w, n)) / (w.sum() / 2), np.fft.rfftfreq(n, 1 / fs)


def peak_near(spec, freqs, f, tol):
    df = freqs[1]
    a, b = max(1, int((f - tol) / df)), min(len(spec) - 2, int((f + tol) / df) + 1)
    if b <= a:
        return None
    k = a + int(np.argmax(spec[a : b + 1]))
    if k == a or k == b:  # 窓の端は山ではない
        return None
    y0, y1, y2 = np.log(spec[k - 1 : k + 2] + 1e-30)
    d = y0 - 2 * y1 + y2
    p = 0.5 * (y0 - y2) / d if d != 0 else 0.0
    return freqs[k] + p * df, float(np.exp(y1 - 0.25 * (y0 - y2) * p))


def find_partials(x, fs, f_nom, fmax=10000.0):
    """f_n = n f0 √(1 + B n²) に合う f0 と B を格子で探し、そこから部分音を拾う。{n: (周波数, 振幅)}

    低い次数から順に当てはめを伸ばすと、弱い部分音を 1 つ取り違えただけで系列ごと外れるので、まとめて探す"""
    spec, freqs = spectrum(x, fs, 0.05, min(1.0, len(x) / fs - 0.1))
    df = freqs[1]
    # 山の高さを、まわり（f0 の幅）の中央値からの dB で表す。1 本の強い部分音に引かれないよう 40 dB で頭打ち
    floor = median_filter(spec[:: max(1, int(f_nom / df / 40))], 41)
    floor = np.interp(np.arange(len(spec)), np.arange(len(floor)) * max(1, int(f_nom / df / 40)), floor)
    # 弱すぎる山は使わない（磁気の歪みが作るちょうど整数倍の成分や、16 bit の丸めが混じる）
    floor = np.maximum(floor, spec[(freqs > 50)].max() * 10 ** (-RANGE / 20) / 5)
    score = np.clip(db(maximum_filter1d(spec, 3)) - db(floor), 0, 40)
    ns = np.arange(1, min(40, int(fmax / f_nom)) + 1, dtype=float)
    f0s = np.arange(f_nom * 0.975, f_nom * 1.025, 0.7 / ns[-1])
    best = (-1.0, f_nom, 0.0)
    for b in np.concatenate([[0.0], np.geomspace(1e-6, 3e-3, 100)]):
        f = f0s[:, None] * ns * np.sqrt(1 + b * ns**2)
        v = np.where(f < fmax, score[np.minimum((f / df + 0.5).astype(int), len(spec) - 1)], 0).sum(axis=1)
        k = int(np.argmax(v))
        if v[k] > best[0]:
            best = (float(v[k]), float(f0s[k]), float(b))
    _, f0, b = best
    for _ in range(3):
        parts = {}
        for n in range(1, 81):
            pred = n * f0 * np.sqrt(1 + b * n * n)
            if pred > fmax:
                break
            p = peak_near(spec, freqs, pred, max(f0 * 0.04, 2.5))
            if p and p[1] > 5 * floor[int(pred / df)]:
                parts[n] = p
        if len(parts) < 5:
            break
        k = np.array(sorted(parts), dtype=float)
        fn = np.array([parts[int(i)][0] for i in k])
        fit = least_squares(lambda q: fn - k * q[0] * np.sqrt(1 + np.abs(q[1]) * 1e-5 * k**2), [f0, b * 1e5], loss="soft_l1", f_scale=0.3)
        f0, b = float(fit.x[0]), float(abs(fit.x[1]) * 1e-5)
    return f0, b, parts


def envelope(x, fs, f, f1):
    """部分音の包絡（複素復調 + Hann 窓）。窓は隣の部分音が落ちる長さにする"""
    n = int(max(0.03, 4.0 / f1) * fs)
    w = np.hanning(n)
    w /= w.sum()
    hop = int(HOP * fs)
    t = np.arange(len(x)) / fs
    z = x * np.exp(-2j * np.pi * f * t)
    starts = np.arange(0, len(x) - n, hop)
    m = np.array([np.dot(z[s : s + n], w) for s in starts]) * 2
    return (starts + n / 2) / fs, m


def decay(t, m, noise):
    """包絡の傾きから T60。雑音の床 + 10 dB に届くまでの 0.1 s 以降を使う。(T60, 揺れ [dB], 使った長さ)"""
    y = db(np.abs(m))
    ok = t >= 0.1
    low = np.where(ok & (y < noise + 10))[0]
    if len(low):
        ok &= t < t[low[0]]
    if ok.sum() < 20:
        return None
    tt, yy = t[ok], y[ok]
    s, c = np.polyfit(tt, yy, 1)
    used = tt[-1] - tt[0]
    if s >= 0 or (used < 0.5 and -s * used < 10):
        return None
    return float(-60 / s), float(np.std(yy - s * tt - c)), float(used)


def band_levels(parts):
    """部分音の強さを 1/3 オクターブごとにまとめる [dB]（基準は 200〜2000 Hz の合計）"""
    f = np.array([v[0] for v in parts.values()])
    a = np.array([v[1] for v in parts.values()])
    ref = np.sum(a[(f > 200) & (f < 2000)] ** 2) + 1e-20
    out = {}
    for k in range(-10, 11):
        c = 1000 * 2 ** (k / 3)
        s = (f >= c * 2 ** (-1 / 6)) & (f < c * 2 ** (1 / 6))
        if s.any():
            # 帯に入る部分音の数で変わらないよう、1 本あたりにする
            out[round(c)] = float(10 * np.log10(np.mean(a[s] ** 2) / ref + 1e-12))
    return out


def analyze(x, fs, note):
    pre = x[: onset(x, fs)]
    x = x[onset(x, fs) :][: int(DUR * fs)]
    f_nom = 440 * 2 ** ((note - 69) / 12)
    f0, b, parts = find_partials(x, fs, f_nom)
    r = {"note": note, "f0": f0, "B": b, "dur": len(x) / fs, "peak_db": float(db(np.abs(x).max()))}
    r["rms_db"] = float(db(np.sqrt(np.mean(x[: int(0.5 * fs)] ** 2))))
    r["pre_db"] = float(db(np.sqrt(np.mean(pre**2)))) if len(pre) > 0.02 * fs else None

    # 音量の時間変化
    w = int(0.05 * fs)
    c = np.concatenate([[0], np.cumsum(x**2)])
    level = lambda t: float(10 * np.log10((c[int(t * fs) + w] - c[int(t * fs)]) / w + 1e-14))
    r["level"] = {str(t): level(t) - level(0.1) for t in (0.5, 1, 2, 2.8) if int(t * fs) + w < len(x)}

    # 部分音の強さ（弾いた直後）とスペクトルの形
    r["partials"] = {str(n): [float(f), float(db(a))] for n, (f, a) in parts.items()}
    spec, freqs = spectrum(x, fs, 0.02, max(0.15, 6 / f0))
    early = {}
    for n, (f, _) in parts.items():
        p = peak_near(spec, freqs, f, f0 * 0.2)
        if p:
            early[n] = p
    r["early"] = {str(n): [float(f), float(db(a))] for n, (f, a) in early.items()}
    r["bands"] = band_levels(early) if early else {}

    # 部分音ごとの減衰
    r["decay"] = {}
    for n, (f, _) in parts.items():
        if n > 40:
            break
        t, m = envelope(x, fs, f, f0)
        _, q = envelope(x, fs, f + 0.5 * f0, f0)  # 部分音のあいだの大きさを雑音の床とみなす
        noise = float(db(np.median(np.abs(q[len(q) * 3 // 4 :]))))
        d = decay(t, m, noise)
        if d:
            r["decay"][str(n)] = [float(f), *d]
        if n == 1 and len(t) > 150:
            # 瞬時周波数: 0.05〜0.15 s と 1〜1.5 s の差 [セント]
            ph = np.unwrap(np.angle(m))
            fi = lambda a, b: np.polyfit(t[(t >= a) & (t < b)], ph[(t >= a) & (t < b)], 1)[0] / (2 * np.pi)
            if np.abs(m[(t > 1) & (t < 1.5)]).min() > 10 ** ((noise + 20) / 20):
                r["glide"] = float(1200 * np.log2((f + fi(0.03, 0.15)) / (f + fi(1.0, 1.5))))

    # 最初の 40 ms の、部分音以外のエネルギー（80 Hz〜10 kHz）
    n = int(0.04 * fs)
    s = np.abs(np.fft.rfft(x[:n] * np.hanning(n), 8 * n)) ** 2
    fr = np.fft.rfftfreq(8 * n, 1 / fs)
    band = (fr > 1500) & (fr < 10000)
    near = np.zeros(len(fr), bool)
    for k in range(1, 200):
        fk = k * f0 * np.sqrt(1 + b * k * k)
        if fk > 10100:
            break
        near |= np.abs(fr - fk) < 50  # Hann 窓の主極の幅
    # 部分音の間隔が狭い低い音では測れない
    r["attack_noise"] = float(10 * np.log10(s[band & ~near].mean() / s[band].mean())) if f0 > 150 else None
    return r
