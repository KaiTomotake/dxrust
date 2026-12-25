//! キーの種類と、キーボードの状態。

use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY,
    VK_0,
    VK_1,
    VK_2,
    VK_3,
    VK_4,
    VK_5,
    VK_6,
    VK_7,
    VK_8,
    VK_9,
    VK_A,
    VK_ADD,
    VK_APPS,
    VK_B,
    VK_BACK,
    VK_C,
    VK_CAPITAL,
    VK_CONVERT,
    VK_D,
    VK_DECIMAL,
    VK_DELETE,
    VK_DIVIDE,
    VK_DOWN,
    VK_E,
    VK_END,
    VK_ESCAPE,
    VK_F,
    VK_F1,
    VK_F2,
    VK_F3,
    VK_F4,
    VK_F5,
    VK_F6,
    VK_F7,
    VK_F8,
    VK_F9,
    VK_F10,
    VK_F11,
    VK_F12,
    VK_G,
    VK_H,
    VK_HOME,
    VK_I,
    VK_INSERT,
    VK_J,
    VK_K,
    VK_L,
    VK_LCONTROL,
    VK_LEFT,
    VK_LMENU,
    VK_LSHIFT,
    VK_LWIN,
    VK_M,
    VK_MULTIPLY,
    VK_N,
    VK_NEXT,
    VK_NONCONVERT,
    VK_NUMLOCK,
    VK_NUMPAD0,
    VK_NUMPAD1,
    VK_NUMPAD2,
    VK_NUMPAD3,
    VK_NUMPAD4,
    VK_NUMPAD5,
    VK_NUMPAD6,
    VK_NUMPAD7,
    VK_NUMPAD8,
    VK_NUMPAD9,
    VK_O,
    VK_OEM_1,
    VK_OEM_2,
    VK_OEM_3,
    VK_OEM_4,
    VK_OEM_5,
    VK_OEM_6,
    VK_OEM_7,
    VK_OEM_8,
    VK_OEM_102,
    VK_OEM_COMMA,
    VK_OEM_COPY,
    VK_OEM_ENLW,
    VK_OEM_MINUS,
    VK_OEM_PERIOD,
    VK_OEM_PLUS,
    VK_P,
    VK_PAUSE,
    VK_PRIOR,
    VK_Q,
    VK_R,
    VK_RCONTROL,
    VK_RETURN,
    VK_RIGHT,
    VK_RMENU,
    VK_RSHIFT,
    VK_RWIN,
    VK_S,
    VK_SCROLL,
    VK_SNAPSHOT,
    VK_SPACE,
    VK_SUBTRACT,
    VK_T,
    VK_TAB,
    VK_U,
    VK_UP,
    VK_V,
    VK_W,
    VK_X,
    VK_Y,
    VK_Z,
};

use crate::{Dx, Error};

