# ロードマップ

DxLib(Ver 3.25a)を参考に、dxrustを69の作業単位に分けて実装する計画です。
各単位の状態は、GitHubのブランチとPRで判断します。この文書には進捗を書きません。

- ブランチ名には単位名を含めます。例: `claude/u02-math`
- PRの本文に単位名を書きます。マージ済みのPRがあれば、その単位は完了です。
- 原典との意図的な違いは[differences.md](differences.md)に記録します。
- 第三者の著作権表示は[THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md)に置きます。

## 公開機能の一覧

原典の`DxLib.h`と`DxFunctionWin.h`で宣言された関数は、名前の重複を除いて2792個です。
このうちHTTP関連の14個は、ヘッダーで「使用不可」としてコメントアウトされています。対象外であることを明示するため、一覧に含めます。
ほかにコメントアウトされている10個(`AddUserGraphLoadFunction`から`3`、`SubUserGraphLoadFunction`から`3`、`CheckNetWorkSendUDP`、
`SetProxySetting`、`GetProxySetting`、`SetIEProxySetting`)は、公開されていない古い宣言なので、含めません。
全関数の割り当ては[api-inventory.csv](api-inventory.csv)にあります。「行」は、原典のヘッダーの行番号です。
「対応」は、その機能を提供するdxrustの公開APIです。複数あるときは空白で区切ります。`なし`の関数は設けておらず、理由は
[differences.md](differences.md)にあります。対象外と保留の関数では空にし、理由は「区分」で示します。
この表とソースコード、文書が一致することは、`crates/dxrust/tests/documents.rs`で確かめています。

| 区分 | 数 | 意味 |
|---|---:|---|
| 実装 | 2330 | 割り当て先の単位で、対応する機能を提供する |
| 統合 | 220 | 文字列長を渡す版や旧名の別名など。`&str`とスライスで不要になるため、対応する関数にまとめる |
| 代替:Rust標準 | 79 | Rustの標準機能がそのまま役割を果たすため、独自の関数を作らない |
| 保留:ライセンス | 2 | ASIO。理由は「ライセンス」を参照 |
| 対象外:Live2D | 61 | プロジェクトの対象外 |
| 対象外:HTTP | 14 | `HTTP_…`と、同じ箇所で「使用不可」とされているURL処理など。プロジェクトの対象外 |
| 対象外:モバイル専用 | 2 | `MailApp_Send`。AndroidとiOSでだけ宣言される |
| 対象外:Direct3D 11以外の描画経路 | 75 | Direct3D 9、DirectDraw、ソフトウェア描画だけに効果がある設定と取得。`SetVSConstF`などのレジスタ定数も、D3D11では何もしないため含む。D3D11では定数バッファを使う |
| 対象外:現行のWindowsで無意味 | 1 | `SetAeroDisableFlag`。Windows 8以降はデスクトップの合成を止められない |
| 対象外:原典でも無効 | 8 | 原典の実装が、何もせず固定値を返す |

「実装」は、関数を1対1で移すという意味ではありません。整数版と小数版、`f32`版と`f64`版などは、
ジェネリクスやオプションの型でまとめてかまいません。どの公開APIが対応するかをPRに書きます。

FBXとOpusには専用の公開関数がありません。読み込み形式としても実装しません。

## 進め方

1. `u01-foundation`をマージするまで、他の単位を始めません。
2. その後は、依存先がすべてマージ済みの単位から、変更するファイルが重ならないものを4つ程度選んで進めます。
3. 新しいモジュールは、原則として単位ごとに独立したファイルに置きます。`lib.rs`、`error.rs`、`Cargo.toml`への追加は、宣言の数行にとどめます。
4. `lib.rs`、各`mod.rs`、`error.rs`、`Cargo.toml`、`Cargo.lock`、`deny.toml`、`docs/`、`THIRD_PARTY_NOTICES.md`は、複数の単位が追記します。マージ直前に最新のデフォルトブランチを取り込み、競合を解消して検査をやり直します。`Cargo.lock`は手で直さず、cargoで作り直します。

`u01-foundation`の直後は、`u02-math`、`u04-base-image`、`u05-charcode`、`u13-window`を同時に始められます。

### 全単位に共通する完了条件

- 割り当てられた全関数の機能を、公開APIで提供しているか、不要とした理由を`differences.md`に書いている。
- 公開APIごとに、正常系、異常系、境界値の試験がある。期待値は原典のコードか仕様から決めている。
- 公開APIにドキュメントコメントがある。
- `unsafe`には`// SAFETY:`がある。入力の内容によってpanicしない。
- 出力した結果を読み直すだけの試験や、実装の出力を期待値にした試験を、合格の根拠にしない。
- 画素や標本の比較は完全一致を基本とする。誤差を許す場合は、丸めや仕様から上限を実装前に決め、根拠をPRに書く。
- 自動化できない確認は、理由と手動の手順をPRに書く。試験を無視したり、環境がないときに成功扱いにしたりしない。
- OSの機能やコーデックを使う単位は、着手時にCIの`windows-latest`にあるかを確認する。ない場合は、CIで機能を導入するか、機能がないときの`Error`を自動で試験し、残りを手動で確認する。任意の機能のDLLは遅延読み込みにし、ない環境でも試験の実行ファイルが起動するようにする。
- 3つの審査が承認し、PRの全チェックが成功している。
- 依存関係を変えた場合は、`cargo audit`と`cargo deny check advisories licenses`が成功し、この文書と第三者表示を更新している。

試験データは、試験の中で生成するか、配布条件を確認して出典を記録します。

## クレート構成

| クレート | 役割 | OSへの依存 |
|---|---|---|
| `dxrust` | 利用者が使う公開API。ウィンドウ、描画、音声、入力 | Windows専用 |
| `dxrust-core` | 数学、色、イメージ、文字コード、ファイル、アーカイブ | なし |
| `dxrust-codec` | 画像、Ogg、Vorbis、Theoraの符号化と復号 | なし |
| `dxrust-model` | モデルの形式、アニメーション、衝突判定、物理演算 | なし |

依存の向きは、`dxrust-core` ← `dxrust-codec` ← `dxrust`と、`dxrust-core` ← `dxrust-model` ← `dxrust`です。
OSに依存しない部分を分けることで、解析処理をLinuxでも試験できます。
`dxrust-core`は、複数の単位が同時に使い始めるため、`u01-foundation`で作ります。このクレートには、最初から共通のエラー型を置きます。
`dxrust-codec`は`u10-image-basic`、`dxrust-model`は`u57-model`で作ります。

ロードマップのPRで、`crates/dxrust`と`Cargo.lock`を先に追加しています。CodeQLはRustのコードがないと必ず失敗し、
文書だけのPRでは「全チェックの成功後にマージする」という条件を満たせないためです。

## 共通基盤の設計

`u01-foundation`で決めた項目です。ほかの単位はこれに従います。コードのどこに何を追加するかは[architecture.md](architecture.md)にあります。

- **初期化**: 初期化前に呼ぶ設定は、ビルダーで受け取ります。`Dx::builder().window_mode(true).graph_mode(640, 480).init()?`の形にします。初期化後にしか使えない機能は、`Dx`またはそこから得た値を通して呼びます。
- **メインループ**: `while dx.process_message()? { … dx.screen_flip()?; }`の形にします。終了要求があると`false`を返します。
- **終了**: `Dx`の`Drop`で後始末をします。結果を確認したい場合のために、`Result`を返す終了関数も用意します。
- **1プロセスに1つ**: 同時に2つ目を初期化すると`Error`を返します。終了後の再初期化は許します。
- **スレッド**: `Dx`と描画系のハンドルは`Send`と`Sync`を実装しません。別スレッドで使えるものは、単位ごとに根拠を示して実装します。作業スレッドは`Send`にできる中間結果だけを返し、ハンドルは`Dx`のスレッドで組み立てます。
- **ハンドル**: `Graph`、`Sound`など、資源ごとに別の型にします。複製できる参照カウント式とし、最後の値の破棄で解放します。`Dx`より後に破棄されても安全です。
- **インスタンスの照合**: `Dx`ごとに識別子を持ち、ハンドルに記録します。終了した`Dx`や別の`Dx`のハンドルを使うと`Error`を返します。再初期化の前後で資源が混ざるのを防ぐためです。
- **COMの寿命**: COMの初期化を、参照カウント式の共有の値で管理します。`Dx`と、COMオブジェクトを持つ全ハンドルがこれを保持し、最後の1つが破棄されたときに終了処理をします。共有の値は`Send`にせず、初期化したスレッドで終了処理をします。別のスレッドでCOMを使う場合は、そのスレッドで初期化と終了を行います。COMオブジェクトは、共有の値より先に解放します。アパートメントは、原典と同じシングルスレッド(STA)です。スレッドが初期化済みで`S_FALSE`が返ったときは、増えた参照数を終了処理で戻します。`RPC_E_CHANGED_MODE`が返ったときは、既存のマルチスレッドアパートメントに参加します。
- **エラー**: `dxrust::Error`は`#[non_exhaustive]`な`enum`とし、分野ごとの具体的なエラー型を包みます。OSのエラーは`HRESULT`と、失敗した操作の名前を保持します。
- **ログ**: 失敗は戻り値で伝え、ログだけに出して続行することをしません。
- **コールバック**: ウィンドウプロシージャなどのFFI境界では、利用者のpanicを捕捉し、次に`Dx`の関数を呼んだときに再開します。`Drop`の中と、すでに巻き戻しが進んでいるとき(`std::thread::panicking()`が真のとき)は再開しません。終了関数では`Error`として返し、再開しないまま`Dx`を破棄した場合は標準エラーに出力し、出力の失敗は無視します。別スレッドのコールバックで起きたpanicは、その処理の結果に`Error`として渡します。
- **再入**: ウィンドウプロシージャは`SetWindowPos`などの最中にも呼ばれます。Win32 APIと利用者のコールバックを呼ぶ前に、内部状態の借用を手放します。
- **シェーダー**: HLSLは新しく書き、`crates/dxrust/shaders/`に置きます。原典のコンパイル済みシェーダーは使いません。実行時に`D3DCompile`で作成します。
- **描画の試験**: WARPで描画し、読み戻した画素を比較します。比較の処理は`crates/dxrust/tests/common/`に、読み戻しのように内部に触れる処理は、試験だけで有効になる`testing`機能のモジュール(`crates/dxrust/src/testing.rs`)に置きます。
- **試験の直列化**: `cargo test`は同じ実行ファイルの試験を並列に動かします。`Dx`を使う試験は、共通処理のロックで1つずつ実行します。生成から破棄までを同じスレッドで行い、試験が失敗してもロックを回復します。クリップボード、カーソル、前面ウィンドウ、カレントディレクトリを使う試験も同じロックを使います。これらの試験は`tests/`に置き、`src/`の単体試験は純粋な処理に限ります。文書の例はこのロックを使えないため、`Dx`を使う例は`no_run`にします。
- **Windows以外での扱い**: `dxrust`は`#![cfg(windows)]`とし、Linuxでは`--target x86_64-pc-windows-msvc`を付けて`cargo clippy`を実行します。CodeQLはLinuxで動くため、`CODEQL_EXTRACTOR_RUST_OPTION_CARGO_TARGET`でWindowsを指定し、`#![cfg(windows)]`の中身を解析対象に入れます。

