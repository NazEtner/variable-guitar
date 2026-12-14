//! DAW なしで WAV に書き出す（耳での確認と、実録音との比較用）。
//!
//! ```text
//! cargo run --release --example render -- <出力.wav> demo [名前=値 ...]
//! cargo run --release --example render -- <出力.wav> rock [名前=値 ...]   （パワーコードとミュートのリフ、132 BPM）
//! cargo run --release --example render -- <出力.wav> chug [名前=値 ...]   （CC なしの低音の刻み。Auto Palm Mute が乗る / 離れる）
//! cargo run --release --example render -- <出力.wav> repeat [名前=値 ...]   （同じ音の連打）
//! cargo run --release --example render -- <出力.wav> legato [名前=値 ...]   （ハンマリング・プリング・スライド。重ねないで弾いた同じフレーズと交互）
//! cargo run --release --example render -- <出力.wav> strum [名前=値 ...]   （8 分のストロークのパターン。前半は短く切り、後半は伸ばす）
//! cargo run --release --example render -- <出力.wav> vibrato [名前=値 ...]   （長い音の Auto Vibrato と、Mod Wheel でかける和音のビブラート）
//! cargo run --release --example render -- <出力.wav> note <MIDI ノート> <ベロシティ 0…1> [秒数] [名前=値 ...]
//! ```
//! `string=3` で弾く弦を指定できる（1 = 1 弦。省くと運指で決める）。
//! `lookahead=0.01` で先読み（§7.6）を入れると、DAW の遅延補償と同じく先読みの分の頭を切って書き出す。
//! ```text
//! ```
//! 48 kHz・16 bit・ステレオ。パラメータは既定値（Patch::default）で、
//! `pickup_mix=1` や `amp=0`（DI のまま）、`od=1 reverb=1`（エフェクトを入れる。reverb は 1 = Spring … 6 = Church）のように末尾で上書きできる（名前は Patch のフィールド名、単位も Patch と同じ SI）。

use std::io::Write;

use variable_guitar::engine::Engine;
use variable_guitar::patch::Patch;

const FS: f32 = 48_000.0;

/// (開始 [拍], 長さ [拍], ノート, ベロシティ)。ノートが `PALM` / `WHEEL` なら、ベロシティの値を Palm Mute / Mod Wheel の CC として送る
type Ev = (f32, f32, u8, f32);
const PALM: u8 = u8::MAX;
const WHEEL: u8 = u8::MAX - 1;

const BPM: f32 = 100.0;

