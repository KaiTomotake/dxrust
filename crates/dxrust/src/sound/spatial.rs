//! 3D音響。
//!
//! 聞こえ方の計算は`dxrust_core::Mixer`にあり、ここでは座標の単位の変換と、公開する関数を扱う。

use dxrust_core::{
    SoundListener,
    math::{Vector, VectorD},
};

use super::{Sound, SoundConfig, SoundState};
use crate::{CoreError, Dx, DxBuilder, Error};

impl SoundConfig {
    pub(crate) fn validate(&self) -> Result<(), Error> {
        self.validate_output()?;
        if self.one_metre.is_finite() && self.one_metre > 0.0 {
            Ok(())
        } else {
            Err(
                CoreError::invalid_argument("one_metre", "0より大きい有限の値にしてください")
                    .into(),
            )
        }
    }
}

impl DxBuilder {
    /// 3D音響で、1メートルとする座標の長さを設定します。`Set3DSoundOneMetre`に当たります。既定値は1です。
    ///
    /// ドップラー効果の大きさと、近くの音の左右の振り分け方に影響します。0より大きい有限の値でないと、
    /// [`DxBuilder::init`]が[`Error::Core`]を返します。
    pub fn sound_3d_one_metre(mut self, one_metre: f32) -> Self {
        self.sound.one_metre = one_metre;
        self
    }
}

impl SoundState {
    /// 座標の単位の長さを、メートルに変換する。
    fn metres(&self, length: f32) -> f64 {
        f64::from(length) / self.one_metre
    }

    /// 座標の単位のベクトルを、メートルに変換する。
    fn vector(&self, vector: Vector) -> VectorD {
        let [x, y, z] = [vector.x, vector.y, vector.z].map(|value| self.metres(value));
        VectorD::new(x, y, z)
    }
}

