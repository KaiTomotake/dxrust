//! 残響の設定。

use crate::Error;

/// 残響の種類です。DxLibの`DX_REVERB_PRESET_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ReverbPreset {
    /// 残響なし。
    #[default]
    Default,
    /// 一般的な空間。
    Generic,
    /// 壁がクッションの部屋。
    PaddedCell,
    /// 部屋。
    Room,
    /// 浴室。
    Bathroom,
    /// 居間。
    LivingRoom,
    /// 石の部屋。
    StoneRoom,
    /// 講堂。
    Auditorium,
    /// コンサートホール。
    ConcertHall,
    /// 洞穴。
    Cave,
    /// 競技場。
    Arena,
    /// 格納庫。
    Hangar,
    /// カーペットを敷いた廊下。
    CarpetedHallway,
    /// 廊下。
    Hallway,
    /// 石の廊下。
    StoneCorridor,
    /// 裏通り。
    Alley,
    /// 森。
    Forest,
    /// 都市。
    City,
    /// 山。
    Mountains,
    /// 採石場。
    Quarry,
    /// 平原。
    Plain,
    /// 駐車場。
    ParkingLot,
    /// 下水管。
    SewerPipe,
    /// 水中。
    Underwater,
    /// 小さい部屋。
    SmallRoom,
    /// 中くらいの部屋。
    MediumRoom,
    /// 大きい部屋。
    LargeRoom,
    /// 中くらいのホール。
    MediumHall,
    /// 大きいホール。
    LargeHall,
    /// 鉄板で作る残響。
    Plate,
}

/// 残響の種類ごとの値。I3DL2の規格の単位で表す。
struct I3dl2 {
    /// 全体の音量(100分の1デシベル)。
    room: f64,
    /// 高い音の音量(100分の1デシベル)。
    room_hf: f64,
    /// 減衰する時間(秒)。
    decay_time: f32,
    /// 高い音が減衰する時間の倍率。
    decay_hf_ratio: f32,
    /// 初期反射の音量(100分の1デシベル)。
    reflections: f64,
    /// 初期反射までの時間(ミリ秒)。
    reflections_delay: u32,
    /// 後部残響の音量(100分の1デシベル)。
    reverb: f64,
    /// 初期反射から後部残響までの時間(ミリ秒)。
    reverb_delay: u8,
    diffusion: f64,
    density: f64,
}

