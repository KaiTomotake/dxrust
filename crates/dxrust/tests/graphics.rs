//! 描画の試験。WARPで描画し、読み戻した画素を比べる。

#![cfg(windows)]

mod common;

use common::assert_pixels;
use dxrust::{
    AdapterLuid,
    Error,
    FeatureLevel,
    GraphicsError,
    Rect,
    SwapEffect,
    testing::{compile_shaders, compose, read_back_screen},
};

const BLUE: [u8; 4] = [10, 20, 200, 255];
const RED: [u8; 4] = [250, 3, 1, 128];

fn set_background(dx: &dxrust::Dx, [r, g, b, a]: [u8; 4]) {
    dx.set_background_color(r, g, b, a);
}

#[test]
fn 作成直後の画面は透明な黒() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let image = read_back_screen(&dx).unwrap();
    assert_eq!((image.width, image.height), (320, 240));
    assert_pixels(&image, |_, _| [0, 0, 0, 0]);
}

#[test]
fn 背景色で全体を塗る() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    set_background(&dx, BLUE);
    assert_eq!(dx.background_color(), (10, 20, 200, 255));
    // 設定しただけでは画面は変わらない。
    assert_pixels(&read_back_screen(&dx).unwrap(), |_, _| [0, 0, 0, 0]);
    dx.clear_draw_screen().unwrap();
    assert_pixels(&read_back_screen(&dx).unwrap(), |_, _| BLUE);
}

#[test]
fn すべての値の背景色を誤差なく塗る() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(200, 1).init().unwrap();
    for value in 0..=255_u8 {
        let color = [value, 255 - value, value ^ 0x55, value.wrapping_mul(7)];
        set_background(&dx, color);
        dx.clear_draw_screen().unwrap();
        assert_pixels(&read_back_screen(&dx).unwrap(), |_, _| color);
    }
}

#[test]
fn 矩形の内側だけを塗る() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    set_background(&dx, BLUE);
    dx.clear_draw_screen().unwrap();
    set_background(&dx, RED);
    dx.clear_draw_screen_rect(Rect::new(10, 20, 30, 25))
        .unwrap();
    assert_pixels(&read_back_screen(&dx).unwrap(), |x, y| {
        if (10..30).contains(&x) && (20..25).contains(&y) {
            RED
        } else {
            BLUE
        }
    });
}

#[test]
fn 画面からはみ出す矩形は内側だけを塗る() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    set_background(&dx, RED);
    dx.clear_draw_screen_rect(Rect::new(i32::MIN, -5, 2, 3))
        .unwrap();
    dx.clear_draw_screen_rect(Rect::new(318, 239, 1000, i32::MAX))
        .unwrap();
    assert_pixels(&read_back_screen(&dx).unwrap(), |x, y| {
        if (x < 2 && y < 3) || (x >= 318 && y >= 239) {
            RED
        } else {
            [0; 4]
        }
    });
}

#[test]
fn 重ならない矩形と空の矩形は何も塗らない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    set_background(&dx, RED);
    for rect in [
        Rect::new(320, 0, 400, 240),
        Rect::new(-10, -10, 0, 0),
        Rect::new(5, 5, 5, 10),
        Rect::new(10, 10, 5, 5),
    ] {
        assert_eq!(dx.clear_draw_screen_rect(rect), Ok(()));
    }
    assert_pixels(&read_back_screen(&dx).unwrap(), |_, _| [0; 4]);
}

#[test]
fn 反転した後も裏画面の内容が残る() {
    let _lock = common::lock();
    for effect in [
        SwapEffect::Discard,
        SwapEffect::Sequential,
        SwapEffect::FlipSequential,
        SwapEffect::FlipDiscard,
    ] {
        let dx = common::builder()
            .use_direct3d11_swap_effect(effect)
            .init()
            .unwrap();
        set_background(&dx, BLUE);
        dx.clear_draw_screen().unwrap();
        for _ in 0..5 {
            assert_eq!(dx.process_message(), Ok(true));
            assert_eq!(dx.screen_flip(), Ok(()), "{effect:?}");
        }
        assert_pixels(&read_back_screen(&dx).unwrap(), |_, _| BLUE);
    }
}

