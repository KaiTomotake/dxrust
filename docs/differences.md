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
| `SetGraphMode`で色のビット数とリフレッシュレートも指定する | 大きさだけを指定する | Direct3D 11の画面は常に各色8ビットのため。リフレッシュレートは、使うときだけ`full_screen_refresh_rate`で指定する |
| `SetGraphMode`と`ChangeWindowMode`の後は、読み込んだ画像などが使えなくなる | そのまま使える | 作り直すのは画面だけのため |
| ウィンドウの大きさやモードを変えると、プライマリか、`SetUseDisplayIndex`で指定したディスプレイの中央に置く | ウィンドウがあるディスプレイの中央に置く。`set_use_display_index`は、呼んだときにウィンドウを移す | 利用者が別のディスプレイに移したウィンドウを、元のディスプレイに戻さないため |
| クライアント領域がディスプレイの左や上にはみ出すときだけ、位置を直す | 右や下だけにはみ出すときも、収まる位置に動かす | ディスプレイに収まる大きさなら、画面全体が見えるようにするため |
| 最小化中に大きさを変えると、元に戻したときに大きさを合わせ直す | 変えた時点で、元に戻したときの位置と大きさを設定する | 設定の失敗を、変更した関数から返せるようにするため |
| 初期化直後の描画先は表画面 | 裏画面。`screen_flip`で表示する。表画面に描くときは、`DrawScreen::Front`を`set_draw_screen`に渡す | ちらつきのない書き方を既定にするため |
| `ClearDrawScreen`の矩形を、Direct3D 11版は無視する | `clear_draw_screen_rect`は矩形の内側だけを塗る | ヘッダーに書かれた機能を、描画方式によらず提供するため |
| 矩形の左か上が負なら、全体を消す | 画面の内側にある部分だけを塗る | 画面の端にかかる矩形で、意図しない範囲が消えるのを防ぐため |
| 背景色に範囲外の値も渡せる | 各成分を`u8`で受け取る | 無効な値を渡せないようにするため |
| `WaitVSync`は負の値も受け取る | 回数を`u32`で受け取る | 同上 |
| 描画を使わない設定で描画の関数を呼ぶと、関数によって成功か-1を返す | どれも`GraphicsError::Disabled`を返す | 設定の間違いに気付けるようにするため |
| デバイスが失われると、`ScreenFlip`が復旧を試みて成功を返す | `GraphicsError::DeviceLost`を返す | 復旧は`u43-device-interop`で実装する |

## 画面モードとディスプレイ

| DxLib | dxrust | 理由 |
|---|---|---|
| Direct3D 11版では、DXGIの専有フルスクリーンで画面モードを変える | `ChangeDisplaySettingsExW`の一時的な変更で画面モードを変え、ディスプレイを覆うウィンドウで表示する | WARPやどの`SwapEffect`でも同じ手順で動かし、解放の順序によらず元の画面モードに戻すため |
| `SetGraphMode`のリフレッシュレートは、省略しても0でも60になる | 指定しなければ、変える前と同じ値、次に高い値を優先する | 60Hz以外のディスプレイで、値を変えないようにするため |
| `DX_FSRESOLUTIONMODE_MAXIMUM`では、最初のディスプレイの画面モードの数だけ、使用するディスプレイの画面モードを調べる | 使用するディスプレイの画面モードをすべて調べる | ディスプレイごとに画面モードの数が異なるため |
| `SetFullScreenScalingMode`の`FitScaling` | 設けない | Direct3D 11版では使われないため |
| `SetEmulation320x240`を設定した後は、`SetGraphMode`の大きさを無視する | 初期化前の`graph_mode`は無視し、初期化後の`set_graph_mode`は320×240以外を`Error`にする | 反映されないことに気付けるようにするため |
| `SetEmulation320x240`は、先に呼んだ`SetFullScreenScalingMode`の設定を上書きする | ビルダーで設定した方法を優先する | 設定の順序で結果が変わらないようにするため |
| `SetEmulation320x240`のウィンドウモードでは画面を2倍で表示するが、`GetMousePoint`と`SetMousePoint`はそれを考慮しない | 表示に合わせて座標を変換する | 見えている位置と座標を一致させるため |
| `SetEmulation320x240`のウィンドウモードでは、`SetGraphDisplayArea`を無視する | どちらも反映する | 組み合わせによって、設定が無視されないようにするため |
| `SetGraphDisplayArea`の範囲が空なら、設定を無効にして-1を返す。画面と重ならないと、`ScreenFlip`が失敗する | どちらも、初期化か`set_graph_mode`で`Error`にする | 表示できない設定に、早く気付けるようにするため |
| `SetGraphDisplayArea`を設定しても、マウスの座標は画面の全体を表示しているものとして計算する | 表示している範囲に合わせて計算する | 見えている位置と座標を一致させるため |
| 拡大すると、`SetGraphDisplayArea`の範囲の外の画素が、境界の色に混ざる | 混ざらない | 範囲の中だけを表示するため |
| `SetUserScreenImage`でメモリのアドレスと形式を設定し、`ScreenFlip`で表示する | `screen_flip_user_screen_image`に基本イメージを渡す。形式と、初期化前に設定する制限はない | 無効になったメモリを参照しないようにするため |
| `SetUserScreenImage`の`R5G6B5`と`X8R8G8B8`では、描画の関数がそのメモリに描く | 描画の関数は、常に描画画面に描く | ソフトウェア描画を実装しないため |
| `SetChangeScreenModeGraphicsSystemResetFlag` | 設けない | 画面を変えても、画像などのハンドルと描画の設定が常に残るため |
| `GetScreenBitDepth`と`GetColorBitDepth`は、`SetGraphMode`で設定した値(既定値は16)を返す | `color_bit_depth`は常に32を返す | 画面の形式が、常に32ビットのため |
| `GetVideoMemorySize`は、`int`で表せない大きさを最大値にする | `video_memory_size`が、`u64`で`GetVideoMemorySizeEx`の値も含めて返す | 2GB以上の大きさを表すため |
| `GetRefreshRate`は、20未満なら-1を返す | OSが値を持たないことを表す0と1だけを`None`にする | 実際の値を返すため |
| 調べたディスプレイの情報を、画面モードを変えるか終了するまで使い続ける | 呼ばれるたびに調べる | 実行中の接続と設定の変更を反映するため |
| `GetDisplayModeNum`と`GetDisplayMode`で、画面モードを1つずつ得る | `display_modes`が一覧を返す | 数と内容を、同じ時点の情報にするため |
| `SetFullScreenResolutionMode`は、画面モードを変えられなくても成功を返す | `set_full_screen_resolution_mode`は`WindowError::ChangeDisplayMode`を返し、元の設定に戻す | 失敗に気付けるようにするため |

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
| `SetSysCommandOffFlag`は、有効な間、止めるキーと左のAltキーを離した通知も止める | 離した通知は止めない | 途中で前面のウィンドウが変わったときに、キーが押されたままになるのを防ぐため |
| `SetSysCommandOffFlag`を一度使うと、キーのフックが終了まで残る | 無効にすると外す | フックは、すべてのアプリのキー入力を遅らせるため |
| `SetActiveStateChangeCallBackFunction`は、アプリの切り替えの通知(`WM_ACTIVATEAPP`)による変化では呼ばれない | アクティブ状態が変わると必ず呼ぶ | `window_active_flag`の値と食い違わないようにするため |
| `SetActiveStateChangeCallBackFunction`は、`UserData`のポインターを渡す。初期化前にも設定できる | クロージャを渡す。初期化後に設定する | 必要な値はクロージャが持てるため。初期化中は`Dx`がまだないため |
| `GetDefaultState`は、起動したときの値を返す | `default_state`は、呼んだときの値を返す | 初期化前にも使え、設定の変更が反映されるようにするため |
| `GetWindowEdgeWidth`は、フルスクリーンでは直前のウィンドウモードの値、境界なし表示では枠があるときの値を返す | どちらも0を返す | 今のウィンドウの値を返すため |
| 境界なし表示で最大化すると、枠の幅だけディスプレイの外にはみ出す | タスクバーを除いた範囲に収める | 画面の端が見えなくなるのを防ぐため |
| `SetWindowIconID`と`SetWindowIconHandle`は、失敗しても成功を返す | `Error`を返す | リソースの番号の間違いに気付けるようにするため |
| 使わない機能の関数を、ウィンドウを使わない設定で呼んでも成功する | `WindowError::Disabled`を返す | 効果がないことに気付けるようにするため |

## キーボード・マウス・タッチ

### 全体

| DxLib | dxrust | 理由 |
|---|---|---|
| `CheckHitKey`などを呼ぶと、その中でメッセージを処理し、キーの状態を取得し直す | 状態は`process_message`の終わりに1回だけ取得する。ほかの関数はその値を返す | 1フレームの途中で状態が変わったり、入力を調べる関数の中でコールバックが呼ばれたりするのを防ぐため |
| 標準の機能で取得する間は、非アクティブになる前に押していたキーやボタンが、押されたまま残ることがある | 非アクティブの間は、すべて離されているものとする | 離した通知が、ほかのアプリに届くため |
| `SetNotInputFlag`を設定しても、キーの関数を1回呼ぶと入力の準備が行われ、その後は取得できる | キー、ボタン、ホイール、位置、履歴、タッチの取得が、どれも`InputError::Disabled`を返す | 設定が効くようにし、使えない範囲を明確にするため |
| `ReSetupInputSystem`は、標準の機能で取得したホイールの回転量を残す | 状態と履歴とともに消す | 準備し直した後に、前の入力が残らないようにするため |

### キーボード

| DxLib | dxrust | 理由 |
|---|---|---|
| キーは`KEY_INPUT_…`の整数で、配列の範囲外の値も渡せる | `KeyInput`から選ぶ。`KEY_INPUT_…`に定義がない、DirectInputの番号0x29のキーも、`Grave`で選べる | 範囲外のメモリを読まないようにするため |
| `GetHitKeyStateAll`は256要素の配列、`GetHitKeyStateAllEx`は利用者が用意した配列に書く | `HitKeys`を返す。回数は`HitKeyCounts`が持つ | キーの番号を添字にせずに済むため |
| `ConvertKeyCodeToVirtualKey`と`ConvertVirtualKeyToKeyCode`は、対応するキーがないと0xffffなどを返す | `KeyInput::virtual_key`と`KeyInput::from_virtual_key`にする。対応するキーがなければ`None`を返す | 特別な整数を使わないため |
| `CheckHitKeyAll`は、押されているキーの番号を返す。ボタンのときは-1で、エラーと区別できない | `HitInput`で、キーとボタンのどちらかを返す | 種類とエラーを区別できるようにするため |
| `CheckHitKeyAll`は、`GetMousePoint`の値とクライアント領域の大きさを比べて、カーソルが中にあるかを調べる | 画面座標で、クライアント領域の中にあるかを調べる | 原典では、拡大したウィンドウの外側や、右端と下端の1画素外も中とみなされるため |
| `WaitKey`は、終了が決まると0などを返す | `None`を返す。ウィンドウを使わない設定では`Error`を返す | 入力と区別し、入力がないまま待ち続けるのを防ぐため |

### マウス

| DxLib | dxrust | 理由 |
|---|---|---|
| `GetMousePoint`は、拡大率で割った座標を0に向かって切り捨てる | 小さい方に切り捨てる | 画面のすぐ左や上にあるカーソルが、画面の端にあるように見えるのを防ぐため |
| 最小化している間やロック画面では、`GetMousePoint`が意味のない位置を返す | 最後に得た位置を返す | 急に離れた位置へ動いたように見えるのを防ぐため |
| `SetMousePoint`は、ウィンドウモードで画面の幅と高さまでを受け取り、右端と下端では画面の外に出る。フルスクリーンでは制限しない | どちらのモードでも、画面の中の最も近い位置にする | カーソルを画面の中に保つため |
| 画面を拡大しているときに`SetMousePoint`で動かし、`GetMousePoint`で調べると、1小さくなることがある | 同じ値になる | 設定した位置をそのまま取得できるようにするため |
| ウィンドウモードとフルスクリーンを切り替えると、`SetMouseDispFlag`の設定を上書きする | 設定した後は、どちらのモードでもその設定に従う | 利用者の設定を守るため |
| `ShowCursor`の表示カウンターを増減して、カーソルを隠す | クライアント領域の上にあるときだけ、カーソルの形を「なし」にする | ウィンドウの枠や、ほかのウィンドウの上でも隠れるのを防ぐため |
| `SetValidMousePointerWindowOutClientAreaMoveFlag`は、仮想の全画面(`DX_FSRESOLUTIONMODE_BORDERLESS_WINDOW`)以外のフルスクリーンでは効果がない | フルスクリーンでも、カーソルをそのディスプレイに閉じ込める | どの方法のフルスクリーンも、ディスプレイを覆うウィンドウで表示するため |
| 閉じ込めた後にウィンドウを動かしても、範囲は変わらない。ほかのアプリが設定した制限も解除する | ウィンドウに合わせて動かす。解除するのは、自分が設定した制限だけ | 範囲がウィンドウからずれるのを防ぎ、ほかのアプリの動作を変えないため |
| DirectInputのホイールは、逆に回しても、それまでの回転量に加える | 標準の機能と同じく、数え直す | どちらを使っても同じ結果にするため |
| DirectInputのホイールは、`GetMouseInput`などを呼ぶたびに取得する | `process_message`で取得する | 状態の取得を1か所にまとめるため |
| `GetMouseInputLog2`は、対になる操作の位置が分からないとき、(-100, -100)を返す | 位置を`None`にする | 実際の位置と区別するため |
| `GetMouseInputLog2`は、呼ばれたときに、届かなかった操作を状態から補う。その後に本来の通知が届くと、同じ操作が2回記録されることがある | `process_message`で、メッセージと同じ順に変わるOSのボタンの状態から補う。非アクティブの間は、`Always`のDirectInputでボタンを取得できても、押したことを補わない。本来の通知が後から届いたときは、補った記録の位置を直す | 押した記録と離した記録が、必ず交互に並ぶようにするため |
| 最小化している間に届いたマウスのボタンのメッセージも記録する | 記録しない | 画面を表示しておらず、位置が決まらないため |

`SetMouseDispIgnoreMenuFlag`は、メニューの表示に合わせてカーソルを表示する機能の設定なので、`u14-window-ui`で作ります。

### タッチ

| DxLib | dxrust | 理由 |
|---|---|---|
| 1回に記録できる点は16個で、超えると範囲外のメモリに書く | 数の制限はない | 安全のため |
| 状態の履歴が空のときは、触れている点をすべて「触れ始めた」と記録し、離れた点を記録しない | 履歴を取り出したかに関係なく、前の状態と比べる | 履歴を毎フレーム取り出しても、正しく記録されるようにするため |
| 情報がない履歴を取得すると、時刻が0で点がない値や、-1を返す | `None`か空の`Vec`を返す | 本物の記録と区別するため |
| 時刻はマイクロ秒の整数 | `Duration` | 単位の間違いを防ぐため |
| 点の情報に、装置の番号、筆圧、向き、傾き、道具の種類がある | 番号と位置だけを持つ | Windowsでは、装置の番号は常に0で、ほかの値は設定されないため |
| 最小化している間も位置を計算する | すべての点が離されたものとする | 画面を表示しておらず、位置が決まらないため |

### DirectInput

| DxLib | dxrust | 理由 |
|---|---|---|
| `SetUseDirectInputFlag`を呼ばなくても、初期化のときに、キーボードとマウスの装置を準備する | 使う設定のときだけ準備する | 使わない装置の失敗や負荷を避けるため |
| 装置を準備できなくても続け、標準の機能を使う | `Error`を返す | 設定した機能が働いていないことに気付けるようにするため |
| `SetKeyExclusiveCooperativeLevelFlag`は、初期化後にも変えられる。ほかのアプリが使えないようにできなければ、共有して使う | 初期化前に設定する。できなければ`Error`を返す | 同上。DxLibでも初期化前に呼ぶ関数とされているため |
| `SetUseDirectInputFlag`を`FALSE`にすると、ジョイパッドにもDirectInputを使わない | キーボードとマウスだけに効果がある | ジョイパッドの設定は`u18-joypad`で決めるため |
| 右Shiftキーは、DirectInputの状態を使わず、OSの状態で置き換える | どちらかで押されていれば、押されているものとする | 非アクティブの間は、OSの状態から取得できないため |
| 占有する設定で前面にない間など、状態を取得できないときは、キーが前の状態のまま残る | すべて離されているものとする | 押されたまま残るのを防ぐため |
| 状態の取得に失敗しても、分からない | 前面にない間など、後で取得できる失敗のほかは、`process_message`が`Error`を返す | 入力が止まった原因が分かるようにするため |
| `SetDirectInputMouseMode`が0のとき、非アクティブの間に回したホイールも、アクティブに戻ると加わる | 加えない | アクティブな間だけ使う設定のため |

## グラフィックスデバイス

| DxLib | dxrust | 理由 |
|---|---|---|
| Direct3D 11を使えないと、Direct3D 9、ソフトウェア描画の順に切り替える | アダプターを指定していなければWARPに切り替え、`direct3d11_warp_driver`で確認できる | 対象をDirect3D 11に限るため、代わりにDirect3D 11のソフトウェア描画を使う |
| ディスプレイにつながっていないアダプターは指定できない。番号では失敗し、LUIDでは指定が無視される | どちらでも指定できる | 複数のGPUを持つPCでは、描画用のGPUにディスプレイがつながっていないことがあるため |
| アダプターを指定すると、表示するディスプレイも変わる | 変わらない | 描画に使うGPUと表示位置は、独立して選べるため。ディスプレイは`use_display_index`で指定する |
| WARPとアダプターの両方を指定すると、WARPを使う | `Error`を返す | 片方の指定が無視されるのを防ぐため |
| `GetUseDirect3D11AdapterLUID`は、指定していなければ0を返す | 実際に使っているアダプターの値を返す | 自動で選んだ場合も分かるようにするため |
| デバイスをシングルスレッド専用で作る | 専用にしない | 参照数の操作が別のスレッドで起きても安全にするため |

## 画像と2D描画

| DxLib | dxrust | 理由 |
|---|---|---|
| `DeleteGraph`と`InitGraph`で画像を削除する。`DeleteSharingGraph`で、同じテクスチャを使う画像をまとめて削除する | `Graph`のすべての複製を破棄すると画像を、同じテクスチャを使うすべての画像を破棄するとテクスチャを解放する。描いた直後に破棄してもよい | 解放の漏れと、解放した後の使用を防ぐため |
| `MakeGraph`で作った直後の内容は決まっていない | 透明な黒で塗る | 実行のたびに結果が変わるのを防ぐため |
| `MakeGraph`の`NotUse3DFlag` | 設けない | Direct3D 11では、すべての画像がテクスチャになるため |
| デバイスの上限より大きい画像を、複数のテクスチャに分割する | `ImageError::InvalidSize`を返す | 上限は機能レベル11で16384で、分割を必要とする画像がほとんどないため。分割すると、補間やシェーダーで境目が見えるため |
| 圧縮形式の画像に`FillGraph`を使うと、無効なポインターを参照する | `ImageError::UnsupportedFormat`を返す | 異常終了を防ぐため |
| BC7の画像は、幅と高さが4の倍数でなくても読み込める。アルファマスクがあれば無視する | どちらの場合も`ImageError::UnsupportedFormat`を返す | Direct3D 11は幅と高さが4の倍数の圧縮形式だけを認めており、BC7を展開する処理もないため。無視せずにエラーにするのは、マスクが効かないことに気付けるようにするため |
| DXT1、DXT3、DXT5の画像と、1成分と2成分の画像では、アルファマスクを使わない。ミップマップを持つ画像でも、使わないことがある | 必ず使う。そのために、展開するか4成分に変換し、ミップマップは使わない。ない色の成分は0にする | 画像の形式によって、マスクの扱いが変わらないようにするため |
| キューブマップの画像ファイルは、必ず立方体のテクスチャになり、`SetCubeMapTextureCreateFlag`は使わない | `GraphOptions::cube_map`が`true`のときだけ立方体のテクスチャにする。`false`なら、最初の面だけを2次元の画像として読み込む | 2次元の描画のシェーダーは、立方体のテクスチャを読めないため。読み込みと作成で、同じ設定を使えるようにするため |
| 立方体のテクスチャを`DrawGraph`に渡せる | `CoreError::InvalidArgument`を返す | 同上 |
| 16ビットと小数の4成分の画像を`DX_BLENDMODE_NOBLEND`で描くと、アルファを不透明度に使わず、透過色と同じように、描くかを決めるためだけに使う | ほかの形式と同じように、不透明度に使う | 画像の形式によって、透過の扱いが変わらないようにするため |
| `DrawGraphF`に無限大や非数を渡せる | `CoreError::InvalidArgument`を返す | 計算の誤りに気付けるようにするため |
| 描画の関数は、描画の失敗を返さない | `Error`を返す。まとめて描くため、先に呼んだ描画の失敗を、後の関数が返すこともある | 失敗に気付けるようにするため |

### 画像の作成の設定

