//! アニメーションで動くフレームの行列。

use dxrust_core::math::{MatrixD, Quaternion, QuaternionD, RotationOrder, Vector, VectorD};

use super::key::{KeySpan, lerp, lerp_matrix, slerp};
use crate::{Anim, AnimKeySet, AnimKeys, AnimSet, AnimTarget, Frame};

/// 行列で補間する角度の差の境界。ちょうどの差を角度で補間するように、原典と同じ精度の値にする。
const STEEP_ANGLE: f64 = std::f32::consts::FRAC_PI_2 as f64;

/// 混ぜた回転の軸の向きが決まらないとみなす、軸の長さの上限。
///
/// 反対の向きを同じ割合で混ぜると長さは0になるが、`f32`の角度の誤差の分だけ残る。
const MIN_AXIS_SIZE: f64 = 0.000_001;

/// ある時刻の、フレームの位置、回転、拡大率です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FramePose {
    translation: VectorD,
    /// 平行移動と拡大を含まない行列。
    rotation: MatrixD,
    scale: VectorD,
    /// 行列のキーの値。位置、回転、拡大率に分けると失われる、軸の間の角度の変化を残す。
    matrix: Option<MatrixD>,
}

/// 1つの成分の、前後のキーの値と、補間の割合。
#[derive(Clone, Copy)]
struct Span {
    now: f64,
    next: f64,
    rate: f64,
    /// 補間した値に足す値。キーの差を丸めないように、前後の値には足さない。
    base: f64,
}

impl Span {
    const fn fixed(value: f64) -> Self {
        Self {
            now: value,
            next: value,
            rate: 0.0,
            base: 0.0,
        }
    }

    fn value(self) -> f64 {
        self.base + lerp(self.now, self.next, self.rate)
    }

    /// 前のキーでの値。
    fn now(self) -> f64 {
        self.base + self.now
    }

    /// 次のキーでの値。
    fn next(self) -> f64 {
        self.base + self.next
    }

    /// 時刻が近い方のキーでの値。
    fn nearest(self) -> f64 {
        if self.rate < 0.5 {
            self.now()
        } else {
            self.next()
        }
    }

    /// 値に`base`を足す。
    fn offset(self, base: f64) -> Self {
        Self {
            base: self.base + base,
            ..self
        }
    }
}

/// キーが動かす値。
#[derive(Clone, Copy)]
enum Part {
    Translate,
    Rotate,
    Scale,
}

/// `target`の表す値と、軸の番号を返す。3つの軸をまとめたものなら、軸は`None`。
const fn part(target: AnimTarget) -> Option<(Part, Option<usize>)> {
    Some(match target {
        AnimTarget::Translate => (Part::Translate, None),
        AnimTarget::TranslateX => (Part::Translate, Some(0)),
        AnimTarget::TranslateY => (Part::Translate, Some(1)),
        AnimTarget::TranslateZ => (Part::Translate, Some(2)),
        AnimTarget::Rotate => (Part::Rotate, None),
        AnimTarget::RotateX => (Part::Rotate, Some(0)),
        AnimTarget::RotateY => (Part::Rotate, Some(1)),
        AnimTarget::RotateZ => (Part::Rotate, Some(2)),
        AnimTarget::Scale => (Part::Scale, None),
        AnimTarget::ScaleX => (Part::Scale, Some(0)),
        AnimTarget::ScaleY => (Part::Scale, Some(1)),
        AnimTarget::ScaleZ => (Part::Scale, Some(2)),
        AnimTarget::Matrix | AnimTarget::Shape(_) | AnimTarget::Other => return None,
    })
}

/// クォータニオンのキー。
#[derive(Clone, Copy)]
struct QuaternionSpan {
    now: Quaternion,
    next: Quaternion,
    rate: f64,
    /// Xファイルの向きか。
    is_x: bool,
}

/// 各軸の回転のキー。
struct EulerSpan {
    axes: [Span; 3],
    /// 3つの軸をまとめた1つのキーか。
    is_vector: bool,
}