impl ReverbPreset {
    fn i3dl2(self) -> I3dl2 {
        #[rustfmt::skip]
        let values = match self {
            Self::Default =>         (-10000,     0,  1.00, 0.50, -10000,  20, -10000,  40, 100, 100),
            Self::Generic =>         ( -1000,  -100,  1.49, 0.83,  -2602,   7,    200,  11, 100, 100),
            Self::PaddedCell =>      ( -1000, -6000,  0.17, 0.10,  -1204,   1,    207,   2, 100, 100),
            Self::Room =>            ( -1000,  -454,  0.40, 0.83,  -1646,   2,     53,   3, 100, 100),
            Self::Bathroom =>        ( -1000, -1200,  1.49, 0.54,   -370,   7,   1030,  11, 100,  60),
            Self::LivingRoom =>      ( -1000, -6000,  0.50, 0.10,  -1376,   3,  -1104,   4, 100, 100),
            Self::StoneRoom =>       ( -1000,  -300,  2.31, 0.64,   -711,  12,     83,  17, 100, 100),
            Self::Auditorium =>      ( -1000,  -476,  4.32, 0.59,   -789,  20,   -289,  30, 100, 100),
            Self::ConcertHall =>     ( -1000,  -500,  3.92, 0.70,  -1230,  20,     -2,  29, 100, 100),
            Self::Cave =>            ( -1000,     0,  2.91, 1.30,   -602,  15,   -302,  22, 100, 100),
            Self::Arena =>           ( -1000,  -698,  7.24, 0.33,  -1166,  20,     16,  30, 100, 100),
            Self::Hangar =>          ( -1000, -1000, 10.05, 0.23,   -602,  20,    198,  30, 100, 100),
            Self::CarpetedHallway => ( -1000, -4000,  0.30, 0.10,  -1831,   2,  -1630,  30, 100, 100),
            Self::Hallway =>         ( -1000,  -300,  1.49, 0.59,  -1219,   7,    441,  11, 100, 100),
            Self::StoneCorridor =>   ( -1000,  -237,  2.70, 0.79,  -1214,  13,    395,  20, 100, 100),
            Self::Alley =>           ( -1000,  -270,  1.49, 0.86,  -1204,   7,     -4,  11, 100, 100),
            Self::Forest =>          ( -1000, -3300,  1.49, 0.54,  -2560, 162,   -613,  88,  79, 100),
            Self::City =>            ( -1000,  -800,  1.49, 0.67,  -2273,   7,  -2217,  11,  50, 100),
            Self::Mountains =>       ( -1000, -2500,  1.49, 0.21,  -2780, 300,  -2014, 100,  27, 100),
            Self::Quarry =>          ( -1000, -1000,  1.49, 0.83, -10000,  61,    500,  25, 100, 100),
            Self::Plain =>           ( -1000, -2000,  1.49, 0.50,  -2466, 179,  -2514, 100,  21, 100),
            Self::ParkingLot =>      ( -1000,     0,  1.65, 1.50,  -1363,   8,  -1153,  12, 100, 100),
            Self::SewerPipe =>       ( -1000, -1000,  2.81, 0.14,    429,  14,    648,  21,  80,  60),
            Self::Underwater =>      ( -1000, -4000,  1.49, 0.10,   -449,   7,   1700,  11, 100, 100),
            Self::SmallRoom =>       ( -1000,  -600,  1.10, 0.83,   -400,   5,    500,  10, 100, 100),
            Self::MediumRoom =>      ( -1000,  -600,  1.30, 0.83,  -1000,  10,   -200,  20, 100, 100),
            Self::LargeRoom =>       ( -1000,  -600,  1.50, 0.83,  -1600,  20,  -1000,  40, 100, 100),
            Self::MediumHall =>      ( -1000,  -600,  1.80, 0.70,  -1300,  15,   -800,  30, 100, 100),
            Self::LargeHall =>       ( -1000,  -600,  1.80, 0.70,  -2000,  30,  -1400,  60, 100, 100),
            Self::Plate =>           ( -1000,  -200,  1.30, 0.90,      0,   2,      0,  10, 100,  75),
        };
        I3dl2 {
            room: values.0.into(),
            room_hf: values.1.into(),
            decay_time: values.2,
            decay_hf_ratio: values.3,
            reflections: values.4.into(),
            reflections_delay: values.5,
            reverb: values.6.into(),
            reverb_delay: values.7,
            diffusion: values.8.into(),
            density: values.9.into(),
        }
    }
}

