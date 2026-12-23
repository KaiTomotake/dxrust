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

## グラフィックスデバイス

| DxLib | dxrust | 理由 |
|---|---|---|
| Direct3D 11を使えないと、Direct3D 9、ソフトウェア描画の順に切り替える | アダプターを指定していなければWARPに切り替え、`direct3d11_warp_driver`で確認できる | 対象をDirect3D 11に限るため、代わりにDirect3D 11のソフトウェア描画を使う |
| ディスプレイにつながっていないアダプターは指定できない。番号では失敗し、LUIDでは指定が無視される | どちらでも指定できる | 複数のGPUを持つPCでは、描画用のGPUにディスプレイがつながっていないことがあるため |
| アダプターを指定すると、表示するディスプレイも変わる | 変わらない | 描画に使うGPUと表示位置は、独立して選べるため。ディスプレイの指定は`u16-display`で扱う |
| WARPとアダプターの両方を指定すると、WARPを使う | `Error`を返す | 片方の指定が無視されるのを防ぐため |
| `GetUseDirect3D11AdapterLUID`は、指定していなければ0を返す | 実際に使っているアダプターの値を返す | 自動で選んだ場合も分かるようにするため |
| デバイスをシングルスレッド専用で作る | 専用にしない | 参照数の操作が別のスレッドで起きても安全にするため |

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
