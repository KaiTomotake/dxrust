//! 形式を判定して、モデルのデータを作る処理と、PMDやPMXと一緒に読むVMDファイルの検索。

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

use dxrust_model::{
    LoadModelOptions,
    ModelData,
    ModelError,
    ModelFormat,
    VmdMotion,
    load_mv1,
    load_pmd,
    load_pmx,
    load_vmd,
};

use crate::{Dx, Error};

/// 1つの名前で探すVMDファイルの個数の上限。ファイルの名前に付ける番号は3桁。
const MOTION_MAX_NUM: usize = 1000;

/// 内容から形式を判定して、モデルのデータを作る。
///
/// `motions`は、一緒に使うVMDファイルを読む関数。形式がPMDかPMXのときだけ呼ぶ。
pub fn load_model_data(
    file_image: &[u8],
    name: &str,
    options: &LoadModelOptions,
    motions: impl FnOnce() -> Result<Vec<VmdMotion>, Error>,
) -> Result<ModelData, Error> {
    Ok(match ModelFormat::detect(file_image) {
        Some(ModelFormat::Mv1) => load_mv1(file_image, name, options)?,
        Some(ModelFormat::Pmd) => load_pmd(file_image, name, &motions()?, options)?,
        Some(ModelFormat::Pmx) => load_pmx(file_image, name, &motions()?, options)?,
        Some(ModelFormat::Vmd) => load_vmd(file_image, name, options)?,
        _ => return Err(ModelError::UnknownFormat.into()),
    })
}

/// `000L.vmd`か`000.vmd`から番号の順に、`read_file`が内容を返す間、VMDファイルを読む。
pub fn read_motions(read_file: &mut dyn FnMut(&Path) -> Option<Vec<u8>>) -> Vec<VmdMotion> {
    (0..MOTION_MAX_NUM)
        .map_while(|number| {
            [("L", true), ("", false)]
                .into_iter()
                .find_map(|(flag, is_loop)| {
                    let file_image = read_file(Path::new(&format!("{number:03}{flag}.vmd")))?;
                    Some(VmdMotion {
                        file_image,
                        is_loop,
                    })
                })
        })
        .collect()
}

impl Dx {
    /// [`LoadModelOptions::anim_file_path`]のVMDファイルを読む。
    ///
    /// 番号の付いたファイルがなければ、指定されたパスのファイルを読む。
    pub(super) fn load_option_motions(
        &self,
        options: &LoadModelOptions,
    ) -> Result<Vec<VmdMotion>, Error> {
        let Some(path) = &options.anim_file_path else {
            return Ok(Vec::new());
        };
        let motions = self.load_motions(path)?;
        if !motions.is_empty() {
            return Ok(motions);
        }
        Ok(vec![VmdMotion {
            file_image: self.file_read_fully_load(path)?,
            is_loop: false,
        }])
    }

    /// `path`から拡張子を除いた名前に、番号を付けたVMDファイルを、000番から順に読む。
    pub(super) fn load_motions(&self, path: &Path) -> Result<Vec<VmdMotion>, Error> {
        let mut motions = Vec::new();
        for number in 0..MOTION_MAX_NUM {
            let Some((path, is_loop)) = self.find_motion(path, number) else {
                break;
            };
            motions.push(VmdMotion {
                file_image: self.file_read_fully_load(path)?,
                is_loop,
            });
        }
        Ok(motions)
    }

    /// `number`番のVMDファイルのパスと、繰り返すかを返す。
    fn find_motion(&self, path: &Path, number: usize) -> Option<(PathBuf, bool)> {
        let mut prefix = path.file_stem()?.to_owned();
        prefix.push(format!("{number:03}"));
        let mut pattern = prefix.clone();
        pattern.push("*.vmd");
        let pattern = path.with_file_name(pattern);
        let files = self
            .file_read_find(&pattern)
            .and_then(|files| files.collect::<Result<Vec<_>, _>>());
        let files = match files {
            Ok(files) => files,
            // アニメーションがなくてもモデルは使えるので、検索できない読み込み方法でも読めるようにする。
            Err(error) => {
                // ログに書けなくても、読み込みは続ける。
                let _ = self.log_file_fmt_add(format_args!(
                    "VMDファイルを検索できません: {}: {error}",
                    pattern.display()
                ));
                return None;
            }
        };
        let names = files.into_iter().filter(|file| !file.is_dir);
        let (name, is_loop) = select_motion(names.map(|file| file.name), &prefix)?;
        Some((path.with_file_name(name), is_loop))
    }
}

