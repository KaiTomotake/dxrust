//! 3D音響の、聞く側と音源の位置の関係から決まる値の計算。
//!
//! 距離による減衰、左右の振り分け、ドップラー効果の計算は、原典が使うX3DAudioに合わせる。

use std::f64::consts::{FRAC_PI_4, FRAC_PI_6, PI, TAU};

use crate::{Error, math::VectorD};

/// 音の速さ(メートル毎秒)。X3DAudioの既定値と同じ。
const SPEED_OF_SOUND: f64 = 343.5;

/// 音源との水平方向の距離がこれより近いと、左右の差を小さくする。原典と同じ。
const INNER_RADIUS: f64 = 2.0;

/// 音源の高さに応じて[`INNER_RADIUS`]を変える割合を決める角度。原典と同じ。
const INNER_RADIUS_ANGLE: f64 = FRAC_PI_4;

/// ドップラー効果で変わる周波数の倍率の範囲。XAudio2の範囲と同じ。
const DOPPLER_RANGE: (f64, f64) = (1.0 / 1024.0, 1024.0);

/// 3D音響の音源です。長さの単位はメートルです。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Emitter {
    pub(super) position: VectorD,
    /// 音が聞こえる距離。
    pub(super) radius: f64,
    /// 1秒間に進む距離。
    pub(super) velocity: VectorD,
}

impl Default for Emitter {
    fn default() -> Self {
        Self {
            position: VectorD::default(),
            radius: 14.0,
            velocity: VectorD::default(),
        }
    }
}

/// 次の再生だけに使う音源の設定。
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct NextEmitter {
    pub(super) position: Option<VectorD>,
    pub(super) radius: Option<f64>,
    pub(super) velocity: Option<VectorD>,
}

impl NextEmitter {
    /// `base`のうち、設定した値だけを置き換える。
    pub(super) fn apply_to(self, base: Emitter) -> Emitter {
        Emitter {
            position: self.position.unwrap_or(base.position),
            radius: self.radius.unwrap_or(base.radius),
            velocity: self.velocity.unwrap_or(base.velocity),
        }
    }
}

pub(super) fn check_vector(name: &'static str, vector: VectorD) -> Result<(), Error> {
    if vector.is_finite() {
        Ok(())
    } else {
        Err(Error::invalid_argument(name, "有限の値にしてください"))
    }
}

pub(super) fn check_radius(radius: f64) -> Result<(), Error> {
    if radius.is_finite() && radius > 0.0 {
        Ok(())
    } else {
        Err(Error::invalid_argument(
            "radius",
            "0より大きい有限の値にしてください",
        ))
    }
}

/// 3D音響で、音を聞く側(リスナー)の状態です。長さの単位はメートルです。
#[derive(Debug, Clone, PartialEq)]
pub struct SoundListener {
    position: VectorD,
    right: VectorD,
    up: VectorD,
    front: VectorD,
    velocity: VectorD,
    /// 正面から測った角度の範囲。全体の角度の半分。
    half_angles: [f64; 2],
    volumes: [f64; 2],
}

/// リスナーの正面の範囲の、残響に送る音の倍率。原典と同じ。範囲の外では1とする。
const INNER_REVERB: f64 = 0.708;

/// 音が届く端での、低域通過フィルターの係数。残響に送る音では、距離によらずこの値になる。X3DAudioの既定の曲線と同じ。
const FAR_LOW_PASS: f64 = 0.75;

/// リスナーの後ろの範囲で、低域通過フィルターの係数から引く値。原典と同じ。
///
/// `x3daudio.h`は、`X3DAUDIO_CONE`の`InnerLPF`と`OuterLPF`を、曲線の値から引く数(subtrahend)と説明している。
const OUTER_LOW_PASS: f64 = 0.25;

impl Default for SoundListener {
    /// 原点で、Z軸の正の向きを向いた状態にします。
    fn default() -> Self {
        Self {
            position: VectorD::default(),
            right: VectorD::new(1.0, 0.0, 0.0),
            up: VectorD::new(0.0, 1.0, 0.0),
            front: VectorD::new(0.0, 0.0, 1.0),
            velocity: VectorD::default(),
            half_angles: [PI * 5.0 / 12.0, PI * 11.0 / 12.0],
            volumes: [1.0, 0.75],
        }
    }
}

