//! 音の試験の共通処理。

use dxrust::{CoreError, Dx, Error, LoopArea, SoundDataError, testing::ManualSoundOutput};

/// ウィンドウと描画を使わない`Dx`と、その出力先を作る。
pub fn manual() -> (Dx, ManualSoundOutput) {
    let output = ManualSoundOutput::default();
    let builder = super::builder().not_win(true);
    (output.apply(builder).init().unwrap(), output)
}

fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut bytes = id.to_vec();
    bytes.extend((body.len() as u32).to_le_bytes());
    bytes.extend(body);
    bytes.extend(&[0][..body.len() % 2]);
    bytes
}

/// 16ビットのWAVファイルの内容を作る。`smpl`は、`smpl`チャンクに書く最初と最後の位置。
pub fn wav(rate: u32, channels: u16, samples: &[i16], smpl: Option<(u32, u32)>) -> Vec<u8> {
    let block = channels * 2;
    let mut format = Vec::new();
    format.extend(1_u16.to_le_bytes());
    format.extend(channels.to_le_bytes());
    format.extend(rate.to_le_bytes());
    format.extend((rate * u32::from(block)).to_le_bytes());
    format.extend(block.to_le_bytes());
    format.extend(16_u16.to_le_bytes());
    let data: Vec<u8> = samples.iter().flat_map(|v| v.to_le_bytes()).collect();
    wav_file(&format, &data, &[], smpl)
}

/// WAVファイルの内容を作る。`format`は`fmt `チャンクの内容で、`chunks`は、`data`の前に置くチャンク。
pub fn wav_file(
    format: &[u8],
    data: &[u8],
    chunks: &[(&[u8; 4], &[u8])],
    smpl: Option<(u32, u32)>,
) -> Vec<u8> {
    let mut body = chunk(b"fmt ", format);
    for (id, data) in chunks {
        body.extend(chunk(id, data));
    }
    body.extend(chunk(b"data", data));
    if let Some((first, last)) = smpl {
        let mut values = [0_u32; 15];
        (values[7], values[11], values[12]) = (1, first, last);
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        body.extend(chunk(b"smpl", &bytes));
    }
    [
        &b"RIFF"[..],
        &(body.len() as u32 + 4).to_le_bytes(),
        b"WAVE",
        &body,
    ]
    .concat()
}

/// 44100Hzのモノラルの音。出力と同じ周波数なので、標本がそのまま出る。
pub fn mono(samples: &[i16]) -> Vec<u8> {
    wav(44100, 1, samples, None)
}

pub fn data_error<T: std::fmt::Debug>(result: Result<T, Error>) -> SoundDataError {
    match result {
        Err(Error::Core(CoreError::Sound(error))) => error,
        other => panic!("{other:?}"),
    }
}

pub fn area(start: u64, end: u64) -> LoopArea {
    (start..end).into()
}