fn demo() -> (Vec<Ev>, f32) {
    let bpm = BPM;
    let mut ev: Vec<Ev> = vec![];
    // 単音のリフ（E マイナー・ペンタトニック）
    let riff = [(40, 1.0), (43, 0.5), (45, 0.5), (47, 1.0), (50, 0.5), (52, 0.5), (55, 0.5), (57, 0.5), (59, 2.0)];
    let mut t = 0.0;
    for (n, len) in riff {
        ev.push((t, len * 0.95, n, 0.75));
        t += len;
    }
    t += 1.0;
    // オープンコード: E, A, D, G を 2 拍ずつ、最後の G は伸ばす
    let chords: [&[u8]; 4] = [
        &[40, 47, 52, 56, 59, 64],
        &[45, 52, 57, 61, 64],
        &[50, 57, 62, 66],
        &[43, 47, 50, 55, 59, 67],
    ];
    for (i, c) in chords.iter().enumerate() {
        let len = if i == 3 { 6.0 } else { 2.0 };
        for &n in *c {
            ev.push((t, len * 0.97, n, 0.8));
        }
        t += len;
    }
    t += 0.5;
    // パワーコードの刻み（短く、強弱をつける）
    for i in 0..8 {
        let v = if i % 2 == 0 { 0.9 } else { 0.55 };
        for n in [40, 47, 52] {
            ev.push((t, 0.3, n, v));
        }
        t += 0.5;
    }
    for n in [40, 47, 52] {
        ev.push((t, 4.0, n, 1.0));
    }
    t += 5.0;
    // 8 分のストローク（ダウン・ダウンアップ・アップダウンアップ）。向きは拍の位置から決まる。
    // G・C・D・G を送るが、音の並びはオープンコードどおりでなくてよい（辞書が近いフォームを選ぶ）
    let strum: [&[u8]; 4] = [
        &[43, 47, 50, 55, 59, 67],
        &[48, 52, 55, 60, 64],
        &[50, 57, 62, 66],
        &[43, 47, 50, 55, 59, 67],
    ];
    let pattern = [0.0, 1.0, 1.5, 2.5, 3.0, 3.5];
    for c in strum {
        for &b in &pattern {
            let v = if b % 1.0 == 0.0 { 0.75 } else { 0.55 };
            for &n in c {
                ev.push((t + b, 0.45, n, v));
            }
        }
        t += 4.0;
    }
    t += 0.5;
    // バレーコード（F → B♭ → C → F）。3 音だけ送り、Shape Fidelity で足される弦が変わる
    let barre: [&[u8]; 4] = [&[41, 48, 57], &[46, 53, 62], &[48, 55, 64], &[41, 48, 53, 57, 60, 65]];
    for (i, c) in barre.iter().enumerate() {
        let len = if i == 3 { 4.0 } else { 2.0 };
        for &n in *c {
            ev.push((t, len * 0.97, n, 0.8));
        }
        t += len;
    }
    t += 2.0;
    // パームミュートの刻み（CC 20）: 8 分で 6 つ刻み、7・8 つ目は手のひらを離してアクセント
    for bar in 0..2 {
        for i in 0..8 {
            let open = i >= 6;
            ev.push((t, 0.0, PALM, if open { 0.0 } else { 1.0 }));
            let v = if i % 2 == 0 { 0.85 } else { 0.7 };
            let len = if open && bar == 1 && i == 7 { 3.0 } else { 0.45 };
            for n in [40, 47, 52] {
                ev.push((t, len, n, v));
            }
            t += 0.5;
        }
    }
    t += 3.0;
    ev.push((t, 0.0, PALM, 0.0));
    // 16 分のカッティング: 2・4 拍目の頭だけ普通に弾き、ほかは弱い（デッドノートになる）ストローク
    let e9: &[u8] = &[52, 56, 62, 66, 71];
    for _ in 0..2 {
        for i in 0..16 {
            let b = i as f32 * 0.25;
            let accent = i == 4 || i == 12;
            let v = if accent { 0.8 } else { 0.05 };
            let len = if accent { 0.4 } else { 0.15 };
            for &n in e9 {
                ev.push((t + b, len, n, v));
            }
        }
        t += 4.0;
    }
    t += 2.0;
    let spb = 60.0 / bpm;
    let ev = ev.into_iter().map(|(s, l, n, v)| (s * spb, l * spb, n, v)).collect();
    (ev, t * spb)
}

