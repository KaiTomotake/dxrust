# dxrust

DxLibを参考にした、Windows向けのRustのゲームライブラリです。描画にはDirect3D 11を使います。

DxLibの関数を直接呼び出すラッパーではなく、Rustで新しく書いたものです。関数の名前と呼び出しの流れはDxLibに近く、
失敗は`Result`で返し、画像や音などのハンドルは型で区別して自動で解放します。

## 使い方

`Cargo.toml`に依存関係を加えます。crates.ioでは公開していません。

```toml
[dependencies]
dxrust = { git = "https://github.com/KaiTomotake/dxrust" }
```

初期化して、`process_message`が`false`を返すまで描画を繰り返します。ファイルの相対パスは、実行したときのフォルダーが基準です。

```rust,no_run
use dxrust::Dx;

fn main() -> Result<(), dxrust::Error> {
    let dx = Dx::builder()
        .window_mode(true)
        .graph_mode(640, 480)
        .init()?;
    let graph = dx.load_graph("character.png")?;

    while dx.process_message()? {
        dx.clear_draw_screen()?;
        dx.draw_graph(100, 100, &graph, true)?;
        dx.screen_flip()?;
    }
    dx.end()
}
```

各関数の説明は、`cargo doc -p dxrust --open --target x86_64-pc-windows-msvc`で読めます。`LoadGraph`のようなDxLibの関数名でも検索できます。

## サンプル

`crates/dxrust/examples/`にあります。このリポジトリのフォルダーで、`cargo run -p dxrust --example basic`のように実行します。

| 名前 | 内容 |
|---|---|
| `basic` | ウィンドウ、メインループ、図形 |
| `image` | 画像の分割読み込み、反転、拡大、回転、半透明 |
| `string` | フォント、縁、中央揃え、値の埋め込み、回転、縦書き |
| `input` | キーボード、マウス、ジョイパッド |
| `sound` | 曲の繰り返し、効果音、音量 |
| `shape3d` | 3Dの図形、カメラ、ライト、影 |
| `model` | 3Dモデルの読み込みとアニメーション |

## 主な機能

- ウィンドウ、フルスクリーン、メニュー、特殊な形のウィンドウ
- 2D描画、文字列、マスク、フィルター、画像の合成
- 3Dの図形、ライト、影、頂点バッファ、利用者のシェーダー
- 3Dモデル(MV1、X、MQO、PMD、PMX、VMD)のアニメーション、衝突判定、物理演算
- 音声と動画の再生、3D音響、MIDI
- キーボード、マウス、タッチ、ジョイパッド、日本語入力
- 画像(BMP、TGA、DDS、PNG、JPEG、TIFFと、OSが対応する形式)とDXアーカイブの読み込み、非同期読み込み、通信

次のものには対応していません。

- Direct3D 9、Live2D、FBX、Opus、HTTP、AndroidとiOSの専用機能
- ASIO(理由は[ロードマップ](docs/roadmap.md#asioを実装しない理由)を参照)

## 文書

- [DxLibとの違い](docs/differences.md)
- [DxLibの全関数と、対応する機能の表](docs/api-inventory.csv)
- [ロードマップ](docs/roadmap.md)
- [内部の構成](docs/architecture.md)

## ライセンス

[MITライセンス](LICENSE-MIT)または[Apache License 2.0](LICENSE-APACHE)のどちらかを選んで利用できます。サンプルの素材も同じです。

dxrustを使ったプログラムを配布するときは、依存クレートの著作権表示も必要です。必要な表示は[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)にあります。

dxrustは、DxLibの公式の製品ではありません。
