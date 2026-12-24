//! コンパイルしたシェーダーのデータ(DXBC)の検査。

use super::{FeatureLevel, user_shader::ShaderType};
use crate::GraphicsError;

/// 識別子、チェックサム、版、全体の大きさ、チャンクの数。
const HEADER_BYTE: usize = 32;
/// 全体の大きさの位置。
const TOTAL_SIZE: usize = 24;
/// チャンクの数の位置。
const CHUNK_NUM: usize = 28;

/// シェーダーのデータから分かること。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ShaderCode {
    pub(super) shader_type: ShaderType,
    /// シェーダーモデルに必要な機能レベル。
    pub(super) required_level: FeatureLevel,
}

fn invalid(reason: &'static str) -> GraphicsError {
    GraphicsError::InvalidShader { reason }
}

/// `code`の`offset`から4バイトを、整数として読む。
fn read_u32(code: &[u8], offset: usize) -> Option<u32> {
    let bytes = code.get(offset..)?.first_chunk::<4>()?;
    Some(u32::from_le_bytes(*bytes))
}

impl ShaderCode {
    /// `code`の構造を確かめ、種類と必要な機能レベルを調べる。
    ///
    /// 命令の内容とチェックサムは、シェーダーを作るときにDirect3D 11が確かめる。
    pub(super) fn parse(code: &[u8]) -> Result<Self, GraphicsError> {
        let truncated = || invalid("データが途中で切れています");
        if !code.starts_with(b"DXBC") {
            return Err(invalid(
                "シェーダーモデル4.0以降向けにコンパイルしたデータではありません",
            ));
        }
        if code.len() < HEADER_BYTE
            || read_u32(code, TOTAL_SIZE).is_none_or(|size| size as usize != code.len())
        {
            return Err(invalid("データの大きさが、記録された大きさと違います"));
        }
        let chunk_num = read_u32(code, CHUNK_NUM).ok_or_else(truncated)? as usize;

        let mut version = None;
        let mut has_level_9 = false;
        // 数が大きすぎても、データの終わりで止まる。
        for i in 0..chunk_num {
            let offset = i
                .checked_mul(4)
                .and_then(|offset| read_u32(code, HEADER_BYTE.checked_add(offset)?))
                .ok_or_else(truncated)?;
            let chunk = code.get(offset as usize..).ok_or_else(truncated)?;
            let size = read_u32(chunk, 4).ok_or_else(truncated)?;
            let data = chunk[8..].get(..size as usize).ok_or_else(truncated)?;
            match &chunk[..4] {
                b"SHDR" | b"SHEX" => version = Some(read_u32(data, 0).ok_or_else(truncated)?),
                b"Aon9" => has_level_9 = true,
                _ => {}
            }
        }
        // シェーダーモデル6以降のデータには、`SHDR`も`SHEX`もない。
        let version = version.ok_or(invalid("シェーダーモデル4.0から5.0の命令がありません"))?;
        let shader_type = match version >> 16 {
            0 => ShaderType::Pixel,
            1 => ShaderType::Vertex,
            2 => ShaderType::Geometry,
            _ => {
                return Err(invalid(
                    "頂点、ジオメトリ、ピクセルシェーダーのどれでもありません",
                ));
            }
        };
        let required_level = match (version >> 4 & 0xF, version & 0xF) {
            // 9.2か9.3が必要なこともあるが、データからは分からない。足りなければ、シェーダーを作るときに失敗する。
            (4, 0) if has_level_9 => FeatureLevel::Level9_1,
            (4, 0) => FeatureLevel::Level10_0,
            (4, _) => FeatureLevel::Level10_1,
            _ => FeatureLevel::Level11_0,
        };
        Ok(Self {
            shader_type,
            required_level,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `chunks`を持つデータを、形式の仕様に従って作る。
    fn container(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut offset = HEADER_BYTE + chunks.len() * 4;
        let mut offsets = Vec::new();
        let mut body = Vec::new();
        for (name, data) in chunks {
            offsets.extend((offset as u32).to_le_bytes());
            body.extend(*name);
            body.extend((data.len() as u32).to_le_bytes());
            body.extend(*data);
            offset += 8 + data.len();
        }
        let mut code = b"DXBC".to_vec();
        code.extend([0; 16]);
        code.extend(1u32.to_le_bytes());
        code.extend((offset as u32).to_le_bytes());
        code.extend((chunks.len() as u32).to_le_bytes());
        code.extend(offsets);
        code.extend(body);
        code
    }

    fn version(shader_type: u32, major: u32, minor: u32) -> [u8; 4] {
        (shader_type << 16 | major << 4 | minor).to_le_bytes()
    }

    #[test]
    fn 種類と必要な機能レベルを調べる() {
        use FeatureLevel::*;

        for (number, shader_type) in [
            (0, ShaderType::Pixel),
            (1, ShaderType::Vertex),
            (2, ShaderType::Geometry),
        ] {
            for (name, major, minor, required_level) in [
                (b"SHDR", 4, 0, Level10_0),
                (b"SHDR", 4, 1, Level10_1),
                (b"SHEX", 5, 0, Level11_0),
            ] {
                let version = version(number, major, minor);
                let code = container(&[(b"RDEF", &[1, 2, 3]), (name, &version), (b"STAT", &[])]);
                assert_eq!(
                    ShaderCode::parse(&code),
                    Ok(ShaderCode {
                        shader_type,
                        required_level
                    })
                );
            }
        }
        let version = version(0, 4, 0);
        let code = container(&[(b"Aon9", &[0; 4]), (b"SHDR", &version)]);
        assert_eq!(
            ShaderCode::parse(&code).unwrap().required_level,
            FeatureLevel::Level9_1
        );
    }

    #[test]
    fn 扱えないデータを拒む() {
        let is_invalid = |code: &[u8]| {
            matches!(
                ShaderCode::parse(code),
                Err(GraphicsError::InvalidShader { .. })
            )
        };
        let valid = container(&[(b"RDEF", &[0; 5]), (b"SHDR", &version(1, 4, 0))]);
        assert!(ShaderCode::parse(&valid).is_ok());
        // 途中で切れたものと、後に余分なデータがあるもの。
        for len in 0..valid.len() {
            assert!(is_invalid(&valid[..len]), "{len}");
        }
        assert!(is_invalid(&[valid.as_slice(), &[0]].concat()));
        // Direct3D 9向けの`vs_2_0`。
        assert!(is_invalid(&[0x00, 0x02, 0xFE, 0xFF, 0xFF, 0xFF, 0, 0]));
        // ハル、ドメイン、コンピュートシェーダー。
        for number in 3..=5 {
            assert!(is_invalid(&container(&[(b"SHEX", &version(number, 5, 0))])));
        }
        // 命令がないものと、シェーダーモデル6のもの。
        assert!(is_invalid(&container(&[])));
        assert!(is_invalid(&container(&[(b"DXIL", &version(0, 6, 0))])));
        assert!(is_invalid(&container(&[(b"SHDR", &[0; 3])])));
    }

    #[test]
    fn 範囲の外を指す値でもpanicしない() {
        let valid = container(&[(b"RDEF", &[0; 5]), (b"SHDR", &version(1, 4, 0))]);
        for offset in (CHUNK_NUM..valid.len() - 3).step_by(4) {
            for value in [0, 1, 3, valid.len() as u32, i32::MAX as u32, u32::MAX] {
                let mut code = valid.clone();
                code[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
                // 結果は、値の場所によって変わる。
                let _ = ShaderCode::parse(&code);
            }
        }
        // 名前のほうがデータの終わりにかかるもの。
        let mut code = valid.clone();
        let offset = valid.len() as u32 - 7;
        code[HEADER_BYTE..HEADER_BYTE + 4].copy_from_slice(&offset.to_le_bytes());
        assert!(ShaderCode::parse(&code).is_err());
    }
}
