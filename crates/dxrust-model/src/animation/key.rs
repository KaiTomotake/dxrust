//! アニメーションのキー。

use dxrust_core::math::{Matrix, MatrixD, Quaternion, QuaternionD, Vector};

use crate::{AnimKeySet, AnimKeys, AnimTimes, ModelData};

/// 補間しないとみなす、キーの間隔の上限。原典と同じ値。
const MIN_UNIT_TIME: f32 = 0.000_000_1;

/// アニメーションのキーの値の形式です。DxLibの`MV1_ANIMKEY_TYPE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AnimKeyType {
    /// 1つの値。
    #[doc(alias = "MV1_ANIMKEY_TYPE_LINEAR")]
    Linear,
    /// 次のキーの時刻まで変わらない、1つの値。
    #[doc(alias = "MV1_ANIMKEY_TYPE_FLAT")]
    Flat,
    /// ベクトル。
    #[doc(alias = "MV1_ANIMKEY_TYPE_VECTOR")]
    Vector,
    /// Xファイルの向きのクォータニオン。ほかのクォータニオンとは逆の向きに回転します。
    #[doc(alias = "MV1_ANIMKEY_TYPE_QUATERNION_X")]
    QuaternionX,
    /// VMDファイルの向きのクォータニオン。[`Quaternion`]と同じ向きに回転します。
    #[doc(alias = "MV1_ANIMKEY_TYPE_QUATERNION_VMD")]
    QuaternionVmd,
    /// 行列。
    #[doc(alias = "MV1_ANIMKEY_TYPE_MATRIX4X4C")]
    Matrix4x4,
}

/// アニメーションのキーの時刻の形式です。DxLibの`MV1_ANIMKEY_TIME_TYPE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnimKeyTimeType {
    /// 一定の間隔。
    #[doc(alias = "MV1_ANIMKEY_TIME_TYPE_ONE")]
    Unit,
    /// キーごとの時刻。
    #[doc(alias = "MV1_ANIMKEY_TIME_TYPE_KEY")]
    Keys,
}

/// アニメーションの1つのキーの値です。
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum AnimKey {
    /// 1つの値。
    Linear(f32),
    /// 次のキーの時刻まで変わらない、1つの値。
    Flat(f32),
    /// ベクトル。
    Vector(Vector),
    /// クォータニオン。回転の向きは、[`AnimKeyType`]で決まります。
    Quaternion(Quaternion),
    /// 行列。
    Matrix(Matrix),
}

impl AnimKeys {
    /// キーの値の形式を返します。
    pub const fn key_type(&self) -> AnimKeyType {
        match self {
            Self::Linear(_) => AnimKeyType::Linear,
            Self::Flat(_) => AnimKeyType::Flat,
            Self::Vector(_) => AnimKeyType::Vector,
            Self::QuaternionX(_) => AnimKeyType::QuaternionX,
            Self::QuaternionVmd(_) => AnimKeyType::QuaternionVmd,
            Self::Matrix4x4(_) => AnimKeyType::Matrix4x4,
        }
    }
}

impl AnimTimes {
    /// キーの時刻の形式を返します。
    pub const fn time_type(&self) -> AnimKeyTimeType {
        match self {
            Self::Unit { .. } => AnimKeyTimeType::Unit,
            Self::Keys(_) => AnimKeyTimeType::Keys,
        }
    }
}

/// 時刻の前後のキーです。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct KeySpan {
    /// 時刻以前の最後のキー。
    pub now: usize,
    /// 補間する次のキー。`now`が最後のキーか、値の変わらないキーなら、`now`と同じ。
    pub next: usize,
    /// `now`から`next`までのうち、時刻が進んだ割合。0から1。
    pub rate: f64,
}

impl AnimKeySet {
    /// `time`以前の最後のキーの番号を返します。
    ///
    /// 最初のキーより前の時刻なら0を、キーがなければ`None`を返します。
    pub fn key_index(&self, time: f32) -> Option<usize> {
        self.span(time).map(|span| span.now)
    }

