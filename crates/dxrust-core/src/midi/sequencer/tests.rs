use std::convert::Infallible;

use super::*;
use crate::midi::song::tests::smf;

/// 1ミリ秒が1ティックの曲。
fn song(track: &[u8]) -> Arc<MidiSong> {
    Arc::new(MidiSong::parse(&smf(0, 500, &[track])).unwrap())
}

fn sequencer(track: &[u8], looping: bool) -> MidiSequencer {
    MidiSequencer::new(song(track), looping, true, 0)
}

fn advance(sequencer: &mut MidiSequencer, ms: u64) -> Vec<Vec<u8>> {
    let mut messages = Vec::new();
    let Ok(()) = sequencer.advance(Duration::from_millis(ms), |message| {
        messages.push(message.to_vec());
        Ok::<_, Infallible>(())
    });
    messages
}

fn set_volume(sequencer: &mut MidiSequencer, volume: i32) -> Vec<Vec<u8>> {
    let mut messages = Vec::new();
    let Ok(()) = sequencer.set_volume(volume, |message| {
        messages.push(message.to_vec());
        Ok::<_, Infallible>(())
    });
    messages
}

/// 全チャンネルに、同じコントロールチェンジを送るメッセージ。
fn all_channels(number: u8, value: impl Fn(u8) -> u8) -> Vec<Vec<u8>> {
    (0..16)
        .map(|channel| vec![0xB0 | channel, number, value(channel)])
        .collect()
}

const GM_ON: [u8; 6] = [0xF0, 0x7E, 0x7F, 9, 1, 0xF7];

const NOTES: [u8; 16] = [
    0, 0x90, 60, 1, 10, 0x90, 61, 1, 10, 0x90, 62, 1, 10, 0xFF, 0x2F, 0,
];

#[test]
fn 時刻に達したメッセージだけを送る() {
    let mut sequencer = sequencer(&NOTES, false);
    assert_eq!(advance(&mut sequencer, 0), [&GM_ON[..], &[0x90, 60, 1]]);
    assert_eq!(sequencer.next_event_in(), Duration::from_millis(10));
    assert!(advance(&mut sequencer, 9).is_empty());
    assert_eq!(sequencer.next_event_in(), Duration::from_millis(1));
    assert_eq!(advance(&mut sequencer, 1), [[0x90, 61, 1]]);
    assert_eq!(advance(&mut sequencer, 15), [[0x90, 62, 1]]);
    assert_eq!(sequencer.position(), Duration::from_millis(25));
    // メッセージが残っていなければ、終わりまでの時間を返す。
    assert_eq!(sequencer.next_event_in(), Duration::from_millis(5));
    assert!(advance(&mut sequencer, 4).is_empty());
    assert!(!sequencer.is_finished());
    assert!(advance(&mut sequencer, 1).is_empty());
    assert!(sequencer.is_finished());
    assert_eq!(sequencer.position(), Duration::from_millis(30));
    assert!(advance(&mut sequencer, 100).is_empty());
    assert_eq!(sequencer.position(), Duration::from_millis(30));
}

#[test]
fn 終わりを過ぎても残りをすべて送る() {
    let mut sequencer = sequencer(&NOTES, false);
    assert_eq!(advance(&mut sequencer, 1000).len(), 4);
    assert!(sequencer.is_finished());
    assert_eq!(sequencer.position(), Duration::from_millis(30));
}

#[test]
fn 先頭に戻って繰り返す() {
    // 終わりと同じ時刻のメッセージもある。
    let track = [0, 0x90, 60, 1, 10, 0x80, 60, 0];
    let mut sequencer = sequencer(&track, true);
    advance(&mut sequencer, 4);
    // 端数を保って戻る。
    assert_eq!(
        advance(&mut sequencer, 9),
        [&[0x80, 60, 0][..], &GM_ON, &[0x90, 60, 1]]
    );
    assert_eq!(sequencer.position(), Duration::from_millis(3));
    // ちょうど終わりに達したとき。
    assert_eq!(advance(&mut sequencer, 7).len(), 3);
    assert_eq!(sequencer.position(), Duration::ZERO);
    // 何周も過ぎたときは、途中の周回を飛ばす。
    assert_eq!(advance(&mut sequencer, 10 * 1_000_000 + 6).len(), 3);
    assert_eq!(sequencer.position(), Duration::from_millis(6));
    assert!(!sequencer.is_finished());
}

#[test]
fn 長さが0の曲は繰り返さない() {
    let mut sequencer = sequencer(&[0, 0x90, 60, 1], true);
    assert_eq!(advance(&mut sequencer, 0), [&GM_ON[..], &[0x90, 60, 1]]);
    assert!(sequencer.is_finished());
}

