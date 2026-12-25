//! 文書がソースコードと依存関係に一致することの試験。
//!
//! `docs/api-inventory.csv`では、DxLibの全関数に、実在する公開APIか、設けない理由があることを確かめる。
//! `THIRD_PARTY_NOTICES.md`では、すべての依存クレートの表示があることを確かめる。
//! ファイルの文字列だけを調べ、OSの機能は使わない。

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

/// 表の1行。
struct Row<'a> {
    name: &'a str,
    category: &'a str,
    unit: &'a str,
    api: &'a str,
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: impl AsRef<Path>) -> String {
    let path = root().join(path);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn rows(table: &str) -> Vec<Row<'_>> {
    let mut lines = table.lines();
    assert_eq!(
        lines.next(),
        Some("関数,ヘッダー,行,宣言数,区分,作業単位,対応")
    );
    lines
        .map(|line| {
            let cells: Vec<_> = line.split(',').collect();
            let [name, _, _, _, category, unit, api] = cells[..] else {
                panic!("列の数が違う: {line}");
            };
            Row {
                name,
                category,
                unit,
                api,
            }
        })
        .collect()
}

/// 識別子に使う文字の並びに分ける。
fn words(text: &str) -> BTreeSet<&str> {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|word| !word.is_empty())
        .collect()
}

/// 先頭にある識別子。マクロの引数の`$name`も1つの識別子とみなす。
fn first_word(text: &str) -> &str {
    let end = text
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '$')
        .unwrap_or(text.len());
    &text[..end]
}

/// `pub`の後の、項目の種類と名前。
fn public_item(line: &str) -> Option<(&str, &str)> {
    let mut rest = line.strip_prefix("pub ")?;
    for modifier in ["const fn ", "unsafe fn "] {
        if rest.starts_with(modifier) {
            rest = &rest[modifier.len() - "fn ".len()..];
        }
    }
    let (kind, rest) = rest.split_once(' ')?;
    let kinds = ["fn", "struct", "enum", "trait", "type", "const", "static"];
    kinds.contains(&kind).then(|| (kind, first_word(rest)))
}

/// `source`にある公開された項目の名前を`apis`に加える。型の中の項目は`型::名前`とする。
///
/// rustfmtで整形してあるので、字下げで、項目がどの型の中にあるかが分かる。
fn collect(source: &str, apis: &mut BTreeSet<String>) {
    let mut found = Vec::new();
    // マクロの中の`impl`は、呼び出しに書いた型の名前に置き換える。
    let mut macros: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut macro_name = "";
    // 行を分けて引数を書いている、マクロの呼び出しの名前。
    let mut called = "";
    // 今の行を囲む型の名前と、`pub`のない行も公開された項目とみなすか。
    let mut owner: Option<(&str, bool)> = None;
    for line in source.lines() {
        if let Some(rest) = line.strip_prefix("macro_rules! ") {
            macro_name = first_word(rest);
        } else if line == "}" {
            macro_name = "";
        }
        if let Some((name, arguments)) = line.split_once("!(") {
            macros.entry(name).or_default().push(first_word(arguments));
        } else if let Some(name) = line.strip_suffix("! {") {
            called = name;
        } else if !called.is_empty() && !line.trim_start().starts_with(['/', '#']) {
            // 引数の前の、説明と属性を除いた最初の行。
            macros
                .entry(called)
                .or_default()
                .push(first_word(line.trim_start()));
            called = "";
        }
        // マクロの定義の中は、2段深い。
        let code = if macro_name.is_empty() {
            line
        } else {
            line.strip_prefix("        ").unwrap_or(line)
        };
        let Some(member) = code.strip_prefix("    ") else {
            if let Some((kind, name)) = public_item(code) {
                found.push((macro_name, "", name));
                owner = ["struct", "enum"]
                    .contains(&kind)
                    .then_some((name, kind == "enum"));
            } else if let Some(rest) = code.strip_prefix("impl") {
                // `impl<T: Real>`の型引数と、`for`の前のトレイトを除く。
                let rest = match rest.strip_prefix('<') {
                    Some(generics) => generics.split_once("> ").map_or("", |(_, rest)| rest),
                    None => rest.trim_start(),
                };
                owner = (!rest.contains(" for ")).then_some((first_word(rest), false));
            } else if code.starts_with('}') {
                owner = None;
            }
            continue;
        };
        let Some((name, is_enum)) = owner else {
            continue;
        };
        if let Some((_, item)) = public_item(member) {
            found.push((macro_name, name, item));
        } else if let Some(field) = member.strip_prefix("pub ") {
            found.push((macro_name, name, first_word(field)));
        } else if is_enum && member.starts_with(|c: char| c.is_ascii_uppercase()) {
            found.push((macro_name, name, first_word(member)));
        }
    }
    for (macro_name, owner, item) in found {
        let path = match owner {
            "" => item.to_owned(),
            _ => format!("{owner}::{item}"),
        };
        match macros.get(macro_name) {
            Some(types) => apis.extend(types.iter().map(|name| path.replace("$name", name))),
            None => {
                apis.insert(path);
            }
        }
    }
}

