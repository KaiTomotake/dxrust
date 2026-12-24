//! 利用者の頂点シェーダーに渡す、モデルの頂点の並び。

use std::mem::offset_of;

use dxrust_core::ColorU8;
use windows::{
    Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT,
        DXGI_FORMAT_R8G8B8A8_UINT,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_R32G32B32_FLOAT,
        DXGI_FORMAT_R32G32B32A32_FLOAT,
    },
    core::{PCSTR, s},
};

use super::super::batch::SkinVertex;

/// 頂点シェーダーに渡す、ボーンの影響の数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::graphics) enum SkinInput {
    None,
    Bones4,
    Bones8,
}

/// 利用者の頂点シェーダーに渡す、モデルの頂点のデータの並び。
///
/// `ModelVertexHead`の後に、`bump`なら接線と従法線、`skin`の数だけのボーンの番号と影響の強さが続く。原典と同じ並び。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ModelVertexLayout {
    pub(in crate::graphics) bump: bool,
    pub(in crate::graphics) skin: SkinInput,
}

/// 必ずあるデータの並び。
#[repr(C)]
struct ModelVertexHead {
    position: [f32; 3],
    normal: [f32; 3],
    diffuse: [u8; 4],
    specular: [u8; 4],
    uvs: [[f32; 4]; 2],
}

/// 利用者の頂点シェーダーに渡す、モデルの頂点の値。
pub(in crate::graphics) struct ModelShaderVertex {
    pub(in crate::graphics) position: [f32; 3],
    pub(in crate::graphics) normal: [f32; 3],
    pub(in crate::graphics) diffuse: ColorU8,
    pub(in crate::graphics) specular: ColorU8,
    pub(in crate::graphics) uvs: [[f32; 2]; 2],
    pub(in crate::graphics) tangent: [f32; 3],
    pub(in crate::graphics) binormal: [f32; 3],
}

impl ModelVertexLayout {
    /// 接線と従法線のバイト数。
    const BUMP_BYTE: usize = size_of::<[[f32; 3]; 2]>();
    /// 4つのボーンの番号と影響の強さのバイト数。
    const BONES_BYTE: usize = size_of::<[u8; 4]>() + size_of::<[f32; 4]>();

    /// ボーンの番号と影響の強さの、4つずつの組の数。
    fn bone_sets(self) -> usize {
        match self.skin {
            SkinInput::None => 0,
            SkinInput::Bones4 => 1,
            SkinInput::Bones8 => 2,
        }
    }

    fn bones_offset(self) -> usize {
        size_of::<ModelVertexHead>() + if self.bump { Self::BUMP_BYTE } else { 0 }
    }

    /// 1つの頂点のバイト数。
    pub(in crate::graphics) fn stride(self) -> usize {
        self.bones_offset() + self.bone_sets() * Self::BONES_BYTE
    }

    pub(in crate::graphics) fn elements(self) -> Vec<(PCSTR, u32, DXGI_FORMAT, usize)> {
        type Head = ModelVertexHead;
        const FLOAT3: DXGI_FORMAT = DXGI_FORMAT_R32G32B32_FLOAT;
        const FLOAT4: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
        const COLOR: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;

        let mut elements = vec![
            (s!("POSITION"), 0, FLOAT3, offset_of!(Head, position)),
            (s!("NORMAL"), 0, FLOAT3, offset_of!(Head, normal)),
            (s!("COLOR"), 0, COLOR, offset_of!(Head, diffuse)),
            (s!("COLOR"), 1, COLOR, offset_of!(Head, specular)),
            (s!("TEXCOORD"), 0, FLOAT4, offset_of!(Head, uvs)),
            (
                s!("TEXCOORD"),
                1,
                FLOAT4,
                offset_of!(Head, uvs) + size_of::<[f32; 4]>(),
            ),
        ];
        if self.bump {
            let offset = size_of::<Head>();
            elements.push((s!("TANGENT"), 0, FLOAT3, offset));
            elements.push((s!("BINORMAL"), 0, FLOAT3, offset + size_of::<[f32; 3]>()));
        }
        for set in 0..self.bone_sets() {
            let offset = self.bones_offset() + set * Self::BONES_BYTE;
            let index = set as u32;
            elements.push((s!("BLENDINDICES"), index, DXGI_FORMAT_R8G8B8A8_UINT, offset));
            elements.push((
                s!("BLENDWEIGHT"),
                index,
                FLOAT4,
                offset + size_of::<[u8; 4]>(),
            ));
        }
        elements
    }

    /// GPUに送るバイト列を、`bytes`の後に加える。
    pub(in crate::graphics) fn append_to(
        self,
        vertex: &ModelShaderVertex,
        skin: &SkinVertex,
        bytes: &mut Vec<u8>,
    ) {
        let floats = |bytes: &mut Vec<u8>, values: &[f32]| {
            bytes.extend(values.iter().flat_map(|value| value.to_le_bytes()));
        };
        floats(bytes, &vertex.position);
        floats(bytes, &vertex.normal);
        for ColorU8 { b, g, r, a } in [vertex.diffuse, vertex.specular] {
            bytes.extend([r, g, b, a]);
        }
        for [u, v] in vertex.uvs {
            floats(bytes, &[u, v, 1.0, 1.0]);
        }
        if self.bump {
            floats(bytes, &vertex.tangent);
            floats(bytes, &vertex.binormal);
        }
        let sets = (skin.bones.chunks(4)).zip(skin.weights.chunks(4));
        for (bones, weights) in sets.take(self.bone_sets()) {
            // シェーダーは、1つのボーンに3つの行を使う行列の、行の番号として読む。
            bytes.extend(bones.iter().map(|bone| bone * 3));
            floats(bytes, weights);
        }
    }
}
