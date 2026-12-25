//! HLSLのコンパイル。

use windows::{
    Win32::Graphics::Direct3D::{
        Fxc::{D3DCOMPILE_ENABLE_STRICTNESS, D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile},
        ID3DBlob,
    },
    core::PCSTR,
};

use super::device::FeatureLevel;
#[cfg(feature = "testing")]
use super::lighting::LightingMode;
use crate::{
    GraphicsError,
    error::{OsError, required},
};

/// シェーダーの種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    Vertex,
    Pixel,
}

impl Stage {
    /// `level`のデバイスで使えるシェーダーモデルを、終端付きで返す。
    fn profile(self, level: FeatureLevel) -> &'static [u8] {
        use FeatureLevel::*;
        match (self, level) {
            (Self::Vertex, Level9_1 | Level9_2) => b"vs_4_0_level_9_1\0",
            (Self::Vertex, Level9_3) => b"vs_4_0_level_9_3\0",
            (Self::Vertex, Level10_0) => b"vs_4_0\0",
            (Self::Vertex, Level10_1) => b"vs_4_1\0",
            (Self::Vertex, Level11_0 | Level11_1) => b"vs_5_0\0",
            (Self::Pixel, Level9_1 | Level9_2) => b"ps_4_0_level_9_1\0",
            (Self::Pixel, Level9_3) => b"ps_4_0_level_9_3\0",
            (Self::Pixel, Level10_0) => b"ps_4_0\0",
            (Self::Pixel, Level10_1) => b"ps_4_1\0",
            (Self::Pixel, Level11_0 | Level11_1) => b"ps_5_0\0",
        }
    }

    fn entry_point(self) -> &'static [u8] {
        match self {
            Self::Vertex => b"vs_main\0",
            Self::Pixel => b"ps_main\0",
        }
    }
}

/// HLSLの`vs_main`または`ps_main`をコンパイルする。
pub(super) fn compile(
    source: &str,
    stage: Stage,
    level: FeatureLevel,
) -> Result<Vec<u8>, GraphicsError> {
    let mut code = None;
    let mut messages = None;
    // SAFETY: ソースは長さとともに渡し、名前は終端付きの定数である。出力先は書き込み可能である。
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(stage.entry_point().as_ptr()),
            PCSTR(stage.profile(level).as_ptr()),
            D3DCOMPILE_ENABLE_STRICTNESS | D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut messages),
        )
    };
    if let Err(error) = result {
        return Err(match messages {
            Some(messages) => GraphicsError::ShaderCompile {
                message: String::from_utf8_lossy(&bytes(&messages))
                    .trim_end_matches(['\0', '\r', '\n'])
                    .to_owned(),
            },
            None => OsError::new("D3DCompile", error.code()).into(),
        });
    }
    Ok(bytes(&required(code, "D3DCompile")?))
}

fn bytes(blob: &ID3DBlob) -> Vec<u8> {
    // SAFETY: ポインターと長さは同じブロブのもので、複製する間ブロブは生きている。
    unsafe {
        let data = blob.GetBufferPointer().cast::<u8>();
        let len = blob.GetBufferSize();
        if data.is_null() || len == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(data, len).to_vec()
        }
    }
}

/// 画面全体や画像を加工する、ピクセルシェーダーの種類。頂点シェーダーには、`base.hlsl`のものを使う。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct EffectShader {
    pub(super) file: EffectFile,
    /// HLSLで定義し、処理を選ぶ名前。空白で区切って、値も付けられる。
    pub(super) define: &'static str,
    /// `PREMUL_ALPHA`も定義し、アルファが掛かった色を扱うか。
    pub(super) premul_alpha: bool,
    /// このシェーダーを使える、最低の機能レベル。
    pub(super) min_feature_level: FeatureLevel,
}

/// `EffectShader`のHLSLのファイル。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum EffectFile {
    FilterColor,
    FilterSpatial,
    GraphBlend,
    Mask,
}

