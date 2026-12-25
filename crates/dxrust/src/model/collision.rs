//! モデルとの当たり判定。

use dxrust_core::{
    Error as CoreError,
    geometry::{Capsule, Segment, Sphere, Triangle},
    math::Vector,
};
use dxrust_model::{Collision, ModelCollHit, ModelCollPoly, ModelPart};

use super::{Model, reference_mesh::ModelReferenceMeshOptions};
use crate::{
    Dx,
    Error,
    graphics::{check_finite, check_position},
};

/// 当たり判定に使う参照用メッシュの設定。
const MESH_OPTIONS: ModelReferenceMeshOptions = ModelReferenceMeshOptions {
    transform: true,
    position_only: true,
};

/// 座標が有限かを確かめる。
fn check_positions(name: &'static str, positions: &[Vector]) -> Result<(), CoreError> {
    (positions.iter()).try_for_each(|&position| check_position(name, position).map(drop))
}

/// 半径が0以上の有限の値かを確かめる。
fn check_radius(name: &'static str, radius: f32) -> Result<(), CoreError> {
    check_finite(name, [radius])?;
    if radius < 0.0 {
        let reason = "半径は0以上の値にしてください";
        return Err(CoreError::invalid_argument(name, reason));
    }
    Ok(())
}

impl Dx {
    /// `part`の当たり判定の情報を`check`に渡す。まだなければ、現在の状態で作る。
    fn with_model_coll_info<R>(
        &self,
        model: &Model,
        part: ModelPart,
        check: impl FnOnce(&Collision) -> R,
    ) -> Result<R, Error> {
        let resource = self.model_part(model, part)?;
        if !(resource.references.borrow().collisions).contains_key(&part) {
            self.refresh_model_coll_info(model, part)?;
        }
        let references = resource.references.borrow();
        let (_, collision) = &references.collisions[&part];
        Ok(check(collision))
    }
}

/// 3Dモデルとの当たり判定の関数です。
///
/// モデルの全体、フレーム、メッシュのどれかの三角形と、線分、球、カプセル、三角形の当たり判定をします。判定の方法は、
/// [`geometry`](crate::geometry)の関数と同じです。三角形の面には、表と裏のどちらからも当たります。
/// つぶれていて面の向きが決まらない三角形と、座標が`f32`で表せない三角形には当たりません。表示しない設定のメッシュにも当たります。
///
/// 判定には、三角形の位置を記録した情報を使います。情報は、最初に判定するときに自動で作り、モデルが範囲ごとに持ちます。
/// **モデルを動かした後は、[`Dx::refresh_model_coll_info`]を呼んでください。** 呼ばなければ、前の位置で判定します。
/// 情報は、[`Dx::duplicate_model`]で複製したモデルには引き継ぎません。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{
///     ModelPart,
///     Vector,
///     geometry::{Segment, Sphere},
/// };
///
/// let stage = dx.load_model("stage.mv1")?;
/// dx.set_model_position(&stage, Vector::new(0.0, -100.0, 0.0))?;
/// // ステージを動かしたので、当たり判定の情報を合わせる。
/// dx.refresh_model_coll_info(&stage, ModelPart::All)?;
///
/// // 足元の床を探す。
/// let line = Segment::new(Vector::new(0.0, 50.0, 0.0), Vector::new(0.0, -500.0, 0.0));
/// if let Some(hit) = dx.coll_check_model_line(&stage, ModelPart::All, line)? {
///     println!("床の高さ: {}", hit.position.y);
/// }
/// // 周りの壁を探す。
/// let sphere = Sphere::new(Vector::new(0.0, 50.0, 0.0), 40.0);
/// for hit in dx.coll_check_model_sphere(&stage, ModelPart::All, sphere)? {
///     println!("壁の向き: {:?}", hit.poly.normal);
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - `part`の番号の表すものがないとき: [`CoreError::InvalidArgument`]
/// - 図形の座標か半径が無限大か非数のときと、半径が負のとき: [`CoreError::InvalidArgument`]
/// - メモリが足りないとき: [`ModelError::OutOfMemory`](crate::ModelError::OutOfMemory)
impl Dx {
    /// 当たり判定の情報を、モデルの現在の状態で作り直します。`MV1SetupCollInfo`に当たります。
    ///
    /// 呼ばなくても、最初に判定するときに作ります。ゲームの途中で時間をかけないように、先に作っておくときに使います。
    /// 頂点が大きく動いて、[`Dx::refresh_model_coll_info`]の後の判定が遅くなったときに呼ぶと、速さが戻ります。
    /// 判定の結果は、どちらの関数でも同じです。
    #[doc(alias = "MV1SetupCollInfo")]
    pub fn setup_model_coll_info(&self, model: &Model, part: ModelPart) -> Result<(), Error> {
        let resource = self.model_part(model, part)?;
        if let Some((source, mesh)) = resource.make_reference_mesh(part, MESH_OPTIONS, None)? {
            let info = (source, Collision::new(mesh)?);
            resource
                .references
                .borrow_mut()
                .collisions
                .insert(part, info);
        }
        Ok(())
    }