    /// `time`の前後のキーを返す。キーがなければ`None`。
    ///
    /// 壊れたファイルの、昇順でない時刻や非数でも、番号と割合は範囲の中になる。
    pub(super) fn span(&self, time: f32) -> Option<KeySpan> {
        let last = self.keys.len().checked_sub(1)?;
        let now = match &self.times {
            AnimTimes::Keys(times) => times.partition_point(|&key| key <= time).saturating_sub(1),
            // キーが同じ時刻に重なるか、逆順に並んでいるので、最初のキーを使う。
            AnimTimes::Unit { unit, .. } if *unit < MIN_UNIT_TIME || unit.is_nan() => {
                return Some(KeySpan {
                    now: 0,
                    next: 0,
                    rate: 0.0,
                });
            }
            &AnimTimes::Unit { start, unit } => {
                let position = (f64::from(time) - f64::from(start)) / f64::from(unit);
                // 負の数と非数は0になる。
                let index = (position as usize).min(last);
                // 割り算の丸めで隣のキーになっても、`time`メソッドが返す時刻と合わせる。
                let is_reached =
                    |index: usize| self.time(index).is_some_and(|key_time| key_time <= time);
                if is_reached(index + 1) {
                    index + 1
                } else if index > 0 && !is_reached(index) {
                    index - 1
                } else {
                    index
                }
            }
        }
        .min(last);
        // 値の変わらないキーは、次のキーと補間しない。
        let next = match self.keys {
            AnimKeys::Flat(_) => now,
            _ => (now + 1).min(last),
        };
        let key_time = |index| self.time(index).map_or(f64::NAN, f64::from);
        let rate = (f64::from(time) - key_time(now)) / (key_time(next) - key_time(now));
        Some(KeySpan {
            now,
            next,
            rate: if next != now && rate.is_finite() {
                rate.clamp(0.0, 1.0)
            } else {
                0.0
            },
        })
    }

    /// `index`番目のキーの値を返します。
    pub fn key(&self, index: usize) -> Option<AnimKey> {
        match &self.keys {
            AnimKeys::Linear(keys) => keys.get(index).copied().map(AnimKey::Linear),
            AnimKeys::Flat(keys) => keys.get(index).copied().map(AnimKey::Flat),
            AnimKeys::Vector(keys) => keys.get(index).copied().map(AnimKey::Vector),
            AnimKeys::QuaternionX(keys) | AnimKeys::QuaternionVmd(keys) => {
                keys.get(index).copied().map(AnimKey::Quaternion)
            }
            AnimKeys::Matrix4x4(keys) => keys.get(index).copied().map(AnimKey::Matrix),
        }
    }

    /// `time`の値を、前後のキーを補間して返します。
    ///
    /// クォータニオンは球面線形補間、[`AnimKeys::Flat`]は補間なし、ほかは線形補間です。最初のキーより前と最後のキーより後では、それぞれのキーの値になります。
    /// キーがなければ`None`を返します。
    pub fn key_from_time(&self, time: f32) -> Option<AnimKey> {
        let KeySpan { now, next, rate } = self.span(time)?;
        Some(match &self.keys {
            AnimKeys::Linear(keys) => AnimKey::Linear(lerp_f32(keys[now], keys[next], rate)),
            AnimKeys::Flat(keys) => AnimKey::Flat(keys[now]),
            AnimKeys::Vector(keys) => {
                let (now, next) = (keys[now], keys[next]);
                AnimKey::Vector(Vector::new(
                    lerp_f32(now.x, next.x, rate),
                    lerp_f32(now.y, next.y, rate),
                    lerp_f32(now.z, next.z, rate),
                ))
            }
            AnimKeys::QuaternionX(keys) | AnimKeys::QuaternionVmd(keys) => {
                AnimKey::Quaternion(slerp(keys[now], keys[next], rate).to_f32())
            }
            AnimKeys::Matrix4x4(keys) => {
                AnimKey::Matrix(lerp_matrix(&keys[now].into(), &keys[next].into(), rate).to_f32())
            }
        })
    }
}

/// モデル全体での番号から、キーの集まりを引く表です。
///
/// 番号は、アニメーションの順、その中の動かすフレームの順に続きます。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimKeySetTable {
    /// 動かすフレームごとの、アニメーションの番号と、その中での番号。
    anims: Vec<(usize, usize)>,
    /// `anims`と同じ順の、最初のキーの集まりの番号。
    first_key_sets: Vec<usize>,
    /// アニメーションごとの、`anims`の最初の番号。
    first_anims: Vec<usize>,
    key_set_num: usize,
}