impl SoundListener {
    /// 位置と、正面にある点の位置と、上の向きを設定します。
    ///
    /// # Errors
    ///
    /// 有限でない値があるときと、向きが決まらないときは[`Error::InvalidArgument`]。設定は変えません。
    pub fn set_position(
        &mut self,
        position: VectorD,
        front_position: VectorD,
        up: VectorD,
    ) -> Result<(), Error> {
        check_vector("position", position)?;
        check_vector("front_position", front_position)?;
        check_vector("up", up)?;
        let front = (front_position - position)
            .normalize()
            .ok_or(Error::invalid_argument(
                "front_position",
                "positionと異なる位置にしてください",
            ))?;
        // 正規化した2つの外積がほとんど0なら、計算の誤差だけで向きが決まってしまう。
        let right = (up.normalize())
            .map(|up| up.cross(front))
            .filter(|right| right.size() > 1e-6)
            .and_then(VectorD::normalize)
            .ok_or(Error::invalid_argument(
                "up",
                "長さが0ではなく、正面の向きと平行ではない向きにしてください",
            ))?;
        self.position = position;
        self.right = right;
        self.up = front.cross(right);
        self.front = front;
        Ok(())
    }

    /// 1秒間に進む距離を設定します。
    ///
    /// # Errors
    ///
    /// 有限でない値があるときは[`Error::InvalidArgument`]。
    pub fn set_velocity(&mut self, velocity: VectorD) -> Result<(), Error> {
        check_vector("velocity", velocity)?;
        self.velocity = velocity;
        Ok(())
    }

    /// 音量の倍率が変わる範囲を、正面を中心とする全体の角度(ラジアン)で設定します。
    ///
    /// # Errors
    ///
    /// `0 <= inner <= outer <= 2π`でないときは[`Error::InvalidArgument`]。
    pub fn set_cone_angle(&mut self, inner: f64, outer: f64) -> Result<(), Error> {
        // `f32`のπの2倍は、`f64`の2πよりわずかに大きい。
        let max = f64::from(std::f32::consts::TAU);
        if !(0.0..=max).contains(&outer) {
            return Err(Error::invalid_argument(
                "outer_angle",
                "0から2πまでにしてください",
            ));
        }
        if !(0.0..=outer).contains(&inner) {
            return Err(Error::invalid_argument(
                "inner_angle",
                "0からouter_angleまでにしてください",
            ));
        }
        self.half_angles = [inner, outer].map(|angle| angle.min(TAU) / 2.0);
        Ok(())
    }

    /// 内側と外側の範囲の、音量の倍率を設定します。
    ///
    /// # Errors
    ///
    /// 0から2までにないときは[`Error::InvalidArgument`]。
    pub fn set_cone_volume(&mut self, inner: f64, outer: f64) -> Result<(), Error> {
        for (name, volume) in [("inner_volume", inner), ("outer_volume", outer)] {
            if !(0.0..=2.0).contains(&volume) {
                return Err(Error::invalid_argument(name, "0から2までにしてください"));
            }
        }
        self.volumes = [inner, outer];
        Ok(())
    }

    /// 正面から`angle`(ラジアン)の向きにある音が、外側の範囲にどれだけ近いかを、0から1までで返す。
    fn cone_ratio(&self, angle: f64) -> f64 {
        let [inner, outer] = self.half_angles;
        // どちらの角度も0なら、内側がないものとする。
        if angle <= inner && outer > 0.0 {
            0.0
        } else if angle >= outer {
            1.0
        } else {
            // X3DAudioと同じく、角度ではなく余弦で補間する。
            // `cos(inner) - cos(x)`を、`2 sin((x + inner) / 2) sin((x - inner) / 2)`に置き換えて比べる。引き算のままでは、
            // 範囲がごく狭いと0/0になる。
            let sum = ((angle + inner) / 2.0).sin() / ((outer + inner) / 2.0).sin();
            let difference = ((angle - inner) / 2.0).sin() / ((outer - inner) / 2.0).sin();
            (sum * difference).clamp(0.0, 1.0)
        }
    }
}

/// 音源の聞こえ方。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Hearing {
    /// 左右の音量の倍率。
    pub(super) gains: [f64; 2],
    /// 残響に送る音量の倍率。
    pub(super) reverb: f64,
    /// 直接聞こえる音の、低域通過フィルターの係数。1なら、そのまま通す。
    pub(super) low_pass: f64,
    /// 残響に送る音の、低域通過フィルターの係数。
    pub(super) reverb_low_pass: f64,
}

