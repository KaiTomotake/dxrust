//! モデルのアニメーションの取り付けと再生、キーの情報。

use std::{
    cell::{Ref, RefCell},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

use dxrust_core::{
    Error as CoreError,
    math::{MatrixD, VectorD},
};
use dxrust_model::{
    AnimKey,
    AnimKeySet,
    AnimKeySetTable,
    AnimKeyTimeType,
    AnimKeyType,
    AnimPlayback,
    AnimPoseCache,
    AnimSet,
    AnimTarget,
    ModelData,
};

use super::{
    Model,
    ModelBase,
    ModelResource,
    draw::{check_index, missing_index},
};
use crate::{Dx, Error, graphics::check_finite};

/// モデルに取り付けたアニメーションを表す値です。DxLibのアタッチインデックスに当たります。
///
/// [`Dx::attach_model_anim`]で作り、取り付けたモデルと一緒に、再生する時間などを設定する関数に渡します。
/// 取り外した後や、別のモデルに渡したときは、エラーになります。
/// この値を破棄しても、アニメーションは取り外しません。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AttachedAnim(u64);

impl AttachedAnim {
    fn new() -> Self {
        // 取り外した後に、別のアニメーションを指さないように、同じ番号を2度使わない。
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// モデルごとの、取り付けたアニメーション。
#[derive(Default)]
pub(super) struct ModelAnimation {
    attached: Vec<Attached>,
    /// フレームごとの、フレームの座標を親の座標に変える行列。設定を変えたら、作り直すために空にする。
    locals: Option<Vec<MatrixD>>,
}

struct Attached {
    id: AttachedAnim,
    playback: AnimPlayback,
    /// 1つだけの姿勢を調べるときに使う。メモリを増やさないように、設定を変えたら空にする。
    pose_cache: RefCell<AnimPoseCache>,
    /// キーを持つモデル。元のモデルを解放した後も使う。
    source: Rc<ModelBase>,
}

impl ModelAnimation {
    /// `use_anims`に、取り付けたアニメーションと、そのキーを持つモデルの組を渡す。
    pub(super) fn with_anims<R>(
        &self,
        use_anims: impl FnOnce(&[(&AnimPlayback, &ModelData)]) -> R,
    ) -> R {
        let sources: Vec<_> = (self.attached.iter())
            .map(|attached| attached.source.data.borrow())
            .collect();
        let anims: Vec<_> = (self.attached.iter().zip(&sources))
            .map(|(attached, source)| (&attached.playback, &**source))
            .collect();
        use_anims(&anims)
    }

    fn position(&self, anim: AttachedAnim) -> Result<usize, CoreError> {
        (self.attached.iter())
            .position(|attached| attached.id == anim)
            .ok_or_else(|| {
                CoreError::invalid_argument(
                    "anim",
                    "このモデルに取り付けているアニメーションにしてください",
                )
            })
    }

    fn get(&self, anim: AttachedAnim) -> Result<&Attached, CoreError> {
        Ok(&self.attached[self.position(anim)?])
    }
}

impl ModelBase {
    fn key_set_table(&self) -> &AnimKeySetTable {
        (self.key_set_table).get_or_init(|| AnimKeySetTable::new(&self.data.borrow()))
    }
}

impl ModelResource {
    /// フレームごとの、初期状態とアニメーションによる、フレームの座標を親の座標に変える行列。
    ///
    /// `data`は`self.base.data`の内容。利用者が設定した行列は含まない。
    pub(super) fn locals(&self, data: &ModelData) -> Ref<'_, [MatrixD]> {
        if self.animation.borrow().locals.is_none() {
            let locals =
                (self.animation.borrow()).with_anims(|anims| data.anim_local_matrices(anims));
            self.animation.borrow_mut().locals = Some(locals);
        }
        Ref::map(self.animation.borrow(), |animation| {
            animation.locals.as_deref().unwrap_or_default()
        })
    }
}

const ANIM_INDEX: &str = "anim_index";
const FRAME_INDEX: &str = "frame_index";
const TARGET_INDEX: &str = "target_index";
const KEY_INDEX: &str = "key_index";

impl Dx {
    /// 取り付けたアニメーションから値を求める。
    fn with_attached_anim<R>(
        &self,
        model: &Model,
        anim: AttachedAnim,
        get: impl FnOnce(&AnimPlayback) -> R,
    ) -> Result<R, Error> {
        let animation = model.0.get(self.enter())?.animation.borrow();
        Ok(get(&animation.get(anim)?.playback))
    }

    /// 取り付けたアニメーションの設定を変える。
    fn update_attached_anim(
        &self,
        model: &Model,
        anim: AttachedAnim,
        update: impl FnOnce(&mut AnimPlayback),
    ) -> Result<(), Error> {
        let animation = &mut *model.0.get(self.enter())?.animation.borrow_mut();
        let position = animation.position(anim)?;
        let attached = &mut animation.attached[position];
        update(&mut attached.playback);
        attached.pose_cache = RefCell::default();
        animation.locals = None;
        Ok(())
    }

    /// 取り付けたアニメーションの、`frame_index`番目のフレームの設定を変える。`update`には、モデルのデータも渡す。
    fn update_attached_anim_frame(
        &self,
        model: &Model,
        anim: AttachedAnim,
        frame_index: usize,
        update: impl FnOnce(&mut AnimPlayback, &ModelData),
    ) -> Result<(), Error> {
        let data = model.0.get(self.enter())?.base.data.borrow();
        check_index(FRAME_INDEX, frame_index, data.frames().len())?;
        self.update_attached_anim(model, anim, |playback| update(playback, &data))
    }

    /// `frame_index`番目のフレームがあることを確かめて、取り付けたアニメーションから値を求める。
    fn with_attached_anim_frame<R>(
        &self,
        model: &Model,
        anim: AttachedAnim,
        frame_index: usize,
        get: impl FnOnce(&AnimPlayback) -> R,
    ) -> Result<R, Error> {
        let data = model.0.get(self.enter())?.base.data.borrow();
        check_index(FRAME_INDEX, frame_index, data.frames().len())?;
        self.with_attached_anim(model, anim, get)
    }

    /// `anim_index`番目のアニメーションを返す。
    fn model_anim_set<'a>(
        &'a self,
        model: &'a Model,
        anim_index: usize,
    ) -> Result<Ref<'a, AnimSet>, Error> {
        let data = model.0.get(self.enter())?.base.data.borrow();
        check_index(ANIM_INDEX, anim_index, data.anim_sets().len())?;
        Ok(Ref::map(data, |data| &data.anim_sets()[anim_index]))
    }

    /// モデル全体で`key_set_index`番目の、キーの集まりから値を求める。
    fn with_model_anim_key_set<R>(
        &self,
        model: &Model,
        key_set_index: usize,
        get: impl FnOnce(&AnimKeySet) -> R,
    ) -> Result<R, Error> {
        let base = &model.0.get(self.enter())?.base;
        let data = base.data.borrow();
        let key_set = (base.key_set_table())
            .key_set(&data, key_set_index)
            .ok_or_else(|| missing_index("key_set_index"))?;
        Ok(get(key_set))
    }
}