/// 3D音響で鳴らす音の関数です。
///
/// [`Dx::set_create_3d_sound_flag`]を`true`にしてから読み込んだ音は、音源と、音を聞く側(リスナー)の位置の関係に合わせて
/// 鳴ります。座標は、3D描画と同じ左手系です。
///
/// - 離れるほど小さくなり、[`Dx::set_3d_radius_sound_mem`]で決めた距離で聞こえなくなります。高い音も少し弱くなります。
/// - 音源のある側が大きく聞こえます。リスナーから水平に2メートル以内では、近いほど左右の差が小さくなります。
///   音源が高い位置にあると、この範囲が広がります。
/// - 近づく音は高く、離れる音は低くなります(ドップラー効果)。位置を変えただけでは変わりません。
///   [`Dx::set_3d_velocity_sound_mem`]と[`Dx::set_3d_sound_listener_velocity`]で速度を設定します。
///
/// すべてのチャンネルの音を足し合わせて、1つの点から鳴らします。モノラルの音が向いています。
/// 音量、パン、周波数の設定も、合わせて使えます。位置、向き、距離、パンを変えると、約10ミリ秒かけて滑らかに変わります。
///
/// ```no_run
/// use dxrust::{PlayType, math::Vector};
///
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// dx.set_create_3d_sound_flag(true);
/// let engine = dx.load_sound_mem("engine.wav")?;
/// dx.set_create_3d_sound_flag(false);
///
/// // 原点から正面を見ているときに、右の前から鳴らす。
/// dx.set_3d_sound_listener_pos_and_front_pos_up_vec_y(
///     Vector::new(0.0, 0.0, 0.0),
///     Vector::new(0.0, 0.0, 1.0),
/// )?;
/// dx.set_3d_radius_sound_mem(100.0, &engine)?;
/// dx.set_3d_position_sound_mem(Vector::new(20.0, 0.0, 20.0), &engine)?;
/// dx.play_sound_mem(&engine, PlayType::Loop, true)?;
/// # Ok(())
/// # }
/// ```
///
/// `next_play`が付く関数は、次の再生だけに使う値を設定します。
///
/// 音を渡すどの関数も、3D音響で鳴らさない音では[`SoundDataError::Not3dSound`](crate::SoundDataError::Not3dSound)、
/// 別の[`Dx`]で作った音では[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    /// この後に読み込む音を、3D音響で鳴らすかを設定します。`SetCreate3DSoundFlag`に当たります。
    ///
    /// 既定値は`false`です。[`Music`](crate::Music)には影響しません。[`Dx::duplicate_sound_mem`]では、元の音と同じになります。
    pub fn set_create_3d_sound_flag(&self, flag: bool) {
        self.enter().sound.create.is_3d.set(flag);
    }

    pub(super) fn create_3d_sound(&self) -> bool {
        self.enter().sound.create.is_3d.get()
    }

    /// 音源の位置を設定します。`Set3DPositionSoundMem`に当たります。既定値は原点です。
    ///
    /// # Errors
    ///
    /// 有限でない値があるときは[`Error::Core`]。
    pub fn set_3d_position_sound_mem(&self, position: Vector, sound: &Sound) -> Result<(), Error> {
        let inner = self.enter();
        let position = inner.sound.vector(position);
        Ok(sound.with(inner, |sound| sound.set_3d_position(position))??)
    }

    /// 音が聞こえる距離を設定します。`Set3DRadiusSoundMem`に当たります。既定値は14メートルです。
    ///
    /// # Errors
    ///
    /// 0より大きい有限の値でないときは[`Error::Core`]。
    pub fn set_3d_radius_sound_mem(&self, radius: f32, sound: &Sound) -> Result<(), Error> {
        let inner = self.enter();
        let radius = inner.sound.metres(radius);
        Ok(sound.with(inner, |sound| sound.set_3d_radius(radius))??)
    }

    /// 音源が1秒間に進む向きと距離を設定します。`Set3DVelocitySoundMem`に当たります。
    ///
    /// ドップラー効果だけに使います。位置は動きません。
    ///
    /// # Errors
    ///
    /// 有限でない値があるときは[`Error::Core`]。
    pub fn set_3d_velocity_sound_mem(&self, velocity: Vector, sound: &Sound) -> Result<(), Error> {
        let inner = self.enter();
        let velocity = inner.sound.vector(velocity);
        Ok(sound.with(inner, |sound| sound.set_3d_velocity(velocity))??)
    }

    /// 次の再生だけに使う音源の位置を設定します。`SetNextPlay3DPositionSoundMem`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::set_3d_position_sound_mem`]と同じです。
    pub fn set_next_play_3d_position_sound_mem(
        &self,
        position: Vector,
        sound: &Sound,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let position = inner.sound.vector(position);
        Ok(sound.with(inner, |sound| sound.set_next_3d_position(position))??)
    }

    /// 次の再生だけに使う、音が聞こえる距離を設定します。`SetNextPlay3DRadiusSoundMem`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::set_3d_radius_sound_mem`]と同じです。
    pub fn set_next_play_3d_radius_sound_mem(
        &self,
        radius: f32,
        sound: &Sound,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let radius = inner.sound.metres(radius);
        Ok(sound.with(inner, |sound| sound.set_next_3d_radius(radius))??)
    }

    /// 次の再生だけに使う、音源が1秒間に進む向きと距離を設定します。`SetNextPlay3DVelocitySoundMem`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::set_3d_velocity_sound_mem`]と同じです。
    pub fn set_next_play_3d_velocity_sound_mem(
        &self,
        velocity: Vector,
        sound: &Sound,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let velocity = inner.sound.vector(velocity);
        Ok(sound.with(inner, |sound| sound.set_next_3d_velocity(velocity))??)
    }
}