| DxLib | dxrust | 理由 |
|---|---|---|
| `SetTransColor`や`SetUseBlendGraphCreateFlag`などの大域的な設定で、後から作る画像を変える | `GraphOptions`を、`load_graph_with_options`、`create_graph`、`make_graph_with_options`などに渡す | 設定の戻し忘れが、ほかの画像に影響しないようにするため |
| `SetTransColor`、`SetUseTransColor`、`SetLeftUpColorIsTransColorFlag`、`SetUseAlphaTestGraphCreateFlag`(`SetUseAlphaTestFlag`)で、透過色の扱いを別々に設定する | `TransColor`の1つの値で選ぶ。`TransColor::None`なら、テクスチャもアルファを持たない | 互いに打ち消し合う組み合わせをなくすため |
| `SetUseTransColorGraphCreateFlag`では、`SetLeftUpColorIsTransColorFlag`を設定しても、`SetTransColor`の色を使う | `TransColor::LeftUp`なら、左上の色を使う | 設定が無視されないようにするため |
| `SetUseTransColorGraphCreateFlag`では、アルファマスクを無視する | アルファマスクのアルファを使う。透過色の画素は、色だけを置き換える | 指定したマスクが無視されないようにするため |
| 圧縮形式のまま使う画像では、`SetUseBlendGraphCreateFlag`を設定しても、赤の成分をアルファにしない | 展開して、赤の成分をアルファにする | 画像の形式によって、設定の効果が変わらないようにするため |
| `SetUsePremulAlphaConvertLoad`では、アルファのない画像のアルファマスクを、透過色を使う設定(既定)なら無視し、使わない設定なら色に掛けない | `GraphOptions::premul_alpha`は、アルファマスクと`blend_graph`のアルファも掛ける | どの方法でアルファを得ても、`BlendMode::Pma…`で正しく描けるようにするため |
| `SetCreateGraphColorBitDepth`の既定値は0で、アルファのない画像は、画面と同じビット数になる | 既定値は32ビット | 描画画面が、常に32ビットのため |
| `SetUseMaxTextureSize`で、画像を分割する大きさを決める | 設けない | 画像を複数のテクスチャに分割しないため |
| `SetUseDivGraphFlag` | 設けない | 原典でも効果がないため |
| `SetUseGraphBaseDataBackup`で、画像ファイルの情報を残すかを決める | 設けない。フルパスを必ず残す | 残すのがフルパスだけで、使うメモリが少ないため |
| `SetUseLoadDivGraphSizeCheckFlag`で、画像からはみ出す分割を失敗にするかを決める。`GetUseLoadDivGraphSizeCheckFlag`は、設定と逆の値を返す | 設けない。`create_div_graph`などでは、はみ出す指定を必ずエラーにする | 画像の外を指す画像を作らないため |
| `SetCreateGraphHandle`と`SetCreateDivGraphHandle`で、作る画像のハンドルの値を決める | 設けない | ハンドルが整数ではないため |
| `SetCreateGraphInitGraphDelete`で、`InitGraph`で削除しない画像を作る | 設けない | `InitGraph`に当たる関数がないため |
| `SetDeleteHandleFlag`で、ハンドルを削除したときに-1にする変数を登録する | 設けない。使わなくなるまで値を持つか、`Option<Graph>`を使う | 値を持っている間は削除されないため |
| `GetMaxHandleNum`で、作れるハンドルの数の上限を得る | 設けない | 上限がないため |
| `GetHandleNum`と`DumpHandleInfo`で、すべての種類のハンドルを調べる | `handle_num`と`dump_handle_info`で、`HandleType`にある種類を調べる。文章は原典と異なる。`SoftSound`はハンドルではないため数えない | 種類は、その機能を追加するときに増やすため |
| `GetTexFormatIndex`と`GetTexColorData`で、番号や設定からテクスチャの形式を得る。使っている画像の形式は得られない | `tex_color_data`で設定から、`graph_texture_format`で作った画像から得る | 番号を介さずに済むようにするため |
| `GetTransColor`など、設定を取得する関数 | `GraphOptions`のフィールドを読む。上で「設けない」とした設定は、取得する関数(`GetCreateGraphHandle`、`GetCreateDivGraphHandle`、`GetCreateGraphInitGraphDelete`、`GetUseGraphBaseDataBackup`)も設けない | 設定が値になっているため |

### 画像の作成と転送

| DxLib | dxrust | 理由 |
|---|---|---|
| `LoadGraph`、`CreateGraphFromMem`、`CreateGraphFromBmp`、`CreateGraphFromSoftImage`、`LoadGraphToResource`など、作成元ごとに関数がある | `create_graph`、`create_div_graph`、`re_create_graph`、`re_create_div_graph`、`blt_to_graph`に、`GraphSource`を実装した値を渡す。ファイルから作る`load_graph`と`load_div_graph`もある | 作成元と操作の組み合わせごとに関数を増やさず、独自の作成元も使えるようにするため |
| `LoadReverseGraph`や`LoadBlendGraph`など、反転とブレンド画像のための関数がある | `GraphOptions`の`reverse`と`blend_graph`で指定する | 作成元や分割と自由に組み合わせられるようにするため |
| アルファの画像を引数で渡す。`CreateGraphFromMem`では`NULL`にもできる | 必要なときだけ、作成元を`AlphaMasked`で包む | ほとんどの場合に使わない引数を省くため |
| `CreateGraph`と`ReCreateGraph`に、24ビットの画素と1行のバイト数を渡す | `BaseImage::from_raw`で作ったイメージを渡す | データの長さを確かめ、ほかの形式も使えるようにするため |
| `CreateDXGraph`で、画素を転送せずに、基本イメージと同じ大きさ、形式、ミップマップの数、面の数の画像を作る | `make_graph_with_options`に大きさと設定を渡す。小数、1成分、2成分、圧縮形式、ミップマップ、キューブマップの画像は、その形式のイメージを`create_graph`に渡して作る | 画素が決まっていない画像を作らないため |
| `CreateGraphFromRectSoftImage`や`BltBmpOrGraphImageToGraph2`に、イメージの一部を示す矩形を渡す | `BaseImage::derivation`で切り出したイメージを渡す | どの関数でも、同じ方法で一部を使えるようにするため |
| `BltBmpToGraph`に、`HBITMAP`と画素の形式を渡す | `DibGraph`か`BmpImage`を渡す。ビットマップのアルファは読まない | ハンドルと形式の組み合わせが正しいことを、呼び出し側が保証せずに済むようにするため |
| `BltBmpToGraph`と`BltBmpOrGraphImageToGraph`の`CopyPointX`と`CopyPointY`は、転送元の位置を表し、転送先の左上に転送する。その位置から、転送元と転送先の小さい方の大きさの分を読むため、転送元からはみ出すと、その外を読む | `blt_to_graph`の`x`と`y`は、転送先の位置にする。転送元の位置を選ぶには、`BaseImage::derivation`で切り出したイメージを(0, 0)に転送する | 転送元の外を読まないようにし、`BltBmpOrGraphImageToGraph2`と1つの関数にまとめるため |
| 画像の内容を変えるとき、透過色の値とブレンド画像の設定には、画像を作ったときのものを使う | 渡した`GraphOptions`を使う。テクスチャの形式とアルファの使い方は変えない | どの関数でも、結果が引数だけで決まるようにするため |
| `ReCreateGraphFrom…`などでは、`SetUseTransColorGraphCreateFlag`の設定を使わない | `GraphOptions::trans_color_graph`を使う | 作り直した画像が、新しく作った画像と同じ内容になるようにするため |
| 画像の内容を変えたとき、`GetGraphFilePath`が返すファイル名の扱いは、関数によって異なる | `re_create_graph`と`re_create_div_graph`では作成元のファイルに変わり、`blt_to_graph`では変わらない | 画像の全体を置き換えたときだけ、作成元が変わったとみなすため |
| キューブマップの面を持つイメージを、キューブマップでない画像に転送すると失敗する | 最初の面を転送する | `create_graph`で、キューブマップにしない画像を作るときと同じにするため |
| ビットマップのリソースのうち、16ビットと32ビットのものは、色のマスクがなくても12バイトを読み飛ばす。パレットは、色数の指定にかかわらず最大の数を読む | ヘッダーのとおりに読む | 画素がずれないようにするため |
| 番号で指定する`LoadDivGraphToResource`は、画像の作成に失敗しても0を返す | `Error`を返す | 失敗に気付けるようにするため |
| 画像ファイルとして読めないファイルは、動画として開く | エラーになる。動画は`u52-movie`で扱う | 画像と動画の型を分けるため |
| `GraphLock`で、画素のアドレス、1行のバイト数、画素の形式を得て、`GraphUnLock`で書き込む | `graph_lock`が返す`GraphLock`を`BaseImage`として読み書きし、`unlock`で書き込む。`unlock`を呼ばずに破棄すると、書き込まない | 画素の範囲の外に触れないようにするため |
| `GraphLock`でキューブマップの最初の面だけを読み、`GraphUnLock`では6つの面に書き込もうとして、画素の範囲の外を読む | 最初の面だけを読み書きする | 確保した範囲の外を読まないようにするため |
| `GraphLock`を2回呼ぶと失敗する | 呼べる。最後に`unlock`したものの内容が残る | 取り出した画素が、それぞれ独立しているため |
| 画像の一部を使う画像に`GraphUnLock`で書き込むと、元の画像の左上に書き込まれる | その画像が使う範囲に書き込む | 読んだ位置と書く位置を合わせるため |

### 画像の分割

| DxLib | dxrust | 理由 |
|---|---|---|
| `DerivationGraph`は、範囲の右と下が画像からはみ出すと、画像の内側に縮める。幅と高さが0以下でも失敗しない | はみ出すか、空なら、エラーにする。小数の範囲では、計算の誤差として0.01画素まで端に合わせ、幅と高さは1以上に限る | 指定と違う大きさの画像を、気付かずに使わないようにするため |
| キューブマップの一部を使う画像を作れる | エラーになる | キューブマップは方向で色を選ぶため、一部を使う意味がないため |
| 分割した画像の枚数、並び、大きさ、間隔を、別々の引数で渡す | `GraphDivision`の1つの値で渡す | 整数の引数の順序を間違えにくくするため |
| 分割した画像を、利用者が用意した配列に書き込む | `Vec<Graph>`を返す | 配列の長さが足りない誤りを防ぐため |
| 分割する画像には、最後の行と列の画像の後ろにも、間隔の分の画素が必要になる。`ReCreateDivGraphFrom…`では、使わない範囲も含めた大きさが必要になる | 使う画像の範囲だけが収まっていればよい | 使わない画素を用意せずに済むようにするため |
| 反転して分割すると、画像の幅が、間隔と横の数の積と違うときや、画像の間にすき間があるときに、位置がずれる | 反転する前と同じ部分を、反転した画像にする | 番号と絵柄の対応を保つため |
| 小数の間隔で分割するとき、画素を読み書きする範囲は、間隔の小数を切り捨ててから番号を掛けて求めるため、番号が大きいほど、描く範囲とずれる | 番号を掛けてから、小数を切り捨てる | 描く範囲と、画素を読み書きする範囲を合わせるため |
| 別々に作った画像に分割して転送すると(`BltBmpToDivGraph`、`ReloadDivGraph`など)、2番目以降の画像に、1つ前の番号の部分が転送される。反転するときは、最初の画像の部分も正しくない | 同じ番号の部分を転送する | 番号と絵柄の対応を保つため |
| 分割して転送するとき、すべての画像が同じテクスチャを使っていれば、分割の指定にかかわらず、テクスチャの全体を置き換える | テクスチャを指定のとおりに分けた画像で、転送元がテクスチャと同じ大きさのときだけ、全体を置き換える。ほかの場合は、それぞれの画像の範囲だけに転送する | 指定した分割と違う部分が転送されないようにするため |
| 分割して転送するとき、画像の大きさが分割の大きさと違っても、画像の大きさの分を転送する | エラーにする | 誤った分割の指定に気付けるようにするため |

### 描画の設定

| DxLib | dxrust | 理由 |
|---|---|---|
| `SetDrawCustomBlendMode`と`GetDrawCustomBlendMode` | `BlendMode::Custom`を`set_draw_blend_mode`に渡す | 混ぜる方法の設定を1つにまとめるため |
| `SetDrawCustomBlendMode`の`BlendEnable`を`FALSE`にすると、混ぜずに書き込む | 描画する色の係数を`Blend::One`、描画先の係数を`Blend::Zero`にする | 同じ結果になり、使わない係数を渡さずに済むため |
| アルファの係数に、色の係数(`DX_BLEND_SRC_COLOR`など)を渡すと、ブレンドの設定を作れない | 対応するアルファの係数として扱う | Direct3D 11が、アルファに色の係数を認めないため |
| `DX_BLENDMODE_SUB1`は、`DX_BLENDMODE_SUB`と同じ | `BlendMode::Sub`だけを設ける | 同じものを2つ設けないため |
| `DX_BLENDMODE_SUB2`、`DX_BLENDMODE_XOR`、`DX_BLENDMODE_LIVE2D_…` | 設けない | 内部処理用、ソフトウェア描画専用、対象外のLive2D用のため |
| `SetWriteAlphaChannelFlag`を`FALSE`にしても、`DX_BLENDMODE_NOBLEND`で上書きするときと`SetDrawCustomBlendMode`では、アルファを書き換える | どの方法でも書き換えない | 設定の名前どおりに動くようにするため |
| `CheckSeparateAlphaBlendEnable` | 設けない | Direct3D 11では、必ずアルファを書き換えないことができるため |
| `SetDrawAlphaTest`の`-1`で既定の動作に戻す | `None`を渡す | 比べ方と区別するため |
| 輝度、不透明度、アルファテストの基準の値は、範囲の外なら0から255に収める | `u8`で受け取る | 無効な値を渡せないようにするため |
| `GetMaxAnisotropy`は、設定した値をそのまま返す | 1から16に収めた値を返す | Direct3D 11が受け付ける範囲のため |
| 画面の大きさを変えると、描く範囲のほか、ブレンドモード、輝度、描画モードも既定値に戻る | 描く範囲とカメラだけを戻す | 画面の大きさと関係のない設定が、意図せず変わるのを防ぐため |
| `GetDrawCallCount`は、`ScreenFlip`が裏画面を転送する描画も数える | `draw_graph`などの描画だけを数える | 利用者が減らせる回数だけを示すため |
| `GetFPS`は、`ScreenFlip`を2回呼ぶまで意味のない値を返す | `None`を返す | まだ測れないことを区別するため |

### 描画先

| DxLib | dxrust | 理由 |
|---|---|---|
| `SetDrawScreen`に、画像のハンドルか`DX_SCREEN_BACK`などの整数を渡す | `DrawScreen`を`set_draw_screen`に渡す。`&graph`も渡せる | 取り違えをコンパイル時に防ぐため |
| `SetDrawValidGraphCreateFlag`と`SetDrawValidAlphaChannelGraphCreateFlag`などの大域的な設定で、後から作る画像を描画先にできるようにする | `ScreenOptions`を`GraphOptions::draw_valid`に設定する。設定を取得する関数はなく、フィールドを読む | 設定の戻し忘れが、ほかの画像に影響しないようにするため |
| `SetDrawValidFloatTypeGraphCreateFlag`、`SetCreateDrawValidGraphChannelNum`、`SetCreateGraphChannelBitDepth`と、`SetCreateGraphColorBitDepth`の組み合わせで、画素の形式を決める | `ScreenOptions::channel_format`の1つの値で決める。16ビットの`R5G6B5`だけは、`GraphOptions::color_bit_depth`で選ぶ | 無効な組み合わせをなくすため |
| `SetDrawValidGraphCreateZBufferFlag`と`SetCreateDrawValidGraphZBufferBitDepth`で、Zバッファの有無とビット数を別々に設定する | `ScreenOptions::z_buffer`の1つの値で設定する | 同上 |
| `SetDrawValidGraphCreateZBufferFlag(FALSE)`でも、画面と画像の片方だけがマルチサンプルなら、専用のZバッファを作る | `ScreenOptions::z_buffer`が`None`なら作らない | 設定のとおりにするため |
| `SetDrawValidGraphCreateFlag`で作った画像を描画先にしたまま、入力に使える。Direct3D 11が入力を外すため、正しく描かれない | `GraphicsError::DrawScreenInUse`を返す | 誤りに気付けるようにするため |
| 描画先の画像を削除すると、描画先が表画面になる。Zバッファに使っている画像を削除すると、既定のZバッファに戻る | 設定を変えるまで、画像が残る | 値を持っている間は、資源が有効であるようにするため |
| `SetUseSetDrawScreenSettingReset(FALSE)`では、描く範囲を設定していなくても、元の描画先の全体が描く範囲として残る | `set_draw_area`で設定した範囲だけが残る。設定していなければ、新しい描画先の全体になる | 新しい描画先の方が大きいときに、一部にしか描けなくなるのを防ぐため |
| 画面の大きさを変えると、描画先が画面に戻り、描く範囲とカメラも戻る | 画像を描画先にしていれば、どれもそのままにする | 画像と関係のない操作で、設定が変わらないようにするため |
| 表画面に描いているときは、`WM_TIMER`で表示を更新する | `process_message`の中で、同じ間隔で更新する。表示の失敗は、`process_message`が返す | 失敗を呼び出し元に伝えるため |
| `ScreenCopy` | 設けない。`screen_flip`を使う | 裏画面の内容が表示の後も残り、動作が同じになるため |
| `GetDrawScreenSize`は、描画先が画像でも、画面の大きさを返す | `draw_screen_size`は、現在の描画先の大きさを返す | 原典のヘッダーの説明に合わせるため |
| `GetGraphSize`に`DX_SCREEN_BACK`を渡して、画面の大きさを得る | 裏画面を描画先にして、`draw_screen_size`を使う | 画面が`Graph`ではないため |
| `GetDrawFloatCoordType` | 設けない | Direct3D 11では必ず同じ値になるため |
| 描画先にできる画像の小さいミップマップは、描いても変わらない | `set_draw_screen`で描画先を替えたときに、最も大きい画像から作り直す | 縮小して描いたときに、古い内容が見えないようにするため |
| `SetCreateDrawValidGraphMipLevels`に、大きさに対して多すぎる数を渡せる | `ImageError::InvalidMipMapCount`を返す | 画像を作れないため |
| `GetMultiSampleQuality`は、使えないサンプル数で-1を返し、16を超える数を16とみなす | `None`を返す | 使えないことを区別するため |
| `SetFullSceneAntiAliasingMode`と`SetZBufferBitDepth`を、初期化の後に呼んでも無視する | `DxBuilder`で設定する | 効果のない呼び出しをなくすため |
| `SetZBufferBitDepth`と`SetCreateDrawValidGraphZBufferBitDepth`にビット数を整数で渡す | `ZBufferBitDepth`を渡す | 無効な値を渡せないようにするため |
| Direct3D 11版の`SetUseGraphZBuffer`は、Zバッファの設定を変えると、画像の色も0にする | 色は変えない | Zバッファの設定が、描いた内容を消さないようにするため |
| `SetDrawZBuffer`で指定したZバッファを、描画先の画像より大きくても使う | 大きさとマルチサンプルの設定が同じときだけ使う。違うときは、既定の選び方をする | Direct3D 11が、同じであることを求めるため |
| Direct3D 11版の`CopyGraphZBufferImage`は、何もせずに成功を返す | ヘッダーの説明のとおりに複製する。条件に合わないときと、機能レベルが10.1より低いときは、`Error`を返す | 説明どおりに動くようにするため |
| `ClearDrawScreenZBuffer`の矩形を、Direct3D 11版は無視する | `clear_draw_screen_z_buffer_rect`は矩形の内側だけを消す。`clear_draw_screen_rect`も、Zバッファの同じ範囲を消す | ヘッダーに書かれた機能を提供するため |
| `BltDrawValidGraph`で、現在の描画先の画像からも写せる。マルチサンプルの画像では、描画先を替える前の古い内容を写す | `GraphicsError::DrawScreenInUse`を返す。先に描画先を替える | 描画先の画像を入力に使えないことを、ほかの関数とそろえるため |
| `SetDrawValidGraphCreateFlag`で作った画像から派生した画像も描画先にできる。描く位置は派生した範囲ではなく元の画像の左上から数え、描く範囲の大きさだけが派生した範囲になる | テクスチャの一部だけを使う画像は、描画先にできない。`check_draw_valid_graph`は`false`を返す | 派生した範囲の外に描くのを防ぐため |
| `BltDrawValidGraph`に派生した画像を渡すと、転送元と、描画先にできる転送先の座標を、元の画像の左上から数える | 派生した範囲の左上から数え、範囲の外には写さない | ほかの関数と座標の意味をそろえるため |
| マルチサンプルの画像では、`GraphLock`は描いた後の最新の内容を読まないことがある。`GraphUnLock`や`ReCreateGraph…`で書いた内容は、次に描くと失われる | 最新の内容を読み、書いた内容は、続けて描いても残る | 描画と画素の読み書きを、組み合わせて使えるようにするため |
| `BltDrawValidGraph`は、同じテクスチャを使う画像への転送と、負の転送先を調べない | `Error`を返す | 結果が定まらない転送を防ぐため |

### 図形の描画