/// 3Dモデルのアニメーションを再生する関数です。
///
/// アニメーションをモデルに取り付け、再生する時間を毎フレーム進めます。時間は自動では進まず、繰り返しもしません。
/// 時間の単位は、読み込んだファイルで決まります。
///
/// 1つのモデルに複数のアニメーションを取り付けると、合成率に応じて混ぜます。フレームの位置、回転、拡大率は、初期状態に、
/// それぞれのアニメーションの姿勢との差に合成率を掛けたものを足したものです。
/// 切り替えるときは、合計が1になるように、2つの合成率を少しずつ変えます。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// let player = dx.load_model("player.mv1")?;
/// // 別のモデルのファイルにあるアニメーションも使える。
/// let run_motion = dx.load_model("run.mv1")?;
/// let walk = dx.attach_model_anim(&player, 0, None, false)?;
/// let run = dx.attach_model_anim(&player, 0, Some(&run_motion), true)?;
/// let total_time = dx.model_attached_anim_total_time(&player, walk)?;
///
/// let mut time = 0.0;
/// while dx.process_message()? {
///     time = (time + 0.5) % total_time;
///     dx.set_model_attached_anim_time(&player, walk, time)?;
///     dx.set_model_attached_anim_time(&player, run, time)?;
///     // 歩く動きを3割、走る動きを7割の強さで混ぜる。
///     dx.set_model_attached_anim_blend_rate(&player, walk, 0.3)?;
///     dx.set_model_attached_anim_blend_rate(&player, run, 0.7)?;
///     dx.draw_model(&player)?;
///     dx.screen_flip()?;
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - `anim`が`model`に取り付けたものでないときと、`anim_index`や`frame_index`の番号のものがないとき、
///   時間と合成率が無限大か非数のとき: [`CoreError::InvalidArgument`]。設定は変わりません。
impl Dx {
    /// アニメーションをモデルに取り付けます。`MV1AttachAnim`に当たります。
    ///
    /// `anim_model`は、アニメーションを持つモデルです。`None`なら、`model`のアニメーションを使います。
    /// `anim_model`の値を破棄しても、取り付けたアニメーションは使えます。取り外すまで、`anim_model`の内容をメモリに残します。
    ///
    /// アニメーションが動かすフレームは、最上位のフレームから順に、同じ親を持つフレームどうしで対応させます。
    /// `name_check`が`true`なら名前が同じものを、`false`なら同じ順番のものを対応させます。
    /// 対応するものがないフレームと、その子孫は、動かしません。フレームの中のシェイプも、同じ方法で対応させます。
    /// `anim_model`が`None`なら、`name_check`は使いません。
    ///
    /// 取り付けた直後の再生する時間は0、合成率は1です。
    #[doc(alias = "MV1AttachAnim")]
    pub fn attach_model_anim(
        &self,
        model: &Model,
        anim_index: usize,
        anim_model: Option<&Model>,
        name_check: bool,
    ) -> Result<AttachedAnim, Error> {
        let inner = self.enter();
        let resource = model.0.get(inner)?;
        let (source, name_check) = match anim_model {
            Some(anim_model) => (&anim_model.0.get(inner)?.base, name_check),
            None => (&resource.base, false),
        };
        let data = source.data.borrow();
        check_index(ANIM_INDEX, anim_index, data.anim_sets().len())?;
        let playback =
            AnimPlayback::new(&resource.base.data.borrow(), &data, anim_index, name_check);
        let id = AttachedAnim::new();
        let mut animation = resource.animation.borrow_mut();
        animation.attached.push(Attached {
            id,
            playback,
            pose_cache: RefCell::default(),
            source: Rc::clone(source),
        });
        animation.locals = None;
        Ok(id)
    }

