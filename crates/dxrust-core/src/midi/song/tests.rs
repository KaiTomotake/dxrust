use super::*;

// 期待値は、標準MIDIファイル1.0の仕様から求めたもの。

pub(in crate::midi) fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [id, &(body.len() as u32).to_be_bytes()[..], body].concat()
}

pub(in crate::midi) fn smf(format: u16, division: u16, tracks: &[&[u8]]) -> Vec<u8> {
    let header = [format, tracks.len() as u16, division].map(u16::to_be_bytes);
    let mut bytes = chunk(b"MThd", header.as_flattened());
    for track in tracks {
        bytes.extend(chunk(b"MTrk", track));
    }
    bytes
}

/// 1ミリ秒が1ティックの、1つのトラックの曲。
fn track(body: &[u8]) -> Result<MidiSong, MidiError> {
    MidiSong::parse(&smf(0, 500, &[body]))
}

fn events(song: &MidiSong) -> Vec<(u64, &[u8])> {
    let events = song.events.iter();
    events.map(|e| (e.time, e.message.bytes())).collect()
}

const MS: u64 = 1_000_000;

#[track_caller]
fn assert_invalid(result: Result<MidiSong, MidiError>, expected: &str) {
    match result {
        Err(MidiError::Invalid { reason }) => assert_eq!(reason, expected),
        other => panic!("{other:?}"),
    }
}

#[test]
fn すべての種類のメッセージを読む() {
    let song = track(&[
        0, 0x91, 60, 100, // ノートオン
        1, 0x81, 60, 64, // ノートオフ
        1, 0xA2, 61, 1, // キーごとのアフタータッチ
        1, 0xBF, 7, 127, // コントロールチェンジ
        1, 0xC3, 5, // プログラムチェンジ
        1, 0xD4, 6, // アフタータッチ
        1, 0xE5, 0, 64, // ピッチベンド
        1, 0xFF, 0x2F, 0,
    ])
    .unwrap();
    assert_eq!(
        events(&song),
        [
            (0, &[0x91, 60, 100][..]),
            (MS, &[0x81, 60, 64]),
            (2 * MS, &[0xA2, 61, 1]),
            (3 * MS, &[0xBF, 7, 127]),
            (4 * MS, &[0xC3, 5]),
            (5 * MS, &[0xD4, 6]),
            (6 * MS, &[0xE5, 0, 64]),
        ]
    );
    assert_eq!(song.length(), Duration::from_millis(7));
}

#[test]
fn 種類を省略したメッセージを読む() {
    let song = track(&[0, 0x90, 60, 1, 1, 61, 2, 1, 0xC0, 3, 1, 4, 0, 0xFF, 0x2F, 0]).unwrap();
    assert_eq!(
        events(&song),
        [
            (0, &[0x90, 60, 1][..]),
            (MS, &[0x90, 61, 2]),
            (2 * MS, &[0xC0, 3]),
            (3 * MS, &[0xC0, 4]),
        ]
    );
    let reason = "メッセージの種類がありません";
    assert_invalid(track(&[0, 60, 1]), reason);
    // メタイベントとシステムエクスクルーシブメッセージの後では、省略できない。
    assert_invalid(track(&[0, 0x90, 60, 1, 0, 0xFF, 1, 0, 0, 60, 1]), reason);
    assert_invalid(track(&[0, 0x90, 60, 1, 0, 0xF0, 1, 0xF7, 0, 60, 1]), reason);
    // 前のトラックの種類は引き継がない。
    assert_invalid(
        MidiSong::parse(&smf(1, 500, &[&[0, 0x90, 60, 1], &[0, 60, 1]])),
        reason,
    );
}

#[test]
fn 可変長の数を読む() {
    for (bytes, expected) in [
        (&[0x00][..], 0),
        (&[0x7F], 0x7F),
        (&[0x81, 0x00], 0x80),
        (&[0xC0, 0x00], 0x2000),
        (&[0xFF, 0x7F], 0x3FFF),
        (&[0x81, 0x80, 0x00], 0x4000),
        (&[0xFF, 0xFF, 0xFF, 0x7F], 0x0FFF_FFFF),
    ] {
        let mut reader = Reader(bytes);
        assert_eq!(reader.variable(), Ok(expected));
        assert!(reader.0.is_empty());
    }
    let long = [0x80, 0x80, 0x80, 0x80, 0x00, 0x90, 60, 1];
    assert_invalid(track(&long), "可変長の数が長すぎます");
}

