//! 編集と折り返しで1文字とみなす単位。異体字の番号を表す文字は、前の文字に含める。

use crate::font::is_variation;

/// `text`を1文字ずつに分ける。
pub(crate) fn letters(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let mut indices = rest.char_indices();
        let (_, first) = indices.next()?;
        let end = match indices.next() {
            None => rest.len(),
            Some((_, second)) if is_variation(second) && first != '\n' => {
                indices.next().map_or(rest.len(), |(index, _)| index)
            }
            Some((index, _)) => index,
        };
        let (letter, next) = rest.split_at(end);
        rest = next;
        Some(letter)
    })
}

/// 1文字ずつの、始まりのバイト位置と文字を返す。
pub(crate) fn letter_indices(text: &str) -> impl Iterator<Item = (usize, &str)> {
    letters(text).scan(0, |index, letter| {
        let start = *index;
        *index += letter.len();
        Some((start, letter))
    })
}

/// `index`より前で最も近い、文字の境目。なければ0。
pub(super) fn previous(text: &str, index: usize) -> usize {
    letter_indices(text)
        .map(|(start, _)| start)
        .take_while(|start| *start < index)
        .last()
        .unwrap_or(0)
}

/// `index`より後で最も近い、文字の境目。なければ`text`の長さ。
pub(super) fn next(text: &str, index: usize) -> usize {
    letter_indices(text)
        .map(|(start, _)| start)
        .find(|start| *start > index)
        .unwrap_or(text.len())
}

/// `index`が、文字の境目か、`text`の終わりか。
pub(super) fn is_boundary(text: &str, index: usize) -> bool {
    floor(text, index) == index
}

/// `index`以下で最も近い、文字の境目。
pub(super) fn floor(text: &str, index: usize) -> usize {
    if index >= text.len() {
        return text.len();
    }
    previous(text, index + 1)
}

/// 先頭から`num`文字までを返す。
pub(super) fn take(text: &str, num: usize) -> &str {
    let end = letter_indices(text)
        .nth(num)
        .map_or(text.len(), |(index, _)| index);
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 異体字の番号を表す文字。
    const VS: char = '\u{E0100}';

    #[test]
    fn 異体字の番号を前の文字に含める() {
        let text = format!("a葛{VS}😀\n{VS}{VS}");
        let expected = ["a", &format!("葛{VS}"), "😀", "\n", &format!("{VS}{VS}")];
        assert_eq!(letters(&text).collect::<Vec<_>>(), expected);
        assert_eq!(letters("").count(), 0);
    }

    #[test]
    fn 文字の境目を探す() {
        // 境目は、0、1、8、12。
        let text = format!("a葛{VS}😀");
        assert_eq!(text.len(), 12);
        for (index, prev, following, lower) in [
            (0, 0, 1, 0),
            (1, 0, 8, 1),
            (4, 1, 8, 1),
            (7, 1, 8, 1),
            (8, 1, 12, 8),
            (11, 8, 12, 8),
            (12, 8, 12, 12),
        ] {
            assert_eq!(previous(&text, index), prev, "{index}");
            assert_eq!(next(&text, index), following, "{index}");
            assert_eq!(floor(&text, index), lower, "{index}");
            assert_eq!(is_boundary(&text, index), index == lower, "{index}");
        }
        assert_eq!(floor(&text, 13), 12);
        assert!(!is_boundary(&text, 13));
        assert!(is_boundary("", 0));
    }

    #[test]
    fn 先頭の文字を取り出す() {
        let text = format!("葛{VS}bc");
        assert_eq!(take(&text, 0), "");
        assert_eq!(take(&text, 1), format!("葛{VS}"));
        assert_eq!(take(&text, 3), text);
        assert_eq!(take(&text, 4), text);
    }
}