    /// 取り付けたアニメーションを取り外します。`MV1DetachAnim`に当たります。
    #[doc(alias = "MV1DetachAnim")]
    pub fn detach_model_anim(&self, model: &Model, anim: AttachedAnim) -> Result<(), Error> {
        let mut animation = model.0.get(self.enter())?.animation.borrow_mut();
        let position = animation.position(anim)?;
        animation.attached.remove(position);
        animation.locals = None;
        Ok(())
    }

    /// 再生する時間を設定します。`MV1SetAttachAnimTime`に当たります。
    ///
    /// 0より小さい時間は0に、アニメーションの全体の時間より大きい時間は全体の時間にします。
    #[doc(alias = "MV1SetAttachAnimTime")]
    pub fn set_model_attached_anim_time(
        &self,
        model: &Model,
        anim: AttachedAnim,
        time: f32,
    ) -> Result<(), Error> {
        check_finite("time", [time])?;
        self.update_attached_anim(model, anim, |playback| playback.set_time(time))
    }

    /// 再生する時間を返します。`MV1GetAttachAnimTime`に当たります。
    #[doc(alias = "MV1GetAttachAnimTime")]
    pub fn model_attached_anim_time(
        &self,
        model: &Model,
        anim: AttachedAnim,
    ) -> Result<f32, Error> {
        self.with_attached_anim(model, anim, AnimPlayback::time)
    }

