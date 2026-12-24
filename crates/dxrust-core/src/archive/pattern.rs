/// 名前がワイルドカードの条件に合うかを返す。英字の大文字と小文字を区別しない。
///
/// `*`は0文字以上、`?`は1文字に合う。Windowsの検索と同じく、最後の`.*`は拡張子のない名前にも合う。
pub(super) fn matches(pattern: &str, name: &str) -> bool {
    let name = upper(name);
    let is_match = |pattern: &str| matches_chars(&upper(pattern), &name);
    is_match(pattern) || pattern.strip_suffix(".*").is_some_and(is_match)
}

fn upper(text: &str) -> Vec<char> {
    text.chars().map(|c| c.to_ascii_uppercase()).collect()
}

fn matches_chars(pattern: &[char], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    // 最後に見た`*`の次の位置と、その`*`に合わせた範囲の終わり。
    let mut retry = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                p += 1;
                retry = Some((p, n));
            }
            Some(&c) if c == '?' || c == name[n] => {
                p += 1;
                n += 1;
            }
            _ => {
                // `*`に合わせる範囲を1文字延ばして、やり直す。
                let Some((after, end)) = &mut retry else {
                    return false;
                };
                *end += 1;
                (p, n) = (*after, *end);
            }
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}
