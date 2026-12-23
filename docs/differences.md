# DxLibとの違い

DxLibと意図的に変えた点を、理由とともに記録します。各作業単位は、違いを増やしたときにこの文書へ追記します。

## 全体の方針

全単位に共通する点です。個別の機能の違いは、下の各節にあります。

| DxLib | dxrust | 理由 |
|---|---|---|
| 失敗を-1などの値で返す | `Result`と具体的なエラー型で返す | 失敗の見落としを防ぎ、原因を区別するため |
| 整数のハンドルを`Delete…`で解放する | 資源ごとの型を持ち、`Drop`で解放する | 種類の取り違え、二重解放、解放漏れを防ぐため |
| 初期化前だけ有効な設定も、いつでも呼べる | 初期化前の設定はビルダーで受け取る | 効果のない呼び出しをコンパイル時に防ぐため |
| 作成時の設定を大域変数で切り替える | 作成する関数にオプションを渡す | 設定の戻し忘れが、ほかの処理に影響しないようにするため |
| 整数の定数とフラグ | `enum`とフラグ型 | 無効な値を渡せないようにするため |
| `…WithStrLen`と`…NString…` | `&str`とスライス | 長さを型が持つため |
| `printf`形式の書式文字列 | `format_args!` | 引数の型の不一致をコンパイル時に防ぐため |

## 初期化とメインループ

| DxLib | dxrust | 理由 |
|---|---|---|
| 初期化済みで`DxLib_Init`を呼ぶと、何もせず成功を返す | `Error::AlreadyInitialized`を返す | 設定が反映されないことに気付けるようにするため |
| `GetLastErrorCode`と`GetLastErrorMessage` | 失敗した関数が返す`Error`から得る | 直前のエラーを大域変数に残すと、別の失敗で上書きされるため |
| `ProcessMessage`は続行なら0、終了なら-1を返す | `process_message`は`Ok(true)`か`Ok(false)`を返し、OSの失敗は`Err`で返す | 終了と失敗を区別するため |
| 終了時に`PostQuitMessage`を呼ぶのが既定 | 既定では呼ばない。`end_post_quit_message_flag`で変えられる | キューに残った終了が、次に初期化した`Dx`やメッセージボックスを終わらせるため |
| 閉じるボタンを押すと、すぐにウィンドウを破棄する | すぐに隠し、`Dx`の終了時に破棄する。それまでは`screen_flip`なども成功する | ループを抜けるまでの描画が、破棄されたウィンドウを参照しないようにするため |
| `GetWindowCloseFlag`は、終了関数の内部などで立つ値を返す | メインループの終了が決まると`true`を返す | 原典では、通常の利用者が`TRUE`を観測できないため。原典のヘッダーの説明に合わせた |
| クラス名の既定値は、タイトルを設定していればタイトルと同じ | 常に`dxrust` | クラス名の長さの制限を、タイトルに及ぼさないため |
| 24ビットカラーのデスクトップでは初期化に失敗する | 確認しない | 対象のWindowsでは、Direct3D 11がデスクトップの色数の影響を受けないため |

## 画面

