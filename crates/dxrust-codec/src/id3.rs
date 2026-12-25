//! MP3ファイルのタグ(ID3v1とID3v2)の読み取り。

use std::io::{self, Read, Seek, SeekFrom};

use dxrust_core::CharCodeFormat;
use flate2::read::ZlibDecoder;

/// ID3v1のタグのバイト数。ファイルの最後にある。
const V1_BYTES: usize = 128;

/// ID3v2のタグの、ヘッダーのバイト数。
const V2_HEADER_BYTES: usize = 10;

/// 圧縮されたフレームを展開した後の、最大のバイト数。ID3v2のタグ全体の最大の大きさと同じ。
const MAX_FRAME: u32 = 1 << 28;

/// 表紙(front cover)を表す、画像の種類。
const FRONT_COVER: u8 = 3;

/// MP3ファイルのタグに書かれた情報です。書かれていない項目は`None`です。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Mp3TagInfo {
    /// 曲名。
    pub title: Option<String>,
    /// アーティスト名。
    pub artist: Option<String>,
    /// アルバム名。
    pub album: Option<String>,
    /// 発表された年。
    pub year: Option<String>,
    /// コメント。
    pub comment: Option<String>,
    /// トラック番号。`3/12`のように、全体の数が付いていることがあります。
    pub track: Option<String>,
    /// ジャンル。番号で書かれているときは、ID3の仕様で決められた名前にします。
    pub genre: Option<String>,
    /// ジャケット画像の、画像ファイルの内容。
    pub picture: Option<Vec<u8>>,
}

/// タグを読みます。タグがなければ`None`を返します。
///
/// ID3v2(2.2、2.3、2.4)の情報を優先し、ない項目をID3v1の情報で補います。壊れているフレームと、対応しないフレーム
/// (暗号化されたものなど)は、ないものとします。
///
/// # Errors
///
/// `source`を読めないときは、その原因。
pub fn read_tag(mut source: impl Read + Seek) -> io::Result<Option<Mp3TagInfo>> {
    let v1 = read_v1(&mut source)?;
    let v2 = read_v2(&mut source)?;
    Ok(match (v1, v2) {
        (Some(v1), Some(v2)) => Some(Mp3TagInfo {
            title: v2.title.or(v1.title),
            artist: v2.artist.or(v1.artist),
            album: v2.album.or(v1.album),
            year: v2.year.or(v1.year),
            comment: v2.comment.or(v1.comment),
            track: v2.track.or(v1.track),
            genre: v2.genre.or(v1.genre),
            picture: v2.picture,
        }),
        (v1, v2) => v2.or(v1),
    })
}

fn read_v1(source: &mut (impl Read + Seek)) -> io::Result<Option<Mp3TagInfo>> {
    let size = source.seek(SeekFrom::End(0))?;
    let Some(start) = size.checked_sub(V1_BYTES as u64) else {
        return Ok(None);
    };
    source.seek(SeekFrom::Start(start))?;
    let mut tag = [0; V1_BYTES];
    source.read_exact(&mut tag)?;
    Ok(parse_v1(&tag))
}

fn parse_v1(tag: &[u8; V1_BYTES]) -> Option<Mp3TagInfo> {
    let fields = tag.strip_prefix(b"TAG")?;
    let text = |start: usize, len: usize| v1_text(&fields[start..start + len]);
    // コメントの最後の2バイトが0とそれ以外の値なら、ID3v1.1のトラック番号である。
    let track = match fields[122..124] {
        [0, track] if track != 0 => Some(track.to_string()),
        _ => None,
    };
    Some(Mp3TagInfo {
        title: text(0, 30),
        artist: text(30, 30),
        album: text(60, 30),
        year: text(90, 4),
        comment: text(94, if track.is_some() { 28 } else { 30 }),
        track,
        genre: genre_name(fields[124].into()).map(Into::into),
        picture: None,
    })
}

/// ID3v1の文字列。原典と同じくShift_JISとみなす。
fn v1_text(bytes: &[u8]) -> Option<String> {
    let bytes = until_nul(bytes);
    let decode = |bytes| CharCodeFormat::ShiftJis.decode(bytes).ok();
    // 決まった長さで切られるので、最後の文字は途中までのことがある。
    let text = decode(bytes)
        .or_else(|| decode(bytes.split_last()?.1))
        .unwrap_or_else(|| latin1(bytes));
    non_empty(text.trim_end().to_owned())
}

fn until_nul(bytes: &[u8]) -> &[u8] {
    bytes.split(|byte| *byte == 0).next().unwrap_or_default()
}

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| char::from(*byte)).collect()
}

