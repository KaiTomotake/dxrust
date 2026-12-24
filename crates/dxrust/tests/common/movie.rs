//! 試験用の動画。
//!
//! 無圧縮のAVIは、画素を正確に決められるように、ここで直接書く。圧縮した動画は、既知の色と時刻のフレームから、
//! 試験の実行時にOSの符号化器で作る。

use std::path::Path;

use dxrust::windows::{
    Win32::{
        Media::MediaFoundation::{
            IMFMediaType,
            IMFSinkWriter,
            MF_MT_ALL_SAMPLES_INDEPENDENT,
            MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
            MF_MT_AUDIO_BITS_PER_SAMPLE,
            MF_MT_AUDIO_BLOCK_ALIGNMENT,
            MF_MT_AUDIO_NUM_CHANNELS,
            MF_MT_AUDIO_SAMPLES_PER_SECOND,
            MF_MT_AVG_BITRATE,
            MF_MT_DEFAULT_STRIDE,
            MF_MT_FRAME_RATE,
            MF_MT_FRAME_SIZE,
            MF_MT_INTERLACE_MODE,
            MF_MT_MAJOR_TYPE,
            MF_MT_PIXEL_ASPECT_RATIO,
            MF_MT_SUBTYPE,
            MF_VERSION,
            MFAudioFormat_AAC,
            MFAudioFormat_PCM,
            MFCreateMediaType,
            MFCreateMemoryBuffer,
            MFCreateSample,
            MFCreateSinkWriterFromURL,
            MFMediaType_Audio,
            MFMediaType_Video,
            MFSTARTUP_FULL,
            MFShutdown,
            MFStartup,
            MFVideoFormat_H264,
            MFVideoFormat_RGB32,
            MFVideoInterlace_Progressive,
        },
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
    },
    core::{GUID, HSTRING, Result},
};

/// 音声の標本の数え方。毎秒の標本の数で、すべての試験用の動画に共通とする。
pub const SAMPLES_PER_SEC: u32 = 44100;

/// 試験用の動画の内容。
pub struct Source {
    pub size: (u32, u32),
    /// 1秒当たりのフレームの数を表す分数。
    pub rate: (u32, u32),
    pub frame_num: u32,
    /// フレームの番号と座標から、画素(赤、緑、青、アルファ)を返す。
    pub pixel: fn(u32, u32, u32) -> [u8; 4],
    /// 位置から、左右の標本を返す。`None`なら音声を入れない。
    pub sound: Option<fn(u32) -> [i16; 2]>,
}

impl Source {
    /// 映像の長さに合わせた、音声の標本の数。
    pub fn sound_len(&self) -> u32 {
        let samples =
            u64::from(self.frame_num) * u64::from(self.rate.1) * u64::from(SAMPLES_PER_SEC);
        (samples / u64::from(self.rate.0)) as u32
    }

    /// 1フレームの画素。青、緑、赤、アルファの順に、下の行から並べる。
    fn bottom_up(&self, frame: u32, pixel_byte: usize) -> Vec<u8> {
        let mut data = Vec::new();
        for y in (0..self.size.1).rev() {
            for x in 0..self.size.0 {
                let [red, green, blue, alpha] = (self.pixel)(frame, x, y);
                data.extend_from_slice(&[blue, green, red, alpha][..pixel_byte]);
            }
            // 1行の長さは4の倍数にする。
            data.resize(data.len().next_multiple_of(4), 0);
        }
        data
    }

    fn sound_bytes(sound: fn(u32) -> [i16; 2], range: std::ops::Range<u32>) -> Vec<u8> {
        range.flat_map(sound).flat_map(i16::to_le_bytes).collect()
    }

