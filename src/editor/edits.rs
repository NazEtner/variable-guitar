//! パラメータの操作をホストに渡す（docs/DESIGN.md §15）。
//!
//! 音声の処理中、画面で変えた値はホストを一周して次の process で届き、それまで `getParamNormalized` は古い値を返す。
//! Cubase では、変更と「操作の終わり」を続けて送る押しボタンが元の値に戻ってしまう（終わりで値を読み直すらしい）。
//! そこで 1 フレーム分の操作をいったん記録し、終わりだけを、値が届くまで待ってから送る。

use std::sync::Mutex;

use nih_plug::prelude::{GuiContext, ParamPtr, PluginApi, PluginState};

/// 値が届かなくても操作を終える時間 [s]（ホストが process を呼んでいないとき）
const TIMEOUT: f64 = 0.5;
const TOLERANCE: f32 = 1e-4;

#[derive(Clone, Copy)]
enum Edit {
    Begin(ParamPtr),
    Set(ParamPtr, f32),
    End(ParamPtr),
}

/// 画面の部品が `ParamSetter` を通して書き込む先。パラメータの操作だけを受け付ける
#[derive(Default)]
pub struct Recorder(Mutex<Vec<Edit>>);

impl Recorder {
    fn push(&self, edit: Edit) {
        self.0.lock().unwrap().push(edit);
    }
}

impl GuiContext for Recorder {
    fn plugin_api(&self) -> PluginApi {
        unimplemented!("use the context of the host")
    }
    fn request_resize(&self) -> bool {
        unimplemented!("use the context of the host")
    }
    unsafe fn raw_begin_set_parameter(&self, param: ParamPtr) {
        self.push(Edit::Begin(param));
    }
    unsafe fn raw_set_parameter_normalized(&self, param: ParamPtr, normalized: f32) {
        self.push(Edit::Set(param, normalized));
    }
    unsafe fn raw_end_set_parameter(&self, param: ParamPtr) {
        self.push(Edit::End(param));
    }
    fn get_state(&self) -> PluginState {
        unimplemented!("use the context of the host")
    }
    fn set_state(&self, _: PluginState) {
        unimplemented!("use the context of the host")
    }
}

/// ホストに始まりを伝えて、まだ終わりを伝えていない操作
struct Open {
    param: ParamPtr,
    /// 最後に送った値
    target: Option<f32>,
    /// 画面の側で操作が終わった時刻
    ended: Option<f64>,
}

#[derive(Default)]
pub struct Edits {
    pub recorder: Recorder,
    open: Vec<Open>,
}

impl Edits {
    /// 値が届いた（または待ちきれない）操作の終わりを送る。フレームの頭で呼ぶ。`value` は今のパラメータの値
    pub fn finish(&mut self, host: &dyn GuiContext, now: f64, value: impl Fn(ParamPtr) -> f32) {
        self.open.retain(|edit| {
            let Some(ended) = edit.ended else { return true };
            let arrived = edit.target.is_none_or(|target| (value(edit.param) - target).abs() < TOLERANCE);
            // 窓を開き直すと時計は 0 に戻る
            let waiting = !arrived && (0.0..TIMEOUT).contains(&(now - ended));
            if !waiting {
                unsafe { host.raw_end_set_parameter(edit.param) };
            }
            waiting
        });
    }

    /// このフレームで記録した操作をホストに送る。フレームの終わりで呼ぶ
    pub fn send(&mut self, host: &dyn GuiContext, now: f64) {
        let edits = std::mem::take(&mut *self.recorder.0.lock().unwrap());
        for edit in edits {
            match edit {
                Edit::Begin(param) => match self.find(param) {
                    // 前の操作の終わりを待っているあいだに触ったら、1 つの操作として続ける
                    Some(open) => open.ended = None,
                    None => {
                        unsafe { host.raw_begin_set_parameter(param) };
                        self.open.push(Open { param, target: None, ended: None });
                    }
                },
                Edit::Set(param, normalized) => {
                    unsafe { host.raw_set_parameter_normalized(param, normalized) };
                    if let Some(open) = self.find(param) {
                        // 段階のあるパラメータは、一番近い段の値になって届く
                        open.target = Some(unsafe { param.preview_normalized(param.preview_plain(normalized)) });
                    }
                }
                Edit::End(param) => {
                    if let Some(open) = self.find(param) {
                        open.ended = Some(now);
                    }
                }
            }
        }
    }

