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
    VmdGravity,
    VmdMotion,
    load_mqo,
    load_mv1,
    load_pmd,
    load_pmx,
    load_vmd,
    load_x,
};

use crate::{Error, Vector, loader::Loader};

/// 1つの名前で探すVMDファイルの個数の上限。ファイルの名前に付ける番号は3桁。
const MOTION_MAX_NUM: usize = 1000;

/// ファイルの名前で指定できる、重力の番号の個数。原典と同じ。
const GRAVITY_MAX_NUM: usize = 256;

/// VMDファイルの名前の、番号の後の指定。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct MotionFlags {
    is_loop: bool,
    disable_physics: bool,
    gravity: Option<VmdGravity>,
}

impl MotionFlags {
    /// `flags`は、番号の後から`.`までの文字。大文字だけを指定とみなす。
    ///
    /// - `L`: 繰り返す
    /// - `NP`: 物理演算を使わない。`N`の次の文字は、`P`でなくても、`N`と合わせて1つの指定になる
    /// - `G`と番号: 番号で選ぶ重力
    /// - `G`と、`X`、`Y`、`Z`と`P`(正)、`M`(負)の組の並び: 重力の向き。組がなければ、重力がなくなる
    fn new(flags: &str) -> Self {
        let mut motion = Self::default();
        let mut flags = flags.chars().peekable();
        while let Some(flag) = flags.next() {
            match flag {
                'L' => motion.is_loop = true,
                'N' => motion.disable_physics |= flags.next() == Some('P'),
                'G' if flags.peek().is_some_and(char::is_ascii_digit) => {
                    let mut number = 0_usize;
                    while let Some(digit) = flags.peek().and_then(|digit| digit.to_digit(10)) {
                        number = number.saturating_mul(10).saturating_add(digit as usize);
                        flags.next();
                    }
                    // 原典は、番号より向きを優先する。
                    if !matches!(motion.gravity, Some(VmdGravity::Direction(_))) {
                        motion.gravity =
                            (number < GRAVITY_MAX_NUM).then_some(VmdGravity::Number(number));
                    }
                }
                'G' => {
                    let mut direction = match motion.gravity {
                        Some(VmdGravity::Direction(direction)) => direction,
                        _ => Vector::default(),
                    };
                    while let Some(axis) = flags.next_if(|axis| matches!(axis, 'X' | 'Y' | 'Z')) {
                        let sign = match flags.next_if(|sign| matches!(sign, 'M' | 'P')) {
                            Some('M') => -1.0,
                            Some(_) => 1.0,
                            None => continue,
                        };
                        match axis {
                            'X' => direction.x = sign,
                            'Y' => direction.y = sign,
                            _ => direction.z = sign,
                        }
                    }
                    motion.gravity = Some(VmdGravity::Direction(direction));
                }
                _ => {}
            }
        }
        motion
    }

    fn motion(self, file_image: Vec<u8>) -> VmdMotion {
        let Self {
            is_loop,
            disable_physics,
            gravity,
        } = self;
        VmdMotion {
            file_image,
            is_loop,
            disable_physics,
            gravity,
        }
    }
}

/// 内容から形式を判定して、モデルのデータを作る。
///
/// `motions`は、一緒に使うVMDファイルを読む関数。形式がPMDかPMXのときだけ呼ぶ。
fn load_model_data(
    file_image: &[u8],
    name: &str,
    options: &LoadModelOptions,
    motions: impl FnOnce() -> Result<Vec<VmdMotion>, Error>,
) -> Result<ModelData, Error> {
    Ok(match ModelFormat::detect(file_image) {
        Some(ModelFormat::Mv1) => load_mv1(file_image, name, options)?,
        Some(ModelFormat::Mqo) => load_mqo(file_image, name, options)?,
        Some(ModelFormat::Pmd) => load_pmd(file_image, name, &motions()?, options)?,
        Some(ModelFormat::Pmx) => load_pmx(file_image, name, &motions()?, options)?,
        Some(ModelFormat::Vmd) => load_vmd(file_image, name, options)?,
        Some(ModelFormat::X) => load_x(file_image, name, options)?,
        _ => return Err(ModelError::UnknownFormat.into()),
    })
}