#[test]
fn 音量をチャンネルの音量に掛ける() {
    // GMの推奨は40 * log10(v / 127)デシベル。-12dBで10^(-0.3)倍、約0.501倍になる。
    let track = [
        0, 0xB2, 7, 80, 0, 0xB2, 39, 5, 0, 0xB2, 10, 7, 5, 0xB3, 7, 59, 5, 0x90, 7, 1, 5, 0xB2, 91,
        9,
    ];
    let mut sequencer = MidiSequencer::new(song(&track), true, true, -1200);
    assert_eq!(sequencer.volume(), -1200);
    let mut expected = vec![GM_ON.to_vec()];
    expected.extend(all_channels(7, |_| 50));
    // 音量の下位の桁は送らない。ほかのコントロールチェンジは変えない。
    expected.extend([vec![0xB2, 7, 40], vec![0xB2, 10, 7]]);
    assert_eq!(advance(&mut sequencer, 0), expected);
    // 59 × 0.501 = 29.57を、30に丸める。
    assert_eq!(advance(&mut sequencer, 5), [[0xB3, 7, 30]]);

    // 同じ値なら、何も送らない。
    assert!(set_volume(&mut sequencer, -1200).is_empty());
    let volumes = |channel| match channel {
        2 => 80,
        3 => 59,
        _ => 100,
    };
    assert_eq!(set_volume(&mut sequencer, 0), all_channels(7, volumes));
    // 番号が7のノートは、音量とみなさない。
    assert_eq!(advance(&mut sequencer, 5), [[0x90, 7, 1]]);
    assert_eq!(set_volume(&mut sequencer, -10000), all_channels(7, |_| 0));
    // 最大の音量を超えない。
    assert_eq!(set_volume(&mut sequencer, 10000), all_channels(7, |_| 127));

    // 先頭に戻ると、音源の状態に合わせて、チャンネルの音量も既定値に戻る。
    set_volume(&mut sequencer, -1200);
    let messages = advance(&mut sequencer, 5);
    assert_eq!(messages[0], [0xB2, 91, 9]);
    assert_eq!(messages[1..], expected);
}

#[test]
fn 元の音量なら音量を送らない() {
    let mut sequencer = sequencer(&[0, 0xB0, 7, 90, 1, 0xC0, 1], false);
    // 始める前に変えた音量は、始めるときに使う。
    assert!(set_volume(&mut sequencer, -100).is_empty());
    assert!(set_volume(&mut sequencer, 0).is_empty());
    assert_eq!(advance(&mut sequencer, 0), [&GM_ON[..], &[0xB0, 7, 90]]);
}

#[test]
fn 残響を付けない() {
    let track = [
        0, 0xB1, 91, 50, 0, 0xB1, 93, 50, 0, 0x91, 91, 50, 1, 0xC0, 1,
    ];
    let mut sequencer = MidiSequencer::new(song(&track), false, false, 0);
    let mut expected = vec![GM_ON.to_vec()];
    expected.extend(all_channels(91, |_| 0));
    expected.extend([vec![0xB1, 93, 50], vec![0x91, 91, 50]]);
    assert_eq!(advance(&mut sequencer, 0), expected);

    let mut sequencer = MidiSequencer::new(song(&track), false, true, 0);
    let messages = advance(&mut sequencer, 0);
    assert_eq!(messages[..2], [&GM_ON[..], &[0xB1, 91, 50]]);
}

#[test]
fn 曲が音源を初めの状態に戻しても音量と残響の設定を保つ() {
    for message in [
        &[0xF0, 0x7E, 0x7F, 9, 1, 0xF7][..],
        &[0xF0, 0x7E, 0x00, 9, 3, 0xF7],
        &[0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0, 0x7F, 0, 0x41, 0xF7],
        &[0xF0, 0x43, 0x10, 0x4C, 0, 0, 0x7E, 0, 0xF7],
    ] {
        let mut track = vec![0, 0xB0, 7, 20, 1, 0xF0, message.len() as u8 - 1];
        track.extend(&message[1..]);
        let mut sequencer = MidiSequencer::new(song(&track), false, false, -1200);
        advance(&mut sequencer, 0);
        let mut expected = vec![message.to_vec()];
        expected.extend(all_channels(7, |_| 50));
        expected.extend(all_channels(91, |_| 0));
        assert_eq!(advance(&mut sequencer, 1), expected);
    }
    // GMシステムオフなどのほかのメッセージでは、何もしない。
    let track = [1, 0xF0, 5, 0x7E, 0x7F, 9, 2, 0xF7];
    let mut sequencer = MidiSequencer::new(song(&track), false, false, -1200);
    advance(&mut sequencer, 0);
    assert_eq!(advance(&mut sequencer, 1), [[0xF0, 0x7E, 0x7F, 9, 2, 0xF7]]);
}

#[test]
fn 送る処理のエラーを返す() {
    let mut sequencer = sequencer(&NOTES, false);
    let mut count = 0;
    let result = sequencer.advance(Duration::from_millis(15), |_| {
        count += 1;
        if count == 3 { Err("失敗") } else { Ok(()) }
    });
    assert_eq!((result, count), (Err("失敗"), 3));
    assert_eq!(sequencer.set_volume(-1, |_| Err(1)), Err(1));
}

#[test]
fn 番号が同じほかの種類のメッセージを変えない() {
    // 7、39、91番は、音量と残響のコントロールチェンジの番号でもある。
    let track = [
        1, 0x90, 7, 90, 0, 0x80, 39, 90, 0, 0xA0, 91, 90, 0, 0xE0, 7, 90, 0, 0xC0, 7,
    ];
    let mut sequencer = MidiSequencer::new(song(&track), false, false, -1200);
    advance(&mut sequencer, 0);
    assert_eq!(
        advance(&mut sequencer, 1),
        [
            &[0x90, 7, 90][..],
            &[0x80, 39, 90],
            &[0xA0, 91, 90],
            &[0xE0, 7, 90],
            &[0xC0, 7],
        ]
    );
    // チャンネルの音量も変わっていない。
    assert_eq!(set_volume(&mut sequencer, 0), all_channels(7, |_| 100));
}