    /// 取り付けたアニメーションの、全体の時間を返します。`MV1GetAttachAnimTotalTime`に当たります。
    #[doc(alias = "MV1GetAttachAnimTotalTime")]
    pub fn model_attached_anim_total_time(
        &self,
        model: &Model,
        anim: AttachedAnim,
    ) -> Result<f32, Error> {
        self.with_attached_anim(model, anim, AnimPlayback::max_time)
    }

    /// 合成率を、すべてのフレームに設定します。`MV1SetAttachAnimBlendRate`に当たります。
    ///
    /// [`Dx::set_model_attached_anim_blend_rate_to_frame`]の設定も、この値になります。
    #[doc(alias = "MV1SetAttachAnimBlendRate")]
    pub fn set_model_attached_anim_blend_rate(
        &self,
        model: &Model,
        anim: AttachedAnim,
        rate: f32,
    ) -> Result<(), Error> {
        check_finite("rate", [rate])?;
        self.update_attached_anim(model, anim, |playback| playback.set_blend_rate(rate))
    }

    /// 最後に[`Dx::set_model_attached_anim_blend_rate`]で設定した合成率を返します。`MV1GetAttachAnimBlendRate`に当たります。
    ///
    /// 設定していなければ、1を返します。
    #[doc(alias = "MV1GetAttachAnimBlendRate")]
    pub fn model_attached_anim_blend_rate(
        &self,
        model: &Model,
        anim: AttachedAnim,
    ) -> Result<f32, Error> {
        self.with_attached_anim(model, anim, AnimPlayback::blend_rate)
    }

    /// 1つのフレームの合成率を設定します。`MV1SetAttachAnimBlendRateToFrame`に当たります。
    ///
    /// `set_child`が`true`なら、すべての子孫のフレームにも設定します。
    #[doc(alias = "MV1SetAttachAnimBlendRateToFrame")]
    pub fn set_model_attached_anim_blend_rate_to_frame(
        &self,
        model: &Model,
        anim: AttachedAnim,
        frame_index: usize,
        rate: f32,
        set_child: bool,
    ) -> Result<(), Error> {
        check_finite("rate", [rate])?;
        self.update_attached_anim_frame(model, anim, frame_index, |playback, data| {
            playback.set_frame_blend_rate(data, frame_index, rate, set_child);
        })
    }

    /// 1つのフレームの合成率を返します。`MV1GetAttachAnimBlendRateToFrame`に当たります。
    #[doc(alias = "MV1GetAttachAnimBlendRateToFrame")]
    pub fn model_attached_anim_blend_rate_to_frame(
        &self,
        model: &Model,
        anim: AttachedAnim,
        frame_index: usize,
    ) -> Result<f32, Error> {
        self.with_attached_anim_frame(model, anim, frame_index, |playback| {
            playback.frame_blend_rate(frame_index)
        })
    }

    /// 1つのフレームだけで使う、再生する時間を設定します。`MV1SetAttachAnimTimeToFrame`に当たります。
    ///
    /// `None`なら設定を取り消し、[`Dx::set_model_attached_anim_time`]の時間に戻します。
    /// 0より小さい時間は0に、アニメーションの全体の時間より大きい時間は全体の時間にします。
    /// `set_child`が`true`なら、すべての子孫のフレームにも設定します。
    #[doc(alias = "MV1SetAttachAnimTimeToFrame")]
    pub fn set_model_attached_anim_time_to_frame(
        &self,
        model: &Model,
        anim: AttachedAnim,
        frame_index: usize,
        time: Option<f32>,
        set_child: bool,
    ) -> Result<(), Error> {
        check_finite("time", time)?;
        self.update_attached_anim_frame(model, anim, frame_index, |playback, data| {
            playback.set_frame_time(data, frame_index, time, set_child);
        })
    }

