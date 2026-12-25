//! 一時的な診断。すぐに取り消す。
#![cfg(windows)]
use std::process::Command;

#[test]
fn diagnose() {
    let run = |tests: &[&str]| {
        let mut command = Command::new(env!("CARGO"));
        command.args(["test", "--locked", "--workspace", "--no-fail-fast"]);
        for test in tests {
            command.args(["--test", test]);
        }
        let output = command.args(["--", "--nocapture"]).output().unwrap();
        println!("=== {tests:?} {}", output.status);
        println!("{}", String::from_utf8_lossy(&output.stdout));
        println!("{}", String::from_utf8_lossy(&output.stderr));
    };
    run(&[
        "soft_sound",
        "sound",
        "sound_codec",
        "sound_stream",
        "music",
        "movie",
    ]);
    for _ in 0..4 {
        run(&["sound_codec"]);
    }
    panic!("診断の終わり");
}