#[test]
fn 垂直同期を待つ反転() {
    let _lock = common::lock();
    let dx = common::builder().wait_vsync_flag(true).init().unwrap();
    for _ in 0..5 {
        assert_eq!(dx.screen_flip(), Ok(()));
    }
}

#[test]
fn 画面の大きさを変える() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    set_background(&dx, BLUE);
    dx.clear_draw_screen().unwrap();

    for (width, height) in [(400, 300), (200, 150)] {
        assert_eq!(dx.set_graph_mode(width, height), Ok(()));
        let image = read_back_screen(&dx).unwrap();
        assert_eq!((image.width, image.height), (width, height));
        assert_pixels(&image, |_, _| [0; 4]);
        dx.clear_draw_screen().unwrap();
        assert_pixels(&read_back_screen(&dx).unwrap(), |_, _| BLUE);
        assert_eq!(dx.screen_flip(), Ok(()));
    }
}

#[test]
fn 大きさの変更に失敗したら元の画面を保つ() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    set_background(&dx, BLUE);
    dx.clear_draw_screen().unwrap();
    for (width, height) in [(0, 10), (10, 0), (16385, 10), (10, 16385)] {
        assert!(matches!(
            dx.set_graph_mode(width, height),
            Err(Error::Core(_))
        ));
    }
    let image = read_back_screen(&dx).unwrap();
    assert_eq!((image.width, image.height), (320, 240));
    assert_pixels(&image, |_, _| BLUE);
}

/// 左半分を`BLUE`、右半分を`RED`にした、背景色が`background`の画面を作る。
fn split_screen(dx: &dxrust::Dx, width: i32, height: i32, background: [u8; 4]) {
    set_background(dx, BLUE);
    dx.clear_draw_screen().unwrap();
    set_background(dx, RED);
    dx.clear_draw_screen_rect(Rect::new(width / 2, 0, width, height))
        .unwrap();
    set_background(dx, background);
}

#[test]
fn ウィンドウモードでは拡大せずに表示する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(200, 100).init().unwrap();
    let background = [1, 2, 3, 4];
    split_screen(&dx, 200, 100, background);
    let half = |x| if x < 100 { BLUE } else { RED };

    let same = compose(&dx, 200, 100, true).unwrap();
    assert_pixels(&same, |x, _| half(x));
    // ウィンドウの方が大きければ、余白が背景色になる。
    let larger = compose(&dx, 230, 120, true).unwrap();
    assert_pixels(&larger, |x, y| {
        if x < 200 && y < 100 {
            half(x)
        } else {
            background
        }
    });
    // ウィンドウの方が小さければ、右と下が切れる。
    let smaller = compose(&dx, 150, 70, true).unwrap();
    assert_pixels(&smaller, |x, _| half(x));
}

#[test]
fn フルスクリーンでは縦横比を保って拡大する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(200, 100).init().unwrap();
    let background = [1, 2, 3, 4];
    split_screen(&dx, 200, 100, background);

    // 200×100を400×300に表示すると、2倍の400×200になり、上下に50ずつ余白ができる。
    let image = compose(&dx, 400, 300, false).unwrap();
    assert_pixels(&image, |x, y| {
        if !(50..250).contains(&y) {
            background
        } else if x < 199 {
            BLUE
        } else if x >= 201 {
            RED
        } else {
            // 境界の2列は線形補間されるため、ここでは比べない。`拡大した境界は線形補間になる`で確かめる。
            image.pixel(x, y)
        }
    });
    // 大きさが同じなら、補間せずに複製する。
    let same = compose(&dx, 200, 100, false).unwrap();
    assert_pixels(&same, |x, _| if x < 100 { BLUE } else { RED });
    // 縦長の表示先では、左右いっぱいに広がる。100×300なら100×50で、余白は125ずつ。
    let tall = compose(&dx, 100, 300, false).unwrap();
    assert_pixels(&tall, |x, y| {
        if !(125..175).contains(&y) {
            background
        } else if x < 50 {
            BLUE
        } else {
            RED
        }
    });
}

