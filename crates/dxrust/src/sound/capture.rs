//! 混ぜた音を機器に出さずに受け取る、サウンドキャプチャ。

use std::{
    sync::{Arc, Weak},
    time::Duration,
};

use dxrust_core::{SampleFormat, SoftSound, SoundFormat, StreamBuffer};

use super::{SoundState, backend::block_frames};
use crate::{Dx, Error, SoundError};

impl SoundState {
    /// 終わるまで待つ再生ができるかを調べる。
    ///
    /// キャプチャの間は、受け取る関数を呼ばないと再生が進まないため、いつまでも終わらない。
    pub(crate) fn check_waitable(&self) -> Result<(), SoundError> {
        if self.is_capturing.get() {
            Err(SoundError::Capturing)
        } else {
            Ok(())
        }
    }

    /// ストリーム再生の音の標本を、キャプチャするときに待つために記録する。
    pub(super) fn add_stream(&self, stream: &Arc<StreamBuffer>) {
        let mut streams = self.streams.borrow_mut();
        streams.retain(|stream| stream.strong_count() > 0);
        streams.push(Arc::downgrade(stream));
    }

    fn set_capture(&self, enable: bool) -> Result<(), Error> {
        self.check_enabled()?;
        if enable == self.is_capturing.get() {
            return Ok(());
        }
        self.thread.take();
        self.stop_all();
        self.is_capturing.set(enable);
        if enable {
            self.shared.begin_capture();
        } else if self.is_started.get() {
            self.start()?;
        }
        Ok(())
    }

    /// 続きの音を`frames`に受け取る。
    fn capture(&self, frames: &mut [[f32; 2]]) {
        let streams: Vec<_> = (self.streams.borrow().iter())
            .filter_map(Weak::upgrade)
            .collect();
        for frames in frames.chunks_mut(block_frames(self.shared.samples_per_sec())) {
            // 用意が間に合わない部分を無音にせず、そろうまで待つ。
            for stream in &streams {
                stream.wait_filled(Duration::MAX);
            }
            self.shared.capture(frames);
        }
    }
}

/// 音を機器に出さずに受け取る(キャプチャする)関数です。
///
/// 動画を作るときのように、実際の時間に合わせずに、鳴る音を正確に受け取るために使います。
///
/// ```no_run
/// use dxrust::PlayType;
///
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// dx.set_enable_sound_capture_flag(true)?;
/// let sound = dx.load_sound_mem("music.wav")?;
/// dx.play_sound_mem(&sound, PlayType::Back, true)?;
/// // 60分の1秒ずつ進む画面に合わせて、音を受け取る。
/// for _ in 0..600 {
///     let captured = dx.capture_sound(735)?;
///     // 画面と`captured`を保存する。
/// }
/// dx.set_enable_sound_capture_flag(false)?;
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// 音を機器に出さず、[`Dx::capture_sound`]で受け取るかを設定します。`SetEnableSoundCaptureFlag`に当たります。
    ///
    /// 既定値は`false`です。設定を変えると、すべての音を止めます。読み込んだ音は、続けて使えます。
    ///
    /// `true`の間は、[`Dx::capture_sound`]を呼んだ分だけ再生が進みます。出力機器は使わず、なくてもエラーになりません。
    /// 終わるまで待つ再生([`PlayType::Normal`](crate::PlayType::Normal))は、[`SoundError::Capturing`]を返します。
    /// MIDIの演奏は受け取れず、音源から鳴ります。動画の映像は実際の時間に合わせて進むため、その音声とはずれることがあります。
    ///
    /// # Errors
    ///
    /// - [`DxBuilder::not_sound`](crate::DxBuilder::not_sound)の設定のときは[`SoundError::Disabled`]。
    /// - `false`に戻すときに、音を出力するスレッドを作れないときは[`SoundError::CreateThread`]。設定は`false`になります。
    pub fn set_enable_sound_capture_flag(&self, flag: bool) -> Result<(), Error> {
        self.enter().sound.set_capture(flag)
    }

    /// 再生を`sample_num`サンプル分だけ進め、その間に鳴る音を返します。
    ///
    /// 先に、[`Dx::set_enable_sound_capture_flag`]を`true`にしてください。返す音は、32ビット浮動小数点数のステレオで、
    /// サンプリング周波数は[`DxBuilder::sound_samples_per_sec`](crate::DxBuilder::sound_samples_per_sec)の値です。
    /// 続けて呼ぶと、前の続きを返します。
    ///
    /// 再生しながら読む音([`SoundDataType`](crate::SoundDataType)を参照)では、標本がそろうまで待ちます。
    ///
    /// # Errors
    ///
    /// - キャプチャする設定でないときは[`SoundError::NotCapturing`]。
    /// - メモリが足りないときは[`SoundDataError::OutOfMemory`](crate::SoundDataError::OutOfMemory)。再生は進みません。
    pub fn capture_sound(&self, sample_num: u64) -> Result<SoftSound, Error> {
        let sound = &self.enter().sound;
        if !sound.is_capturing.get() {
            return Err(SoundError::NotCapturing.into());
        }
        let rate = sound.shared.samples_per_sec();
        let format = SoundFormat::new(rate, 2, SampleFormat::F32);
        let mut captured = SoftSound::new(format, sample_num)?;
        // 長い音でも、作業用のメモリを多く使わないように分ける。
        let mut frames = vec![[0.0; 2]; rate as usize / 2];
        for bytes in captured
            .data_image_mut()
            .chunks_mut(frames.len() * format.block_align())
        {
            let frames = &mut frames[..bytes.len() / format.block_align()];
            sound.capture(frames);
            SampleFormat::F32.encode(frames.as_flattened(), bytes);
        }
        Ok(captured)
    }
}
