//! MV1以外の形式の読み込み。

mod mmd;
mod mmd_ik;
mod mmd_physics;
mod pmd;
mod pmx;
mod vmd;
mod x;

use dxrust_core::CharCodeFormat;

pub use self::{
    mmd::VmdMotion,
    mmd_physics::VmdGravity,
    pmd::load_pmd,
    pmx::load_pmx,
    vmd::load_vmd,
    x::load_x,
};
use crate::{ModelError, mv1::reader::decode_lossy};

type Result<T> = std::result::Result<T, ModelError>;

/// 3Dモデルのファイルの形式です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ModelFormat {
    /// MV1。[`load_mv1`](crate::load_mv1)で読みます。
    Mv1,
    /// PMD。[`load_pmd`]で読みます。
    Pmd,
    /// PMX。[`load_pmx`]で読みます。
    Pmx,
    /// VMD。[`load_vmd`]で読みます。
    Vmd,
    /// Xファイル。[`load_x`]で読みます。
    X,
}

impl ModelFormat {
    /// ファイルの内容の先頭から、形式を判定します。対応する形式でなければ`None`を返します。
    ///
    /// ```
    /// # use dxrust_model::ModelFormat;
    /// assert_eq!(ModelFormat::detect(b"Pmd\0\0\x80\x3f"), Some(ModelFormat::Pmd));
    /// assert_eq!(ModelFormat::detect(b"PNG"), None);
    /// ```
    pub fn detect(file_image: &[u8]) -> Option<Self> {
        let formats: [(&[u8], Self); 5] = [
            (crate::mv1::layout::MAGIC, Self::Mv1),
            (pmd::MAGIC, Self::Pmd),
            (pmx::MAGIC, Self::Pmx),
            (vmd::MAGIC, Self::Vmd),
            (x::MAGIC, Self::X),
        ];
        formats
            .into_iter()
            .find(|(magic, _)| file_image.starts_with(magic))
            .map(|(_, format)| format)
    }
}

/// 長さの決まった欄にある名前の、ヌル文字の前まで。ヌル文字の後には、意味のない値が残っていることがある。
fn trim_name(field: &[u8]) -> &[u8] {
    let length = field.iter().position(|&byte| byte == 0);
    &field[..length.unwrap_or(field.len())]
}

fn decode_name(name: &[u8]) -> Result<String> {
    decode_lossy(name, CharCodeFormat::ShiftJis)
}