fn non_empty(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

fn read_v2(source: &mut (impl Read + Seek)) -> io::Result<Option<Mp3TagInfo>> {
    source.seek(SeekFrom::Start(0))?;
    let mut header = Vec::new();
    source
        .take(V2_HEADER_BYTES as u64)
        .read_to_end(&mut header)?;
    let &[b'I', b'D', b'3', version @ 2..=4, _, flags, ref size @ ..] = &header[..] else {
        return Ok(None);
    };
    let Some(size) = syncsafe(size) else {
        return Ok(None);
    };
    let mut body = Vec::new();
    source.take(size.into()).read_to_end(&mut body)?;
    Ok(Some(parse_v2(version, flags, body)))
}

/// 1バイトに7ビットずつ入れた、4バイトの数。
fn syncsafe(bytes: &[u8]) -> Option<u32> {
    let bytes = bytes.first_chunk::<4>()?;
    Some(
        bytes
            .iter()
            .fold(0, |value, byte| value << 7 | u32::from(byte & 0x7F)),
    )
}

fn big_endian(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(*bytes.first_chunk()?))
}

/// 音の始まりと間違われないように、0xFFの後に入れた0を取り除く。
fn remove_unsynchronisation(bytes: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(bytes.len());
    let mut after_ff = false;
    for &byte in bytes {
        if !(after_ff && byte == 0) {
            output.push(byte);
        }
        after_ff = byte == 0xFF;
    }
    output
}

fn parse_v2(version: u8, flags: u8, mut body: Vec<u8>) -> Mp3TagInfo {
    const UNSYNCHRONISED: u8 = 0x80;
    /// ID3v2.2では、圧縮を表す。方法が決められていないので、仕様は、タグの全体を無視するよう求めている。
    const EXTENDED_HEADER: u8 = 0x40;

    let mut tag = V2Tag::default();
    let is_unsynchronised = flags & UNSYNCHRONISED != 0;
    // ID3v2.4では、フレームごとに取り除く。
    if is_unsynchronised && version < 4 {
        body = remove_unsynchronisation(&body);
    }
    let skipped = match (flags & EXTENDED_HEADER != 0, version) {
        (false, _) => Some(0),
        (true, 2) => None,
        // 大きさに、それ自身の4バイトを含まない。
        (true, 3) => big_endian(&body).and_then(|size| size.checked_add(4)),
        (true, _) => syncsafe(&body),
    };
    let mut rest = skipped
        .and_then(|skipped| body.get(skipped as usize..))
        .unwrap_or_default();
    while let Some((frame, next)) = Frame::split(version, rest) {
        // 使わないフレームは、展開しない。
        if is_used(frame.id)
            && let Some(data) = frame.data(version, is_unsynchronised)
        {
            tag.add(frame.id, &data);
        }
        rest = next;
    }
    tag.info
}

fn is_used(id: &[u8]) -> bool {
    const IDS: [&[u8]; 17] = [
        b"TIT2", b"TPE1", b"TALB", b"TYER", b"TDRC", b"TRCK", b"TCON", b"COMM", b"APIC", b"TT2",
        b"TP1", b"TAL", b"TYE", b"TRK", b"TCO", b"COM", b"PIC",
    ];
    IDS.contains(&id)
}

/// フレーム1つ。
struct Frame<'a> {
    /// ID3v2.2では3文字、ほかは4文字。
    id: &'a [u8],
    /// 内容の形式を表す、ヘッダーの最後のバイト。
    format: u8,
    body: &'a [u8],
}

impl<'a> Frame<'a> {
    /// 先頭のフレームと、その後ろに分ける。フレームが続いていなければ`None`を返す。
    fn split(version: u8, bytes: &'a [u8]) -> Option<(Self, &'a [u8])> {
        let (id, size, format, rest) = if version == 2 {
            let (header, rest) = bytes.split_first_chunk::<6>()?;
            let size = big_endian(&[0, header[3], header[4], header[5]])?;
            (&bytes[..3], size, 0, rest)
        } else {
            let (header, rest) = bytes.split_first_chunk::<10>()?;
            let size = if version == 4 {
                syncsafe(&header[4..])
            } else {
                big_endian(&header[4..])
            }?;
            (&bytes[..4], size, header[9], rest)
        };
        // フレームの後ろは0で埋められている。
        if id[0] == 0 {
            return None;
        }
        let (body, next) = rest.split_at_checked(usize::try_from(size).ok()?)?;
        Some((Self { id, format, body }, next))
    }