/// `000L.vmd`か`000.vmd`から番号の順に、`read_file`が内容を返す間、VMDファイルを読む。
fn read_motions(read_file: &mut dyn FnMut(&Path) -> Option<Vec<u8>>) -> Vec<VmdMotion> {
    (0..MOTION_MAX_NUM)
        .map_while(|number| {
            ["L", ""].into_iter().find_map(|flags| {
                let file_image = read_file(Path::new(&format!("{number:03}{flags}.vmd")))?;
                Some(MotionFlags::new(flags).motion(file_image))
            })
        })
        .collect()
}

/// ファイルから、モデルのデータを作る。モデルの名前は、ファイルの名前から拡張子を除いたものにする。
pub fn load_model_file(
    loader: &Loader,
    path: &Path,
    options: &LoadModelOptions,
) -> Result<ModelData, Error> {
    let file_image = loader.file_read_fully_load(path)?;
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    load_model_data(&file_image, &name, options, || {
        let mut motions = loader.load_option_motions(options)?;
        motions.extend(loader.load_motions(path)?);
        Ok(motions)
    })
}

/// 利用者の関数で読むファイルから、名前のないモデルのデータを作る。
pub fn load_model_mem(
    loader: &Loader,
    file_image: &[u8],
    read_file: &mut dyn FnMut(&Path) -> Option<Vec<u8>>,
    options: &LoadModelOptions,
) -> Result<ModelData, Error> {
    load_model_data(file_image, "", options, || {
        let mut motions = loader.load_option_motions(options)?;
        motions.extend(read_motions(read_file));
        Ok(motions)
    })
}

impl Loader {
    /// [`LoadModelOptions::anim_file_path`]のVMDファイルを読む。
    ///
    /// 番号の付いたファイルがなければ、指定されたパスのファイルを読む。
    fn load_option_motions(&self, options: &LoadModelOptions) -> Result<Vec<VmdMotion>, Error> {
        let Some(path) = &options.anim_file_path else {
            return Ok(Vec::new());
        };
        let motions = self.load_motions(path)?;
        if !motions.is_empty() {
            return Ok(motions);
        }
        let file_image = self.file_read_fully_load(path)?;
        Ok(vec![MotionFlags::default().motion(file_image)])
    }

    /// `path`から拡張子を除いた名前に、番号を付けたVMDファイルを、000番から順に読む。
    fn load_motions(&self, path: &Path) -> Result<Vec<VmdMotion>, Error> {
        let mut motions = Vec::new();
        for number in 0..MOTION_MAX_NUM {
            let Some((path, flags)) = self.find_motion(path, number) else {
                break;
            };
            motions.push(flags.motion(self.file_read_fully_load(&path)?));
        }
        Ok(motions)
    }

    /// `number`番のVMDファイルのパスと、名前の指定を返す。
    fn find_motion(&self, path: &Path, number: usize) -> Option<(PathBuf, MotionFlags)> {
        let mut prefix = path.file_stem()?.to_owned();
        prefix.push(format!("{number:03}"));
        let mut pattern = prefix.clone();
        pattern.push("*.vmd");
        let pattern = path.with_file_name(pattern);
        let files = match self.file_read_create_info(&pattern) {
            Ok(files) => files,
            // アニメーションがなくてもモデルは使えるので、検索できない読み込み方法でも読めるようにする。
            Err(error) => {
                self.log(format_args!(
                    "VMDファイルを検索できません: {}: {error}",
                    pattern.display()
                ));
                return None;
            }
        };
        let names = files.into_iter().filter(|file| !file.is_dir);
        let (name, flags) = select_motion(names.map(|file| file.name), &prefix)?;
        Some((path.with_file_name(name), flags))
    }
}

/// `names`から、`prefix`で始まるVMDファイルの名前と、その指定を返す。複数あれば、名前の順で最初のもの。
fn select_motion(
    names: impl Iterator<Item = OsString>,
    prefix: &OsStr,
) -> Option<(OsString, MotionFlags)> {
    names
        .filter_map(|name| {
            let flags = motion_flags(&name.to_string_lossy(), &prefix.to_string_lossy())?;
            Some((name, flags))
        })
        .min_by(|(a, _), (b, _)| a.cmp(b))
}

