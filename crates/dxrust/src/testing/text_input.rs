//! IMEのための機能。

use std::time::Duration;

use crate::{
    Dx,
    Error,
    ImeInputMode,
    text_input::{Candidates, RawComposition},
};

/// IMEから得た値の代わりに使う、入力中の文字列。
#[derive(Debug, Clone, Default)]
pub struct ImeComposition<'a> {
    pub text: &'a str,
    /// カーソルの位置。以下の位置は、UTF-16の単位で表します。
    pub cursor: usize,
    /// 文節の境目。先頭の0と、末尾の長さを含めます。
    pub clauses: &'a [u32],
    /// 1単位ごとの属性(`ATTR_…`)。
    pub attributes: &'a [u8],
    /// 変換候補の一覧と、選んでいる候補の番号。
    pub candidates: Option<(&'a [&'a str], usize)>,
}

impl ImeComposition<'_> {
    fn raw(&self) -> RawComposition {
        RawComposition {
            text: self.text.encode_utf16().collect(),
            cursor: self.cursor,
            clauses: self.clauses.to_vec(),
            attributes: self.attributes.to_vec(),
        }
    }
}

/// `WM_IME_COMPOSITION`で、確定した文字列`result`と、`composition`の入力中の文字列を受け取ったときの処理をします。
///
/// `composition`の変換候補は使いません。
pub fn receive_ime_composition(dx: &Dx, result: Option<&str>, composition: &ImeComposition<'_>) {
    let result = result.map(|result| result.encode_utf16().collect::<Vec<_>>());
    dx.enter()
        .receive_composition(result.as_deref(), &composition.raw());
}

/// カーソルを表示してから、`elapsed`だけたったことにします。
pub fn set_cursor_brink_elapsed(dx: &Dx, elapsed: Duration) {
    dx.enter().text_input.set_brink_elapsed(elapsed);
}

/// IMEで入力中の文字列と変換候補を設定します。
pub fn set_ime_composition(dx: &Dx, composition: &ImeComposition<'_>) {
    let candidates = composition.candidates.map(|(list, selected)| {
        Candidates::new(
            list.iter().map(|text| (*text).to_owned()).collect(),
            selected,
        )
    });
    dx.enter()
        .text_input
        .set_ime_composition(&composition.raw(), candidates);
}

/// 変換候補をTSFから得る状態かを返します。
pub fn uses_tsf(dx: &Dx) -> bool {
    dx.enter().text_input.uses_tsf()
}

/// 実際のIMEの状態によらずに、`mode`の名前を[`Dx::draw_key_input_mode_string`]と同じように描きます。
pub fn draw_ime_mode(dx: &Dx, x: i32, y: i32, mode: ImeInputMode) -> Result<(), Error> {
    dx.draw_input_mode(x, y, mode)
}