    /// 圧縮などを戻した内容。読めなければ`None`を返す。
    fn data(&self, version: u8, is_unsynchronised: bool) -> Option<Vec<u8>> {
        let has = |flag: u8| self.format & flag != 0;
        let mut body = self.body;
        let mut skip = |count: usize| {
            let (skipped, rest) = body.split_at_checked(count)?;
            body = rest;
            Some(skipped)
        };
        if version < 4 {
            let (compressed, encrypted, grouped) = (has(0x80), has(0x40), has(0x20));
            if encrypted {
                return None;
            }
            let size = if compressed {
                Some(big_endian(skip(4)?)?)
            } else {
                None
            };
            if grouped {
                skip(1)?;
            }
            return match size {
                Some(size) => inflate(body, size),
                None => Some(body.to_vec()),
            };
        }
        let (grouped, compressed, encrypted) = (has(0x40), has(0x08), has(0x04));
        let (unsynchronised, has_length) = (has(0x02) || is_unsynchronised, has(0x01));
        if encrypted {
            return None;
        }
        if grouped {
            skip(1)?;
        }
        let size = if has_length {
            syncsafe(skip(4)?)?
        } else {
            MAX_FRAME
        };
        let data = if unsynchronised {
            remove_unsynchronisation(body)
        } else {
            body.to_vec()
        };
        if compressed {
            inflate(&data, size)
        } else {
            Some(data)
        }
    }
}

/// zlibで圧縮されたデータを、`size`バイトまで展開する。
fn inflate(bytes: &[u8], size: u32) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    ZlibDecoder::new(bytes)
        .take(size.min(MAX_FRAME).into())
        .read_to_end(&mut data)
        .ok()?;
    Some(data)
}

#[derive(Default)]
struct V2Tag {
    info: Mp3TagInfo,
    comment_rank: u8,
    is_front_cover: bool,
}

impl V2Tag {
    fn add(&mut self, id: &[u8], data: &[u8]) {
        let info = &mut self.info;
        match id {
            b"TIT2" | b"TT2" => set_text(&mut info.title, data),
            b"TPE1" | b"TP1" => set_text(&mut info.artist, data),
            b"TALB" | b"TAL" => set_text(&mut info.album, data),
            b"TYER" | b"TYE" => set_text(&mut info.year, data),
            // ID3v2.4では、年から始まる日時を書く。
            b"TDRC" => {
                set_text(&mut info.year, data);
                if let Some(year) = &mut info.year
                    && let Some((only_year, _)) = year.split_once('-')
                {
                    *year = only_year.to_owned();
                }
            }
            b"TRCK" | b"TRK" => set_text(&mut info.track, data),
            b"TCON" | b"TCO" => {
                set_text(&mut info.genre, data);
                if let Some(genre) = &mut info.genre
                    && let Some(name) = numbered_genre(genre)
                {
                    *genre = name.to_owned();
                }
            }
            b"COMM" | b"COM" => self.add_comment(data),
            b"APIC" | b"PIC" => self.add_picture(data, id.len() == 3),
            _ => {}
        }
    }

    /// 説明の付いていない日本語のもの、説明の付いていないほかの言語のもの、説明の付いたものの順に選ぶ。同じ順位なら、先のものを選ぶ。
    ///
    /// 説明が付いたコメントには、再生ソフトの設定などが書かれていることが多い。
    fn add_comment(&mut self, data: &[u8]) {
        let Some((&[encoding, ref language @ ..], rest)) = data.split_first_chunk::<4>() else {
            return;
        };
        let Some((description, text)) = split_text(encoding, rest) else {
            return;
        };
        let Some(comment) = split_text(encoding, text).and_then(|(text, _)| non_empty(text)) else {
            return;
        };
        let rank = if !description.is_empty() {
            1
        } else if language.eq_ignore_ascii_case(b"jpn") {
            3
        } else {
            2
        };
        if rank > self.comment_rank {
            self.comment_rank = rank;
            self.info.comment = Some(comment);
        }
    }

    /// 表紙の画像を優先し、なければ最初の画像を選ぶ。
    fn add_picture(&mut self, data: &[u8], is_v2_2: bool) {
        let Some((&encoding, rest)) = data.split_first() else {
            return;
        };
        let split = if is_v2_2 {
            rest.split_at_checked(3)
        } else {
            let format = until_nul(rest);
            (rest.get(format.len() + 1..)).map(|rest| (format, rest))
        };
        let Some((format, [kind, rest @ ..])) = split else {
            return;
        };
        let Some((_, image)) = split_text(encoding, rest) else {
            return;
        };
        // 画像の代わりに、URLが書かれている。
        if format == b"-->" || image.is_empty() {
            return;
        }
        let is_front_cover = *kind == FRONT_COVER;
        if self.info.picture.is_none() || is_front_cover && !self.is_front_cover {
            self.is_front_cover = is_front_cover;
            self.info.picture = Some(image.to_vec());
        }
    }
}

/// 文字列のフレームを読む。空なら変えない。複数の文字列があれば、最初のものだけを使う。
fn set_text(field: &mut Option<String>, data: &[u8]) {
    let text = data
        .split_first()
        .and_then(|(encoding, text)| split_text(*encoding, text))
        .and_then(|(text, _)| non_empty(text));
    if text.is_some() {
        *field = text;
    }
}