    /// 無圧縮のAVIファイルを作る。`bit_count`は、1画素のビット数(24か32)。
    pub fn avi(&self, bit_count: u16) -> Vec<u8> {
        let (width, height) = self.size;
        let pixel_byte = usize::from(bit_count / 8);
        let image_size = self.bottom_up(0, pixel_byte).len() as u32;
        let micro_seconds = u64::from(self.rate.1) * 1_000_000 / u64::from(self.rate.0);
        let stream_num = 1 + u32::from(self.sound.is_some());

        // AVIMAINHEADER。0x10は、索引があることを表す。
        let main = dwords(&[
            micro_seconds as u32,
            0,
            0,
            0x10,
            self.frame_num,
            0,
            stream_num,
            image_size,
            width,
            height,
            0,
            0,
            0,
            0,
        ]);
        // AVISTREAMHEADER
        let mut header = b"vidsDIB ".to_vec();
        header.extend(dwords(&[
            0,
            0,
            0,
            self.rate.1,
            self.rate.0,
            0,
            self.frame_num,
            image_size,
            u32::MAX,
            0,
        ]));
        header.extend(
            [0, 0, width as u16, height as u16]
                .map(u16::to_le_bytes)
                .as_flattened(),
        );
        // BITMAPINFOHEADER
        let mut format = dwords(&[40, width, height]);
        format.extend([1, bit_count].map(u16::to_le_bytes).as_flattened());
        format.extend(dwords(&[0, image_size, 0, 0, 0, 0]));
        let mut headers = chunk(b"avih", &main);
        headers.extend(list(
            b"strl",
            &[chunk(b"strh", &header), chunk(b"strf", &format)].concat(),
        ));

        let sound_len = self.sound_len();
        if self.sound.is_some() {
            let mut header = b"auds".to_vec();
            header.extend(dwords(&[
                0,
                0,
                0,
                0,
                4,
                SAMPLES_PER_SEC * 4,
                0,
                sound_len,
                SAMPLES_PER_SEC * 4,
                u32::MAX,
                4,
                0,
                0,
            ]));
            // WAVEFORMATEX
            let mut format = [1_u16, 2].map(u16::to_le_bytes).as_flattened().to_vec();
            format.extend(dwords(&[SAMPLES_PER_SEC, SAMPLES_PER_SEC * 4]));
            format.extend([4_u16, 16, 0].map(u16::to_le_bytes).as_flattened());
            headers.extend(list(
                b"strl",
                &[chunk(b"strh", &header), chunk(b"strf", &format)].concat(),
            ));
        }

        let mut movie = Vec::new();
        let mut index = Vec::new();
        let mut add = |id: &[u8; 4], data: &[u8]| {
            index.extend(id);
            // 0x10は、ほかのフレームなしで復号できることを表す。位置は`movi`の先頭から数える。
            index.extend(dwords(&[0x10, movie.len() as u32 + 4, data.len() as u32]));
            movie.extend(chunk(id, data));
        };
        for frame in 0..self.frame_num {
            add(b"00db", &self.bottom_up(frame, pixel_byte));
            if let Some(sound) = self.sound {
                let position = |frame: u32| {
                    (u64::from(sound_len) * u64::from(frame) / u64::from(self.frame_num)) as u32
                };
                let range = position(frame)..position(frame + 1);
                add(b"01wb", &Self::sound_bytes(sound, range));
            }
        }
        let body = [
            b"AVI ".to_vec(),
            list(b"hdrl", &headers),
            list(b"movi", &movie),
            chunk(b"idx1", &index),
        ]
        .concat();
        chunk(b"RIFF", &body)
    }

    /// OSの符号化器で、H.264とAACのMP4ファイルを作る。幅と高さは偶数でなければならない。
    pub fn write_mp4(&self, path: &Path) -> Result<()> {
        // `Dx`は、呼んだスレッドでCOMを別の方式に初期化しているので、別のスレッドで書く。
        std::thread::scope(|scope| scope.spawn(|| self.encode(path)).join().unwrap())
    }

    fn encode(&self, path: &Path) -> Result<()> {
        // SAFETY: 成功したときだけ、同じスレッドで1回終了する。
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        // SAFETY: 同上。
        let result = unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.and_then(|()| {
            let result = self.write_samples(path);
            // SAFETY: `write_samples`が作ったオブジェクトは、すべて解放されている。
            unsafe { MFShutdown() }.and(result)
        });
        // SAFETY: 同上。
        unsafe { CoUninitialize() };
        result
    }

