//! 実行中に計算する、モデルの物理演算。

use dxrust_core::{Error as CoreError, math::MatrixD};
use dxrust_model::{FrameMatrix, ModelData, ModelPhysics};

use super::{Model, ModelResource};
use crate::{
    Dx,
    Error,
    Vector,
    graphics::{check_finite, check_position},
};

/// モデルごとの、物理演算の状態。
#[derive(Default)]
pub(super) struct PhysicsState {
    /// 最初に計算するときに作る。
    simulation: Option<ModelPhysics>,
    /// 利用者が設定した重力。
    gravity: Option<Vector>,
    /// 物理演算の結果を、ほかの動きより優先するか。
    is_prioritized: bool,
    /// 剛体で動くフレームの番号と、フレームの座標をワールド座標に変える行列。
    results: Vec<(usize, MatrixD)>,
    /// `results`を計算したときの、物理演算の結果を含まない、すべてのフレームの行列。
    frames: Vec<MatrixD>,
}

impl PhysicsState {
    /// 結果を使うかを決めるのに、[`PhysicsState::is_used`]に渡す行列が要るか。
    pub(super) fn needs_check(&self) -> bool {
        !self.results.is_empty() && !self.is_prioritized
    }

    /// 物理演算の結果を使うか。`frames`は、物理演算の結果を含まない、今の行列。
    ///
    /// 計算した後にモデルを動かしたら、動かした姿勢を使う。
    pub(super) fn is_used(&self, frames: &[MatrixD]) -> bool {
        !self.results.is_empty() && (self.is_prioritized || self.frames == frames)
    }

    pub(super) fn result(&self, frame: usize) -> Option<MatrixD> {
        // `results`は、番号の順に並び、同じ番号はない。
        let index = (self.results).binary_search_by_key(&frame, |&(frame, _)| frame);
        index.ok().map(|index| self.results[index].1)
    }

    fn clear_result(&mut self) {
        self.results.clear();
        self.frames.clear();
    }

    /// `physics`がなければ、何もしない。
    fn calculate(
        &mut self,
        data: &ModelData,
        frames: Vec<MatrixD>,
        model: &MatrixD,
        time: f64,
    ) -> Result<(), Error> {
        let Some(physics) = data.physics() else {
            return Ok(());
        };
        let simulation = match &mut self.simulation {
            Some(simulation) => simulation,
            simulation => {
                let initial = data.frame_matrices(
                    |index| FrameMatrix::Local(data.frames()[index].local_matrix()),
                    &MatrixD::IDENTITY,
                );
                simulation.insert(ModelPhysics::new(physics, &initial)?)
            }
        };
        if let Some(gravity) = self.gravity {
            simulation.set_world_gravity(gravity);
        }
        let mut results = simulation.calculate(&frames, model, time);
        // 1つのフレームに複数の剛体が付いていれば、最後の剛体の結果を使う。
        results.reverse();
        results.sort_by_key(|&(frame, _)| frame);
        results.dedup_by_key(|&mut (frame, _)| frame);
        self.results = results;
        self.frames = frames;
        Ok(())
    }
}

impl ModelResource {
    fn calculate_physics(&self, time: f64) -> Result<(), Error> {
        let data = self.base.data.borrow();
        if data.physics().is_none() {
            return Ok(());
        }
        let frames = self.frame_matrices_with(&data, |_| None);
        let model = self.state.get().transform.local_world_matrix();
        (self.physics.borrow_mut()).calculate(&data, frames, &model, time)
    }
}