#[test]
fn システムエクスクルーシブメッセージを読む() {
    let song = track(&[
        0, 0xF0, 3, 0x41, 1, 0xF7, // 1つにまとまったもの
        1, 0xF0, 2, 0x41, 2, // 3つに分かれたもの
        1, 0xF7, 1, 3, //
        1, 0xF7, 2, 4, 0xF7, //
        1, 0xF7, 1, 0xF3, // 続きではないエスケープ
        1, 0xF0, 1, 0x7F, // 終わらないうちに、別のメッセージが来たもの
        0, 0x90, 60, 1, //
        1, 0xF7, 2, 5, 0xF7,
    ])
    .unwrap();
    assert_eq!(
        events(&song),
        [
            (0, &[0xF0, 0x41, 1, 0xF7][..]),
            (3 * MS, &[0xF0, 0x41, 2, 3, 4, 0xF7]),
            (5 * MS, &[0x90, 60, 1]),
        ]
    );
    let reason = "システムエクスクルーシブメッセージの値が範囲の外です";
    assert_invalid(track(&[0, 0xF0, 3, 1, 0x80, 0xF7]), reason);
    assert_invalid(track(&[0, 0xF0, 3, 0xF7, 1, 0xF7]), reason);
    // 分かれたメッセージの間にメタイベントがあれば、続きとみなさない。
    let song = track(&[0, 0xF0, 1, 1, 0, 0xFF, 1, 0, 0, 0xF7, 1, 0xF7]).unwrap();
    assert_eq!(events(&song), []);
}

#[test]
fn テンポから時刻を求める() {
    // 4分音符が480ティック。120拍の後に60拍、240拍。
    let song = MidiSong::parse(&smf(
        0,
        480,
        &[&[
            0x83, 0x60, 0x90, 60, 1, // 480: 0.5秒
            0, 0xFF, 0x51, 3, 0x0F, 0x42, 0x40, // 100万マイクロ秒
            0x81, 0x70, 0x90, 61, 1, // 720: 1秒
            0, 0xFF, 0x51, 3, 0x03, 0xD0, 0x90, // 25万マイクロ秒
            0x83, 0x60, 0x90, 62, 1, // 1200: 1.25秒
            0x83, 0x60, 0xFF, 0x2F, 0, // 1680: 1.5秒
        ]],
    ))
    .unwrap();
    let times: Vec<u64> = song.events.iter().map(|event| event.time).collect();
    assert_eq!(times, [500 * MS, 1000 * MS, 1250 * MS]);
    assert_eq!(song.length(), Duration::from_millis(1500));
}

#[test]
fn 時刻の端数がたまらない() {
    // 4分音符が7ティックなので、1ティックは割り切れない。
    let body: Vec<u8> = [1, 0x90, 60, 1].repeat(7000);
    let song = MidiSong::parse(&smf(0, 7, &[&body])).unwrap();
    assert_eq!(song.events[0].time, 71_428_571);
    assert_eq!(song.events[6999].time, 500_000 * MS);
}

#[test]
fn トラックを時刻の順にまとめる() {
    let song = MidiSong::parse(&smf(
        1,
        500,
        &[
            // テンポは、すべてのトラックに効く。
            &[2, 0xFF, 0x51, 3, 0x0F, 0x42, 0x40, 0, 0xFF, 0x2F, 0],
            &[
                1, 0x90, 1, 1, 1, 0x90, 2, 1, 0, 0x90, 3, 1, 0, 0xFF, 0x2F, 0,
            ],
            &[
                2, 0x91, 4, 1, 1, 0x91, 5, 1, 7, 0xFF, 0x2F,
                0, // 終わりの後は読まない。
                0, 0xF1,
            ],
        ],
    ))
    .unwrap();
    assert_eq!(
        events(&song),
        [
            (MS, &[0x90, 1, 1][..]),
            (2 * MS, &[0x90, 2, 1]),
            (2 * MS, &[0x90, 3, 1]),
            (2 * MS, &[0x91, 4, 1]),
            (4 * MS, &[0x91, 5, 1]),
        ]
    );
    // 最も長いトラックの、10ティック目まで。
    assert_eq!(song.length(), Duration::from_millis(18));
}