/// `prefix`で始まるVMDファイルの名前なら、`prefix`の後の指定を返す。大文字と小文字は区別しない。
fn motion_flags(name: &str, prefix: &str) -> Option<MotionFlags> {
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
    Some(MotionFlags::new(flags))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn 名前の指定から繰り返すかを決める() {
        let is_loop = |name, prefix| Some(motion_flags(name, prefix)?.is_loop);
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
            assert_eq!(is_loop(name, "踊り000"), expected, "{name}");
        }
        assert_eq!(is_loop("DANCE.a000L.vmd", "Dance.A000"), Some(true));
    }

    #[test]
    fn 名前の指定から物理演算を使わないかを決める() {
        for (name, expected) in [
            ("a000.vmd", false),
            ("a000L.vmd", false),
            ("a000NP.vmd", true),
            ("a000LNP.vmd", true),
            ("a000GYMNP.vmd", true),
            ("a000G12NP.vmd", true),
            ("a000NPNX.vmd", true),
            ("a000N.vmd", false),
            ("a000P.vmd", false),
            ("a000NNP.vmd", false),
            ("a000np.vmd", false),
            ("a000.NP.vmd", false),
        ] {
            let flags = motion_flags(name, "a000").unwrap();
            assert_eq!(flags.disable_physics, expected, "{name}");
        }
    }

    #[test]
    fn 名前の指定から重力を決める() {
        let direction = |x, y, z| Some(VmdGravity::Direction(Vector::new(x, y, z)));
        let number = |number| Some(VmdGravity::Number(number));
        for (flags, expected) in [
            ("", None),
            ("LNP", None),
            ("G0", number(0)),
            ("G7L", number(7)),
            ("G012", number(12)),
            ("G255", number(255)),
            ("G256", None),
            ("G99999999999999999999999", None),
            ("G1G2", number(2)),
            // 向きがなければ、重力がなくなる。
            ("G", direction(0.0, 0.0, 0.0)),
            ("GL", direction(0.0, 0.0, 0.0)),
            ("GX", direction(0.0, 0.0, 0.0)),
            ("GXP", direction(1.0, 0.0, 0.0)),
            ("GXM", direction(-1.0, 0.0, 0.0)),
            ("GYP", direction(0.0, 1.0, 0.0)),
            ("GYM", direction(0.0, -1.0, 0.0)),
            ("GZP", direction(0.0, 0.0, 1.0)),
            ("GZM", direction(0.0, 0.0, -1.0)),
            ("GXPYMZP", direction(1.0, -1.0, 1.0)),
            ("GXPXM", direction(-1.0, 0.0, 0.0)),
            ("GXYM", direction(0.0, -1.0, 0.0)),
            // 並びが途切れた後は、重力の指定ではない。
            ("GXPLYM", direction(1.0, 0.0, 0.0)),
            ("GP", direction(0.0, 0.0, 0.0)),
            ("XPYM", None),
            ("GXPGYM", direction(1.0, -1.0, 0.0)),
            // 番号より向きを優先する。
            ("G1GYM", direction(0.0, -1.0, 0.0)),
            ("GYMG1", direction(0.0, -1.0, 0.0)),
            // `N`の次の文字は、別の指定にならない。
            ("NG1", None),
            ("Gｘ", direction(0.0, 0.0, 0.0)),
        ] {
            assert_eq!(MotionFlags::new(flags).gravity, expected, "{flags}");
        }
        // 重力の後の指定も読む。
        assert!(MotionFlags::new("GYML").is_loop);
        assert!(MotionFlags::new("G1L").is_loop);
    }

    #[test]
    fn 複数のファイルから名前の順で最初のものを選ぶ() {
        let select = |names: &[&str]| {
            select_motion(names.iter().map(OsString::from), OsStr::new("a000"))
                .map(|(name, flags)| (name.into_string().unwrap(), flags.is_loop))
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