    /// 当たり判定の情報を破棄します。`MV1TerminateCollInfo`に当たります。
    ///
    /// なければ何もしません。モデルを破棄するときも破棄するので、メモリを早く空けたいときだけ使います。
    #[doc(alias = "MV1TerminateCollInfo")]
    pub fn terminate_model_coll_info(&self, model: &Model, part: ModelPart) -> Result<(), Error> {
        let resource = self.model_part(model, part)?;
        resource.references.borrow_mut().collisions.remove(&part);
        Ok(())
    }

    /// 当たり判定の情報を、モデルの現在の状態に合わせます。`MV1RefreshCollInfo`に当たります。
    ///
    /// モデルの位置、フレーム、アニメーション、シェイプなどを変えた後と、物理演算の後に呼びます。まだ情報がなければ作ります。
    /// 前に合わせたときから変わっていなければ、何もしません。
    #[doc(alias = "MV1RefreshCollInfo")]
    pub fn refresh_model_coll_info(&self, model: &Model, part: ModelPart) -> Result<(), Error> {
        let resource = self.model_part(model, part)?;
        let mut references = resource.references.borrow_mut();
        let Some((last, collision)) = references.collisions.get_mut(&part) else {
            drop(references);
            return self.setup_model_coll_info(model, part);
        };
        if let Some((source, mesh)) =
            resource.make_reference_mesh(part, MESH_OPTIONS, Some(last))?
        {
            collision.refresh(mesh)?;
            *last = source;
        }
        Ok(())
    }

    /// 線分が当たる三角形のうち、始点から見て最初に当たるものを返します。`MV1CollCheck_Line`に当たります。
    ///
    /// 座標は、線分が三角形に当たる位置です。どの三角形にも当たらなければ`None`を返します。
    /// 同じ位置で複数の三角形に当たれば、番号が最も小さいものを返します。
    #[doc(alias = "MV1CollCheck_Line")]
    pub fn coll_check_model_line(
        &self,
        model: &Model,
        part: ModelPart,
        line: Segment,
    ) -> Result<Option<ModelCollHit>, Error> {
        check_positions("line", &[line.start, line.end])?;
        self.with_model_coll_info(model, part, |info| info.check_line_nearest(line))
    }

    /// 線分が当たる三角形を、すべて返します。`MV1CollCheck_LineDim`に当たります。
    ///
    /// 三角形の番号の順に並びます。座標は、線分が三角形に当たる位置です。
    ///
    /// `MV1_COLL_RESULT_POLY_DIM`の代わりに`Vec`を返します。`MV1CollResultPolyDimTerminate`に当たる、破棄する関数はありません。
    /// `MV1CollCheck_GetResultPoly`の代わりに、添え字か`iter`を使ってください。
    #[doc(alias = "MV1CollCheck_LineDim")]
    #[doc(alias = "MV1CollCheck_GetResultPoly")]
    #[doc(alias = "MV1CollResultPolyDimTerminate")]
    #[doc(alias = "MV1_COLL_RESULT_POLY_DIM")]
    pub fn coll_check_model_line_dim(
        &self,
        model: &Model,
        part: ModelPart,
        line: Segment,
    ) -> Result<Vec<ModelCollHit>, Error> {
        check_positions("line", &[line.start, line.end])?;
        self.with_model_coll_info(model, part, |info| info.check_line(line))
    }

    /// 球が当たる三角形を、すべて返します。`MV1CollCheck_Sphere`に当たります。
    ///
    /// 三角形の番号の順に並びます。座標は、三角形の上の、球の中心に最も近い点です。
    #[doc(alias = "MV1CollCheck_Sphere")]
    pub fn coll_check_model_sphere(
        &self,
        model: &Model,
        part: ModelPart,
        sphere: Sphere,
    ) -> Result<Vec<ModelCollHit>, Error> {
        check_positions("sphere", &[sphere.center])?;
        check_radius("sphere", sphere.radius)?;
        self.with_model_coll_info(model, part, |info| info.check_sphere(sphere))
    }

    /// カプセルが当たる三角形を、すべて返します。`MV1CollCheck_Capsule`に当たります。
    ///
    /// 三角形の番号の順に並びます。座標は、三角形の上の、カプセルの中心の線分に最も近い点です。
    #[doc(alias = "MV1CollCheck_Capsule")]
    pub fn coll_check_model_capsule(
        &self,
        model: &Model,
        part: ModelPart,
        capsule: Capsule,
    ) -> Result<Vec<ModelCollHit>, Error> {
        check_positions("capsule", &[capsule.segment.start, capsule.segment.end])?;
        check_radius("capsule", capsule.radius)?;
        self.with_model_coll_info(model, part, |info| info.check_capsule(capsule))
    }

    /// 三角形が当たるモデルの三角形を、すべて返します。`MV1CollCheck_Triangle`に当たります。
    ///
    /// 三角形の番号の順に並びます。
    #[doc(alias = "MV1CollCheck_Triangle")]
    pub fn coll_check_model_triangle(
        &self,
        model: &Model,
        part: ModelPart,
        triangle: Triangle,
    ) -> Result<Vec<ModelCollPoly>, Error> {
        check_positions("triangle", &triangle.positions)?;
        self.with_model_coll_info(model, part, |info| info.check_triangle(triangle))
    }
}
