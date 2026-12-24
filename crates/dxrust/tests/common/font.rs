//! 試験用のフォント。

use windows::Win32::{
    Foundation::HANDLE,
    Graphics::Gdi::{AddFontMemResourceEx, RemoveFontMemResourceEx},
};

/// 文字`A`、`Ａ`(U+FF21)、U+1F600、`𠮷`(U+20BB7)だけを持つ、TrueTypeフォントのファイルを作る。字形は、すべて同じ。
///
/// 1000を文字の大きさとして、行の高さは1000で、字形は、大きさが`width`×`height`の長方形になる。次の文字までの幅は800で、
/// 字形は、それらを越えてはみ出してよい。
///
/// フォント全体の情報(`head`)には、字形の正しい範囲を書く。範囲を越える字形があると、Windowsは字形の大きさを正しく返さない。
pub fn wide_font_file(name: &str, (width, height): (i32, i32)) -> Vec<u8> {
    fn join(values: &[i32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| (*value as u16).to_be_bytes())
            .collect()
    }
    const LEFT: i32 = 100;
    const BOTTOM: i32 = 0;
    let (right, top) = (LEFT + width, BOTTOM + height);

    let mut glyph = join(&[1, LEFT, BOTTOM, right, top, 3, 0]);
    glyph.extend([1; 4]);
    glyph.extend(join(&[LEFT, 0, width, 0]));
    glyph.extend(join(&[BOTTOM, height, 0, -height]));
    let mut os2 = join(&[1, 800, 400, 5, 0]);
    os2.extend(join(&[600, 600, 0, 100, 600, 600, 0, 400, 50, 300, 0]));
    // PANOSEと、文字の範囲、製造元。
    os2.extend([0; 10]);
    os2.extend(join(&[0, 1, 0x200, 0, 0, 0, 0, 0, 0x2020, 0x2020]));
    os2.extend(join(&[0x40, 0x41, 0xff21, 800, -200, 0, 800, 200]));
    // 対応する文字セット。西欧と日本語。
    os2.extend(join(&[2, 1, 0, 0]));
    let names = [name, "Regular", name, name, "Version 1.0", "DxrustWide"];
    let mut name_table = join(&[0, names.len() as i32, 6 + 12 * names.len() as i32]);
    let mut strings = Vec::new();
    for (id, value) in names.iter().enumerate() {
        let value: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let id = [1, 2, 3, 4, 5, 6][id];
        let (length, offset) = (value.len() as i32, strings.len() as i32);
        name_table.extend(join(&[3, 1, 0x409, id, length, offset]));
        strings.extend(value);
    }
    name_table.extend(strings);

    let mut head = join(&[1, 0, 1, 0, 0, 0, 0x5f0f, 0x3cf5, 0, 1000]);
    head.extend([0; 16]);
    head.extend(join(&[LEFT, BOTTOM, right, top, 0, 8, 2, 0, 0]));
    // U+FFFFまでの文字の表(形式4)と、すべての文字の表(形式12)。
    let mut cmap = join(&[0, 2, 3, 1, 0, 20, 3, 10, 0, 60]);
    cmap.extend(join(&[4, 40, 0, 6, 4, 1, 2]));
    cmap.extend(join(&[0x41, 0xff21, 0xffff, 0, 0x41, 0xff21, 0xffff]));
    cmap.extend(join(&[1 - 0x41, 1 - 0xff21, 1, 0, 0, 0]));
    cmap.extend(join(&[12, 0, 0, 64, 0, 0, 0, 4]));
    cmap.extend(join(&[0, 0x41, 0, 0x41, 0, 1]));
    cmap.extend(join(&[0, 0xff21, 0, 0xff21, 0, 1]));
    cmap.extend(join(&[1, 0xf600, 1, 0xf600, 0, 1]));
    cmap.extend(join(&[2, 0x0bb7, 2, 0x0bb7, 0, 1]));
    let mut post = join(&[3]);
    post.resize(32, 0);
    // タグの順に並べる。
    let tables: [(&[u8; 4], Vec<u8>); 10] = [
        (b"OS/2", os2),
        (b"cmap", cmap),
        (b"glyf", glyph.clone()),
        (b"head", head),
        (
            b"hhea",
            join(&[
                1,
                0,
                800,
                -200,
                0,
                800,
                LEFT,
                800 - right,
                right,
                1,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                2,
            ]),
        ),
        (b"hmtx", join(&[800, 0, 800, LEFT])),
        (b"loca", join(&[0, 0, glyph.len() as i32 / 2])),
        (
            b"maxp",
            join(&[1, 0, 2, 4, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
        ),
        (b"name", name_table),
        (b"post", post),
    ];
    let sum = |data: &[u8]| {
        data.chunks(4).fold(0_u32, |sum, chunk| {
            let mut word = [0; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            sum.wrapping_add(u32::from_be_bytes(word))
        })
    };
    let mut file = join(&[1, 0, tables.len() as i32, 128, 3, 32]);
    let mut offset = file.len() + 16 * tables.len();
    for (tag, table) in &tables {
        file.extend(*tag);
        for value in [sum(table), offset as u32, table.len() as u32] {
            file.extend(value.to_be_bytes());
        }
        offset += table.len().next_multiple_of(4);
    }
    let mut head_position = 0;
    for (tag, table) in &tables {
        if *tag == b"head" {
            head_position = file.len();
        }
        file.extend(table);
        file.resize(file.len().next_multiple_of(4), 0);
    }
    let adjustment = 0xb1b0_afba_u32.wrapping_sub(sum(&file));
    file[head_position + 8..head_position + 12].copy_from_slice(&adjustment.to_be_bytes());
    file
}

/// 文字`A`の字形が、次の文字までの幅や行の高さを越えられるフォント。破棄すると、使えなくなる。
///
/// 使う`Font`より後に破棄する。
pub struct WideFont(HANDLE);

impl WideFont {
    /// 大きさ1000のときの字形の大きさを指定して、`name`のフォントを使えるようにする。
    pub fn new(name: &str, size: (i32, i32)) -> Self {
        let file = wide_font_file(name, size);
        let num = 0;
        // SAFETY: `file`は、渡した長さの読み取れるデータである。`num`は読み取れる。
        let font = unsafe {
            AddFontMemResourceEx(
                file.as_ptr().cast(),
                file.len() as u32,
                None,
                &raw const num,
            )
        };
        assert!(!font.is_invalid());
        Self(font)
    }
}

impl Drop for WideFont {
    fn drop(&mut self) {
        // SAFETY: `AddFontMemResourceEx`が返した値で、まだ解放していない。
        let _ = unsafe { RemoveFontMemResourceEx(self.0) };
    }
}