/// ある時刻の、1つのフレームの動きのキーの値。
///
/// 動かすフレームの初期状態によらないので、同じ動きに対応する複数のフレームで使える。
pub(crate) struct AnimValues {
    rotate_order: RotationOrder,
    /// 初期状態に足すか。
    is_add: bool,
    is_matrix_blend: bool,
    /// 軸ごとの値。キーがなければ`None`。
    translation: [Option<f64>; 3],
    scale: [Option<f64>; 3],
    rotation: [Option<Span>; 3],
    /// 角度のキーが、3つの軸をまとめたものか。
    is_vector: bool,
    quaternion: Option<QuaternionSpan>,
    matrix: Option<MatrixD>,
}

impl AnimValues {
    /// `anim`は、`set`が持つ、1つのフレームの動き。
    pub(crate) fn new(set: &AnimSet, anim: &Anim, time: f32) -> Self {
        let mut values = Self {
            rotate_order: anim.rotate_order,
            is_add: set.is_add,
            is_matrix_blend: set.is_matrix_linear_blend,
            translation: [None; 3],
            scale: [None; 3],
            rotation: [None; 3],
            is_vector: true,
            quaternion: None,
            matrix: None,
        };
        for key_set in &anim.key_sets {
            if let Some(span) = key_set.span(time) {
                values.apply(key_set, span);
            }
        }
        values
    }

    /// `key_set`の値を加える。同じ値を動かすキーが前にあれば、足す設定なら足し、そうでなければ置き換える。
    fn apply(&mut self, key_set: &AnimKeySet, KeySpan { now, next, rate }: KeySpan) {
        let mut set_axis = |part, axis: usize, [now, next]: [f64; 2]| {
            let span = Span {
                now,
                next,
                rate,
                base: 0.0,
            };
            let target = match part {
                Part::Translate => &mut self.translation[axis],
                Part::Scale => &mut self.scale[axis],
                Part::Rotate => {
                    let base = self.rotation[axis].filter(|_| self.is_add);
                    self.rotation[axis] = Some(span.offset(base.map_or(0.0, Span::value)));
                    return;
                }
            };
            let base = target.filter(|_| self.is_add).unwrap_or(0.0);
            *target = Some(base + span.value());
        };
        match &key_set.keys {
            AnimKeys::QuaternionX(keys) | AnimKeys::QuaternionVmd(keys) => {
                self.quaternion = Some(QuaternionSpan {
                    now: keys[now],
                    next: keys[next],
                    rate,
                    is_x: matches!(key_set.keys, AnimKeys::QuaternionX(_)),
                });
            }
            AnimKeys::Matrix4x4(keys) => {
                self.matrix = Some(lerp_matrix(&keys[now].into(), &keys[next].into(), rate));
            }
            AnimKeys::Linear(keys) | AnimKeys::Flat(keys) => {
                if let Some((part, Some(axis))) = part(key_set.target) {
                    set_axis(part, axis, [now, next].map(|index| keys[index].into()));
                    if matches!(part, Part::Rotate) {
                        self.is_vector = false;
                    }
                }
            }
            AnimKeys::Vector(keys) => {
                if let Some((part, None)) = part(key_set.target) {
                    let [now, next] = [now, next].map(|index| to_array(keys[index]));
                    for axis in 0..3 {
                        set_axis(part, axis, [now[axis], next[axis]]);
                    }
                    if matches!(part, Part::Rotate) {
                        self.is_vector = true;
                    }
                }
            }
        }
    }

    /// `frame`の姿勢を返す。動かさない値は、`frame`の初期状態の値になる。
    pub(crate) fn pose(&self, frame: &Frame) -> FramePose {
        if let Some(matrix) = self.matrix {
            return FramePose::from_matrix(matrix, frame);
        }
        let with_default = |values: [Option<f64>; 3], default: Vector| {
            let default = to_array(default);
            to_vector(std::array::from_fn(|axis| match values[axis] {
                Some(value) if self.is_add => default[axis] + value,
                Some(value) => value,
                None => default[axis],
            }))
        };
        FramePose {
            translation: with_default(self.translation, frame.translate),
            rotation: self.rotation(frame),
            scale: with_default(self.scale, frame.scale),
            matrix: None,
        }
    }

