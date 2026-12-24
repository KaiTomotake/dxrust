//! MV1に記録する番号と、列挙型の対応です。

/// 番号と1対1に対応する列挙型を定義する。
macro_rules! code_enum {
    (
        $(#[$meta:meta])*
        $name:ident {
            $($(#[$variant_meta:meta])* $variant:ident = $code:literal,)+
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name {
            $($(#[$variant_meta])* $variant,)+
        }

        impl $name {
            /// MV1に記録する番号から作ります。該当するものがなければ`None`です。
            pub const fn from_code(code: u32) -> Option<Self> {
                match code {
                    $($code => Some(Self::$variant),)+
                    _ => None,
                }
            }

            /// MV1に記録する番号を返します。
            pub const fn code(self) -> u32 {
                match self {
                    $(Self::$variant => $code,)+
                }
            }
        }
    };
}

code_enum! {
    /// 描かない面の向きです。
    MeshCulling {
        /// 両面を描く。
        None = 0,
        /// 左回りの面を描かない。
        Left = 1,
        /// 右回りの面を描かない。
        Right = 2,
    }
}

code_enum! {
    /// 材質の種類です。
    #[doc(alias = "DX_MATERIAL_TYPE_NORMAL")]
    MaterialType {
        /// 標準。
        Normal = 0,
        /// トゥーン。
        Toon = 1,
        /// MMD互換のトゥーン。
        Toon2 = 2,
        /// スペキュラの輝度の指定した範囲を、0.0から1.0にして書き込む。
        MatSpecLuminanceUnorm = 3,
        /// `MatSpecLuminanceUnorm`と同じだが、指定した値より小さければ0.0を書き込む。
        MatSpecLuminanceClipUnorm = 4,
        /// スペキュラの輝度が指定した値以上なら1.0、そうでなければ0.0を書き込む。
        MatSpecLuminanceCmpGreaterEqual = 5,
        /// スペキュラの鋭さの指定した範囲を、0.0から1.0にして書き込む。
        MatSpecPowerUnorm = 6,
        /// `MatSpecPowerUnorm`と同じだが、指定した値より小さければ0.0を書き込む。
        MatSpecPowerClipUnorm = 7,
        /// スペキュラの鋭さが指定した値以上なら1.0、そうでなければ0.0を書き込む。
        MatSpecPowerCmpGreaterEqual = 8,
    }
}

code_enum! {
    /// 重ねるテクスチャの合成方法です。
    LayerBlendType {
        /// アルファで合成する。
        Translucent = 0,
        /// 加算する。
        Additive = 1,
        /// 乗算する。
        Modulate = 2,
        /// 乗算して2倍にする。
        Modulate2 = 3,
    }
}

code_enum! {
    /// トゥーンのグラデーションとスフィアマップの合成方法です。
    #[doc(alias = "DX_MATERIAL_BLENDTYPE_TRANSLUCENT")]
    MaterialBlendType {
        /// アルファで合成する。
        #[doc(alias = "DX_MATERIAL_BLENDTYPE_TRANSLUCENT")]
        Translucent = 0,
        /// 加算する。
        #[doc(alias = "DX_MATERIAL_BLENDTYPE_ADDITIVE")]
        Additive = 1,
        /// 乗算する。
        #[doc(alias = "DX_MATERIAL_BLENDTYPE_MODULATE")]
        Modulate = 2,
        /// 使わない。
        #[doc(alias = "DX_MATERIAL_BLENDTYPE_NONE")]
        None = 3,
    }
}

code_enum! {
    /// テクスチャの範囲の外の扱いです。
    AddressMode {
        /// 繰り返す。
        Wrap = 1,
        /// 反転しながら繰り返す。
        Mirror = 2,
        /// 端の色を使う。
        Clamp = 3,
        /// 境界の色を使う。
        Border = 4,
    }
}

code_enum! {
    /// テクスチャの拡大縮小の方法です。
    FilterMode {
        /// 最も近い画素を使う。
        Nearest = 0,
        /// 線形に補間する。
        Bilinear = 1,
        /// 異方性フィルターを使う。
        Anisotropic = 2,
        /// その他。
        Other = 3,
    }
}

code_enum! {
    /// アルファテストの比較方法です。
    CompareFunction {
        /// 常に描かない。
        Never = 1,
        /// 基準より小さければ描く。
        Less = 2,
        /// 基準と等しければ描く。
        Equal = 3,
        /// 基準以下なら描く。
        LessEqual = 4,
        /// 基準より大きければ描く。
        Greater = 5,
        /// 基準と違えば描く。
        NotEqual = 6,
        /// 基準以上なら描く。
        GreaterEqual = 7,
        /// 常に描く。
        Always = 8,
    }
}

code_enum! {
    /// 描画先との合成方法です。番号は`DX_BLENDMODE_…`と同じです。
    ///
    /// Live2D専用の値は対象外です。
    DrawBlendMode {
        /// 合成しない。
        NoBlend = 0,
        /// アルファ。
        Alpha = 1,
        /// 加算。
        Add = 2,
        /// 減算。
        Sub = 3,
        /// 乗算。
        Mul = 4,
        /// 内部処理用の減算2。
        Sub2 = 5,
        /// 排他的論理和。原典ではソフトウェア描画だけが使う。
        Xor = 6,
        /// 描画先の色を掛ける。
        DestColor = 8,
        /// 描画先の反転色を掛ける。
        InvDestColor = 9,
        /// 描画元の反転色を掛ける。
        InvSrc = 10,
        /// アルファを考慮した乗算。
        MulAlpha = 11,
        /// 4倍の明るさのアルファ。
        AlphaX4 = 12,
        /// 4倍の明るさの加算。
        AddX4 = 13,
        /// 描画元の色をそのまま書き込む。
        SrcColor = 14,
        /// 半加算。
        HalfAdd = 15,
        /// 内部処理用の減算1。
        Sub1 = 16,
        /// 乗算済みアルファのアルファ。
        PmaAlpha = 17,
        /// 乗算済みアルファの加算。
        PmaAdd = 18,
        /// 乗算済みアルファの減算。
        PmaSub = 19,
        /// 乗算済みアルファの、描画元の反転色の乗算。
        PmaInvSrc = 20,
        /// 乗算済みアルファの、4倍の明るさのアルファ。
        PmaAlphaX4 = 21,
        /// 乗算済みアルファの、4倍の明るさの加算。
        PmaAddX4 = 22,
        /// SpineのNormal。
        SpineNormal = 28,
        /// SpineのAdditive。
        SpineAdditive = 29,
        /// SpineのMultiply。
        SpineMultiply = 30,
        /// SpineのScreen。
        SpineScreen = 31,
        /// 利用者が決めた合成方法。
        Custom = 32,
        /// 描画元のアルファだけを書き込む。描画先の色は変えない。
        DstRgbSrcA = 33,
        /// 描画先のアルファの反転値を掛ける。描画先の色は変えない。
        InvDestColorA = 34,
        /// アルファだけを乗算する。描画先の色は変えない。
        MulA = 35,
        /// 乗算済みアルファ用の`InvDestColorA`。
        PmaInvDestColorA = 36,
        /// 乗算済みアルファ用の`MulA`。
        PmaMulA = 37,
    }
}

code_enum! {
    /// モデルが持つライトの種類です。
    ModelLightType {
        /// ポイントライト。
        Point = 0,
        /// スポットライト。
        Spot = 1,
        /// ディレクショナルライト。
        Directional = 2,
    }
}

code_enum! {
    /// 剛体の形です。
    RigidBodyShape {
        /// 球。
        Sphere = 0,
        /// 箱。
        Box = 1,
        /// カプセル。
        Capsule = 2,
    }
}

code_enum! {
    /// 剛体の動かし方です。
    RigidBodyType {
        /// ボーンに追従する。
        Bone = 0,
        /// 物理演算で動かす。
        Physics = 1,
        /// 物理演算で動かし、位置はボーンに合わせる。
        PhysicsBone = 2,
    }
}