/// 3Dモデルの物理演算の関数です。
///
/// モデルに記録された剛体とジョイントで、髪や服などを、実行中に揺らします。
///
/// 使えるのは、[`LoadModelOptions::use_physics_mode`](crate::LoadModelOptions::use_physics_mode)を
/// [`UsePhysicsMode::RealTime`](crate::UsePhysicsMode::RealTime)にして読んだPMDとPMXと、物理演算の情報を持つMV1です。
/// 情報のないモデルでは、どの関数も、何もせずに`Ok`を返します。
///
/// 毎フレーム、モデルとアニメーションを動かした後、描く前に、[`Dx::model_physics_calculation`]で時間を進めます。
/// [`Dx::duplicate_model`]で作ったモデルでも、状態は別々です。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{LoadModelOptions, UsePhysicsMode, Vector};
///
/// let options = LoadModelOptions {
///     use_physics_mode: UsePhysicsMode::RealTime,
///     ..Default::default()
/// };
/// let player = dx.load_model_with_options("player.pmx", &options)?;
/// let mut x = 0.0;
/// while dx.process_message()? {
///     x += 1.0;
///     dx.set_model_position(&player, Vector::new(x, 0.0, 0.0))?;
///     dx.model_physics_calculation(&player, 1000.0 / 60.0)?;
///     dx.clear_draw_screen()?;
///     dx.draw_model(&player)?;
///     dx.screen_flip()?;
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき、[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    /// 物理演算の重力を設定します。`MV1SetPhysicsWorldGravity`に当たります。
    ///
    /// ワールド座標での向きと強さです。既定値は、モデルに記録された強さの、Y軸に沿う向きです。
    /// モデルを拡大しているときの強さは、拡大する前の長さの単位で表します。
    ///
    /// # Errors
    ///
    /// `gravity`に無限大か非数があるときも、[`CoreError::InvalidArgument`]を返します。設定は変わりません。
    #[doc(alias = "MV1SetPhysicsWorldGravity")]
    pub fn set_model_physics_world_gravity(
        &self,
        model: &Model,
        gravity: Vector,
    ) -> Result<(), Error> {
        let resource = model.0.get(self.enter())?;
        check_position("gravity", gravity)?;
        resource.physics.borrow_mut().gravity = Some(gravity);
        Ok(())
    }

    /// 物理演算の時間を、`milliseconds`ミリ秒進めます。`MV1PhysicsCalculation`に当たります。
    ///
    /// 剛体で動くフレームの行列が、計算の結果に変わります。[`Dx::set_model_frame_user_local_matrix`]などで設定した
    /// 行列より優先します。子のフレームも、一緒に動きます。
    ///
    /// 計算の後で、モデルかフレームかアニメーションを動かすと、次に計算するまで、結果を使わずに、動かした姿勢で描きます。
    /// [`Dx::set_model_prioritize_physics_over_anim_flag`]で変えられます。
    ///
    /// 60分の1秒ごとに分けて計算します。1秒より長い時間は、1秒とみなします。0では、時間を進めずに、剛体の今の位置を
    /// 結果にします。最初の計算と、[`Dx::model_physics_reset_state`]の後の計算では、剛体を今の姿勢に合わせてから進めます。
    ///
    /// [`Dx::set_model_scale`]などでモデルを拡大や反転しても、元の形と同じ速さで揺れます。見えないほど小さいか、
    /// つぶれているモデルでは、計算しません。
    ///
    /// かかる時間は、剛体とジョイントの個数と、進める時間に比例します。200個ずつなら、60分の1秒を進めるのに
    /// 数ミリ秒かかります。処理が遅れたときに、遅れた時間をすべて渡すと、さらに遅れることがあるので、上限を決めてください。
    ///
    /// # Errors
    ///
    /// - `milliseconds`が負か、無限大か、非数のとき: [`CoreError::InvalidArgument`]
    /// - モデルの剛体が2048個か、ジョイントが8192個を超えるとき: [`ModelError::TooLarge`](crate::ModelError::TooLarge)
    #[doc(alias = "MV1PhysicsCalculation")]
    pub fn model_physics_calculation(&self, model: &Model, milliseconds: f32) -> Result<(), Error> {
        let resource = model.0.get(self.enter())?;
        check_finite("milliseconds", [milliseconds])?;
        if milliseconds < 0.0 {
            let reason = "0以上にしてください";
            return Err(CoreError::invalid_argument("milliseconds", reason).into());
        }
        resource.calculate_physics(f64::from(milliseconds) / 1000.0)
    }

    /// 剛体を、モデルの今の姿勢に合わせて、止まった状態に戻します。`MV1PhysicsResetState`に当たります。
    ///
    /// モデルを離れた位置へ一度に動かしたときに使うと、髪や服が大きく振り回されません。次に計算するときに、
    /// その時点の姿勢に合わせます。計算するまでは、物理演算の結果を使わない姿勢で描きます。
    #[doc(alias = "MV1PhysicsResetState")]
    pub fn model_physics_reset_state(&self, model: &Model) -> Result<(), Error> {
        let mut physics = model.0.get(self.enter())?.physics.borrow_mut();
        physics.clear_result();
        if let Some(simulation) = &mut physics.simulation {
            simulation.reset_state();
        }
        Ok(())
    }

    /// 物理演算の結果を、アニメーションなどより優先するかを設定します。`MV1SetPrioritizePhysicsOverAnimFlag`に当たります。
    ///
    /// `true`にすると、計算の後でモデルやアニメーションを動かしても、次に計算するまで、剛体で動くフレームの
    /// 位置と向きを保ちます。既定値は`false`です。
    #[doc(alias = "MV1SetPrioritizePhysicsOverAnimFlag")]
    pub fn set_model_prioritize_physics_over_anim_flag(
        &self,
        model: &Model,
        flag: bool,
    ) -> Result<(), Error> {
        let resource = model.0.get(self.enter())?;
        resource.physics.borrow_mut().is_prioritized = flag;
        Ok(())
    }
}