## 作業単位

「関数」は、割り当て表で「実装」または「統合」に区分した関数の数です。

| 単位 | 内容 | 関数 | 依存先 |
|---|---|---:|---|
| [u01-foundation](#u01-foundation) | 共通基盤 | 42 | なし |
| [u02-math](#u02-math) | ベクトル・行列・クォータニオン | 172 | `u01-foundation` |
| [u03-geometry](#u03-geometry) | 図形の解析と衝突判定 | 61 | `u02-math` |
| [u04-base-image](#u04-base-image) | 色情報と基本イメージ | 71 | `u01-foundation` |
| [u05-charcode](#u05-charcode) | 文字コード変換 | 1 | `u01-foundation` |
| [u06-system](#u06-system) | 時刻・乱数・OS情報 | 47 | `u01-foundation`、`u05-charcode` |
| [u07-log](#u07-log) | ログ出力 | 18 | `u01-foundation` |
| [u08-file](#u08-file) | ファイル読み込みとストリーム | 35 | `u05-charcode` |
| [u09-archive](#u09-archive) | DXアーカイブ | 18 | `u08-file` |
| [u10-image-basic](#u10-image-basic) | 画像の読み込み基盤とBMP・TGA・DDS | 42 | `u04-base-image`、`u08-file` |
| [u11-image-codec](#u11-image-codec) | PNG・JPEG・TIFFとOSの画像コーデック | 6 | `u10-image-basic` |
| [u12-soft-image](#u12-soft-image) | ソフトウェア画像 | 65 | `u10-image-basic`、`u11-image-codec` |
| [u13-window](#u13-window) | ウィンドウの基本操作 | 34 | `u01-foundation` |
| [u14-window-ui](#u14-window-ui) | メニュー・ツールバー・アクセラレータ | 65 | `u10-image-basic`、`u13-window`、`u17-input` |
| [u15-window-special](#u15-window-special) | 特殊なウィンドウと画面取得 | 46 | `u12-soft-image`、`u13-window`、`u21-graph-create`、`u25-screen-readback` |
| [u16-display](#u16-display) | 画面モードとディスプレイ情報 | 23 | `u04-base-image`、`u13-window` |
| [u17-input](#u17-input) | キーボード・マウス・タッチ | 39 | `u13-window` |
| [u18-joypad](#u18-joypad) | ジョイパッド | 23 | `u17-input` |
| [u19-draw2d](#u19-draw2d) | 2D描画の基礎 | 37 | `u04-base-image`、`u10-image-basic` |
| [u20-graph-settings](#u20-graph-settings) | 画像の作成設定と情報取得 | 48 | `u19-draw2d` |
| [u21-graph-create](#u21-graph-create) | 画像の作成・分割・再読み込み | 99 | `u06-system`、`u11-image-codec`、`u12-soft-image`、`u20-graph-settings` |
| [u22-sprite](#u22-sprite) | 画像の変形描画 | 71 | `u19-draw2d`、`u23-shape2d`、`u36-render-state` |
| [u23-shape2d](#u23-shape2d) | 2D図形 | 23 | `u19-draw2d` |
| [u24-render-target](#u24-render-target) | 描画先と画面操作 | 39 | `u19-draw2d` |
| [u25-screen-readback](#u25-screen-readback) | 画面の読み戻し・保存と領域の塗りつぶし | 31 | `u11-image-codec`、`u12-soft-image`、`u24-render-target` |
| [u26-font](#u26-font) | フォントハンドルと字形 | 69 | `u05-charcode`、`u19-draw2d` |
| [u27-font-file](#u27-font-file) | フォントファイルと画像の追加 | 15 | `u26-font` |
| [u28-draw-string](#u28-draw-string) | 文字列描画 | 148 | `u07-log`、`u12-soft-image`、`u26-font`、`u36-render-state` |
| [u29-measure-string](#u29-measure-string) | 文字列の計測 | 40 | `u26-font` |
| [u30-text-input](#u30-text-input) | 文字列入力とIME | 72 | `u06-system`、`u17-input`、`u23-shape2d`、`u28-draw-string`、`u29-measure-string` |
| [u31-mask](#u31-mask) | マスク画面 | 34 | `u21-graph-create`、`u24-render-target`、`u28-draw-string` |
| [u32-filter-color](#u32-filter-color) | フィルターの基盤と色調系 | 4 | `u24-render-target` |
| [u33-filter-spatial](#u33-filter-spatial) | ぼかし・拡大縮小・SSAO | 0 | `u32-filter-color`、`u35-camera` |
| [u34-graph-blend](#u34-graph-blend) | 画像の合成 | 5 | `u32-filter-color` |
| [u35-camera](#u35-camera) | カメラと座標変換 | 110 | `u02-math`、`u19-draw2d` |
| [u36-render-state](#u36-render-state) | Zバッファ・フォグ・カリング・テクスチャ座標 | 38 | `u24-render-target`、`u35-camera` |
| [u37-primitive3d](#u37-primitive3d) | 3D図形とポリゴン | 44 | `u36-render-state` |
| [u38-light](#u38-light) | ライトとマテリアル | 54 | `u37-primitive3d` |
| [u39-shadow-map](#u39-shadow-map) | シャドウマップ | 13 | `u33-filter-spatial`、`u38-light` |
| [u40-vertex-buffer](#u40-vertex-buffer) | 頂点・索引バッファ | 26 | `u41-shader` |
| [u41-shader](#u41-shader) | 利用者シェーダーと定数バッファ | 23 | `u37-primitive3d` |
| [u42-shader-draw](#u42-shader-draw) | シェーダーを使う描画 | 28 | `u41-shader` |
| [u43-device-interop](#u43-device-interop) | デバイス復旧とD3D11連携 | 21 | `u21-graph-create`、`u24-render-target`、`u26-font`、`u41-shader` |
| [u44-sound](#u44-sound) | サウンドの基礎 | 84 | `u06-system`、`u08-file` |
| [u45-sound-backend](#u45-sound-backend) | 出力方式の選択 | 7 | `u44-sound` |
| [u46-sound-stream](#u46-sound-stream) | ストリーム再生 | 18 | `u44-sound` |
| [u47-sound-3d](#u47-sound-3d) | 3D音響・ピッチ・BEEP | 26 | `u02-math`、`u50-soft-sound` |
| [u48-vorbis](#u48-vorbis) | OggコンテナとVorbis | 4 | `u10-image-basic`、`u44-sound` |
| [u49-os-audio](#u49-os-audio) | MP3などOSのコーデック | 2 | `u21-graph-create`、`u44-sound` |
| [u50-soft-sound](#u50-soft-sound) | ソフトウェア制御サウンド | 51 | `u44-sound` |
| [u51-music](#u51-music) | MIDI再生 | 23 | `u44-sound` |
| [u52-movie](#u52-movie) | 動画の再生 | 30 | `u17-input`、`u21-graph-create`、`u22-sprite`、`u32-filter-color`、`u44-sound` |
| [u53-theora](#u53-theora) | Theoraデコーダー | 0 | `u48-vorbis` |
| [u54-theora-movie](#u54-theora-movie) | Ogg Theora動画の再生 | 0 | `u52-movie`、`u53-theora` |
| [u55-network](#u55-network) | 通信 | 42 | `u05-charcode` |
| [u56-async-load](#u56-async-load) | 非同期読み込み | 10 | `u08-file`、`u12-soft-image`、`u21-graph-create`、`u27-font-file`、`u31-mask`、`u39-shadow-map`、`u41-shader`、`u46-sound-stream`、`u50-soft-sound`、`u51-music`、`u52-movie`、`u55-network`、`u62-model-material`、`u68-physics` |
| [u57-model](#u57-model) | モデルの基本構造とMV1 | 24 | `u02-math`、`u09-archive`、`u21-graph-create` |
| [u58-model-draw](#u58-model-draw) | モデルの描画と基本制御 | 54 | `u39-shadow-map`、`u40-vertex-buffer`、`u57-model` |
| [u59-model-frame](#u59-model-frame) | フレーム | 52 | `u58-model-draw` |
| [u60-model-mesh](#u60-model-mesh) | メッシュ | 34 | `u58-model-draw` |
| [u61-model-animation](#u61-model-animation) | アニメーションとシェイプ | 55 | `u59-model-frame` |
| [u62-model-material](#u62-model-material) | マテリアルとテクスチャ | 96 | `u58-model-draw` |
| [u63-model-collision](#u63-model-collision) | モデルの衝突判定と参照用メッシュ | 22 | `u03-geometry`、`u61-model-animation` |
| [u64-loader-x](#u64-loader-x) | Xファイル | 2 | `u61-model-animation`、`u62-model-material` |
| [u65-loader-mqo](#u65-loader-mqo) | MQOファイル | 0 | `u62-model-material` |
| [u66-loader-pmd](#u66-loader-pmd) | PMDとVMD | 0 | `u61-model-animation`、`u62-model-material` |
| [u67-loader-pmx](#u67-loader-pmx) | PMX | 0 | `u66-loader-pmd` |
| [u68-physics](#u68-physics) | モデルの物理演算 | 14 | `u66-loader-pmd`、`u67-loader-pmx` |
| [u69-samples-docs](#u69-samples-docs) | サンプルと文書の仕上げ | 0 | `u01-foundation`から`u68-physics`まで |

### u01-foundation

共通基盤

- 対象機能: `DxLib_Init`、`DxLib_End`、`DxLib_IsInit`、`GetLastErrorCode`、`GetLastErrorMessage`、`ProcessMessage`など。全体は割り当て表の`u01-foundation`を参照
- 原典: `DxSystem.cpp`、`DxHandle.cpp`、`DxGraphics.cpp`、`Windows/DxSystemWin.cpp`、`Windows/DxWindow.cpp`、`Windows/DxGraphicsWin.cpp`、`Windows/DxGraphicsD3D11.cpp`、`Windows/DxGraphicsAPIWin.cpp`
- 主なファイル: `crates/dxrust/src/{lib,error,handle,app,window/mod,graphics/device}.rs`、`crates/dxrust/tests/common/`、`crates/dxrust-core/`
- 完了条件: 初期化からメインループ、画面クリア、反転、終了までが動く。二重初期化、初期化前後で許されない設定、終了後に残ったハンドル、別の`Dx`に渡したハンドルの扱いが`Error`になる。WARPとオフスクリーン読み戻しで背景色を画素比較できる試験用の共通処理がある。「共通基盤の設計」の全項目を満たす。

### u02-math

ベクトル・行列・クォータニオン

- 対象機能: `ConvertMatrixFtoD`、`ConvertMatrixDtoF`、`CreateIdentityMatrix`、`CreateIdentityMatrixD`、`CreateLookAtMatrix`、`CreateLookAtMatrixD`など。全体は割り当て表の`u02-math`を参照
- 原典: `DxMath.cpp`、`DxLib.h`
- 主なファイル: `crates/dxrust-core/src/math/`
- 完了条件: f32版とf64版がある。行ベクトル規約と行列の要素配置が原典と一致する。手計算値と原典の式から求めた値で試験する。零ベクトルの正規化と特異行列の逆行列は`Option`で返す。

### u03-geometry

図形の解析と衝突判定

- 対象機能: `Segment_Segment_Analyse`、`Segment_Segment_AnalyseD`、`Segment_Point_Analyse`、`Segment_Point_AnalyseD`、`Segment_Triangle_Analyse`、`Segment_Triangle_AnalyseD`など。全体は割り当て表の`u03-geometry`を参照
- 原典: `DxMath.cpp`
- 主なファイル: `crates/dxrust-core/src/geometry/`
- 完了条件: 線分・三角形・平面・球・カプセルの全組み合わせで、接触、非接触、境界上、退化形状を試験する。

### u04-base-image

色情報と基本イメージ

- 対象機能: `CreateARGBF32ColorBaseImage`、`CreateARGBF16ColorBaseImage`、`CreateXRGB8ColorBaseImage`、`CreateARGB8ColorBaseImage`、`CreateRGBA8ColorBaseImage`、`CreateABGR8ColorBaseImage`など。全体は割り当て表の`u04-base-image`を参照
- 原典: `DxBaseImage.cpp`
- 主なファイル: `crates/dxrust-core/src/{color,image}/`
- 完了条件: 全画素形式の相互変換、転送、反転、αブレンド、範囲外の切り抜きを、原典の変換式から求めた画素値で試験する。

### u05-charcode

文字コード変換

- 対象機能: `ConvertStringCharCodeFormat`。全体は割り当て表の`u05-charcode`を参照
- 原典: `DxChar.cpp`、`DxCharCodeTable.cpp`、`DxBaseFunc.cpp`
- 主なファイル: `crates/dxrust-core/src/charcode.rs`
- 完了条件: 原典の12種(Shift_JIS、GB2312、UHC、Big5、UTF-16LE、UTF-16BE、Windows-1252、ISO-8859-15、UTF-8、ASCII、UTF-32LE、UTF-32BE)を相互に変換できる。期待値は、各文字コードの仕様と原典の変換表から決めた具体的なバイト列とし、往復の一致だけで判定しない。不正なバイト列と表せない文字を`Error`にする。

### u06-system

時刻・乱数・OS情報

- 対象機能: `WaitTimer`、`GetNowCount`、`GetNowHiPerformanceCount`、`GetNowSysPerformanceCount`、`GetSysPerformanceFrequency`、`ConvSysPerformanceCountToSeconds`など。全体は割り当て表の`u06-system`を参照
- 原典: `DxSystem.cpp`、`DxUseCLib.cpp`、`Windows/DxSystemWin.cpp`、`Windows/DxWindow.cpp`
- 主なファイル: `crates/dxrust/src/system/`、`crates/dxrust-core/src/random.rs`
- 完了条件: 乱数は、原典の初期化式(69069の線形合同法)とMT19937の漸化式から独立に求めた列と一致する。iniファイルは固定の文字列を入力とし、原典の解析規則から求めた値と照合する。クリップボードはWin32 APIで直接書いた値、読んだ値と照合する。

### u07-log

ログ出力

- 対象機能: `LogFileAdd`、`LogFileFmtAdd`、`LogFileTabAdd`、`LogFileTabSub`、`ErrorLogAdd`、`ErrorLogFmtAdd`など。全体は割り当て表の`u07-log`を参照
- 原典: `DxLog.cpp`、`Windows/DxLogWin.cpp`
- 主なファイル: `crates/dxrust/src/log.rs`
- 完了条件: 出力先、字下げ、時刻、日付名、出力停止を一時ディレクトリで試験する。書き込み失敗を呼び出し側が検出できる。

### u08-file

ファイル読み込みとストリーム

- 対象機能: `FileRead_open`、`FileRead_open_mem`、`FileRead_size`、`FileRead_size_handle`、`FileRead_close`、`FileRead_tell`など。全体は割り当て表の`u08-file`を参照
- 原典: `DxFile.cpp`、`Windows/DxFileWin.cpp`
- 主なファイル: `crates/dxrust-core/src/file/`、`crates/dxrust/src/file.rs`
- 完了条件: 通常ファイル、メモリ、利用者定義ストリームを同じトレイトで読める。シーク、終端、書式付き読み取り、列挙、非同期読み込みを試験する。

### u09-archive

DXアーカイブ

- 対象機能: `SetUseDXArchiveFlag`、`SetDXArchivePriority`、`SetDXArchiveExtension`、`SetDXArchiveKeyString`、`DXArchivePreLoad`、`DXArchiveCheckIdle`など。全体は割り当て表の`u09-archive`を参照
- 原典: `DxArchive_.cpp`、`DxArchive_.h`、`DxFile.cpp`
- 主なファイル: `crates/dxrust-core/src/archive/`
- 完了条件: 原典が受け付ける版(0x0008)の、鍵あり・なし、LZ圧縮とハフマン圧縮の有無を読める。それ以外の版は`Error`にする。試験データは原典の書式から作る。壊れた書庫で異常終了や過大なメモリ確保をしない。

### u10-image-basic

画像の読み込み基盤とBMP・TGA・DDS

- 対象機能: `CreateGraphImageOrDIBGraph`、`CreateGraphImageType2`、`CreateBmpInfo`、`GetImageSize_File`、`GetImageSize_Mem`、`GetGraphImageFullColorCode`など。全体は割り当て表の`u10-image-basic`を参照
- 原典: `DxBaseImage.cpp`、`Windows/DxBaseImageWin.cpp`
- 主なファイル: `crates/dxrust-codec/src/image/{mod,bmp,tga,dds,raw}.rs`、`crates/dxrust/src/dib.rs`
- 完了条件: 原典が読める各形式(ARGBと独自の基本イメージ形式を含む)を読み、BMPとDDSを保存できる。登録式の読み込み関数を追加・削除できる。切り詰めた入力と過大な寸法が`Error`になる。

### u11-image-codec

PNG・JPEG・TIFFとOSの画像コーデック

- 対象機能: `ReadJpegExif`、`SaveBaseImageToPng`、`SaveBaseImageToJpeg`。全体は割り当て表の`u11-image-codec`を参照
- 原典: `DxBaseImage.cpp`、`DxUseCLib.cpp`、`Windows/DxBaseImageWin.cpp`
- 主なファイル: `crates/dxrust-codec/src/image/{png,jpeg,tiff}.rs`、`crates/dxrust/src/image_wic.rs`
- 完了条件: PNGとTIFFは可逆の画素比較、JPEGは仕様で許される誤差の範囲で試験する。Exif取得、圧縮率と品質の指定に対応する。原典と同じく、GIFなどのWICで読める形式も読める。WICの試験は、仕様から組み立てた小さなGIFで行う。

### u12-soft-image

ソフトウェア画像

- 対象機能: `InitSoftImage`、`LoadSoftImage`、`LoadARGB8ColorSoftImage`、`LoadXRGB8ColorSoftImage`、`LoadSoftImageToMem`、`LoadARGB8ColorSoftImageToMem`など。全体は割り当て表の`u12-soft-image`を参照
- 原典: `DxSoftImage.cpp`
- 主なファイル: `crates/dxrust/src/soft_image.rs`
- 完了条件: 全画素形式の作成、画素操作、転送、保存を試験する。原典の`Unsafe`系に当たる高速な操作も、安全なスライスで提供する。

### u13-window

ウィンドウの基本操作

- 対象機能: `GetWindowCRect`、`GetWindowClientRect`、`GetWindowFrameRect`、`GetWindowActiveFlag`、`GetWindowMinSizeFlag`、`GetWindowMaxSizeFlag`など。全体は割り当て表の`u13-window`を参照
- 原典: `Windows/DxWindow.cpp`
- 主なファイル: `crates/dxrust/src/window/basic.rs`
- 完了条件: 大きさ、位置、様式、最大化、最小化、境界なし表示を、Win32から読み戻した値で試験する。

### u14-window-ui

メニュー・ツールバー・アクセラレータ

- 対象機能: `SetupToolBar`、`AddToolBarButton`、`AddToolBarSep`、`GetToolBarButtonState`、`SetToolBarButtonState`、`DeleteAllToolBarButton`など。全体は割り当て表の`u14-window-ui`を参照
- 原典: `Windows/DxWindow.cpp`
- 主なファイル: `crates/dxrust/src/window/{menu,toolbar,accelerator}.rs`
- 完了条件: 項目の追加、挿入、削除、有効・無効、印、選択を、メッセージを送って試験する。メニューを表示している間のカーソルの表示(`SetMouseDispIgnoreMenuFlag`)も試験する。

### u15-window-special

特殊なウィンドウと画面取得

- 対象機能: `GetUseWindowRgnFlag`、`GetPaintMessageFlag`、`LoadPauseGraph`、`LoadPauseGraphFromMem`、`SetUseASyncChangeWindowModeFunction`、`SetShutdownCallbackFunction`など。全体は割り当て表の`u15-window-special`を参照
- 原典: `Windows/DxWindow.cpp`、`Windows/DxGraphicsWin.cpp`、`DxBaseImage.cpp`、`DxSoftImage.cpp`
- 主なファイル: `crates/dxrust/src/window/{region,layered,hook,drag_drop,capture}.rs`
- 完了条件: 領域は`GetWindowRgn`で読み戻し、レイヤードは、既知の色のウィンドウに重ねて画面を取得し、通常αと乗算済みαの合成式から求めた画素と照合する。様式は`WS_EX_LAYERED`と`WS_EX_TRANSPARENT`を読み戻す。ドラッグ&ドロップは合成した`WM_DROPFILES`、二重起動は子プロセスで試験する。デスクトップ取得は、既知の色のウィンドウを表示して画素を照合する。`BltRectBackScreenToWindow`は原典のD3D11版が未実装のため、期待値はヘッダーの説明から決める。コールバック内のpanicがFFI境界を越えない。

### u16-display

画面モードとディスプレイ情報

- 対象機能: `SetUserScreenImage`、`SetFullScreenResolutionMode`、`GetFullScreenResolutionMode`、`GetUseFullScreenResolutionMode`、`SetFullScreenScalingMode`、`SetEmulation320x240`など。全体は割り当て表の`u16-display`を参照
- 原典: `DxGraphics.cpp`、`Windows/DxGraphicsWin.cpp`
- 主なファイル: `crates/dxrust/src/graphics/display.rs`
- 完了条件: 列挙した情報をWin32・DXGIの値と照合する。拡大方式の座標計算は純粋関数にして試験する。全画面の切り替えは手動確認の手順をPRに書く。プロセスのDPI対応を初期化時に設定するかを決め、`monitor_dpi`とウィンドウの大きさへの影響を試験する。

### u17-input

キーボード・マウス・タッチ

- 対象機能: `SetNotInputFlag`、`WaitKey`、`SetMouseDispFlag`、`GetMousePoint`、`SetMousePoint`、`GetMouseInput`など。全体は割り当て表の`u17-input`を参照
- 原典: `DxInput.cpp`、`DxSystem.cpp`、`Windows/DxInputWin.cpp`、`Windows/DxWindow.cpp`
- 主なファイル: `crates/dxrust/src/input/{keyboard,mouse,cursor,touch,direct_input}.rs`
- 完了条件: キーは`enum`で表す。合成したメッセージで状態と履歴を試験する。ジョイパッドを含む入力の判定(`CheckHitKeyAll`のパッド指定など)は`u18-joypad`で追加する。履歴のあふれ、非アクティブ時の扱いを試験する。

### u18-joypad

ジョイパッド

- 対象機能: `GetJoypadNum`、`GetJoypadButtonNum`、`GetJoypadInputState`、`GetJoypadAnalogInput`、`GetJoypadAnalogInputRight`、`GetJoypadDirectInputState`など。全体は割り当て表の`u18-joypad`を参照
- 原典: `DxInput.cpp`、`Windows/DxInputWin.cpp`
- 主なファイル: `crates/dxrust/src/input/joypad/`
- 完了条件: DirectInputとXInputの生の値から公開値への変換を純粋関数にし、無効範囲と端の値を試験する。実機での確認手順をPRに書く。

### u19-draw2d

2D描画の基礎

- 対象機能: `MakeGraph`、`DeleteGraph`、`GetGraphNum`、`FillGraph`、`FillRectGraph`、`InitGraph`など。全体は割り当て表の`u19-draw2d`を参照
- 原典: `DxGraphics.cpp`、`Windows/DxGraphicsD3D11.cpp`、`Shader/Windows/Direct3D11/`
- 主なファイル: `crates/dxrust/src/graphics/{graph,batch,blend,state,frame}.rs`、`crates/dxrust/shaders/base.hlsl`
- 完了条件: 画像の読み込み、描画、全ブレンドモード、輝度、描画範囲をWARPで画素比較する。期待値は原典のブレンド設定から計算する。

### u20-graph-settings

画像の作成設定と情報取得

- 対象機能: `SetDeleteHandleFlag`、`GetHandleNum`、`GetMaxHandleNum`、`DumpHandleInfo`、`SetGraphColorBitDepth`、`GetGraphColorBitDepth`など。全体は割り当て表の`u20-graph-settings`を参照
- 原典: `DxGraphics.cpp`、`DxHandle.cpp`
- 主なファイル: `crates/dxrust/src/graphics/graph_options.rs`
- 完了条件: 原典の大域設定を、作成時に渡すオプションの型で表す。透過色、αの有無、ビット数、キューブマップの各設定を画素で試験する。

### u21-graph-create

画像の作成・分割・再読み込み

- 対象機能: `DerivationGraph`、`DerivationGraphF`、`DeleteSharingGraph`、`BltBmpToGraph`、`BltBmpToDivGraph`、`BltBmpOrGraphImageToGraph`など。全体は割り当て表の`u21-graph-create`を参照
- 原典: `DxGraphics.cpp`、`Windows/DxGraphicsWin.cpp`
- 主なファイル: `crates/dxrust/src/graphics/{graph_source,graph_create,graph_div,graph_lock}.rs`
- 完了条件: ファイル、メモリ、リソース、各画像型からの作成を1つのトレイトでまとめる。分割、派生、再作成、ロックを試験する。分割数と寸法の不正が`Error`になる。

### u22-sprite

画像の変形描画

- 対象機能: `LoadGraphScreen`、`DrawExtendGraph`、`DrawRotaGraph`、`DrawRotaGraph2`、`DrawRotaGraph3`、`DrawRotaGraphFast`など。全体は割り当て表の`u22-sprite`を参照
- 原典: `DxGraphics.cpp`
- 主なファイル: `crates/dxrust/src/graphics/sprite.rs`
- 完了条件: 拡大、回転、自由変形、矩形、反転、チップマップ、タイル、円グラフ、ブレンド画像、Zバッファへの描画を画素比較する。整数版と小数版の画素位置の違いを試験する。

### u23-shape2d

2D図形

- 対象機能: `DrawLine`、`DrawLineAA`、`DrawBox`、`DrawBoxAA`、`DrawFillBox`、`DrawLineBox`など。全体は割り当て表の`u23-shape2d`を参照
- 原典: `DxGraphics.cpp`、`Windows/DxGraphicsD3D11.cpp`
- 主なファイル: `crates/dxrust/src/graphics/shape2d.rs`
- 完了条件: 線、箱、円、楕円、三角形、四角形、角丸と、それぞれの塗りつぶし・アンチエイリアス版を試験する。座標の端の扱いが原典と一致する。

### u24-render-target

描画先と画面操作

- 対象機能: `MakeScreen`、`SetDrawValidGraphCreateFlag`、`GetDrawValidGraphCreateFlag`、`SetDrawValidFlagOf3DGraph`、`SetDrawValidAlphaChannelGraphCreateFlag`、`GetDrawValidAlphaChannelGraphCreateFlag`など。全体は割り当て表の`u24-render-target`を参照
- 原典: `DxGraphics.cpp`、`Windows/DxGraphicsD3D11.cpp`
- 主なファイル: `crates/dxrust/src/graphics/render_target.rs`
- 完了条件: 描画先の切り替え、マルチサンプル、ミップ、Zバッファ、浮動小数点形式を試験する。描画中の画像を入力に使う誤用を`Error`にする。`SetDrawZBuffer`と`CopyGraphZBufferImage`は原典のD3D11版が未実装のため、期待値はヘッダーの説明とZ値の計算から決める。

### u25-screen-readback

画面の読み戻し・保存と領域の塗りつぶし

- 対象機能: `Paint`、`GetPixel`、`GetPixelDX`、`GetPixelF`、`GetDrawScreenGraph`、`SaveDrawScreen`など。全体は割り当て表の`u25-screen-readback`を参照
- 原典: `DxGraphics.cpp`、`DxSoftImage.cpp`、`DxBaseImage.cpp`、`Windows/DxGraphicsD3D11.cpp`
- 主なファイル: `crates/dxrust/src/graphics/readback.rs`
- 完了条件: 描画結果を基本イメージ、ソフトウェア画像、各形式のファイルに取り出し、描画の計算式から求めた画素と一致する。境界色までの塗りつぶし(`Paint`)を試験する。

### u26-font

フォントハンドルと字形

- 対象機能: `EnumFontName`、`EnumFontNameEx`、`EnumFontNameEx2`、`CheckFontName`、`InitFontToHandle`、`CreateFontToHandle`など。全体は割り当て表の`u26-font`を参照
- 原典: `DxFont.cpp`、`Windows/DxFontWin.cpp`
- 主なファイル: `crates/dxrust/src/font/{mod,raster,cache}.rs`
- 完了条件: 列挙、作成、太さ、縁取り、アンチエイリアス、キャッシュの追い出しを試験する。字形の期待値は、試験から`GetGlyphOutlineW`を直接呼んで得た画像に、原典の縮小、階調変換、縁取りの式を適用した値とする。フォントはCIにあるものを名前で指定し、見つからなければ試験を失敗させる。MS ゴシックなど原典の既定のフォントがない環境での代替の順序も試験する。

### u27-font-file

フォントファイルと画像の追加

- 対象機能: `LoadFontDataToHandle`、`LoadFontDataFromMemToHandle`、`AddFontImageToHandle`、`SubFontImageToHandle`、`AddSubstitutionFontToHandle`、`SubSubstitutionFontToHandle`など。全体は割り当て表の`u27-font-file`を参照
- 原典: `DxFont.cpp`、`Windows/DxFontWin.cpp`
- 主なファイル: `crates/dxrust/src/font/{data_file,image_font}.rs`
- 完了条件: 原典の書式から、実装の書き出し処理を使わずに組み立てたデータを読める。書き出した結果も、同じ書式の定義と項目ごとに照合する。画像文字の追加・削除、代替フォント、外部フォントの登録と解除を試験する。

### u28-draw-string

文字列描画

- 対象機能: `SetLogDrawOutFlag`、`GetLogDrawFlag`、`SetLogFontSize`、`SetLogFontHandle`、`SetLogDrawArea`、`printfDx`など。全体は割り当て表の`u28-draw-string`を参照
- 原典: `DxFont.cpp`、`DxLog.cpp`、`DxGraphics.cpp`、`DxSoftImage.cpp`
- 主なファイル: `crates/dxrust/src/font/draw.rs`、`crates/dxrust/src/log_draw.rs`
- 完了条件: 通常、拡大、回転、自由変形、縦書き、数値の描画を試験する。書式は`format_args!`で受ける。字形のテクスチャは、`FontResource::layout`が渡す`Glyph`の画像から作る。1回の描画で、キャッシュに入る数より多い文字を使う場合と、`font_max_width_to_handle`より大きい字形も試験する。画面へのログ出力(`printfDx`に相当)、ソフトウェア画像とZバッファへの描画を含む。

### u29-measure-string

文字列の計測

- 対象機能: `GetDrawStringWidth`、`GetDrawNStringWidth`、`GetDrawFormatStringWidth`、`GetDrawExtendStringWidth`、`GetDrawExtendNStringWidth`、`GetDrawExtendFormatStringWidth`など。全体は割り当て表の`u29-measure-string`を参照
- 原典: `DxFont.cpp`
- 主なファイル: `crates/dxrust/src/font/measure.rs`
- 完了条件: 幅、大きさ、文字ごとの位置、カーニングを取得できる。空文字列、改行、サロゲートペア、異体字を試験する。

### u30-text-input

文字列入力とIME

- 対象機能: `StockInputChar`、`ClearInputCharBuf`、`GetInputChar`、`GetInputCharWait`、`GetOneChar`、`GetOneCharWait`など。全体は割り当て表の`u30-text-input`を参照
- 原典: `DxInputString.cpp`、`Windows/DxWindow.cpp`
- 主なファイル: `crates/dxrust/src/text_input/`
- 完了条件: 入力ハンドル、選択範囲、カーソル、最大長、数値入力を合成した入力で試験する。IMEはTSFとIMMの変換処理を分離して試験し、実IMEでの確認手順をPRに書く。

### u31-mask

マスク画面

- 対象機能: `CreateMaskScreen`、`DeleteMaskScreen`、`DrawMaskToDirectData`、`DrawFillMaskToDirectData`、`SetUseMaskScreenFlag`、`GetUseMaskScreenFlag`など。全体は割り当て表の`u31-mask`を参照
- 原典: `DxMask.cpp`、`Windows/DxMaskD3D11.cpp`、`Windows/DxMaskWin.cpp`
- 主なファイル: `crates/dxrust/src/graphics/mask.rs`
- 完了条件: マスクの作成、読み込み、分割、文字列、反転効果を画素比較する。

### u32-filter-color

フィルターの基盤と色調系

- 対象機能: `SetGraphFilterBltBlendMode`、`GraphFilter`、`GraphFilterBlt`、`GraphFilterRectBlt`。全体は割り当て表の`u32-filter-color`を参照
- 原典: `DxGraphicsFilter.cpp`、`Windows/DxGraphicsFilterD3D11.cpp`
- 主なファイル: `crates/dxrust/src/graphics/filter/{mod,color}.rs`、`crates/dxrust/shaders/filter_color.hlsl`
- 完了条件: フィルターの種類と引数を1つの`enum`で表す。モノトーン、明るさ、HSB、反転、レベル、2階調、グラデーションマップ、置換、α変換、YUV変換、float色のスケーリングと、それぞれの乗算済みα版を試験する。

### u33-filter-spatial

ぼかし・拡大縮小・SSAO

- 対象機能: `GraphFilter`系の関数のうち、空間処理を行うフィルターの種類。関数自体は`u32-filter-color`で追加する
- 原典: `DxGraphicsFilter.cpp`、`Windows/DxGraphicsFilterD3D11.cpp`
- 主なファイル: `crates/dxrust/src/graphics/filter/spatial.rs`、`crates/dxrust/shaders/filter_spatial.hlsl`
- 完了条件: ガウス、縮小、バイラテラル、バイキュービック、Lanczos-3、SSAOを試験する。ぼかしと補間は、係数から計算した期待値と照合する。

### u34-graph-blend

画像の合成

- 対象機能: `SetGraphBlendScalingFilterMode`、`GraphBlend`、`GraphBlendBlt`、`GraphBlendRectBlt`、`GraphBlendRectBlt2`。全体は割り当て表の`u34-graph-blend`を参照
- 原典: `DxGraphicsFilter.cpp`、`Windows/DxGraphicsFilterD3D11.cpp`
- 主なファイル: `crates/dxrust/src/graphics/filter/graph_blend.rs`、`crates/dxrust/shaders/graph_blend.hlsl`
- 完了条件: `DX_GRAPH_BLEND_*`の全種類と乗算済みα版、位置と拡大率の指定を、合成式から計算した画素値で試験する。

### u35-camera

カメラと座標変換

- 対象機能: `SetUseLarge3DPositionSupport`、`SetDraw3DScale`、`SetTransformTo2D`、`SetTransformTo2DD`、`ResetTransformTo2D`、`SetTransformToWorld`など。全体は割り当て表の`u35-camera`を参照
- 原典: `DxGraphics.cpp`、`Windows/DxGraphicsD3D11.cpp`
- 主なファイル: `crates/dxrust/src/graphics/{camera,transform}.rs`
- 完了条件: 透視投影、正射影、任意の行列、画面座標と空間座標の相互変換、視錐台判定を試験する。左手系と射影の範囲が原典と一致する。

### u36-render-state

Zバッファ・フォグ・カリング・テクスチャ座標

- 対象機能: `SetUseZBufferFlag`、`SetWriteZBufferFlag`、`SetZBufferCmpType`、`SetZBias`、`SetUseZBuffer3D`、`SetWriteZBuffer3D`など。全体は割り当て表の`u36-render-state`を参照
- 原典: `DxGraphics.cpp`、`Windows/DxGraphicsD3D11.cpp`
- 主なファイル: `crates/dxrust/src/graphics/depth_fog.rs`
- 完了条件: 2D用と3D用のZ設定、逆Z、バイアス、通常と垂直のフォグ、カリング、テクスチャの繰り返しを画素比較する。

### u37-primitive3d

3D図形とポリゴン

- 対象機能: `DrawPixel3D`、`DrawPixel3DD`、`DrawLine3D`、`DrawLine3DD`、`DrawTriangle3D`、`DrawTriangle3DD`など。全体は割り当て表の`u37-primitive3d`を参照
- 原典: `DxGraphics.cpp`、`Windows/DxGraphicsD3D11.cpp`
- 主なファイル: `crates/dxrust/src/graphics/{shape3d,polygon,billboard}.rs`
- 完了条件: 球、カプセル、円柱、円錐、管、ビルボード、索引付き・索引なしのポリゴンを試験する。索引の範囲外を`Error`にする。原点から遠い座標でも、カメラからの相対位置が`f64`の精度で決まることを試験する(`SetUseLarge3DPositionSupport`に当たる動作)。

### u38-light

ライトとマテリアル

- 対象機能: `SetUsePixelLighting`、`SetUseLighting`、`SetMaterialUseVertDifColor`、`SetMaterialUseVertSpcColor`、`SetMaterialParam`、`SetUseSpecular`など。全体は割り当て表の`u38-light`を参照
- 原典: `DxGraphics.cpp`、`Windows/DxGraphicsD3D11.cpp`、`Shader/Windows/Direct3D11/`
- 主なファイル: `crates/dxrust/src/graphics/{light,material}.rs`、`crates/dxrust/shaders/lighting.hlsl`
- 完了条件: 平行光、点光、スポット光、減衰、環境光、鏡面反射、ハーフランバート、ピクセル単位の計算を、照明式の値と照合する。

### u39-shadow-map

シャドウマップ

- 対象機能: `MakeShadowMap`、`DeleteShadowMap`、`SetShadowMapLightDirection`、`ShadowMap_DrawSetup`、`ShadowMap_DrawEnd`、`SetUseShadowMap`など。全体は割り当て表の`u39-shadow-map`を参照
- 原典: `DxGraphics.cpp`、`Windows/DxGraphicsD3D11.cpp`
- 主なファイル: `crates/dxrust/src/graphics/shadow_map.rs`、`crates/dxrust/shaders/shadow.hlsl`
- 完了条件: 影になる画素とならない画素、ぼかしの指定を試験する。描画の開始と終了は、終了し忘れが起きない形にする。

### u40-vertex-buffer

頂点・索引バッファ

- 対象機能: `DrawPolygon3D_UseVertexBuffer`、`DrawPrimitive3D_UseVertexBuffer`、`DrawPrimitive3D_UseVertexBuffer2`、`DrawPolygonIndexed3D_UseVertexBuffer`、`DrawPrimitiveIndexed3D_UseVertexBuffer`、`DrawPrimitiveIndexed3D_UseVertexBuffer2`など。全体は割り当て表の`u40-vertex-buffer`を参照
- 原典: `DxGraphics.cpp`、`Windows/DxGraphicsD3D11.cpp`
- 主なファイル: `crates/dxrust/src/graphics/vertex_buffer.rs`、`crates/dxrust/src/graphics/batch/geometry.rs`
- 完了条件: 作成、更新、部分更新、描画を試験する。範囲外の更新と描画を`Error`にする。シェーダーと組み合わせる描画を含む。

### u41-shader

利用者シェーダーと定数バッファ

- 対象機能: `GetValidShaderVersion`、`LoadVertexShader`、`LoadGeometryShader`、`LoadPixelShader`、`LoadVertexShaderFromMem`、`LoadGeometryShaderFromMem`など。全体は割り当て表の`u41-shader`を参照
- 原典: `DxGraphics.cpp`、`Windows/DxGraphicsD3D11.cpp`
- 主なファイル: `crates/dxrust/src/graphics/{user_shader,shader_code,shader_target,constant_buffer}.rs`、`crates/dxrust/src/graphics/batch/user_shader.rs`
- 完了条件: 頂点、ジオメトリ、ピクセルシェーダーの読み込みと、定数バッファ、テクスチャ、複数描画先の設定を試験する。型とサイズの不一致を`Error`にする。

### u42-shader-draw

シェーダーを使う描画

- 対象機能: `CalcPolygonBinormalAndTangentsToShader`、`CalcPolygonIndexedBinormalAndTangentsToShader`、`CalcPolygon32bitIndexedBinormalAndTangentsToShader`、`DrawBillboard3DToShader`、`DrawPolygon2DToShader`、`DrawPolygon3DToShader`など。全体は割り当て表の`u42-shader-draw`を参照
- 原典: `DxGraphics.cpp`、`Windows/DxGraphicsD3D11.cpp`
- 主なファイル: `crates/dxrust/src/graphics/shader_draw.rs`
- 完了条件: 2D・3D、索引の有無、各頂点型の描画と、従法線・接線の計算を試験する。

### u43-device-interop

デバイス復旧とD3D11連携

- 対象機能: `SetGraphLostFlag`、`ReloadFileGraphAll`、`SetDeviceLostDeleteGraphFlag`、`GetValidRestoreShredPoint`、`SetRestoreShredPoint`、`SetRestoreGraphCallback`など。全体は割り当て表の`u43-device-interop`を参照
- 原典: `DxGraphics.cpp`、`Windows/DxGraphicsWin.cpp`、`Windows/DxGraphicsD3D11.cpp`
- 主なファイル: `crates/dxrust/src/graphics/{recovery,interop}.rs`
- 完了条件: デバイス削除を検出し、画像の再作成とコールバックが動く。D3D11には削除を強制する公開APIがないため、描画と反転の結果に`DXGI_ERROR_DEVICE_REMOVED`を注入できる内部の境界を設けて試験する。D3D11オブジェクトの借用と取り込みは、必要な前提を文書化した`unsafe`関数か安全な複製で提供する。

### u44-sound

サウンドの基礎

- 対象機能: `InitSoundMem`、`AddSoundData`、`LoadSoundMem2`、`LoadSoundMemBase`、`LoadSoundMem`、`LoadSoundMemToBufNumSitei`など。全体は割り当て表の`u44-sound`を参照
- 原典: `DxSound.cpp`、`DxSoundConvert.cpp`、`Windows/DxSoundWin.cpp`
- 主なファイル: `crates/dxrust-core/src/sound/`、`crates/dxrust/src/sound/`
- 完了条件: WAVの読み込み、再生、停止、音量、パン、周波数、ループ、複製を、機器を使わずミキサーの出力標本で試験する。XAudio2へ出力する。CIに音声機器がない場合に備え、出力部をトレイトで分離する。機器がないときの`Error`を自動で試験し、実際に音が出ることの確認手順をPRに書く。リソースから読み込める。

### u45-sound-backend

出力方式の選択

- 対象機能: `SetNotSoundFlag`、`SetEnableSoundCaptureFlag`、`SetUseSoftwareMixingSoundFlag`、`SetEnableXAudioFlag`、`SetEnableWASAPIFlag`、`SetEnableMMEwaveOutFlag`など。全体は割り当て表の`u45-sound-backend`を参照
- 原典: `DxSound.cpp`、`Windows/DxSoundWin.cpp`
- 主なファイル: `crates/dxrust/src/sound/backend/`
- 完了条件: XAudio2に加えて、WASAPIの共有・排他、DirectSound、waveOutを選べる。出力機器がない場合に`Error`を返し、無音での続行を選べる。実機での確認手順をPRに書く。

### u46-sound-stream

ストリーム再生

- 対象機能: `AddStreamSoundMem`、`AddStreamSoundMemToMem`、`AddStreamSoundMemToFile`、`SetupStreamSoundMem`、`PlayStreamSoundMem`、`CheckStreamSoundMem`など。全体は割り当て表の`u46-sound-stream`を参照
- 原典: `DxSound.cpp`
- 主なファイル: `crates/dxrust/src/sound/stream.rs`
- 完了条件: ファイルとメモリからの逐次再生、連結、継ぎ目、位置の設定と取得を、出力標本の連続性で試験する。

### u47-sound-3d

3D音響・ピッチ・BEEP

- 対象機能: `Set3DReverbParamSoundMem`、`Set3DPresetReverbParamSoundMem`、`Set3DReverbParamSoundMemAll`、`Set3DPresetReverbParamSoundMemAll`、`Get3DReverbParamSoundMem`、`Get3DPresetReverbParamSoundMem`など。全体は割り当て表の`u47-sound-3d`を参照
- 原典: `DxSound.cpp`、`Windows/DxSoundWin.cpp`
- 主なファイル: `crates/dxrust-core/src/sound/`と`crates/dxrust/src/sound/`の`{spatial,reverb,pitch,beep}.rs`
- 完了条件: 距離減衰、左右の振り分け、ドップラー、残響の設定、音程と長さの変更を標本で試験する。

### u48-vorbis

OggコンテナとVorbis

- 対象機能: `GetOggCommentNum`、`GetOggComment`。全体は割り当て表の`u48-vorbis`を参照
- 原典: `DxUseCLibOgg.cpp`、`DxSound.cpp`
- 主なファイル: `crates/dxrust-codec/src/{ogg,vorbis}/`、`crates/dxrust/src/sound/ogg.rs`
- 完了条件: Vorbis I仕様に従うデコーダーを自作する。公式のテストストリームなど、配布条件を確認したデータで基準デコーダーの出力と照合する。合うデータがなければ、自作の素材を公式の符号化器で変換し、版と手順を記録する。チェーン、シーク、コメント、ループ情報に対応する。壊れた入力で異常終了しない。

### u49-os-audio

MP3などOSのコーデック

- 対象機能: `GetMP3TagInfo`。全体は割り当て表の`u49-os-audio`を参照
- 原典: `DxSoundConvert.cpp`、`DxSound.cpp`、`Windows/DxSoundConvertWin.cpp`
- 主なファイル: `crates/dxrust/src/sound/media_foundation.rs`
- 完了条件: Media FoundationでMP3、WMA、AACなどを、ACMでWAV内の圧縮形式を読む。MP3のタグ情報とジャケット画像を取得できる。タグの試験データは仕様から組み立てる。音声の試験データは、自作の波形をOSの符号化器で変換して作り、手順を記録する。復号結果は元の波形と、遅延と誤差の上限を先に決めて照合する。コーデックがない場合に`Error`を返す。

### u50-soft-sound

ソフトウェア制御サウンド

- 対象機能: `LoadSoundMemFromSoftSound`、`InitSoftSound`、`LoadSoftSound`、`LoadSoftSoundFromMemImage`、`MakeSoftSound`、`MakeSoftSound2Ch16Bit44KHz`など。全体は割り当て表の`u50-soft-sound`を参照
- 原典: `DxSound.cpp`
- 主なファイル: `crates/dxrust-core/src/sound/{soft_sound,player,fft,stretch,resample}.rs`、`crates/dxrust/src/sound/{soft_sound,soft_player}.rs`
- 完了条件: 標本の読み書き、保存、周波数解析、逐次供給の再生を試験する。FFTは既知の正弦波と、定義どおりのDFTの値で照合する。

### u51-music

MIDI再生

- 対象機能: `DeleteMusicMem`、`LoadMusicMem`、`LoadMusicMemByMemImage`、`PlayMusicMem`、`StopMusicMem`、`CheckMusicMem`など。全体は割り当て表の`u51-music`を参照
- 原典: `DxSound.cpp`、`Windows/DxSoundWin.cpp`
- 主なファイル: `crates/dxrust-core/src/midi/`、`crates/dxrust/src/music/`
- 完了条件: 標準MIDIファイルの解析と時刻計算を試験する。MIDIとして読めないファイルは、原典と同じく通常の音声として再生する。OSの音源で再生し、ループと音量に対応する。実機での確認手順をPRに書く。

### u52-movie

動画の再生

- 対象機能: `PlayMovie`、`GetMovieImageSize_File`、`GetMovieImageSize_Mem`、`OpenMovieToGraph`、`PlayMovieToGraph`、`PauseMovieToGraph`など。全体は割り当て表の`u52-movie`を参照
- 原典: `DxMovie.cpp`、`DxGraphics.cpp`、`Windows/DxMovieWin.cpp`
- 主なファイル: `crates/dxrust/src/movie/`
- 完了条件: Media Foundationで動画を画像として再生する。再生、一時停止、位置、速度、音量、フレーム取得を試験する。試験用の動画は、既知の色と時刻のフレームからOSの符号化器で作り、手順を記録する。

### u53-theora

Theoraデコーダー

- 対象機能: Theoraの映像の復号。公開関数は`u54-theora-movie`から使う
- 原典: `DxUseCLibOgg.cpp`、`Windows/DxUseCLibOggD3D11.cpp`
- 主なファイル: `crates/dxrust-codec/src/theora/`
- 完了条件: Theora仕様に従うデコーダーを自作し、配布条件を確認したデータで基準デコーダーの全画素と一致する。合うデータがなければ、`u48-vorbis`と同じ方法で用意する。壊れた入力で異常終了しない。

### u54-theora-movie

Ogg Theora動画の再生

- 対象機能: `u52-movie`の動画の関数を、Ogg Theoraにも対応させる
- 原典: `DxUseCLibOgg.cpp`、`Windows/DxUseCLibOggWin.cpp`、`DxMovie.cpp`
- 主なファイル: `crates/dxrust/src/movie/theora.rs`
- 完了条件: 音声との同期、シーク、右半分をαとして使う設定、YUV面の利用を試験する。

### u55-network

通信

- 対象機能: `ProcessNetMessage`、`GetHostIPbyName`、`GetHostIPbyName_IPv6`、`ConnectNetWork`、`ConnectNetWork_IPv6`、`ConnectNetWork_ASync`など。全体は割り当て表の`u55-network`を参照
- 原典: `DxNetwork.cpp`、`Windows/DxNetworkWin.cpp`
- 主なファイル: `crates/dxrust/src/network/`
- 完了条件: IPv4・IPv6のTCPとUDP、待ち受け、切断検出、受信バッファ、原典の独自プロトコルの有無を、ループバックで試験する。

### u56-async-load

非同期読み込み

- 対象機能: `SetUseASyncLoadFlag`、`GetUseASyncLoadFlag`、`CheckHandleASyncLoad`、`GetHandleASyncLoadResult`、`SetASyncLoadFinishDeleteFlag`、`SetASyncLoadFinishCallback`など。全体は割り当て表の`u56-async-load`を参照
- 原典: `DxASyncLoad.cpp`、`DxHandle.cpp`、`DxSystem.cpp`
- 主なファイル: `crates/dxrust/src/async_load/`、`crates/dxrust/src/loader.rs`、`crates/dxrust/src/graphics/graph_load.rs`、`crates/dxrust/src/model/load.rs`、`crates/dxrust/src/sound/prepare.rs`
- 完了条件: 原典が非同期に対応する全処理(ファイル読み込み、画像、ソフトウェア画像、マスク、フォントとフォントデータ、シェーダー、定数バッファ、シャドウマップ、音声、ソフトウェア制御サウンド、MIDI、動画、モデルとそのテクスチャの読み込み、物理演算の事前計算、通信の接続と送受信)を別スレッドで行える。完了確認、待機、失敗、途中での破棄、並列数を試験する。

### u57-model

モデルの基本構造とMV1

- 対象機能: `MV1LoadModel`、`MV1LoadModelFromMem`、`MV1DuplicateModel`、`MV1CreateCloneModel`、`MV1CreateSimpleModel`、`MV1DeleteModel`など。全体は割り当て表の`u57-model`を参照
- 原典: `DxModel.cpp`、`DxModelRead.cpp`、`DxModelFile.h`
- 主なファイル: `crates/dxrust-model/src/{model,mv1}/`、`crates/dxrust/src/model/mod.rs`
- 完了条件: `DxModelFile.h`の構造の定義から、実装の書き出し処理を使わずに組み立てたMV1を読める。保存した結果も、同じ定義と項目ごとに照合する。複製、作成、読み込み設定に対応する。壊れた索引と過大な個数を`Error`にする。

### u58-model-draw

モデルの描画と基本制御

- 対象機能: `MV1DrawModel`、`MV1DrawFrame`、`MV1DrawMesh`、`MV1DrawTriangleList`、`MV1DrawModelDebug`、`MV1SetUseOrigShader`など。全体は割り当て表の`u58-model-draw`を参照
- 原典: `DxModel.cpp`、`Windows/DxModelD3D11.cpp`、`Windows/DxModelWin.cpp`
- 主なファイル: `crates/dxrust/src/model/{draw,control}.rs`、`crates/dxrust/shaders/model.hlsl`
- 完了条件: 位置、回転、拡大、スキニング、半透明の順序、ライト、影、輪郭線を画素比較する。利用者シェーダーで描ける。原点から遠い座標でも、カメラからの相対位置が`f64`の精度で決まる。試験用のモデルは、頂点と行列が手計算できる大きさで組み立て、期待値は手計算と原典の式から求める。

### u59-model-frame

フレーム

- 対象機能: `MV1GetFrameNum`、`MV1SearchFrame`、`MV1SearchFrameChild`、`MV1GetFrameName`、`MV1GetFrameName2`、`MV1GetFrameParent`など。全体は割り当て表の`u59-model-frame`を参照
- 原典: `DxModel.cpp`
- 主なファイル: `crates/dxrust/src/model/frame.rs`
- 完了条件: 検索、親子関係、各種行列、利用者行列、表示、色と不透明度の倍率を試験する。試験用のモデルと期待値は`u58-model-draw`と同じ方法で用意する。

### u60-model-mesh

メッシュ

- 対象機能: `MV1GetMeshNum`、`MV1GetMeshMaterial`、`MV1GetMeshVertexNum`、`MV1GetMeshTriangleNum`、`MV1SetMeshVisible`、`MV1GetMeshVisible`など。全体は割り当て表の`u60-model-mesh`を参照
- 原典: `DxModel.cpp`
- 主なファイル: `crates/dxrust/src/model/mesh.rs`
- 完了条件: 表示、色と不透明度の倍率、ブレンド、カリング、範囲の取得を試験する。試験用のモデルと期待値は`u58-model-draw`と同じ方法で用意する。

### u61-model-animation

アニメーションとシェイプ

- 対象機能: `MV1SetUseShapeFlag`、`MV1AttachAnim`、`MV1DetachAnim`、`MV1SetAttachAnimTime`、`MV1GetAttachAnimTime`、`MV1GetAttachAnimTotalTime`など。全体は割り当て表の`u61-model-animation`を参照
- 原典: `DxModel.cpp`
- 主なファイル: `crates/dxrust-model/src/animation/`、`crates/dxrust/src/model/{animation,shape}.rs`
- 完了条件: 取り付け、合成率、別モデルの動作の利用、キー情報、シェイプを試験する。補間は式から求めた値と照合する。

### u62-model-material

マテリアルとテクスチャ

- 対象機能: `MV1GetMaterialNum`、`MV1GetMaterialName`、`MV1SetMaterialTypeAll`、`MV1SetMaterialType`、`MV1GetMaterialType`、`MV1SetMaterialTypeParamAll`など。全体は割り当て表の`u62-model-material`を参照
- 原典: `DxModel.cpp`、`Windows/DxModelD3D11.cpp`
- 主なファイル: `crates/dxrust/src/model/{material,texture}.rs`、`crates/dxrust/shaders/model_material.hlsl`
- 完了条件: 色、各種マップ、トゥーン、輪郭線、マテリアルの種類、テクスチャの差し替えと追加を試験する。試験用のモデルと期待値は`u58-model-draw`と同じ方法で用意する。

### u63-model-collision

モデルの衝突判定と参照用メッシュ

- 対象機能: `MV1GetTriangleListNum`、`MV1GetTriangleListVertexType`、`MV1GetTriangleListPolygonNum`、`MV1GetTriangleListVertexNum`、`MV1GetTriangleListLocalWorldMatrixNum`、`MV1GetTriangleListLocalWorldMatrix`など。全体は割り当て表の`u63-model-collision`を参照
- 原典: `DxModel.cpp`
- 主なファイル: `crates/dxrust-model/src/collision.rs`、`crates/dxrust/src/model/collision.rs`
- 完了条件: 線分、球、カプセル、三角形との判定を、全ポリゴンの総当たりの結果と照合する。動作後の更新を試験する。

### u64-loader-x

Xファイル

- 対象機能: `MV1SaveModelToXFile`。全体は割り当て表の`u64-loader-x`を参照
- 原典: `DxModelLoader0.cpp`、`DxModel.cpp`
- 主なファイル: `crates/dxrust-model/src/loader/x.rs`、`crates/dxrust-model/src/saver/x.rs`
- 完了条件: テキスト形式とバイナリ形式を読み、X形式で保存できる。形式の仕様から組み立てた試験データで構造と動作を照合する。

### u65-loader-mqo

MQOファイル

- 対象機能: `MV1LoadModel`のMQO形式への対応
- 原典: `DxModelLoader2.cpp`
- 主なファイル: `crates/dxrust-model/src/loader/mqo.rs`
- 完了条件: 面、材質、UV、鏡面、曲面の各指定を形式の仕様から組み立てた試験データで照合する。

### u66-loader-pmd

PMDとVMD

- 対象機能: `MV1LoadModel`のPMD形式とVMD形式への対応
- 原典: `DxModelLoader3.cpp`、`DxModelLoaderVMD.cpp`
- 主なファイル: `crates/dxrust-model/src/loader/{pmd,vmd,mmd_ik}.rs`
- 完了条件: ボーン、IK、表情、トゥーン、動作の補間を形式の仕様から組み立てた試験データで照合する。

### u67-loader-pmx

PMX

- 対象機能: `MV1LoadModel`のPMX形式への対応
- 原典: `DxModelLoader4.cpp`、`DxModelLoaderVMD.cpp`
- 主なファイル: `crates/dxrust-model/src/loader/pmx.rs`
- 完了条件: 2.0と、原典が扱う範囲の拡張について、各索引長、変形方式、モーフ、付与を形式の仕様から組み立てた試験データで照合する。

### u68-physics

モデルの物理演算

- 対象機能: `MV1SetLoadModelUsePhysicsMode`、`MV1SetLoadModelPhysicsWorldGravity`、`MV1GetLoadModelPhysicsWorldGravity`、`MV1SetLoadCalcPhysicsWorldGravity`、`MV1GetLoadCalcPhysicsWorldGravity`、`MV1SetLoadModelPhysicsCalcPrecision`など。全体は割り当て表の`u68-physics`を参照
- 原典: `DxUseCLibPhysics.cpp`、`DxModel.cpp`
- 主なファイル: `crates/dxrust-model/src/physics/`、`crates/dxrust-model/src/loader/mmd_physics.rs`、`crates/dxrust/src/model/physics.rs`
- 完了条件: 剛体、ばね付きの関節、衝突グループ、重力、実時間と事前計算の両方に対応する。落下、静止、関節の可動範囲を解析解と照合する。許容範囲は、時間刻みから見積もった値を実装前に決める。着手時に`rapier3d`の勧告を再確認する(未解決のため、自作にした)。

### u69-samples-docs

サンプルと文書の仕上げ

- 対象機能: 全機能のサンプル、文書、最終照合
- 原典: なし
- 主なファイル: `crates/dxrust/examples/`、`README.md`、`docs/`
- 完了条件: 画像、文字、入力、音、3D、モデルの各サンプルが動く。`missing_docs`の警告がない。割り当て表の全関数について、実装または不実装の理由を照合する。第三者表示が依存関係と一致する。

## ライセンス

### dxrustのライセンス

`MIT OR Apache-2.0`とします。

### DxLib本体

原典の`DxLib.txt`は、ソースコードの一部でも配布する場合に、著作権表示を添えることを求めています。
改変版や派生物を別のライセンスで配布してよいとは書かれていません。そのため、次のとおり進めます。

- 原典のコード、シェーダー、変換表を、写したり逐語的に訳したりしません。挙動、ファイル形式、計算式を読み取り、新しく書きます。
- 参考にしたことを示すため、DxLibの著作権表示を`THIRD_PARTY_NOTICES.md`に含めます。

### 原典の同梱ライブラリ

| ライブラリ | 原典での用途 | 条件 | dxrustでの扱い |
|---|---|---|---|
| libjpeg | JPEG | IJGライセンス | 使わない。`zune-jpeg`と`jpeg-encoder`を使う |
| libpng、zlib | PNG | 各ライブラリ独自の寛容な条件 | 使わない。`png`を使う |
| libtiff | TIFF | 寛容な独自の条件 | 使わない。公開仕様から書き、圧縮の展開に`weezl`、`flate2`、`fax`、`zune-jpeg`を使う |
| libogg、libvorbis、libtheora | 音声と動画 | 3条項BSD | 使わない。公開仕様からデコーダーを書く |
| Mersenne Twister | 乱数 | 3条項BSDに相当 | 公開された漸化式から書いた。表示は`THIRD_PARTY_NOTICES.md`にある |
| Bullet | 物理演算 | zlibライセンス | 使わない。自作する |
| DirectShow基底クラス | 動画 | Microsoftの著作権表示がある | 使わない。Media Foundationを使う |
| ASIO | 音声出力 | 下の説明を参照 | 保留 |
| Live2D、FBX SDK、Opus | 各形式 | ― | 対象外 |

### ASIOを実装しない理由

ASIO SDKは、GPLv3またはSteinberg独自の契約で提供されています([報道](https://heise.de/-10963451)、[Steinbergの説明](https://forums.steinberg.net/t/asio-sdk-proprietary-licensing-faq/1044024))。
どちらも`MIT OR Apache-2.0`での配布と両立しません。
原典はSDKを使わず、同じ内容の定義を自前で持っていますが、その定義の出典と利用条件が原典からは分かりません。
条件を満たせると確認できないため、`SetEnableASIOFlag`と`SetUseASIODriverIndex`は実装しません。

## 採用クレート

2026年12月23日に、crates.ioの登録情報、間接的な依存のライセンス、RustSecの勧告を確認しました。
「DL」は直近90日のダウンロード数です。依存関係は、最初に使う単位で追加します。

| クレート | 版 | ライセンス | 開発元 | DL | 最終公開 | 用途 |
|---|---|---|---|---:|---|---|
| `windows` | 0.101 | MIT OR Apache-2.0 | Microsoft | 1.46億 | 2026-11 | Win32、COM、Direct3D 11、Media Foundation |
| `windows-core` | 0.101 | MIT OR Apache-2.0 | Microsoft | 2.15億 | 2026-11 | COMのインターフェイスの実装。`windows`の一部で、下の個別の判断を参照 |
| `thiserror` | 2 | MIT OR Apache-2.0 | dtolnay | 6.96億 | 2026-12 | エラー型の導出 |
| `encoding_rs` | 0.8 | (Apache-2.0 OR MIT) AND BSD-3-Clause | hsivonen | 2.07億 | 2026-10 | Shift_JIS、GBK、Big5、UHCなど |
| `png` | 0.18 | MIT OR Apache-2.0 | image-rs | 1.60億 | 2026-02 | PNG |
| `zune-jpeg` | 0.5 | MIT OR Apache-2.0 OR Zlib | etemesi254 | 1.00億 | 2026-12 | JPEGの復号 |
| `jpeg-encoder` | 0.7 | (MIT OR Apache-2.0) AND IJG | vstroebel | 618万 | 2026-07 | JPEGの符号化。色差の間引きを指定できる |
| `weezl` | 0.2 | MIT OR Apache-2.0 | image-rs | 9805万 | 2026-05 | TIFFのLZW圧縮の展開 |
| `flate2` | 1 | MIT OR Apache-2.0 | rust-lang | 3.17億 | 2026-11 | TIFFとMQOZファイルのDeflate圧縮の展開 |
| `fax` | 0.3 | MIT | pdf-rs | 6116万 | 2026-07 | TIFFのファクス圧縮の展開。G3の展開と、G4の符号表を使う |

準備段階では、`bitflags`、`bytemuck`、`half`と、試験用の`proptest`、`tempfile`も選びましたが、標準ライブラリと小さな自作の処理で
足りたため、直接の依存には加えませんでした。

追加するときの決まりは次のとおりです。

- 公開から7日以上たった版のうち、最新のものを使います。間接的な依存にも適用し、`Cargo.lock`で版を固定します。乗っ取りなどの発覚を待つためです。
- 許可するライセンスを`deny.toml`に列挙しています。一覧にないものが必要になったら、条件を確認してから追加します。
- `BSD-3-Clause`、`IJG`、`MIT`単独、`Apache-2.0`単独のクレートは、dxrust自体の`MIT OR Apache-2.0`での配布を妨げません。利用者が守る表示を`THIRD_PARTY_NOTICES.md`に書きます。

### 個別の判断

- **windows-core**: `windows`が再公開しているクレートで、もともと間接的な依存に含まれます。動画のファイルをOSに渡すには、COMの`IStream`を実装する必要があり、そのための`#[implement]`マクロが展開するコードは、`::windows_core`という名前で参照します。このため、直接の依存に加えました。変換候補をTSFから受け取る処理でも使います。版は`windows`と揃えます。
- **encoding_rs**: 0.8.44を使います。間接的な依存は、同じ作者の`multiversion_no_op`(何もしない属性マクロ、43行)、`cfg-if`、`core_detect`、`rustversion`、`scopeguard`、`simdutf8`で、すべて`MIT OR Apache-2.0`です。`multiversion_no_op`は2026年7月の公開と新しいものの、作者が`encoding_rs`と同じで、内容も確認しました。`core_detect`は2021年から新しい版がありませんが、CPUの機能を調べるだけの小さなクレートで、勧告もないため許容します。`encoding_rs`はWebの規格に従うため、外字領域やBig5の拡張文字がWindowsと異なります。違いは`dxrust-core`で補い、Windowsの変換と全文字を比べて確かめます。
- **物理演算**: `rapier3d`は使わず、自作します。`u68-physics`の着手時(2026年12月25日)に確認した最新の0.36.1と`parry3d` 0.31.1でも、間接的な依存の`heapless` 0.8に、健全性の勧告が9件残っていました(RUSTSEC-2026-0574から0582)。0.8系には修正版がありません。`deny.toml`は、間接的な依存の健全性の勧告も失敗にします。また、間接的な依存が約45個増えるのに対し、MMDの形式に必要なのは、3種類の形と、ばねと可動範囲を持つ1種類の関節だけです。Bulletのコードは使っていません。
- **PNG**: `png` 0.18.1を使います。間接的な依存は`bitflags`、`crc32fast`、`fdeflate`、`flate2`、`miniz_oxide`、`simd-adler32`、`adler2`で、どれも広く使われています。`Cargo.lock`にある`zlib-rs`は`flate2`の任意の依存で、ビルドには使いません。`simd-adler32`だけがMIT単独で、ほかは`MIT OR Apache-2.0`を選べます。
- **JPEG**: `zune-jpeg`は0.5.17、依存する`zune-core`は0.5.5を、`Cargo.lock`で固定しています。より新しい版は、2026年12月23日に公開されたばかりのためです。0.5.17は、段階的な方式の巨大なJPEGで、大きさに比例した作業用のメモリ(上限の大きさで約4GB)を使い、確保に失敗すると異常終了します。公開から7日を過ぎたら、確保の失敗を扱うようになった版への更新を検討します。`jpeg-encoder`は0.7.1を使います。離散コサイン変換がIJGのコードを移植したもので、IJGライセンスの表示が必要です。
- **TIFF**: 準備段階で選んだ`tiff` 0.11.3は、試したところ、パレットの画像に対応せず、右端の余白を含むタイルのLZW圧縮を展開できず、使わない成分がある画像の差分を正しく戻せませんでした。どれも、原典がlibtiffかWICで読む画像なので採らず、ファイルの構造と色の変換を自作します。圧縮の展開には、`tiff`が使っているものと同じクレートを直接使います。`weezl`と`fax`は`unsafe`を使わず、間接的な依存もありません。G4の展開は、`fax`の処理では壊れたデータに長さの2乗の時間がかかるため、符号表だけを使って自作します。
- **Vorbis**: `lewton`は2021年から新しい版がなく、保守の条件を満たしません。`symphonia`はMPL-2.0で、条件が加わります。`vorbis_rs`はC言語のライブラリを含み、利用実績も少なめです。いずれも採らず、公開仕様から自作します。
- **Theora**: 実用になるRustのクレートがないため、公開仕様から自作します。
- **MP3など**: OSのMedia FoundationとACMを使い、クレートを追加しません。
- **GIFなど**: 原典はWICで読めます。dxrustも、自前で読めない形式と機能をWICに渡します。
- **数学**: 行ベクトル規約と原典の行列配置に合わせるため、自作します。
- **乱数**: 原典の初期化方法が標準のMT19937と異なり、既存のクレートでは同じ乱数列にならないため、自作します。
- **BMP、TGA、DDS、WAV、FFT**: 原典の仕様が小さく、色形式やループ情報を保つ必要があるため、自作します。