    fn write_samples(&self, path: &Path) -> Result<()> {
        // SAFETY: 渡す参照とバッファは、どれも呼び出しの間有効である。
        unsafe {
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, None)?;
            let video = |subtype: &GUID| -> Result<IMFMediaType> {
                let media_type = MFCreateMediaType()?;
                media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                media_type.SetGUID(&MF_MT_SUBTYPE, subtype)?;
                media_type
                    .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                media_type.SetUINT64(&MF_MT_FRAME_SIZE, pair(self.size))?;
                media_type.SetUINT64(&MF_MT_FRAME_RATE, pair(self.rate))?;
                media_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair((1, 1)))?;
                Ok(media_type)
            };
            let output = video(&MFVideoFormat_H264)?;
            output.SetUINT32(&MF_MT_AVG_BITRATE, 4_000_000)?;
            let video_stream = writer.AddStream(&output)?;
            let input = video(&MFVideoFormat_RGB32)?;
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, (self.size.0 as i32 * -4) as u32)?;
            input.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
            writer.SetInputMediaType(video_stream, &input, None)?;

            let sound_stream = self.sound.map(|_| add_sound_stream(&writer)).transpose()?;
            writer.BeginWriting()?;
            let time = |frame: u32| {
                (u64::from(frame) * u64::from(self.rate.1) * 10_000_000 / u64::from(self.rate.0))
                    as i64
            };
            let sound_len = self.sound_len();
            for frame in 0..self.frame_num {
                write_sample(
                    &writer,
                    video_stream,
                    &self.bottom_up(frame, 4),
                    time(frame)..time(frame + 1),
                )?;
                if let (Some(sound), Some(stream)) = (self.sound, sound_stream) {
                    let position = |frame: u32| {
                        u64::from(sound_len) * u64::from(frame) / u64::from(self.frame_num)
                    };
                    let time =
                        |frame| (position(frame) * 10_000_000 / u64::from(SAMPLES_PER_SEC)) as i64;
                    let range = position(frame) as u32..position(frame + 1) as u32;
                    let data = Self::sound_bytes(sound, range);
                    write_sample(&writer, stream, &data, time(frame)..time(frame + 1))?;
                }
            }
            writer.Finalize()
        }
    }
}

/// # Safety
///
/// Media Foundationを使える状態で呼ぶ。
unsafe fn add_sound_stream(writer: &IMFSinkWriter) -> Result<u32> {
    // SAFETY: 渡す参照は有効である。
    unsafe {
        let sound = |subtype: &GUID, block_align: u32| -> Result<IMFMediaType> {
            let media_type = MFCreateMediaType()?;
            media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            media_type.SetGUID(&MF_MT_SUBTYPE, subtype)?;
            media_type.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            media_type.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SAMPLES_PER_SEC)?;
            media_type.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
            media_type.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, block_align)?;
            Ok(media_type)
        };
        let output = sound(&MFAudioFormat_AAC, 1)?;
        output.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 20000)?;
        let stream = writer.AddStream(&output)?;
        let input = sound(&MFAudioFormat_PCM, 4)?;
        input.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, SAMPLES_PER_SEC * 4)?;
        writer.SetInputMediaType(stream, &input, None)?;
        Ok(stream)
    }
}

/// # Safety
///
/// Media Foundationを使える状態で呼ぶ。`time`の単位は100ナノ秒とする。
unsafe fn write_sample(
    writer: &IMFSinkWriter,
    stream: u32,
    data: &[u8],
    time: std::ops::Range<i64>,
) -> Result<()> {
    // SAFETY: バッファの長さは、書き込むデータの長さに等しい。
    unsafe {
        let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
        let mut pointer = std::ptr::null_mut();
        buffer.Lock(&mut pointer, None, None)?;
        pointer.copy_from_nonoverlapping(data.as_ptr(), data.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(data.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(time.start)?;
        sample.SetSampleDuration(time.end - time.start)?;
        writer.WriteSample(stream, &sample)
    }
}

fn pair((high, low): (u32, u32)) -> u64 {
    u64::from(high) << 32 | u64::from(low)
}

fn dwords(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut chunk = id.to_vec();
    chunk.extend((data.len() as u32).to_le_bytes());
    chunk.extend(data);
    chunk.resize(chunk.len().next_multiple_of(2), 0);
    chunk
}

fn list(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
    chunk(b"LIST", &[id.as_slice(), data].concat())
}