impl AnimKeySetTable {
    /// `model`の表を作ります。
    pub fn new(model: &ModelData) -> Self {
        let mut table = Self {
            anims: Vec::new(),
            first_key_sets: Vec::new(),
            first_anims: Vec::new(),
            key_set_num: 0,
        };
        for (set_index, set) in model.anim_sets.iter().enumerate() {
            table.first_anims.push(table.anims.len());
            for (target, anim) in set.anims.iter().enumerate() {
                table.anims.push((set_index, target));
                table.first_key_sets.push(table.key_set_num);
                table.key_set_num += anim.key_sets.len();
            }
        }
        table
    }

    /// すべてのアニメーションの、キーの集まりの数を返します。
    pub const fn key_set_num(&self) -> usize {
        self.key_set_num
    }

    /// モデル全体での番号が`index`の、キーの集まりを返します。
    ///
    /// # Panics
    ///
    /// `model`が、[`Self::new`]に渡したものと違うとき。
    pub fn key_set<'a>(&self, model: &'a ModelData, index: usize) -> Option<&'a AnimKeySet> {
        if index >= self.key_set_num {
            return None;
        }
        // キーのない動きは、次の動きと最初の番号が同じなので、最後のものを選ぶ。
        let position = self.first_key_sets.partition_point(|&first| first <= index) - 1;
        let (set_index, target) = self.anims[position];
        let anim = &model.anim_sets[set_index].anims[target];
        anim.key_sets.get(index - self.first_key_sets[position])
    }

    /// `anim_index`番目のアニメーションの、`target`番目に動かすフレームの最初のキーの集まりの、モデル全体での番号を返します。
    ///
    /// # Panics
    ///
    /// 番号の表すものがないとき。
    pub fn first_key_set(&self, anim_index: usize, target: usize) -> usize {
        self.first_key_sets[self.first_anims[anim_index] + target]
    }
}

impl ModelData {
    /// `anim_index`番目のアニメーションの名前を変えます。
    ///
    /// # Panics
    ///
    /// `anim_index`番目のアニメーションがないとき。
    pub fn set_anim_name(&mut self, anim_index: usize, name: String) {
        self.anim_sets[anim_index].name = name;
    }
}

pub(super) fn lerp(now: f64, next: f64, rate: f64) -> f64 {
    if rate == 0.0 {
        // 次の値が有限でなくても、今の値を変えない。
        return now;
    }
    now + (next - now) * rate
}

fn lerp_f32(now: f32, next: f32, rate: f64) -> f32 {
    lerp(now.into(), next.into(), rate) as f32
}

pub(super) fn lerp_matrix(now: &MatrixD, next: &MatrixD, rate: f64) -> MatrixD {
    if rate == 0.0 {
        return *now;
    }
    *now * (1.0 - rate) + *next * rate
}

/// 球面線形補間。2つの回転を、近い側の向きで結ぶ。
pub(super) fn slerp(now: Quaternion, next: Quaternion, rate: f64) -> QuaternionD {
    let (now, next) = (QuaternionD::from(now), QuaternionD::from(next));
    let dot = now.x * next.x + now.y * next.y + now.z * next.z + now.w * next.w;
    // 符号を変えたクォータニオンは、同じ回転を表す。
    let sign = if dot < 0.0 { -1.0 } else { 1.0 };
    let angle = (dot * sign).min(1.0).acos();
    let sin = angle.sin();
    // 向きが同じなら、割り算ができない。
    if sin == 0.0 || rate == 0.0 {
        return now;
    }
    let now_weight = (angle * (1.0 - rate)).sin() / sin;
    let next_weight = (angle * rate).sin() / sin * sign;
    let blend = |now: f64, next: f64| now * now_weight + next * next_weight;
    QuaternionD::new(
        blend(now.x, next.x),
        blend(now.y, next.y),
        blend(now.z, next.z),
        blend(now.w, next.w),
    )
}