/// ドップラー効果による周波数の倍率を求める。
pub(super) fn doppler(listener: &SoundListener, emitter: &Emitter) -> f64 {
    let Some(direction) = (emitter.position - listener.position).normalize() else {
        return 1.0;
    };
    // それぞれが相手に近づく速さ。
    let [listener_speed, emitter_speed] = [listener.velocity, -emitter.velocity].map(|velocity| {
        velocity
            .dot(direction)
            .clamp(-SPEED_OF_SOUND, SPEED_OF_SOUND)
    });
    let ratio = (SPEED_OF_SOUND + listener_speed) / (SPEED_OF_SOUND - emitter_speed);
    // どちらも同じ向きに音の速さ以上で進むときは0/0になる。計算できないほど大きい速度でも、非数になることがある。
    if ratio.is_nan() {
        1.0
    } else {
        ratio.clamp(DOPPLER_RANGE.0, DOPPLER_RANGE.1)
    }
}

/// 音源の聞こえ方を求める。
pub(super) fn hear(listener: &SoundListener, emitter: &Emitter) -> Hearing {
    let offset = emitter.position - listener.position;
    let distance = offset.size();
    // 遠すぎて差を表せないときは、音が届かないものとする。非数を混ぜると、ほかの音まで消えてしまう。
    if distance.is_nan() || distance > f64::MAX / 2.0 {
        return Hearing {
            gains: [0.0; 2],
            reverb: 0.0,
            low_pass: FAR_LOW_PASS,
            reverb_low_pass: FAR_LOW_PASS,
        };
    }
    // 音が届く端までを1とする距離。
    let ratio = (distance / emitter.radius).min(1.0);
    let [right, up, front] =
        [listener.right, listener.up, listener.front].map(|axis| offset.dot(axis));

    let angle = right.hypot(up).atan2(front);
    let cone = listener.cone_ratio(angle);
    let lerp = |from: f64, to: f64, ratio: f64| from + (to - from) * ratio;

    let volume = (1.0 - ratio) * lerp(listener.volumes[0], listener.volumes[1], cone);
    let balance = side(right, up, front) / 2.0;
    let reverb_curve = if ratio < 0.75 {
        lerp(0.5, 1.0, ratio / 0.75)
    } else {
        lerp(1.0, 0.0, (ratio - 0.75) / 0.25)
    };
    let cone_low_pass = OUTER_LOW_PASS * cone;
    Hearing {
        gains: [volume * (0.5 - balance), volume * (0.5 + balance)],
        reverb: reverb_curve * lerp(INNER_REVERB, 1.0, cone),
        low_pass: lerp(1.0, FAR_LOW_PASS, ratio) - cone_low_pass,
        reverb_low_pass: FAR_LOW_PASS - cone_low_pass,
    }
}

/// 音源の左右への寄り方を、左端の-1から右端の1までで返す。前後の違いは問わない。
///
/// 引数は、リスナーから見た音源の位置。X3DAudioの計算は公開されていないので、出力に合う式を使う。
fn side(right: f64, up: f64, front: f64) -> f64 {
    let distance = right.hypot(front);
    if distance == 0.0 {
        return 0.0;
    }
    // 左右の差を小さくする範囲は、音源が高いほど広く、低いほど狭い。
    let radius = (INNER_RADIUS + up * INNER_RADIUS_ANGLE.sin()).max(0.0);
    let spread = (FRAC_PI_4 * (distance / radius).min(1.0)).tan();
    let near = (distance / (INNER_RADIUS / 2.0)).min(1.0);
    (right.atan2(front.abs()) / 2.0).tan() * spread * near
}

/// 低域通過フィルター。XAudio2の状態変数フィルターと同じ計算をする。
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct LowPass {
    low: f32,
    band: f32,
}

impl LowPass {
    /// 係数を、[`Self::process`]に渡す値に変換する。1なら1になり、そのまま通す。
    ///
    /// 遮断周波数は、およそサンプリング周波数の6分の1と係数の積になる。
    pub(super) fn frequency(coefficient: f64) -> f32 {
        (2.0 * (FRAC_PI_6 * coefficient.clamp(0.0, 1.0)).sin()) as f32
    }

    pub(super) fn process(&mut self, input: f32, frequency: f32) -> f32 {
        let high = input - self.low - self.band;
        self.band += frequency * high;
        self.low += frequency * self.band;
        self.low
    }
}

#[cfg(test)]
mod tests;