macro_rules! key_input {
    ($($(#[$doc:meta])* $name:ident = $code:literal, $virtual_key:ident;)*) => {
        /// キーの種類です。DxLibの`KEY_INPUT_A`などに当たります。
        ///
        /// 記号のキーの名前は、日本語配列のキーボードに合わせています。
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(u8)]
        pub enum KeyInput {
            $($(#[$doc])* $name = $code,)*
        }

        impl KeyInput {
            /// すべてのキーです。[`KeyInput::code`]の小さい順に並びます。
            pub const ALL: &[Self] = &[$(Self::$name),*];

            /// Windowsの仮想キーコードを返します。`ConvertKeyCodeToVirtualKey`に当たります。
            pub const fn virtual_key(self) -> VIRTUAL_KEY {
                match self {
                    $(Self::$name => $virtual_key,)*
                }
            }
        }
    };
}

key_input! {
    /// Escキーです。
    Escape = 0x01, VK_ESCAPE;
    /// 1キーです。
    Key1 = 0x02, VK_1;
    /// 2キーです。
    Key2 = 0x03, VK_2;
    /// 3キーです。
    Key3 = 0x04, VK_3;
    /// 4キーです。
    Key4 = 0x05, VK_4;
    /// 5キーです。
    Key5 = 0x06, VK_5;
    /// 6キーです。
    Key6 = 0x07, VK_6;
    /// 7キーです。
    Key7 = 0x08, VK_7;
    /// 8キーです。
    Key8 = 0x09, VK_8;
    /// 9キーです。
    Key9 = 0x0A, VK_9;
    /// 0キーです。
    Key0 = 0x0B, VK_0;
    /// `-`キーです。
    Minus = 0x0C, VK_OEM_MINUS;
    /// BackSpaceキーです。
    Back = 0x0E, VK_BACK;
    /// Tabキーです。
    Tab = 0x0F, VK_TAB;
    /// Qキーです。
    Q = 0x10, VK_Q;
    /// Wキーです。
    W = 0x11, VK_W;
    /// Eキーです。
    E = 0x12, VK_E;
    /// Rキーです。
    R = 0x13, VK_R;
    /// Tキーです。
    T = 0x14, VK_T;
    /// Yキーです。
    Y = 0x15, VK_Y;
    /// Uキーです。
    U = 0x16, VK_U;
    /// Iキーです。
    I = 0x17, VK_I;
    /// Oキーです。
    O = 0x18, VK_O;
    /// Pキーです。
    P = 0x19, VK_P;
    /// `[`キーです。
    LBracket = 0x1A, VK_OEM_4;
    /// `]`キーです。
    RBracket = 0x1B, VK_OEM_6;
    /// Enterキーです。
    Return = 0x1C, VK_RETURN;
    /// 左Ctrlキーです。
    LControl = 0x1D, VK_LCONTROL;
    /// Aキーです。
    A = 0x1E, VK_A;
    /// Sキーです。
    S = 0x1F, VK_S;
    /// Dキーです。
    D = 0x20, VK_D;
    /// Fキーです。
    F = 0x21, VK_F;
    /// Gキーです。
    G = 0x22, VK_G;
    /// Hキーです。
    H = 0x23, VK_H;
    /// Jキーです。
    J = 0x24, VK_J;
    /// Kキーです。
    K = 0x25, VK_K;
    /// Lキーです。
    L = 0x26, VK_L;
    /// `;`キーです。
    Semicolon = 0x27, VK_OEM_PLUS;
    /// `` ` ``キーです。
    Grave = 0x29, VK_OEM_8;
    /// 左Shiftキーです。
    LShift = 0x2A, VK_LSHIFT;
    /// 「ろ」の位置にある`\`キーです。
    Backslash = 0x2B, VK_OEM_102;
    /// Zキーです。
    Z = 0x2C, VK_Z;
    /// Xキーです。
    X = 0x2D, VK_X;
    /// Cキーです。
    C = 0x2E, VK_C;
    /// Vキーです。
    V = 0x2F, VK_V;
    /// Bキーです。
    B = 0x30, VK_B;
    /// Nキーです。
    N = 0x31, VK_N;
    /// Mキーです。
    M = 0x32, VK_M;
    /// `,`キーです。
    Comma = 0x33, VK_OEM_COMMA;
    /// `.`キーです。
    Period = 0x34, VK_OEM_PERIOD;
    /// `/`キーです。
    Slash = 0x35, VK_OEM_2;
    /// 右Shiftキーです。
    RShift = 0x36, VK_RSHIFT;
    /// テンキーの`*`キーです。
    Multiply = 0x37, VK_MULTIPLY;
    /// 左Altキーです。
    LAlt = 0x38, VK_LMENU;
    /// スペースキーです。
    Space = 0x39, VK_SPACE;
    /// CapsLockキーです。
    CapsLock = 0x3A, VK_CAPITAL;
    /// F1キーです。
    F1 = 0x3B, VK_F1;
    /// F2キーです。
    F2 = 0x3C, VK_F2;
    /// F3キーです。
    F3 = 0x3D, VK_F3;
    /// F4キーです。
    F4 = 0x3E, VK_F4;
    /// F5キーです。
    F5 = 0x3F, VK_F5;
    /// F6キーです。
    F6 = 0x40, VK_F6;
    /// F7キーです。
    F7 = 0x41, VK_F7;
    /// F8キーです。
    F8 = 0x42, VK_F8;
    /// F9キーです。
    F9 = 0x43, VK_F9;
    /// F10キーです。
    F10 = 0x44, VK_F10;
    /// テンキーのNumLockキーです。
    NumLock = 0x45, VK_NUMLOCK;
    /// ScrollLockキーです。
    Scroll = 0x46, VK_SCROLL;
    /// テンキーの7キーです。
    NumPad7 = 0x47, VK_NUMPAD7;
    /// テンキーの8キーです。
    NumPad8 = 0x48, VK_NUMPAD8;
    /// テンキーの9キーです。
    NumPad9 = 0x49, VK_NUMPAD9;
    /// テンキーの`-`キーです。
    Subtract = 0x4A, VK_SUBTRACT;
    /// テンキーの4キーです。
    NumPad4 = 0x4B, VK_NUMPAD4;
    /// テンキーの5キーです。
    NumPad5 = 0x4C, VK_NUMPAD5;
    /// テンキーの6キーです。
    NumPad6 = 0x4D, VK_NUMPAD6;
    /// テンキーの`+`キーです。
    Add = 0x4E, VK_ADD;
    /// テンキーの1キーです。
    NumPad1 = 0x4F, VK_NUMPAD1;
    /// テンキーの2キーです。
    NumPad2 = 0x50, VK_NUMPAD2;
    /// テンキーの3キーです。
    NumPad3 = 0x51, VK_NUMPAD3;
    /// テンキーの0キーです。
    NumPad0 = 0x52, VK_NUMPAD0;
    /// テンキーの`.`キーです。
    Decimal = 0x53, VK_DECIMAL;
    /// F11キーです。
    F11 = 0x57, VK_F11;
    /// F12キーです。
    F12 = 0x58, VK_F12;
    /// カナキーです。
    Kana = 0x70, VK_OEM_COPY;
    /// 変換キーです。
    Convert = 0x79, VK_CONVERT;
    /// 無変換キーです。
    NoConvert = 0x7B, VK_NONCONVERT;
    /// 円記号(¥)のキーです。
    Yen = 0x7D, VK_OEM_5;
    /// `^`キーです。
    PrevTrack = 0x90, VK_OEM_7;
    /// `@`キーです。
    At = 0x91, VK_OEM_3;
    /// `:`キーです。
    Colon = 0x92, VK_OEM_1;
    /// 半角/全角(漢字)キーです。
    Kanji = 0x94, VK_OEM_ENLW;
    /// テンキーのEnterキーです。
    NumPadEnter = 0x9C, VK_RETURN;
    /// 右Ctrlキーです。
    RControl = 0x9D, VK_RCONTROL;
    /// テンキーの`/`キーです。
    Divide = 0xB5, VK_DIVIDE;
    /// PrintScreenキーです。
    SysRq = 0xB7, VK_SNAPSHOT;
    /// 右Altキーです。
    RAlt = 0xB8, VK_RMENU;
    /// Pauseキーです。
    Pause = 0xC5, VK_PAUSE;
    /// Homeキーです。
    Home = 0xC7, VK_HOME;
    /// 上キーです。
    Up = 0xC8, VK_UP;
    /// PageUpキーです。
    PgUp = 0xC9, VK_PRIOR;
    /// 左キーです。
    Left = 0xCB, VK_LEFT;
    /// 右キーです。
    Right = 0xCD, VK_RIGHT;
    /// Endキーです。
    End = 0xCF, VK_END;
    /// 下キーです。
    Down = 0xD0, VK_DOWN;
    /// PageDownキーです。
    PgDn = 0xD1, VK_NEXT;
    /// Insertキーです。
    Insert = 0xD2, VK_INSERT;
    /// Deleteキーです。
    Delete = 0xD3, VK_DELETE;
    /// 左Winキーです。
    LWin = 0xDB, VK_LWIN;
    /// 右Winキーです。
    RWin = 0xDC, VK_RWIN;
    /// アプリケーションメニューキーです。
    Apps = 0xDD, VK_APPS;
}

impl KeyInput {
    /// DxLibの`KEY_INPUT_A`などと同じ値を返します。
    pub const fn code(self) -> u8 {
        self as u8
    }

    /// DxLibの`KEY_INPUT_A`などと同じ値からキーを得ます。対応するキーがなければ`None`です。
    pub fn from_code(code: u8) -> Option<Self> {
        let index = Self::ALL.binary_search_by_key(&code, |key| key.code());
        index.ok().map(|index| Self::ALL[index])
    }

    /// Windowsの仮想キーコードからキーを得ます。`ConvertVirtualKeyToKeyCode`に当たります。
    ///
    /// 対応するキーがなければ`None`です。`VK_RETURN`は[`KeyInput::Return`]になります。
    pub fn from_virtual_key(virtual_key: VIRTUAL_KEY) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|key| key.virtual_key() == virtual_key)
    }

    /// [`Dx::check_hit_key_all`]で調べないキーか。押していなくても、押されたままになることがある。
    pub(super) fn is_ignored_by_check_all(self) -> bool {
        matches!(self, Self::Kanji | Self::CapsLock | Self::Kana)
    }
}

/// 押されているキーの集まりです。[`Dx::hit_key_state_all`]が返します。
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct HitKeys {
    /// [`KeyInput::code`]の番号のビット。
    bits: [u128; 2],
}

impl HitKeys {
    /// キーが押されているかを返します。
    pub fn is_hit(&self, key: KeyInput) -> bool {
        let (index, bit) = position(key);
        self.bits[index] & bit != 0
    }

    /// 押されているキーを、[`KeyInput::code`]の小さい順に返します。
    pub fn iter(&self) -> impl Iterator<Item = KeyInput> + use<> {
        let keys = *self;
        KeyInput::ALL
            .iter()
            .copied()
            .filter(move |key| keys.is_hit(*key))
    }

    /// 1つも押されていないかを返します。
    pub fn is_empty(&self) -> bool {
        self.bits == [0; 2]
    }

    /// `GetKeyboardState`の結果から作る。
    pub(super) fn from_keyboard_state(state: &[u8; 256]) -> Self {
        Self::collect(|key| is_down(state[usize::from(key.virtual_key().0)]))
    }

    /// DirectInputのキーボードの状態から作る。配列の番号は[`KeyInput::code`]と同じである。
    pub(super) fn from_direct_input(state: &[u8; 256]) -> Self {
        Self::collect(|key| is_down(state[usize::from(key.code())]))
    }

    pub(super) fn insert(&mut self, key: KeyInput) {
        let (index, bit) = position(key);
        self.bits[index] |= bit;
    }

    /// `other`と共通するキーがあるか。
    pub(super) fn intersects(&self, other: Self) -> bool {
        self.bits[0] & other.bits[0] != 0 || self.bits[1] & other.bits[1] != 0
    }

    fn collect(is_hit: impl Fn(KeyInput) -> bool) -> Self {
        let mut keys = Self::default();
        for &key in KeyInput::ALL {
            if is_hit(key) {
                keys.insert(key);
            }
        }
        keys
    }
}

impl std::fmt::Debug for HitKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

fn position(key: KeyInput) -> (usize, u128) {
    let code = key.code();
    (usize::from(code / 128), 1 << (code % 128))
}

/// 最上位ビットが、押されているかを表す。最下位ビットは、CapsLockなどの切り替えの状態である。
pub(super) fn is_down(state: u8) -> bool {
    state & 0x80 != 0
}

/// キーごとに、押され続けている回数か、離されてからの回数を数えます。
///
/// DxLibの`GetHitKeyStateAllEx`に渡す配列に当たります。[`Dx::hit_key_state_all_ex`]に渡すたびに更新します。
///
/// 値の意味は次のとおりです。
///
/// - 0: まだ一度も押されていない
/// - 1: 押された1回目。2以上は、押され続けている回数
/// - -1: 離された1回目。-2以下は、離されてからの回数
#[derive(Clone, PartialEq, Eq)]
pub struct HitKeyCounts {
    counts: [i32; 256],
}

impl HitKeyCounts {
    /// すべてのキーを、まだ押されていない状態にします。
    pub fn new() -> Self {
        Self { counts: [0; 256] }
    }

    /// キーの回数を返します。
    pub fn get(&self, key: KeyInput) -> i32 {
        self.counts[usize::from(key.code())]
    }

    fn update(&mut self, keys: HitKeys) {
        for &key in KeyInput::ALL {
            let count = &mut self.counts[usize::from(key.code())];
            *count = match (keys.is_hit(key), *count) {
                (true, count) => count.max(0).saturating_add(1),
                (false, 0) => 0,
                (false, count) => count.min(0).saturating_sub(1).max(-i32::MAX),
            };
        }
    }
}

impl Default for HitKeyCounts {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for HitKeyCounts {
    /// まだ押されていないキーは省きます。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let keys = KeyInput::ALL.iter().filter(|key| self.get(**key) != 0);
        f.debug_map()
            .entries(keys.map(|key| (key, self.get(*key))))
            .finish()
    }
}

/// キーボードの関数です。
///
/// 返すのは、最後に[`Dx::process_message`]が`true`を返したときの状態です。次に呼ぶまで変わりません。
/// ウィンドウが非アクティブの間は、どのキーも押されていないものとして扱います。
/// ただし、キーボードにDirectInputを使うときは、占有する設定でない限り、非アクティブでも状態を取得します。
///
/// どの関数も、入力を使わない設定のときは[`Error::Input`]、ウィンドウを使わない設定のときは
/// [`Error::Window`]を返します。
impl Dx {
    /// キーが押されているかを返します。`CheckHitKey`に当たります。
    ///
    /// DirectInputを使わない設定では、2つのEnterキーを区別できません。どちらを押しても、
    /// [`KeyInput::Return`]と[`KeyInput::NumPadEnter`]の両方が押されたことになります。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn check_hit_key(&self, key: KeyInput) -> Result<bool, Error> {
        Ok(self.enter().input()?.keys.get().is_hit(key))
    }

    /// 押されているキーをすべて返します。`GetHitKeyStateAll`に当たります。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn hit_key_state_all(&self) -> Result<HitKeys, Error> {
        Ok(self.enter().input()?.keys.get())
    }

    /// 押され続けている回数と、離されてからの回数を更新します。`GetHitKeyStateAllEx`に当たります。
    ///
    /// 呼ぶたびに回数が増えるため、メインループの1回につき1度だけ呼んでください。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。`counts`は変わりません。
    pub fn hit_key_state_all_ex(&self, counts: &mut HitKeyCounts) -> Result<(), Error> {
        counts.update(self.hit_key_state_all()?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(keys: &[KeyInput]) -> HitKeys {
        let mut result = HitKeys::default();
        for key in keys {
            result.insert(*key);
        }
        result
    }

    // 期待値は、`DxLib.h`の`KEY_INPUT_…`、`DxDirectX.h`の`D_DIK_GRAVE`、`DxInputWin.cpp`の`__KeyMap`の値。
    #[test]
    fn キーの番号と仮想キーコードが原典と一致する() {
        let table = [
            (KeyInput::Escape, 0x01, 0x1B),
            (KeyInput::Key1, 0x02, 0x31),
            (KeyInput::Key2, 0x03, 0x32),
            (KeyInput::Key3, 0x04, 0x33),
            (KeyInput::Key4, 0x05, 0x34),
            (KeyInput::Key5, 0x06, 0x35),
            (KeyInput::Key6, 0x07, 0x36),
            (KeyInput::Key7, 0x08, 0x37),
            (KeyInput::Key8, 0x09, 0x38),
            (KeyInput::Key9, 0x0A, 0x39),
            (KeyInput::Key0, 0x0B, 0x30),
            (KeyInput::Minus, 0x0C, 0xBD),
            (KeyInput::Back, 0x0E, 0x08),
            (KeyInput::Tab, 0x0F, 0x09),
            (KeyInput::Q, 0x10, 0x51),
            (KeyInput::W, 0x11, 0x57),
            (KeyInput::E, 0x12, 0x45),
            (KeyInput::R, 0x13, 0x52),
            (KeyInput::T, 0x14, 0x54),
            (KeyInput::Y, 0x15, 0x59),
            (KeyInput::U, 0x16, 0x55),
            (KeyInput::I, 0x17, 0x49),
            (KeyInput::O, 0x18, 0x4F),
            (KeyInput::P, 0x19, 0x50),
            (KeyInput::LBracket, 0x1A, 0xDB),
            (KeyInput::RBracket, 0x1B, 0xDD),
            (KeyInput::Return, 0x1C, 0x0D),
            (KeyInput::LControl, 0x1D, 0xA2),
            (KeyInput::A, 0x1E, 0x41),
            (KeyInput::S, 0x1F, 0x53),
            (KeyInput::D, 0x20, 0x44),
            (KeyInput::F, 0x21, 0x46),
            (KeyInput::G, 0x22, 0x47),
            (KeyInput::H, 0x23, 0x48),
            (KeyInput::J, 0x24, 0x4A),
            (KeyInput::K, 0x25, 0x4B),
            (KeyInput::L, 0x26, 0x4C),
            (KeyInput::Semicolon, 0x27, 0xBB),
            (KeyInput::Grave, 0x29, 0xDF),
            (KeyInput::LShift, 0x2A, 0xA0),
            (KeyInput::Backslash, 0x2B, 0xE2),
            (KeyInput::Z, 0x2C, 0x5A),
            (KeyInput::X, 0x2D, 0x58),
            (KeyInput::C, 0x2E, 0x43),
            (KeyInput::V, 0x2F, 0x56),
            (KeyInput::B, 0x30, 0x42),
            (KeyInput::N, 0x31, 0x4E),
            (KeyInput::M, 0x32, 0x4D),
            (KeyInput::Comma, 0x33, 0xBC),
            (KeyInput::Period, 0x34, 0xBE),
            (KeyInput::Slash, 0x35, 0xBF),
            (KeyInput::RShift, 0x36, 0xA1),
            (KeyInput::Multiply, 0x37, 0x6A),
            (KeyInput::LAlt, 0x38, 0xA4),
            (KeyInput::Space, 0x39, 0x20),
            (KeyInput::CapsLock, 0x3A, 0x14),
            (KeyInput::F1, 0x3B, 0x70),
            (KeyInput::F2, 0x3C, 0x71),
            (KeyInput::F3, 0x3D, 0x72),
            (KeyInput::F4, 0x3E, 0x73),
            (KeyInput::F5, 0x3F, 0x74),
            (KeyInput::F6, 0x40, 0x75),
            (KeyInput::F7, 0x41, 0x76),
            (KeyInput::F8, 0x42, 0x77),
            (KeyInput::F9, 0x43, 0x78),
            (KeyInput::F10, 0x44, 0x79),
            (KeyInput::NumLock, 0x45, 0x90),
            (KeyInput::Scroll, 0x46, 0x91),
            (KeyInput::NumPad7, 0x47, 0x67),
            (KeyInput::NumPad8, 0x48, 0x68),
            (KeyInput::NumPad9, 0x49, 0x69),
            (KeyInput::Subtract, 0x4A, 0x6D),
            (KeyInput::NumPad4, 0x4B, 0x64),
            (KeyInput::NumPad5, 0x4C, 0x65),
            (KeyInput::NumPad6, 0x4D, 0x66),
            (KeyInput::Add, 0x4E, 0x6B),
            (KeyInput::NumPad1, 0x4F, 0x61),
            (KeyInput::NumPad2, 0x50, 0x62),
            (KeyInput::NumPad3, 0x51, 0x63),
            (KeyInput::NumPad0, 0x52, 0x60),
            (KeyInput::Decimal, 0x53, 0x6E),
            (KeyInput::F11, 0x57, 0x7A),
            (KeyInput::F12, 0x58, 0x7B),
            (KeyInput::Kana, 0x70, 0xF2),
            (KeyInput::Convert, 0x79, 0x1C),
            (KeyInput::NoConvert, 0x7B, 0x1D),
            (KeyInput::Yen, 0x7D, 0xDC),
            (KeyInput::PrevTrack, 0x90, 0xDE),
            (KeyInput::At, 0x91, 0xC0),
            (KeyInput::Colon, 0x92, 0xBA),
            (KeyInput::Kanji, 0x94, 0xF4),
            (KeyInput::NumPadEnter, 0x9C, 0x0D),
            (KeyInput::RControl, 0x9D, 0xA3),
            (KeyInput::Divide, 0xB5, 0x6F),
            (KeyInput::SysRq, 0xB7, 0x2C),
            (KeyInput::RAlt, 0xB8, 0xA5),
            (KeyInput::Pause, 0xC5, 0x13),
            (KeyInput::Home, 0xC7, 0x24),
            (KeyInput::Up, 0xC8, 0x26),
            (KeyInput::PgUp, 0xC9, 0x21),
            (KeyInput::Left, 0xCB, 0x25),
            (KeyInput::Right, 0xCD, 0x27),
            (KeyInput::End, 0xCF, 0x23),
            (KeyInput::Down, 0xD0, 0x28),
            (KeyInput::PgDn, 0xD1, 0x22),
            (KeyInput::Insert, 0xD2, 0x2D),
            (KeyInput::Delete, 0xD3, 0x2E),
            (KeyInput::LWin, 0xDB, 0x5B),
            (KeyInput::RWin, 0xDC, 0x5C),
            (KeyInput::Apps, 0xDD, 0x5D),
        ];
        assert_eq!(KeyInput::ALL.len(), table.len());
        for (key, (expected, code, virtual_key)) in KeyInput::ALL.iter().zip(table) {
            assert_eq!(
                (*key, key.code(), key.virtual_key().0),
                (expected, code, virtual_key)
            );
            assert_eq!(KeyInput::from_code(code), Some(expected));
            // Enterキーは、原典と同じく先に見つかる方になる。
            let first = if key == &KeyInput::NumPadEnter {
                KeyInput::Return
            } else {
                expected
            };
            assert_eq!(
                KeyInput::from_virtual_key(VIRTUAL_KEY(virtual_key)),
                Some(first)
            );
        }
        // 番号の順に並んでいないと、`from_code`で探せない。
        assert!(KeyInput::ALL.is_sorted());
    }

    #[test]
    fn 対応するキーがない番号() {
        for code in [0x00, 0x0D, 0x28, 0x59, 0xDE, 0xFF] {
            assert_eq!(KeyInput::from_code(code), None, "{code:#X}");
        }
        // VK_LBUTTON、左右を区別しないVK_SHIFT、範囲外
        for virtual_key in [0x00, 0x01, 0x10, 0xFF, 0x141, 0xFFFF] {
            assert_eq!(KeyInput::from_virtual_key(VIRTUAL_KEY(virtual_key)), None);
        }
    }

    #[test]
    fn 最上位ビットだけで押されているかを決める() {
        let mut state = [0x7F; 256];
        assert!(HitKeys::from_keyboard_state(&state).is_empty());
        assert!(HitKeys::from_direct_input(&state).is_empty());

        // 0x1Bは、仮想キーコードではEsc、DirectInputでは`]`である。
        state[0x1B] = 0x80;
        state[0xDD] = 0x81;
        assert_eq!(
            HitKeys::from_keyboard_state(&state),
            keys(&[KeyInput::Escape, KeyInput::RBracket])
        );
        assert_eq!(
            HitKeys::from_direct_input(&state),
            keys(&[KeyInput::RBracket, KeyInput::Apps])
        );
    }

    #[test]
    fn 押されているキーを番号の順に返す() {
        let hit = keys(&[
            KeyInput::Apps,
            KeyInput::Escape,
            KeyInput::Yen,
            KeyInput::At,
        ]);
        let expected = [
            KeyInput::Escape,
            KeyInput::Yen,
            KeyInput::At,
            KeyInput::Apps,
        ];
        assert!(hit.iter().eq(expected));
        assert!(!hit.is_empty());
        for key in KeyInput::ALL {
            assert_eq!(hit.is_hit(*key), expected.contains(key), "{key:?}");
        }
        assert_eq!(format!("{hit:?}"), "{Escape, Yen, At, Apps}");
    }

    #[test]
    fn 押している間と離した後の回数を数える() {
        let mut counts = HitKeyCounts::new();
        let mut update = |hit: &[KeyInput]| {
            counts.update(keys(hit));
            (counts.get(KeyInput::Z), counts.get(KeyInput::X))
        };
        assert_eq!(update(&[]), (0, 0));
        assert_eq!(update(&[KeyInput::Z]), (1, 0));
        assert_eq!(update(&[KeyInput::Z]), (2, 0));
        assert_eq!(update(&[KeyInput::X]), (-1, 1));
        assert_eq!(update(&[KeyInput::X]), (-2, 2));
        assert_eq!(update(&[KeyInput::Z]), (1, -1));
        assert_eq!(format!("{counts:?}"), "{Z: 1, X: -1}");
    }

    #[test]
    fn 回数は上限と下限で止まる() {
        let mut counts = HitKeyCounts::new();
        let index = usize::from(KeyInput::Z.code());
        counts.counts[index] = i32::MAX - 1;
        for _ in 0..2 {
            counts.update(keys(&[KeyInput::Z]));
            assert_eq!(counts.get(KeyInput::Z), i32::MAX);
        }
        // 下限は、原典と同じく-2147483647。
        counts.counts[index] = -2_147_483_646;
        for _ in 0..2 {
            counts.update(HitKeys::default());
            assert_eq!(counts.get(KeyInput::Z), -2_147_483_647);
        }
    }
}