#[test]
fn 同じ時刻の多くのメッセージの順序を保つ() {
    let body: Vec<u8> = (0..100).flat_map(|note| [0, 0x90, note, 1]).collect();
    let song = track(&body).unwrap();
    let notes: Vec<u8> = song.events.iter().map(|e| e.message.bytes()[1]).collect();
    assert_eq!(notes, (0..100).collect::<Vec<_>>());
}

#[test]
fn smpteの単位から時刻を求める() {
    // 1ティックは、1/(フレーム数 * low)秒。テンポは影響しない。
    let body = [
        0, 0xFF, 0x51, 3, 0, 0, 1, 0x87, 0x68, 0x90, 60, 1, // 1000ティック
    ];
    for (frames, low, expected) in [
        (24_u8, 10, 4_166_666_666_u64),
        (25, 40, 1_000_000_000),
        // 29は30/1.001フレームを表す。1000 * 1001 / (30000 * 80)秒
        (29, 80, 417_083_333),
        (30, 255, 130_718_954),
    ] {
        let division = u16::from_be_bytes([frames.wrapping_neg(), low]);
        let song = MidiSong::parse(&smf(0, division, &[&body])).unwrap();
        assert_eq!(song.events[0].time, expected, "{frames}");
        assert_eq!(song.length, expected);
    }
}

#[test]
fn 時間の単位の誤りを区別する() {
    let parse = |division| MidiSong::parse(&smf(0, division, &[&[]]));
    assert_invalid(parse(0), "時間の単位が0です");
    assert_invalid(parse(0xE700), "時間の単位が0です");
    for division in [0x8001, 0xE601, 0xFF01, 0xE901] {
        assert_invalid(parse(division), "時間の単位が不正です");
    }
    assert!(parse(1).is_ok());
    assert!(parse(0x7FFF).is_ok());
}

#[test]
fn テンポの誤りを区別する() {
    assert_invalid(track(&[0, 0xFF, 0x51, 3, 0, 0, 0]), "テンポが0です");
    for body in [&[0, 0xFF, 0x51, 2, 1, 1][..], &[0, 0xFF, 0x51, 0]] {
        assert_invalid(track(body), "テンポが短すぎます");
    }
}

#[test]
fn テンポの余りを読み飛ばす() {
    let events = [0, 0x90, 60, 1, 10, 0x80, 60, 0];
    let parse = |tempo: &[u8]| track(&[tempo, &events].concat()).unwrap();
    let song = parse(&[0, 0xFF, 0x51, 3, 1, 2, 3]);
    assert_eq!(parse(&[0, 0xFF, 0x51, 4, 1, 2, 3, 4]), song);
    assert_ne!(parse(&[0, 0xFF, 0x51, 3, 2, 3, 4]), song);
}

#[test]
fn ヘッダーを調べる() {
    let body = [0, 0x90, 60, 1];
    let bytes = smf(2, 500, &[&body]);
    assert_eq!(
        MidiSong::parse(&bytes),
        Err(MidiError::UnsupportedFormat { format: 2 })
    );
    // 将来の仕様でヘッダーが長くなっても、余りを読み飛ばす。知らないチャンクも読み飛ばす。
    let bytes = [
        chunk(b"MThd", &[0, 0, 0, 1, 1, 0xF4, 9, 9]),
        chunk(b"XFIH", &[1, 2, 3]),
        chunk(b"MTrk", &body),
        vec![1, 2, 3],
    ]
    .concat();
    assert_eq!(events(&MidiSong::parse(&bytes).unwrap()), [(0, &body[1..])]);

    assert_invalid(
        MidiSong::parse(&chunk(b"MTrk", &[])),
        "ヘッダーがありません",
    );
    // トラックの数より少ない。
    let short = [
        chunk(b"MThd", &[0, 1, 0, 2, 1, 0xF4]),
        chunk(b"MTrk", &body),
    ]
    .concat();
    assert_invalid(MidiSong::parse(&short), "データが途中で終わっています");
}

#[test]
fn トラックがなければ長さが0になる() {
    let song = MidiSong::parse(&smf(1, 480, &[])).unwrap();
    assert_eq!((song.events.len(), song.length()), (0, Duration::ZERO));
}