| DxLib | dxrust | 理由 |
|---|---|---|
| `DrawBox`、`DrawFillBox`、`DrawLineBox` | `draw_box`だけを設け、塗りつぶすか枠を描くかを`ShapeStyle`で選ぶ | 同じ機能のため |
| `FillFlag`と`LineThickness`を別々に渡す | `ShapeStyle::Fill`か`ShapeStyle::Line(太さ)`を渡す。線の太さを選べない図形では、`fill`を`bool`で渡す | 塗りつぶすときに使わない太さを、渡さずに済むため |
| 太さが1でない`DrawCircle`と`DrawOval`は、`FillFlag`を無視して枠を描く。太さが1より小さければ-1を返す | 塗りつぶすかは`ShapeStyle`だけで決まる。1より小さい太さは1とみなす | 設定が無視されないようにするため |
| 座標を1つずつ整数で渡す | 点は`(x, y)`、整数の範囲は`Rect`で渡す | 引数の取り違えを減らすため |
| 色に不透明度はない。`DrawPixelSet`などの`…Set`の関数だけが、`pal`で不透明度を受け取る | どの関数も、`ColorU8`のアルファを不透明度として使う。`set_draw_blend_mode`の`param`と掛け合わせる | 図形ごとに不透明度を変えられるようにするため |
| `DrawPixelSet`、`DrawLineSet`、`DrawBoxSet`では、輝度と`SetDrawBlendMode`の`param`が効かない | ほかの図形と同じように効く | 1つずつ描くのと同じ結果にするため |
| `DrawTriangle`と`DrawQuadrangle`の枠と`DrawLineSet`は、画素の左上の角を結ぶ線を描く。`DrawLine`は、画素の中心を結ぶ線を描く | どれも画素の中心を結ぶ線を描く | 同じ座標の線が、関数によって1画素ずれるのを防ぐため |
| 太さが1の線は、3D描画の線も含めて、Direct3D 11の「四角形の線」(幅が1.4画素)で描く。向きと座標によって太さが変わり、始点の画素が欠けることがある。マルチサンプルの描画先では縁に中間の色ができる | 幅が1画素の線で描く。2D描画の線は、始点の画素を必ず描き、終点の画素を描かない。マルチサンプルの描画先でも縁を滑らかにしない | 向きと座標によらず、太さと端の扱いをそろえるため。滑らかな線には`draw_line_aa`を使う |
| `DrawLineBox`と`DrawBoxAA`の枠では、左右と上下の片方だけが逆だと、線の一部が矩形の外側にずれる | 左右と上下を別々に入れ替える | 角の順序によらず、同じ図形を描くため |
| `DrawLineBox`では、矩形が線の太さに比べて小さいと、重なる部分を2回描く。幅か高さが0でも線を描く | 重ねて描かない。幅か高さが0なら描かない | 半透明で描いても濃さをそろえるため。塗りつぶしと同じ扱いにするため |
| `DrawOval`は、行ごとの幅を、誤差がたまる整数の計算で求める | 楕円の式から正確に求める。高さと最も広い行の幅は同じで、途中の行の幅が異なる。平たい楕円や細長い楕円では、大きく異なる | 半径によって形が崩れるのを防ぐため。`DrawCircle`は、どの半径でも同じ画素になる |
| `DrawOval_Rect`と`DrawRoundRect`は、大きさによって一部の行や角を描かない。幅か高さの片方だけが1の`DrawOval_Rect`は、-1を返して何も描かない | 範囲の端まで必ず描く | 指定した範囲に合わせるため |
| 太い枠の内側の半径が0以下になると、`DrawOval`は-1を返して何も描かない | 内側に穴がなければ、全体を塗る | `DrawCircle`と同じ扱いにするため |
| 太さが1でない`DrawCircle`と`DrawOval`では、座標が`short`に収まる必要がある | 座標は`i32`の範囲で使える | 大きい座標でも正しく描くため |
| `DrawRoundRect`の枠は、`SetDrawArea`の範囲の外にも描く | 範囲の外には描かない | 設定が無視されないようにするため |
| `SetTransformTo2D`を設定すると、`DrawRoundRect`は縁を滑らかにして描く | 設定によらず、縁を滑らかにしない | 縁を滑らかにするかを、関数の名前だけで決めるため |
| `SetTransformTo2D`で拡大すると、`DrawCircle`と`DrawOval`の画素の間に隙間ができる | 画素の大きさも拡大し、隙間を作らない | 拡大しても形を保つため |
| `SetTransformTo2D`を設定しても、`DrawCircle`と`DrawOval`は、変換する前の座標で描く範囲の外を切り取る | 変換した後の座標で切り取る | 移動や縮小で画面に入る図形が、欠けるのを防ぐため |
| `DrawQuadrangle`と`DrawQuadrangleAA`は、必ず2番目と4番目の点を結ぶ線で2つの三角形に分ける | へこんだ四角形では、へこんだ角を通る線で分ける | へこんだ部分を塗らないようにするため |
| `BeginAADraw`と`EndAADraw`で、`…AA`の関数が描画の設定を切り替える回数を減らす | 設けない | `…_aa`の関数は、描画の設定を切り替えないため |

名前が`AA`で終わる関数(縁を滑らかにする図形)の違いです。原典では、枠の線の位置と太さが、図形と太さによって少しずつ異なります。
dxrustでは、縁の幅はどこも1画素で、線の太さは指定したとおりになります。

| DxLib | dxrust | 理由 |
|---|---|---|
| 太さが1以下の円、楕円、角の丸い四角形の枠は、縁をぼかす幅が1画素より広く、線の中心が内側に寄る | 太さが1の線を、円と楕円では半径の位置を中心に、角の丸い四角形では縁から半画素内側を中心に描く | 図形によって、線の濃さと位置が変わるのを防ぐため |
| 太さが1より大きい角の丸い四角形の枠は、縁を中心に描く。矩形の枠の中心は、縁から半画素内側になる | どちらも、縁から半画素内側を中心にする | 同上 |
| 太さが1より大きい三角形と四角形の枠は、指定した太さと異なる | 指定した太さで描く | 同上 |
| 太さが1と2の間の線では、一部を重ねて描く。三角形、四角形、矩形の枠では、太さが2以上でも重なることがある | 重ねて描かない。ただし、点の数が少ない細長い楕円では、塗りつぶしでも枠でも、縁の一部が重なることがある | 重なった部分が濃くなるのを防ぐため |
| 太さを1より小さくすると、直線、円、楕円、角の丸い四角形の線は細くなり、矩形、三角形、四角形の枠は内側に寄る | 太さ1と同じになる。1.01より細い線も同じ | 線の位置と濃さを変えないため。薄くするには、色のアルファを使う |
| 幅か高さが2画素より小さい矩形は、広がって重なる | 1画素より小さい幅は、1画素に広げて、その分だけ薄くする。`DrawQuadrangleAA`で描く長方形も同じ | 細い矩形の濃さを、面積に合わせるため |
| 線の間の隙間が1画素より狭い枠の濃さは、図形によって異なる | 隙間の幅の分だけ薄くする。隙間がなければ、全体を塗る | 大きさをわずかに変えたときに、濃さが急に変わらないようにするため |
| 小さい三角形は、縁を滑らかにせずに描く。直角をはさむ2辺の長さが11なら、滑らかにならない | 枠も塗りつぶしも、内側に収まる円の直径が1画素以上なら、滑らかにする | 小さい図形でも縁を滑らかにするため |
| 点が重なる四角形を塗りつぶすと、頂点の座標が非数になる | 縁を滑らかにせずに描く。辺が交差する四角形も同じ | 描いた結果が決まらないのを防ぐため |
| 四角形の塗りつぶしは、どれほど細くても縁を滑らかにする | 長方形でない四角形で、内側に収まる円の直径が1画素より小さければ、縁を滑らかにせずに描く。塗る画素がないこともある | 枠や三角形と条件をそろえ、とがった角の外側に縁が長く伸びるのを防ぐため |
| `DrawCircleAA`と`DrawOvalAA`は、点の数が3より少ないと、ほとんど何も描かない | 3とみなす | 何も描かれない状態を避けるため |
| `DrawCircleAA`と`DrawOvalAA`は、半径が負でも何かを描くことがある | 描かない | `DrawCircle`と`DrawOval`に合わせるため |
| 角の丸い四角形を塗りつぶすときの角の円弧の半径は、指定した値になる | 指定した値より半画素だけ大きくする | 縁を滑らかにしない版と、形をそろえるため |
| `DX_BLENDMODE_INVSRC`と`DX_BLENDMODE_PMA_INVSRC`では、色を反転せずに描く | 反転して描く | 縁を滑らかにしない版と、色をそろえるため |
| 描画する色にアルファを掛けないブレンドモード(`DX_BLENDMODE_HALF_ADD`など)では、縁の外側にも色が足される | 縁の不透明度を、色と`set_draw_add_color`の色にも掛ける。`BlendMode::MulAlpha`では、`param`も`set_draw_add_color`の色に掛かる | 縁を滑らかにするため |
| `DrawCircleAA`の角度は、最後の引数 | 点の数の次に渡す | 図形の形を決める引数を、色より前にまとめるため |
| 無限大や非数を渡せる | `CoreError::InvalidArgument`を返す | 計算の誤りに気付けるようにするため |

### フィルター

| DxLib | dxrust | 理由 |
|---|---|---|
| `GraphFilter`などに、フィルターの種類と、種類ごとに違う可変長の引数を渡す | 種類と引数をまとめた`GraphFilter`を渡す | 引数の数や型の間違いを、コンパイル時に防ぐため |
| 乗算済みアルファの画像用のフィルターは、`DX_GRAPH_FILTER_PMA_…`という別の種類になる | 同じ種類の`premul_alpha`を`true`にする | 同じ処理の説明と引数を、1つにまとめるため |
| `DX_GRAPH_FILTER_YUV_TO_RGB`、`DX_GRAPH_FILTER_Y2UV1_TO_RGB`と、それぞれの`_RRA`の4種類がある | `GraphFilter::YuvToRgb`の`uv`と`right_alpha`で選ぶ | 同上 |
| 0から255の引数は、範囲外の値も渡せる | `u8`か`ColorU8`で受け取る | 無効な値を渡せないようにするため |
| `DX_GRAPH_FILTER_BRIGHT_CLIP`で塗らずに画素を除くと、書き込み先が元の画像と同じか、描画先にできない画像のとき、除いた画素が、前に使った作業用の画像の内容になる | 書き込み先の画素をそのまま残す | 関係のない画像が見えないようにするため |
| `SetGraphFilterBltBlendMode(DX_BLENDMODE_ALPHA)`では、書き込み先が描画先にできない画像のとき、前に使った作業用の画像の内容と混ぜる | 書き込み先の画素と混ぜる | 設定のとおりに動くようにするため |
| `SetGraphFilterBltBlendMode`に、使えないブレンドモードを渡すと-1を返す | `GraphFilterBltBlendMode`の2種類から選ぶ | 無効な値を渡せないようにするため |
| `DX_GRAPH_FILTER_LEVEL`のガンマ補正は、256段階の表から求める。表の値は8ビットに切り捨てる | 計算式から直接求める | 誤差をなくし、8ビットより細かい画像でも正しい結果にするため |
| `DX_GRAPH_FILTER_LEVEL`のガンマ値が0以下なら、0.001とみなす | 0なら`Error`を返す。負の値は渡せない | ヘッダーの説明で、使えない値とされているため |
| `DX_GRAPH_FILTER_GRADIENT_MAP`に、画像の一部から派生した画像を渡すと、元の画像の全体の1行目を読む | 派生した範囲の1行目を読む | 渡した画像のとおりの色にするため |
| `DX_GRAPH_FILTER_Y2UV1_TO_RGB`のUVの画像は、同じ大きさか、大きさを2か4で割って切り捨てたものでなければならない。割り切れない大きさでは、UVの位置を2つの画像の大きさの比で決める | 切り上げた大きさも使える。UVの1画素を、いつも2画素か4画素に使う | 奇数の大きさの動画では、切り上げた大きさにすることが多く、色がずれないようにするため |
| `DX_GRAPH_FILTER_Y2UV1_TO_RGB`のUVに、画像の一部から派生した画像を渡すと、派生した範囲の位置を考慮せずに読む | 派生した範囲の、対応する位置を読む | 渡した画像のとおりの色にするため |
| 元の画像が、左上以外の位置から派生した画像で、大きさが2のべき乗でないと、`DX_GRAPH_FILTER_Y2UV1_TO_RGB`のUVを読む位置と、`_RRA`の種類のアルファを読む位置がずれる | 大きさによらず、対応する位置を読む | 同上 |
| 書き込み先が、描画先にできる画像から派生した画像なら、派生した範囲の位置を考慮せず、元の画像の左上から数えた位置に書き込む | 派生した範囲の左上から数えた位置に書き込む | 派生した範囲の外を書き換えないようにするため |
| 書き込み先が描画先にできない画像なら、元の画像の大きさで決まる作業用の画像に、書き込み先と同じ座標で描いてから写す。作業用の画像からはみ出す位置を指定すると、書き込まずに0を返す | どの位置でも書き込む | 書き込み先の種類によらず、同じ結果にするため |
| 元の画像(テクスチャの左上から始まるもの)と書き込み先が、同じテクスチャを使う別のハンドルのときや、マップやUVの画像と書き込み先が同じときも、描画先にできる画像なら直接描く。Direct3D 11が入力を外すため、正しく処理されない | 作業用のテクスチャを使い、書き込む前の内容から計算する | どの組み合わせでも正しい結果にするため |
| 作業用の画像は、小数の画像を除いて1成分8ビットになる。書き込み先が1成分16ビットの整数の画像でも、8ビットの精度に落ちることがある | 作業用のテクスチャも1成分16ビットにする | 書き込み先の精度を保つため |
| `DX_GRAPH_FILTER_YUV_TO_RGB_RRA`と`DX_GRAPH_FILTER_Y2UV1_TO_RGB_RRA`は、範囲を指定しなければ、アルファになる右半分の画素も変換して書き込む | 左半分だけを変換して書き込む | 右半分には、対応するアルファがないため |
| `DX_GRAPH_FILTER_BRIGHT_SCALE`では、0から1の範囲にない成分も、そのまま計算する。小数の画像と、色がアルファより大きい乗算済みアルファの画像で起きる | 0から1の範囲に収めてから計算する | 明度と彩度が、その範囲でだけ決まるため |

### Zバッファ、カリング、テクスチャ座標

| DxLib | dxrust | 理由 |
|---|---|---|
| `SetUseReversedZ`は、初期化の後に呼ぶと失敗する | `DxBuilder::use_reversed_z`で設定する | 誤った順序の呼び出しを、コンパイルの時点で防ぐため |
| `SetUseReversedZ`を使うと、`SetDrawZ`、`SetZBufferCmpType`、`SetZBias`では、手前が1、奥が0になる。`GetTransformToProjectionMatrix`の行列と、`ConvWorldPosToScreenPosPlusW`のZ座標も反転する。`ConvWorldPosToScreenPos`では、手前が0、奥が1のまま | どの関数でも、手前が0、奥が1とする。Zバッファに書き込むときだけ反転する。`DX_CMP_GREATEREQUAL`などに変えていた移植元では、元の向きに戻す | 設定を切り替えても、ほかのコードを変えずに済むようにするため |
| `SetUseReversedZ`を使っても、`SetTransformToProjection`などで設定した射影行列は反転しないため、利用者が反転した行列を渡す | 同じように反転する。手前が0、奥が1になる行列を渡す | 同上 |
| Zバッファの設定を取得する関数がない | `use_z_buffer_flag`などで取得できる | 一時的に変えた設定を、元に戻せるようにするため |
| `SetDrawZ`に0から1の外の値を設定すると、描かれない | `Error`を返す | 見えなくなる原因に気付けるようにするため |
| 2D描画でも3D描画でも、Zバッファを使うと、透過を無効にして描くときにも画像のアルファを使う | 使わない。透過を有効にするかだけで決まる | Zバッファの設定が、色やアルファテストの結果を変えないようにするため |
| `SetUseCullingFlag`と`SetUseBackCulling` | `set_use_back_culling` | 同じ設定のため |
| `SetTextureAddressMode`の`Stage`の`-1`ですべてを設定する。範囲の外の番号では、何もせずに成功を返す | すべてを設定するには`None`を渡す。範囲の外の番号では`Error`を返す | 番号と区別し、誤った番号に気付けるようにするため |
| `SetTextureAddressMode`は、W方向も設定する | U方向とV方向だけを設定する | 奥行きのある画像を扱わないため |
| テクスチャ座標の変換に、有限でない値も設定できる | `Error`を返す | 不正な値を含む行列が、描画まで伝わるのを防ぐため |

### フォグ

| DxLib | dxrust | 理由 |
|---|---|---|
| フォグの濃さを頂点ごとに計算し、間を補間する | 画素ごとに計算する | 大きなポリゴンで、指数関数のフォグの濃さがずれるのを防ぐため |
| `DX_FOGMODE_NONE`で、フォグをかけない | 設けない。`set_fog_enable(false)`か`set_vertical_fog_enable(false)`を使う | 同じ設定を2つ設けないため |
| 高さによるフォグは、モードの既定値が`DX_FOGMODE_NONE`で、有効にするだけではかからない。色の既定値は黒 | 既定値は、`FogMode::Linear`、白、始まりが0、終わりが1 | 有効にするだけで使えるようにし、奥行きによるフォグとそろえるため |
| 乗算済みアルファの3D描画では、フォグの色と`SetDrawAddColor`の色に、画像のアルファと頂点の不透明度を掛けない | どちらにも両方を掛ける。`SetDrawAddColor`の色は、2D描画と同じ計算になる | 透明な部分に、フォグの色や足した色が出るのを防ぐため |
| `GetFogDensity`と`GetVerticalFogDensity`の密度、`GetVerticalFogStartEnd`の終わりの既定値は0だが、描画には1を使う | 既定値は1 | 取得する値と、描画に使う値を一致させるため |
| `SetVerticalFogDensity`は、密度が前と同じなら、始まりの高さを変えても反映しない。`GetVerticalFogDensity`は、始まりの高さを常に0と返す | 始まりの高さも、設定して取得できる | 設定した値を使うため |
| 始まりと終わりが同じ値や、奥行きによるフォグの負の密度も設定できる | `Error`を返す。始まりと終わりの差が約8.5e37を超えるときも同じ | 濃さが決まらない値を防ぐため。負の密度では、`DX_FOGMODE_EXP`はフォグがかからず、`DX_FOGMODE_EXP2`は正の密度と同じになる |

### 3D図形

`f32`版と`f64`版(末尾が`D`の関数)は、1つの関数にまとめています。

| DxLib | dxrust | 理由 |
|---|---|---|
| `SetUseLarge3DPositionSupport`を有効にしたときだけ、原点から遠い図形の座標を`f64`で計算する。`DrawCubeSet3D`、3Dのポリゴン、ビルボードは、有効にしても`f32`で計算する | 3D図形、3Dのポリゴン、ビルボードの座標を、常にビュー座標まで`f64`で計算する | 設定し忘れによる誤差をなくすため |
| 鏡面反射光の色`SpcColor`を渡す | 渡さない | ライトを使わない描画では、結果に影響しないため。ライトに対応するときに加える |
| `Color`や`DifColor`のアルファは使わない。使うのは`CUBEDATA`だけ | `color`のアルファを不透明度として使う | 2D描画の色と揃えるため |
| `DrawCube3D`、`DrawSphere3D`、`DrawCapsule3D`、`DrawCylinder3D`、`DrawTube3D`、`DrawCone3D`では、`SetDrawBlendMode`の`BlendParam`を2回掛ける | 1回だけ掛ける | ほかの描画と、不透明度を一致させるため |
| `DrawCubeSet3D`は、`DX_BLENDMODE_NOBLEND`でも、`DifColor`のアルファで背景と混ぜる | 混ぜずに書き込む | ブレンドモードのとおりに描くため |
| 直方体は、`Pos1`と`Pos2`の大小の組み合わせによって、面が裏返る | 大小によらず、外側が表になる | カリングで、外側の面が消えるのを防ぐため |
| `DivNum`を大きくすると、頂点の番号が16ビットに収まらず、形が崩れる。負の値も渡せる | `div_num`を`u8`で受け取る | 正しく描ける範囲だけを渡せるようにするため |
| 円柱、円錐、管の両端の点が同じだと、座標が非数になる | 何も描かない | 大きさがない図形のため |
| 円柱、円錐、カプセル、管は、半径が0なら、塗りつぶさないときに、軸に沿った線を描く。どの図形も、半径が負なら、裏返った図形などになる | 0以下の半径では何も描かない。管では、負の半径を0とみなす | 同上 |
| 内側の半径が0の管を塗りつぶさずに描くと、軸の線を、軸の周りの頂点の数だけ重ねる | 1回だけ描く | 半透明で、軸の線だけが濃くなるのを防ぐため |
| 点、線、三角形のほかの図形では、`DX_BLENDMODE_NOBLEND`のとき、`SetUseNoBlendModeParam`を無視する | どの図形も`set_use_no_blend_mode_param`に従う | ほかの描画と、不透明度を一致させるため |
| 点、線、三角形のほかの図形では、`DX_BLENDMODE_INVSRC`で、色によらず黒になる | どの図形も色を反転する | 2D描画と揃えるため |
| 無限大や非数の座標と半径を渡せる | `Error`を返す | 描かれない原因に気付けるようにするため |
| `DrawPixel3D`、`DrawLine3D`、`DrawTriangle3D`には、フォグがかからない | かかる | 3D描画の見え方を揃えるため |

### ポリゴン

次の関数は、1つにまとめています。`…32bitIndexed…`の区別は、番号の型で決まります。

| DxLib | dxrust |
|---|---|
| `DrawPolygon` | `draw_polygon` |
| `DrawPolygonBase` | `draw_primitive` |
| `DrawPolygonIndexed2D`、`DrawPolygon32bitIndexed2D` | `draw_polygon_indexed_2d` |
| `DrawPrimitiveIndexed2D`、`DrawPrimitive32bitIndexed2D` | `draw_primitive_indexed_2d` |
| `DrawPolygon3D`、`DrawPolygon3D2` | `draw_polygon_3d` |
| `DrawPolygonIndexed3D`、`DrawPolygon32bitIndexed3D` | `draw_polygon_indexed_3d` |
| `DrawPrimitive3D`、`DrawPolygon3DBase` | `draw_primitive_3d` |
| `DrawPrimitiveIndexed3D`、`DrawPrimitive32bitIndexed3D`、`DrawPolygonIndexed3DBase`、`DrawPolygon32bitIndexed3DBase` | `draw_primitive_indexed_3d` |