/// 3D音響で、音を聞く側(リスナー)の関数です。3D音響で鳴らすすべての音に影響します。
///
/// 初めは、原点でZ軸の正の向きを向いています。3D描画のカメラとは連動しません。
impl Dx {
    /// リスナーの位置と、正面にある点の位置を設定します。上の向きはY軸とします。
    /// `Set3DSoundListenerPosAndFrontPos_UpVecY`に当たります。
    ///
    /// # Errors
    ///
    /// 有限でない値があるとき、2つの位置が同じとき、正面が真上か真下のときは[`Error::Core`]。
    pub fn set_3d_sound_listener_pos_and_front_pos_up_vec_y(
        &self,
        position: Vector,
        front_position: Vector,
    ) -> Result<(), Error> {
        let up = Vector::new(0.0, 1.0, 0.0);
        self.set_3d_sound_listener_pos_and_front_pos_and_up_vec(position, front_position, up)
    }

    /// リスナーの位置と、正面にある点の位置と、上の向きを設定します。
    /// `Set3DSoundListenerPosAndFrontPosAndUpVec`に当たります。
    ///
    /// `up`は、正面の向きと垂直でなくても構いません。
    ///
    /// # Errors
    ///
    /// 有限でない値があるとき、2つの位置が同じとき、`up`の長さが0か正面の向きと平行なときは[`Error::Core`]。
    pub fn set_3d_sound_listener_pos_and_front_pos_and_up_vec(
        &self,
        position: Vector,
        front_position: Vector,
        up: Vector,
    ) -> Result<(), Error> {
        let sound = &self.enter().sound;
        let [position, front_position, up] =
            [position, front_position, up].map(|vector| sound.vector(vector));
        self.change_listener(|listener| listener.set_position(position, front_position, up))
    }

    /// リスナーが1秒間に進む向きと距離を設定します。`Set3DSoundListenerVelocity`に当たります。
    ///
    /// ドップラー効果だけに使います。位置は動きません。
    ///
    /// # Errors
    ///
    /// 有限でない値があるときは[`Error::Core`]。
    pub fn set_3d_sound_listener_velocity(&self, velocity: Vector) -> Result<(), Error> {
        let velocity = self.enter().sound.vector(velocity);
        self.change_listener(|listener| listener.set_velocity(velocity))
    }

    /// 正面の音と後ろの音で、聞こえ方を変える範囲を設定します。`Set3DSoundListenerConeAngle`に当たります。
    ///
    /// 正面を中心とする全体の角度をラジアンで指定します。`inner_angle`の内側と`outer_angle`の外側では一定で、間では少しずつ
    /// 変わります。外側の音は、小さく、こもった音になり、残響が少し大きくなります。
    /// 既定値は、`inner_angle`が150度、`outer_angle`が330度です。
    ///
    /// # Errors
    ///
    /// `0 <= inner_angle <= outer_angle <= 2π`でないときは[`Error::Core`]。
    pub fn set_3d_sound_listener_cone_angle(
        &self,
        inner_angle: f32,
        outer_angle: f32,
    ) -> Result<(), Error> {
        self.change_listener(|listener| {
            listener.set_cone_angle(inner_angle.into(), outer_angle.into())
        })
    }

    /// 正面の音と後ろの音の、音量の倍率を設定します。`Set3DSoundListenerConeVolume`に当たります。
    ///
    /// 範囲は[`Dx::set_3d_sound_listener_cone_angle`]で設定します。既定値は、`inner_volume`が1、`outer_volume`が0.75です。
    ///
    /// # Errors
    ///
    /// 0から2までにない値があるときは[`Error::Core`]。
    pub fn set_3d_sound_listener_cone_volume(
        &self,
        inner_volume: f32,
        outer_volume: f32,
    ) -> Result<(), Error> {
        self.change_listener(|listener| {
            listener.set_cone_volume(inner_volume.into(), outer_volume.into())
        })
    }

    fn change_listener(
        &self,
        change: impl FnOnce(&mut SoundListener) -> Result<(), CoreError>,
    ) -> Result<(), Error> {
        Ok(change(self.enter().sound.shared.mixer().listener_mut())?)
    }
}