impl EffectShader {
    /// `level`のデバイスで使えなければ`Error`を返す。
    pub(super) fn check(self, level: FeatureLevel) -> Result<(), GraphicsError> {
        if level < self.min_feature_level {
            return Err(GraphicsError::UnsupportedFeatureLevel {
                required: self.min_feature_level,
            });
        }
        Ok(())
    }

    pub(super) fn compile(self, level: FeatureLevel) -> Result<Vec<u8>, GraphicsError> {
        let source = match self.file {
            EffectFile::FilterColor => include_str!("../../shaders/filter_color.hlsl"),
            EffectFile::FilterSpatial => include_str!("../../shaders/filter_spatial.hlsl"),
            EffectFile::GraphBlend => include_str!("../../shaders/graph_blend.hlsl"),
            EffectFile::Mask => include_str!("../../shaders/mask.hlsl"),
        };
        let premul_alpha = if self.premul_alpha {
            "#define PREMUL_ALPHA\n"
        } else {
            ""
        };
        // エラーの行番号を、ファイルの行番号に合わせる。
        let source = format!("#define {}\n{premul_alpha}#line 1\n{source}", self.define);
        compile(&source, Stage::Pixel, level)
    }
}

/// `level`で使うすべてのシェーダーを`level`向けにコンパイルできるかを調べる。
#[cfg(feature = "testing")]
pub(crate) fn compile_all_shaders(level: FeatureLevel) -> Result<(), GraphicsError> {
    use super::batch::{BufferShader, LazyShader, MeshEffect};
    // 機能レベル10.0未満では、画素ごとにライトを計算せず、シャドウマップ、スキニング、材質の2枚目以降の画像も使わない。
    let shaders_3d = [
        (
            LazyShader::Lighting(LightingMode::Vertex),
            FeatureLevel::Level9_1,
        ),
        (
            LazyShader::Lighting(LightingMode::Pixel),
            FeatureLevel::Level10_0,
        ),
        (
            LazyShader::Lighting(LightingMode::PixelShadow),
            FeatureLevel::Level10_0,
        ),
        (LazyShader::ShadowMap, FeatureLevel::Level10_0),
    ];
    let effects = [
        (
            LazyShader::Effect(MeshEffect::Outline),
            FeatureLevel::Level9_1,
        ),
        (
            LazyShader::Effect(MeshEffect::NormalDepth),
            FeatureLevel::Level10_0,
        ),
    ];
    let usable = |&(_, required): &(LazyShader, FeatureLevel)| level >= required;
    let shaders_3d = (shaders_3d.into_iter())
        .filter(usable)
        .map(|(shader, _)| shader);
    let effects = effects.into_iter().filter(usable).map(|(shader, _)| shader);
    let sources = [
        super::batch::SHADER,
        super::batch::SHADER_BLEND_GRAPH,
        super::batch::SHADER_3D,
        super::presenter::SHADER,
    ];
    let is_level10 = level >= FeatureLevel::Level10_0;
    for shader in std::iter::once(None).chain((shaders_3d.clone().chain(effects)).map(Some)) {
        // スキニングをするかと、材質の2枚目以降の画像を使うか。
        for (skinning, maps) in [(false, false), (true, false), (false, true), (true, true)] {
            if (skinning || maps) && !is_level10 {
                continue;
            }
            let source = BufferShader {
                shader,
                skinning,
                maps,
            }
            .source();
            compile(&source, Stage::Vertex, level)?;
            // ピクセルシェーダーは、スキニングをするかによらない。
            if !skinning {
                compile(&source, Stage::Pixel, level)?;
            }
        }
    }
    for source in (sources.into_iter()).chain(shaders_3d.map(LazyShader::source)) {
        for stage in [Stage::Vertex, Stage::Pixel] {
            compile(source, stage, level)?;
        }
    }
    for shader in super::user_shader::DefaultVertexShader::ALL {
        shader.compile(level)?;
    }
    for shader in super::filter::shaders().chain(super::mask::render::SHADERS) {
        if shader.check(level).is_ok() {
            shader.compile(level)?;
        }
    }
    Ok(())
}