| DxLib | dxrust | 理由 |
|---|---|---|
| `DX_NONE_GRAPH`を渡すと、画像を使わない | `graph`に`None`を渡す | 無効なハンドルと区別するため |
| 3D描画の頂点に`VERTEX3D`と`VERTEX_3D`の2種類がある | `Vertex3d`だけにする | 違いが、ライトに使う法線などの有無だけのため |
| `VERTEX3D`は、法線、鏡面反射光の色、2つ目のテクスチャ座標も持つ | 持たない | ライトも2つ目のテクスチャも使わない描画では、結果に影響しないため。使う機能に対応するときに加える |
| `DX_PRIMTYPE_TRIANGLEFAN`では、描かれない | 描かれる | Direct3D 11が扱わない種類を、三角形に直して渡すため |
| 頂点の番号が頂点の数以上でも、確認せずに読む | `Error`を返す | 範囲外の読み取りを防ぐため |
| 頂点の数が図形を作れない数でも、成功を返す | `Error`を返す | 頂点の数え間違いに気付けるようにするため |
| `VERTEX2D`のZ値が0から1の外だと、描かれない部分ができる。`rhw`は確認しない | `Error`を返す。`rhw`は、正で、逆数を表せる値だけを受け取る | 見えなくなる原因に気付けるようにするため |
| 座標に無限大や非数を渡せる | `Error`を返す | 同上 |
| `SetDrawBlendMode`が`DX_BLENDMODE_NOBLEND`のとき、`SetUseNoBlendModeParam`を無視する | `set_use_no_blend_mode_param`に従う | ほかの描画と、不透明度を一致させるため |
| 画像を使わない2D描画では、`TransFlag`を無視する。3D描画では従う | どちらも`trans`に従う | 2D描画と3D描画を揃えるため |
| 画像を使わない3D描画では、`DX_BLENDMODE_INVSRC`で、頂点の色によらず黒になる | 頂点の色を反転する | 2D描画と揃えるため |
| 画像を使わない3D描画でも、`SetTextureAddressMode`が`DX_TEXADDRESS_BORDER`だと、画像の座標が0から1の外の部分は、透明な黒になる | 画像の座標によらず、頂点の色で描く | 画像を使わないため |
| `VERTEX_3D`を使う3D描画には、フォグがかからない | かかる | 3D描画の見え方を揃えるため |

### ビルボードと3D空間の画像

| DxLib | dxrust | 理由 |
|---|---|---|
| `DrawBillboard3D`と`DrawRectBillboard3D`に、中心、大きさ、角度、反転を並べて渡す | `BillboardStyle`にまとめる。既定値を使える | 引数の順序の間違いを防ぐため |
| `DrawRotaGraph3D`と`DrawRota2Graph3D` | `draw_rota_graph_3d`。中心と縦横の拡大率は`RotaGraph3dStyle`で指定する | 違いが、中心と縦横の拡大率を指定できるかだけのため |
| `DrawGraph3D`、`DrawExtendGraph3D`、`DrawRotaGraph3D`、`DrawRota2Graph3D`は、頂点の位置をCPUで計算し、2D描画のシェーダーで描く。`SetTransformTo2D`の行列が掛かり、`SetTextureAddressTransform`と`SetTextureAddressTransformMatrix`は効かない | ビルボードと同じように、3D描画として描く。`set_transform_to_2d`の行列は掛からず、`set_texture_address_transform`と`set_texture_address_transform_matrix`に従う | ビルボードと揃えるため |
| ビルボードと、`DrawGraph3D`などの画像には、フォグがかからない | かかる | 3D描画の見え方を揃えるため |
| `DrawRectBillboard3D`は、範囲が画像の右や下にはみ出すと、内側に縮める。左や上にはみ出すと、何も描かずに成功を返す | `Error`を返す | `derivation_graph`と揃えるため |
| 無限大や非数の座標、大きさ、角度を渡せる | `Error`を返す | 描かれない原因に気付けるようにするため |

## カメラと座標変換

`f32`版と`f64`版(末尾が`D`の関数)は、1つの関数にまとめています。同じ行列を扱う次の関数も、1つにまとめています。

| DxLib | dxrust |
|---|---|
| `SetTransformToView`、`SetCameraViewMatrix` | `set_transform_to_view` |
| `GetTransformToViewMatrix`、`GetCameraViewMatrix` | `transform_to_view_matrix` |
| `SetTransformToProjection`、`SetupCamera_ProjectionMatrix` | `set_transform_to_projection` |
| `GetTransformToProjectionMatrix`、`GetCameraProjectionMatrix` | `transform_to_projection_matrix` |
| `GetTransformToViewportMatrix`、`GetCameraViewportMatrix` | `transform_to_viewport_matrix` |
| `GetTransformToAPIViewportMatrix`、`GetCameraAPIViewportMatrix` | `transform_to_api_viewport_matrix` |

### カメラ

| DxLib | dxrust | 理由 |
|---|---|---|
| 射影行列やビュー行列を作れない値を設定しても、成功を返す | `Error`を返し、何も変えない | 不正な値を含む行列が、描画まで伝わるのを防ぐため |
| `SetCameraPositionAndTarget_UpVecY`で真上や真下を向くと、使えない行列を設定して成功を返す | `Error`を返す。真上や真下を向くには`set_camera_position_and_target_and_up_vec`を使う | 画面の上の向きが決まらないため |
| `SetCameraViewMatrix`と`SetTransformToView`で設定すると、`GetCameraPosition`や`GetCameraFrontVector`などは以前の値を返す | 設定した行列から求めた値を返す。注視点は、視点から正面に1だけ離れた位置にする | 取得する値と、実際の視点を一致させるため |
| `SetCameraViewMatrix`と`SetTransformToView`は、4列目が(0, 0, 0, 1)でない行列も受け取る | `Error`を返す | 視点を原点とする座標への変換にならず、視点の位置が決まらないことがあるため |
| `SetCameraDotAspect`に負の値を渡すと、設定した値の代わりに画面の縦横比だけを使う | 0以下は`Error`にする | 指定した値と違う値を、黙って使わないため |
| `SetTransformToViewport`で設定しても、`GetCameraScreenCenter`は以前の値を返す | 設定した行列から求めた値を返す | 同上 |
| 既定のカメラの視点からz = 0の面までの距離は、画面の高さの半分を整数に切り捨てて求める | 切り捨てない | 高さが奇数の画面でも、z = 0の面の座標と画素の位置を一致させるため |
| `GetCameraBillboardMatrix`は、4行4列目が0の行列を返す | 4行4列目を1にする | 平行移動の行列を掛けて、そのまま使えるようにするため |
| `SetDefTransformMatrix`や`SetDrawScreen`で戻したカメラは、初期化直後のカメラと少し違う | 初期化直後と同じ状態に戻す | 既定の状態を1つにするため |

### 座標の変換

| DxLib | dxrust | 理由 |
|---|---|---|
| `ConvWorldPosToScreenPos`、`ConvWorldPosToScreenPosPlusW`、`ConvScreenPosToWorldPos`、`ConvScreenPosToWorldPos_ZLinear`、`CheckCameraViewClip`とその派生、`GetBillboardPixelSize`は、`SetTransformToWorld`の行列も掛ける | 掛けない。ローカル座標を変換するには`transform_position`を使う | 名前どおりにワールド座標を扱い、`ConvWorldPosToViewPos`と揃えるため |
| 変換できないとき、全成分が-1の座標や、無限大を含む座標を返す | `None`を返す | 失敗と正しい結果を区別するため |
| `GetTransformPosition`は、視点の後ろの座標にも成功を返し、上下左右が反転した位置を求める | `None`を返す | 映らないものを、画面の中にあるように扱わないようにするため |
| `ConvScreenPosToWorldPos_ZLinear`は、奥行きを二分探索で近似する | 式で求める | 誤差をなくし、`set_transform_to_projection`で設定した射影行列でも使えるようにするため |
| `ConvScreenPosToWorldPos_ZLinear`は、Z座標を0から1に収める | 収めず、クリップ面の外側の位置を返す | `ConvScreenPosToWorldPos`と揃えるため |
| `SetUseRightHandClippingProcess`と`GetUseRightHandClippingProcess`で、視界の判定を右手座標系に対応させる | 設けない。常に、左手座標系と右手座標系のどちらでも正しく判定する | GPUと同じ計算で判定すると、区別がいらないため。原典では、設定しても、右手座標系で映る位置の多くを視界の外と判定する |
| 描く範囲を変えても、カメラを設定し直すまで視界の判定に反映しない | すぐに反映する | 描かれる範囲と判定を一致させるため |
| 描く範囲が空のときにカメラを設定すると、すべての座標を視界の中と判定する | 視界の外と判定する。範囲の縁に重なる座標だけは、中と判定する | 何も描かれないため |
| 描く範囲を空にすると、`GetTransformToAPIViewportMatrix`は以前の範囲の行列を返す | 空の範囲の行列を返す | 描かれる範囲と一致させるため |
| `CheckCameraViewClip`と`CheckCameraViewClip_Dir`は、非数を含む座標を視界の中と判定する | 視界の外と判定する | 描かれないため |
| `SetUseLarge3DPositionSupport`で、3D描画の座標の計算を`f64`に切り替える | 設けない。座標変換は常に`f64`で計算する | 設定し忘れによる誤差をなくすため。モデルの描画での扱いは、`u58-model-draw`で実装する |
| `SetDraw3DScale`は、0に近い値を1とみなす | 0と有限でない値を`Error`にし、ほかはそのまま使う | 指定した値と違う値を、黙って使わないため |

### 2D描画の変換行列

| DxLib | dxrust | 理由 |
|---|---|---|
| `SetTransformTo2D`の行列の3行目と3列目も使う。`SetDrawZ`の値と合わせた結果が0から1の外になると、描かれない | 3行目と3列目は使わない | 2D描画が、見えないZ座標のために消えるのを防ぐため |

## 色情報

| DxLib | dxrust | 理由 |
|---|---|---|
| `GetColor`は、画面の色数と画素形式に合わせた整数を返す | `get_color`は`ColorU8`を返す | 画面の色が常に各色8ビットで、変換が不要なため |
| `GetColor2`と`GetColor5`で色を成分に分ける | `ColorU8`のフィールドを読むか、`PackedFormat::decode`を使う | 成分を持つ型にしたため |
| `COLORDATA`がパレットと使わないビットのマスクも持つ | `ColorData`は形式だけを表す。パレットは`Palette`としてイメージが持ち、使わないビットは形式から求める。`SetColorDataNoneMask`はない | 矛盾した値を作れないようにし、形式を小さな値として比較、複製できるようにするため |
| `CreateColorData`は、重なったマスクや途切れたマスクも受け取る | `PackedFormat::new`が`ImageError::InvalidMask`を返す | 正しく変換できないため |
| 8ビット以下の色を詰めた形式を、マスクで作れる | 16、24、32ビットだけを作れる。8ビットはパレットだけ | 原典の描画と転送が対応していないため |
| 既定のパレットは、青の成分に緑のビットが混ざる | 赤3ビット、緑3ビット、青2ビットを、番号から正しく取り出す | 原典のビット位置の誤りのため |
| アルファを使わない既定のパレットと、グレースケールのパレットは、アルファが0 | 255 | アルファを使う形式に替えても、見えなくならないようにするため |

色の成分は、次の規則で変換します。原典は経路によって結果が異なるため、汎用の経路の式に統一しました。

- 幅を増やすとき: `値 * 変換先の最大値 / 変換元の最大値`を切り捨てる。原典の高速な経路の一部と`GetColor4`は左シフトだけを行い、白が白にならない。
- 幅を減らすとき: 右シフトする。劣化の緩和では、8ビットを超える成分を8ビット以下にするとき、先に8ビットに切り捨てる。原典は、10ビットなどの成分を詰めた形式では先に切り捨てない。
- 転送元にない成分: 最大値にする。原典は、経路によって0、1.0、未初期化の値、別の成分の値になる。
- 小数から整数: 0から1に収め、変換先が8ビット以下なら255、8ビットを超えるなら65535を掛けて切り捨て、必要な幅まで右シフトする。非数は0にする。8ビットを超える成分を詰めた形式に小数か16ビットの整数から変換するとき、原典は8ビットを経由するため、下位の精度が落ちる。`GetPixelBaseImage`は範囲外の値を収めない。
- 半精度: 非正規化数、無限大、非数を扱い、範囲を超えた有限の値は最大の有限値にする。原典は、これらを別の値に変える。
- `X1R5G5B5`などの使わないビット: 色を書くときと、別の形式から変換するときは、1にする。同じ形式どうしの転送では元の値を保ち、`clear_rect`では0にする。原典の高速な経路では、0や転送元のアルファになることがある。

原典の16ビット形式どうしの高速な経路には、緑の最下位ビットによって、アルファや緑の値がずれるもの(`R5G6B5`から`A1R5G5B5`など)があります。dxrustではずれません。

## 基本イメージ

| DxLib | dxrust | 理由 |
|---|---|---|
| `BASEIMAGE`が、圧縮形式、ミップマップ、キューブマップも表す | 画素を操作できる`BaseImage`と、それ以外の`TextureImage`に分ける | 多くの関数が、圧縮形式などを渡すと失敗するか暗黙に変換するため。型で防ぐ |
| 画素の読み書き、線、転送、アルファの変換では、圧縮形式を暗黙に展開する。塗りつぶしと円は、展開せずに画素とみなして書き込み、データを壊す | `TextureImage::convert_normal_format`で明示的に展開する | 重い処理が見えるようにし、データの破壊と範囲外への書き込みを防ぐため |
| `DerivationBaseImage`は、元のイメージのポインターを共有する。`Create…BaseImage`で作ったままのイメージでは、ミップマップの数の確認で失敗する | `derivation`は共有の借用、`derivation_mut`は排他的な借用を返す。どのイメージでも使える | 元のイメージの解放後に使えないようにするため |
| `ReleaseBaseImage` | `Drop` | 解放漏れと二重解放を防ぐため |
| 作成した直後の画素は不定 | 0 | 未初期化の値を読めないようにするため |
| 大きさが0でも作れる | `ImageError::InvalidSize`を返す | 使えないイメージに早く気付けるようにするため |
| `GetPixelBaseImageF`は、整数の形式を8ビットに変換してから255で割る | 成分の最大値で割る | 精度を落とさないため |
| アルファがない形式の`GetPixelBaseImage`は、アルファに0を返すか、何も書かない。アルファを使わないパレットでは、パレットの値を返す | 最大値を返す | 転送の結果と一致させるため |
| パレット形式の`FillBaseImage`は、赤の値をパレット番号とみなす | 最も近い色で塗る。番号で塗るには`fill_rect_pal_code`を使う | ほかの描画関数と動作をそろえるため |
| 塗りつぶし、線、円は、小数の形式では何も描かずに成功を返す。1画素が4バイト以下の小数の形式(1成分か2成分の半精度と、1成分の単精度)では、色によらず0を書く | どの形式にも描く | 描けないことに気付けないため |
| 24ビット形式の塗りつぶした円は、画素の3バイト目(`RGB8`では赤、`BGR8`では青)を書き換えない | 指定した色で描く | 原典の誤りのため |
| 矩形を左上と幅、高さで指定する | `Rect`で指定する | ほかの矩形と型をそろえるため |
| 塗る矩形が空か、イメージの右か下に外れていると-1を返す。左上の座標が負だと、反対側の端を切り抜かずに範囲外へ書くことがある | イメージに重なる部分だけを塗る。重ならなければ何もしない | 線や転送と動作をそろえ、範囲外への書き込みを防ぐため |
| 円の半径が負だと、輪郭は上下左右の4点だけを描き、塗りつぶしは範囲外へ書く | 半径を`u32`で受け取る | 無効な値を渡せないようにするため |
| パレットの関数は、パレットがない形式では-1を返すか、使われないパレットを読み書きして成功を返す | `ImageError::NotPalette`を返す | 失敗を区別するため |
| `ReverseBaseImage…`は、1画素が4バイトを超える形式では何もせずに成功を返す | どの形式も反転する | 反転していないことに気付けないため |
| `ReverseBaseImage`は、高さが奇数だと中央の行を左右に反転しない | 反転する | 原典の誤りのため |
| `CheckPixelAlphaBaseImage`は、小数の形式ではアルファがないと答える | アルファの値を調べる | 同上 |
| `ConvertPremulAlphaBaseImage`と`ConvertInterpAlphaBaseImage`は、小数の形式では何もしない | `ARGB8`に変換して処理する | ヘッダーの説明に合わせるため |

## 基本イメージの転送

| DxLib | dxrust | 理由 |
|---|---|---|
| 同じイメージの中でも転送できる | 転送元と転送先に別のイメージを渡す。同じイメージで行うには、先に複製する | 領域が重なったときの結果が不定になるのを、借用の規則で防ぐため |
| `GraphColorMatchBltVer2`に、ポインター、ピッチ、色情報と多数のフラグを渡す | `color_match_blt`にイメージと`ColorMatchBltOptions`を渡す | 範囲外の読み書きと、フラグの取り違えを防ぐため |
| `GraphColorMatchBltVer2`は、はみ出す矩形を確かめない | 重なる部分だけを転送する | 同上 |
| `BltBaseImageWithTransColor`の透過色が正しく働くのは、転送元が`ARGB8`、`XRGB8`、`RGB8`で、転送先が転送元と違う、成分を詰めた形式のときだけ。同じパレット形式どうしでは、透過色の青の値をパレット番号とみなして比べる。`GraphColorMatchBltVer2`では、反転すると無視する | どの形式でも、反転しても、転送元の精度で比べる | 指定が無視されるのを防ぐため |
| アルファの取得元にマスクや透過色を指定しても、転送元にアルファがあるか、どちらかが小数か1成分16ビットの整数の形式だと無視する | 指定した取得元を使う | 同上 |
| 赤をアルファとして使うとき、ビット幅の差を考慮しない | 転送先の幅に変換する | 原典では、アルファがほかの成分に混ざるため |
| アルファだけの転送は、転送先が小数か1成分16ビットの整数の形式だと色も書く | どの形式でも、色を0にする | 形式による差をなくすため |
| 劣化の緩和は、一部の成分の幅だけで要否を決め、マスクから取ったアルファには転送元のビットを使う | 成分ごとに決め、マスクから取ったアルファにはマスクのビットを使う | 幅が増える成分や無関係なビットで、値が変わるのを防ぐため |
| 小さいマスクの外側も読む | `ImageError::AlphaMaskTooSmall`を返す | 範囲外の読み込みを防ぐため |
| パレットへの転送が正しいのは、`ARGB8`など成分が8ビットの32ビット形式かパレット形式を反転せずに転送するとき、`RGB8`か`BGR8`を左端の列から反転せずに転送するとき、同じパレットを持つ同じ形式どうしのときだけ | どの形式からも、最も近い色を選ぶ | ほかの場合は、原典がパレット番号を正しく求めないか、何も書かないため |
| `BltBaseImageWithAlphaBlend`の転送元が`ARGB8`、`XRGB8`、`RGB8`、パレット以外の形式だと、何も描かずに成功を返す | どの形式も転送できる。転送先は`ARGB8`だけで、ほかは`ImageError::UnsupportedFormat`を返す | 描けないことに気付けないため |

## ソフトウェア画像

ソフトウェアイメージハンドルの関数の多くは、対応する基本イメージの関数を呼ぶだけなので、dxrustでは1組にまとめています。
画素の操作と転送の違いは「基本イメージ」と「基本イメージの転送」、読み込みと保存の違いは「画像ファイル」に書いたとおりです。

| DxLib | dxrust | 理由 |
|---|---|---|
| ハンドルと`BASEIMAGE`で、同じ処理の関数が2組ある | `SoftImage`は`BaseImage`の別名。関数は1組だけ | 同じ機能を2通りに書かずに済み、片方だけを受け取る関数もなくなるため |
| `DeleteSoftImage`と、全てを解放する`InitSoftImage` | `Drop`。全てを解放する関数はない | 使っている画像が、ほかの場所の呼び出しで無効にならないようにするため |
| 形式ごとに`Make…SoftImage`がある | `SoftImage::new`に`ColorData`を渡す | 形式を値として扱えるようにするため |
| `LoadARGB8ColorSoftImage`と`LoadXRGB8ColorSoftImage`は、読み込んだ後に形式を変える。変換に失敗しても成功を返す | `LoadImageOptions`の`color_data`で、どの形式にも変えられる。変換できなければ`Error`を返す | 同上。画素が不定のまま使われるのを防ぐため |
| `LoadSoftImage`は、圧縮形式のまま読み込むことがある | 常に展開する。圧縮形式のまま読むには`create_graph_image_to_file`を使う | 画素を操作できる形にするため |
| `…_Unsafe_XRGB8`と`…_Unsafe_ARGB8`は、ハンドル、形式、座標を確かめずに1画素を読み書きする | `color_rows`と`color_rows_mut`で、各行を`ColorU8`のスライスとして得る。形式は最初に1回だけ確かめる | 範囲外の読み書きを防ぎながら、速さを保つため |
| `DrawPixelSoftImage_Unsafe_XRGB8`は、使わないビットに0を書く | `color_rows_mut`は、`ColorU8`の`a`をそのまま書く | 値の変換を省くため。使わないビットは、読んだ色と、ほかの形式への変換に影響しない |
| `CheckPaletteSoftImage`は、1画素が1バイトなら`TRUE`を返す | `palette`は、パレットを持つ形式だけで`Some`を返す | 1バイトの成分が1つだけの形式と区別するため |
| `CheckAlphaSoftImage`は、アルファを使うパレットと、`ARGBF32`や`ARGBF16`で`FALSE`を返す | `ColorData::has_alpha`は、どちらも`true`を返す | 実際の形式と合わせるため |

