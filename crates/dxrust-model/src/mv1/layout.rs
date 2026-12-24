//! MV1ファイルの構造体の大きさと、フラグの値です。DxLibの`DxModelFile.h`に当たります。
//!
//! 構造体の並びは、読む処理(`read`)と書く処理(`write`)が、フィールドを順に扱うことで表します。

/// ファイルの先頭の識別子。この後ろは圧縮されています。
pub const MAGIC: &[u8; 4] = b"MV11";
/// 識別子を含む、ヘッダーの大きさ。
pub const HEADER_SIZE: usize = 304;

pub const FRAME_SIZE: usize = 276;
pub const MESH_SIZE: usize = 108;
pub const TRIANGLE_LIST_SIZE: usize = 36;
pub const MATERIAL_SIZE: usize = 728;
pub const MATERIAL_TOON_SIZE: usize = 56;
pub const MATERIAL_ADD_INFO_SIZE: usize = 604;
pub const TEXTURE_SIZE: usize = 68;
pub const LIGHT_SIZE: usize = 108;
pub const SKIN_BONE_SIZE: usize = 84;
pub const SKIN_BONE_USE_FRAME_SIZE: usize = 8;
pub const SHAPE_HEADER_SIZE: usize = 96;
pub const FRAME_SHAPE_SIZE: usize = 8;
pub const SHAPE_SIZE: usize = 60;
pub const SHAPE_MESH_SIZE: usize = 60;
pub const SHAPE_VERTEX_SIZE: usize = 28;
pub const PHYSICS_HEADER_SIZE: usize = 52;
pub const RIGID_BODY_SIZE: usize = 128;
pub const JOINT_SIZE: usize = 152;
pub const ANIM_SET_SIZE: usize = 60;
pub const ANIM_SIZE: usize = 44;
pub const ANIM_KEY_SET_SIZE: usize = 20;

/// 前と次へのポインターがある構造体で、次の要素への位置がある場所。
pub const NEXT_OFFSET: usize = 4;
/// 名前がある構造体で、番号がある場所。
pub const NAMED_INDEX_OFFSET: usize = 12;
/// 名前がない構造体で、番号がある場所。
pub const UNNAMED_INDEX_OFFSET: usize = 8;

/// フレームのフラグ。
pub mod frame_flag {
    pub const VISIBLE: u32 = 0x01;
    pub const IGNORE_PARENT_TRANSFORM: u32 = 0x02;
    pub const PRE_ROTATE: u32 = 0x04;
    pub const POST_ROTATE: u32 = 0x08;
    pub const TANGENT_BINORMAL: u32 = 0x10;
}

/// フレームの頂点データのフラグ。
pub mod frame_vertex_flag {
    pub const NORMAL_TYPE_MASK: u16 = 0x03;
    pub const NORMAL_TYPE_NONE: u16 = 0;
    pub const NORMAL_TYPE_S8: u16 = 1;
    pub const NORMAL_TYPE_S16: u16 = 2;
    /// 残りの値の3は、32ビットの浮動小数点数を表す。
    pub const POSITION_B16: u16 = 0x04;
    pub const WEIGHT_NONE: u16 = 0x08;
    pub const BONE_INDEX_U16: u16 = 0x10;
    pub const WEIGHT_U16: u16 = 0x20;
    pub const TANGENT_BINORMAL: u16 = 0x40;
}

/// メッシュの頂点データのフラグ。
pub mod mesh_vertex_flag {
    pub const INDEX_MASK: u32 = 0x03;
    pub const INDEX_NONE: u32 = 0;
    pub const INDEX_U8: u32 = 1;
    pub const INDEX_U16: u32 = 2;
    pub const INDEX_U32: u32 = 3;
    pub const NORMAL_INDEX_SHIFT: u32 = 2;
    pub const UV_U16: u32 = 0x10;
    pub const COMMON_COLOR: u32 = 0x20;
    pub const NON_TOON_OUTLINE: u32 = 0x40;
}

/// トライアングルリストのフラグ。
pub mod triangle_list_flag {
    pub const INDEX_MASK: u16 = 0x03;
    pub const INDEX_U8: u16 = 0;
    pub const INDEX_U16: u16 = 1;
    pub const INDEX_U32: u16 = 2;
    pub const VERTEX_INDEX_SHIFT: u32 = 2;
}

/// トライアングルリストの頂点の種類。
pub mod vertex_type {
    pub const NORMAL: u16 = 0;
    pub const SKIN_4BONE: u16 = 1;
    pub const SKIN_8BONE: u16 = 2;
    pub const SKIN_FREEBONE: u16 = 3;
}

/// テクスチャのフラグ。
pub mod texture_flag {
    pub const REVERSE: u8 = 1;
    pub const BMP32_ALL_ZERO_ALPHA_TO_XRGB8: u8 = 2;
    pub const VALID_SCALE_UV: u8 = 4;
}

/// アニメーションのまとまりのフラグ。
pub mod anim_set_flag {
    pub const ADD: u32 = 1;
    pub const MATRIX_LINEAR_BLEND: u32 = 2;
    pub const LOOP: u32 = 4;
}

/// アニメーションのキーのフラグ。
pub mod key_set_flag {
    pub const KEY_ONE: u16 = 0x001;
    pub const KEY_NUM_U8: u16 = 0x002;
    pub const KEY_NUM_U16: u16 = 0x004;
    pub const TIME_UNIT: u16 = 0x008;
    pub const TIME_START_U16: u16 = 0x010;
    pub const TIME_START_ZERO: u16 = 0x020;
    pub const TIME_UNIT_U16: u16 = 0x040;
    pub const TIME_BIT16: u16 = 0x080;
    pub const KEY_BIT16: u16 = 0x100;
    /// -πからπまで。
    pub const KEY_MINUS_PI_TO_PI: u16 = 0x200;
    /// 0から2πまで。
    pub const KEY_ZERO_TO_TWO_PI: u16 = 0x400;
}

/// アニメーションのキーの値の種類。
pub mod key_type {
    pub const QUATERNION_X: u8 = 0;
    pub const VECTOR: u8 = 1;
    pub const MATRIX4X4C: u8 = 2;
    pub const LINEAR: u8 = 5;
    pub const QUATERNION_VMD: u8 = 7;
}