/// `names`から、`prefix`で始まるVMDファイルの名前と、繰り返すかを返す。複数あれば、名前の順で最初のもの。
fn select_motion(
    names: impl Iterator<Item = OsString>,
    prefix: &OsStr,
) -> Option<(OsString, bool)> {
    names
        .filter_map(|name| {
            let is_loop = is_loop_motion(&name.to_string_lossy(), &prefix.to_string_lossy())?;
            Some((name, is_loop))
        })
        .min()
}

/// `prefix`で始まるVMDファイルの名前なら、繰り返すかを返す。大文字と小文字は区別しない。
///
/// `prefix`の後から`.`までの文字は、読み込み方の指定で、`L`は繰り返しを表す。
/// `N`の次の文字は、`N`と合わせて1つの指定になる。
fn is_loop_motion(name: &str, prefix: &str) -> Option<bool> {
    // Windowsの検索は、大文字と小文字を区別しない。
    let mut chars = name.chars();
    for expected in prefix.chars() {
        if !(chars.next()?.to_lowercase()).eq(expected.to_lowercase()) {
            return None;
        }
    }
    let rest = chars.as_str();
    // 検索は短い形の名前にも合うので、`.vmd`で始まる別の拡張子のファイルも見つかる。
    if !Path::new(name).extension()?.eq_ignore_ascii_case("vmd") {
        return None;
    }
    let (flags, _) = rest.split_once('.')?;
    let mut flags = flags.chars();
    while let Some(flag) = flags.next() {
        match flag {
            'N' => {
                flags.next();
            }
            'L' => return Some(true),
            _ => {}
        }
    }
    Some(false)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn 名前の指定から繰り返すかを決める() {
        for (name, expected) in [
            ("踊り000.vmd", Some(false)),
            ("踊り000L.vmd", Some(true)),
            ("踊り000L.VMD", Some(true)),
            ("踊り000NP.vmd", Some(false)),
            ("踊り000NPL.vmd", Some(true)),
            ("踊り000LNP.vmd", Some(true)),
            // `N`の次の文字は、別の指定にならない。
            ("踊り000NL.vmd", Some(false)),
            ("踊り000NLL.vmd", Some(true)),
            ("踊り000N.vmd", Some(false)),
            ("踊り000GYPL.vmd", Some(true)),
            // 指定は、最初の`.`まで。
            ("踊り000.L.vmd", Some(false)),
            ("踊り000l.vmd", Some(false)),
            ("踊り000.vmdx", None),
            ("踊り000L", None),
            ("踊り001.vmd", None),
            ("踊000.vmd", None),
            ("踊り", None),
        ] {
            assert_eq!(is_loop_motion(name, "踊り000"), expected, "{name}");
        }
        assert_eq!(is_loop_motion("DANCE.a000L.vmd", "Dance.A000"), Some(true));
    }

    #[test]
    fn 複数のファイルから名前の順で最初のものを選ぶ() {
        let select = |names: &[&str]| {
            select_motion(names.iter().map(OsString::from), OsStr::new("a000"))
                .map(|(name, is_loop)| (name.into_string().unwrap(), is_loop))
        };
        assert_eq!(
            select(&["a000NP.vmd", "a000L.vmd", "a000.vmdx"]),
            Some(("a000L.vmd".to_owned(), true))
        );
        assert_eq!(
            select(&["a000L.vmd", "a000.vmd"]),
            Some(("a000.vmd".to_owned(), false))
        );
        assert_eq!(select(&["a000.vmdx"]), None);
        assert_eq!(select(&[]), None);
    }

    #[test]
    fn 番号の順に読める間だけ読む() {
        let read = |names: &[&str]| {
            let files: HashMap<_, _> = names.iter().map(|&name| (Path::new(name), name)).collect();
            let motions = read_motions(&mut |name| Some(files.get(name)?.as_bytes().to_vec()));
            motions
                .into_iter()
                .map(|motion| {
                    let name = String::from_utf8(motion.file_image).unwrap();
                    (name, motion.is_loop)
                })
                .collect::<Vec<_>>()
        };
        let names = ["000.vmd", "001.vmd", "001L.vmd", "002L.vmd", "004.vmd"];
        assert_eq!(
            read(&names),
            [("000.vmd", false), ("001L.vmd", true), ("002L.vmd", true)]
                .map(|(name, is_loop)| (name.to_owned(), is_loop))
        );
        assert_eq!(read(&["001.vmd"]), []);
        // いつも内容を返す関数でも終わる。
        assert_eq!(read_motions(&mut |_| Some(Vec::new())).len(), 1000);
    }
}