    /// 1つのフレームで再生する時間を返します。`MV1GetAttachAnimTimeToFrame`に当たります。
    ///
    /// フレームに設定した時間がなければ、全体の時間を返します。
    #[doc(alias = "MV1GetAttachAnimTimeToFrame")]
    pub fn model_attached_anim_time_to_frame(
        &self,
        model: &Model,
        anim: AttachedAnim,
        frame_index: usize,
    ) -> Result<f32, Error> {
        self.with_attached_anim_frame(model, anim, frame_index, |playback| {
            playback.frame_time(frame_index)
        })
    }

    /// 取り付けたアニメーションの、持ち主のモデルでの番号を返します。`MV1GetAttachAnim`に当たります。
    #[doc(alias = "MV1GetAttachAnim")]
    pub fn model_attached_anim_index(
        &self,
        model: &Model,
        anim: AttachedAnim,
    ) -> Result<usize, Error> {
        self.with_attached_anim(model, anim, AnimPlayback::anim_index)
    }

    /// 取り付けたアニメーションで、シェイプを動かすかを設定します。`MV1SetAttachAnimUseShapeFlag`に当たります。
    ///
    /// 既定値は`true`です。`false`にしても、フレームは動きます。
    #[doc(alias = "MV1SetAttachAnimUseShapeFlag")]
    pub fn set_model_attached_anim_use_shape_flag(
        &self,
        model: &Model,
        anim: AttachedAnim,
        use_shape: bool,
    ) -> Result<(), Error> {
        self.update_attached_anim(model, anim, |playback| playback.use_shape = use_shape)
    }

    /// 取り付けたアニメーションで、シェイプを動かすかを返します。`MV1GetAttachAnimUseShapeFlag`に当たります。
    #[doc(alias = "MV1GetAttachAnimUseShapeFlag")]
    pub fn model_attached_anim_use_shape_flag(
        &self,
        model: &Model,
        anim: AttachedAnim,
    ) -> Result<bool, Error> {
        self.with_attached_anim(model, anim, |playback| playback.use_shape)
    }

    /// 取り付けたアニメーションだけによる、親のフレームの座標での、フレームの位置を返します。
    /// `MV1GetAttachAnimFrameLocalPosition`に当たります。
    ///
    /// ほかのアニメーションや合成率は反映しません。アニメーションが動かさないフレームなら、`None`を返します。
    #[doc(alias = "MV1GetAttachAnimFrameLocalPosition")]
    pub fn model_attached_anim_frame_local_position(
        &self,
        model: &Model,
        anim: AttachedAnim,
        frame_index: usize,
    ) -> Result<Option<VectorD>, Error> {
        let matrix = self.model_attached_anim_frame_local_matrix(model, anim, frame_index)?;
        Ok(matrix.map(|matrix| matrix.translation_element()))
    }

    /// 取り付けたアニメーションだけによる、フレームの座標を親の座標に変える行列を返します。
    /// `MV1GetAttachAnimFrameLocalMatrix`に当たります。
    ///
    /// ほかのアニメーションや合成率は反映しません。アニメーションが動かさないフレームなら、`None`を返します。
    #[doc(alias = "MV1GetAttachAnimFrameLocalMatrix")]
    pub fn model_attached_anim_frame_local_matrix(
        &self,
        model: &Model,
        anim: AttachedAnim,
        frame_index: usize,
    ) -> Result<Option<MatrixD>, Error> {
        let resource = model.0.get(self.enter())?;
        let data = resource.base.data.borrow();
        check_index(FRAME_INDEX, frame_index, data.frames().len())?;
        let animation = resource.animation.borrow();
        let Attached {
            playback,
            pose_cache,
            source,
            ..
        } = animation.get(anim)?;
        let frame = &data.frames()[frame_index];
        let pose = playback.pose(
            &source.data.borrow(),
            frame_index,
            frame,
            &mut pose_cache.borrow_mut(),
        );
        Ok(pose.map(|pose| pose.local_matrix()))
    }
}