| DxLib | dxrust | 理由 |
|---|---|---|
| `SetGraphMode`で色のビット数とリフレッシュレートも指定する | 大きさだけを指定する | Direct3D 11の画面は常に各色8ビットのため。リフレッシュレートは、専有フルスクリーンを扱う`u16-display`で指定する |
| `SetGraphMode`と`ChangeWindowMode`の後は、読み込んだ画像などが使えなくなる | そのまま使える | 作り直すのは画面だけのため |
| ウィンドウの大きさやモードを変えると、プライマリか指定したディスプレイの中央に置く | ウィンドウがあるディスプレイの中央に置く | 利用者が別のディスプレイに移したウィンドウを、元のディスプレイに戻さないため |
| クライアント領域がディスプレイの左や上にはみ出すときだけ、位置を直す | 右や下だけにはみ出すときも、収まる位置に動かす | ディスプレイに収まる大きさなら、画面全体が見えるようにするため |
| 最小化中に大きさを変えると、元に戻したときに大きさを合わせ直す | 変えた時点で、元に戻したときの位置と大きさを設定する | 設定の失敗を、変更した関数から返せるようにするため |
| 初期化直後の描画先は表画面 | 裏画面だけに描き、`screen_flip`で表示する | ちらつきのない書き方を既定にするため。表画面への描画は`u24-render-target`で扱う |
| `ClearDrawScreen`の矩形を、Direct3D 11版は無視する | `clear_draw_screen_rect`は矩形の内側だけを塗る | ヘッダーに書かれた機能を、描画方式によらず提供するため |
| 矩形の左か上が負なら、全体を消す | 画面の内側にある部分だけを塗る | 画面の端にかかる矩形で、意図しない範囲が消えるのを防ぐため |
| 背景色に範囲外の値も渡せる | 各成分を`u8`で受け取る | 無効な値を渡せないようにするため |
| `WaitVSync`は負の値も受け取る | 回数を`u32`で受け取る | 同上 |
| 描画を使わない設定で描画の関数を呼ぶと、関数によって成功か-1を返す | どれも`GraphicsError::Disabled`を返す | 設定の間違いに気付けるようにするため |
| デバイスが失われると、`ScreenFlip`が復旧を試みて成功を返す | `GraphicsError::DeviceLost`を返す | 復旧は`u43-device-interop`で実装する |

## ウィンドウの基本操作