## 圧縮形式とミップマップ

| DxLib | dxrust | 理由 |
|---|---|---|
| 全体のデータの大きさは、幅と高さを4で割った商から求め、ミップマップは4分の1ずつ小さくする | 段ごとの実際の大きさから、ブロックの数を切り上げて求める | 大きさが4の倍数や2の累乗でない画像で、データが足りなくなるため |
| キューブマップを展開すると、6面すべてが最初の面になる | 面を指定して展開する | 原典の誤りのため |
| `DXT2`と`DXT4`で、アルファで割る計算が異なる。`DXT2`は255を超えると桁があふれ、`DXT4`はアルファが0だと割らない | どちらも255に収め、アルファが0なら色も0にする | `ConvertInterpAlphaBaseImage`と結果をそろえるため |

## 画像ファイル

`CreateGraphImageOrDIBGraph`、`CreateGraphImageType2`、`CreateBaseImage`などの、ファイルとメモリ、`BASEIMAGE`と`BITMAPINFO`と`HBITMAP`の組み合わせは、
`Dx::create_base_image_to_file`、`create_graph_image_to_mem`、`create_dib_graph`などに分けています。`ReleaseGraphImage`は`Drop`、
`ReverseGraphImage`は`BaseImage::reverse_h`、`GetGraphImageFullColorCode`は`BaseImage::get_pixel`に当たります。

### 読み込みの設定

| DxLib | dxrust | 理由 |
|---|---|---|
| `SetUsePremulAlphaConvertLoad`で、乗算済みアルファへの変換を切り替える。透過色とアルファテストの設定にも従う | `LoadImageOptions`の`premul_alpha`と`trans_color`で指定する | 設定の戻し忘れを防ぐため |
| `SetUseConvertNormalFormatLoad`で、圧縮形式を展開するかを切り替える | 展開するときは`create_base_image_…`、しないときは`create_graph_image_…`を使う | 結果の型が決まるようにするため |
| `SetGraphDataShavedMode` | `ColorMatchBltOptions`と`DibGraphOptions`の`shaved_mode`で指定する | 設定の戻し忘れを防ぐため |
| `SetUseFastLoadFlag`は、16ビットの形式を指定してDIBを作るときだけに影響し、`FALSE`にすると指定を無視して24ビット(パレットを使う画像では8ビット)にする | 設けない。24ビットにするには`DibGraphOptions`で指定する | 名前と働きが合わないため |
| 登録した読み込み関数は、10個まで。途中の関数を取り消すと、空いた位置を呼び出して異常終了したり、後の関数を呼ばなくなったりする | 数に上限がなく、取り消しても残りの関数を順に使う | 原典の誤りのため |
| 登録した関数は、`STREAMDATA`から読む | `UserGraphLoadFunction`が、ファイル全体の内容をスライスで受け取る | 読み込み位置の管理をなくすため |
| 登録した関数と組み込みの形式は、どれかが失敗すると次を試す | 対応しない形式のときだけ次を試し、対応する形式で失敗すれば、そのエラーを返す | 壊れたファイルの原因が分かるようにするため |
| `CreateGraphImage_plus_Alpha`などは、アルファマスクを読めない原因を区別しない | ファイルがないときは`None`、ほかの原因では`Error`を返す | 壊れたマスクに気付けるようにするため |
| 乗算済みアルファへの変換を、アルファマスクの画像にも行う | 行わない。左右の反転だけを行う | アルファとして使う値が変わるのを防ぐため |
| アルファマスクの名前は、フォルダーの名前を含むパス全体の、最後の`.`の前に`_a`を付ける | ファイル名の中の最後の`.`だけを調べる。ファイル名の先頭の`.`は、拡張子とみなさない | `data.1/player`のような、拡張子のない名前を正しく扱うため |
| 画像の大きさを確かめない形式が多く、`int`の計算があふれることがある | 画素数が2の28乗(16384×16384)を超えると`ImageError::InvalidSize`を返す | 小さな壊れたファイルで、巨大なメモリを確保しないようにするため |
| `GetImageSize_File`と`GetImageSize_Mem`は、画像として読めなければ動画として調べる | 画像だけを調べる。動画は`u52-movie`で扱う | 動画の処理がまだないため |

### 形式ごとの違い

| DxLib | dxrust | 理由 |
|---|---|---|
| BMPの画素のデータが足りなくても、確かめずに範囲外を読む | `ImageFileError::Truncated`を返す | 安全のため |
| BMPの連長圧縮で、行の余白を超えても、確保した範囲の外まで書き込む | 画像からはみ出す画素を捨てる | 同上 |
| BMPの連長圧縮の位置の移動は、横を行の左端から数え、量を符号付きの値とみなす | 横は現在の位置から数え、量を符号なしの値とみなす | 形式の仕様に合わせるため |
| `BITMAPINFOHEADER`より大きいヘッダーのBMPでも、パレットを`BITMAPINFOHEADER`の直後から読む | ヘッダーの大きさに従う | 同上 |
| `BITMAPCOREHEADER`のBMPを正しく読めない | 読める | 古いツールが作るファイルのため |
| BMPの色のマスクがよく使われる組み合わせでなければ、GDIで24ビットに変換する。アルファのマスクは使わない | 成分のビットが連続していればどのマスクもそのまま使い、アルファのマスクがあるヘッダーではアルファも読む | 精度とアルファを失わないため |
| 右から左、上から下に並ぶTGAを、範囲外に書き込みながら読む | 左右を反転する | 原典の誤りのため |
| パレットを使う連長圧縮のTGAでは、末尾の26バイトを常にフッターとみなして読まない | データの終わりまで読む | フッターのないファイルを読めるようにするため |
| パレットを使わないTGAにパレットが付いていると、それを画素として読む | パレットを読み飛ばす | 仕様に合わせるため |
| 幅か高さが32768を超えるTGAを読まない | 画素数の上限を超えなければ読む | ほかの形式と制限をそろえるため |
| TGAのパレットの範囲を確かめない | 範囲の外の番号の画素は0にする | 範囲外の読み書きを防ぐため |
| DDSの`D3DFMT_R5G6B5`を、緑を5ビット、青を6ビットとして読む | 正しいマスクで読む | 原典の誤りのため |
| DDSの`D3DFMT_R3G3B2`を、色のないパレットの画像として読む | 256色のパレットに変換する。ミップマップがあれば、最も大きい画像だけを読む | 色を失わないため |
| 1バイトの成分を2つ並べたDDSの、赤が`0xff00`、緑が`0x00ff`というマスクを、逆の順に読む | マスクのとおりに読む。DxLibで保存した2成分のDDSを読むと、赤と緑が入れ替わる | 形式の仕様に合わせるため |
| 圧縮形式のDDSのミップマップの大きさを、4の倍数に切り上げた幅と高さから求める | 元の幅と高さを半分にして求める | 形式の仕様に合わせるため |
| 圧縮形式でないDDSのミップマップのデータが途中で終わると、読めた段だけを使う | `ImageFileError::Truncated`を返す | 欠けたデータを正しいものとして扱わないため |
| DDSのミップマップの数が多すぎても確かめない | `ImageError::InvalidMipMapCount`を返す | 不正な値を後の処理に渡さないため |
| DDSの立体テクスチャ、配列、一部の面だけのキューブマップを、最初の1枚の画像として読む | `ImageFileError::Unsupported`を返す | 内容の一部を黙って捨てないため |
| 1行のバイト数の指定が小さすぎるDDSを、そのまま重なった行として読む | 行の間に余白がないものとして読む | 正しい値を書かないツールがあるため |
| 基本イメージ形式の画素を読めなくても、画素のないイメージを成功として返す | `ImageFileError::Truncated`を返す | 無効なポインターを使わないようにするため |
| メモリにあるPNGのCRCを確かめない | 使わないチャンクも含めて確かめ、合わなければ`ImageFileError::InvalidData`を返す | 壊れたデータを正しいものとして扱わないため |
| インターレースを使う、8ビット未満のグレースケールのPNGを、値を8ビットに広げずに読む。画像が暗くなる | 最大の値が255になるように広げる | 原典の誤りのため |
| インターレースを使うグレースケールのPNGで、透明にする色の指定を読まず、黒を透明にする | 指定した色を透明にする | 原典の誤りのため |
| 16ビットのPNGで、透明にする色と上位の8ビットだけを比べることがある | 16ビットのまま比べる | 似た色が透明になるのを防ぐため |
| 終わりのマーカーがないJPEGを、画素が足りなければ残りを灰色などで埋めて読む | `ImageFileError::Truncated`を返す | 欠けたデータを正しいものとして扱わないため |
| 横の比率が3の成分があるなど、色の成分の間引き方が珍しいJPEGを読む | WICで読めるかを試し、読めなければ`ImageFileError::Unsupported`を返す | 使うクレートが対応せず、使われることも少ないため |
| TIFFの圧縮したデータが壊れているか足りなくても、読めた部分だけを使って成功を返す | `ImageFileError::InvalidData`を返す。G4の終わりの符号の後で省かれた行は、原典と同じく白とみなす | 欠けたデータを正しいものとして扱わないため |
| タイルに分けたTIFFは、libtiffの処理では読めず、WICで読む | 組み込みの処理で読む | 環境によって結果が変わるのを防ぐため |
| 16ビットのグレースケールのTIFFでは、アルファを使わない | 使う | ほかのビット数とそろえるため |
| 成分が2つのJPEGを、正しくない画素で読む | `ImageFileError::Unsupported`を返す。先にWICで読めるかを試す | 原典の誤りのため |
| CMYKのJPEGの色を、切り捨てで計算する | 四捨五入で計算する。色が1だけ異なることがある | 使うクレートの計算に従うため |
| TIFFの赤、緑、青に、アルファを掛けた値を返す。半透明の部分が、重ねると暗くなる | アルファを掛けていない値に直して返す。`premul_alpha`で、掛けた値に変換できる | ほかの形式とそろえるため |
| 16ビットのフルカラーのTIFFを、四捨五入で8ビットに狭める | 上位の8ビットを使う。色が1だけ異なることがある | ほかの形式とそろえるため |
| TIFFの向きのうち、縦と横を入れ替えるものを、入れ替えずに読む。上下を反転する向きでは、複数のストリップに分かれた画像の行の順が崩れる | どの向きも、表示する向きに直して読む | 仕様に合わせるため |
| TIFFは、libtiffが対応する形式を読む | YCbCrの間引き、CIE L\*a\*b\*、浮動小数点、古い方式のJPEG圧縮などは、WICで読めるかを試す。WICは向きを直さない | 使われることが少ないため |
| WICで読む画像の大きさを確かめない | ほかの形式と同じ上限を使う | 巨大なメモリを確保しないようにするため |
| WICで読んだ画像の形式に、赤と青の順が異なるもの(`ABGR8`など)がある | 24ビットは`RGB8`、アルファのない32ビットは`XRGB8`、ほかは`ARGB8`にする | 後の処理を単純にするため |

### 保存

| DxLib | dxrust | 理由 |
|---|---|---|
| `SaveBaseImageToBmp`は、16ビットの形式の成分を左シフトだけで8ビットに広げる。最大の値が255にならない | 最大の値が255になるように広げる | 読み込みや転送と結果をそろえるため |
| `SaveBaseImageToBmp`は、成分を並べた形式では、何も書かずに成功を返す | 24ビットに変換して保存する | 保存されていないことに気付けないため |
| `SaveBaseImageToDds`は、パレットを使う形式を、パレットを捨てて書く | `ARGB8`か`XRGB8`に変換する | 色を失わないため |
| `SaveBaseImageToDds`は、1バイトの成分を2つ以上並べた形式で、成分の順と違うマスクを書く | 成分の順に合うマスクを書く | ほかのソフトウェアで赤と青などが入れ替わるため |
| `SaveBaseImageToDds`は、圧縮形式を正しく保存できない | `save_texture_image_to_dds`で、ミップマップとキューブマップも保存する | 圧縮形式を確かめずに、1画素が4バイトの画像として扱う誤りのため |
| 保存に失敗しても、成功を返すことがある | `ImageFileError::Save`を返す | 失敗に気付けるようにするため |
| `SaveBaseImageToPng`の圧縮率と`SaveBaseImageToJpeg`の画質は、範囲外の値をそのままライブラリに渡す | `CoreError::InvalidArgument`を返す。画質の0は、原典と同じく1とみなす | 誤りに気付けるようにするため |
| `SaveBaseImageToJpeg`の`Sample2x1`は効果がなく、指定しない場合と同じく4:2:0で保存する | `JpegSampling`で、4:4:4、4:2:2、4:2:0を選べる | 原典の誤りのため |
| JPEGの符号化の計算はlibjpegによる | `jpeg-encoder`による。量子化表は同じだが、色の値とファイルの大きさはわずかに異なる | Rustのクレートを使うため |

### Exif情報

| DxLib | dxrust | 理由 |
|---|---|---|
| `ReadJpegExif`は、大きさを調べる呼び出しと、データを受け取る呼び出しに分かれる | `Dx::read_jpeg_exif`が`Vec<u8>`を返す | 大きさの不足を防ぐため |
| Exif情報がない場合も、ファイルを読めない場合も-1を返す | Exif情報がなければ`None`、ほかの原因では`Error`を返す | 原因が分かるようにするため |
| 最初の`APP1`マーカーがExif情報でなければ、後にあっても見つけない | 画素のデータの前にあるすべてのマーカーを調べる | XMPが先に入っているファイルのため |

### GDIのビットマップ

| DxLib | dxrust | 理由 |
|---|---|---|
| `HBITMAP`を返し、利用者が`DeleteObject`で解放する | `DibGraph`を返し、破棄すると解放する | 解放漏れと二重解放を防ぐため |
| `CreateDIBGraphToMem`に、`BITMAPINFO`とポインターを渡す | `conv_bitmap_to_graph_image`で確かめてから、`DibGraph::new`に渡す | データの大きさを確かめるため |
| `CreateBmpInfo` | `BaseImage::from_raw`と`conv_graph_image_to_bitmap`を使う | 同じ機能のため |
| 指定した形式の色数が元の画像の色数に合わないと、指定と違う形式になることがある | 指定した形式にするか、`Error`を返す | 結果の形式を予測できるようにするため |
| `ConvBitmapToGraphImage`は、下の行から並ぶデータ、パレット、連長圧縮を、GDIで24ビットに変換する。上の行から並ぶ、`BI_RGB`の32ビットのデータでは失敗する | どれも読め、パレットを使う形式は`PAL8`のままにする | 元の形式を保ち、`Dx`とGDIに頼らないため |
| `ConvGraphImageToBitmap`と`ConvBitmapToGraphImage`は、コピーを省いて元のポインターを返せる | 常に新しいデータを返す | 元のデータの解放後に使えないようにするため |

## フォント

| DxLib | dxrust | 理由 |
|---|---|---|
| `SetFontCacheCharNum`、`SetFontCacheTextureColorBitDepth`、`SetFontCacheUsePremulAlphaFlag`、`SetFontUseAdjustSizeFlag`で設定してから、フォントを作る | `FontOptions`の項目として、フォントごとに渡す | ほかの場所で変えた設定に、影響されないようにするため |
| 縁の有無を主にフォントの種類で、太さを別の引数で指定する。`ChangeFontType`では、縁の太さを変えられない | `edge_size`だけで指定し、0なら縁を付けない。`change_font_type`も縁の太さを受け取る | 縁がないのに太さがある、という組み合わせをなくすため |
| `-1`で既定値を選ぶ | `FontOptions`の既定値を使うか、`None`を渡す | 特別な値を使わないため |
| `DX_CHARSET_UTF8`は`DX_CHARSET_DEFAULT`と、`DX_CHARSET_ISO_IEC_8859_15`は`DX_CHARSET_WINDOWS_1252`と同じ文字セットになる | `CharSet::Default`と`CharSet::WesternEuropean`にまとめる | 結果が同じで、文字列には常に`&str`を使うため |
| 範囲の外の大きさや太さ、空の名前や長すぎる名前も受け取る | `CoreError::InvalidArgument`を返す。大きさは1から4096まで(アンチエイリアスが8×8倍なら2048まで、16×16倍なら1024まで)、太さは0から10まで、名前はUTF-16で31文字まで | 意図と違うフォントができるのを防ぐため |
| 指定した名前のフォントがなくても、`GetFontNameToHandle`は指定した名前を返す | 実際に使っているフォントの名前を返す | 別のフォントで代用されたことに気付けるようにするため |
| 名前を指定しなければ`ＭＳ ゴシック`を使い、ないときは、GDIが選ぶフォントに任せる | `MS Gothic`、`BIZ UDGothic`、`Yu Gothic`、`Meiryo`の順に探し、どれもないときに任せる | 日本語を表示できるフォントを、できるだけ使うため |
| 文字セットを省略すると、OSの言語の文字セットを使う。名前を指定したときは、列挙した名前と完全に一致し、その文字セットを持つ場合だけ使う | 名前を省略したときと、指定した名前のフォントがShift-JISの文字セットを持つときは`CharSet::ShiftJis`、ほかは`CharSet::Default`にする | OSの言語や、フォントの名前の言語によって、結果が変わらないようにするため |
| 既定のフォントを作れないと、内蔵の8×8画素の画像で代用する | `Error`を返す | 失敗に気付けるようにするため |
| 既定のフォントの設定を変えるたびに、フォントを作り直す | 次に使うときに作り直す。フォントを作れないときのエラーも、そのときに返す | 続けて設定を変えても、1回で済むようにするため |
| `DeleteFontToHandle`と`InitFontToHandle`で削除する。`SetFontLostFlag`と`CheckFontHandleValid`で、削除されたかを調べる | `Font`のすべての複製を破棄すると解放する。`change_font_from_handle`に渡したフォントは、既定のフォントである間は残る | 解放した後の使用を防ぐため。使用中のフォントは必ず有効なので、調べる必要もない |
| `SetFontCharCodeFormat`と`SetFontCharCodeFormatToHandle` | 設けない | 文字列には`&str`を使うため |
| `EnumFontName`などは、コールバックか、固定長の文字列の配列で名前を返す | `Vec<String>`を返す | 名前の数や長さによる打ち切りをなくすため |
| `EnumFontName`の`JapanOnlyFlag`は、文字体系の名前が「日本語」か「日文」のものを選ぶ | Shift-JISの文字セットを持つものを選ぶ | 文字体系の名前は、OSの言語によって変わるため |

### 字形

| DxLib | dxrust | 理由 |
|---|---|---|
| `SetFontCacheToTextureFlag`で、字形をテクスチャに置くか、メモリに置くかを選ぶ | 選べない。`Font`は字形をメモリに持ち、描画に使うときにテクスチャにも置く | メモリに置く方式は、ハードウェアで描画しない場合のもので、ここでは常にハードウェアで描画するため |
| `FontBaseImageBlt`は、テクスチャを使わないフォントでは失敗する | どのフォントでも使える。描画しない設定(`not_draw`)でもよい | 同上 |
| 保存する文字の数を指定すると、テクスチャに並ぶ数まで増やす | 指定した数にする。上限は、DxLibと同じく2024文字と、テクスチャに並ぶ数 | 指定どおりに動くようにするため |
| 1文字の枠より大きい字形は、隣の文字の枠にはみ出すことがある | そのままの大きさで持つ | 字形が欠けたり、混ざったりするのを防ぐため |
| 64段階の濃さをアルファにする式が、縁の有無や乗算済みアルファの使用によって異なり、最も濃い画素が252になることがある | 常に`濃さ×4−1`とし、最も濃い画素を255にする | 文字の中を完全に不透明にし、設定で濃さが変わらないようにするため |
| 乗算済みアルファにすると、16段階の濃さのアルファが、使わない場合と異なることがある | 同じアルファにする | 同上 |
| 16×16倍のアンチエイリアスで32ビットの形式にすると、縁を重ねる計算で256で割るため、縁が完全に不透明にはならない | 255で割り、本体が最も濃い画素の縁は、ほかの種類と同じく0にする | 種類によって、縁の見え方が変わらないようにするため |
| 16×16倍のアンチエイリアスで16ビットの形式にすると、濃さを正しく縮められない | 16段階に縮める | 原典の誤りのため |
| 画像のない文字は、空白を除き、4倍から16倍のアンチエイリアスでは、次の文字までの幅が4倍から16倍になる | ほかの文字と同じように縮める | 原典の誤りのため |
| 拡大した文字の幅が32767画素を超えると、桁があふれて、誤った値になる | `FontError::Glyph`を返す。通常の幅の文字では、大きさの上限により起きない | 誤った結果に気付けるようにするため |
| 1倍のフォントの`GetFontAscent`は、実際より1大きい値を返す | 実際の値を返す | 原典の四捨五入の誤りのため |
| 点の並びでできたフォント(`System`など)にアンチエイリアスを指定すると、4倍から16倍の種類では、文字が拡大されたままになるか、別のフォントで代用される | 指定した大きさの、元のフォントを使い、2段階で描く | 指定したフォントを、指定した大きさで使うため |
| 点の並びでできたフォントでは、`GetFontCharInfo`が空白にも画像の大きさを返す | 0を返す | ほかのフォントと同じ結果にするため |
| 基本多言語面の外の文字の字形を、`GetCharacterPlacement`で探す | 異体字と同じく、Uniscribeで探す | 字形を探す方法を、1つにまとめるため |
| `FontBaseImageBlt`は、文字列の最初の文字の異体字の番号を、すべての文字に使う | 文字ごとの番号を使う | 原典の誤りのため |
| `FontCacheStringDrawToHandle`は、メモリに字形を置くフォントでだけ、8、16、32ビットの形式に描ける | どのフォントでも、どの形式にも描ける | 字形の置き場所を選べず、制限する理由がないため |
| `FontCacheStringDrawToHandle`は、256で割って切り捨てる計算で混ぜる。描画先のアルファは考えない | 255で割り、最も近い値にする。描画先にアルファがあれば、アルファを持つ色どうしを重ねる | 完全に不透明な画素を、指定した色にするため |
| `FontCacheStringDrawToHandle`は、8ビットの形式には、色の番号をそのまま書く | 最も近い色の番号を書く | 色の指定の意味を、ほかの形式と同じにするため |
| `FontCacheStringDrawToHandle`は、描いた大きさをポインターで返し、高さに、最後の行の文字の高さを含めない | 幅と高さの組を返し、最後の行の文字も含める | 描いた範囲を正しく表すため |
| `BltStringSoftImage`系と`BltStringSoftImageToHandle`系を、別の関数にする | `font_base_image_blt`と`font_base_image_blt_to_handle`を使う。`SoftImage`は`BaseImage`の別名である | 同じ機能のため |

