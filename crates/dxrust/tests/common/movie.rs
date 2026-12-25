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

/// 試験用の動画の音声。
#[derive(Clone, Copy)]
pub struct Sound {
    pub samples_per_sec: u32,
    pub channels: u16,
    /// 標本1つのビット数。16、24、32なら整数、64なら浮動小数点数で記録する。圧縮した動画では16だけを使える。
    pub bits: u16,
    /// チャンネルの配置。指定すると、`WAVEFORMATEXTENSIBLE`で記録する。
    pub channel_mask: Option<u32>,
    /// 長さ(標本の組の数)。`None`なら、映像の長さに合わせる。
    pub len: Option<u32>,
    /// 位置とチャンネルの番号から、標本を返す。
    pub sample: fn(u32, u16) -> i16,
}

impl Sound {
    fn block_align(&self) -> u16 {
        self.channels * (self.bits / 8)
    }

    fn byte_rate(&self) -> u32 {
        self.samples_per_sec * u32::from(self.block_align())
    }

    fn bytes(&self, range: std::ops::Range<u32>) -> Vec<u8> {
        range
            .flat_map(|position| (0..self.channels).map(move |channel| (position, channel)))
            .flat_map(|(position, channel)| {
                let sample = (self.sample)(position, channel);
                match self.bits {
                    16 => sample.to_le_bytes().to_vec(),
                    24 => (i32::from(sample) << 8).to_le_bytes()[..3].to_vec(),
                    32 => (i32::from(sample) << 16).to_le_bytes().to_vec(),
                    64 => (f64::from(sample) / 32768.0).to_le_bytes().to_vec(),
                    bits => unimplemented!("{bits}"),
                }
            })
            .collect()
    }

    /// `WAVEFORMATEX`か`WAVEFORMATEXTENSIBLE`。
    fn format(&self) -> Vec<u8> {
        let tag = if self.channel_mask.is_some() {
            0xFFFE
        } else if self.bits == 64 {
            // WAVE_FORMAT_IEEE_FLOAT
            3
        } else {
            1
        };
        let mut format = [tag, self.channels].map(u16::to_le_bytes).concat();
        format.extend(dwords(&[self.samples_per_sec, self.byte_rate()]));
        format.extend(
            [self.block_align(), self.bits]
                .map(u16::to_le_bytes)
                .concat(),
        );
        match self.channel_mask {
            None => format.extend([0; 2]),
            Some(mask) => {
                format.extend([22_u16, self.bits].map(u16::to_le_bytes).concat());
                format.extend(mask.to_le_bytes());
                // KSDATAFORMAT_SUBTYPE_PCM
                format.extend([
                    1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71,
                ]);
            }
        }
        format
    }
}

/// 試験用の動画の内容。
pub struct Source {
    pub size: (u32, u32),
    /// 1秒当たりのフレームの数を表す分数。
    pub rate: (u32, u32),
    pub frame_num: u32,
    /// フレームの番号と座標から、画素(赤、緑、青、アルファ)を返す。
    pub pixel: fn(u32, u32, u32) -> [u8; 4],
    pub sound: Option<Sound>,
}

impl Source {
    /// 音声の標本の組の数。
    fn sound_len(&self, sound: &Sound) -> u32 {
        sound.len.unwrap_or_else(|| {
            let samples = u64::from(self.frame_num)
                * u64::from(self.rate.1)
                * u64::from(sound.samples_per_sec);
            (samples / u64::from(self.rate.0)) as u32
        })
    }

    /// `frame`のフレームと一緒に記録する、音声の範囲。全体を、フレームの数で等分する。
    fn sound_range(&self, sound: &Sound, frame: u32) -> std::ops::Range<u32> {
        let len = u64::from(self.sound_len(sound));
        let position = |frame: u32| (len * u64::from(frame) / u64::from(self.frame_num)) as u32;
        position(frame)..position(frame + 1)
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

        if let Some(sound) = &self.sound {
            let block_align = u32::from(sound.block_align());
            let mut header = b"auds".to_vec();
            header.extend(dwords(&[
                0,
                0,
                0,
                0,
                block_align,
                sound.byte_rate(),
                0,
                self.sound_len(sound),
                sound.byte_rate(),
                u32::MAX,
                block_align,
                0,
                0,
            ]));
            headers.extend(list(
                b"strl",
                &[chunk(b"strh", &header), chunk(b"strf", &sound.format())].concat(),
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
            if let Some(sound) = &self.sound {
                add(b"01wb", &sound.bytes(self.sound_range(sound, frame)));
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
        with_media_foundation(|| self.write_samples(path))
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

            let sound = match &self.sound {
                Some(sound) => Some((sound, add_sound_stream(&writer, sound)?)),
                None => None,
            };
            writer.BeginWriting()?;
            let time = |frame: u32| {
                (u64::from(frame) * u64::from(self.rate.1) * 10_000_000 / u64::from(self.rate.0))
                    as i64
            };
            for frame in 0..self.frame_num {
                write_sample(
                    &writer,
                    video_stream,
                    &self.bottom_up(frame, 4),
                    time(frame)..time(frame + 1),
                )?;
                if let Some((sound, stream)) = sound {
                    let range = self.sound_range(sound, frame);
                    let time = |position: u32| {
                        (u64::from(position) * 10_000_000 / u64::from(sound.samples_per_sec)) as i64
                    };
                    let time = time(range.start)..time(range.end);
                    write_sample(&writer, stream, &sound.bytes(range), time)?;
                }
            }
            writer.Finalize()
        }
    }
}

/// Media Foundationを使える状態で、`action`を呼ぶ。`action`が作ったオブジェクトは、戻るまでに解放する。
pub(super) fn with_media_foundation<T: Send>(
    action: impl FnOnce() -> Result<T> + Send,
) -> Result<T> {
    let run = || {
        // SAFETY: 成功したときだけ、同じスレッドで1回終了する。
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        // SAFETY: 同上。
        let result = unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.and_then(|()| {
            let result = action();
            // SAFETY: `action`が作ったオブジェクトは、すべて解放されている。
            unsafe { MFShutdown() }.and(result)
        });
        // SAFETY: 同上。
        unsafe { CoUninitialize() };
        result
    };
    // `Dx`は、呼んだスレッドでCOMを別の方式に初期化しているので、別のスレッドで呼ぶ。
    std::thread::scope(|scope| scope.spawn(run).join().unwrap())
}

/// # Safety
///
/// Media Foundationを使える状態で呼ぶ。
unsafe fn add_sound_stream(writer: &IMFSinkWriter, sound: &Sound) -> Result<u32> {
    // SAFETY: 渡す参照は有効である。
    unsafe {
        let media_type = |subtype: &GUID, block_align: u32| -> Result<IMFMediaType> {
            let media_type = MFCreateMediaType()?;
            media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            media_type.SetGUID(&MF_MT_SUBTYPE, subtype)?;
            media_type.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            media_type.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, sound.samples_per_sec)?;
            media_type.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, sound.channels.into())?;
            media_type.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, block_align)?;
            Ok(media_type)
        };
        let output = media_type(&MFAudioFormat_AAC, 1)?;
        output.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 20000)?;
        let stream = writer.AddStream(&output)?;
        let input = media_type(&MFAudioFormat_PCM, sound.block_align().into())?;
        input.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, sound.byte_rate())?;
        writer.SetInputMediaType(stream, &input, None)?;
        Ok(stream)
    }
}

/// # Safety
///
/// Media Foundationを使える状態で呼ぶ。`time`の単位は100ナノ秒とする。
pub(super) unsafe fn write_sample(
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
