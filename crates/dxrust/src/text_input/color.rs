//! 入力欄とIMEの表示に使う色。

use dxrust_core::ColorU8;

use crate::StringColor;

/// 入力欄と、IMEで入力中の文字列の色です。[`Dx::set_key_input_string_color`](crate::Dx::set_key_input_string_color)に渡します。
///
/// 縁の色は、縁のあるフォントだけで使います。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{KeyInputStringColor, get_color};
///
/// dx.set_key_input_string_color(&KeyInputStringColor {
///     normal_str: get_color(0, 0, 0).into(),
///     normal_cursor: get_color(0, 0, 0),
///     ..Default::default()
/// });
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyInputStringColor {
    /// 入力欄の文字列。既定値は、本体が白、縁が黒です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_NORMAL_STR")]
    #[doc(alias = "DX_KEYINPSTRCOLOR_NORMAL_STR_EDGE")]
    pub normal_str: StringColor,
    /// 入力欄のカーソル。既定値は白です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_NORMAL_CURSOR")]
    pub normal_cursor: ColorU8,
    /// 選択範囲の文字列。既定値は、本体が黒、縁が(128, 128, 128)です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_SELECT_STR")]
    #[doc(alias = "DX_KEYINPSTRCOLOR_SELECT_STR_EDGE")]
    pub select_str: StringColor,
    /// 選択範囲の背景。既定値は白です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_SELECT_STR_BACK")]
    pub select_str_back: ColorU8,
    /// IMEで入力中の文字列。既定値は黒です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_STR")]
    pub ime_str: ColorU8,
    /// IMEで入力中の文字列の縁。`None`(既定値)なら、背景と同じ色です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_STR_EDGE")]
    pub ime_str_edge: Option<ColorU8>,
    /// IMEで入力中の文字列の背景。既定値は(255, 255, 0)です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_STR_BACK")]
    pub ime_str_back: ColorU8,
    /// IMEで入力中のカーソル。既定値は(0, 255, 255)です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_CURSOR")]
    pub ime_cursor: ColorU8,
    /// IMEで入力中の文字列の、文節ごとの下線。既定値は白です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_LINE")]
    pub ime_line: ColorU8,
    /// 変換の対象の文字列。既定値は黒です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_SELECT_STR")]
    pub ime_select_str: ColorU8,
    /// 変換の対象の文字列の縁。`None`(既定値)なら、背景と同じ色です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_SELECT_STR_EDGE")]
    pub ime_select_str_edge: Option<ColorU8>,
    /// 変換の対象の文字列の背景。既定値は(255, 0, 0)です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_SELECT_STR_BACK")]
    pub ime_select_str_back: ColorU8,
    /// 変換候補の文字列。既定値は、本体が白、縁が黒です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_CONV_WIN_STR")]
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_CONV_WIN_STR_EDGE")]
    pub ime_conv_win_str: StringColor,
    /// 選んでいる変換候補の文字列。既定値は、本体が(255, 0, 0)、縁が黒です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_CONV_WIN_SELECT_STR")]
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_CONV_WIN_SELECT_STR_EDGE")]
    pub ime_conv_win_select_str: StringColor,
    /// 選んでいる変換候補の背景。`None`(既定値)なら、候補の一覧の背景のままです。
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_CONV_WIN_SELECT_STR_BACK")]
    pub ime_conv_win_select_str_back: Option<ColorU8>,
    /// 変換候補の一覧の枠。既定値は(255, 255, 0)です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_CONV_WIN_EDGE")]
    pub ime_conv_win_edge: ColorU8,
    /// 変換候補の一覧の背景。既定値は黒です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_CONV_WIN_BACK")]
    pub ime_conv_win_back: ColorU8,
    /// 入力モードの文字列。既定値は、本体が(255, 255, 20)、縁が黒です。
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_MODE_STR")]
    #[doc(alias = "DX_KEYINPSTRCOLOR_IME_MODE_STR_EDGE")]
    pub ime_mode_str: StringColor,
}

impl Default for KeyInputStringColor {
    fn default() -> Self {
        let rgb = |r, g, b| ColorU8::new(r, g, b, 255);
        let (black, white) = (rgb(0, 0, 0), rgb(255, 255, 255));
        let (red, yellow) = (rgb(255, 0, 0), rgb(255, 255, 0));
        Self {
            normal_str: (white, black).into(),
            normal_cursor: white,
            select_str: (black, rgb(128, 128, 128)).into(),
            select_str_back: white,
            ime_str: black,
            ime_str_edge: None,
            ime_str_back: yellow,
            ime_cursor: rgb(0, 255, 255),
            ime_line: white,
            ime_select_str: black,
            ime_select_str_edge: None,
            ime_select_str_back: red,
            ime_conv_win_str: (white, black).into(),
            ime_conv_win_select_str: (red, black).into(),
            ime_conv_win_select_str_back: None,
            ime_conv_win_edge: yellow,
            ime_conv_win_back: black,
            ime_mode_str: (rgb(255, 255, 20), black).into(),
        }
    }
}