/// パワーコードとミュートのリフ（パームミュートの刻み、デッドノート、ミュート弦、開放のパワーコード）
fn rock() -> (Vec<Ev>, f32, f32) {
    let bpm = ROCK_BPM;
    let mut ev: Vec<Ev> = vec![];
    let e5: &[u8] = &[40, 47, 52];
    let g5: &[u8] = &[43, 50, 55];
    let a5: &[u8] = &[45, 52, 57];
    let c5: &[u8] = &[48, 55, 60];
    let d5: &[u8] = &[50, 57, 62];
    let b5: &[u8] = &[47, 54, 59];
    let chord = |ev: &mut Vec<Ev>, t: f32, len: f32, c: &[u8], v: f32| {
        for &n in c {
            ev.push((t, len, n, v));
        }
    };
    let mut t = 0.0;

    // 1. 6 弦開放のパームミュートの刻み（8 分）。各小節の最後でパワーコードを開放で鳴らす
    for bar in 0..4 {
        for i in 0..6 {
            ev.push((t, 0.0, PALM, 0.8));
            ev.push((t, 0.4, 40, if i % 2 == 0 { 0.9 } else { 0.7 }));
            t += 0.5;
        }
        ev.push((t, 0.0, PALM, 0.0));
        let c = if bar % 2 == 0 { g5 } else { a5 };
        chord(&mut ev, t, 0.95, c, 0.95);
        t += 1.0;
    }

    // 2. ギャロップ（8 分 + 16 分 ×2）をパームミュートで、E5 → G5 → A5 → E5
    ev.push((t, 0.0, PALM, 0.6));
    for c in [e5, e5, g5, a5] {
        for _ in 0..4 {
            chord(&mut ev, t, 0.45, c, 0.9);
            chord(&mut ev, t + 0.5, 0.2, c, 0.65);
            chord(&mut ev, t + 0.75, 0.2, c, 0.7);
            t += 1.0;
        }
    }
    ev.push((t, 0.0, PALM, 0.0));

    // 3. 開放のパワーコードを伸ばす: E5 → C5 → D5 → B5
    for c in [e5, c5, d5, b5] {
        chord(&mut ev, t, 1.9, c, 0.9);
        t += 2.0;
    }

    // 4. 16 分のカッティング: アクセントだけ鳴らし、ほかはデッドノート（弱いベロシティ）でチャカチャカ
    let acc = [0, 3, 6, 10, 12];
    for c in [a5, g5, a5, e5] {
        for i in 0..16 {
            let b = i as f32 * 0.25;
            let a = acc.contains(&i);
            chord(&mut ev, t + b, if a { 0.22 } else { 0.12 }, c, if a { 0.85 } else { 0.05 });
        }
        t += 4.0;
    }

    // 5. 8 分のパンクの刻み: 前半はパームミュート、後半は開放
    for (k, c) in [e5, e5, c5, d5].iter().enumerate() {
        ev.push((t, 0.0, PALM, if k < 2 { 0.7 } else { 0.0 }));
        for i in 0..8 {
            chord(&mut ev, t + i as f32 * 0.5, 0.42, c, if i % 2 == 0 { 0.9 } else { 0.75 });
        }
        t += 4.0;
    }
    ev.push((t, 0.0, PALM, 0.0));

    // 6. パームミュートの単音リフ → 締めの E5 を伸ばす
    let riff = [40, 40, 43, 40, 45, 40, 46, 45];
    for _ in 0..2 {
        for (i, &n) in riff.iter().enumerate() {
            ev.push((t, 0.0, PALM, if i % 2 == 0 { 0.8 } else { 0.0 }));
            ev.push((t, 0.4, n, 0.85));
            t += 0.5;
        }
    }
    ev.push((t, 0.0, PALM, 0.0));
    chord(&mut ev, t, 6.0, &[40, 47, 52, 55, 59, 64], 1.0);
    t += 7.0;

    let spb = 60.0 / bpm;
    let ev = ev.into_iter().map(|(s, l, n, v)| (s * spb, l * spb, n, v)).collect();
    (ev, t * spb, bpm)
}

const ROCK_BPM: f32 = 132.0;

/// 同じ音の連打（ピックが鳴っている弦を弾き直す）: A2 を 8 分で 8 回、16 分で 16 回、最後を伸ばす
fn repeat() -> (Vec<Ev>, f32) {
    let mut ev: Vec<Ev> = vec![];
    let mut t = 0.0;
    for _ in 0..8 {
        ev.push((t, 0.48, 45, 0.8));
        t += 0.5;
    }
    for _ in 0..16 {
        ev.push((t, 0.24, 45, 0.8));
        t += 0.25;
    }
    ev.push((t, 3.0, 45, 0.8));
    t += 4.0;
    let spb = 60.0 / BPM;
    let ev = ev.into_iter().map(|(s, l, n, v)| (s * spb, l * spb, n, v)).collect();
    (ev, t * spb)
}

/// 単音のフレーズ: `notes` を `step` 拍ずつ。`legato` なら次の音に少し重ねる（ハンマリング / プリング / スライドになる）。
/// 最後の音は `last` 拍伸ばす。返り値は次の開始位置
fn line(ev: &mut Vec<Ev>, t: f32, notes: &[u8], step: f32, legato: bool, last: f32) -> f32 {
    let mut t = t;
    for (i, &n) in notes.iter().enumerate() {
        let len = if i + 1 == notes.len() {
            last
        } else if legato {
            step + 0.1
        } else {
            step * 0.9
        };
        ev.push((t, len, n, 0.75));
        t += step;
    }
    t + last - step
}