/// 3Dモデルが持つアニメーションの情報の関数です。
///
/// アニメーションは、いくつかのフレームの動きをまとめたものです。フレームごとに、位置や回転などの、
/// 値の種類ごとのキーの集まり(キーセット)を持ちます。キーセットには、モデル全体での番号が付いています。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// let player = dx.load_model("player.mv1")?;
/// for anim in 0..dx.model_anim_num(&player)? {
///     println!("{}", dx.model_anim_name(&player, anim)?);
///     for target in 0..dx.model_anim_target_frame_num(&player, anim)? {
///         let frame_name = dx.model_anim_target_frame_name(&player, anim, target)?;
///         for index in 0..dx.model_anim_target_frame_key_set_num(&player, anim, target)? {
///             let key_set = dx.model_anim_target_frame_key_set(&player, anim, target, index)?;
///             let data_type = dx.model_anim_key_set_data_type(&player, key_set)?;
///             let value = dx.model_anim_key_data_from_time(&player, key_set, 10.0)?;
///             println!("  {frame_name} {data_type:?} {value:?}");
///         }
///     }
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - 番号の表すものがないときと、時間が無限大か非数のとき: [`CoreError::InvalidArgument`]
impl Dx {
    /// アニメーションの数を返します。`MV1GetAnimNum`に当たります。
    #[doc(alias = "MV1GetAnimNum")]
    pub fn model_anim_num(&self, model: &Model) -> Result<usize, Error> {
        let base = &model.0.get(self.enter())?.base;
        Ok(base.data.borrow().anim_sets().len())
    }

    /// アニメーションの名前を返します。`MV1GetAnimName`に当たります。
    #[doc(alias = "MV1GetAnimName")]
    pub fn model_anim_name(&self, model: &Model, anim_index: usize) -> Result<String, Error> {
        Ok(self.model_anim_set(model, anim_index)?.name.clone())
    }

    /// アニメーションの名前を変えます。`MV1SetAnimName`に当たります。
    ///
    /// 名前は、[`Dx::duplicate_model`]で作ったモデルと共有しています。
    #[doc(alias = "MV1SetAnimName")]
    #[doc(alias = "MV1SetAnimNameWithStrLen")]
    pub fn set_model_anim_name(
        &self,
        model: &Model,
        anim_index: usize,
        name: &str,
    ) -> Result<(), Error> {
        let mut data = model.0.get(self.enter())?.base.data.borrow_mut();
        check_index(ANIM_INDEX, anim_index, data.anim_sets().len())?;
        data.set_anim_name(anim_index, name.to_owned());
        Ok(())
    }

    /// 名前が`name`のアニメーションの番号を返します。`MV1GetAnimIndex`に当たります。
    ///
    /// 複数あれば最初のものの番号を、なければ`None`を返します。
    #[doc(alias = "MV1GetAnimIndex")]
    #[doc(alias = "MV1GetAnimIndexWithStrLen")]
    pub fn search_model_anim(&self, model: &Model, name: &str) -> Result<Option<usize>, Error> {
        let data = model.0.get(self.enter())?.base.data.borrow();
        Ok(data.anim_sets().iter().position(|set| set.name == name))
    }

    /// アニメーションの全体の時間を返します。`MV1GetAnimTotalTime`に当たります。
    #[doc(alias = "MV1GetAnimTotalTime")]
    pub fn model_anim_total_time(&self, model: &Model, anim_index: usize) -> Result<f32, Error> {
        Ok(self.model_anim_set(model, anim_index)?.max_time)
    }

    /// アニメーションが動かすフレームの数を返します。`MV1GetAnimTargetFrameNum`に当たります。
    #[doc(alias = "MV1GetAnimTargetFrameNum")]
    pub fn model_anim_target_frame_num(
        &self,
        model: &Model,
        anim_index: usize,
    ) -> Result<usize, Error> {
        Ok(self.model_anim_set(model, anim_index)?.anims.len())
    }

