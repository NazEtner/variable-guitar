//! DAW なしで WAV に書き出す（耳での確認と、実録音との比較用）。
//!
//! ```text
//! cargo run --release --example render -- <出力.wav> demo [名前=値 ...]
//! cargo run --release --example render -- <出力.wav> note <MIDI ノート> <ベロシティ 0…1> [秒数] [名前=値 ...]
//! ```
//! `string=3` で弾く弦を指定できる（1 = 1 弦。省くと運指で決める）。
//! ```text
//! ```
//! 48 kHz・16 bit・ステレオ。パラメータは既定値（Patch::default）で、
//! `pickup_mix=1` や `amp=0`（DI のまま）のように末尾で上書きできる（名前は Patch のフィールド名、単位も Patch と同じ SI）。

use std::io::Write;

use variable_guitar::engine::Engine;
use variable_guitar::patch::Patch;

const FS: f32 = 48_000.0;

/// (開始 [拍], 長さ [拍], ノート, ベロシティ)
type Ev = (f32, f32, u8, f32);

fn demo() -> (Vec<Ev>, f32) {
    let bpm = 100.0;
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
    let spb = 60.0 / bpm;
    let ev = ev.into_iter().map(|(s, l, n, v)| (s * spb, l * spb, n, v)).collect();
    (ev, t * spb)
}

fn main() {
    #[cfg(target_arch = "x86_64")]
    #[allow(deprecated)]
    unsafe {
        use std::arch::x86_64::{_mm_getcsr, _mm_setcsr};
        _mm_setcsr(_mm_getcsr() | 0x8040);
    }

    let a: Vec<String> = std::env::args().collect();
    let usage = "usage: render <out.wav> demo | note <note> <velocity> [seconds]  [name=value ...]";
    if a.len() < 3 {
        eprintln!("{usage}");
        std::process::exit(1);
    }
    let (events, secs, rest) = match a[2].as_str() {
        "demo" => {
            let (e, s) = demo();
            (e, s, 3)
        }
        "note" => {
            let note: u8 = a.get(3).and_then(|s| s.parse().ok()).expect(usage);
            let vel: f32 = a.get(4).and_then(|s| s.parse().ok()).expect(usage);
            let secs = a.get(5).and_then(|s| s.parse().ok());
            let n = if secs.is_some() { 6 } else { 5 };
            let secs = secs.unwrap_or(6.0);
            (vec![(0.05, secs, note, vel)], secs, n)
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
            "density" => p.density = v,
            "youngs" => p.youngs = v,
            "internal_loss" => p.internal_loss = v,
            "bridge_mobility" => p.bridge_mobility = v,
            "body_density" => p.body_density = v,
            "body_mass" => p.body_mass = v,
            "neck_stiffness" => p.neck_stiffness = v,
            "neck_mass" => p.neck_mass = v,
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
            "inductance" => p.inductance = v,
            "cable_capacitance" => p.cable_capacitance = v,
            "strum_spread" => p.strum_spread = v,
            "position_preference" => p.position_preference = v,
            "release" => p.release = v,
            "amp" => p.amp_on = v != 0.0,
            "drive" => p.drive = v,
            "preamp_stages" => p.preamp_stages = v as usize,
            "bass" => p.bass = v,
            "middle" => p.middle = v,
            "treble" => p.treble = v,
            "stack_type" => p.stack_type = v,
            "master" => p.master = v,
            "sag" => p.sag = v,
            "speaker_size" => p.speaker_size = v,
            "mic_position" => p.mic_position = v,
            "mic_distance" => p.mic_distance = v,
            "gain" => p.gain = v,
            "string" => string = Some(v as usize - 1),
            _ => panic!("unknown parameter {k}"),
        }
    }

    // ノートオンとノートオフをサンプル位置で並べる
    let mut timeline: Vec<(usize, bool, u8, f32)> = vec![];
    for &(s, l, n, v) in &events {
        timeline.push(((s * FS) as usize, true, n, v));
        timeline.push((((s + l) * FS) as usize, false, n, v));
    }
    // 同じ時刻ならノートオフを先に
    timeline.sort_by_key(|&(t, on, _, _)| (t, on));

    let n = (secs * FS) as usize;
    let mut left = vec![0.0f32; n];
    let mut right = vec![0.0f32; n];
    let mut e = Engine::new(FS);
    {
        // ノートオンで使うパラメータを先に渡しておく
        let (mut l, mut r) = ([0.0f32; 32], [0.0f32; 32]);
        e.render(&patch, &mut l, &mut r);
    }
    let started = std::time::Instant::now();
    let mut i = 0;
    let mut next = 0;
    while i < n {
        while next < timeline.len() && timeline[next].0 <= i {
            let (_, on, note, v) = timeline[next];
            if on {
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

    let peak = left.iter().fold(0f32, |m, x| m.max(x.abs()));
    let rms = (left.iter().map(|x| x * x).sum::<f32>() / n as f32).sqrt();
    eprintln!(
        "{:.1} s rendered in {:.2} s ({:.0}x realtime), peak {:.1} dBFS, rms {:.1} dBFS{}",
        secs,
        elapsed,
        secs / elapsed,
        20.0 * peak.log10(),
        20.0 * rms.log10(),
        if left.iter().any(|x| !x.is_finite()) { ", NON-FINITE!" } else { "" }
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
