//! 曲の読み込みと再生の試験。
//!
//! MIDIの音源の代わりに`ManualMidiOutput`を使い、時刻を進めて、音源に送られるメッセージを調べる。
//! ファイルの読み取りと、送る時刻の詳しい試験は`dxrust-core`にある。
#![cfg(windows)]

mod common;

use std::{
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use common::sound::mono;
use dxrust::{
    CoreError,
    Dx,
    Error,
    FileError,
    HandleType,
    MidiError,
    MidiMode,
    Music,
    MusicError,
    PlayType,
    SoundCurrentTimeType,
    SoundDataError,
    SoundDataType,
    SoundError,
    testing::{
        ManualMidiOutput,
        ManualSoundOutput,
        music_sound,
        sound_count,
        use_missing_midi_device,
        wait_stream_sound,
    },
    windows::{
        Win32::{
            Foundation::FreeLibrary,
            Media::Audio::{CALLBACK_NULL, HMIDIOUT, midiOutClose, midiOutOpen},
            UI::WindowsAndMessaging::{WM_ACTIVATE, WM_CLOSE},
        },
        core::w,
    },
};

const GM_ON: [u8; 6] = [0xF0, 0x7E, 0x7F, 9, 1, 0xF7];

/// 音のブロックの長さ。
const BLOCK: usize = ManualSoundOutput::BLOCK_FRAMES;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = format!("dxrust-music-{}-{name}", std::process::id());
        let path = std::env::temp_dir().join(dir);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

/// 音源と音の出力先を試験用のものにした`Dx`。
fn manual() -> (Dx, ManualMidiOutput, ManualSoundOutput) {
    let (midi, sound) = (ManualMidiOutput::default(), ManualSoundOutput::default());
    let builder = sound.apply(midi.apply(common::builder().not_win(true)));
    (builder.init().unwrap(), midi, sound)
}

/// 1ティックが1ミリ秒の、形式0のMIDIファイル。
fn midi(track: &[u8]) -> Vec<u8> {
    let header = [0, 0, 0, 6, 0, 0, 0, 1, 1, 0xF4];
    let len = (track.len() as u32).to_be_bytes();
    [b"MThd", &header[..], b"MTrk", &len, track].concat()
}

/// 始めと20ミリ秒後に`note`を鳴らす、50ミリ秒の曲。
fn song(note: u8) -> Vec<u8> {
    midi(&[0, 0x90, note, 100, 20, 0x90, note, 50, 30, 0xFF, 0x2F, 0])
}

fn load(dx: &Dx, note: u8) -> Music {
    dx.load_music_mem_by_mem_image(&song(note)).unwrap()
}

/// 演奏を始めたときのメッセージ。
fn start(note: u8) -> Vec<Vec<u8>> {
    vec![GM_ON.to_vec(), vec![0x90, note, 100]]
}

/// 全チャンネルの音量のメッセージ。
fn volumes(value: u8) -> Vec<Vec<u8>> {
    (0..16)
        .map(|channel| vec![0xB0 | channel, 7, value])
        .collect()
}

fn output_error(operation: &'static str, code: u32) -> Error {
    MusicError::OutputUnavailable { operation, code }.into()
}

/// 1000を値とする、1秒の音声ファイル。
fn sound_file(value: i16) -> Vec<u8> {
    mono(&[value; 44100])
}

/// MIDIではない曲の、標本がそろうのを待つ。
fn wait_stream(dx: &Dx, music: &Music) {
    wait_stream_sound(dx, &music_sound(dx, music).unwrap().unwrap());
}

/// 次のブロックの先頭の標本を、16ビットの整数の単位で返す。
fn next(output: &ManualSoundOutput) -> f32 {
    output.render(1)[0][0] * 32768.0
}

#[test]
fn 終わりまで演奏する() {
    let _lock = common::lock();
    let (dx, output, _) = manual();
    let music = load(&dx, 60);
    assert_eq!(output.opened(), 0);
    assert_eq!(dx.check_music_mem(&music), Ok(false));
    assert_eq!(dx.music_mem_position(&music), Ok(None));

    dx.play_music_mem(&music, PlayType::Back).unwrap();
    assert_eq!(output.advance(ms(0)), start(60));
    assert_eq!(dx.check_music_mem(&music), Ok(true));
    assert_eq!(dx.music_mem_position(&music), Ok(Some(0)));
    assert!(output.advance(ms(19)).is_empty());
    assert_eq!(dx.music_mem_position(&music), Ok(Some(19)));
    assert_eq!(output.advance(ms(1)), [[0x90, 60, 50]]);
    assert!(output.advance(ms(29)).is_empty());
    assert_eq!(dx.check_music_mem(&music), Ok(true));
    assert_eq!(dx.music_mem_position(&music), Ok(Some(49)));

    // 終わると、音源を閉じる。
    assert!(output.advance(ms(1)).is_empty());
    assert!(!output.is_open());
    assert_eq!(dx.check_music_mem(&music), Ok(false));
    assert_eq!(dx.music_mem_position(&music), Ok(None));

    // もう一度、先頭から演奏できる。
    dx.play_music_mem(&music, PlayType::Back).unwrap();
    assert_eq!(output.advance(ms(0)), start(60));
}

#[test]
fn 止めるまで繰り返す() {
    let _lock = common::lock();
    let (dx, output, _) = manual();
    let music = load(&dx, 60);
    dx.play_music_mem(&music, PlayType::Loop).unwrap();
    for _ in 0..3 {
        assert_eq!(output.advance(ms(0)).first().map(Vec::len), Some(6));
        output.advance(ms(45));
        assert_eq!(dx.music_mem_position(&music), Ok(Some(45)));
        assert_eq!(output.advance(ms(5)), start(60));
        assert_eq!(dx.music_mem_position(&music), Ok(Some(0)));
        assert_eq!(dx.check_music_mem(&music), Ok(true));
        dx.play_music_mem(&music, PlayType::Loop).unwrap();
    }
    dx.stop_music_mem(&music).unwrap();
    assert!(!output.is_open());
    assert_eq!(dx.check_music_mem(&music), Ok(false));
    // 止まっていれば、何もしない。
    dx.stop_music_mem(&music).unwrap();
}

#[test]
fn 終わるまで待つ() {
    let _lock = common::lock();
    let (dx, output, _) = manual();
    let music = load(&dx, 60);
    let player = thread::spawn({
        let output = output.clone();
        move || {
            while !output.is_open() {
                thread::sleep(ms(1));
            }
            // 演奏するスレッドが、時刻の基準を読んでから進める。
            output.advance(ms(0));
            // 呼び出しが、終わる前に戻らないことを確かめる。
            output.advance(ms(49));
            thread::sleep(ms(100));
            let end = Instant::now();
            output.advance(ms(1));
            end
        }
    });
    dx.play_music_mem(&music, PlayType::Normal).unwrap();
    let returned = Instant::now();
    assert!(returned >= player.join().unwrap());
    assert_eq!(output.opened(), 1);
    assert_eq!(dx.check_music_mem(&music), Ok(false));
}

#[test]
fn 待つ間に終了を求められると止めて戻る() {
    let _lock = common::lock();
    let output = ManualMidiOutput::default();
    let dx = output.apply(common::builder()).init().unwrap();
    common::post(&dx, WM_CLOSE, 0);
    let music = load(&dx, 60);
    dx.play_music_mem(&music, PlayType::Normal).unwrap();
    assert_eq!(output.opened(), 1);
    assert!(!output.is_open());
}

/// ウィンドウが非アクティブになったときに、`callback`を呼ぶ`Dx`。
fn with_callback(callback: impl Fn(&Dx) + 'static) -> (Rc<Dx>, ManualMidiOutput) {
    let output = ManualMidiOutput::default();
    let dx = Rc::new(output.apply(common::builder()).init().unwrap());
    let weak = Rc::downgrade(&dx);
    dx.set_active_state_change_callback(move |active| {
        if !active {
            callback(&weak.upgrade().unwrap());
        }
    });
    common::post(&dx, WM_ACTIVATE, 0);
    (dx, output)
}

#[test]
fn 待つ間に止めると戻る() {
    let _lock = common::lock();
    // 時刻を進めないので、止めない限り戻らない。
    for stop in [(|dx| dx.stop_music().unwrap()) as fn(&Dx), |dx| {
        dx.init_music_mem().unwrap()
    }] {
        let (dx, output) = with_callback(move |dx| {
            assert_eq!(dx.check_music(), Ok(true));
            stop(dx);
            assert_eq!(dx.check_music(), Ok(false));
        });
        dx.play_music_by_mem_image(&song(60), PlayType::Normal)
            .unwrap();
        assert_eq!(output.opened(), 1);
        assert!(!output.is_open());
        assert_eq!(dx.handle_num(HandleType::Music), 0);
    }
}

#[test]
fn 待つ間に始めた次の曲を止めない() {
    let _lock = common::lock();
    let (dx, output) = with_callback(|dx| {
        dx.play_music_by_mem_image(&song(61), PlayType::Loop)
            .unwrap();
    });
    dx.play_music_by_mem_image(&song(60), PlayType::Normal)
        .unwrap();
    assert_eq!(output.opened(), 2);
    assert!(output.is_open());
    assert_eq!(dx.check_music(), Ok(true));
    assert_eq!(dx.handle_num(HandleType::Music), 1);

    drop(dx);
    // 次の曲を読み込めなくても、前の曲は止まる。
    let (dx, output) = with_callback(|dx| {
        dx.play_music_by_mem_image(b"abc", PlayType::Loop)
            .unwrap_err();
    });
    dx.play_music_by_mem_image(&song(60), PlayType::Normal)
        .unwrap();
    assert!(!output.is_open());
}

#[test]
fn ウィンドウが非アクティブの間も演奏する() {
    let _lock = common::lock();
    let (paused, wait_paused) = mpsc::channel();
    let (dx, output) = with_callback(move |_| paused.send(()).unwrap());
    dx.set_always_run_flag(false);
    let activate = common::poster(&dx, WM_ACTIVATE, 1);
    let music = load(&dx, 60);
    dx.play_music_mem(&music, PlayType::Back).unwrap();
    assert_eq!(output.advance(ms(0)), start(60));
    let player = thread::spawn(move || {
        wait_paused.recv().unwrap();
        thread::sleep(ms(50));
        // 進まなければpanicするので、`process_message`を戻すために、別のスレッドで調べる。
        let messages = thread::spawn(move || output.advance(ms(20))).join();
        activate();
        messages
    });
    assert_eq!(dx.process_message(), Ok(true));
    assert!(dx.no_active_state(true));
    assert_eq!(player.join().unwrap().unwrap(), [[0x90, 60, 50]]);
}

#[test]
fn 同時に演奏する曲は1つだけ() {
    let _lock = common::lock();
    let (dx, output, _) = manual();
    let (first, second) = (load(&dx, 60), load(&dx, 61));
    dx.play_music_mem(&first, PlayType::Loop).unwrap();
    output.advance(ms(30));
    dx.play_music_mem(&second, PlayType::Loop).unwrap();
    assert_eq!(output.advance(ms(0)), start(61));
    assert_eq!(dx.check_music_mem(&first), Ok(false));
    assert_eq!(dx.check_music_mem(&second), Ok(true));
    // 演奏していない曲を止めたり破棄したりしても、影響しない。
    dx.stop_music_mem(&first).unwrap();
    drop(first);
    assert_eq!(dx.check_music_mem(&second), Ok(true));

    // `play_music`の曲も、互いに止める。
    dx.play_music_by_mem_image(&song(62), PlayType::Loop)
        .unwrap();
    assert_eq!(dx.check_music_mem(&second), Ok(false));
    assert_eq!(dx.check_music(), Ok(true));
    dx.play_music_mem(&second, PlayType::Loop).unwrap();
    assert_eq!(dx.check_music(), Ok(false));
    assert_eq!(dx.music_position(), Ok(None));
    assert!(output.is_open());

    // `play_music`の曲の関数は、`play_music_mem`で演奏中の曲に影響しない。
    output.advance(ms(0));
    dx.set_volume_music(128).unwrap();
    assert!(output.advance(ms(0)).is_empty());
    dx.stop_music().unwrap();
    assert_eq!(dx.check_music_mem(&second), Ok(true));
    dx.play_music_by_mem_image(b"abc", PlayType::Loop)
        .unwrap_err();
    assert_eq!(dx.check_music_mem(&second), Ok(true));

    dx.init_music_mem().unwrap();
    assert!(!output.is_open());
    assert_eq!(dx.check_music_mem(&second), Ok(false));
    dx.play_music_mem(&second, PlayType::Back).unwrap();
    assert_eq!(dx.check_music_mem(&second), Ok(true));
}

#[test]
fn 破棄すると止まる() {
    let _lock = common::lock();
    let (dx, output, _) = manual();
    let music = load(&dx, 60);
    let copy = music.clone();
    assert_eq!(dx.handle_num(HandleType::Music), 1);
    dx.play_music_mem(&music, PlayType::Loop).unwrap();
    drop(music);
    assert!(output.is_open());
    drop(copy);
    assert!(!output.is_open());
    assert_eq!(dx.handle_num(HandleType::Music), 0);

    // `Dx`が先に終了したとき。
    let music = load(&dx, 60);
    dx.play_music_mem(&music, PlayType::Loop).unwrap();
    dx.end().unwrap();
    assert!(!output.is_open());
    drop(music);
}

#[test]
fn 音量を変える() {
    let _lock = common::lock();
    let (dx, output, _) = manual();
    let music = load(&dx, 60);
    // `change_volume_sound_mem`と同じ式で、128は-14.96デシベル。GMの推奨の式では10^(-1496/4000)倍、
    // 約0.42倍になる。
    dx.set_volume_music_mem(128, &music).unwrap();
    dx.play_music_mem(&music, PlayType::Loop).unwrap();
    let messages = output.advance(ms(0));
    assert_eq!(messages[0], GM_ON);
    assert_eq!(messages[1..17], volumes(42));
    assert_eq!(messages[17..], [[0x90, 60, 100]]);

    dx.set_volume_music_mem(0, &music).unwrap();
    assert_eq!(output.advance(ms(0)), volumes(0));
    dx.set_volume_music_mem(255, &music).unwrap();
    assert_eq!(output.advance(ms(0)), volumes(100));
    // 音源で表せる最大の音量を超えない。
    dx.set_volume_music_mem(u32::MAX, &music).unwrap();
    assert_eq!(output.advance(ms(0)), volumes(127));

    // ほかの曲には影響しない。止めた後も残る。
    let other = load(&dx, 61);
    dx.play_music_mem(&other, PlayType::Loop).unwrap();
    assert_eq!(output.advance(ms(0)), start(61));
    dx.set_volume_music_mem(128, &music).unwrap();
    assert!(output.advance(ms(0)).is_empty());
    dx.play_music_mem(&music, PlayType::Loop).unwrap();
    assert_eq!(output.advance(ms(0))[1..17], volumes(42));

    // 古い式では、128は-2.99デシベル。10^(-299/4000)倍、約0.84倍になる。
    dx.set_use_old_volume_calc_flag(true);
    dx.set_volume_music_mem(128, &music).unwrap();
    assert_eq!(output.advance(ms(0)), volumes(84));
}

#[test]
fn 残響の有無を選ぶ() {
    let _lock = common::lock();
    let (dx, output, _) = manual();
    let music = load(&dx, 60);
    dx.play_music_mem(&music, PlayType::Loop).unwrap();
    output.advance(ms(0));
    // 演奏中の曲は変えず、次の再生から使う。
    dx.select_midi_mode(MidiMode::Normal);
    assert!(output.advance(ms(0)).is_empty());
    assert_eq!(output.advance(ms(50)), {
        let mut messages = vec![vec![0x90, 60, 50]];
        messages.extend(start(60));
        messages
    });
    dx.play_music_mem(&music, PlayType::Loop).unwrap();
    let messages = output.advance(ms(0));
    let reverb: Vec<_> = (0..16).map(|channel| vec![0xB0 | channel, 91, 0]).collect();
    assert_eq!(messages[1..17], reverb);
    dx.select_midi_mode(MidiMode::default());
    dx.play_music_mem(&music, PlayType::Loop).unwrap();
    assert_eq!(output.advance(ms(0)), start(60));
    assert_eq!(MidiMode::default(), MidiMode::Reverb);
}

#[test]
fn ハンドルなしで再生する() {
    let _lock = common::lock();
    let (dx, output, _) = manual();
    let dir = TempDir::new("default");
    assert_eq!(dx.check_music(), Ok(false));
    assert_eq!(dx.music_position(), Ok(None));
    dx.stop_music().unwrap();

    let path = dir.write("曲.mid", &song(60));
    dx.play_music(&path, PlayType::Loop).unwrap();
    assert_eq!(output.advance(ms(0)), start(60));
    output.advance(ms(5));
    assert_eq!(dx.check_music(), Ok(true));
    assert_eq!(dx.music_position(), Ok(Some(5)));
    dx.set_volume_music(128).unwrap();
    assert_eq!(output.advance(ms(0)), volumes(42));

    // 音量は、次の曲にも使う。前の曲は解放する。
    dx.play_music(&path, PlayType::Loop).unwrap();
    assert_eq!(output.advance(ms(0))[1..17], volumes(42));
    assert_eq!(dx.handle_num(HandleType::Music), 1);
    dx.stop_music().unwrap();
    assert!(!output.is_open());
    assert_eq!(dx.handle_num(HandleType::Music), 0);
    assert_eq!(dx.check_music(), Ok(false));

    // 再生していないときに設定した音量も使う。
    dx.set_volume_music(255).unwrap();
    dx.play_music(&path, PlayType::Back).unwrap();
    assert_eq!(output.advance(ms(0)), start(60));
    dx.init_music_mem().unwrap();
    assert_eq!(dx.handle_num(HandleType::Music), 0);

    // 終わるまで待つ再生では、戻る前に解放する。
    let empty = midi(&[0, 0xFF, 0x2F, 0]);
    dx.play_music_by_mem_image(&empty, PlayType::Normal)
        .unwrap();
    assert_eq!(dx.handle_num(HandleType::Music), 0);
    // 失敗したときは、前の曲も止まる。
    dx.play_music(&path, PlayType::Loop).unwrap();
    let result = dx.play_music(dir.0.join("ない.mid"), PlayType::Loop);
    assert!(matches!(
        result,
        Err(Error::Core(CoreError::File(FileError::Open { .. })))
    ));
    assert!(!output.is_open());
    assert_eq!(dx.handle_num(HandleType::Music), 0);
}

#[test]
fn 音声ファイルを曲として再生する() {
    let _lock = common::lock();
    let (dx, midi, sound) = manual();
    let dir = TempDir::new("sound");
    let path = dir.write("曲.wav", &sound_file(1000));
    // 読み込みの設定によらず、圧縮したままメモリに置いて再生する。
    for data_type in [SoundDataType::MemNoPress, SoundDataType::File] {
        dx.set_create_sound_data_type(data_type);
        for music in [
            dx.load_music_mem(&path).unwrap(),
            dx.load_music_mem_by_mem_image(&sound_file(1000)).unwrap(),
        ] {
            // 再生しながら読む音は、複製できない。
            let sound = music_sound(&dx, &music).unwrap().unwrap();
            assert!(matches!(
                dx.duplicate_sound_mem(&sound, 1),
                Err(Error::Sound(SoundError::StreamDuplication))
            ));
        }
    }
    let first = dx.load_music_mem(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let second = dx.load_music_mem_by_mem_image(&sound_file(2000)).unwrap();
    assert_eq!(dx.handle_num(HandleType::Music), 2);
    assert_eq!(dx.handle_num(HandleType::Sound), 2);
    dx.set_sound_current_time_type(SoundCurrentTimeType::Soft);
    assert_eq!(dx.check_music_mem(&first), Ok(false));
    assert_eq!(dx.music_mem_position(&first), Ok(None));

    dx.play_music_mem(&first, PlayType::Back).unwrap();
    assert_eq!(next(&sound), 1000.0);
    sound.render(9);
    assert_eq!(dx.check_music_mem(&first), Ok(true));
    assert_eq!(dx.music_mem_position(&first), Ok(Some(100)));
    // 音量は、-14.96デシベルで、10^(-1496/2000)倍になる。
    dx.set_volume_music_mem(128, &first).unwrap();
    assert!((next(&sound) - 1000.0 * 10_f32.powf(-0.748)).abs() < 0.01);

    // MIDIの曲とも、互いに止める。
    dx.play_music_mem(&second, PlayType::Loop).unwrap();
    assert_eq!(next(&sound), 2000.0);
    assert_eq!(dx.check_music_mem(&first), Ok(false));
    // 1秒を過ぎても、繰り返す。
    for _ in 0..12 {
        wait_stream(&dx, &second);
        sound.render(10);
    }
    assert_eq!(dx.check_music_mem(&second), Ok(true));
    wait_stream(&dx, &second);
    assert_eq!(next(&sound), 2000.0);
    let music = load(&dx, 60);
    dx.play_music_mem(&music, PlayType::Loop).unwrap();
    assert_eq!(next(&sound), 0.0);
    dx.play_music_mem(&second, PlayType::Back).unwrap();
    assert!(!midi.is_open());
    dx.stop_music_mem(&second).unwrap();
    assert_eq!(next(&sound), 0.0);

    // 重ねて再生せず、先頭から始める。
    dx.play_music_mem(&second, PlayType::Back).unwrap();
    sound.render(10);
    dx.play_music_mem(&second, PlayType::Back).unwrap();
    assert_eq!(next(&sound), 2000.0);
    assert_eq!(dx.music_mem_position(&second), Ok(Some(10)));

    drop((first, second));
    assert_eq!(sound_count(&dx), 0);
    assert_eq!(next(&sound), 0.0);
}

#[test]
fn 音声ファイルが終わるまで待つ() {
    let _lock = common::lock();
    let (dx, _, sound) = manual();
    let music = dx
        .load_music_mem_by_mem_image(&mono(&[1000; BLOCK * 3]))
        .unwrap();
    let returned = Arc::new(AtomicBool::new(false));
    let player = thread::spawn({
        let (sound, returned) = (sound.clone(), Arc::clone(&returned));
        move || {
            // 戻るまで受け取り続け、鳴ったブロックを数える。
            let mut count = 0;
            while !returned.load(Ordering::SeqCst) {
                count += usize::from(next(&sound) != 0.0);
                thread::sleep(ms(1));
            }
            count
        }
    });
    dx.play_music_mem(&music, PlayType::Normal).unwrap();
    returned.store(true, Ordering::SeqCst);
    assert_eq!(player.join().unwrap(), 3);
    assert_eq!(dx.check_music_mem(&music), Ok(false));
}

#[test]
fn 音声ファイルが終わるのを待つ間に機器が外れると失敗する() {
    let _lock = common::lock();
    let (dx, _, sound) = manual();
    let music = dx
        .load_music_mem_by_mem_image(&mono(&[1000; 44100 * 10]))
        .unwrap();
    let player = thread::spawn(move || {
        while next(&sound) == 0.0 {
            thread::sleep(ms(1));
        }
        sound.disconnect();
    });
    assert!(matches!(
        dx.play_music_mem(&music, PlayType::Normal),
        Err(Error::Sound(SoundError::OutputUnavailable(_)))
    ));
    player.join().unwrap();
    assert_eq!(dx.check_music_mem(&music), Ok(false));
}

#[test]
fn 音声ファイルをハンドルなしで再生する() {
    let _lock = common::lock();
    let (dx, _, sound) = manual();
    dx.set_sound_current_time_type(SoundCurrentTimeType::Soft);
    dx.set_volume_music(128).unwrap();
    dx.play_music_by_mem_image(&sound_file(1000), PlayType::Loop)
        .unwrap();
    assert!((next(&sound) - 1000.0 * 10_f32.powf(-0.748)).abs() < 0.01);
    dx.set_volume_music(255).unwrap();
    assert_eq!(next(&sound), 1000.0);
    assert_eq!(dx.music_position(), Ok(Some(20)));
    assert_eq!(dx.check_music(), Ok(true));
    dx.stop_music().unwrap();
    assert_eq!(sound_count(&dx), 0);
}

#[test]
fn 読み込めないデータを区別する() {
    let _lock = common::lock();
    let (dx, _, _) = manual();
    let core = |result: Result<Music, Error>| match result {
        Err(Error::Core(error)) => error,
        other => panic!("{other:?}"),
    };
    let dir = TempDir::new("invalid");
    // MIDIの印があれば、音声ファイルとして読まない。
    let broken = &song(60)[..20];
    let path = dir.write("壊れた曲.mid", broken);
    for result in [
        dx.load_music_mem_by_mem_image(broken),
        dx.load_music_mem(path),
    ] {
        assert!(matches!(
            core(result),
            CoreError::Midi(MidiError::Invalid { .. })
        ));
    }
    let mut format2 = song(60);
    format2[9] = 2;
    assert_eq!(
        core(dx.load_music_mem_by_mem_image(&format2)),
        CoreError::Midi(MidiError::UnsupportedFormat { format: 2 })
    );
    let path = dir.write("短い.txt", b"abc");
    for result in [
        dx.load_music_mem_by_mem_image(b"abc"),
        dx.load_music_mem_by_mem_image(b""),
        dx.load_music_mem(path),
    ] {
        assert_eq!(
            core(result),
            CoreError::Sound(SoundDataError::UnknownFileFormat)
        );
    }
    assert!(matches!(
        core(dx.load_music_mem(dir.0.join("ない.mid"))),
        CoreError::File(FileError::Open { .. })
    ));
    assert_eq!(dx.handle_num(HandleType::Music), 0);
}

#[test]
fn riffに包まれた曲を演奏する() {
    let _lock = common::lock();
    let (dx, output, _) = manual();
    let song = song(60);
    let len = |len: usize| (len as u32).to_le_bytes();
    let file = [
        &b"RIFF"[..],
        &len(song.len() + 12),
        b"RMIDdata",
        &len(song.len()),
        &song,
    ]
    .concat();
    let dir = TempDir::new("rmid");
    let music = dx.load_music_mem(dir.write("a.rmi", &file)).unwrap();
    dx.play_music_mem(&music, PlayType::Loop).unwrap();
    assert_eq!(output.advance(ms(0)), start(60));
    dx.play_music_by_mem_image(&file, PlayType::Loop).unwrap();
    assert_eq!(output.advance(ms(0)), start(60));
}

#[test]
fn 埋め込んだリソースから演奏する() {
    let _lock = common::lock();
    let dir = TempDir::new("resource");
    let module = common::resource_module(&dir.0, w!("MIDI"), w!("SONG"), &song(60));
    let (dx, output, _) = manual();
    // SAFETY: `module`は、`dx`を破棄するまで解放しない。
    unsafe { dx.set_resource_module(Some(module)) };
    let music = dx.load_music_mem_by_resource("SONG", "MIDI").unwrap();
    dx.play_music_mem(&music, PlayType::Loop).unwrap();
    assert_eq!(output.advance(ms(0)), start(60));
    dx.play_music_by_resource("SONG", "MIDI", PlayType::Loop)
        .unwrap();
    assert_eq!(output.advance(ms(0)), start(60));
    assert!(matches!(
        dx.load_music_mem_by_resource("NONE", "MIDI"),
        Err(Error::System(_))
    ));
    assert!(matches!(
        dx.play_music_by_resource("NONE", "MIDI", PlayType::Loop),
        Err(Error::System(_))
    ));
    drop(dx);
    // SAFETY: `module`はもう使わない。
    unsafe { FreeLibrary(module) }.unwrap();
}

#[test]
fn 音源を使えなければ原因を返す() {
    let _lock = common::lock();
    let (dx, output, _) = manual();
    let music = load(&dx, 60);
    output.set_open_error(Some(6));
    for play_type in [PlayType::Back, PlayType::Loop, PlayType::Normal] {
        assert_eq!(
            dx.play_music_mem(&music, play_type),
            Err(output_error("open", 6))
        );
        assert_eq!(dx.check_music_mem(&music), Ok(false));
        assert_eq!(
            dx.play_music_by_mem_image(&song(61), play_type),
            Err(output_error("open", 6))
        );
        // `play_music`の曲は残らない。
        assert_eq!(dx.handle_num(HandleType::Music), 1, "{play_type:?}");
    }
    // 音源が戻れば、演奏できる。
    output.set_open_error(None);
    dx.play_music_mem(&music, PlayType::Loop).unwrap();
    assert_eq!(output.advance(ms(0)), start(60));

    // 演奏中に使えなくなると、原因を1回だけ返す。
    output.set_send_error(Some(5));
    output.advance(ms(20));
    assert!(!output.is_open());
    assert_eq!(dx.music_mem_position(&music), Err(output_error("send", 5)));
    assert_eq!(dx.check_music_mem(&music), Ok(false));
    assert_eq!(dx.music_mem_position(&music), Ok(None));
    dx.stop_music_mem(&music).unwrap();
    // 待つ間に使えなくなったとき。
    assert_eq!(
        dx.play_music_mem(&music, PlayType::Normal),
        Err(output_error("send", 5))
    );
}

#[test]
fn 長く止まっていた時間は飛ばす() {
    let _lock = common::lock();
    let (dx, output, _) = manual();
    // 1024ミリ秒と5秒に音がある曲。
    let song = midi(&[
        0x88, 0, 0x90, 60, 1, 0x9F, 8, 0x90, 61, 1, 10, 0xFF, 0x2F, 0,
    ]);
    let music = dx.load_music_mem_by_mem_image(&song).unwrap();
    dx.play_music_mem(&music, PlayType::Back).unwrap();
    output.advance(ms(0));
    // PCの休止などを表す。1回に進めるのは、1秒まで。
    assert!(output.advance(Duration::from_secs(3600)).is_empty());
    assert_eq!(dx.music_mem_position(&music), Ok(Some(1000)));
    assert_eq!(output.advance(ms(24)), [[0x90, 60, 1]]);
}

#[test]
fn 別のdxの曲を拒否する() {
    let _lock = common::lock();
    let (dx, ..) = manual();
    let music = load(&dx, 60);
    drop(dx);
    let (dx, output, _) = manual();
    let error = || Err(Error::HandleOwnerMismatch);
    let current = load(&dx, 61);
    dx.play_music_mem(&current, PlayType::Loop).unwrap();
    assert_eq!(dx.play_music_mem(&music, PlayType::Back), error());
    assert_eq!(dx.stop_music_mem(&music), error());
    assert_eq!(dx.set_volume_music_mem(1, &music), error());
    assert_eq!(dx.check_music_mem(&music), Err(Error::HandleOwnerMismatch));
    assert_eq!(
        dx.music_mem_position(&music),
        Err(Error::HandleOwnerMismatch)
    );
    // 再生中の曲は止まらない。
    assert!(output.is_open());
}

#[test]
fn 存在しない機器の原因を返す() {
    let _lock = common::lock();
    let dx = use_missing_midi_device(common::builder().not_win(true))
        .init()
        .unwrap();
    let music = load(&dx, 60);
    // MMSYSERR_BADDEVICEID
    assert_eq!(
        dx.play_music_mem(&music, PlayType::Back),
        Err(output_error("midiOutOpen", 2))
    );
}

/// OSの音源があるかは環境によるので、直接開いた結果と比べる。
#[test]
fn osの音源で演奏する() {
    let _lock = common::lock();
    let mut device = HMIDIOUT::default();
    // SAFETY: `device`は書き込み可能で、開けたときだけ閉じる。
    let code = unsafe {
        let code = midiOutOpen(&mut device, u32::MAX, None, None, CALLBACK_NULL);
        if code == 0 {
            assert_eq!(midiOutClose(device), 0);
        }
        code
    };
    println!("midiOutOpenの戻り値: {code}");
    let dx = common::builder().not_win(true).init().unwrap();
    // すべての種類のメッセージを送る、300ミリ秒の曲。
    let music = dx
        .load_music_mem_by_mem_image(&midi(&[
            0, 0xF0, 7, 0x7F, 0x7F, 4, 1, 0, 0x7F, 0xF7, 0, 0xC0, 1, 0, 0xB0, 7, 100, 0, 0x90, 60,
            100, 10, 0xA0, 60, 1, 10, 0xD0, 1, 10, 0xE0, 0, 0x41, 0x82, 0x0E, 0x80, 60, 0, 0, 0xFF,
            0x2F, 0,
        ]))
        .unwrap();
    dx.set_volume_music_mem(128, &music).unwrap();
    let start = Instant::now();
    let result = dx.play_music_mem(&music, PlayType::Normal);
    if code == 0 {
        assert_eq!(result, Ok(()));
        assert!(start.elapsed() >= ms(300), "{:?}", start.elapsed());
        dx.play_music_mem(&music, PlayType::Loop).unwrap();
        assert_eq!(dx.check_music_mem(&music), Ok(true));
        dx.stop_music_mem(&music).unwrap();
    } else {
        assert_eq!(result, Err(output_error("midiOutOpen", code)));
    }
    assert_eq!(dx.check_music_mem(&music), Ok(false));
}
