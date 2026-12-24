//! 列挙型とMV1に記録する番号の対応を、原典の定義と照合する試験です。

use std::fmt::Debug;

use dxrust_model::*;

/// `values`は、原典の定義の番号と値。そのほかの番号は`None`になる。
fn check<T: Copy + PartialEq + Debug>(
    from_code: impl Fn(u32) -> Option<T>,
    code: impl Fn(T) -> u32,
    values: &[(u32, T)],
) {
    for number in (0..64).chain([256, u32::MAX]) {
        let expected = values.iter().find(|(other, _)| *other == number);
        assert_eq!(
            from_code(number),
            expected.map(|(_, value)| *value),
            "{number}"
        );
    }
    for &(number, value) in values {
        assert_eq!(code(value), number, "{value:?}");
    }
}

macro_rules! check_codes {
    ($name:ident: $($code:literal => $variant:ident,)+) => {
        check($name::from_code, $name::code, &[$(($code, $name::$variant),)+]);
    };
}

#[test]
fn 番号が原典の定義と一致する() {
    // `DxModelFile.h`の`BackCulling`の説明。
    check_codes!(MeshCulling: 0 => None, 1 => Left, 2 => Right,);
    // `DxLib.h`の`DX_MATERIAL_TYPE_…`。
    check_codes!(
        MaterialType:
        0 => Normal,
        1 => Toon,
        2 => Toon2,
        3 => MatSpecLuminanceUnorm,
        4 => MatSpecLuminanceClipUnorm,
        5 => MatSpecLuminanceCmpGreaterEqual,
        6 => MatSpecPowerUnorm,
        7 => MatSpecPowerClipUnorm,
        8 => MatSpecPowerCmpGreaterEqual,
    );
    // `DxModel.h`の`MV1_LAYERBLEND_TYPE_…`。
    check_codes!(LayerBlendType: 0 => Translucent, 1 => Additive, 2 => Modulate, 3 => Modulate2,);
    // `DxLib.h`の`DX_MATERIAL_BLENDTYPE_…`。
    check_codes!(MaterialBlendType: 0 => Translucent, 1 => Additive, 2 => Modulate, 3 => None,);
    // `DxLib.h`の`DX_TEXADDRESS_…`。
    check_codes!(AddressMode: 1 => Wrap, 2 => Mirror, 3 => Clamp, 4 => Border,);
    // `DxLib.h`の`DX_DRAWMODE_…`。
    check_codes!(FilterMode: 0 => Nearest, 1 => Bilinear, 2 => Anisotropic, 3 => Other,);
    // `DxLib.h`の`DX_CMP_…`。
    check_codes!(
        CompareFunction:
        1 => Never,
        2 => Less,
        3 => Equal,
        4 => LessEqual,
        5 => Greater,
        6 => NotEqual,
        7 => GreaterEqual,
        8 => Always,
    );
    // `DxLib.h`の`DX_BLENDMODE_…`。23から27は、Live2D専用。
    check_codes!(
        DrawBlendMode:
        0 => NoBlend,
        1 => Alpha,
        2 => Add,
        3 => Sub,
        4 => Mul,
        5 => Sub2,
        6 => Xor,
        8 => DestColor,
        9 => InvDestColor,
        10 => InvSrc,
        11 => MulAlpha,
        12 => AlphaX4,
        13 => AddX4,
        14 => SrcColor,
        15 => HalfAdd,
        16 => Sub1,
        17 => PmaAlpha,
        18 => PmaAdd,
        19 => PmaSub,
        20 => PmaInvSrc,
        21 => PmaAlphaX4,
        22 => PmaAddX4,
        28 => SpineNormal,
        29 => SpineAdditive,
        30 => SpineMultiply,
        31 => SpineScreen,
        32 => Custom,
        33 => DstRgbSrcA,
        34 => InvDestColorA,
        35 => MulA,
        36 => PmaInvDestColorA,
        37 => PmaMulA,
    );
    // `DxModel.h`の`MV1_LIGHT_TYPE_…`。
    check_codes!(ModelLightType: 0 => Point, 1 => Spot, 2 => Directional,);
    // `DxModelFile.h`の`ShapeType`と`RigidBodyType`の説明。
    check_codes!(RigidBodyShape: 0 => Sphere, 1 => Box, 2 => Capsule,);
    check_codes!(RigidBodyType: 0 => Bone, 1 => Physics, 2 => PhysicsBone,);
}
