//! 実行中に計算する、モデルの物理演算。

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use dxrust_core::{Error as CoreError, math::MatrixD};
use dxrust_model::{FrameMatrix, ModelData, ModelPhysics};

use super::{Model, ModelResource};
use crate::{
    AsyncLoad,
    AsyncLoadTask,
    Dx,
    Error,
    Vector,
    graphics::{check_finite, check_position},
};

/// 別のスレッドと共有する、物理演算の計算。
struct Simulation {
    /// まだ計算していない、進める時間。`Dx`のスレッドだけが加え、加えた順に計算する。
    steps: Mutex<VecDeque<Step>>,
    /// 計算する間はロックする。ロックしている間だけ、`steps`から取り出す。
    physics: Mutex<ModelPhysics>,
    /// まだ`Dx`のスレッドが受け取っていない、最後の計算の結果。`Dx`のスレッドが計算を待たずに読めるように、分けておく。
    last: Mutex<Option<PhysicsResult>>,
}

/// 1回の計算で進める時間と、そのときのモデルの状態。
struct Step {
    /// 物理演算の結果を含まない、すべてのフレームの行列。
    frames: Vec<MatrixD>,
    model: MatrixD,
    gravity: Option<Vector>,
    time: f64,
}

/// 計算した結果。
#[derive(Default)]
struct PhysicsResult {
    /// 剛体で動くフレームの番号と、フレームの座標をワールド座標に変える行列。
    results: Vec<(usize, MatrixD)>,
    /// `results`を計算したときの、物理演算の結果を含まない、すべてのフレームの行列。
    frames: Vec<MatrixD>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // 計算がpanicしても、次の計算はできる。
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Simulation {
    fn new(physics: ModelPhysics) -> Self {
        Self {
            steps: Mutex::default(),
            physics: Mutex::new(physics),
            last: Mutex::default(),
        }
    }

    /// 残っている時間を、すべて計算する。
    fn calculate(&self) {
        let physics = &mut *lock(&self.physics);
        while let Some(step) = self.pop_step() {
            let Step {
                frames,
                model,
                gravity,
                time,
            } = step;
            if let Some(gravity) = gravity {
                physics.set_world_gravity(gravity);
            }
            let mut results = physics.calculate(&frames, &model, time);
            // 1つのフレームに複数の剛体が付いていれば、最後の剛体の結果を使う。
            results.reverse();
            results.sort_by_key(|&(frame, _)| frame);
            results.dedup_by_key(|&mut (frame, _)| frame);
            *lock(&self.last) = Some(PhysicsResult { results, frames });
        }
    }

    /// 計算する間に`Dx`のスレッドを待たせないように、取り出したらすぐにロックを放す。
    fn pop_step(&self) -> Option<Step> {
        lock(&self.steps).pop_front()
    }

    fn reset(&self) {
        // 計算中なら、今の1回だけで終わらせる。
        lock(&self.steps).clear();
        let mut physics = lock(&self.physics);
        physics.reset_state();
        *lock(&self.last) = None;
    }
}

/// モデルごとの、物理演算の状態。
#[derive(Default)]
pub(super) struct PhysicsState {
    /// 最初に計算するときに作る。
    simulation: Option<Arc<Simulation>>,
    /// 利用者が設定した重力。
    gravity: Option<Vector>,
    /// 物理演算の結果を、ほかの動きより優先するか。
    is_prioritized: bool,
    current: PhysicsResult,
}

impl PhysicsState {
    /// 結果を使うかを決めるのに、[`PhysicsState::is_used`]に渡す行列が要るか。
    pub(super) fn needs_check(&self) -> bool {
        !self.current.results.is_empty() && !self.is_prioritized
    }

    /// 物理演算の結果を使うか。`frames`は、物理演算の結果を含まない、今の行列。
    ///
    /// 計算した後にモデルを動かしたら、動かした姿勢を使う。
    pub(super) fn is_used(&self, frames: &[MatrixD]) -> bool {
        !self.current.results.is_empty() && (self.is_prioritized || self.current.frames == frames)
    }

    pub(super) fn result(&self, frame: usize) -> Option<MatrixD> {
        // `results`は、番号の順に並び、同じ番号はない。
        let results = &self.current.results;
        let index = results.binary_search_by_key(&frame, |&(frame, _)| frame);
        index.ok().map(|index| results[index].1)
    }

