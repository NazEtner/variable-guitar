//! DAW なしで動かすスタンドアロン版（音声と MIDI の入出力を自分で開く）。
//!
//! `cargo run --release --bin variable_guitar_standalone -- --help` でオプション一覧。
//! MIDI キーボードは `--midi-input <名前>` で繋ぐ（画面の指板と PC のキーボードでも弾ける）。

use cpal::traits::{DeviceTrait, HostTrait};
use nih_plug::prelude::*;
use variable_guitar::VariableGuitar;

/// nih-plug の既定のサンプルレート（`--sample-rate` を省いたとき）
const FALLBACK_SAMPLE_RATE: u32 = 48_000;

/// WASAPI の共有モードは 512 より大きな塊で要求してくることがあり、nih-plug は
/// 設定より大きな塊を受け取ると止まってしまう。指定がなければ余裕のある大きさにする。
/// 48 kHz での値で、ほかのサンプルレートでは同じ時間長（約 43 ms）になるよう比例させる
const DEFAULT_PERIOD_AT_48K: u32 = 2048;

fn main() {
    let mut args: Vec<String> = std::env::args().collect();

    let sample_rate = match option_value(&args, Some("-r"), "--sample-rate") {
        Some(v) => v.parse::<f32>().map(|r| r as u32).unwrap_or(FALLBACK_SAMPLE_RATE),
        // nih-plug は指定がないと 48 kHz 固定で開くが、WASAPI の共有モードは Windows の
        // サウンド設定のサンプルレートでしか開けない（44.1 kHz や 192 kHz の設定だと音が出ない）。
        // そこで出力デバイスの今の設定を調べて、それに合わせる
        None => {
            let rate = match device_sample_rate(&args) {
                Some(rate) => {
                    // nih-plug のロガーはまだ立ち上がっていないので直接出す
                    eprintln!("Using the output device's sample rate: {rate} Hz");
                    rate
                }
                None => FALLBACK_SAMPLE_RATE,
            };
            args.extend(["--sample-rate".to_owned(), rate.to_string()]);
            rate
        }
    };

    if option_value(&args, Some("-p"), "--period-size").is_none() {
        let period = (DEFAULT_PERIOD_AT_48K as u64 * sample_rate as u64).div_ceil(48_000);
        let period = (period as u32).next_power_of_two();
        args.extend(["--period-size".to_owned(), period.to_string()]);
    }

    nih_export_standalone_with_args::<VariableGuitar, _>(args);
}

/// `-x 値`, `--long 値`, `--long=値`, `-x値` の形で渡されたオプションの値
fn option_value<'a>(args: &'a [String], short: Option<&str>, long: &str) -> Option<&'a str> {
    let long_eq = format!("{long}=");
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        if a == long || short == Some(a.as_str()) {
            return Some(it.next().map(String::as_str).unwrap_or(""));
        }
        if let Some(v) = a.strip_prefix(&long_eq) {
            return Some(v);
        }
        if let Some(v) = short.and_then(|s| a.strip_prefix(s)).filter(|v| !v.is_empty()) {
            return Some(v);
        }
    }
    None
}

/// nih-plug が開くはずの出力デバイスの、今のサンプルレート。
/// JACK はサーバー側のレートを使うので調べる必要がない（その場合は `None`）
fn device_sample_rate(args: &[String]) -> Option<u32> {
    let backend = option_value(args, Some("-b"), "--backend").unwrap_or("auto");
    if matches!(backend, "jack" | "dummy") {
        return None;
    }

    // auto でも JACK が使えればそちらが選ばれるが、そのときはサンプルレートが無視されるので害はない
    let host = cpal::default_host();
    let device = match option_value(args, None, "--output-device") {
        Some(name) => host
            .output_devices()
            .ok()?
            .find(|d| d.name().is_ok_and(|n| n == name))?,
        None => host.default_output_device()?,
    };
    let rate = device.default_output_config().ok()?.sample_rate().0;
    (rate > 0).then_some(rate)
}