/// 3D音響の残響の設定です。DxLibの`SOUND3D_REVERB_PARAM`に当たります。
///
/// 普段は[`ReverbPreset`]から作ります。既定値は[`ReverbPreset::Default`]の値で、残響は聞こえません。
///
/// ```
/// use dxrust_core::{ReverbPreset, SoundReverbParam};
///
/// // コンサートホールの残響を、短くする。
/// let param = SoundReverbParam {
///     decay_time: 2.0,
///     ..ReverbPreset::ConcertHall.into()
/// };
/// ```
#[doc(alias = "SOUND3D_REVERB_PARAM")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SoundReverbParam {
    /// 残響に送った音のうち、残響にする割合(0から100まで)。残りは、そのまま鳴らします。
    pub wet_dry_mix: f32,
    /// 直接聞こえる音から初期反射までの時間(0から300ミリ秒まで)。
    pub reflections_delay: u32,
    /// 初期反射から後部残響までの時間(0から85ミリ秒まで)。
    pub reverb_delay: u8,
    /// 左の初期反射までの遠さ(0から30まで)。大きいほど、初期反射が小さくなります。
    pub position_left: u8,
    /// 右の初期反射までの遠さ(0から30まで)。
    pub position_right: u8,
    /// 左の後部残響の強さ(0から30まで)。大きいほど、後部残響が大きくなります。
    pub position_matrix_left: u8,
    /// 右の後部残響の強さ(0から30まで)。
    pub position_matrix_right: u8,
    /// 初期反射の拡散(0から15まで)。小さいと硬く平らな壁、大きいと音を散らす壁になります。
    pub early_diffusion: u8,
    /// 後部残響の拡散(0から15まで)。
    pub late_diffusion: u8,
    /// 低い音が減衰する時間(0から12まで)。8で1kHzと同じになり、大きいほど長くなります。
    pub low_eq_gain: u8,
    /// `low_eq_gain`を使う高さの上限(0から9まで)。`50 * (low_eq_cutoff + 1)`Hzです。
    pub low_eq_cutoff: u8,
    /// 高い音が減衰する時間(0から8まで)。8で1kHzと同じになり、小さいほど短くなります。
    pub high_eq_gain: u8,
    /// `high_eq_gain`を使う高さの下限(0から14まで)。`1000 + 500 * high_eq_cutoff`Hzです。
    pub high_eq_cutoff: u8,
    /// 残響の高い音を小さくするフィルターの、基準の周波数(20から20000Hzまで)。
    pub room_filter_freq: f32,
    /// 残響全体の音量(-100から0デシベルまで)。
    pub room_filter_main: f32,
    /// `room_filter_freq`の高さの音を、低い音に比べて小さくする量(-100から0デシベルまで)。
    pub room_filter_hf: f32,
    /// 初期反射の音量(-100から20デシベルまで)。
    pub reflections_gain: f32,
    /// 後部残響の音量(-100から20デシベルまで)。
    pub reverb_gain: f32,
    /// 1kHzの音が60デシベル減衰するまでの時間(0.1秒以上)。
    pub decay_time: f32,
    /// 後部残響の密度(0から100まで)。小さいほど、こもった音になります。
    pub density: f32,
    /// 部屋の大きさ(1から100フィートまで)。
    pub room_size: f32,
}

impl Default for SoundReverbParam {
    fn default() -> Self {
        ReverbPreset::default().into()
    }
}

impl From<ReverbPreset> for SoundReverbParam {
    fn from(preset: ReverbPreset) -> Self {
        // 原典の`D_ReverbConvertI3DL2ToNative`と同じ変換。
        let values = preset.i3dl2();
        let ratio = values.decay_hf_ratio;
        // 減衰する時間が短いほうの、`low_eq_gain`か`high_eq_gain`の値。8を1倍とし、原典と同じく端数を捨てる。
        let gain = 8 - (4.0 * f64::from(ratio).log10().abs()).min(8.0) as u8;
        let (low_eq_gain, high_eq_gain, decay_time) = if ratio >= 1.0 {
            (gain, 8, values.decay_time * ratio)
        } else {
            (8, gain, values.decay_time)
        };
        let diffusion = (15.0 * values.diffusion / 100.0) as u8;
        Self {
            wet_dry_mix: 100.0,
            reflections_delay: values.reflections_delay.clamp(1, 299),
            reverb_delay: values.reverb_delay.min(84),
            position_left: DEFAULT_POSITION,
            position_right: DEFAULT_POSITION,
            position_matrix_left: DEFAULT_POSITION_MATRIX,
            position_matrix_right: DEFAULT_POSITION_MATRIX,
            early_diffusion: diffusion,
            late_diffusion: diffusion,
            low_eq_gain,
            low_eq_cutoff: 4,
            high_eq_gain,
            high_eq_cutoff: 6,
            room_filter_freq: 5000.0,
            room_filter_main: (values.room / 100.0) as f32,
            room_filter_hf: (values.room_hf / 100.0) as f32,
            reflections_gain: (values.reflections / 100.0) as f32,
            reverb_gain: (values.reverb / 100.0) as f32,
            decay_time,
            density: values.density as f32,
            room_size: 100.0,
        }
    }
}