fn sources(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
}

/// すべてのクレートのソースコード。
fn all_sources() -> Vec<String> {
    let mut files = Vec::new();
    for name in ["dxrust", "dxrust-core", "dxrust-codec", "dxrust-model"] {
        sources(&root().join("crates").join(name).join("src"), &mut files);
    }
    files.iter().map(read).collect()
}

/// `differences.md`で説明に使う名前。文字列の長さを渡す版は、元の関数の説明で足りる。
fn explained(name: &str, words: &BTreeSet<&str>) -> bool {
    let base = name.strip_suffix("WithStrLen").unwrap_or(name);
    let base = base.strip_suffix('_').unwrap_or(base);
    words.contains(name) || words.contains(base)
}

#[test]
fn 公開された項目を集める() {
    let mut apis = BTreeSet::new();
    collect(
        "pub struct A {
    pub field: u8,
    hidden: u8,
}

impl<T: Copy> A<T> {
    pub const LIMIT: u8 = 1;
    pub const fn method(&self) {}
    pub(crate) fn inner(&self) {}
    fn private(&self) {}
}

impl From<u8> for A {
    pub fn not_inherent() {}
}

pub enum B {
    One,
    /// 説明
    Two { value: u8 },
}

struct Hidden;

pub(crate) fn hidden_function() {}
pub fn function() {}

macro_rules! add {
    ($(#[$meta:meta])* $name:ident) => {
        pub struct $name(u8);

        impl $name {
            pub fn made() {}
        }
    };
}

add!(C);
add! {
    /// 説明
    #[derive(Clone)]
    D
}
",
        &mut apis,
    );
    let expected = [
        "A",
        "A::LIMIT",
        "A::field",
        "A::method",
        "B",
        "B::One",
        "B::Two",
        "C",
        "C::made",
        "D",
        "D::made",
        "function",
    ];
    assert_eq!(
        apis.iter().map(String::as_str).collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn 全関数に対応する公開apiか設けない理由がある() {
    let table = read("docs/api-inventory.csv");
    let differences = read("docs/differences.md");
    let differences = words(&differences);
    let mut apis = BTreeSet::new();
    for source in all_sources() {
        collect(&source, &mut apis);
    }
    // 利用者が使える型と関数は、`dxrust`か、その`math`と`geometry`から公開されている。
    let exports = [
        "crates/dxrust/src/lib.rs",
        "crates/dxrust-core/src/math/mod.rs",
        "crates/dxrust-core/src/geometry/mod.rs",
    ]
    .map(read);
    let exports: BTreeSet<_> = exports.iter().flat_map(|text| words(text)).collect();

    let mut problems = Vec::new();
    for row in rows(&table) {
        let name = row.name;
        match row.category {
            "実装" | "統合" if row.api == "なし" => {
                if !explained(name, &differences) {
                    problems.push(format!("{name}: 設けない理由がdifferences.mdにない"));
                }
            }
            "実装" | "統合" => {
                if row.api.is_empty() {
                    problems.push(format!("{name}: 対応が空"));
                }
                for path in row.api.split(' ') {
                    let item = path.strip_prefix("geometry::").unwrap_or(path);
                    let top = item.split("::").next().unwrap();
                    if !apis.contains(item) || !exports.contains(top) {
                        problems.push(format!("{name}: {path}がない"));
                    }
                }
            }
            "代替:Rust標準" => {
                if row.api.is_empty() {
                    problems.push(format!("{name}: 代わりに使うものがない"));
                }
            }
            _ => {
                if !row.api.is_empty() {
                    problems.push(format!("{name}: 実装しない関数に対応がある"));
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn 区分と作業単位の数がロードマップと一致する() {
    let table = read("docs/api-inventory.csv");
    let roadmap = read("docs/roadmap.md");
    let rows = rows(&table);
    let names: BTreeSet<_> = rows.iter().map(|row| row.name).collect();
    assert_eq!(names.len(), rows.len(), "同じ関数が2回ある");

    let mut categories = BTreeMap::new();
    let mut units = BTreeMap::new();
    for row in &rows {
        *categories.entry(row.category).or_insert(0) += 1;
        if !row.unit.is_empty() {
            *units.entry(row.unit).or_insert(0) += 1;
        }
        let is_assigned = ["実装", "統合"].contains(&row.category);
        assert_eq!(is_assigned, !row.unit.is_empty(), "{}", row.name);
    }

    let cells = |line: &'_ str| -> Vec<String> {
        line.split('|').map(|cell| cell.trim().to_owned()).collect()
    };
    let mut expected_categories = BTreeMap::new();
    let mut expected_units = BTreeMap::new();
    let mut lines = roadmap.lines();
    lines.find(|line| line.starts_with("| 区分 |")).unwrap();
    for line in lines.by_ref().skip(1).take_while(|line| !line.is_empty()) {
        let cells = cells(line);
        expected_categories.insert(cells[1].clone(), cells[2].parse::<i32>().unwrap());
    }
    lines.find(|line| line.starts_with("| 単位 |")).unwrap();
    for line in lines.skip(1).take_while(|line| !line.is_empty()) {
        let cells = cells(line);
        let name = cells[1].split(['[', ']']).nth(1).unwrap().to_owned();
        let count = cells[3].parse::<i32>().unwrap();
        if count > 0 {
            expected_units.insert(name, count);
        }
    }
    let owned = |map: BTreeMap<&str, i32>| -> BTreeMap<String, i32> {
        map.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
    };
    assert_eq!(owned(categories), expected_categories);
    assert_eq!(owned(units), expected_units);
}

#[test]
fn 実装しない関数の代わりになる項目がない() {
    let table = read("docs/api-inventory.csv");
    let sources = all_sources();
    let aliases: BTreeSet<_> = sources
        .iter()
        .flat_map(|source| source.split("doc(alias = \"").skip(1))
        .map(|rest| rest.split('"').next().unwrap())
        .collect();
    assert!(
        aliases.contains("CreateGraphFromMem"),
        "別名を集められていない"
    );

    let mut apis = BTreeSet::new();
    for source in &sources {
        collect(source, &mut apis);
    }
    let methods: BTreeSet<_> = apis
        .iter()
        .map(|path| path.rsplit("::").next().unwrap())
        .map(|name| name.replace('_', "").to_lowercase())
        .collect();
    for row in rows(&table) {
        if row.category.starts_with("対象外") || row.category.starts_with("保留") {
            assert!(!aliases.contains(row.name), "{}", row.name);
            let name = row.name.replace('_', "").to_lowercase();
            assert!(!methods.contains(&name), "{}", row.name);
        }
    }
}

#[test]
fn 第三者の著作権表示が依存クレートと一致する() {
    let lock = read("Cargo.lock");
    let crates: BTreeSet<_> = lock
        .split("[[package]]")
        .filter(|package| package.contains("\nsource = "))
        .map(|package| package.split('"').nth(1).unwrap())
        .collect();
    assert!(crates.contains("windows"), "依存クレートを読めていない");

    let notices = read("THIRD_PARTY_NOTICES.md");
    // 見出しか、表の1列目に名前を書く。DxLibとMersenne Twisterは、クレートではない。
    let listed: BTreeSet<_> = notices
        .lines()
        .filter_map(|line| {
            line.strip_prefix("| `")
                .and_then(|row| row.split('`').next())
                .or_else(|| line.strip_prefix("## ").filter(|name| name.is_ascii()))
        })
        .filter(|name| !["DxLib", "Mersenne Twister"].contains(name))
        .collect();
    assert_eq!(listed, crates);
}

#[test]
fn サンプルがreadmeと一致する() {
    let readme = read("README.md");
    let listed: BTreeSet<_> = readme
        .lines()
        .filter_map(|line| line.strip_prefix("| `")?.split('`').next())
        .map(str::to_owned)
        .collect();
    let examples: BTreeSet<_> = fs::read_dir(root().join("crates/dxrust/examples"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
        .map(|path| path.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    assert_eq!(listed, examples);
}