### 文字列の描画

| DxLib | dxrust | 理由 |
|---|---|---|
| `Draw〇〇FormatString`系に、`printf`形式の書式と引数を渡す。長さを渡す`Draw〇〇NString`系がある | 1つの関数に、`&str`や`format_args!`の値など、`Display`を実装する値を渡す | 書式と引数の型の間違いをコンパイル時に見つけ、文字列の長さの指定を不要にするため |
| `EdgeColor`を省略すると黒になる | 色の引数を`StringColor`にする。`ColorU8`を渡すと縁は黒に、組を渡すと、本体と縁の色になる | 省略できる引数がないため |
| `ExRateX`と`ExRateY`を別々の引数にし、`DrawRotaString`では、さらに回転の中心、角度、`VerticalFlag`も引数にする | 拡大率は横と縦の組で渡し、回転の指定は`RotaStringOptions`にまとめる | 引数の順の間違いを防ぐため |
| `DrawNumberToI`の`RisesNum`に基数を渡す。範囲を確かめず、`_itow_s`に渡す | 名前を`radix`とし、2から36までの範囲になければ`CoreError::InvalidArgument`を返す | 意味が分かる名前にし、誤った値に気付けるようにするため |
| `DrawNumberPlusToI`と`DrawNumberPlusToF`は、説明が1792文字を超えると失敗する | 長さの制限はない | 固定長の領域を使わないため |
| 色のアルファを使わない | 不透明度として使う。ブレンドモードを使わない設定でも、255未満なら混ぜる。画像の描画の色と同じ扱いにする | `ColorU8`のアルファを、ほかの関数と同じ意味にするため |
| `DX_BLENDMODE_INVSRC`では、白い字形の画像の色を反転するため、指定した色によらず黒になる | 指定した色を反転する | 文字の色を反転する、という意味になるようにするため |
| `SetTransformTo2D`で変換行列を設定すると、縦書きの文字列が横書きになる | 縦書きのまま変換する | 原典の誤りのため |
| `DrawExtendVStringF`の2行目以降は、右に進む | 整数の座標の版と同じく、左に進む | 原典の誤りのため |
| `DrawExtendVString`の行の位置の補正に、横でなく縦の拡大率を使う | 横の拡大率を使う | 原典の誤りのため |
| `DrawExtendString`と`DrawExtendVString`の整数の版では、`SetFontUseAdjustSizeFlag`による行の位置の補正の端数を切り捨てる | 切り捨てない | 小数の版と同じ位置に描くため |
| `DrawRotaString`では、`SetFontUseAdjustSizeFlag`による高さの補正を、文字列と一緒に回転しない | 一緒に回転する | 角度によって、文字列の位置がずれるのを防ぐため |
| `DrawModiString`の縦書きでは、2行目以降が描かれない | 見える文字がある最後の行の左端までを、四角形に合わせる | 原典の誤りのため |
| `DrawModiString`は、大きさのない文字列では失敗する | 何も描かず、`Ok`を返す | 空の文字列は、ほかの関数でも失敗にしないため |
| `DrawModiString`は、文字列を一時的な画面に描いてから、それを変形する | 字形を直接変形する | 描画先の切り替えと、余分なメモリを省くため |
| `DrawModiString`では、文字どうしが重なると、アンチエイリアスのフォントでは、後の文字の枠の透明な部分が、前の文字を消す。乗算済みアルファのフォントでは、文字ごとに縁、本体の順に重ねる | 重なった文字も混ぜる。どのフォントでも、すべての縁の上に、すべての本体を重ねる | 字間を詰めても文字が欠けず、フォントの種類で結果が変わらないようにするため |
| `DrawModiString`では、輝度(`SetDrawBright`)が2回掛かる | 1回だけ掛ける | 原典の誤りのため |
| `DrawModiString`は、末尾の、見える文字がない行も、行の並ぶ向きの範囲に含めることがある | 行の並ぶ向きの範囲は、見える文字がある最後の行までにする | 末尾の改行で、文字の大きさが変わらないようにするため |
| `Draw〇〇StringToZBuffer`は、`SetUseZBufferFlag`が`FALSE`なら、何も書き込まない | 設定によらず書き込む | 書き込むための関数が、何もしないことを防ぐため |
| `Draw〇〇StringToZBuffer`でも、`SetZBias`の設定が書き込む値に加わる | 使わない | 書き込む値を、`WriteZMode`だけで決めるため |
| 1文字の枠より大きい字形は、欠けるか、隣の文字の一部が見える | 字形の大きさに合わせて場所を取り、欠けずに描く | 文字を正しく描くため |
| 1回の描画で、キャッシュに入る数より多い文字は、途中でキャッシュを書き換えながら描く。キャッシュの大きさは、フォントを作るときに決まる | 字形のテクスチャは、必要に応じて2048×2048まで大きくし、入らなくなれば、描画済みの分を描いてから空にする。`cache_char_num`は、メモリに持つ字形の数だけを決める | 使わないメモリを確保しないようにするため |
| `DX_DRAWMODE_ANISOTROPIC`で縦横の一方だけを縮小すると、隣の字形の一部が混ざることがある | 文字列の描画では、`DrawMode::Bilinear`と同じ補間をする | 字形を集めたテクスチャでは、異方性フィルターが隣の字形まで読むため |
| 座標や拡大率、角度が有限でなくても受け取る | `CoreError::InvalidArgument`を返す | 計算の誤りに気付けるようにするため |

### 画面へのログ出力

`printfDx`などの関数です。

| DxLib | dxrust | 理由 |
|---|---|---|
| `printfDx`は書式と引数を渡す。`putsDx`は、改行するかを`NewLine`で選ぶ | どちらも`Display`を実装する値を渡す。`puts_dx`は常に改行し、改行しない場合は`printf_dx`を使う | 同じ機能を1つにまとめるため |
| `SetLogDrawArea`で範囲を狭めても、画面の幅で折り返す。幅や高さが0なら、画面の全体になる | 範囲の幅で折り返す。画面の全体は`None`で表し、空の範囲は`CoreError::InvalidArgument`を返す | 範囲からはみ出すのを防ぐため |
| 覚えておく行の数は画面の高さから、描く行の数は範囲の高さから決める。1行も入らなければ何も描かない。範囲を狭めるか文字を大きくして、描ける行が覚えている行より少なくなると、古い行から描く | どちらも範囲の高さから決める。少なくとも1行を描き、いつも最後の行までを描く | 新しい行が見えなくなるのを防ぐため |
| 文字の幅を、`SetLogFontHandle`のフォントでなく、専用のフォントで測る | 描くフォントで測る | 折り返す位置を、描いた結果に合わせるため |
| 文字の数の上限で折り返すと、次の行の幅を数え違う。1文字も入らない幅では、空の行ができる | 正しく数え、1行に少なくとも1文字を並べる | 原典の誤りのため |
| 1行の文字の数の上限(255)を、UTF-16の単位で数える。異体字の番号は、別の文字として扱う | 文字の数で数え、異体字の番号は前の文字と一緒にする | 文字の途中で折り返さないようにするため |
| `SetLogFontSize`に0を渡すと、0で割る。負の値を渡すと、16になる | `FontOptions::size`の範囲になければ、`CoreError::InvalidArgument`を返す | 異常終了を防ぐため |
| 描画先と、アルファテスト、変換行列などの設定の影響を受ける | 常に裏画面に、既定の設定で描く | 動作の確認に使う文字列が、設定によって見えなくなるのを防ぐため |
| 描画に失敗しても、分からない | `screen_flip`が、画面を表示してから、`Error`を返す | 失敗に気付けるようにするため |

## 3Dモデル

`MV1DeleteModel`は`Drop`、`MV1InitModel`は`Model`の値をすべて破棄することに当たります。
名前に`WithStrLen`が付く関数は、長さを持つRustの文字列で同じことができるため、設けません。

### 読み込みと作成

| DxLib | dxrust | 理由 |
|---|---|---|
| `MV1SetLoadModel…`で、以後の読み込みの設定を変える | `LoadModelOptions`で、呼び出しごとに指定する | 設定の戻し忘れを防ぐため |
| 法線を滑らかにする角度の範囲を確かめない | 0からπの外なら`CoreError::InvalidArgument`を返す | 誤りに気付けるようにするため |
| `MV1SetLoadModelTriangleListUseMaxBoneNum`の0は、既定値を表す | 0を受け付けない。既定値の54は、`LoadModelOptions::default`で得られる | 設定を呼び出しごとに指定するので、元に戻す値が要らないため |
| `MV1LoadModelFromMem`に、読み込みと解放の2つの関数を渡す | `Option<Vec<u8>>`を返すクロージャーを1つ渡す | 解放漏れを防ぐため |
| `MV1CreateSimpleModel`の頂点は`VERTEX3D` | `ModelVertex`。`spc`、`su`、`sv`はない | `spc`は使われず、2組目のテクスチャ座標は、作られる材質が使わないため |
| `MV1CreateSimpleModel`は、頂点にない番号を確かめない | `ModelError::InvalidSource`を返す | 範囲外の読み取りを防ぐため |
| `MV1CreateSimpleModel`に渡した画像を利用者が削除すると、モデルの画像が無効になる | モデルが画像を共有し、`Graph`を破棄しても使える | 使えない画像を参照しないようにするため |
| `MV1CreateCloneModel`は、`PostRotate`(回転の後に掛ける回転)を`PreRotate`として写し、ディフューズ、スペキュラ、法線以外のテクスチャの層を写さず、その時点の読み込みの設定を適用し直す | 元のモデルと同じ内容にする | 原典の誤りのため |
| `MV1CreateCloneModel`は、テクスチャの画像をファイルの内容から作り直す | 画像を複製する。`create_simple_model`に渡した画像は共有する | ファイルの内容を持ち続けないため |

### テクスチャ

| DxLib | dxrust | 理由 |
|---|---|---|
| 幅と高さを、2のべき乗に拡大する。最大のテクスチャの半分の大きさは超えない | 大きさを変えない。デバイスが扱える大きさを超えると`ImageError::InvalidSize`を返す | 画像がぼやけるのを防ぐため。機能レベル10.0未満のデバイスでは、2のべき乗でない画像にミップマップを使わない |
| 色とアルファの画像の大きさが違い、拡大縮小するとき、右と下の端では画像の範囲外を読む | 端の画素を使う | 安全のため |
| 180度回転する設定は、圧縮形式の画像では効果がない | 展開して回転する | 原典の誤りのため |
| 色の画像の代わりに白い画像を使ったことを記録しない | アルファの画像と同じく、ログに記録する | 原因が分かるようにするため |
| `_a`を付けた名前を、`\\`、`:`、`.`で区切って作る | `/`でも区切る | `/`で区切った名前を正しく扱うため |

### MV1ファイルの読み込み

| DxLib | dxrust | 理由 |
|---|---|---|
| ファイルの中の位置、個数、番号を確かめない | 正しくなければ`ModelError::Corrupted`を返す | 範囲外の読み書きと、巨大なメモリの確保を防ぐため |
| フレームの子や兄弟、合計などの、ほかの値から決まる情報も、ファイルの値を使う | フレームの親と順序などから計算し直す | 矛盾した値を使わないようにするため |
| 圧縮された頂点と、読む処理のない種類のキーを、読み飛ばすか誤って読む | `ModelError::Unsupported`を返す | 誤った内容で続けないため |
| 頂点の重みの数がファイルの`MaxBoneBlendNum`と同じだと、重みの終わりを表す値を置かず、続くデータも重みとして扱う。保存するときは、その個数をそのまま記録する | その個数で終わりとみなして読む。保存するときは、終わりを表す値の分を加えた個数を記録する | 範囲外を読まず、保存したファイルをDxLibでも正しく読めるようにするため |
| 値の記録がない法線を、ファイルの個数だけ作る | 頂点が使う法線だけを作る | 個数だけが大きいファイルで、大量のメモリを使わないようにするため |
| 法線のないフレームが1つでもあると、`AutoCreateNormal`が付いたすべてのフレームに、面の法線を加える。記録された法線があれば、それに加える | 法線のないフレームだけで、面の法線から作る | 正しい法線を変えないため |
| 対象のフレームがない剛体を持つモデルを読むと、異常終了する | 読める | 原典の誤りのため |

### 法線の計算と頂点の統合

| DxLib | dxrust | 理由 |
|---|---|---|
| 接線と従法線の計算で、テクスチャ座標の面積が0の面からも、0で割った値などを加える | その面を除いて計算し、決まらなければ、法線に垂直な向きを選ぶ | 不正な値を防ぐため |
| 接線と従法線をメッシュごとに計算し、複数のメッシュが使う法線では、最後のメッシュの結果だけが残る | フレームのすべてのメッシュから計算する | 結果がメッシュの順序によらないようにするため |
| 3つ以上の面が1つの辺を共有するとき、つなぐ面が、頂点の周りをたどる順序で決まる | 表裏の向きがそろう面のうち、向きが最も近い組から順につなぐ。表と裏の面をそれぞれ64個ずつに区切り、その中だけで比べる | 結果を予測でき、計算の時間も抑えられるようにするため |
| `MV1SetLoadModelPositionOptimize`は、MV1ファイルの読み込みで、0と-0の座標を別のものとみなす | 同じとみなす | 値が等しいため |
| `MV1SetLoadModelPositionOptimize`は、MV1ファイルの読み込み以外(`MV1CreateSimpleModel`など)では、座標を比べる条件が誤っていて、ボーンの重みが同じ頂点を、離れていてもすべて1つにまとめる | 座標も同じ頂点だけをまとめる | 原典の誤りのため |
| MV1ファイルの読み込み以外では、法線があって計算し直さないとき、接線と従法線を作らない | テクスチャ座標があれば、常に作る | 法線マップを使う描画で、設定によらず同じ結果にするため |
| 角が4つ以上の面を分けた三角形のうち、2つ目以降をすべての面の後ろに並べる | 元の面の順に並べる | 面の順を保つため |
| 角が5つ以上の面を、両端の角から交互に三角形に分ける | 最初の角を共有する三角形に分ける | 処理を簡単にするため。4つの角の面は、へこんでいるときも含めて、DxLibと同じ三角形に分ける |
| `MV1SetLoadModelNotEqNormalSide_AddZeroAreaPolygon`は、辺を共有する面のすべての組を、法線の番号で比べる。3つ以上の面が共有する辺では、すべての組の間に面を加える | 法線の値で比べ、3つ以上の面が共有する辺では、並び順で隣り合う面の間だけに加える | 見えない面を増やしすぎず、面の数の2乗に比例する時間がかからないようにするため |
| 1つの面が使うボーンの数が、`MV1SetLoadModelTriangleListUseMaxBoneNum`の値を超えると、処理が終わらない | ボーンの数に上限のない頂点の形式を使う | 原典の誤りのため |

### MV1ファイルの保存

| DxLib | dxrust | 理由 |
|---|---|---|
| ファイルを書き込めなくても、成功を返す | `ModelError::Save`を返す | 失敗に気付けるようにするため |
| `MV1SetNotSaveTopFrameName`で、以後の保存で除くフレームの名前を設定する | `SaveMv1Options::not_save_top_frame_name`で、呼び出しごとに指定する | 設定の戻し忘れを防ぐため |
| 名前を設定しなくても、条件に合えば、名前が空の最上位のフレームを除く | 指定したときだけ除く | 意図しない変更を防ぐため |
| 最上位のフレームを除くと、ライトとアニメーションが使うフレームの番号が、除く前のままになる | 番号を付け直す | 原典の誤りのため |
| 位置、法線、テクスチャ座標、アニメーションのキーを整数に直すとき、小数点以下を切り捨てる | 四捨五入する | 誤差を小さくするため。ボーンの重みは、合計が1を超えないように、DxLibと同じく切り捨てる |
| 位置を16ビットで記録するとき、幅が0の軸では0で割る | 0を記録する | 不正な値を防ぐため |
| 頂点のないメッシュがあると、範囲の外のメモリを読み、異常終了することがある | 保存する | 原典の誤りのため |
| 剛体だけがあり、ジョイントがないモデルの物理演算の情報を保存しない | 保存する | 情報を失わないため |

## ベクトルと行列

`f32`版と`f64`版(末尾が`D`の関数)は、`Vector3<T>`などの1つの定義にまとめ、`Vector`と`VectorD`のような別名を付けています。
`VectorAdd`と`VAdd`のような同じ機能の関数も、1つの演算子かメソッドにまとめています。

| DxLib | dxrust | 理由 |
|---|---|---|
| `VNorm`は、長さが約0.0003(`VNormD`は約0.00003)より短いと全成分が-1のベクトルを返す。`VectorNormalize`は0で割る | `normalize`は、長さが0か有限でないときだけ`None`を返す | 短いベクトルにも向きがあり、失敗と正しい結果を区別できるようにするため |
| `VSize`は、長さが約0.0003より短いと0を返す | `size`は実際の長さを返す | 同上 |
| `QTRot`、`VRotQ`、`MGetRotAxis`、`VCos`、`VRad`は、短いベクトルを渡すと意味のない値を返す | 正規化できないベクトルなら`None`を返す | 同上 |
| `VRad`は余弦だけから角度を求める | 正弦と余弦から求める | 0とπの近くで誤差が大きくなるのを防ぐため |
| `MGetRotVec2`は、外積の長さが約0.0003より短いと平行とみなし、X軸を中心に回転する | 向きだけで判定する。正反対のときは、元の向きに垂直な軸で半回転する。正規化できないベクトルなら`None`を返す | 短いベクトルでも正しく回転し、X軸と平行な向きも反転できるようにするため |
| `CreateInverseMatrix`は行列式の絶対値が0.0000001より小さいと失敗し、`MInverse`は単位行列を返す | `inverse`は、行列式の各項の大きさに対する比で判定し、丸め誤差で0と区別できないときに`None`を返す | 全体を小さくした行列にも逆行列があり、つぶれた行列を倍率によらず判定するため。丸めを重ねて合成した行列では、まれに検出できない |
| `CreateLookAtMatrix`は、作れない引数でも成功を返す | `look_at`は`Error`を返す | 不正な値を含む行列が、描画まで伝わるのを防ぐため |
| 射影行列の`aspect`を省略すると、画面の大きさから決める | `aspect`は必ず渡す。0以下は`Error` | 計算が、画面の状態に依存しないようにするため |
| `CreatePerspectiveFovMatrix`と`CreateOrthoMatrix`は、引数や結果が有限でなくても成功を返す。`size`が0のときも同じ | `Error`を返す | 無限大やNaNを含む行列を作らないため |
| `GetMatrixXYZRotation`などは、2番目の角度の正弦の絶対値が0.99999より大きく1.000001より小さいと、ジンバルロックとして-1を返す | `euler_angles`は、余弦が型の精度で決まる値以下のときに`gimbal_lock`を`true`にする | 直角から約0.26度の範囲で、角度の誤差が大きくなるのを防ぐため |
| 回転の順序ごとに関数がある | `RotationOrder`で指定する | 組み合わせごとに関数を増やさないため |
| クォータニオンと4要素のベクトルに、同じ`FLOAT4`を使う | `Quaternion`と`Float4`に分ける | 積の意味が違うものを取り違えないようにするため |

`VectorRotationX`と`VectorRotationY`は、`CreateRotationXMatrix`と`CreateRotationYMatrix`とは逆向きに回転します。
対応する`rotate_x`と`rotate_y`も、移植したコードの動きが変わらないように、同じ向きにしています。

## 図形の解析と衝突判定

`f32`版と`f64`版(末尾が`D`の関数)は、1つの関数にまとめています。関数の名前は、`HitCheck_Line_Triangle`なら`hit_check_line_triangle`のように、原典の名前を小文字にしたものです。