/// レガート（§7.4）: 同じフレーズを、重ねて（レガート）→ 重ねずに（ピッキング）の順で鳴らす
fn legato() -> (Vec<Ev>, f32) {
    let phrases: [(&[u8], f32, f32); 4] = [
        // A3 と C4 のトリル（ハンマリングとプリング）
        (&[57, 60, 57, 60, 57, 60, 57], 0.25, 2.0),
        // E マイナー・ペンタトニックの下降（プリング、弦をまたぐところはピッキング）
        (&[67, 64, 62, 64, 62, 59, 57, 55, 52], 0.25, 2.0),
        // スライド: E3 → A3 → E3、A3 → E4（7 半音）
        (&[52, 57, 52], 1.0, 1.0),
        (&[57, 64], 1.0, 2.0),
    ];
    let mut ev: Vec<Ev> = vec![];
    let mut t = 0.0;
    for (notes, step, last) in phrases {
        for legato in [true, false] {
            t = line(&mut ev, t, notes, step, legato, last) + 1.0;
        }
    }
    let spb = 60.0 / BPM;
    let ev = ev.into_iter().map(|(s, l, n, v)| (s * spb, l * spb, n, v)).collect();
    (ev, t * spb)
}

/// ゴーストストローク（§7.7 の 2）: 8 分の定番のパターン（ダウン・空き・ダウン・アップ・空き・アップ・ダウン・アップ）。
/// 前半 4 小節は和音を短く切るので、空いた 8 分にゴーストストロークが入る（`ghost_strokes=1` で毎回）。
/// 後半 4 小節は次の和音まで伸ばすので、腕は空振りして何も鳴らない
fn strum() -> (Vec<Ev>, f32) {
    let chords: [&[u8]; 4] = [
        &[43, 47, 50, 55, 59, 67],
        &[50, 57, 62, 66],
        &[40, 47, 52, 55, 59, 64],
        &[48, 52, 55, 60, 64],
    ];
    let pattern = [true, false, true, true, false, true, true, true];
    let mut ev: Vec<Ev> = vec![];
    let mut t = 0.0;
    for staccato in [true, false] {
        for c in chords {
            let hits: Vec<f32> = (0..8).filter(|&i| pattern[i]).map(|i| i as f32 * 0.5).collect();
            for (k, &h) in hits.iter().enumerate() {
                let next = hits.get(k + 1).copied().unwrap_or(4.0);
                let len = if staccato { 0.3 } else { next - h - 0.02 };
                let v = if h.fract() == 0.0 { 0.8 } else { 0.65 };
                for &n in c {
                    ev.push((t + h, len, n, v));
                }
            }
            t += 4.0;
        }
    }
    let spb = 60.0 / BPM;
    let ev = ev.into_iter().map(|(s, l, n, v)| (s * spb, l * spb, n, v)).collect();
    (ev, (t + 1.0) * spb)
}

/// ビブラート（§7.5）: 長い単音には Auto Vibrato が遅れてかかる。開放弦の長い音は揺れない。
/// 和音は Auto ではかからないので、Mod Wheel を上げてかける。最後は Mod Wheel いっぱいの単音
fn vibrato() -> (Vec<Ev>, f32) {
    let mut ev: Vec<Ev> = vec![];
    // 短い音から長い音へ（B4 と E4 を 4 拍伸ばす）
    let phrase = [(64, 0.5), (67, 0.5), (69, 1.0), (71, 4.0), (69, 0.5), (67, 0.5), (64, 4.0)];
    let mut t = 0.0;
    for (n, len) in phrase {
        ev.push((t, len * 0.95, n, 0.75));
        t += len;
    }
    t += 0.5;
    // 開放弦の E2（揺れない）
    ev.push((t, 3.0, 40, 0.75));
    t += 3.5;
    // G のバレー（3 フレット）を伸ばし、途中から Mod Wheel を上げていく
    for n in [43, 50, 55, 59, 62, 67] {
        ev.push((t, 6.0, n, 0.8));
    }
    for k in 0..=16 {
        ev.push((t + 2.0 + k as f32 * 0.125, 0.0, WHEEL, k as f32 / 16.0));
    }
    ev.push((t + 6.0, 0.0, WHEEL, 0.0));
    t += 6.5;
    // Mod Wheel いっぱいの単音（弾いた直後から揺れる）
    ev.push((t - 0.01, 0.0, WHEEL, 1.0));
    ev.push((t, 4.0, 74, 0.8));
    ev.push((t + 4.0, 0.0, WHEEL, 0.0));
    t += 5.0;
    let spb = 60.0 / BPM;
    let ev = ev.into_iter().map(|(s, l, n, v)| (s * spb, l * spb, n, v)).collect();
    (ev, t * spb)
}