    /// 進める時間を加え、計算する値を返す。`data`に物理演算の情報がなければ、`None`を返す。
    fn add_step(
        &mut self,
        data: &ModelData,
        frames: Vec<MatrixD>,
        model: MatrixD,
        time: f64,
    ) -> Result<Option<Arc<Simulation>>, Error> {
        let Some(physics) = data.physics() else {
            return Ok(None);
        };
        let simulation = match &self.simulation {
            Some(simulation) => simulation,
            None => {
                let initial = data.frame_matrices(
                    |index| FrameMatrix::Local(data.frames()[index].local_matrix()),
                    &MatrixD::IDENTITY,
                );
                let physics = ModelPhysics::new(physics, &initial)?;
                (self.simulation).insert(Arc::new(Simulation::new(physics)))
            }
        };
        lock(&simulation.steps).push_back(Step {
            frames,
            model,
            gravity: self.gravity,
            time,
        });
        Ok(Some(Arc::clone(simulation)))
    }

    /// 最後の計算の結果を使うようにする。
    fn apply_last(&mut self) {
        let Some(simulation) = &self.simulation else {
            return;
        };
        // 別の計算を待ったときに、受け取り終えていることがある。
        if let Some(last) = lock(&simulation.last).take() {
            self.current = last;
        }
    }
}

impl ModelResource {
    /// 引数を確かめ、進める時間を加える。
    fn add_physics_step(&self, milliseconds: f32) -> Result<Option<Arc<Simulation>>, Error> {
        check_finite("milliseconds", [milliseconds])?;
        if milliseconds < 0.0 {
            let reason = "0以上にしてください";
            return Err(CoreError::invalid_argument("milliseconds", reason).into());
        }
        let data = self.base.data.borrow();
        if data.physics().is_none() {
            return Ok(None);
        }
        let frames = self.frame_matrices_with(&data, |_| None);
        let model = self.state.get().transform.local_world_matrix();
        let time = f64::from(milliseconds) / 1000.0;
        (self.physics.borrow_mut()).add_step(&data, frames, model, time)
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
        if let Some(simulation) = resource.add_physics_step(milliseconds)? {
            simulation.calculate();
            resource.physics.borrow_mut().apply_last();
        }
        Ok(())
    }

    /// 剛体を、モデルの今の姿勢に合わせて、止まった状態に戻します。`MV1PhysicsResetState`に当たります。
    ///
    /// モデルを離れた位置へ一度に動かしたときに使うと、髪や服が大きく振り回されません。次に計算するときに、
    /// その時点の姿勢に合わせます。計算するまでは、物理演算の結果を使わない姿勢で描きます。
    #[doc(alias = "MV1PhysicsResetState")]
    pub fn model_physics_reset_state(&self, model: &Model) -> Result<(), Error> {
        let mut physics = model.0.get(self.enter())?.physics.borrow_mut();
        physics.current = PhysicsResult::default();
        if let Some(simulation) = &physics.simulation {
            simulation.reset();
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

/// 物理演算の計算です。
impl AsyncLoad<'_> {
    /// [`Dx::model_physics_calculation`]の、別のスレッドで行う版です。
    ///
    /// モデルの姿勢は、呼んだときのものを使います。描画に使う行列は、計算が終わるときに変わります。
    /// 終わるまでの間にモデルを動かすと、[`Dx::set_model_prioritize_physics_over_anim_flag`]を`true`にしていない限り、
    /// 結果を使わずに、動かした姿勢で描きます。描く前に、[`Dx::wait_handle_async_load`]で待ってください。
    ///
    /// 同じモデルで何度か呼ぶと、呼んだ順に時間を進めます。終わる前に[`AsyncLoadTask`]を破棄しても、進めるはずの時間は失われず、
    /// 次の計算で一緒に進めます。[`Dx::model_physics_reset_state`]を呼ぶと、終わっていない計算の時間は捨てます。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, models: &[dxrust::Model]) -> Result<(), dxrust::Error> {
    /// // すべてのモデルの計算を、並行して進める。
    /// let load = dx.async_load();
    /// let tasks: Vec<_> = models
    ///     .iter()
    ///     .map(|model| load.model_physics_calculation(model, 1000.0 / 60.0))
    ///     .collect();
    /// // ほかの処理をする。
    /// for (task, model) in tasks.into_iter().zip(models) {
    ///     dx.wait_handle_async_load(task)?;
    ///     dx.draw_model(model)?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn model_physics_calculation(&self, model: &Model, milliseconds: f32) -> AsyncLoadTask<()> {
        let prepared = (model.0.get(self.dx.enter()))
            .and_then(|resource| resource.add_physics_step(milliseconds));
        let model = model.clone();
        self.start(
            prepared,
            |_, simulation| {
                if let Some(simulation) = simulation {
                    simulation.calculate();
                }
                Ok(())
            },
            move |dx, ()| {
                let resource = model.0.get(dx.enter())?;
                resource.physics.borrow_mut().apply_last();
                Ok(())
            },
        )
    }
}