#[test]
fn 拡大した境界は線形補間になる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(200, 100).init().unwrap();
    split_screen(&dx, 200, 100, [0; 4]);
    let image = compose(&dx, 400, 200, false).unwrap();
    // 境界の左の画素は、元の画像の(99.75, …)にあり、BLUE 3/4 + RED 1/4になる。右はその逆。
    // Direct3D 11の補間の重みの精度は8ビット以上なので、差が最大の成分(240)でも誤差は1未満。
    // 8ビットへの丸めの0.5(仕様の許容は0.6)と合わせ、誤差の上限を2とする。
    for (x, blue_weight) in [(199, 0.75), (200, 0.25)] {
        for y in 0..200 {
            let actual = image.pixel(x, y);
            for channel in 0..4 {
                let expected = f64::from(BLUE[channel]) * blue_weight
                    + f64::from(RED[channel]) * (1.0 - blue_weight);
                let difference = (f64::from(actual[channel]) - expected).abs();
                assert!(difference <= 2.0, "({x}, {y})の{channel}: {actual:?}");
            }
        }
    }
}

#[test]
fn warpの機能レベルと設定を取得する() {
    let _lock = common::lock();
    let dx = common::builder()
        .use_direct3d11_min_feature_level(FeatureLevel::Level11_1)
        .use_direct3d11_bgra_support(true)
        .init()
        .unwrap();
    assert_eq!(dx.direct3d11_feature_level(), Ok(FeatureLevel::Level11_1));
    assert_eq!(dx.direct3d11_warp_driver(), Ok(true));
    assert_eq!(dx.direct3d11_bgra_support(), Ok(true));
    drop(dx);

    let dx = common::builder().init().unwrap();
    assert_eq!(dx.direct3d11_bgra_support(), Ok(false));
}

#[test]
fn すべての機能レベル向けにシェーダーをコンパイルできる() {
    for level in [
        FeatureLevel::Level9_1,
        FeatureLevel::Level9_2,
        FeatureLevel::Level9_3,
        FeatureLevel::Level10_0,
        FeatureLevel::Level10_1,
        FeatureLevel::Level11_0,
        FeatureLevel::Level11_1,
    ] {
        assert_eq!(compile_shaders(level), Ok(()), "{level:?}");
    }
}

#[test]
fn アダプターを指定しなければ自動で選ぶ() {
    let _lock = common::lock();
    // GPUがない環境では、WARPに切り替わる。
    let dx = common::builder()
        .use_direct3d11_warp_driver(false)
        .init()
        .unwrap();
    assert!(dx.direct3d11_feature_level().unwrap() >= FeatureLevel::Level11_0);
    set_background(&dx, BLUE);
    dx.clear_draw_screen().unwrap();
    assert_eq!(dx.screen_flip(), Ok(()));
    assert_pixels(&read_back_screen(&dx).unwrap(), |_, _| BLUE);
}

#[test]
fn アダプターを番号とluidで指定する() {
    let _lock = common::lock();
    // 番号0のアダプターは必ずある。機能レベルは環境によるため、最も低くする。
    let builder = || {
        common::builder()
            .use_direct3d11_warp_driver(false)
            .use_direct3d11_min_feature_level(FeatureLevel::Level9_1)
    };
    let dx = builder().use_direct3d11_adapter_index(0).init().unwrap();
    let luid = dx.direct3d11_adapter_luid().unwrap();
    assert_eq!(dx.direct3d11_warp_driver(), Ok(false));
    drop(dx);

    let dx = builder().use_direct3d11_adapter_luid(luid).init().unwrap();
    assert_eq!(dx.direct3d11_adapter_luid(), Ok(luid));
    drop(dx);

    let missing = AdapterLuid {
        low_part: u32::MAX,
        high_part: i32::MIN,
    };
    for builder in [
        builder().use_direct3d11_adapter_luid(missing),
        builder().use_direct3d11_adapter_index(1000),
    ] {
        assert_eq!(
            builder.init().unwrap_err(),
            Error::Graphics(GraphicsError::AdapterNotFound)
        );
    }
}

#[test]
fn 垂直同期を待つ() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    assert_eq!(dx.wait_vsync(0), Ok(()));
    let start = std::time::Instant::now();
    assert_eq!(dx.wait_vsync(10), Ok(()));
    // 10回待つと、少なくとも9周期が過ぎる。500Hzのディスプレイでも18ミリ秒になる。
    let elapsed = start.elapsed();
    assert!(elapsed.as_millis() >= 18, "待たずに戻った: {elapsed:?}");
}