pub(super) const DEFAULT_POSITION: u8 = 6;
pub(super) const DEFAULT_POSITION_MATRIX: u8 = 27;
pub(super) const MAX_REFLECTIONS_DELAY: u32 = 300;
pub(super) const MAX_REVERB_DELAY: u8 = 85;

/// 計算に使う、減衰する時間の上限(秒)。これより長い値は、聞いて区別できない。
pub(super) const MAX_DECAY_TIME: f64 = 1000.0;

impl SoundReverbParam {
    /// すべての値が、説明にある範囲にあるかを確かめます。
    ///
    /// # Errors
    ///
    /// 範囲にない値があるときは[`Error::InvalidArgument`]。
    pub fn validate(&self) -> Result<(), Error> {
        let values: [(&'static str, f64, f64, f64); 21] = [
            ("wet_dry_mix", self.wet_dry_mix.into(), 0.0, 100.0),
            (
                "reflections_delay",
                self.reflections_delay.into(),
                0.0,
                MAX_REFLECTIONS_DELAY.into(),
            ),
            (
                "reverb_delay",
                self.reverb_delay.into(),
                0.0,
                MAX_REVERB_DELAY.into(),
            ),
            ("position_left", self.position_left.into(), 0.0, 30.0),
            ("position_right", self.position_right.into(), 0.0, 30.0),
            (
                "position_matrix_left",
                self.position_matrix_left.into(),
                0.0,
                30.0,
            ),
            (
                "position_matrix_right",
                self.position_matrix_right.into(),
                0.0,
                30.0,
            ),
            ("early_diffusion", self.early_diffusion.into(), 0.0, 15.0),
            ("late_diffusion", self.late_diffusion.into(), 0.0, 15.0),
            ("low_eq_gain", self.low_eq_gain.into(), 0.0, 12.0),
            ("low_eq_cutoff", self.low_eq_cutoff.into(), 0.0, 9.0),
            ("high_eq_gain", self.high_eq_gain.into(), 0.0, 8.0),
            ("high_eq_cutoff", self.high_eq_cutoff.into(), 0.0, 14.0),
            (
                "room_filter_freq",
                self.room_filter_freq.into(),
                20.0,
                20000.0,
            ),
            (
                "room_filter_main",
                self.room_filter_main.into(),
                -100.0,
                0.0,
            ),
            ("room_filter_hf", self.room_filter_hf.into(), -100.0, 0.0),
            (
                "reflections_gain",
                self.reflections_gain.into(),
                -100.0,
                20.0,
            ),
            ("reverb_gain", self.reverb_gain.into(), -100.0, 20.0),
            // `f32`の0.1は、`f64`の0.1よりわずかに大きい。
            ("decay_time", self.decay_time.into(), 0.1, f32::MAX.into()),
            ("density", self.density.into(), 0.0, 100.0),
            ("room_size", self.room_size.into(), 1.0, 100.0),
        ];
        for (name, value, min, max) in values {
            if !(min..=max).contains(&value) {
                return Err(Error::invalid_argument(
                    name,
                    "`SoundReverbParam`の説明にある範囲にしてください",
                ));
            }
        }
        Ok(())
    }

    /// 何も鳴らさない設定か。音量の下限は、無音とみなす。
    pub(super) fn is_silent(&self) -> bool {
        self.wet_dry_mix == 100.0
            && (self.room_filter_main <= -100.0
                || (self.reflections_gain <= -100.0 && self.reverb_gain <= -100.0))
    }
}