    fn find(&mut self, param: ParamPtr) -> Option<&mut Open> {
        self.open.iter_mut().find(|e| e.param == param)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nih_plug::prelude::{BoolParam, Param, ParamSetter};

    /// 操作の終わりで値を読み直すホスト。送った値は `process` で届く
    #[derive(Default)]
    struct RereadingHost {
        value: Mutex<f32>,
        queue: Mutex<Vec<f32>>,
        open: Mutex<bool>,
    }

    impl RereadingHost {
        fn value(&self) -> f32 {
            *self.value.lock().unwrap()
        }
        fn process(&self) {
            if let Some(v) = self.queue.lock().unwrap().drain(..).last() {
                *self.value.lock().unwrap() = v;
            }
        }
    }

    impl GuiContext for RereadingHost {
        fn plugin_api(&self) -> PluginApi {
            PluginApi::Vst3
        }
        fn request_resize(&self) -> bool {
            false
        }
        unsafe fn raw_begin_set_parameter(&self, _: ParamPtr) {
            assert!(!std::mem::replace(&mut *self.open.lock().unwrap(), true), "begin twice");
        }
        unsafe fn raw_set_parameter_normalized(&self, _: ParamPtr, normalized: f32) {
            assert!(*self.open.lock().unwrap(), "set outside begin/end");
            self.queue.lock().unwrap().push(normalized);
        }
        unsafe fn raw_end_set_parameter(&self, _: ParamPtr) {
            assert!(std::mem::replace(&mut *self.open.lock().unwrap(), false), "end without begin");
            self.queue.lock().unwrap().push(self.value());
        }
        fn get_state(&self) -> PluginState {
            unimplemented!()
        }
        fn set_state(&self, _: PluginState) {}
    }

    fn press(setter: &ParamSetter, param: &BoolParam, on: bool) {
        setter.begin_set_parameter(param);
        setter.set_parameter(param, on);
        setter.end_set_parameter(param);
    }

    #[test]
    fn a_rereading_host_keeps_the_value_of_a_button() {
        let param = BoolParam::new("OD", false);

        // じかに送ると元に戻る
        let host = RereadingHost::default();
        press(&ParamSetter::new(&host), &param, true);
        host.process();
        assert_eq!(host.value(), 0.0);

        let host = RereadingHost::default();
        let mut edits = Edits::default();
        press(&ParamSetter::new(&edits.recorder), &param, true);
        edits.send(&host, 0.0);
        // 届くまでは終わらせない
        edits.finish(&host, 0.1, |_| host.value());
        assert!(*host.open.lock().unwrap());
        host.process();
        edits.finish(&host, 0.2, |_| host.value());
        assert!(!*host.open.lock().unwrap());
        host.process();
        assert_eq!(host.value(), 1.0);
    }

    #[test]
    fn edits_end_without_processing_and_join_when_repeated() {
        let param = BoolParam::new("OD", false);
        let host = RereadingHost::default();
        let mut edits = Edits::default();
        for now in [0.0, 0.3] {
            press(&ParamSetter::new(&edits.recorder), &param, true);
            edits.send(&host, now);
        }
        edits.finish(&host, 0.6, |p| unsafe { p.default_normalized_value() });
        assert!(*host.open.lock().unwrap(), "the second press waits again");
        edits.finish(&host, 0.9, |_| param.default_normalized_value());
        assert!(!*host.open.lock().unwrap());
    }
}