| DxLib | dxrust | 理由 |
|---|---|---|
| 頂点や半径を1つずつ渡す | `Segment`、`Triangle`、`Capsule`などの図形を渡す | 引数の順序の取り違えを防ぐため |
| `HITRESULT_LINE`の`HitFlag`と`Position`で結果を返す | `Option`で座標を返す | 当たっていないときの座標を使えないようにするため |
| 結果の構造体に、線分や三角形の上の点を個別のメンバーで持つ | `SegmentPosition`と`TrianglePosition`にまとめる | 同じ意味の値を、同じ形で扱えるようにするため |
| `f32`版は`f32`で計算する | どちらも`f64`で計算し、結果を引数の型に丸める | 精度を高め、大きな座標で計算があふれるのを防ぐため |
| 接触や交差の判定に、0.00000001などの固定の値を使う。`HitCheck_Triangle_Triangle`は、座標の絶対値が1000を超えると、その軸だけを1万分の1に縮めて計算する | 座標と半径の大きさに比例する許容誤差を使う | 図形の大きさや位置によって、判定の厳しさが変わるのを防ぐため |
| カプセルと、カプセルか三角形の判定では、ちょうど接していると当たらない。ほかの丸い図形の判定では当たる | 接していれば、どの組み合わせでも当たる | 組み合わせによる違いをなくすため |
| `HitCheck_Triangle_Triangle`は、一方の頂点や辺が他方の平面に接し、残りが法線の側にあると、当たらない | 当たる | 頂点の順序で結果が変わるのを防ぐため |
| `HitCheck_Line_Cube`は、線分の全体が箱の内側にあると当たらない。始点だけが内側にあると、箱から出る座標を返す | どちらも当たり、始点の座標を返す | 箱の内側も箱の一部とし、最初に触れる座標を返すため |
| つぶれた三角形では、`HitCheck_Line_Triangle`などが当たらず、`Segment_Triangle_MinLength`と`Triangle_Triangle_MinLength`は離れていても0を返す。`Triangle_Point_Analyse`は、`NaN`を返すことがある | 線分か点として扱い、正しく判定する | 誤った衝突を防ぐため |
| `TriangleBarycenter`は、つぶれた三角形では0で割る | `None`を返す | 失敗を区別するため |
| 法線の長さが0の平面では、0で割る | `Plane::new`が`None`を返す | 同上 |
| 半径が負でも、2乗か和の2乗で比べるため、当たることがある | 当たらない | 半径が負の図形に含まれる点はないため |
| 頂点と底面の中心が同じ円錐を、球とみなす | どの点にも当たらない | 底面の向きが決まらず、円錐にならないため |
| `HitCheck_Triangle_Triangle_2D`は、`HitCheck_Triangle_Triangle`と別の方法で判定する | Z成分を0にして、同じ方法で判定する | 接触の扱いをそろえるため |
| 最も近い点の組が複数あると、どの組を返すかが状況によって異なる | 線分の始点に近い組を返す | 結果を予測できるようにするため |
| `RectClipping`は、重ならない矩形を、範囲の端にある大きさ0の矩形に変える | `Rect::intersect`が`None`を返す | 重なりの有無を区別するため |
| `GetRectSize`は、逆転した矩形では負の値を返し、範囲の広い矩形では桁があふれる | `Rect::width`と`Rect::height`を使う。逆転した矩形では0になる | 大きさを`u32`で正しく表すため。逆転を直すには、`RectAdjust`に当たる`Rect::adjust`を使う |

## 文字コード

`ConvertStringCharCodeFormat`に当たる`convert_string_char_code_format`と、`CharCodeFormat::decode`、`CharCodeFormat::encode`の違いです。

| DxLib | dxrust | 理由 |
|---|---|---|
| 変換元をヌル文字で打ち切り、変換先にヌル文字を付ける | スライスの全体を変換し、ヌル文字を付けない | 長さをスライスが持つため |
| 変換先で表せない文字を飛ばす | `CharCodeError::Unmappable`を返す | 文字が失われたことに気付けるようにするため |
| 割り当てのない符号を飛ばす。Shift_JISからUnicodeの各形式とASCIIへの変換では、ヌル文字を書く。UTF-8の1バイト目に0x80から0xBF、0xFE、0xFFがあると、そこで打ち切って成功を返す。途中で切れた文字、UTF-8の冗長な表現、対になっていないサロゲートなどは、そのまま計算する | `CharCodeError::InvalidSequence`を返す | 範囲外の読み込み、意味のない文字の生成、データの欠落を防ぐため |
| 変換元と変換先が同じ形式なら、確かめずに複写する | 読めることを確かめてから複写する | 結果が変換先の形式として正しいことを保証するため |
| ASCIIとして0x80から0xFFも通す。Shift_JISとUnicodeの各形式からはUnicodeの値、ほかの形式からは元の符号が0xFF以下なら、その値を1バイトで書く | 0x7Fまでを受け付ける | ASCIIは7ビットの文字コードのため |
| ISO/IEC 8859-15の0x80から0x9Fを、Windows-1252の文字として扱う | 規格どおり、U+0080からU+009Fの制御文字として扱う | 8859-15にない文字を含むデータを作らないため |
| 「¤¦¨´¸¼½¾」をISO/IEC 8859-15に変換すると、別の文字(「€ŠšŽžŒœŸ」)の符号になる | 8859-15にない文字のため、`CharCodeError::Unmappable`を返す | 別の文字に化けるのを防ぐため |
| 1つの文字に複数の符号があると、値が最も大きい符号に変換する(「≒」は0x8790) | Windowsと同じ符号に変換する(「≒」は0x81E0) | JIS X 0208の符号を優先し、ほかのソフトウェアと同じ結果にするため |
| GB2312、UHC、BIG5の0x80を、2バイト文字の1バイト目として扱う | 1バイトの文字として扱う。GB2312では「€」になる | Windowsのコードページの定義に合わせるため |

## 時刻と乱数

| DxLib | dxrust | 理由 |
|---|---|---|
| `GetNowCount`は31ビットの値を返し、約24.8日ごとに0へ戻る | `now_count`は`u64`の値を返し、戻らない | 経過時間の計算が、起動時間の長いPCで誤るのを防ぐため |
| `GetNowCount`は`timeGetTime`の値を返す | 高精度カウンターの値をミリ秒に変換する | OSのタイマーの設定によらず、1ミリ秒の精度を得るため |
| 初期化から終了まで、`timeBeginPeriod`でOSのタイマーの間隔を短くする | 変えない | `std::thread::sleep`が高精度のタイマーを使うため。間隔を短くすると消費電力が増える |
| 引数の`UseRDTSCFlag` | なし | 原典でも効果がないため |
| `GetValidHiPerformanceCounter` | なし | 対象のWindowsでは、高精度カウンターが常に使えるため |
| `Conv…`の結果が64ビットを超えると、上位の桁が失われる | `u64::MAX`を返す | 小さな値を、正しい結果と取り違えないようにするため |
| `WaitTimer`は負の値も受け取る | `wait_timer`は`u32`で受け取る | 無効な値を渡せないようにするため |
| `GetRand`と`SRand`などは`int`を受け取り、`GetRand`は負の最大値で負の値を返すことがある | `u32`で受け取り、返す | 同上。`SRand`に渡していた負の値は、`as u32`で変換すると同じ乱数列になる。`GetRand`の最大値には当てはまらない |
| `CreateRandHandle`は、初期値を省略するか負にすると乱数で決める | 指定するときは`RandHandle::new`、乱数で決めるときは`Dx::create_rand_handle`を使う | 特別な意味を持つ値をなくすため |

同じ初期値からは、DxLibと同じ乱数列が得られます。

## iniファイル

`PrivateProfile`は、ファイルを1回だけ解析し、値を何度でも取得できる型です。DxLibは、値を取得するたびにファイルを読みます。

| DxLib | dxrust | 理由 |
|---|---|---|
| `AppName`か`KeyName`に`NULL`を渡すと、名前の一覧をヌル文字で区切って返す | `app_names`と`key_names`が返す | 結果の意味が、引数によって変わらないようにするため |
| 既定値を引数で渡す | 値がなければ`None`を返す | `unwrap_or`で足り、値がないことも分かるようにするため |
| ファイルを開けないと、`GetPrivateProfileStringDx`は-1、`GetPrivateProfileIntDx`は既定値を返す | `open_private_profile`が`Error`を返す | ファイルの問題に気付けるようにするため |
| 文字コードを-1にすると、`TCHAR`の文字コードとして読む | 必ず指定する | ビルドの設定で結果が変わらないようにするため |
| UTF-16のBOMは、2バイトのファイルでしか認識しない | 大きさによらず認識する | 原典の不具合のため |
| UTF-32のBOMを、ファイルの文字として扱う | UTF-32を指定したときは、認識して読み飛ばす | 先頭の行が読めなくなるのを防ぐため |
| 名前の長さを1バイトずつ数えるため、2バイト目が`]`と同じ「ゾ」などで名前が切れることがある | 文字ごとに数える | 原典の不具合のため |
| キーの一覧では、`キー ;コメント`の次の行を読み飛ばす | 読み飛ばさない | 同上 |
| 読めないバイト列も、そのまま計算する | `CharCodeError::InvalidSequence`を返す | 文字化けに気付けるようにするため |
| ヌル文字で始まる値を、空として扱う | ヌル文字も値に含める | 文字列の長さを`str`が持つため |
| 整数の値は、`TCHAR`で2047個を超える部分を無視する。数字で始まらなければ0を返す | 全体を読む。数字で始まらなければ`None`を返す | 書き間違いと0を区別するため |

## クリップボードとリソース

| DxLib | dxrust | 理由 |
|---|---|---|
| ほかのアプリがクリップボードを使っていると、`GetClipboardText`はすぐに-1を返し、`SetClipboardText`は何もせずに成功を返す | どちらも約0.1秒の間は空くのを待ち、空かなければ`Error`を返す | 一時的な競合で失敗しにくくし、失敗には気付けるようにするため |
| 文字列がないときも、開けないときも-1を返す | 文字列がなければ`Ok(None)`、開けなければ`Err`を返す | 2つを区別するため |
| 終端のない文字列では、メモリの範囲を超えて読む | メモリの終わりで止める | 範囲外の読み込みを防ぐため |
| `GetResourceIDString`で、番号を文字列のポインターに変換する | `ResourceId::Id`で番号を渡す。整数のままでも渡せる | 無効なポインターを扱わないようにするため |
| 空のリソースでは失敗する | 空のスライスを返す | リソースがないことと区別するため |
| `SetResourceModule`に、どのような値でも渡せる | `set_resource_module`は`unsafe`関数で、`Dx`の破棄までモジュールを解放しないことを求める | 解放したモジュールの内容を参照するのを防ぐため |

## OSとPCの情報

| DxLib | dxrust | 理由 |
|---|---|---|
| `GetWindowOSVersion`は、バージョンごとの定数を返す | `window_os_version`は、ビルド番号を含む`WindowsVersion`を返す | 新しいWindowsも、dxrustの更新を待たずに区別するため |
| `GetSystemInfo_`で、DxLib、DirectX、Windowsのバージョンを得る | `VERSION`と`window_os_version`を使う | DirectXのバージョンは、原典では常に「7」のため。機能レベルは`direct3d11_feature_level`で分かる |
| `GetPcInfo`は、初期化した時点のメモリの空きを返す | `pc_info`は、呼び出した時点の値を返す | 現在の値が必要なため |
| メモリの大きさをMB単位の小数で返す | バイト単位の整数で返す | 誤差をなくすため |
| CPUの動作周波数を、初期化中に0.1秒かけて測る | OSが記録している値を返す | 初期化を遅らせないため |
| Direct3D 11では、ビデオメモリの大きさが0、ドライバーのファイル名が空になる | ビデオメモリは実際の値を返す。ファイル名は提供しない | ファイル名は、Direct3D 11から取得できないため |
| DirectXの名前として、常に「DirectX 11」を返す | 提供しない | 値が変わらないため |
| `GetMonitorDpi`は、番号が負なら使用するディスプレイかプライマリディスプレイを調べる | `None`ならプライマリモニターを調べる | 使用するディスプレイを、固定の設定として持たないため |
| `GetMonitorDpi`は、OSが失敗しても成功を返す | `Error`を返す | 失敗に気付けるようにするため |
| 電池の残量が分からないときと、取得に失敗したときに-1を返す | `Ok(None)`と`Err`を返す | 2つを区別するため |

## ログ

| DxLib | dxrust | 理由 |
|---|---|---|
| ログファイルを作れなくても書けなくても、成功を返す | 作れなければ`init`が`LogError::CreateFile`を、書けなければ出力した関数が`LogError::Os`を返す | ログが残っていないことに気付けるようにするため。ログが不要なら、`out_application_log_valid_flag(false)`で止められる |
| `ErrorLogAdd`、`ErrorLogFmtAdd`、`AppLogAdd`は、常に-1を返す | 結果を`Result`で返す。`ErrorLog…`は旧名のため、`log_file_…`にまとめる | 出力の成否を表さない値のため |
| 書式付きの関数は、2048文字のバッファーに収まるように切り詰める | 切り詰めない | 内容が失われるのを防ぐため |
| 保存先のフォルダーと日時などの設定は、`DxLib_Init`の後も変えられる。フォルダーはすぐに変わるが、新しいファイルにBOMが付かない。名前と日時の設定は反映されない。出力の停止と再開は、ヘッダーでは初期化の前だけとされているが、すぐに反映される | ビルダーで設定し、初期化の後は変えられない | 1回の実行のログを1つのファイルにまとめ、反映されない設定をなくすため |
| `DxLib_Init`の前と`DxLib_End`の後にも出力できる。終了後に出力すると、ファイルを作り直し、それまでのログが消える | `Dx`がある間だけ出力できる | ログが消えるのを防ぐため |
| 排他制御をしていて、別のスレッドからも出力できる | `Dx`を初期化したスレッドだけで出力できる | `Dx`のほかの関数と同じ規則にするため |
| 名前と日時の両方を指定すると、日時を無視する | `Error`を返す | 片方の指定が無視されるのを防ぐため |
| 名前をフォルダーの後につなぐので、`\`やドライブ名で始まる名前は、意図した場所を指さない | `Error`を返す | 同上 |
| 空の名前を設定すると、名前の指定を取り消す | `Error`を返す。指定しなければ既定の名前になる | 名前を求める処理の失敗に気付けるようにするため |
| 名前は255文字、フォルダーは1535文字まで | 独自の上限はない | 長さの制限をOSに合わせるため |
| `\r\n`が現れると、それより後の`\n`を`\r\n`に変えない | すべての`\n`を変える | 改行コードが混ざるのを防ぐため |
| 空の文字列を行の先頭で出力すると、時刻とタブだけを書く。書くものがないと、範囲外を読む | 何もしない | 範囲外の読み込みを防ぎ、中身のない行を作らないため |
| ライブラリ自身のログは、利用者の行の途中でも続けて出力する | 改行してから出力する | 行が混ざらないようにするため |
| ライブラリ自身のログに、処理の細かな経過を出力する | 初期化と終了の経過、描画デバイスの種類、失敗の原因を出力する | 失敗の原因は、各関数が返す`Error`から分かるため |
| 出力のたびにファイルを開く。フォルダーを相対パスで指定すると、カレントディレクトリを変えた後は別の場所に出力する | 開いたままにし、同じファイルに出力し続ける。ほかのプログラムは、読み書きはできるが、削除はできない | 出力を速くし、書いた内容が気付かないうちに失われるのを防ぐため |

## ファイル

`FileRead_…`に当たるのは、`Dx::file_read_open`などと、それが返す`FileRead`の関数です。

| DxLib | dxrust | 理由 |
|---|---|---|
| 開いたファイルを、DxLibの終了時に閉じる | `FileRead`は`Dx`から独立し、破棄したときに閉じる。別のスレッドにも渡せる | 所有者が寿命を決めるため |
| `FileRead_open_mem`は、渡したメモリを参照し続ける | データの所有権か、`&'static [u8]`、`Arc<[u8]>`などを受け取る | 解放されたメモリの参照を防ぐため |
| `FileRead_open`の`ASync`を`TRUE`にすると、`FileRead_read`が終わる前に戻り、後からバッファに書き込む | `FileRead::read_async`がファイルの所有権を受け取り、`FileReadTask::wait`がファイルと読んだデータを返す | 読み込みが終わる前のバッファやファイルに触れないようにするため |
| `FileRead_fullyLoad`がハンドルを返し、`…_getImage`と`…_getSize`で内容を得る | `file_read_fully_load`が`Vec<u8>`を返す。`FileRead::open_mem`に渡せば、ファイルとしても読める | `Vec<u8>`が内容、大きさ、解放のすべてを扱えるため |
| `FileRead_createInfo`と`FileRead_getInfo`などで一覧を扱う | `file_read_create_info`が`Vec<FileInfo>`を返す | `Vec`が件数と解放を扱えるため |
| 読み込みの失敗を無視し、読めた大きさや要求した大きさを返す | `FileError::Io`を返し、読み込み位置を変えない | 欠けたデータを正しいものとして扱わないため |
| 検索結果に`.`と`..`を含む | 含まない | 使い道がなく、フォルダーを再帰的にたどるときの誤りになるため |
| 検索に合うものがないと-1を返す | 空の結果を返す。フォルダーがないときなどは`FileError::Find`を返す | 「ない」ことと失敗を区別するため |
| `FILEINFO`の日時は`DATEDATA` | `SystemTime`。`DateData::from_system_time`で日付に変換できる | 比較や差の計算ができるようにするため。記録されていない日時は`None`とする |
| 日時を、現在の時差で地方時に変換する | その日時の時差で変換する | 夏時間のある地域で、1時間ずれないようにするため |
| `STREAMDATASHRED`と`STREAMDATASHREDTYPE2`に関数を登録する | `Stream`(`Read`と`Seek`)と`StreamFunction`を実装する。設定するのは`change_stream_function` | 標準ライブラリの型をそのまま使えるようにするため |
| 読み込み方法に、`ChDir`、`IdleCheck`、キャッシュの指定などがある | 含まない | `ChDir`は、原典が終了時にカレントディレクトリを戻すためだけに使い、読み込みには要らないため。非同期読み込みとキャッシュは`FileRead`が共通に行うため |

### 文字列の読み取り

| DxLib | dxrust | 理由 |
|---|---|---|
| 文字コードを、UTF-32、UTF-16、Shift_JIS、UTF-8、GB2312、UHC、BIG5の順に試して判定する | 0のバイトがあるときだけUTF-32とUTF-16を試し、次にUTF-8、残りを同じ順に試す | 原典では、ASCIIだけの文章がUTF-16の漢字に、UTF-8の文章がShift_JISに見えることがあるため |
| 全体を読める文字コードがなければ、読めた文字が最も多いものを使う | `FileError::UnknownCharCodeFormat`を返す。`set_format`で指定すれば読める | 誤った文字コードで読んだことに気付けるようにするため |
| 途中から読み始めると、文字コードを判定しない | 読み込み位置から後のデータで判定する | 先頭に文字以外のデータがあるファイルも読めるようにするため |
| UTF-32のBOMを調べない。`FileRead_set_format`で設定するとBOMを読み飛ばさない | UTF-32のBOMも調べ、設定した形式に合うBOMも読み飛ばす | BOMが文字として現れるのを防ぐため |
| 読めない文字を、ヌル文字などに置き換える | `FileError::InvalidCharacter`を返し、読み込み位置を変えない | 文字が失われたことに気付けるようにするため |
| `FileRead_gets`は、バッファの大きさとヌル文字で行を打ち切る | どちらでも打ち切らない | `String`の長さに制限がなく、ヌル文字も1つの文字のため |
| ファイルが改行で終わると、`FileRead_gets`は最後に空の行を1回返す | 返さない | 行の数を、`str::lines`などと同じにするため |
| ファイルが`\r`で終わると、`FileRead_gets`は`\r`を行に含める | 含めない | 途中にある`\r`と同じ扱いにするため |
| `FileRead_getc`は、文字コードを判定せずに`TCHAR`を1つ読む | 文字コードを判定し、`char`を1つ読む | 文字の途中で切れるのを防ぐため |

### `scanf`

| DxLib | dxrust | 理由 |
|---|---|---|
| `l`、`h`、`I64`で引数の大きさを指定する | 引数の型で決める。書式に合わない型や個数は、読む前に`FileError::InvalidScanfFormat`にする | 型の不一致によるメモリの破壊を防ぐため |
| 範囲に収まらない整数は、下位のビットだけを入れる | `FileError::IntegerOutOfRange`を返す | 誤った値に気付けるようにするため |
| 書式の文字が一致しないと、1文字を読み飛ばして次の変換を続ける | そこで終わり、一致しない文字の前に戻る | 標準の`scanf`と同じく、ずれた位置の値を読まないようにするため |
| 書式に`%%`があると、処理が終わらない | `%`と照合する | 同上 |
| 符号の`+`と、`%x`の`0x`を受け付けない。`%i`は「0」だけの数を読めないことがある | 受け付ける。「0」も読める | 同上 |
| 小数を、桁ごとの加算と乗算で求める | 最も近い値に1回で丸める | 誤差をなくすため |
| 値を1つも入れないまま終端の先を読もうとすると、書式が最後まで一致していても`EOF`を返す | 書式の最後まで一致していれば、`%*d`のように入れる値がなくても`Some(0)`を返す | 一致したことを区別できるようにするため |
| 指数の数字がない`1e`は、`e`まで読む | `1`だけを読む | 続く文字を失わないため |
| `%[]…]`を空の集合とする | 最初の`]`を集合の文字とする | 標準の`scanf`と同じく、`]`を指定できるようにするため |
| `%5s`と`%5c`の数は、変換後の`TCHAR`の数 | 文字の数 | 引数が`String`のため |

`%[…]`が前の空白を読み飛ばすことと、0文字でも一致することは、標準の`scanf`と異なりますが、原典に合わせました。