| DxLib | dxrust | 理由 |
|---|---|---|
| `SetWindowStyleMode`に0から11の番号を渡す | 8種類の`WindowStyleMode`から選ぶ | 見た目と動作が同じ番号(0と6と9、1と2、7と10)をまとめるため |
| `GetWindowSizeChangeEnableFlag`で、2つの設定を一度に得る | 設定は`set_window_size_change_enable_flag`で一度に行い、取得は`window_size_change_enable_flag`と`window_fit_screen_flag`に分ける | 出力引数を使わないため |
| `SetWindowSizeExtendRate`の比率が0以下なら1にし、縦が0以下なら横と同じにする | 正の有限値でなければ`Error`を返す | 間違った値が、別の意味で受け取られるのを防ぐため |
| `SetWindowMaxSize`と`SetWindowMinSize`は、どの値も受け取る | 1以上16384以下でなければ`Error`を返す | 同上 |
| `SetWindowMaxSize`が`SetWindowMinSize`より小さいと、枠をつかんだときに処理が終わらなくなる | 最大の大きさを優先する | 応答しなくなるのを防ぐため |
| OSがウィンドウの大きさを変えると、比率どおりの大きさに戻す。最大化したときは、比率に合わせて大きさを少し変える | 変えずに、画面の縦横比を保って中央に表示する。`window_size_extend_rate`は、表示している比率を返す | ディスプレイの端への吸着など、OSの操作をそのまま使えるようにするため |
| 枠をつかんでいる途中で、比率の設定を変える | 操作を終えたときに変える | Escキーで取り消したときに、元の比率が残るようにするため |
| `SetWindowZOrder`は、最大化を解除して位置を直す | 奥行きだけを変える | 関係のない状態を変えないため |
| `SetWindowZOrder`の設定は、その後に様式や大きさを変えるたびに反映し直す(手前に出す、一番奥に戻すなど) | 呼んだときと、フルスクリーンから戻したときに反映する | ほかの設定を変えたときに、奥行きが変わるのを防ぐため |
| `DX_WIN_ZTYPE_BOTTOM`でもアクティブにできる | アクティブにしない | アクティブにすると、OSが手前に出すため |
| フルスクリーンでは、アクティブな間、最前面に固定する | 固定しない | アクティブなウィンドウは固定しなくても手前に表示され、アクティブ状態に合わせて切り替える必要がないため |
| `SetWindowMinimizeFlag`は、前に設定した値と同じなら何もしない | 実際の状態と比べる | 利用者がボタンで最小化や解除をした後も、設定が効くようにするため |
| 隠しているウィンドウを最小化や最大化すると、表示される | 次に表示するときに反映する | `set_window_visible_flag(false)`の設定を守るため |
| `SetWindowPosition`は、最小化中は効果がない | 元に戻したときの位置を変える | 設定が失われるのを防ぐため |
| `SetWindowStyleMode`は、今と同じ番号でも中央に置き直す | 何もしない | 変更がないときに、利用者が動かしたウィンドウを戻さないため |
| 最大化中の`SetUseBorderlessWindowFlag`と、画面を合わせない設定での`SetWindowSize`は、最大化したままにする | 最大化を解除する。様式が`StartMaximized`のときは最大化したままにする | 大きさと位置を変えるほかの関数と揃え、設定した値がすぐに分かるようにするため |
| 枠やタイトルバーをつかんでいる間と、ウィンドウのメニューを開いている間は、非アクティブとして扱い、コールバックも呼ぶ | アクティブのままにする | `window_active_flag`を、OSのアクティブ状態と一致させるため |
| `SetSysCommandOffFlag`でフックを使うDLLのパスを渡す | 渡さない | 原典でも使われていないため |
| `SetSysCommandOffFlag`は、記録したアクティブ状態が`TRUE`の間、キー操作を止める | ウィンドウが実際に前面にある間だけ止める | 隠したまま起動したときなどに、ほかのアプリの操作を止めないため |
| `SetSysCommandOffFlag`は、有効な間、左のAltキーを離した通知も止める | 止めない | ほかのアプリで、Altキーが押されたままになるのを防ぐため |
| `SetSysCommandOffFlag`を一度使うと、キーのフックが終了まで残る | 無効にすると外す | フックは、すべてのアプリのキー入力を遅らせるため |
| `SetActiveStateChangeCallBackFunction`は、アプリの切り替えの通知(`WM_ACTIVATEAPP`)による変化では呼ばれない | アクティブ状態が変わると必ず呼ぶ | `window_active_flag`の値と食い違わないようにするため |
| `SetActiveStateChangeCallBackFunction`は、`UserData`のポインターを渡す。初期化前にも設定できる | クロージャを渡す。初期化後に設定する | 必要な値はクロージャが持てるため。初期化中は`Dx`がまだないため |
| `GetDefaultState`は、起動したときの値を返す | `default_state`は、呼んだときの値を返す | 初期化前にも使え、設定の変更が反映されるようにするため |
| `GetWindowEdgeWidth`は、フルスクリーンでは直前のウィンドウモードの値、境界なし表示では枠があるときの値を返す | どちらも0を返す | 今のウィンドウの値を返すため |
| 境界なし表示で最大化すると、枠の幅だけディスプレイの外にはみ出す | タスクバーを除いた範囲に収める | 画面の端が見えなくなるのを防ぐため |
| `SetWindowIconID`と`SetWindowIconHandle`は、失敗しても成功を返す | `Error`を返す | リソースの番号の間違いに気付けるようにするため |
| 使わない機能の関数を、ウィンドウを使わない設定で呼んでも成功する | `WindowError::Disabled`を返す | 効果がないことに気付けるようにするため |

## グラフィックスデバイス

| DxLib | dxrust | 理由 |
|---|---|---|
| Direct3D 11を使えないと、Direct3D 9、ソフトウェア描画の順に切り替える | アダプターを指定していなければWARPに切り替え、`direct3d11_warp_driver`で確認できる | 対象をDirect3D 11に限るため、代わりにDirect3D 11のソフトウェア描画を使う |
| ディスプレイにつながっていないアダプターは指定できない。番号では失敗し、LUIDでは指定が無視される | どちらでも指定できる | 複数のGPUを持つPCでは、描画用のGPUにディスプレイがつながっていないことがあるため |
| アダプターを指定すると、表示するディスプレイも変わる | 変わらない | 描画に使うGPUと表示位置は、独立して選べるため。ディスプレイの指定は`u16-display`で扱う |
| WARPとアダプターの両方を指定すると、WARPを使う | `Error`を返す | 片方の指定が無視されるのを防ぐため |
| `GetUseDirect3D11AdapterLUID`は、指定していなければ0を返す | 実際に使っているアダプターの値を返す | 自動で選んだ場合も分かるようにするため |
| デバイスをシングルスレッド専用で作る | 専用にしない | 参照数の操作が別のスレッドで起きても安全にするため |