    fn rotation(&self, frame: &Frame) -> MatrixD {
        if let Some(quaternion) = self.quaternion {
            return quaternion.rotation(self.is_matrix_blend);
        }
        let default = to_array(frame.rotate);
        let euler = EulerSpan {
            axes: std::array::from_fn(|axis| match self.rotation[axis] {
                Some(span) if self.is_add => span.offset(default[axis]),
                Some(span) => span,
                None => Span::fixed(default[axis]),
            }),
            is_vector: self.is_vector,
        };
        // `Frame::rotation`とは掛ける順序が違うが、原典と同じである。
        let fixed = |angle: Vector| {
            let [x, y, z] = to_array(angle);
            MatrixD::rotation_euler(self.rotate_order, x, y, z)
        };
        let post = frame.post_rotate.map_or(MatrixD::IDENTITY, |angle| {
            // 回転の行列の逆行列は、転置行列と同じ。
            fixed(angle).transpose()
        });
        let pre = frame.pre_rotate.map_or(MatrixD::IDENTITY, fixed);
        euler.rotation(self.rotate_order, self.is_matrix_blend, |rotation| {
            post * rotation * pre
        })
    }
}

impl FramePose {
    /// 初期状態の姿勢を返します。
    pub fn new(frame: &Frame) -> Self {
        Self {
            translation: frame.translate.into(),
            rotation: frame.rotation(),
            scale: frame.scale.into(),
            matrix: None,
        }
    }

    fn from_matrix(mut matrix: MatrixD, frame: &Frame) -> Self {
        for (row, last) in matrix.m.iter_mut().zip([0.0, 0.0, 0.0, 1.0]) {
            row[3] = last;
        }
        let [x, y, z, translation] = matrix.m.map(|[x, y, z, _]| VectorD::new(x, y, z));
        let mut scale = VectorD::new(x.size(), y.size(), z.size());
        if x.cross(y).dot(z) < 0.0 {
            // 裏返す変換は回転では表せないので、負の拡大率にする。
            scale.x = -scale.x;
        }
        let rotation = match (x.normalize(), y.normalize(), z.normalize()) {
            (Some(x), Some(y), Some(z)) => {
                let zero = VectorD::new(0.0, 0.0, 0.0);
                MatrixD::from_axes(if scale.x < 0.0 { -x } else { x }, y, z, zero)
            }
            // つぶれて、向きが残っていない。
            _ => frame.rotation(),
        };
        Self {
            translation,
            rotation,
            scale,
            matrix: Some(matrix),
        }
    }

    /// フレームの座標を、親のフレームの座標に変える行列を返します。
    pub fn local_matrix(&self) -> MatrixD {
        self.matrix.unwrap_or_else(|| {
            MatrixD::scaling(self.scale) * self.rotation * MatrixD::translation(self.translation)
        })
    }
}

impl QuaternionSpan {
    fn rotation(&self, is_matrix_blend: bool) -> MatrixD {
        let Self {
            now,
            next,
            rate,
            is_x,
        } = *self;
        let to_matrix = |quaternion: QuaternionD| {
            quaternion_matrix(if is_x {
                quaternion.conjugate()
            } else {
                quaternion
            })
        };
        if is_matrix_blend && is_x {
            let [now, next] = [now, next].map(|quaternion| to_matrix(quaternion.into()));
            orthonormalize(&lerp_matrix(&now, &next, rate)).unwrap_or(if rate < 0.5 {
                now
            } else {
                next
            })
        } else {
            to_matrix(slerp(now, next, rate))
        }
    }
}

impl EulerSpan {
    /// 前後のキーの角度の差が90度より大きい軸があれば、角度ではなく、回転の行列を補間する。
    ///
    /// `with_fixed`は、フレームの固定の回転を掛ける。原典と同じく、掛けた後で軸を直す。
    fn rotation(
        &self,
        order: RotationOrder,
        is_matrix_blend: bool,
        with_fixed: impl Fn(MatrixD) -> MatrixD,
    ) -> MatrixD {
        let to_matrix = |angle: fn(Span) -> f64| {
            let [x, y, z] = self.axes.map(angle);
            MatrixD::rotation_euler(order, x, y, z)
        };
        let is_steep = |axis: Span| (axis.next - axis.now).abs() > STEEP_ANGLE;
        if !is_matrix_blend && !self.axes.into_iter().any(is_steep) {
            return with_fixed(to_matrix(Span::value));
        }
        let blended = if self.is_vector {
            lerp_matrix(
                &to_matrix(Span::now),
                &to_matrix(Span::next),
                self.axes[0].rate,
            )
        } else {
            let axis_matrix = |axis: usize| {
                let span = self.axes[axis];
                let rotation = [
                    MatrixD::rotation_x,
                    MatrixD::rotation_y,
                    MatrixD::rotation_z,
                ][axis];
                lerp_matrix(&rotation(span.now()), &rotation(span.next()), span.rate)
            };
            let [first, second, third] = order.axes().map(axis_matrix);
            first * second * third
        };
        orthonormalize(&with_fixed(blended)).unwrap_or_else(|| with_fixed(to_matrix(Span::nearest)))
    }
}