/// Auto Palm Mute（§7.4）: CC を送らずに低音を刻む。短く切れば手のひらが少しずつ乗り、
/// アクセントや伸ばした音では離れる。同じ刻みを長めに（重ねずに伸ばして）弾くと乗らない
fn chug() -> (Vec<Ev>, f32, f32) {
    let mut ev: Vec<Ev> = vec![];
    let e5: &[u8] = &[40, 47, 52];
    let g5: &[u8] = &[43, 50, 55];
    let chord = |ev: &mut Vec<Ev>, t: f32, len: f32, c: &[u8], v: f32| {
        for &n in c {
            ev.push((t, len, n, v));
        }
    };
    let mut t = 0.0;
    // 1. E5 を 8 分で短く刻み（強弱を交互）、最後は強く弾いて伸ばす（アクセントで離れる）
    for _ in 0..2 {
        for i in 0..7 {
            chord(&mut ev, t, 0.25, e5, if i % 2 == 0 { 0.85 } else { 0.6 });
            t += 0.5;
        }
        chord(&mut ev, t, 3.0, g5, 1.0);
        t += 4.5;
    }
    // 2. ギャロップを短く刻み、同じ強さの E5 を伸ばす（次の拍を過ぎると手のひらが離れる）
    for _ in 0..4 {
        chord(&mut ev, t, 0.3, e5, 0.85);
        chord(&mut ev, t + 0.5, 0.15, e5, 0.65);
        chord(&mut ev, t + 0.75, 0.15, e5, 0.7);
        t += 1.0;
    }
    chord(&mut ev, t, 3.0, e5, 0.85);
    t += 4.0;
    // 3. 6 弦開放の 16 分: 短く切る → 長めに弾く（乗らない）
    for len in [0.12, 0.245] {
        for i in 0..16 {
            ev.push((t, len, 40, if i % 4 == 0 { 0.85 } else { 0.7 }));
            t += 0.25;
        }
        t += 1.0;
    }
    t += 1.0;
    let bpm = CHUG_BPM;
    let spb = 60.0 / bpm;
    let ev = ev.into_iter().map(|(s, l, n, v)| (s * spb, l * spb, n, v)).collect();
    (ev, t * spb, bpm)
}

const CHUG_BPM: f32 = 120.0;