### `ConvertFullPath`

| DxLib | dxrust | 理由 |
|---|---|---|
| 最後の部分が`.`か`..`だと、そのまま残す | 取り除く | 途中にある場合と同じ結果にするため |
| ルートより上への`..`で、範囲外のメモリを読むことがある | ルートにとどまる | 安全のため |
| 共有名のない`\\server`も受け付け、`\\server\\share`のように重なった区切りは1つとみなす | どちらも`Error`を返す | サーバー名だけではファイルを指せず、区切りが重なったものはWindowsの正しいネットワークのパスではないため |
| `C:\`を`C:`に変換する | `C:\`のままにする | `C:`は、ドライブCのカレントディレクトリを表すため |

## DXアーカイブ

| DxLib | dxrust | 理由 |
|---|---|---|
| 対応しない版の書庫は、ないものとして扱う。鍵文字列の誤りや、内容が壊れていることは確かめず、異常終了することがある | どれも`ArchiveError`にする。フォルダーに同じファイルがあっても、書庫を優先していれば`Error`になる。ファイルを開く関数の`FileError`からは、`FileIoError::archive_error`で得られる | 読めない原因に気付けるようにするため。拡張子が同じで、先頭が「DX」ではないファイルは、原典と同じく無視する |
| ほかのプログラムが使っていて書庫を開けないときも、書庫がないものとして扱う | フォルダーにもファイルがなければ、書庫を開けなかった原因を返す。アクセスの拒否だけは、同じ名前のフォルダーと区別できないため、書庫がないものとする | 同上 |
| 書庫の中の位置や大きさ、名前を確かめない | 書庫の範囲に収まり、互いに一致することを確かめ、違えば`Error`を返す。検索では、同じフォルダーの名前が重なっている書庫と、`..`や`\`などを含む名前も`Error`にする | 範囲外のメモリに触れず、書庫の内容から決まる大きさを超えてメモリを確保しないため。名前をパスにつないだときに、フォルダーの外を指さないようにするため |
| フォルダーを優先しているとき、そのファイルを開けなければ、理由によらず書庫から開く | ファイルがないときと、アクセスを拒否されたときだけ、書庫から開く。使用中などで開けないときは`Error`を返す | 開けないファイルの代わりに、内容の違うファイルを読むことに気付けるようにするため。アクセスの拒否は、同じ名前のフォルダーと区別できない |
| `SetDXArchivePriority`はファイルを開くときだけに効き、検索では、書庫があれば書庫だけを調べる | 検索でも同じ順に調べ、フォルダーがなければもう一方を調べる | 開けるファイルを検索でも見つけられるようにするため |
| 書庫の中の検索で、`*a`は最初の`a`までだけに合うとみなすため、`data.dat`は`*.dat`には合っても、`*t`には合わない | 合う範囲をすべて試す | `*`の働きを、フォルダーの検索にそろえるため |
| `DXArchivePreLoad`と`DXArchiveSetMemImage`は、同じパスの書庫をすでに開いていれば、何もせずに成功を返す | 新しい内容に置き換える。`dx_archive_pre_load`は、すでにメモリにあれば何もしない | 頼んだことが行われないまま成功しないようにするため |
| `DXArchivePreLoad`の`ASync`を`TRUE`にし、`DXArchiveCheckIdle`にパスを渡して終わったかを調べる。終わる前に書庫の中のファイルを開くと、読み込みが終わるまで待つ | `dx_archive_pre_load_async`が返す`DxArchivePreLoadTask`の`idle_chk`と`wait`を使う。終わるまでは、書庫のファイルから直接読む | 読み込みの失敗を受け取り、途中でも待たずに読めるようにするため |
| `DXArchiveSetMemImage`は渡したメモリを参照し続ける。複製も読み取り専用の指定もしなければ、鍵を外した内容に書き換え、手放すときに戻す | データの所有権か、`&'static [u8]`、`Arc<[u8]>`などを受け取り、書き換えない。複製と読み取り専用の指定はない | 解放されたメモリの参照と、共有しているデータの変更を防ぐため |
| `DXArchiveSetMemImage`は、ファイル名をShift_JISとみなす | 書庫に記録された文字コードで読む | ファイルから開いたときと同じ結果にするため |
| `DXArchiveRelease`はパスを、`DXArchiveReleaseMemImage`はメモリの位置を渡して手放す。開いていなくても成功を返す | どちらも`dx_archive_release`にパスを渡す。開いていたかを返す | 渡したデータの位置が、手元に残らないため |
| `DXArchiveRelease`は、ほかの、使っていない書庫も閉じる | 指定した書庫だけを閉じる | 指定していない書庫を、メモリに読み込み直すことにならないようにするため |
| 拡張子が空か64文字以上だと、`dxa`に戻す | 空、`.`で始まるもの、ファイル名に使えない文字を含むものは`Error`を返す。長さの上限はない。`dxa`に戻すときは`None`を渡す | 指定の誤りに気付けるようにするため |
| 同時に開ける書庫とファイルの数に上限がある | 上限はない | 不要な制限をなくすため |
| `HashCRC32`は、`Dx`の関数と同じ形で提供する | `Dx`を使わない関数`hash_crc32`とする | 初期化を必要としないため |

## サウンド

### 読み込みとハンドル

| DxLib | dxrust | 理由 |
|---|---|---|
| `DeleteSoundMem`で解放する | 最後の`Sound`を破棄すると、再生を止めて解放する。`set_play_finish_delete_sound_mem`で、終わるまで待つこともできる | 解放漏れを防ぐため |
| `AddSoundData`で空のハンドルを作る | 作らない | 読み込んでいない音を渡せないようにするため |
| `InitSoundMem`は、すべての音を解放する | すべての音の再生を止める。`Sound`は使い続けられる | 使っているハンドルが無効にならないようにするため |
| `LoadSoundMemBase`と`LoadSoundMemToBufNumSitei`、`SetLoopPosSoundMem`と`SetLoopTimePosSoundMem`など、同じ働きの関数がある | 1つにまとめる。`PlaySoundFile`、`PlaySound`、`PlaySoundDX`は`play_sound_file`とする | 働きが同じため |
| 重ねて再生できる数が範囲外だと、近い値に変えて続けるか、失敗する | `Error`を返す | 指定の誤りに気付けるようにするため |
| WAVファイルの32ビット浮動小数点数は16ビットの整数に変換し、形式タグがPCMでも浮動小数点数でもないもの(`WAVE_FORMAT_EXTENSIBLE`を含む)はACMで変換する | 整数(8、16、24、32ビット)と浮動小数点数(32、64ビット)を、精度を落とさずに自分で読む。ほかの形式は`SoundDataError::UnsupportedSampleFormat`を返す | 環境によって結果が変わるのを防ぐため。ADPCMなどは`u49-os-audio`で扱う |
| `smpl`チャンクの`dwEnd`を、再生しない終わりの位置とする | そのサンプルまで再生する。始まりが`dwEnd`より前になければ、原典と同じくループ範囲がないものとする。音の長さを超えていれば、音の終わりまでとする | 仕様に合わせ、継ぎ目で1サンプル欠けるのを防ぐため |
| `ファイル名_loop.txt`は、先頭の240文字ほどだけを読み、`LOOPSTART`より前に別の`L`があるときや、形式が誤っているときは無視する | 全体を読み、誤っていれば`Error`を返す | ループしない原因に気付けるようにするため |
| `a.b\music`のように拡張子がなく、フォルダー名に`.`があると、`a_loop.txt`を探す | `a.b\music_loop.txt`を探す | フォルダー名を拡張子とみなさないため |
| 読み込みのときに設定したループ範囲が、音の長さに合わなくても、成功することがある | `Error`を返す | 同上 |
| `SetCreateSoundLoopAreaTimePos`などに、始まりが終わり以上の範囲を渡すと、設定を取り消す | `Error`を返す。取り消すときは`None`を渡す | 指定の誤りに気付けるようにするため |
| 長い音は、設定しなくてもストリーム再生にする | すべてメモリに置く | ストリーム再生は`u46-sound-stream`で扱う |
| 出力機器がないと、読み込みにも失敗する | 読み込みは成功し、再生が`SoundError::OutputUnavailable`を返す | 機器の有無によらず、長さなどを調べられるようにするため |
| 初期化の後に機器がなくなっても、再生が成功を返すことがある | 再生が`Error`を返す。機器は約1秒ごとに探し直し、戻れば続きの位置から鳴る | 途中で機器を抜き差ししても、使い続けられるようにするため |

### Ogg Vorbis

| DxLib | dxrust | 理由 |
|---|---|---|
| libvorbisで復号する | 仕様から書いたデコーダーで復号する。16ビットに変換した標本は、libvorbisと最小の単位で1つ違うことがある | 外部のC言語のライブラリに依存しないため |
| 3チャンネル以上の標本を、Vorbisの順に並べたまま扱う | WAVファイルの順に並べ替え、スピーカーの配置も設定する | WAVファイルと同じチャンネル番号と、正しい混ぜ方にするため |
| `GetOggCommentNum`で数を調べ、`GetOggComment`に番号を渡して1つずつ読む。`GetOggComment`は、ファイルを開ければ、番号が範囲外でも0を返す | `ogg_comments`が、すべてのコメントを`OggComment`の配列で返す。失敗したときは`Error`を返す | 失敗に気付けるようにし、ファイルを何度も開かないようにするため |
| `=`のないコメントは読めない | 名前を空の文字列とし、全体を内容とする | 書かれている内容を調べられるようにするため |
| コメントを読むときも、ファイル全体の構造を確かめる | コメントより後を確かめない | 大きなファイルでも速く読めるようにするため |
| ループ範囲を表すコメントの名前`LOOPSTART`と`LOOPLENGTH`は、大文字だけを受け付ける。値は、先頭の空白と符号に続く数字だけを読み、数字がなければ0とみなす | 大文字と小文字を区別しない。値の全体が0以上の整数でなければ、そのコメントを無視する | コメントの名前は大文字と小文字を区別しないと、仕様で決められているため。誤った値で、音の全体を繰り返さないため |
| 途中でチャンネルの数やサンプリング周波数が変わるファイルも読み込むが、変わった後の音が正しく鳴らない | `SoundDataError::UnsupportedOgg`を返す | 誤った音が鳴るのを防ぐため |
| 途中のページが欠けていると、展開用のメモリの範囲外を読むことがある | 欠けた分だけ短い音として読み込む | 壊れたファイルで異常終了しないようにするため |
| 途中から切り出したファイルなどで、先頭のページの位置が、切り落とす標本の数を表していても、先頭ではなく、少し後の標本を捨てることがある | 必ず切り落とす | 仕様に合わせるため |

### 再生

| DxLib | dxrust | 理由 |
|---|---|---|
| 出力方式によって、混ぜる処理をOSに任せるか、自分で行う。音量やパンの計算も方式によって異なる | 常に自分で44100Hzのステレオに混ぜ、1つの音としてXAudio2に渡す。機器は約30ミリ秒分を先に受け取る | 出力方式によって結果が変わるのを防ぎ、機器なしで試験できるようにするため |
| ウィンドウが非アクティブになると止める。その間に`PlaySoundMem`を呼ぶと、アクティブになるまで戻らない | `process_message`が待つ間だけ止める。`play_sound_mem`は待たない | 待つ場所を`process_message`だけにするため |
| ループ範囲を設定すると、再生中の音が止まることがある | 止めずに、新しい範囲を適用する。すでに範囲の終わりを過ぎていれば、すぐに戻る位置へ移るか、再生を終える | 設定する時機によって結果が変わらないようにするため |
| 「続きから」の再生は、次に使う分が再生中で何も始めなくても、位置などを設定する対象を次の分に移す | 移さない | 何もしない呼び出しが、後の結果を変えないようにするため |
| `LoadSoundMem2`は、16ビットに変換した後の形式を比べるため、16ビットの整数と32ビットの浮動小数点数の音をつなげられる | `SoundDataError::FormatMismatch`を返す | 標本を変換せずに持つため |
| `SetSoundCurrentPosition`などのバイト単位の位置は、読み込みのときに変換した後のデータで数える | 元のデータのバイト数で数える | 標本を変換せずに持つため。32ビット浮動小数点数の音などで値が異なる |
| `LoadSoundMem2`の音は、位置の変更、ループ範囲の設定、複製ができない | できる | 前奏とループ部を1つの音として扱うため |
| ループ範囲の終わりに、音の長さと同じ値を設定できない | できる | 音の最後まで繰り返せるようにするため |
| 終わりまで再生した後の「続きから」の再生は、先頭から鳴ることも、何も鳴らないこともある | 先頭から再生する | 音の種類や形式によって結果が変わらないようにするため |
| `PlaySoundMem`が周波数を設定し直すため、`DX_SOUNDCURRENTTIME_TYPE_LOW_LEVEL`を選んでも効かない。再生位置の数え方は、出力方式で決まる | `set_sound_current_time_type`で選んだ数え方で返す | ヘッダーの説明に合わせるため |
| 終わりまで再生した音の位置は、音の種類によって、終わりの位置か0になる | 終わりの位置を返す | どの音も同じ扱いにするため |
| ループ範囲の始まりと終わりを別々に設定すると、始まりが終わり以上でも成功する | `Error`を返す。両方を変えるときは`set_loop_area_sample_pos_sound_mem`などを使う | 成り立たない範囲を設定できないようにするため |

### 音量、パン、周波数

| DxLib | dxrust | 理由 |
|---|---|---|
| 音量の範囲と、元の音より大きくできるかは、関数と出力方式によって異なる | どの関数でも、元の音より100デシベル大きい音まで設定できる | 同じ値がどの関数でも同じ音量になるようにするため |
| 音量を0、またはパンを端にしても、わずかに音が残ることがある | 完全に消える | ヘッダーの説明に合わせるため |
| 0から255までの音量の取得は、端数を切り捨てる | 最も近い整数に丸める。3以上は、設定した値がそのまま返る(古い計算を選ぶと1ずれることがある) | 設定した値と1ずれるのを防ぐため |
| チャンネルの番号は、音のチャンネルの数によらず、8未満なら受け付ける | 音にない番号では`SoundDataError::ChannelNotFound`を返す | 誤りに気付けるようにするため |
| 周波数に0を設定すると、元の周波数に戻す | `Error`を返す。戻すときは`reset_frequency_sound_mem`を使う | 計算の誤りで0になったことに気付けるようにするため |
| 3チャンネル以上の音では、パンが効かないことがある | 左右にまとめてから、パンを適用する | 出力をステレオにそろえるため。低音用のチャンネルは鳴らさない |

### 標本を操作できる音とプレイヤー

DxLibの「ソフトウエア制御サウンド」に当たる機能です。

| DxLib | dxrust | 理由 |
|---|---|---|
| 音もプレイヤーも整数のハンドルで表す | 音はメモリ上の値`SoftSound`、プレイヤーは`SoftSoundPlayer`とする。どちらも破棄すると解放する。`SoftSound`は機器や初期化がなくても使える | 解放漏れと、2つの取り違えを防ぐため |
| `InitSoftSound`は、すべての音を解放する | 作らない。音を破棄する | 音は、それぞれの持ち主が管理する値だから |
| `InitSoftSoundPlayer`は、すべてのプレイヤーを解放する | すべてのプレイヤーを、作った直後の状態に戻す | 使っているハンドルが無効にならないようにするため |
| `MakeSoftSound2Ch16Bit44KHz`など、形式ごとに作る関数がある | `SoftSound::new`と`make_soft_sound_player`に、形式を渡す | 働きが同じため |
| 作った音の標本は不定 | 無音にする | 結果が毎回異なるのを防ぐため |
| 標本の読み書きと、解析で指定できるのは2チャンネルまで | 音にあるすべてのチャンネルを、番号で指定する | 3チャンネル以上の音も扱えるようにするため |
| 8ビットの標本を小数などに変換するとき、127を無音とする | 128を無音とする | WAVの仕様に合わせるため |
| 32ビット整数の標本と小数の変換では、-0.5から0.5までが整数の全範囲に当たる | -1から1までが当たる | ほかの形式とそろえるため |
| `WriteSoftSoundDataF`は、8ビットの2つ目のチャンネルに、-1から1までの値を0か1として書く | 1つ目のチャンネルと同じ計算をする | 誤りと考えられるため |
| 小数から整数への変換で、端数を切り捨てる | 最も近い値に丸める | 誤差を小さくするため |
| 長さが同じ音どうしでは、長さや音程の変更が失敗する | そのまま複製する | 長さの比を計算で求めるときに、特別扱いをしなくて済むようにするため |
| 長さと音程を正しく変えられるのは、8ビットと16ビットの整数か32ビットの小数で、2チャンネルまでの音だけ。ほかの音でも成功を返す | どの形式でも変更する | 誤った結果に気付けないのを防ぐため |
| 長さの変更で、長さの比を512分の1の単位に切り捨てる。元の長さが、変えた後の長さの512分の513倍より短いときは、0で割って異常終了する | 比を丸めない | 長い音でも、終わりが欠けたり、無音が増えたりしないようにするため |
| 2倍を超える伸縮では、波形のつなぎ目が不連続になる | 2倍以下の伸縮を繰り返す | 雑音を防ぐため |
| 長さの変更で、加えたり取り除いたりする長さを、左右で別々に決める | 共通にする | 左右の時刻がずれるのを防ぐため |
| 音程の変更で、結果が1サンプルずれる。補間の位置も128分の1サンプルの単位に切り捨てる | ずれも切り捨てもない | 正確な位置の波形にするため |
| 音程を上げるとき、表せない高さになった成分が、別の高さの音として残る | 取り除く | 元の音にない雑音を防ぐため |
| 周波数の解析では、8ビットと16ビットの整数の音だけを扱う。ほかの形式では、すべて0になる | どの形式も扱う | 誤った結果に気付けないのを防ぐため |
| 保存するWAVファイルには、スピーカーの配置が残らない。小数の音に`fact`チャンクがなく、奇数の長さのデータの後に1バイトを置かない | 3チャンネル以上で配置の指定があれば残す。ほかも仕様に合わせる | 保存と読み込みで情報が失われるのを防ぎ、ほかのソフトウェアでも読めるようにするため |
| ファイルを書き込めなくても、`SaveSoftSound`は成功を返す | `Error`を返す | 保存できていないことに気付けるようにするため |
| 音を出力できないと、プレイヤーを作れない | 作成と標本の追加は成功し、再生の開始が`SoundError::OutputUnavailable`を返す | 音の読み込みと同じ扱いにするため |
| `AddDataSoftSoundPlayer`は、0個の標本を追加すると失敗する | 何もせずに成功する | 数を計算で求めるときに、特別扱いをしなくて済むようにするため |
| `AddDataSoftSoundPlayer`は、標本が整数か小数かを比べず、32ビットなら受け付ける | `SoundDataError::FormatMismatch`を返す | 大きな雑音が鳴るのを防ぐため |
| `AddOneDataSoftSoundPlayer`は、8ビットと16ビット以外の形式では不定の値を追加する | どの形式でも追加する | 誤りと考えられるため |
| `GetStockDataLengthSoftSoundPlayer`の`SoundBufferStockSamples`は、標本が尽きた後や、再生を始める前の無音も数える | 追加した標本だけを数える | 残りの時間を正しく計算できるようにするため |
| `CheckSoftSoundPlayerNoneData`は、一度も再生していないプレイヤーでは、標本がなくても「有効データがある」と返す | 標本がなければ`true`を返す | ヘッダーの説明に合わせるため |

## 動画

### Ogg Theoraの映像

`dxrust-codec`の`TheoraReader`についての違いです。

| DxLib | dxrust | 理由 |
|---|---|---|
| libtheoraで復号する | 仕様から書いたデコーダーで復号する。画素は、アセンブリを使わないlibtheoraと一致する。x86用のアセンブリを使うlibtheoraとは、係数が極端に大きなデータで異なることがある | 外部のC言語のライブラリに依存しないため。x86用の処理は、途中の値が16ビットに収まらないと、仕様と異なる結果になる |
| 表示する範囲の大きさは使うが、位置を使わない | 表示する範囲を切り出す | 符号化のための余白が見えないようにするため |
| 4:2:2と4:4:4の動画を、シェーダーを使わずにRGBへ変換するときに、色差の画素を4:2:0と同じ位置から読む | 形式ごとの色差の面と、`TheoraFrame::chroma_position`で対応する位置を返す | 正しい色にするため |
| フレームの番号を、小数で表した時刻から計算する。1つの画像が2つの番号に割り当てられ、フレームの数が実際より多くなることがある | データに書かれた番号の差から、整数で計算する | すべてのフレームを、正しい番号で1度ずつ読めるようにするため |
| 途中のデータが欠けると、欠けた時刻に、欠けた後の画像を割り当てる | 欠ける前の画像を割り当てる | まだその時刻になっていない画像を、先に表示しないため |
| 最初のフレームの時刻が0でないと、その時刻の分だけ長くなる | 最初のフレームを0とする | 途中から切り出した動画の、始まりの余分な時間をなくすため |
| ストリームをつないだファイルでは、番号の異なる2つ目以降のストリームを読まない | 1つの動画として続けて読む。画像の大きさ、色差の形式、1秒当たりのフレームの数の分子か分母が変わるときは`TheoraError::Unsupported`を返す | Oggの仕様に合わせるため |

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
| 画像の読み込み | 組み込みの処理で読めなければ、壊れたファイルでもWICで読む | 組み込みの処理で読み、対応しない形式と機能だけWICで読む | 環境によって結果が変わるのを防ぐため |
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