/// 同時に再生するアニメーションの姿勢を、合成率に応じて混ぜた、フレームの行列を返します。
///
/// `poses`は、合成率と姿勢の組です。初期状態の姿勢`default`に、それぞれの姿勢との差に合成率を掛けたものを足します。
/// そのため、合成率の合計が1なら、姿勢の加重平均になります。
pub fn blend_poses(default: &FramePose, poses: &[(f32, FramePose)]) -> MatrixD {
    match poses {
        [] => return default.local_matrix(),
        [(rate, pose)] if *rate == 1.0 => return pose.local_matrix(),
        _ => {}
    }
    let rates = || poses.iter().map(|&(rate, _)| f64::from(rate));
    let default_rate = 1.0 - rates().sum::<f64>();
    let mut translation = default.translation * default_rate;
    let mut scale = default.scale * default_rate;
    let mut rotation = default.rotation * default_rate;
    for (rate, (_, pose)) in rates().zip(poses) {
        translation += pose.translation * rate;
        scale += pose.scale * rate;
        rotation = rotation + pose.rotation * rate;
    }
    let rotation = orthonormalize(&rotation).unwrap_or_else(|| {
        // 逆向きの回転が打ち消し合ったときは、最も強く影響するものの向きにする。
        let strongest = poses.iter().max_by(|(a, _), (b, _)| a.total_cmp(b));
        match strongest {
            Some((rate, pose)) if f64::from(*rate) >= default_rate => pose.rotation,
            _ => default.rotation,
        }
    });
    FramePose {
        translation,
        rotation,
        scale,
        matrix: None,
    }
    .local_matrix()
}

/// 回転の行列どうしを混ぜたものの軸を、互いに垂直な、長さ1の軸に直す。平行移動は取り除く。
///
/// 軸の長さが`MIN_AXIS_SIZE`以下で、向きを決められなければ`None`。
fn orthonormalize(matrix: &MatrixD) -> Option<MatrixD> {
    // 原典は、行列の列を軸として、Z、Y、Xの順に優先する。
    let [_, y, z, _] = (matrix.transpose().m).map(|[x, y, z, _]| VectorD::new(x, y, z));
    let axis = |axis: VectorD| axis.normalize().filter(|_| axis.size() > MIN_AXIS_SIZE);
    let z = axis(z)?;
    let x = axis(y.cross(z))?;
    let y = z.cross(x);
    Some(MatrixD::from_axes(x, y, z, VectorD::new(0.0, 0.0, 0.0)).transpose())
}

/// 回転を表す行列。長さが1でなくても、同じ向きの回転にする。長さが0なら、回転しない。
pub(crate) fn quaternion_matrix(QuaternionD { x, y, z, w }: QuaternionD) -> MatrixD {
    let square_size = x * x + y * y + z * z + w * w;
    if !(square_size.is_normal()) {
        return MatrixD::IDENTITY;
    }
    let s = 2.0 / square_size;
    MatrixD::new([
        [
            1.0 - s * (y * y + z * z),
            s * (x * y + z * w),
            s * (z * x - y * w),
            0.0,
        ],
        [
            s * (x * y - z * w),
            1.0 - s * (z * z + x * x),
            s * (y * z + x * w),
            0.0,
        ],
        [
            s * (z * x + y * w),
            s * (y * z - x * w),
            1.0 - s * (x * x + y * y),
            0.0,
        ],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

fn to_array(Vector { x, y, z }: Vector) -> [f64; 3] {
    [x, y, z].map(f64::from)
}

const fn to_vector([x, y, z]: [f64; 3]) -> VectorD {
    VectorD::new(x, y, z)
}