    /// アニメーションが`target_index`番目に動かすフレームの名前を返します。`MV1GetAnimTargetFrameName`に当たります。
    #[doc(alias = "MV1GetAnimTargetFrameName")]
    pub fn model_anim_target_frame_name(
        &self,
        model: &Model,
        anim_index: usize,
        target_index: usize,
    ) -> Result<String, Error> {
        let frame = self.model_anim_target_frame(model, anim_index, target_index)?;
        self.model_frame_name(model, frame)
    }

    /// アニメーションが`target_index`番目に動かすフレームの番号を返します。`MV1GetAnimTargetFrame`に当たります。
    #[doc(alias = "MV1GetAnimTargetFrame")]
    pub fn model_anim_target_frame(
        &self,
        model: &Model,
        anim_index: usize,
        target_index: usize,
    ) -> Result<usize, Error> {
        let set = self.model_anim_set(model, anim_index)?;
        check_index(TARGET_INDEX, target_index, set.anims.len())?;
        Ok(set.anims[target_index].frame)
    }

    /// アニメーションが`target_index`番目に動かすフレームの、キーセットの数を返します。
    /// `MV1GetAnimTargetFrameKeySetNum`に当たります。
    #[doc(alias = "MV1GetAnimTargetFrameKeySetNum")]
    pub fn model_anim_target_frame_key_set_num(
        &self,
        model: &Model,
        anim_index: usize,
        target_index: usize,
    ) -> Result<usize, Error> {
        let set = self.model_anim_set(model, anim_index)?;
        check_index(TARGET_INDEX, target_index, set.anims.len())?;
        Ok(set.anims[target_index].key_sets.len())
    }

    /// アニメーションが`target_index`番目に動かすフレームの、`index`番目のキーセットの、モデル全体での番号を返します。
    /// `MV1GetAnimTargetFrameKeySet`に当たります。
    #[doc(alias = "MV1GetAnimTargetFrameKeySet")]
    pub fn model_anim_target_frame_key_set(
        &self,
        model: &Model,
        anim_index: usize,
        target_index: usize,
        index: usize,
    ) -> Result<usize, Error> {
        let num = self.model_anim_target_frame_key_set_num(model, anim_index, target_index)?;
        check_index("index", index, num)?;
        let table = model.0.get(self.enter())?.base.key_set_table();
        Ok(table.first_key_set(anim_index, target_index) + index)
    }

    /// モデル全体のキーセットの数を返します。`MV1GetAnimKeySetNum`に当たります。
    #[doc(alias = "MV1GetAnimKeySetNum")]
    pub fn model_anim_key_set_num(&self, model: &Model) -> Result<usize, Error> {
        Ok(model
            .0
            .get(self.enter())?
            .base
            .key_set_table()
            .key_set_num())
    }

    /// キーセットの、キーの値の形式を返します。`MV1GetAnimKeySetType`に当たります。
    #[doc(alias = "MV1GetAnimKeySetType")]
    pub fn model_anim_key_set_type(
        &self,
        model: &Model,
        key_set_index: usize,
    ) -> Result<AnimKeyType, Error> {
        self.with_model_anim_key_set(model, key_set_index, |key_set| key_set.keys.key_type())
    }

    /// キーセットが動かす値の種類を返します。`MV1GetAnimKeySetDataType`に当たります。
    #[doc(alias = "MV1GetAnimKeySetDataType")]
    pub fn model_anim_key_set_data_type(
        &self,
        model: &Model,
        key_set_index: usize,
    ) -> Result<AnimTarget, Error> {
        self.with_model_anim_key_set(model, key_set_index, |key_set| key_set.target)
    }

    /// キーセットの、キーの時刻の形式を返します。`MV1GetAnimKeySetTimeType`に当たります。
    #[doc(alias = "MV1GetAnimKeySetTimeType")]
    pub fn model_anim_key_set_time_type(
        &self,
        model: &Model,
        key_set_index: usize,
    ) -> Result<AnimKeyTimeType, Error> {
        self.with_model_anim_key_set(model, key_set_index, |key_set| key_set.times.time_type())
    }

