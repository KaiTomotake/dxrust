use std::path::{Component, Path, PathBuf, Prefix};

use crate::Error;

/// パスをフルパスに変換します。DxLibの`ConvertFullPath`に当たります。
///
/// `.`と`..`を取り除きます。ルートより上には移動しません。ファイルがあるかは確かめません。
///
/// Windowsでは、`\`で始まるパスは`current_dir`のドライブのルートから、`C:data`のようにドライブ名の直後に
/// `\`がないパスは、そのドライブのルートからのパスとして扱います。
///
/// # Errors
///
/// 結果がフルパスにならないとき、つまり`src`と`current_dir`がどちらもフルパスでないときは、
/// [`Error::InvalidArgument`]を返します。
pub fn convert_full_path(
    src: impl AsRef<Path>,
    current_dir: impl AsRef<Path>,
) -> Result<PathBuf, Error> {
    let (src, current_dir) = (src.as_ref(), current_dir.as_ref());
    let src_prefix = prefix(src);

    let base = src_prefix.clone().or_else(|| prefix(current_dir));
    let is_absolute = src_prefix.is_some() || src.has_root() || current_dir.is_absolute();
    if !is_absolute || (cfg!(windows) && base.is_none()) {
        return Err(Error::invalid_argument(
            "current_dir",
            "フルパスを指定してください",
        ));
    }

    let mut names = vec![];
    if src_prefix.is_none() && !src.has_root() {
        push_names(&mut names, current_dir);
    }
    push_names(&mut names, src);

    let mut full = base.unwrap_or_default();
    full.push(std::path::MAIN_SEPARATOR_STR);
    full.extend(names);
    Ok(full)
}

/// ドライブ名などの、Windowsのパスの接頭辞。区切りの`/`は`\`に直す。
fn prefix(path: &Path) -> Option<PathBuf> {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return None;
    };
    let mut result = PathBuf::new();
    match prefix.kind() {
        Prefix::UNC(server, share) => {
            let mut text = std::ffi::OsString::from(r"\\");
            text.push(server);
            text.push(r"\");
            text.push(share);
            result.push(text);
        }
        _ => result.push(prefix.as_os_str()),
    }
    Some(result)
}

fn push_names<'a>(names: &mut Vec<&'a std::ffi::OsStr>, path: &'a Path) {
    for component in path.components() {
        match component {
            Component::Normal(name) => names.push(name),
            Component::ParentDir => {
                names.pop();
            }
            Component::Prefix(_) | Component::RootDir | Component::CurDir => {}
        }
    }
}