#[test]
fn 使えないメッセージを拒否する() {
    for status in [0xF1, 0xF2, 0xF6, 0xF8, 0xFE] {
        let result = track(&[0, status, 0, 0]);
        assert_invalid(result, "使えない種類のメッセージがあります");
    }
    for body in [
        &[0, 0x90, 0x80, 1][..],
        &[0, 0x90, 1, 0x80],
        &[0, 0xC0, 0xFF],
    ] {
        assert_invalid(track(body), "メッセージの値が範囲の外です");
    }
}

#[test]
fn 途中で切れていても異常終了しない() {
    let bytes = smf(
        1,
        480,
        &[
            &[
                0, 0xFF, 0x51, 3, 1, 2, 3, 0, 0xF0, 2, 1, 0xF7, 0, 0xFF, 0x2F, 0,
            ],
            &[0x81, 0, 0x90, 60, 1, 0, 0xC0, 1, 0, 0xFF, 0x2F, 0],
        ],
    );
    for len in 0..bytes.len() {
        let result = MidiSong::parse(&bytes[..len]);
        assert_invalid(result, "データが途中で終わっています");
    }
    // トラックの中で切れている場合。
    for body in [
        &[0][..],
        &[0x81],
        &[0, 0x90],
        &[0, 0x90, 1],
        &[0, 0xFF],
        &[0, 0xFF, 1, 2, 0],
    ] {
        assert_invalid(track(body), "データが途中で終わっています");
    }
    // 1バイトを別の値にしても、panicしない。
    for index in 0..bytes.len() {
        for value in [0, 1, 0x7F, 0x80, 0xF0, 0xF7, 0xFF] {
            let mut bytes = bytes.clone();
            bytes[index] = value;
            let _ = MidiSong::parse(&bytes);
        }
    }
}

#[test]
fn 長すぎる曲でも桁があふれない() {
    // 4分音符が1ティックで、テンポは最も遅い16.8秒。1つの時間は最大で約143年になる。
    let mut body = vec![0, 0xFF, 0x51, 3, 0xFF, 0xFF, 0xFF];
    body.extend([0xFF, 0xFF, 0xFF, 0x7F, 0x90, 60, 1].repeat(5));
    let song = MidiSong::parse(&smf(0, 1, &[&body])).unwrap();
    let first = 0x0FFF_FFFF * 0xFF_FFFF * 1000;
    assert_eq!(song.events[0].time, first);
    assert_eq!(song.events[3].time, first * 4);
    assert_eq!(song.events[4].time, u64::MAX);
    assert_eq!(song.length, u64::MAX);
}

#[test]
fn riffに包まれた曲を読む() {
    let smf = smf(0, 500, &[&[3, 0x90, 60, 1]]);
    let le = |id: &[u8; 4], body: &[u8]| {
        let mut bytes = [id, &(body.len() as u32).to_le_bytes()[..], body].concat();
        bytes.extend(&[0][..body.len() % 2]);
        bytes
    };
    let riff = |chunks: &[u8]| le(b"RIFF", &[b"RMID", chunks].concat());
    // 奇数の長さのチャンクの後には、1バイトの余りがある。
    let bytes = riff(&[le(b"DISP", &[1, 2, 3, 4, 5]), le(b"data", &smf)].concat());
    assert!(MidiSong::is_midi(&bytes[..MidiSong::SIGNATURE_LEN]));
    let song = MidiSong::parse(&bytes).unwrap();
    assert_eq!(events(&song), [(3 * MS, &[0x90, 60, 1][..])]);

    assert_invalid(MidiSong::parse(&riff(&[])), "データが途中で終わっています");
    assert_invalid(
        MidiSong::parse(&riff(&le(b"data", &[0; 8]))),
        "ヘッダーがありません",
    );
}

#[test]
fn midiかを判定する() {
    assert!(MidiSong::is_midi(b"MThd"));
    assert!(MidiSong::is_midi(b"RIFF\0\0\0\0RMID"));
    for bytes in [
        &b""[..],
        b"MTh",
        b"MTrk",
        b"RIFF\0\0\0\0RMI",
        b"RIFF\0\0\0\0WAVE",
        b"RIFX\0\0\0\0RMID",
    ] {
        assert!(!MidiSong::is_midi(bytes));
    }
}