fn main() {
    #[cfg(target_arch = "x86_64")]
    #[allow(deprecated)]
    unsafe {
        use std::arch::x86_64::{_mm_getcsr, _mm_setcsr};
        _mm_setcsr(_mm_getcsr() | 0x8040);
    }

    let a: Vec<String> = std::env::args().collect();
    let usage = "usage: render <out.wav> demo | rock | chug | repeat | legato | strum | vibrato | note <note> <velocity> [seconds]  [name=value ...]";
    if a.len() < 3 {
        eprintln!("{usage}");
        std::process::exit(1);
    }
    let (events, secs, rest, bpm) = match a[2].as_str() {
        "demo" => {
            let (e, s) = demo();
            (e, s, 3, BPM)
        }
        "legato" => {
            let (e, s) = legato();
            (e, s, 3, BPM)
        }
        "strum" => {
            let (e, s) = strum();
            (e, s, 3, BPM)
        }
        "vibrato" => {
            let (e, s) = vibrato();
            (e, s, 3, BPM)
        }
        "repeat" => {
            let (e, s) = repeat();
            (e, s, 3, BPM)
        }
        "rock" => {
            let (e, s, bpm) = rock();
            (e, s, 3, bpm)
        }
        "chug" => {
            let (e, s, bpm) = chug();
            (e, s, 3, bpm)
        }
        "note" => {
            let note: u8 = a.get(3).and_then(|s| s.parse().ok()).expect(usage);
            let vel: f32 = a.get(4).and_then(|s| s.parse().ok()).expect(usage);
            let secs = a.get(5).and_then(|s| s.parse().ok());
            let n = if secs.is_some() { 6 } else { 5 };
            let secs = secs.unwrap_or(6.0);
            (vec![(0.05, secs, note, vel)], secs, n, BPM)
        }
        _ => {
            eprintln!("{usage}");
            std::process::exit(1);
        }
    };

    let mut patch = Patch::default();
    let mut string = None;
    for kv in a.iter().skip(rest) {
        let (k, v) = kv.split_once('=').expect("name=value");
        let v: f32 = v.parse().expect("value");
        let p = &mut patch;
        match k {
            "gauge" => p.gauge = v,
            "gauge_tracking" => p.gauge_tracking = v,
            "core_ratio" => p.core_ratio = v,
            "scale" => p.scale = v,
            "tension_mod" => p.tension_mod = v,
            "density" => p.density = v,
            "youngs" => p.youngs = v,
            "internal_loss" => p.internal_loss = v,
            "bridge_mobility" => p.bridge_mobility = v,
            "body_density" => p.body_density = v,
            "body_mass" => p.body_mass = v,
            "neck_stiffness" => p.neck_stiffness = v,
            "neck_mass" => p.neck_mass = v,
            "action" => p.action = v,
            "neck_relief" => p.neck_relief = v,
            "saddle_radius" => p.saddle_radius = v,
            "saddle_youngs" => p.saddle_youngs = v,
            "intonation" => p.intonation = v,
            "pick_stiffness" => p.pick_stiffness = v,
            "pick_edge" => p.pick_edge = v,
            "pluck_pos" => p.pluck_pos = v,
            "pick_angle" => p.pick_angle = v.to_radians(),
            "bridge_pos" => p.bridge_pos = v,
            "neck_pos" => p.neck_pos = v,
            "pickup_mix" => p.pickup_mix = v,
            "coil_spacing" => p.coil_spacing = v,
            "aperture" => p.aperture = v,
            "polar" => p.polar = v,
            "pickup_height" => p.pickup_height = v,
            "magnet" => p.magnet = v,
            "string_age" => p.string_age = v,
            "hum" => p.hum = v,
            "mains" => p.mains_60 = v >= 60.0,
            "inductance" => p.inductance = v,
            "cable_capacitance" => p.cable_capacitance = v,
            "strum_spread" => p.strum_spread = v,
            "strum_sloppiness" => p.strum_sloppiness = v,
            "humanize" => p.humanize = v,
            "position_preference" => p.position_preference = v,
            "let_ring" => p.let_ring = v,
            "shape_fidelity" => p.shape_fidelity = v,
            "economy_picking" => p.economy_picking = v != 0.0,
            "channel_strings" => p.channel_strings = v != 0.0,
            "palm_mute" => p.palm_mute = v,
            "auto_palm_mute" => p.auto_palm_mute = v,
            "palm_position" => p.palm_position = v,
            "mute_amount" => p.mute_amount = v,
            "dead_note_threshold" => p.dead_note_threshold = v,
            "ghost_strokes" => p.ghost_strokes = v,
            "release" => p.release = v,
            "release_touch" => p.release_touch = v,
            "legato" => p.legato = v != 0.0,
            "slide_time" => p.slide_time = v,
            "lookahead" => p.lookahead = v,
            "auto_vibrato" => p.auto_vibrato = v,
            "vibrato_depth" => p.vibrato_depth = v,
            "vibrato_rate" => p.vibrato_rate = v,
            "amp" => p.amp_on = v != 0.0,
            "drive" => p.drive = v,
            "preamp_stages" => p.preamp_stages = v as usize,
            "cathode_cap" => p.cathode_cap = v,
            "bass" => p.bass = v,
            "middle" => p.middle = v,
            "treble" => p.treble = v,
            "stack_type" => p.stack_type = v,
            "master" => p.master = v,
            "sag" => p.sag = v,
            "speaker_size" => p.speaker_size = v,
            "mic_position" => p.mic_position = v,
            "mic_distance" => p.mic_distance = v,
            "cab_back" => p.cab_back = v,
            "room" => p.room = v,
            "comp" => p.comp_on = v != 0.0,
            "comp_sustain" => p.comp_sustain = v,
            "comp_attack" => p.comp_attack = v,
            "comp_level" => p.comp_level = v,
            "od" => p.od_on = v != 0.0,
            "od_drive" => p.od_drive = v,
            "od_tone" => p.od_tone = v,
            "od_level" => p.od_level = v,
            "chorus" => p.chorus_on = v != 0.0,
            "chorus_rate" => p.chorus_rate = v,
            "chorus_depth" => p.chorus_depth = v,
            "chorus_mix" => p.chorus_mix = v,
            "delay" => p.delay_on = v != 0.0,
            "delay_time" => p.delay_time = v,
            "delay_sync" => p.delay_sync = v as u8,
            "delay_feedback" => p.delay_feedback = v,
            "delay_tone" => p.delay_tone = v,
            "delay_mix" => p.delay_mix = v,
            "reverb" => p.reverb_type = v as u8,
            "reverb_mix" => p.reverb_mix = v,
            "reverb_tail" => p.reverb_tail = v,
            "gain" => p.gain = v,
            "string" => string = Some(v as usize - 1),
            _ => panic!("unknown parameter {k}"),
        }
    }

    // ノートオンとノートオフをサンプル位置で並べる
    let mut timeline: Vec<(usize, bool, u8, f32)> = vec![];
    for &(s, l, n, v) in &events {
        timeline.push(((s * FS) as usize, true, n, v));
        if n != PALM && n != WHEEL {
            timeline.push((((s + l) * FS) as usize, false, n, v));
        }
    }
    // 同じ時刻ならノートオフを先に
    timeline.sort_by_key(|&(t, on, _, _)| (t, on));

    // 先読み（§7.6）の分だけ音が遅れるので、DAW の遅延補償と同じく頭を切って合わせる
    let latency = Engine::lookahead_samples(patch.lookahead, FS) as usize;
    let n = (secs * FS) as usize + latency;
    let mut left = vec![0.0f32; n];
    let mut right = vec![0.0f32; n];
    let mut e = Engine::new(FS);
    {
        // ノートオンで使うパラメータを先に渡しておく
        let (mut l, mut r) = ([0.0f32; 32], [0.0f32; 32]);
        e.render(&patch, &mut l, &mut r);
    }
    // 0 拍目から再生している（ディレイの音価とストロークの向きに使う）
    e.set_transport(bpm, Some(0.0));
    let started = std::time::Instant::now();
    let mut i = 0;
    let mut next = 0;
    while i < n {
        while next < timeline.len() && timeline[next].0 <= i {
            let (_, on, note, v) = timeline[next];
            if note == PALM {
                e.set_palm_mute(v);
            } else if note == WHEEL {
                e.set_mod_wheel(v);
            } else if on {
                e.note_on_string(note, v, string);
            } else {
                e.note_off(note);
            }
            next += 1;
        }
        let mut end = (i + 256).min(n);
        if next < timeline.len() {
            end = end.min(timeline[next].0.max(i + 1));
        }
        e.render(&patch, &mut left[i..end], &mut right[i..end]);
        i = end;
    }
    let elapsed = started.elapsed().as_secs_f32();
    left.drain(..latency);
    right.drain(..latency);
    let n = n - latency;

    let peak = left.iter().chain(&right).fold(0f32, |m, x| m.max(x.abs()));
    let rms = (left.iter().chain(&right).map(|x| x * x).sum::<f32>() / (2 * n) as f32).sqrt();
    eprintln!(
        "{:.1} s rendered in {:.2} s ({:.0}x realtime), peak {:.1} dBFS, rms {:.1} dBFS{}",
        secs,
        elapsed,
        secs / elapsed,
        20.0 * peak.log10(),
        20.0 * rms.log10(),
        if left.iter().chain(&right).any(|x| !x.is_finite()) { ", NON-FINITE!" } else { "" }
    );

    let mut f = std::io::BufWriter::new(std::fs::File::create(&a[1]).expect("create"));
    let data_len = (n * 4) as u32;
    let mut w = |b: &[u8]| f.write_all(b).unwrap();
    w(b"RIFF");
    w(&(36 + data_len).to_le_bytes());
    w(b"WAVEfmt ");
    w(&16u32.to_le_bytes());
    w(&1u16.to_le_bytes());
    w(&2u16.to_le_bytes());
    w(&(FS as u32).to_le_bytes());
    w(&(FS as u32 * 4).to_le_bytes());
    w(&4u16.to_le_bytes());
    w(&16u16.to_le_bytes());
    w(b"data");
    w(&data_len.to_le_bytes());
    for (l, r) in left.iter().zip(&right) {
        for x in [l, r] {
            w(&((x.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
    }
}
