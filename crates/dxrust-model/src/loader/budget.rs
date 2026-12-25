use super::Result;
use crate::ModelError;

/// 頂点やキーなどの個数の合計の、ファイルの大きさを超えてよい分。
///
/// 同じものを名前で何度も参照したり、鏡に映したりしなければ、合計は、ファイルの大きさをほとんど超えない。
const COPY_MAX_NUM: usize = 1 << 22;

/// メッシュや材質やフレームの1つを、頂点などの何個分と数えるか。
///
/// 内容が空でも、1つごとに数百バイトのメモリを使う。三角形が1つだけのメッシュも、ファイルでは100バイト程度になる。
pub const MESH_COST: usize = 100;

/// これから加えられる、頂点やキーなどの個数。
pub struct Budget {
    remaining: usize,
}

impl Budget {
    /// `file_size`は、読み込むファイルのバイト数。
    pub const fn new(file_size: usize) -> Self {
        Self {
            remaining: file_size.saturating_add(COPY_MAX_NUM),
        }
    }

    /// 頂点やキーなどを`num`個加えることを数える。
    pub fn charge(&mut self, num: usize) -> Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(num)
            .ok_or(ModelError::TooLarge {
                reason: "メッシュの頂点や、アニメーションのキーなどの個数",
            })?;
        Ok(())
    }
}