/// 先頭の文字列と、終端の後ろに分ける。文字コードを表す値が不正なら`None`を返す。
///
/// 文字コードとして不正な部分は、U+FFFDに置き換える。
fn split_text(encoding: u8, bytes: &[u8]) -> Option<(String, &[u8])> {
    if let 0 | 3 = encoding {
        let text = until_nul(bytes);
        let rest = bytes.get(text.len() + 1..).unwrap_or_default();
        let text = if encoding == 0 {
            latin1(text)
        } else {
            String::from_utf8_lossy(text).into_owned()
        };
        return Some((text, rest));
    }
    let (is_big_endian, bytes) = match (encoding, bytes) {
        (1, [0xFE, 0xFF, bytes @ ..]) => (true, bytes),
        (1, [0xFF, 0xFE, bytes @ ..]) => (false, bytes),
        (1, bytes) => (false, bytes),
        (2, bytes) => (true, bytes),
        _ => return None,
    };
    let (units, _) = bytes.as_chunks::<2>();
    let len = (units.iter())
        .position(|unit| *unit == [0; 2])
        .unwrap_or(units.len());
    let text = char::decode_utf16(units[..len].iter().map(|unit| {
        if is_big_endian {
            u16::from_be_bytes(*unit)
        } else {
            u16::from_le_bytes(*unit)
        }
    }));
    let text = text
        .map(|result| result.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    Some((text, bytes.get((len + 1) * 2..).unwrap_or_default()))
}

/// `17`か`(17)`のように、番号だけで書かれたジャンルの名前。
fn numbered_genre(text: &str) -> Option<&'static str> {
    let number = text
        .strip_prefix('(')
        .and_then(|text| text.strip_suffix(')'))
        .unwrap_or(text);
    // `+1`のような、数字以外を含むものは、番号ではない。
    if !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    genre_name(number.parse().ok()?)
}

fn genre_name(number: usize) -> Option<&'static str> {
    GENRES.get(number).copied()
}

/// 番号順の、ジャンルの名前。ID3v2.3の仕様の付録Aによる。
const GENRES: [&str; 126] = [
    "Blues",
    "Classic Rock",
    "Country",
    "Dance",
    "Disco",
    "Funk",
    "Grunge",
    "Hip-Hop",
    "Jazz",
    "Metal",
    "New Age",
    "Oldies",
    "Other",
    "Pop",
    "R&B",
    "Rap",
    "Reggae",
    "Rock",
    "Techno",
    "Industrial",
    "Alternative",
    "Ska",
    "Death Metal",
    "Pranks",
    "Soundtrack",
    "Euro-Techno",
    "Ambient",
    "Trip-Hop",
    "Vocal",
    "Jazz+Funk",
    "Fusion",
    "Trance",
    "Classical",
    "Instrumental",
    "Acid",
    "House",
    "Game",
    "Sound Clip",
    "Gospel",
    "Noise",
    "AlternRock",
    "Bass",
    "Soul",
    "Punk",
    "Space",
    "Meditative",
    "Instrumental Pop",
    "Instrumental Rock",
    "Ethnic",
    "Gothic",
    "Darkwave",
    "Techno-Industrial",
    "Electronic",
    "Pop-Folk",
    "Eurodance",
    "Dream",
    "Southern Rock",
    "Comedy",
    "Cult",
    "Gangsta",
    "Top 40",
    "Christian Rap",
    "Pop/Funk",
    "Jungle",
    "Native American",
    "Cabaret",
    "New Wave",
    "Psychedelic",
    "Rave",
    "Showtunes",
    "Trailer",
    "Lo-Fi",
    "Tribal",
    "Acid Punk",
    "Acid Jazz",
    "Polka",
    "Retro",
    "Musical",
    "Rock & Roll",
    "Hard Rock",
    "Folk",
    "Folk-Rock",
    "National Folk",
    "Swing",
    "Fast Fusion",
    "Bebop",
    "Latin",
    "Revival",
    "Celtic",
    "Bluegrass",
    "Avantgarde",
    "Gothic Rock",
    "Progressive Rock",
    "Psychedelic Rock",
    "Symphonic Rock",
    "Slow Rock",
    "Big Band",
    "Chorus",
    "Easy Listening",
    "Acoustic",
    "Humour",
    "Speech",
    "Chanson",
    "Opera",
    "Chamber Music",
    "Sonata",
    "Symphony",
    "Booty Bass",
    "Primus",
    "Porn Groove",
    "Satire",
    "Slow Jam",
    "Club",
    "Tango",
    "Samba",
    "Folklore",
    "Ballad",
    "Power Ballad",
    "Rhythmic Soul",
    "Freestyle",
    "Duet",
    "Punk Rock",
    "Drum Solo",
    "A capella",
    "Euro-House",
    "Dance Hall",
];
