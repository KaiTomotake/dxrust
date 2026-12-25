//! テキスト形式のXファイルを書く処理。

use dxrust_core::math::{Matrix, Vector};

use super::Result;
use crate::ModelError;

/// 字下げの深さの上限。深い階層で、空白だけのためにファイルが大きくならないようにする。
const INDENT_MAX: usize = 16;

/// ファイルの大きさの上限。
///
/// 32ビットの環境でも、`Vec`が2倍ずつ広がる途中で失敗しない大きさにする。
pub const FILE_MAX_SIZE: usize = 1 << 30;

pub struct Writer {
    file: Vec<u8>,
    max_size: usize,
    /// `max_size`を超えて、続きを捨てたか。
    is_too_large: bool,
    depth: usize,
    /// 書いた値が、全て有限か。
    is_finite: bool,
}

impl Writer {
    pub fn new(max_size: usize) -> Self {
        Self {
            file: b"xof 0303txt 0032\n".to_vec(),
            max_size,
            is_too_large: false,
            depth: 0,
            is_finite: true,
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        if self.is_too_large || bytes.len() > self.max_size.saturating_sub(self.file.len()) {
            self.is_too_large = true;
        } else {
            self.file.extend_from_slice(bytes);
        }
    }

    /// これまでに書いた内容が、上限を超えていないことを確かめる。
    pub fn check_size(&self) -> Result<()> {
        if self.is_too_large {
            Err(ModelError::TooLarge {
                reason: "保存するXファイルの大きさ",
            })
        } else {
            Ok(())
        }
    }

    /// ファイルの内容を返す。
    pub fn finish(self) -> Result<Vec<u8>> {
        self.check_size()?;
        if self.is_finite {
            Ok(self.file)
        } else {
            Err(ModelError::Unsupported {
                reason: "有限でない値",
            })
        }
    }

    fn indent(&mut self) {
        self.push(&[b'\t'; INDENT_MAX][..self.depth.min(INDENT_MAX)]);
    }

    /// 1行に、`parts`をつなげて書く。
    pub fn line(&mut self, parts: &[&[u8]]) {
        self.indent();
        for part in parts {
            self.push(part);
        }
        self.push(b"\n");
    }

    pub fn text(&mut self, text: &str) {
        self.push(text.as_bytes());
    }

    /// オブジェクトの始まりを書く。名前がなければ、`name`を空にする。
    pub fn open(&mut self, template: &str, name: &[u8]) {
        let space: &[u8] = if name.is_empty() { b"" } else { b" " };
        self.line(&[template.as_bytes(), space, name, b" {"]);
        self.depth += 1;
    }

    pub fn close(&mut self) {
        self.depth -= 1;
        self.line(&[b"}"]);
    }

    /// 整数の値を1行に書く。
    pub fn count(&mut self, count: usize) {
        self.line(&[count.to_string().as_bytes(), b";"]);
    }

    /// 値を1行に1つずつ書く。値の後には`,`を、最後の値の後には`;`を付ける。
    pub fn list<T>(
        &mut self,
        items: impl IntoIterator<Item = T, IntoIter: ExactSizeIterator>,
        mut write: impl FnMut(&mut Self, T),
    ) {
        let mut items = items.into_iter();
        while let Some(item) = items.next() {
            self.indent();
            write(self, item);
            self.text(if items.len() == 0 { ";\n" } else { ",\n" });
        }
    }

    /// 読み直すと同じ値になる、最も短い10進数で書く。
    pub fn float(&mut self, value: f32) {
        self.is_finite &= value.is_finite();
        let text = value.to_string();
        self.text(&text);
        if !text.contains('.') {
            self.text(".0");
        }
    }

    /// 値を1行に書く。値の間には`separator`を、最後には`end`を付ける。
    pub fn floats(&mut self, values: impl IntoIterator<Item = f32>, separator: &str, end: &str) {
        self.indent();
        self.float_values(values, separator);
        self.text(end);
        self.text("\n");
    }

    fn float_values(&mut self, values: impl IntoIterator<Item = f32>, separator: &str) {
        for (index, value) in values.into_iter().enumerate() {
            if index > 0 {
                self.text(separator);
            }
            self.float(value);
        }
    }

    pub fn vector(&mut self, Vector { x, y, z }: Vector) {
        self.float_values([x, y, z], ";");
        self.text(";");
    }

    /// 行列の値を、行の順に`,`で区切って書く。
    pub fn matrix_values(&mut self, matrix: &Matrix) {
        self.float_values(matrix.m.into_iter().flatten(), ",");
    }

    /// 行列を1行に書く。
    pub fn matrix(&mut self, matrix: &Matrix) {
        self.floats(matrix.m.into_iter().flatten(), ",", ";;");
    }
}