## Rustの標準機能に任せるもの

次の関数に当たるものは作りません。

| DxLib | 代わりに使うもの |
|---|---|
| `strcpyDx`、`sprintfDx`、`atoiDx`など、`DxBaseFunc.cpp`の文字列関数 | `str`、`String`、`format!`、`str::parse` |
| `GetCharBytes`、`MultiByteCharCheck`、`SetUseCharCodeFormat`、`GetUseCharCodeFormat`、`Get_wchar_t_CharCodeFormat`、`SetUseCharSet` | APIの文字列は常にUTF-8の`str`とする。ほかの文字コードは変換関数で扱う |
| `DxAlloc`、`DxFree`、`DxDumpAlloc`など、`DxMemory.cpp`の関数 | Rustの所有権とグローバルアロケーター |
| `SleepThread` | `std::thread::sleep` |
| `DxLib_GlobalStructInitialize` | 大域変数を公開しないため、不要 |
| `SetMultiThreadFlag` | スレッドの安全性は`Send`と`Sync`で表す |
| `SetUseFPUPreserveFlag` | 浮動小数点の精度を変更しないため、不要 |

## 使う技術の違い

| 機能 | DxLib | dxrust | 理由 |
|---|---|---|---|
| 描画 | Direct3D 11、Direct3D 9、ソフトウェア描画 | Direct3D 11。GPUがない環境ではWARP | プロジェクトの対象範囲に従うため |
| 動画とMP3 | Media Foundation、DirectShow、ACM | Media FoundationとACM | DirectShowは旧式で、同じ形式をMedia Foundationで扱えるため |
| 画像の読み込み | 最初にWICを試し、次に組み込みの処理で読む | 組み込みの処理で読み、対応しない形式だけWICで読む | 環境によって結果が変わるのを防ぐため |
| シェーダーの定数 | レジスタ定数(`SetVSConstF`など、Direct3D 9だけで有効)と定数バッファ | 定数バッファ | Direct3D 11にレジスタ定数がないため |
| 物理演算 | Bullet | rapier3d(予定。`u68-physics`で再判断する) | RustのクレートでC++への依存を避けるため。計算結果は完全には一致しない |

## 実装しないもの

全関数の区分は[api-inventory.csv](api-inventory.csv)にあります。

- Direct3D 9、Live2D、FBX、Opus、HTTP、AndroidとiOSの専用機能: プロジェクトの対象外。`URLConvert`など、原典がHTTPと同じ箇所で「使用不可」としている関数を含む
- Direct3D 9とソフトウェア描画だけに効果がある設定(`SetUse3DFlag`、`SetUseNormalDrawShader`、`SetUsePlatformTextureFormat`、`SetZBufferSize`など): 描画をDirect3D 11に限るため
- `SetAeroDisableFlag`: Windows 8以降では効果がないため
- `SetWindowDrawRect`、`GetCreateGraphColorData`、`SetBasicBlendFlag`、`SetUseBasicGraphDraw3DDeviceMethodFlag`、`SetUseVramFlag`、`GetUseVramFlag`、`SetUseSystemMemGraphCreateFlag`、`GetUseSystemMemGraphCreateFlag`: 原典でも効果がないため
- 画像のパレット操作(`SetGraphPalette`など): 原典ではソフトウェア描画の画像だけで使えるため。基本イメージとソフトウェア画像のパレット操作は実装する
- ASIO: ライセンスの条件を満たせると確認できないため。詳細は[ロードマップ](roadmap.md#asioを実装しない理由)を参照