    /// キーセットのキーの数を返します。`MV1GetAnimKeySetDataNum`に当たります。
    #[doc(alias = "MV1GetAnimKeySetDataNum")]
    pub fn model_anim_key_set_data_num(
        &self,
        model: &Model,
        key_set_index: usize,
    ) -> Result<usize, Error> {
        self.with_model_anim_key_set(model, key_set_index, |key_set| key_set.keys.len())
    }

    /// `key_index`番目のキーの時刻を返します。`MV1GetAnimKeyDataTime`に当たります。
    #[doc(alias = "MV1GetAnimKeyDataTime")]
    pub fn model_anim_key_data_time(
        &self,
        model: &Model,
        key_set_index: usize,
        key_index: usize,
    ) -> Result<f32, Error> {
        self.with_model_anim_key_set(model, key_set_index, |key_set| key_set.time(key_index))?
            .ok_or_else(|| missing_index(KEY_INDEX).into())
    }

    /// `time`以前の最後のキーの番号を返します。`MV1GetAnimKeyDataIndexFromTime`に当たります。
    ///
    /// 最初のキーより前の時刻なら0を、キーセットにキーがなければ`None`を返します。
    #[doc(alias = "MV1GetAnimKeyDataIndexFromTime")]
    pub fn model_anim_key_data_index_from_time(
        &self,
        model: &Model,
        key_set_index: usize,
        time: f32,
    ) -> Result<Option<usize>, Error> {
        check_finite("time", [time])?;
        self.with_model_anim_key_set(model, key_set_index, |key_set| key_set.key_index(time))
    }

    /// `key_index`番目のキーの値を返します。`MV1GetAnimKeyDataToLinear`、`MV1GetAnimKeyDataToVector`などに当たります。
    #[doc(alias = "MV1GetAnimKeyDataToQuaternion")]
    #[doc(alias = "MV1GetAnimKeyDataToVector")]
    #[doc(alias = "MV1GetAnimKeyDataToMatrix")]
    #[doc(alias = "MV1GetAnimKeyDataToFlat")]
    #[doc(alias = "MV1GetAnimKeyDataToLinear")]
    pub fn model_anim_key_data(
        &self,
        model: &Model,
        key_set_index: usize,
        key_index: usize,
    ) -> Result<AnimKey, Error> {
        self.with_model_anim_key_set(model, key_set_index, |key_set| key_set.key(key_index))?
            .ok_or_else(|| missing_index(KEY_INDEX).into())
    }

    /// `time`のときの値を返します。
    /// `MV1GetAnimKeyDataToLinearFromTime`、`MV1GetAnimKeyDataToVectorFromTime`などに当たります。
    ///
    /// 前後のキーを、クォータニオンなら球面線形補間、[`AnimKey::Flat`]なら補間なし(`time`以前の最後のキーの値)、
    /// ほかは成分ごとの線形補間で結びます。
    /// 最初のキーより前の時刻では最初のキーの値、最後のキーより後の時刻では最後のキーの値です。
    /// キーセットにキーがなければ、`None`を返します。
    #[doc(alias = "MV1GetAnimKeyDataToQuaternionFromTime")]
    #[doc(alias = "MV1GetAnimKeyDataToVectorFromTime")]
    #[doc(alias = "MV1GetAnimKeyDataToMatrixFromTime")]
    #[doc(alias = "MV1GetAnimKeyDataToFlatFromTime")]
    #[doc(alias = "MV1GetAnimKeyDataToLinearFromTime")]
    pub fn model_anim_key_data_from_time(
        &self,
        model: &Model,
        key_set_index: usize,
        time: f32,
    ) -> Result<Option<AnimKey>, Error> {
        check_finite("time", [time])?;
        self.with_model_anim_key_set(model, key_set_index, |key_set| key_set.key_from_time(time))
    }
}
