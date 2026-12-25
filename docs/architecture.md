# 内部の構成

`dxrust`に機能を追加する人のための文書です。守るべき規則は[ロードマップの「共通基盤の設計」](roadmap.md#共通基盤の設計)にあります。

## 全体

| 場所 | 役割 |
|---|---|
| `crates/dxrust-core` | OSに依存しない型と処理。`Rect`、文字コードの変換、乱数、iniファイルの解析、ファイルの読み取り、共通の`Error` |
| `crates/dxrust-core/src/color/` | 画素の形式`ColorData`、色、パレット。成分の変換は`component.rs`にまとめる |
| `crates/dxrust-core/src/image/` | 画素を操作できる`BaseImage`と、圧縮形式などの`TextureImage` |
| `crates/dxrust-core/src/sound/` | 音のデータの読み取り、音を混ぜる`Mixer`、標本を操作できる`SoftSound`と波形の計算。再生する順の計算は`route.rs`、ストリーム再生の先読みは`stream.rs` |
| `crates/dxrust-core/src/midi/` | 標準MIDIファイルの読み取り(`song.rs`)と、経過した時間に合わせて音源に送るメッセージを決める処理(`sequencer.rs`) |
| `crates/dxrust-core/src/math/` | ベクトル、行列、クォータニオン。`Real`で`f32`と`f64`の両方に対応する |
| `crates/dxrust-core/src/archive/` | DXアーカイブの解析と展開。`stream_function.rs`の`ArchiveStreamFunction`が、書庫をフォルダーに見立てる |
| `crates/dxrust-core/src/geometry/` | 図形の最も近い点と当たり判定。計算は`closest.rs`にまとめ、`f64`で行う |
| `crates/dxrust-codec/src/image/` | 画像ファイルの形式ごとの読み書き。`mod.rs`の`FORMATS`に、判定する順に並べる |
| `crates/dxrust-codec/src/ogg/` | Oggコンテナのページとパケットの読み取り。つながれたストリームから目的の形式を選ぶ処理は`chain.rs`にある。中身の形式には依存しない |
| `crates/dxrust-codec/src/vorbis/` | Vorbisのデコーダー。`decoder.rs`が1つのパケットの復号、`reader.rs`がファイル全体の構造と位置の移動を扱う |
| `crates/dxrust-codec/src/id3.rs` | MP3ファイルのタグ(ID3v1とID3v2)の読み取り |
| `crates/dxrust-codec/src/theora/` | Theoraのデコーダー。`decoder.rs`が1つのパケットの復号、`reader.rs`がファイル全体の構造と位置の移動を扱う。画像は、仕様と同じく下の行から並べて持ち、`frame.rs`で上の行から返す。RGBへの変換は`rgb.rs`、映像の時刻に合わせた音声の読み取りは`sound.rs` |
| `crates/dxrust-model/src/model/` | 3Dモデルの構造`ModelData`。頂点などから作る処理は`source.rs`、法線の計算は`normal.rs`、頂点の統合は`optimize.rs`、フレームの検索と、フレームとメッシュの範囲などは`frame.rs`、動かした後の行列、色の倍率、描く順序は`pose.rs` |
| `crates/dxrust-model/src/animation/` | アニメーションとシェイプの計算。取り付けたアニメーションの状態は`attach.rs`、キーの補間は`key.rs`、フレームの姿勢と合成は`pose.rs`、シェイプの強さと頂点の変化は`shape.rs` |
| `crates/dxrust-model/src/reference_mesh.rs` | モデルの三角形と頂点を取り出し、動かした後の値を求める参照用メッシュ |
| `crates/dxrust-model/src/collision.rs` | 参照用メッシュの三角形と、線分、球、カプセル、三角形の当たり判定 |
| `crates/dxrust-model/src/physics/` | 物理演算。剛体とフレームの対応と、実行中に計算する`ModelPhysics`は`mod.rs`、時間を進める処理は`world.rs`、木の形につながる関節の計算は`forest.rs`、1つの関節は`joint.rs`、形は`shape.rs`、接触の検出は`contact.rs` |
| `crates/dxrust-model/src/mv1/` | MV1ファイルの読み書き |
| `crates/dxrust-model/src/loader/` | MV1以外の形式の読み込みと、形式の判定。PMDは`pmd.rs`、PMXは`pmx.rs`、両方に共通する処理は`mmd.rs`、VMDは`vmd.rs`、Xファイルは`x.rs`、MQOファイルは`mqo.rs`、形式によらない処理は`number.rs`(数値の文字列)、`textures.rs`(テクスチャの番号)、`budget.rs`(作るデータの個数の上限)、MMDの形式のIKと付与は`mmd_ik.rs`、剛体の読み込みと、読み込むときの物理演算は`mmd_physics.rs` |
| `crates/dxrust-model/src/saver/` | MV1以外の形式の保存。Xファイルは`x.rs` |
| `crates/dxrust/src/app.rs` | `DxBuilder`、`Dx`、内部の状態をまとめる`Inner`。初期化と終了の順序 |
| `crates/dxrust/src/instance.rs` | 1プロセスに1つという制限と、`Dx`ごとの識別子 |
| `crates/dxrust/src/com.rs` | COMの寿命 |
| `crates/dxrust/src/callback.rs` | FFI境界で捕捉したpanicの保管と再開 |
| `crates/dxrust/src/handle.rs` | 参照カウント式のハンドル |
| `crates/dxrust/src/error.rs` | `Error`と、OSのエラーを包む`OsError` |
| `crates/dxrust/src/log.rs` | ログファイルとデバッガーへの出力 |
| `crates/dxrust/src/file.rs` | OSのファイルを開く処理と検索、読み込み方法の変更 |
| `crates/dxrust/src/archive.rs` | DXアーカイブの設定と、書庫の操作 |
| `crates/dxrust/src/image.rs` | 画像ファイルの読み込みと保存、読み込み関数の登録 |
| `crates/dxrust/src/image_wic.rs` | 組み込みの処理が対応しない画像の、OSの画像コーデック(WIC)による読み込み |
| `crates/dxrust/src/soft_image.rs` | ソフトウェア画像。`BaseImage`の別名`SoftImage`だけを置き、処理は`dxrust-core`に書く |
| `crates/dxrust/src/dib.rs` | GDIのビットマップと`BITMAPINFO` |
| `crates/dxrust/src/date.rs` | 日付と時刻の型`DateData` |
| `crates/dxrust/src/window/` | ウィンドウとメッセージ処理、画面の取得 |
| `crates/dxrust/src/gdi.rs` | GDIのデバイスコンテキストと画素の転送 |
| `crates/dxrust/src/window/full_screen.rs` | フルスクリーンのための、画面モードの変更と復元 |
| `crates/dxrust/src/input/` | キーボード、マウス、タッチ。状態の取得は`mod.rs`の`Inner::update_input`にまとめる |
| `crates/dxrust/src/input/joypad/` | ジョイパッド。値の変換は`state.rs`、装置の検出と操作は`device.rs`、振動の強さと時間は`vibration.rs`、OSの関数の呼び出しは`api.rs`に書く |
| `crates/dxrust/src/text_input/` | 文字列入力とIME。編集は`editor.rs`、描く位置の計算は`wrap.rs`と`ime_layout.rs`、IMEの関数の呼び出しは`ime/`に書く |
| `crates/dxrust/src/graphics/` | デバイス、描画画面、表示、描画 |
| `crates/dxrust/src/graphics/output.rs` | 画面の表示先、表示し直し、停止中の画像 |
| `crates/dxrust/src/graphics/recovery.rs` | 失われたデバイスの作り直しと、利用者の関数 |
| `crates/dxrust/src/graphics/contents.rs` | 画像の内容の作成元の記録と、内容の復元 |
| `crates/dxrust/src/graphics/interop.rs` | Direct3D 11のオブジェクトの受け渡し。利用者のビューの描画先は`screen/external.rs` |
| `crates/dxrust/src/graphics/display.rs` | ディスプレイの情報、画面モードの選択、画面を表示する方法の設定 |
| `crates/dxrust/src/graphics/graph.rs` | 画像ハンドル`Graph`とテクスチャ`GraphTexture`、画像の読み込みと塗りつぶし、変形しない描画 |
| `crates/dxrust/src/graphics/sprite.rs` | 画像の拡大、回転、自由変形、チップマップ、タイル、円グラフ。四角形と多角形の計算は`sprite/quad.rs` |
| `crates/dxrust/src/graphics/blend_graph.rs` | 画像に合成するブレンド画像の設定 |
| `crates/dxrust/src/graphics/graph_source.rs` | 画像の作成元のトレイト`GraphSource`と、その実装 |
| `crates/dxrust/src/graphics/graph_create.rs` | 作成元からの画像の作成、作り直し、転送 |
| `crates/dxrust/src/graphics/graph_div.rs` | 画像の一部を使う画像の作成と、画像の分割 |
| `crates/dxrust/src/graphics/graph_lock.rs` | 画像の画素の直接の読み書き |
| `crates/dxrust/src/graphics/graph_options.rs` | 画像の作成の設定`GraphOptions` |
| `crates/dxrust/src/graphics/surfaces.rs` | 画像を、設定に従ってテクスチャの画素に変換する処理 |
| `crates/dxrust/src/graphics/state.rs` | 描画の設定`DrawSetting`と、設定から決まる描画の状態`DrawState` |
| `crates/dxrust/src/graphics/blend.rs` | ブレンドモードと、その係数やシェーダーの計算 |
| `crates/dxrust/src/graphics/batch.rs` | 図形をまとめて描く`Batch` |
| `crates/dxrust/src/graphics/batch/geometry.rs` | GPUのバッファにある頂点の並び`Geometry`と、頂点バッファの図形を描く命令 |
| `crates/dxrust/src/graphics/batch/user_shader.rs` | 利用者のシェーダーで描く命令 |
| `crates/dxrust/src/graphics/user_shader.rs` | 利用者のシェーダーの読み込みと、シェーダーを使う描画の設定。データの検査は`shader_code.rs`、シェーダーに渡すライブラリの定数は`shader_constants.rs` |
| `crates/dxrust/src/graphics/shader_draw.rs` | 渡された頂点を利用者のシェーダーで描く処理と、接線の計算 |
| `crates/dxrust/src/graphics/constant_buffer.rs` | 利用者のシェーダーに値を渡す定数バッファ |
| `crates/dxrust/src/graphics/readback.rs` | 描いた内容の読み取りと保存、イメージの描画、領域の塗りつぶし。塗る範囲の計算は`paint.rs` |
| `crates/dxrust/src/graphics/shader_target.rs` | 画像の面とミップマップ`GraphSurface`と、シェーダーが同時に描く2つ目以降の描画先 |
| `crates/dxrust/src/graphics/shape2d.rs` | 2D図形。`shape2d/raster.rs`は画素の並び、`shape2d/mesh.rs`は縁を滑らかにする三角形の計算 |
| `crates/dxrust/src/graphics/polygon.rs` | 頂点を渡して描くポリゴン、線、点と、3D描画に共通の`Painter` |
| `crates/dxrust/src/graphics/vertex_buffer.rs` | 頂点バッファと索引バッファの作成、更新と、それを使う描画 |
| `crates/dxrust/src/graphics/shape3d.rs` | 3Dの図形の描画。頂点と法線の計算は`shape3d/mesh.rs` |
| `crates/dxrust/src/graphics/model.rs` | モデルの描画。三角形のリストは`model/list.rs`、頂点バッファは`model/buffers.rs`、材質の種類と画像の使い方は`model/material.rs`、ファイルに記録する値との変換は`model/convert.rs`、利用者のシェーダーに渡す頂点の並びは`model/layout.rs` |
| `crates/dxrust/src/graphics/light.rs` | ライトハンドル`Light`と、ライトの設定 |
| `crates/dxrust/src/graphics/material.rs` | マテリアルと、ライトの使い方の設定 |
| `crates/dxrust/src/graphics/toon.rs` | トゥーンレンダリングで使う、ライブラリの画像 |
| `crates/dxrust/src/graphics/lighting.rs` | ライトとマテリアルの設定からシェーダーに渡す値を求める処理、法線の変換 |
| `crates/dxrust/src/graphics/shadow_map.rs` | シャドウマップ`ShadowMap`の作成、設定、シャドウマップへの描画、影の計算に使う値 |
| `crates/dxrust/src/graphics/mask.rs` | マスク`Mask`、マスク画面の作成、設定、マスク画面への描画 |
| `crates/dxrust/src/graphics/mask/render.rs` | マスクを使った描画 |
| `crates/dxrust/src/graphics/billboard.rs` | カメラの方を向く画像の描画 |
| `crates/dxrust/src/graphics/glyph.rs` | 字形を置くテクスチャ`GlyphTexture`と、字形の四角形の描画 |
| `crates/dxrust/src/graphics/transform.rs` | 3Dの座標変換`Transform`、2D描画の変換行列 |
| `crates/dxrust/src/graphics/camera.rs` | カメラの位置、向き、射影、視界の判定 |
| `crates/dxrust/src/graphics/filter/` | 画像のフィルター。種類と引数の`GraphFilter`、範囲の計算、書き込み先ごとの描き方は`mod.rs`、画素ごとに色を変える種類は`color.rs`、周りの画素を使う種類は`spatial.rs`。2つの画像の合成は`graph_blend.rs` |
| `crates/dxrust/shaders/` | HLSL。`base.hlsl`が2D描画と3D描画、`lighting.hlsl`がライトの計算、`model_material.hlsl`がモデルの材質の画像の計算、`shadow.hlsl`が影の計算、`mask.hlsl`がマスクを使った描画、`present.hlsl`が表示、`filter_color.hlsl`が画素ごとに色を変えるフィルター、`filter_spatial.hlsl`が周りの画素を使うフィルター、`graph_blend.hlsl`が2つの画像の合成、`user_vertex.hlsl`が利用者の頂点シェーダーの代わりに使う |
| `crates/dxrust/src/font/` | フォントハンドル`Font`、既定のフォント、字形のキャッシュ |
| `crates/dxrust/src/font/source.rs` | 字形の取得元`Source`(GDIのフォントか、フォントデータファイル) |
| `crates/dxrust/src/font/gdi.rs` | GDIによるフォントの作成と、縮める前の字形の取得。フォントの処理では、ここと`enumerate.rs`、`font_file.rs`だけがGDIを使う |
| `crates/dxrust/src/font/data_file.rs` | フォントデータファイルの解析と作成。OSの機能を使わない |
| `crates/dxrust/src/font/data_font.rs` | フォントデータファイルを読み書きする関数 |
| `crates/dxrust/src/font/image_font.rs` | 文字の代わりの画像と、代替フォント |
| `crates/dxrust/src/font/font_file.rs` | インストールしていないフォントの登録`FontFile` |
| `crates/dxrust/src/font/raster.rs` | 字形の縮小、縁取り、画像への変換。OSの機能を使わない |
| `crates/dxrust/src/font/atlas.rs` | 字形をテクスチャに並べる`Atlas` |
| `crates/dxrust/src/font/placement.rs` | 拡大、回転、自由変形した文字列の、字形の四角形の計算。OSの機能を使わない |
| `crates/dxrust/src/font/draw.rs` | 文字列を描画する関数 |
| `crates/dxrust/src/font/mask.rs` | マスク画面への文字列の描画 |
| `crates/dxrust/src/font/measure.rs` | 文字列の大きさと、文字ごとの位置を調べる関数 |
| `crates/dxrust/src/log_draw.rs` | 画面へのログ出力 |
| `crates/dxrust/src/model/` | モデルハンドル`Model`と、モデルの読み込み、作成、複製、保存。位置や色などの設定は`control.rs`、フレームの情報と設定は`frame.rs`、メッシュの情報と設定は`mesh.rs`、アニメーションは`animation.rs`、シェイプは`shape.rs`、実行中の物理演算は`physics.rs`、材質は`material.rs`、テクスチャは`texture.rs`、画像の読み込みは`texture/loader.rs`、形式ごとの読み込みとVMDファイルの検索は`motion.rs`、描画する関数は`draw.rs`、当たり判定は`collision.rs`、参照用メッシュは`reference_mesh.rs`、三角形のリストの情報は`triangle_list.rs` |
| `crates/dxrust/src/system/` | 時刻、乱数、クリップボード、リソース、OSとPCの情報 |
| `crates/dxrust/src/sound/` | 音の読み込みと再生の関数。ストリーム再生のスレッドと、音をつなぐ関数は`stream.rs`、OSのコーデックは`codec.rs`、`acm.rs`、`media_foundation.rs`、機器への出力は`backend/` |
| `crates/dxrust/src/music/` | 曲のハンドル`Music`と、MIDIの演奏。演奏するスレッドは`player.rs`、OSの音源への出力は`midi_out.rs` |
| `crates/dxrust/src/movie/` | 動画ハンドル`Movie`と、動画を開く処理、再生。再生位置の計算は`timeline.rs`、映像の復号は`media_foundation.rs`と`theora.rs`、音声は`sound.rs` |
| `crates/dxrust/src/async_load/` | 非同期読み込みの進行と、`Dx`の公開関数。作業スレッドは`pool.rs`。分野ごとの読み込みは、`graphics/graph_load.rs`、`model/load.rs`、`sound/prepare.rs`など、それぞれの分野にある |
| `crates/dxrust/src/loader.rs` | ファイルと画像を読む`Loader`。`Dx`のスレッドと作業スレッドの両方で使う |
| `crates/dxrust/src/media_foundation/` | Media Foundationでファイルを読む処理のうち、動画と音で共通の部分。`FileRead`を包んだ`IStream`は`stream.rs` |
| `crates/dxrust/src/dll.rs` | 使うときに読み込む、OSのDLLの関数を探す処理 |
| `crates/dxrust/src/network/` | TCPとUDPの通信。接続と受け付けは`tcp.rs`、送受信のバッファーとDxLib独自の形式は`buffer.rs`、待たない接続の開始、名前の解決、UDPの設定は`socket.rs` |
| `crates/dxrust/examples/` | 利用者向けのサンプル。素材は`assets/`に置く |
| `crates/dxrust/src/testing.rs` | 試験だけで有効になる、内部に触れる機能 |

`Dx`は`Rc<Inner>`を持ちます。`Inner`は機能ごとの状態(`WindowState`、`GraphicsState`など)を持ち、
初期化前の設定は、対応する`WindowConfig`、`GraphicsConfig`などに分けています。

## 機能の追加

### 関数

機能のファイルに`impl Dx { … }`を書きます。`app.rs`には書きません。初期化前の設定も、同じように`impl DxBuilder { … }`を書きます。

公開する関数は、必ず`self.enter()`から始めます。コールバックで起きたpanicをここで再開します。
初期化を必要とせず、`Dx`の状態も使わない機能は、`now_count`のように、`Dx`のメソッドではない関数にします。
Win32やDXGIの関数を通じてコールバックが呼ばれうる場合は、処理の後にも`self.enter()`を呼びます。

### 状態と設定

新しい分野では、設定の型と状態の型を作り、`DxBuilder`と`Inner`に1つずつフィールドを追加します。
終了時に順序が必要な後始末は、`Inner::shut_down`に1行を追加します。

状態は`Cell`か`RefCell`に置きます。Win32の関数や利用者のコールバックを呼ぶ前に、`RefCell`の借用を手放します。
ウィンドウプロシージャは、`SetWindowPos`や`ResizeBuffers`などの中からも呼ばれるためです。

### ウィンドウメッセージ

`fn(&Inner, &Message) -> Option<LRESULT>`の関数を書き、`window/message.rs`の`HANDLERS`に1行を追加します。
`Some`を返すと、残りの処理と`DefWindowProcW`を呼びません。panicした場合は、残りの処理を続けます。

利用者のコールバックは、この関数の中から呼べます。panicは`window_proc`が捕捉します。
呼ぶ前に`inner.panics.is_pending()`を調べ、再開していないpanicがあれば呼ばないようにします。
ウィンドウプロシージャ以外のFFIコールバックでは、`inner.panics.catch`で囲みます。

メインループのたびに行う処理は、`Inner::process_message`のループに追加します。非アクティブで待っている間も、
`PAUSE_INTERVAL`の間隔で繰り返します。

利用者のコールバックを保持する状態は、`Inner::shut_down`の中で、`panics.catch`で囲んで手放します。
`Inner`の最後の解放は、ウィンドウプロシージャの中で起きることがあるためです。

メニューの項目に割り当てたキーは、`Inner::pump_messages`が、`TranslateMessage`の前に
`Inner::translate_accelerator`(`window/accelerator.rs`)で処理します。選ばれた項目は、メニューを押したときと同じ`WM_COMMAND`で届きます。

`Dx::set_hook_win_proc`の関数は、`HANDLERS`の中で最初に呼びます。利用者の関数が`Dx`のどの関数も呼べるため、
Win32の関数を呼んだ後は、設定、ウィンドウの状態、`Graphics`が変わっていることがあります。

利用者が用意したウィンドウ(`DxBuilder::user_window`)では、プロシージャを`user_window_proc`に替え、
`USER_WINDOW_HANDLERS`の処理だけを行います。利用者のウィンドウでも必要な処理は、両方の一覧に加えます。
ウィンドウを変える関数は、`WindowState::hwnd`の代わりに`library_hwnd`を使い、`WindowError::UserWindow`を返します。
描画画面を表示するウィンドウは`display_hwnd`です。

### ウィンドウの表示

`Inner::show_screen`(`graphics/output.rs`)が、設定に合わせて、メインウィンドウ、`set_screen_flip_target_window`のウィンドウ、
透明な部分を持つウィンドウのどれかに表示します。`WM_PAINT`では`Inner::repaint`が、前に表示した画面を表示し直します。
`repaint`はメッセージの処理の中で呼ばれるため、溜まっている描画をせず、失敗も伝えません。

表示した画面をCPUで読むときは、`Inner::client_image`を使います。クライアント領域と同じ大きさのイメージを返します。
GDIのデバイスコンテキストは、`gdi.rs`の`WindowDc`と`MemoryDc`を使います。

配置や最小化の途中で、利用者のコールバックがウィンドウを隠すことがあります。ウィンドウの表示を変えるWin32の関数を
呼んだら、最後に`WindowState::keep_hidden`を呼びます。

### ウィンドウの大きさと位置

大きさ、様式、比率などの設定は`window/placement.rs`の`Layout`に集めています。変えるときは
`Inner::relayout`に、変更する関数と置き方(`Position`)を渡します。ウィンドウの矩形と様式を`Placement`が計算し、
最小化や最大化も考慮して反映します。失敗すると、設定を元に戻します。
反映中のコールバックで設定が変わると、最新の設定で反映し直します。

表示する画像の大きさは、`WindowState::fixed_image_size`が決めます。`None`のときは、縦横比を保って中央に表示します。
マウスやタッチの座標を描画画面の座標に直すときは、`WindowState::image_view`が返す`ImageView`を使います。表示と
同じ計算(`graphics/layout.rs`)で変換します。最小化などで表示していない間は`None`です。
描画画面のうち表示する範囲は`Layout::visible_area`、比率が1のときの大きさは`Layout::base_size`が返します。

メニュー(`window/menu.rs`)とツールバー(`window/toolbar.rs`)の表示は、`Layout`の`shows_menu`と`shown_tool_bar_height`が
決め、`apply_placement`がウィンドウに反映します。
ツールバーは、クライアント領域の上端に置いた子ウィンドウです。`WindowState::client_size`と`client_rect`は、
ツールバーを除いた部分を返します。スワップチェインの大きさのように、全体が必要なときは`whole_client_size`を使います。
ウィンドウメッセージの座標はツールバーを含むので、`tool_bar_height`を引きます。

ディスプレイの画面モードは、`Inner::settle_display_mode`が、設定、アクティブ状態、表示の状態に合わせて変えます。
これらに関わる設定を変えたら、`settle_display_mode`、`apply_placement`の順に呼びます。メッセージで変わった
状態には、メインループのたびに`Inner::update_display_mode`が合わせます。変えた画面モードは`ModeChange`が持ち、
破棄すると元に戻ります。

### 入力

押されているかなどの状態は、`Dx::process_message`の最後に`Inner::update_input`が1回だけ取得し、`InputState`に
保存します。公開する関数は保存した値を返すだけにし、その中で装置やメッセージを読みません。
操作の履歴とホイールの回転量は、メッセージが届いたときに記録します。

入力を取得する関数は、`Inner::input`から始めます。`not_input`と`not_win`の設定のときに`Error`になります。

ジョイパッドは、XInput、DirectInput、Windowsの標準の機能(`joyGetPosEx`)のどれかで使います。違いは
`joypad/device.rs`の`Driver`に閉じ込め、値はどれも`JoypadDirectInputState`にそろえます。
`Inner::set_up_joypads`が装置を検出し、番号を付けます。`WM_DEVICECHANGE`が届いたときは、次の`update_input`で
検出し直します。

- 検出では、1台の準備の失敗を`Error`にせず、その装置を除いて、原因をログに書きます。ほかの装置まで使えなくしないためです。
- 状態の取得の失敗は、`process_message`では返さず、その装置の状態を返す関数が返します。
- 検出し直すときは、同じ装置の状態と振動を`Snapshot`で引き継ぎます。状態が変わるのを、`process_message`のときだけにするためです。
- 振動は、利用者が求めた強さと時間を`Vibration`に保存し、`Inner::update_joypad_vibration`が装置に設定します。
  メインループのたびに呼び、非アクティブで待っている間は止めます。DirectInputの装置は、振動させるために占有が必要なので、
  アクティブな間だけ占有します。

### 文字列入力とIME

入力された文字は、次の順に進みます。

1. ウィンドウメッセージを`text_input::handle_message`が受け取り、`CharBuffer`に保管します。ShiftキーとCtrlキーの状態も、ここで一緒に保管します。IMEが確定した文字列も、同じ場所に入ります。
2. `Dx::process_message`が`Inner::process_key_input`を呼び、アクティブな入力欄の`Editor`に渡します。クリップボードが必要な操作は、`Action`で返します。
3. 描く関数が、`Wrap`か`ImeLayout`で位置を計算し、`Letters`で1文字ずつ描きます。

IMEの関数の多くは、処理の中でウィンドウにメッセージを送ります。`Inner`のIMEのメソッドを呼ぶ間は、`RefCell`の借用を残しません。
IMEから得た値は、`ime/composition.rs`で`&str`の位置に変えます。この変換と`ime_layout.rs`は、OSの関数を呼ばずに試験できます。
IMEの状態を試験で作るには、`testing::set_ime_composition`を使います。

1文字は、異体字の番号を含む単位(`letter.rs`)で数えます。

### ハンドル

`pub struct Graph(Handle<GraphResource>);`のように、資源ごとの型で包みます。作成には`Handle::new`、
使用には`Handle::get`を使います。`get`は、終了した`Dx`や別の`Dx`のハンドルを`Error`にします。
資源には`Resource`を実装します。`HANDLE_TYPE`に種類を書くと、`handle_num`と`dump_handle_info`の対象になります。
解放の処理は、資源の型の`Drop`に書きます。`Dx`より後に呼ばれることがあります。
Direct3D 11のオブジェクトを持つ資源では、`Resource::release_device`と`Resource::restore_device`も実装します
([デバイスの復旧](#デバイスの復旧))。
利用者が破棄するまでの資源の一覧が必要なら、`Handle::downgrade`で得た`WeakHandle`を持ちます。

### エラー

分野ごとに`#[non_exhaustive]`な`enum`を作り、`Error`に1つの列挙子を追加します。
`windows`クレートの`Result`は、`.os("失敗した操作の名前")`で`OsError`に変換します。
`GraphicsError`への変換では、デバイスが失われたことを示すコードが`DeviceLost`になります。

### ログ

初期化と終了の経過のように、原因を調べるときに役立つ情報は、`self.log.add_system(format_args!(…))?`で出力します。
書き込みの失敗は、呼び出した関数の`Error`として返します。失敗は戻り値で伝え、ログだけに出すことはしません。
例外は、モデルのテクスチャの画像がない場合です(「3Dモデル」を参照)。
初期化と終了の失敗は、`DxBuilder::init`と`Inner::shut_down`がまとめて記録します。

### ファイルの読み込み

ファイルを読む機能は、`std::fs`ではなく、`Dx::file_read_open`か`Dx::file_read_fully_load`を使います。
DXアーカイブと、利用者が`change_stream_function`で変えた読み込み方法を、すべての機能に適用するためです。
別のスレッドで開くときは、`Loader`(「非同期読み込み」を参照)か、`Dx::stream_function`が返す`Arc<dyn StreamFunction>`を渡します。
OSに依存しないクレートでは、`impl Read + Seek`か`&[u8]`を受け取ります。

### 画像の形式

`dxrust-codec`の`image/`に形式のファイルを作り、`mod.rs`の`FORMATS`に1つの要素を追加します。判定、大きさの取得、読み込みの3つの関数を書きます。
識別用の文字列がないTGAは、最後に置きます。

データは`Reader`で読み、足りなければ`Truncated`になるようにします。大きさは`check_size`で確かめ、
入力から決まる量のメモリは`reserve`か`BaseImage::new`で確保します。

正しいデータでも対応していない機能を使う場合は、`Unsupported`を返します。`dxrust`は、このエラーと`UnknownFormat`の
ときだけ、OSの画像コーデックで読めるかを試します。壊れたデータには`Truncated`か`InvalidData`を返します。

### 3Dモデル

モデルは、2つに分けて持ちます。

- `ModelBase`: 複製したモデルと共有する内容。ファイルから決まる`ModelData`、画像、GPUの頂点バッファ(`ModelBuffers`)を持ちます。`ModelData`は`dxrust-model`にあり、OSを使わずに試験できます
- `ModelResource`: 位置(`ModelState`)、フレームごとの設定(`FrameState`)、メッシュごとの設定(`MeshDrawMaterial`)、材質(`MaterialStates`)、テクスチャ(`TextureState`)など、モデルごとに変わる状態。`duplicate_model`は、`ModelBase`を`Rc`で共有する新しい`ModelResource`を作ります

`ModelData`の番号と範囲は、作るときに確かめます。フィールドを公開せず、変える処理は`dxrust-model`の中に書くことで、
使う側が番号を確かめずに済むようにします。`ModelBase`の`ModelData`は`RefCell`に入れ、頂点の色のように共有する内容を
変えられるようにします。頂点を変えたら、`ModelBuffers::clear`で頂点バッファを捨てます。次に描くときに作り直します。

モデルのテクスチャの画像のファイルがないときは、DxLibと同じく、白い画像で続けてログに記録します。ファイルの内容が不正なときは、エラーを返します。
1枚の画像がなくてもモデルを使えるようにするための例外です。

MV1以外の形式は、ファイルを`SourceModel`に変換し、`SourceModel::build`で`ModelData`にします。面の三角形への分割、
法線の計算、ボーンの数による分割は`build`が行います。形式の判定は`ModelFormat::detect`、形式ごとの処理の呼び出しは、`dxrust`の
`model/motion.rs`の`load_model_data`に加えます。テクスチャの画像は、どの形式でも`model/texture/loader.rs`で読みます。

VMDは、MMDの形式のモデルと一緒に読みます。ファイルを探すのは`model/motion.rs`、動きをアニメーションに変えるのは
`loader/vmd.rs`の`MotionTarget`です。IKと、別のボーンの動きを加えるPMXの「付与」は、読み込むときに`IkRig`がコマごとに`PoseStep`の順に計算して、キーにします。
再生では、ほかのアニメーションと同じように扱います。キーの個数は`KeyBudget`がモデルごとに、IKと付与の計算の量は`IkRig`が動きのファイルごとに数えて、上限を超えればエラーにします。

Xファイルは、`x/token.rs`の`Tokens`が、テキスト形式とバイナリ形式の違いを吸収します。`x/object.rs`の`Document`が、使うテンプレートの
オブジェクトだけを、番号で親子をたどれる並びにし、`x.rs`の`Builder`がそれを`SourceModel`にします。

MQOファイルは、`mqo/text.rs`の`Reader`が値を読みます。`mqo.rs`の`Document`が材質とオブジェクトの位置を集め、`Builder`が、
オブジェクトを1つずつ読みながら`SourceModel`にします。鏡面は、`Builder::mirror`が元の面を複製して作ります。
MQOZファイルは、`mqo/archive.rs`が、ZIPの中のMQOファイルを展開します。

モデルの描画は、次の順に進みます。

1. `ModelState`、`FrameState`、メッシュごとの設定から、`ModelData`の関数で、フレームの行列、メッシュごとの色の倍率と合成の方法(`MeshDrawMaterial`)、描く順序を求めます。
2. `ModelPainter::prepare`で、メッシュごとに描く状態と定数を求めて溜めます。画像が使えないなどの`Error`は、ここまでで返します。
3. `ModelPainter::draw`で、溜めたものを順に描きます。途中で失敗して、モデルの一部だけが描かれるのを防ぐための順序です。

フレームの行列は、`ModelResource::frame_matrix`が決めます。利用者が設定した、親の座標への行列、ワールド座標への行列、
アニメーションの結果(`locals`)の順に、あるものを使います。`ModelData::frame_matrices`が、それを親から順に掛けます。

`locals`は、`ModelData::anim_local_matrices`が、初期状態と、取り付けたアニメーション(`AnimPlayback`)から計算します。
計算した結果は、時間や合成率を変えるまで持ち続けます。`AnimPlayback`はキーを持たないので、`ModelAnimation`が、
キーを持つモデルの`ModelBase`を`Rc`で共有し、元のモデルを解放した後も使えるようにします。
1つのアニメーションだけの姿勢を調べる関数は、`locals`ではなく、取り付けたものごとの`AnimPoseCache`を使います。
キーセットの番号は、`ModelBase`に1回だけ作る`AnimKeySetTable`で引きます。

物理演算は、`World`が60分の1秒を`SUBSTEP_NUM`回に分けて進めます。1つの関節の6つの軸は、可動範囲を含めて同時に解きます(`JointRows`)。
輪を作らずに木の形につながる関節も、葉から根へ順に消去して、まとめて解きます(`Forest`)。1つずつ解くと、長い鎖や先の重い鎖で
誤差が積み重なり、発散するためです。輪を作る関節と接触は、木と交互に反復して合わせます。
剛体の姿勢は、回転と平行移動だけの`Rigid`で表します。拡大や反転したモデルは、元の形で計算し、結果を変換します(`Space`)。
読み込むときの計算は、`IkRig`がコマごとの姿勢を決める間に進め、結果をアニメーションのキーにします。
実行中の計算では、`PhysicsState`が結果の行列を持ち、`ModelResource::frame_matrices`が、ほかの行列の代わりに使います。
計算した後にフレームの行列が変わったら、優先する設定でなければ、結果を使いません。

シェイプで変形するメッシュは、`ModelData::shape_offsets`の変化を加えた頂点バッファ(`DeformedMeshes`)を、モデルごとに持ちます。
強さか共有する頂点を変えると、次に描くときに作り直します。変形しないメッシュは、`ModelBuffers`の共有の頂点バッファで描きます。CPUで動かす頂点には、ボーンで動かす前に変化を加えます。

行列は`f64`で計算し、頂点をビュー座標に変える行列まで掛けてから`f32`にします。1つの頂点に影響するボーンが8個以下で、
リスト全体で使うボーンが54個以下の三角形のリストは、GPUで頂点を動かします。それより多いものと、機能レベルが10.0より
低いデバイスでは、CPUで(`moved_points`)動かします。
どちらも、影響の強さの合計を1にそろえてから混ぜます。

材質の色や合成の方法などの状態は、`ModelPainter::mesh_state`が、`DrawSetting`のうちモデルに影響するものだけを使って決めます。
輪郭線(`outline_draw`)は、頂点を法線の向きに広げて、裏の面だけを描きます。広げる処理は、GPUではシェーダーの`OUTLINE`、
CPUでは`moved_points`がします。

`ModelData`の材質とテクスチャは、読み込んだときの値です。描画と設定では、`ModelResource`の`materials`と`textures`を使います。
保存するときは、`ModelData::with_materials`で現在の値に替えます。

1枚目のディフューズマップのほかの画像を使う材質と、トゥーンレンダリングの材質は、`model_material.hlsl`を`base.hlsl`の前につなげ、
`MATERIAL_MAPS`を定義してコンパイルしたシェーダーで描きます。`MapSource::material_maps`が、使う画像と合成の方法を
`MaterialMaps`にまとめます。何も要らなければ`None`を返し、ほかの3D描画と同じシェーダーを使います。接線、従法線、2組目の画像の
座標は、`MapVertex`の並びで、別の頂点バッファに入れます。トゥーンレンダリングで使う、ライブラリの画像は`toon.rs`が作ります。
材質の値を描く種類(`MatSpec…`)では、`MeshDraw::show_value`が、値をCPUで計算し、ライトを使わない単色の面にします。

参照用メッシュ(`ReferenceMesh`)は、`ModelData::reference_mesh`が、描画と同じフレームの行列、ボーンの影響、シェイプの変化から作ります。
ボーンの影響の扱いは、描画と共通の`TriangleList::skinning`、`Frame::blend_weights`、`blend_bones`で決めます。
当たり判定は、座標だけの参照用メッシュの三角形を、囲む直方体の木(`Collision`)で探し、`dxrust_core::geometry`の関数で判定します。
木は、判定が要らない三角形を除くためだけに使います。直方体は、`geometry`の許容誤差より広い余裕を持たせて調べるので、結果は総当たりと変わりません。
三角形の数が変わらない間は、木の形を保ったまま直方体だけを計算し直します(`Collision::refresh`)。

作った参照用メッシュと当たり判定の情報は、範囲(`ModelPart`)ごとに、`ModelResource`の`references`が持ちます。利用者が更新の関数を
呼ぶまで変えません。更新では、`MeshSource`に記録した、頂点の世代、フレームの行列、シェイプの変化を比べて、変わったときだけ計算します。
`ModelData`の頂点を変える処理は、`ModelBuffers::clear`で世代を進めれば、参照用メッシュにも反映されます。

利用者のシェーダーで描くときは、頂点を`ModelVertexLayout`の並びで、定数を`ShaderConstants`の並びで渡します。どちらも、
DxLibのシェーダー用のヘッダーと同じ並びです。

### 描画

`Inner::graphics`から、`Graphics`を共有の値で得ます。`Graphics::device`がデバイスとコンテキストです。

画像や図形は、`Graphics::draw_vertices`に頂点を渡して描きます。頂点は、`DrawState::topology`の図形(三角形、線分、点)ごとに並べます。
頂点の座標は描画先の画素で、色は`DrawSetting::diffuse_color`、状態は`DrawSetting::graph_state`から得ます。
単色の図形では、`DrawSetting::shape_color`、`DrawSetting::solid_state`と、白い画像の`Batch::white`を使います。
縁を滑らかにする図形では、`DrawSetting::smooth_setting`が返す設定から、`shape_color`、`smooth_draw`の順に得ます。
`needs_premul_edge`が`true`なら、縁の不透明度を色にも掛けた画像を使います。
同じ状態とテクスチャで続けて呼ぶと、1回の命令にまとまります。
2D描画のZ値は、`DrawState::z`です。`None`にすると、`Vertex::new_2d_with_z`で渡した頂点ごとの値を使います。

画像を貼る2D描画は、`Dx::sprite`(`sprite.rs`)が返す`Sprite`を使います。`Sprite`は、透過、描画の設定、ブレンド画像を集めて、
描けない画像を`Error`にします。四角形は`Quad`で表し、`Sprite::draw_quad`に渡します。`Quad::image`を画像の一部にすると、
画像からはみ出した部分を切り取ります。GPUは頂点の位置を丸めるので、画像の座標は`Sprite::sampling_bounds`の範囲に収めます。
ブレンド画像があるときは、`Graphics::draw_blended_vertices`が、`base.hlsl`を`BLEND_GRAPH`を定義してコンパイルした
シェーダーを使います。このシェーダーは、最初に使うときに作ります。

2D描画に新しい設定が必要なら、`DrawSetting`に項目を追加し、シェーダーの結果が変わるなら`DrawState`にも反映します。

Zバッファ、カリング、テクスチャ座標、フォグの設定は、`DrawSetting::depth_fog`(`depth_fog.rs`)にあります。
`graph_state`は、このうち2D描画用のZバッファの設定だけを反映します。ほかの設定は、図形の種類に応じて次の関数で加えます。

- `DrawState::with_culling`: カリング。ポリゴンだけに使います。
- `DrawState::with_texture_address`: 画像の座標が範囲の外にあるときの扱い。ポリゴンとビルボードに使います。
- `DrawState::into_3d`: 3D描画用のZバッファの設定、射影、画像の座標の変換、フォグ。頂点は`Vertex::new_3d`で作ります。

頂点を渡す描画と3D描画は、`polygon.rs`の`Painter`を使います。`Dx::polygon_painter`で作り、`LocalVertex`(ワールド行列で
変換する前の頂点)を`Painter`の関数に渡します。原点から遠くても位置がずれないように、
ビュー座標までは`f64`で計算します。3D描画のシェーダーは、`base.hlsl`を`DRAW_3D`を定義してコンパイルしたものです。
フォグは、ビュー座標のZ座標とワールド座標のY座標から、ピクセルシェーダーで計算します。

- `Painter::draw_3d`: ライトとマテリアルの影響を受けない描画。頂点は`LocalVertex::without_light`で作ります。
- `Painter::draw_surface_3d`、`Painter::draw_solid_surface_3d`: 影響を受ける描画。後のものは、画像を使わない単色の図形です。

ライトの計算は、`lighting.hlsl`を`base.hlsl`の前につなげたシェーダーでします。画素ごとと頂点ごとの2種類があり、
`MaterialSetting::lighting_mode`で選びます。値は、図形ごとの設定(`Surface`)を1つ目の定数バッファで、ライトの設定
(`LightState::constants`)を2つ目の定数バッファで渡します。頂点ごとのシェーダーは、機能レベル9.1の命令数の上限
(256)に収める必要があります。ライトの位置と向きは、CPUで`f64`のままビュー座標に変換します。

影は、画素ごとのライトのシェーダーに`shadow.hlsl`を加えたもので付けます。`Graphics::shadow`が、使うシャドウマップと、
ビュー座標からシャドウマップの座標への行列を求め、3つ目の定数バッファと、3つ目から5つ目のテクスチャで渡します。

シャドウマップへの描画(`Dx::shadow_map_draw`)は、描画先とカメラを一時的に替えます。その間、`Graphics::draw_vertices`と`Graphics::draw_buffer`は、
3D描画の状態を`DrawState::into_shadow_map`で深度だけを描く状態に変え、2D描画を`Error`にします。これらを通らずに
描く処理は、自分で`into_shadow_map`に当たる状態にするか、`Graphics::check_not_shadow_map`で`Error`にします。
`Graphics::screen`はこの検査をします。`Graphics::z_buffer`や`Graphics::target`を直接使って描画先を変える処理は、自分で検査します。

マスクは、`Graphics::with_mask`で働きます。`Batch`は、描く命令を出すときに、描く範囲とともにこの関数を呼びます。
マスクを使う設定なら、描画先の内容を作業用のテクスチャに複製し、そこに描いてから、`mask.hlsl`で描画先に書き戻します。
図形のシェーダーは、マスクを考えなくてかまいません。`Batch`を通らずに図形を描く処理では、自分で`with_mask`を使います。
マスクを使わない描画先では、`Target::uses_mask`を`false`にします。`Batch::copy`、`Batch::copy_with`、`Batch::fill`には働きません。
画像をマスクにするときは、重なる図形をまとめると結果が変わるため、`draw_vertices`が、呼ばれるたびに1回で描きます。
頂点が多くて命令を分けるときも、`with_mask`は1回だけ呼びます。モデルの描画も、`ModelPainter::draw`が全体を1回で囲みます。

頂点バッファを使う3D描画は、`Painter::draw_buffer_3d`で、まとめずにすぐ描きます。先に呼ばれた描画は、その前に済ませます。
描く頂点の並びは`Geometry`で表します。頂点の並びは、まとめて描く頂点(`batch::Vertex`)と同じで、変換前の座標を入れます。
シェーダーは、`base.hlsl`を`VERTEX_BUFFER`も定義してコンパイルしたものです。頂点シェーダーの始めで、4つ目の定数バッファ
(`BufferConstants`)の値を使って、CPUで変換する頂点と同じ値にします。ワールド行列とビュー行列は、CPUで`f64`のまま掛けます。
ライトを頂点ごとに計算するものは、機能レベル9.1の命令数の上限にほとんど余裕がありません。処理を足すときは、CPUで先に計算できないかを
考えます。上限を超えると、`compile_all_shaders`を使う試験が失敗します。

`BufferResource`は、GPUのバッファと同じ内容を、CPU側にも持ちます。描く前に、索引バッファの番号が頂点バッファに収まるかを調べ、
結果を、内容が変わるまで残します。

描く内容はすぐには実行されません。次の場合は、先に`Graphics::render_vertex`を呼びます。

- 画像の内容を変えるとき
- コンテキストを直接使って描くとき
- 描画先を読み書きするとき。`Graphics::screen`は、この処理をしてから現在の描画先を返します。

描画先は、裏画面か、描画先にできる画像です。`Graphics::screen`は現在の描画先を、`Graphics::main_screen`は裏画面を返します。
`screen_flip`が表示するのは、必ず裏画面です。描画先の`Screen`は、描くためのビューと、読むためのテクスチャを持ちます。
マルチサンプルの描画先と、ミップマップを持つ描画先では、`Screen::resolve`を呼ぶまで、読むためのテクスチャに
描いた内容が反映されません。`set_draw_screen`が、描画先を替えるときに呼びます。

- 現在の描画先を読むときは、先に`Graphics::resolve_target`を呼びます。画素をCPUで読むなら、`Graphics::read_draw_screen`を使います。
- `GraphTexture::read`は、描いた内容を反映してから読みます。`GraphTexture::write`は、マルチサンプルの描画先にも書き込みます。
- `Batch::copy`と`Batch::fill`で画像に描いたら、`Screen::resolve`を呼びます。描く前には`render_vertex`が必要です。

描画先は、`Screen::surface`で、画像のほかの面や小さいミップマップにもできます。`Screen::texture`は、どの部分でも
画像の全体のテクスチャです。描画先そのものの画素を読む処理では、`Screen::subresource`の番号の部分を読みます。
シェーダーで読むなら、`Screen::is_first_part`が`false`のときは、`Screen::copy_part_to`で別のテクスチャに写します。
小さいミップマップを描画先にした画像では、`Screen::resolve`はミップマップを作り直しません。

シェーダーが同時に描く2つ目以降の描画先は、`Graphics::shader_targets`にあります。`draw_vertices`では使いません。
`resolve_target`、`check_not_draw_screen`、塗りつぶしは、すべての描画先を扱います。

画像を入力に使う処理は、先に`Graphics::check_not_draw_screen`を呼び、現在の描画先か、シェーダーの描画先なら`Error`にします。
Zバッファを使う処理は、`Graphics::z_buffer`で、現在の描画先と一緒に使えるものを得ます。
`Batch`は、描く命令を出すときに`Graphics::z_buffer`を呼びます。結果が変わる操作の前に、`render_vertex`を呼びます。

Z値は、手前を0、奥を1として扱います。`use_reversed_z`の設定では、GPUに渡すときに`Batch`が次のように反転します。
Zバッファを直接読み書きする処理では、`Device::depth`で値を変換します。

- 2D描画のZ値と、消すときや塗るときの値: `1 - z`にします。
- 3D描画の射影: `w - z`にします。精度を保つため、`f64`の行列で計算してから`f32`にします。
- 比べ方とずらす量: 大小と符号を逆にします。

画素をそのまま写すときは`Batch::copy`、矩形を塗るときは`Batch::fill`を使います。描画の設定に影響されません。

`Graph`は、1つ以上の画像で共有する`GraphTexture`と、その中で使う範囲`GraphArea`を持ちます。描くときは小数の範囲から
テクスチャの座標を求め、画素を読み書きするときは`GraphArea::pixels`の整数の範囲だけに触れます。
新しい画像の作成元は、`GraphSource`を実装するだけで、作成、分割、作り直し、転送のすべてに使えます。

`Batch`は、描くたびに必要な状態をすべて設定し、ほかの処理が設定した状態に頼りません。
`screen_flip`の後は、コンテキストの状態がすべて既定値に戻ります。コンテキストを直接使う側も、必要な状態をすべて設定します。

画像を加工しながら写すときは、`Batch::copy_with`に`Effect`を渡します。頂点シェーダーは`base.hlsl`のものを使い、
ピクセルシェーダーは`EffectShader`で選びます。`EffectShader`は、最初に使うときにコンパイルして残します。
新しいHLSLのファイルは、`EffectFile`に加えます。使うシェーダーは、`compile_all_shaders`でもコンパイルし、
`EffectShader::min_feature_level`以上のすべての機能レベルで使えることを試験します。機能レベルが足りないデバイスでは、
描く前に`EffectShader::check`で`Error`を返します。`Effect`は2D描画専用で、画像の大きさを変えて写すこともできます。

フィルターの種類は、`GraphFilter`に加え、1回の計算ごとに、`EffectShader`、定数、2つ目の画像を`Pass`にまとめます。`Graphics::draw_filter`が、
`Pass`の結果を書き込み先に書き込みます。書き込み先が、描画先にできない画像か、読む画像と同じテクスチャなら、
作業用のテクスチャ`Graphics::filter_work`に描いてから写します。描かない画素があるシェーダーでは、`Pass::discards`を`true`にします。
2つ目の画像に、元の画像と違うサンプラーが必要なら、`Pass::sub_sampler`に指定し、シェーダーの`s1`で使います。

2つの画像の合成は、種類を`GraphBlend`に、計算を`graph_blend.hlsl`に加えます。1回の`Pass`で計算し、フィルターと同じく`Graphics::draw_filter`で
書き込みます。書き込み先の検査は、フィルターと共通の`FilterDest`で行います。

周りの画素を使うフィルターは、`filter/spatial.rs`の`Filter`にします。何回かに分ける計算では、途中の結果を`Graphics::draw_middle`で
作業用のテクスチャに描き、最後の計算だけを`Graphics::draw_filter`に渡します。画像の一部を使う画像では、`Graphics::isolate`で、
画像の外側の画素を読まないテクスチャに写します。作業用のテクスチャは、同時に使うものを`Work`で区別します。

Zバッファの値は、`ZBuffer::shader_view`でシェーダーから読めます。機能レベルが10.0より低いデバイスと、マルチサンプルのZバッファでは`None`です。

### デバイスの復旧

デバイスが失われたことは、`GraphicsError::DeviceLost`で伝わります。描画も表示もしていないときは、`Device::check_removed`
(`device.rs`)で調べます。Direct3D 11には、デバイスを失わせる公開の関数がありません。そのため、描画、作成、読み取り、表示で、失敗しうる主な関数を呼ぶ前に
`Device::check`を呼び、`testing::lose_device`で失われたことにしていれば、その関数の代わりに失敗させます。

復旧(`recovery.rs`)は、`screen_flip`か`restore_graph_system`で始まり、次の順に進みます。

1. `Graphics`を手放し、デバイスによらない設定だけを`SavedGraphics`に移します。`Graphics`を`Rc`で借りている処理が
   残っていると、手放せないので、`GraphicsError::DeviceInUse`にします。利用者の関数を呼ぶ前に、`Graphics`を手放してください。
2. すべてのハンドルの`Resource::release_device`を呼び、前のデバイスのオブジェクトを手放します。
3. 新しい`Graphics`を作り、すべてのハンドルの`Resource::restore_device`で、資源を同じ大きさと形式で作り直します。
   途中で失敗したら2の状態に戻します。次の`screen_flip`が、ここからやり直します。
4. `Resource::restore_contents`で、画像の内容を戻します。

機能を加えるときは、次のことを確かめます。

- `Graphics`に、利用者の設定か、作り直せないものを加えたら、`SavedGraphics`にも加えます。`Graph`を持つ設定は、
  `remove_deleted_graphs`で、捨てた画像を外します。最初に使うときに作るもの(シェーダーや作業用のテクスチャ)は、
  新しい`Graphics`でまた作られるので、何もしません。
- 資源のうちデバイスに属する部分は、`DeviceCell`に入れます。作り直すための元の値(頂点やシェーダーのコード)は、外に残します。
- 画像は、利用者の`GraphSource`を持つことがあります。`Graph`の破棄は利用者の`Drop`を呼びうるので、`RefCell`の借用を
  手放してから破棄します。終了処理では、`panics.catch`の中で破棄します(続けて2つがpanicすると、Rustの規則どおり
  プロセスが終わります)。
- `Graphics`の外にDirect3D 11のオブジェクトを残しません。残すと、前のデバイスが解放されません。
- 繰り返しの中で`screen_flip`を呼ぶ処理では、描画の結果を`ignore_device_lost`に渡します。次の`screen_flip`で復旧します。
- 利用者の関数(ウィンドウのフックを含む)の中で、デバイスが作り直されることがあります。その前に得た資源を後で使う処理では、
  `Device::check_owner`で、今のデバイスのものかを確かめます。

画像の内容の作成元は、`GraphTexture::contents`(`contents.rs`)にあります。`GraphSource::restore_source`は、後でもう一度読める
作成元を返します。ファイルならパス、メモリのデータなら複製です。`None`を返すと、作ったときの画素を複製します。
画像の一部への転送は、`GraphTexture::record_part`で記録します。描いて作った内容は記録しません。
モデルの画像は、`GraphTexture::set_library`で印を付け、利用者の関数の設定によらずに戻します。

### Direct3D 11との連携

利用者との受け渡しは`interop.rs`にあります。返すオブジェクトは参照を1つ持つ複製なので、`unsafe`な関数はありません。
受け取るオブジェクトは、`Device::check_owner`で、同じデバイスのものかを確かめます。別のデバイスのものを使うと、
Direct3D 11が動作を保証しないためです。利用者のビューの描画先は、`Screen::from_view`(`screen/external.rs`)で作ります。

### 利用者のシェーダー

設定は`UserShaderSetting`にまとめ、ハンドルの複製を持ちます。利用者のシェーダーを使う描画だけに適用し、`Batch::draw`では使いません。
そのため、利用者は、定数バッファと画像のすべての番号を自由に使えます。

利用者のシェーダーは、設定していない定数バッファの0から3の番号で、ライブラリの行列などを読めます。値は`ShaderConstants`が、
`ShaderInput`から、描くたびに求めます。モデルのほかの描画の`ShaderInput`は、`Inner::draw_with_user_shader`が作ります。
`ShaderDefaults`は、定数バッファと画像の、利用者が設定していない番号に入れるものです。利用者が設定した番号では、利用者のものを優先します。

利用者の頂点シェーダーがない3D描画と、2D描画では、`user_vertex.hlsl`からコンパイルした`DefaultVertexShader`を使います。
このシェーダーは、いつもライブラリの定数を読みます。2Dの頂点は変換済みなので、利用者の頂点シェーダーは使いません。

描く処理は`Inner::draw_with_user_shader`から始めます。先に呼ばれた描画を済ませ、使うものを確かめてから、
`Batch::draw_with_shaders`がすぐに描きます。描いた後は、画像、描画先、定数バッファの結び付きを外します。
同時に使えない描画先の組み合わせは、Direct3D 11が知らせずに拒むため、`Graphics::shader_target_views`で調べます。
`ShaderDraw`に、頂点の`Geometry`と、その並びの`VertexLayout`を入れて渡します。入力レイアウトは、シェーダーごとに最初に使うときに作って残します。
頂点シェーダーが、並びにない値を読むなら、`GraphicsError::VertexLayoutMismatch`にします。

頂点の配列を渡す描画(`shader_draw.rs`)では、頂点と番号を、`ShaderDrawBuffers`のバッファに書き込みます。描くたびに以前の内容を捨て、
足りなければ大きいバッファに替えます。描ける頂点の型は、外部から実装できない`ShaderVertex2d`と`ShaderVertex3d`で表します。

シェーダーのデータは、`ShaderCode::parse`で種類と必要な機能レベルを調べてから、Direct3D 11に渡します。

### フォント

`FontResource::glyph`で、1文字の字形`Glyph`を得ます。キャッシュになければ、`Source`(`gdi.rs`か`data_file.rs`)から得た画像を`raster.rs`で加工して作ります。
`Glyph`は、本体と縁の画像、置く位置、次の文字までの幅を持ちます。`Rc`で持つので、キャッシュから追い出されても使い続けられます。

文字を使うフォントは、`FontResource::find`で決めます。文字の代わりの画像と、代替フォントも、ここで探します。
結果の`FoundFont`から、描くもの(`CharShape`)と、間隔の調整を得ます。字間と縁、大きさの補正による位置のずれ、最後の行の高さには、見つけたフォントのものを使い、改行の間隔には、元のフォントのものを使います。
代替フォントは、登録したフォントが`Font`として持つので、循環すると解放されません。そのため、登録するときに循環を拒みます。

文字列を並べる位置は、`FontResource::arrange`で計算します。描画と計測が同じ結果になるように、どちらもこの関数を使います。`arrange`は、改行も含む文字ごとの位置と、並べ終えた位置を渡します。描画では、字形の画像の位置に直して渡す`layout`を使い、計測(`measure.rs`)では`arrange`を直接使います。

字形のテクスチャは、フォントごとの`Atlas`が持ちます。字形は、`font_max_width_to_handle`の値より大きいことがあるので、大きさに合わせて場所を取ります。
場所が足りなければテクスチャを大きくし、上限に達したら、`Graphics::render_vertex`で描画済みの分を描いてから空にします。空にするたびに世代番号が変わり、`Glyph::slot`に覚えた場所は無効になります。
字形のテクスチャは常に32ビットの形式で、字形の周りには透明な画素を2つずつ置きます。線形補間で、隣の字形や、空にする前の字形が混ざるのを防ぐためです。

文字列の描画は、`draw.rs`の`DrawString`にまとめます。位置と変形は`Placement`、描画の設定は`DrawSetting`で渡すので、設定を変えずに描く処理(`draw_plain_string`)や、Zバッファへの書き込み(`DrawSetting::to_z_buffer`)も、同じ処理を使います。

### 座標変換

3D描画に使う行列は、`GraphicsState::transform`で読める`Transform`にすべて集めています。行列を変えるときは
`GraphicsState::update_transform`を使います。射影とビューポートは、現在の描画先の大きさに合わせます。失敗したときに何も変えないように、値を確かめてから書き換えます。

行列は`f64`で持ちます。3Dの頂点は、CPUで`f64`のままビュー座標まで変換するか、ワールド行列とビュー行列を`f64`で
掛けてから`f32`にしてシェーダーに渡します。原点から遠い座標を`f32`のワールド座標にすると、位置がずれるためです。
DxLibの`SetUseLarge3DPositionSupport`に当たる設定は設けません。

2D描画の変換行列は、`DrawSetting`から`DrawState`に渡り、`base.hlsl`の頂点シェーダーで掛けます。
変換が違う三角形は、別の命令に分かれます。

### 音

音は、すべて`Mixer`がステレオの`f32`に混ぜます。周波数は`Shared::samples_per_sec`で、既定値は44100Hzです。`Shared`が`Mixer`を持ち、`Dx`のスレッドと、
音を出力するスレッドの両方から使います。`Shared::mixer`のロックを持ったまま、待つ処理、ファイルの読み込み、
利用者のコールバックの呼び出し、長い標本の複製と解放をしません。出力が途切れるためです。

- 新しい音声形式: 標本をすべて展開する処理と、任意の位置から少しずつ読む`SampleDecoder`の実装を作り、
  `SoundLoadSettings`の`read_sound`と`open_sound`に加えます。`ReadSoundFunction`にも列挙子を加えます。
  `SampleDecoder`は、ストリーム再生の音ごとのスレッドから呼ばれるので、時間がかかってもかまいません。
- OSのコーデック: 内容を、dxrustの処理、ACM(`acm.rs`)、Media Foundation(`media_foundation.rs`)の順に試します。
  どちらも、先頭から順に復号する`PacketDecoder`を実装します。メモリに置く音は`read_packets`で、少しずつ読む音は
  `PacketSound`で扱います。`PacketSound`は、開くときに全体を1度復号して、正確な長さを調べます。前の位置に戻るときは、
  `PacketDecoder::seek`が返す位置から復号し直します。どの位置から始めても同じ標本になる形式のほかは、必ず先頭に戻ります。
  OSのオブジェクトは、作ったスレッドだけで使います。`PacketSound::new`が、ストリーム再生のスレッドに渡す前に
  `PacketDecoder::close`で解放し、そのスレッドで開き直します。`ThreadBound`は、この約束が破られても、別の
  スレッドから触らないようにします。
- 新しい供給元: 標本を自分で用意する音は、`SampleSource`を実装した型を`Mixer::add`に渡します。
  `SampleSource`は、音を出力するスレッドから、`Mixer`のロックを持ったまま呼ばれます。時間のかかる処理は
  別のスレッドで済ませておきます。
- 3D音響: `Mixer::add_3d`で登録した音は、`Voice`が、`SoundListener`と音源の位置から求めた値(`spatial.rs`)で左右に
  振り分けます。値は混ぜるたびに求め、前の値から滑らかに変えます。長さはメートルで、座標の単位からの変換は`dxrust`が行います。
- 残響: 音ごとに1つの`Reverb`(`reverb.rs`)が、重ねて鳴らすすべての再生から送られた音を受け取ります。計算に使う`ReverbBuffer`は
  大きいので、ロックを持たずに作り、`MixerSound::set_reverb`に渡します。鳴り終わった後も、残響が消えるまで計算を続けます。
  `ReverbBuffer`は、聞こえる残響を設定するまで作りません。
- 音程と長さの変更: 読み込むときに、`SoundLoadSettings::prepare`が`change_pitch`を呼び、計算した標本に置き換えます。
- 標本を追加しながら鳴らす音: `Mixer::add_player`で作る`SamplePlayer`を使います。位置の移動やループがある音には、
  `SampleSource`を使います。
- 新しい出力方式: `sound/backend/`に`Backend`の実装を加え、`SoundOutput`(`output.rs`)の列挙子から
  `SoundConfig::create_backend`で作ります。開いた機器は`OutputStream`で表し、`demand`で、次に求めるフレームの数か、
  待つこと、開き直すことを伝えます。`Shared::pump`が、それに合わせて混ぜた音を渡します。求める数によらず、いつも1/100秒ずつ
  混ぜます。機器の探し直しと、機器がない間の再生位置の更新は、`Shared::run`が共通に行います。
- 出力方式の切り替え: `Fallback`が、並んだ方式を順に試します。使っている途中の失敗でも、次に移ります。`Silent`は、時間に合わせて音を
  受け取って捨て、先に試した方式があれば、約1秒で戻って、また最初から試させます。
- サウンドキャプチャ(`capture.rs`): 音を出力するスレッドを終え、`capture_sound`が`Shared::capture`で、呼び出したスレッドで混ぜます。
  ストリーム再生の音は、`SoundState::streams`に記録しておき、標本がそろうのを待ってから混ぜます。

ストリーム再生では、`Mixer`が、混ぜるたびに、再生の予定`PlayPlan`(位置、ループ範囲、つないだ部分、周波数)を
`SampleSource::plan`で`StreamSource`に伝えます。`StreamBuffer::run`を動かすスレッドが、その予定をたどって、約2秒先までの
標本を4096サンプルの塊で用意します。ループの継ぎ目の先も用意するので、継ぎ目で途切れません。

- 再生の開始や位置の変更では、先に`Mixer::plan`で変更後の予定を求め、ミキサーのロックを手放して、`StreamBuffer::prepare`で
  約0.2秒分がそろうのを待ってから、変更を適用します(`Sound::prepare`)。待つのは最長で1秒です。
- 鳴り終わって外された音は、`Mixer::take_finished`で受け取り、ロックを手放してから解放します。`StreamSource`を破棄すると、
  用意するスレッドが終わり、ファイルを閉じます。
- 利用者の`Stream`で起きたpanicは、次に音を再生するときや状態を調べるときに、呼んだスレッドで再開します。

### MIDI

`Music`は、MIDIファイルなら`MidiSong`を、ほかの音声ファイルなら`Sound`を持ちます。どちらかは、読み込むときに先頭の
12バイトで決めます。

演奏を始めるたびに、`MidiPlayback`がスレッドを作ります。スレッドは、`MidiBackend`で音源を開き、経過した時間を
`MidiSequencer`に渡して、返ってきたメッセージを`MidiOutput`に送ります。`MidiPlayback`を破棄すると、スレッドが音源を
閉じて終わるのを待ちます。`MidiSequencer`は時計もスレッドも使わないので、送るメッセージの試験は`dxrust-core`に書きます。

### 動画

動画は、映像の復号器`MovieDecoder`、音声の`MovieSound`、再生位置を求める`Timeline`からなります。
再生位置は時計だけから決まり、映像と音声が、それぞれその位置に合わせます。

- 映像の更新: `Dx::process_message`から呼ばれる`Inner::update_movies`が、再生中の動画を今の時刻のフレームに進め、
  `Movie::graph`のテクスチャに書き込みます。描画の処理は、動画を特別に扱いません。
- 音声: 動画ごとのスレッドが約1秒先まで復号し、`SampleSource`として`Mixer`に渡します。
- 形式の判定: `movie/open.rs`の`Opened::open`が、内容を調べてOgg Theoraなら`theora.rs`を、ほかはMedia Foundationを
  使います。ファイルの名前では判定しません。大きさを調べる関数も、同じ処理を使います。
- 新しい形式: `MovieDecoder`を実装した型と、音声の`Decode`を実装した型を作り、`Opened::open`と`SoundInput`に加えます。
  `read`が返す画像は、映像の全体で、1画素を32ビットとします。
- Ogg Theora: 開くときに、映像と音声のそれぞれで、ファイル全体のページを1度ずつ調べます。画像と標本は、読むときに
  復号します。Media Foundationがなくても使えます。
  音声の位置は、`TheoraReader::timing`が返す映像の時刻を基に、`TheoraSound`が標本の単位で求めます。5ミリ秒以下の
  時刻の揺れも`TheoraSound`が取り除くので、`Buffer`では、ほかの形式と違い、ずれを誤差とみなしません。
- Media Foundation: DLLは、初めて動画を開くときに読み込みます。Windowsに機能がなければ`MovieError::Unavailable`になります。
  復号に失敗した後は、OSの文書に従って`IMFSourceReader`を使い続けず、次に位置を合わせるときに開き直します。
  1画素が24ビットか32ビットのRGBの映像は、記録された形式のまま受け取り、ここで変換します。OSの変換は、
  奇数の大きさの映像を偶数に引き伸ばすためです。1画素が16ビット以下のRGBなどは、OSの変換を通します。
  音声は、OSの変換で32ビットの浮動小数点数にして受け取ります。64ビットの浮動小数点数だけは、Windowsが変換できない
  ので、そのまま受け取り、ここで変換します。
  Windowsは、AVIの音声では、読み始めの約2ミリ秒の音を返しません。位置を変えるときは少し前から読むので、
  失われるのは、ファイルの先頭の分だけです。
  ファイルは、`FileRead`を包んだ`IStream`(`media_foundation/stream.rs`)を通して読みます。OSのスレッドから呼ばれるので、
  利用者の`Stream`で起きたpanicと読み込みの失敗は記録しておき、OSの関数から戻った後に伝えます。
  1度失敗したら、開き直すまで、その後の読み込みもすべて失敗させます。一部だけが読めないままだと、Windowsが
  読み直しを繰り返し、戻らないことがあるためです。
  音声のスレッドで起きたものは、次に動画を更新するときに、panicは再開し、失敗はログに出力します。
- 借用: 復号する間は`MovieResource::decoder`だけを借用し、`player`の借用は手放します。復号の途中で利用者の
  コールバックが呼ばれても、状態を調べられます。再生を操作すると`MovieError::Busy`になります。

### 通信

待たない設定のソケットを、`Inner::process_net_message`のたびに調べます。`process_message`のループと、接続を待つ関数などが呼びます。
接続を渡す関数は、その接続の`Connection::pump`だけを呼びます。
ウィンドウへの通知(`WSAAsyncSelect`)や、別のスレッドは使いません。ソケットは標準ライブラリの型で持ち、標準ライブラリにない
待たない接続、Unicodeの名前の解決、UDPの設定だけを、`socket.rs`でWinSockを呼んで行います。

1つの接続の送受信は、`Connection::pump`にまとめます。届いたデータはすべて`RecvBuffer`に移すので、切断もここで分かります。
`Connection`は`Inner`を参照せず、使う関数はどれも利用者のコードを呼びません。

`Dx`が終了するときは、`NetworkState::shut_down`がすべてのソケットを閉じます。残っているハンドルは、ソケットを持ちません。

### 非同期読み込み

`Dx`とハンドルは、別のスレッドに送れません。そこで、1つの読み込みを次の3つの段階に分けます。

1. `Dx::async_load()`の関数が、引数を確かめ、読み込みに使う設定を写し、パスをフルパスにします。
2. 作業スレッドが、ファイルを読み、復号し、変換して、別のスレッドに送れる値(`PreparedGraph`、`PreparedModel`、
   `PreparedSound`など)を作ります。
3. `process_message`か、終わるのを待つ関数が、`Dx`のスレッドで、その値からハンドルを作ります。

`AsyncLoad::start`に、1の結果と、2と3の処理を渡します。新しい種類の読み込みを加えるときは、待つ関数(`Dx::load_…`)と
同じ処理を使うように、2の処理を`Dx`ではなく`Loader`、`GraphSupport`、`SoundLoadSettings`などから呼べる形で書き、
`Dx::load_…`では、2と3を続けて行います。時間のかかる処理が2になければ、`AsyncLoad::defer`を使います。

- 設定: 2で使う設定は、DXアーカイブの設定も含めて、1で写します。`Loader`は、読み込み方法と利用者の画像の読み込み方法の写しと、そのスレッドのCOMを持ちます。
  2で記録するログは`Loader`に貯め、3で出力します。
- 順序: 作業スレッドは、始めた順に処理を取り出します。3の順は決まっていません。画像の作り直しのように、既存のものを変える
  処理では、`start_in_order`に変えるものを渡します。同じものを変える処理は、始めた順に行います。
- 取り消し: `AsyncLoadTask`を破棄すると、始まっていない処理は行わず、進んでいる処理の結果は捨てます。3は行わないので、
  2では、`Dx`の状態を変えないでください。
- 待つ関数: 始まっていない処理は、待つスレッドで行います。すべての作業スレッドがふさがっていても、待つものは1つだけです。
- 利用者のコード: 2では、利用者の`StreamFunction`などが動きます。panicは`Outcome`に変えて、結果のエラーにします。
  3の後で呼ぶコールバックと、取り消しで破棄する値は、`RefCell`の借用とロックを手放してから扱います。
- 終了: `Inner::shut_down`は、始まっていない処理を捨て、進んでいる処理を待ってから、ほかの資源を解放します。
  `AsyncLoadTask`が残っていても、2の結果と3の処理は、このときに破棄します。2の結果は、COMオブジェクトを持っていても
  COMを保持しないためです。

モデルの物理演算では、呼んだ順に時間を進める必要があります。`Simulation::steps`に進める時間を貯め、最初に動いたスレッドが、
貯まっている分を順に計算します。

## 試験

`Dx`を使う試験は`crates/dxrust/tests/`に置き、最初に`let _lock = common::lock();`を書きます。
設定は`common::builder()`から始めます。WARPで描画し、ウィンドウが前面になくても止まりません。
ログは出力しません。`Dx::builder()`から始める試験では、`out_application_log_valid_flag(false)`を設定するか、
一時フォルダーに出力します。
画素は、`dxrust::testing::read_back_screen`と`read_back_graph`で読み戻し、`common::assert_pixels`で比べます。
16ビットの形式とキューブマップの面は、`read_back_graph_surface`で、テクスチャの形式のまま読み戻します。

フォントの試験で、指定した太さの書体がないと、GDIが太字を合成することがあります(Arialでは、既定の太さの6で合成され、5と9では
合成されません)。合成の時間は、文字の大きさのおよそ4乗で増えます。倍率を掛けた大きさが4096を超える文字は、合成されない太さ
(Arialなら4か7)か、「.」のような枠の小さい文字で試験します。

デバイスの復旧の試験では、`dxrust::testing::lose_device`でデバイスが失われたことにします。`fail_device_rebuilds`は、
作り直しを決めた回数だけ失敗させます。

音の試験では、`dxrust::testing::ManualSoundOutput`を機器の代わりに使い、出力された標本を比べます。
ストリーム再生の音では、`wait_stream_sound`で標本がそろうのを待ってから、次の音を受け取ります。

各出力方式が機器に渡す内容は、`backend/`の単体試験で、COMのインターフェイスや`waveOut…`関数の偽物を使って調べます。
`tests/sound_output.rs`は、本物の機器にも出力します。機器がなければ、選んだ方式の関数が失敗したことを確かめます。

圧縮した音の試験データは、`common/sound_codec.rs`で、試験の実行時に作ります。ファイルとしては保存しません。

- G.711とADPCMは、仕様のとおりにビット列を並べ、仕様から書いた復号器の結果と、値の一致を確かめます。
- MP3、AAC、WMA、FLACは、`Wave::sweep`で計算した、高さの変わる音を、`Wave::encode_file`で、OSの符号化器
  (Media FoundationのSink Writer)を使って変換します。同じ周波数とチャンネルの数の設定のうち、最も高い
  ビットレートを使います。Wineでは動きません。
  WindowsのMP3の符号化器は、終わりの数フレームを書かないことがあるので、MP3では後ろに無音を足します。
- WAVファイルの中の圧縮形式は、同じ波形を、`Wave::encode_acm`で、ACMの符号化器を使って変換したものも試します。
- 元の波形と照合するときは、`assert_similar`で、遅れを決めた範囲から探し、誤差の電力が元の波形の1/1000(30デシベル。ADPCMとG.711は1/100、GSM 6.10は約1/4)
  以下であることを確かめます。遅れの上限は、形式ごとのフレームの大きさから決めています。

MIDIの試験では、`dxrust::testing::ManualMidiOutput`を音源の代わりに使い、`advance`で時刻を進めて、送られたメッセージを
比べます。

動画の試験では、`dxrust::testing::set_movie_clock`で時計を止め、時刻を1つずつ進めます。
試験用の動画は、`common::movie::Source`に、大きさ、フレームレート、フレームと座標から画素を決める関数、位置から音声の標本を
決める関数を書いて、試験の実行時に作ります。ファイルとしては保存しません。

- 画素と標本を正確に比べる試験では、`Source::avi`で、無圧縮のAVI(24ビットか32ビットのRGBと、PCMか浮動小数点数の音声)のバイト列を作ります。
- 圧縮した動画の試験では、`Source::write_mp4`で、OSの符号化器(Media FoundationのSink Writer)を使って、
  H.264とAACのMP4を作ります。色が変わるので、離れた色を使い、許容誤差を付けて比べます。Wineでは動きません。
- Ogg Theoraの動画の試験では、`dxrust-codec`の試験の共通処理(`crates/dxrust-codec/tests/common/`)で、映像と音声の
  パケットからファイルを組み立てます。音声は、同じものを`VorbisReader`で読んだ標本と比べます。

ジョイパッドの試験では、`common::joypad::Joypads::install`で、OSの機能を偽の装置に替えてから初期化します。
DirectInputの装置はCOMの偽の実装で、アクセス権と占有の順序の決まりも調べます。

`tests/samples.rs`は、`examples/`のサンプルの処理を取り込んで、描いた画素と出力した音を調べます。`main`は、サンプルの実行ファイルを
起動し、ウィンドウを閉じると正常に終わることで確かめます。この試験だけを動かすときは、先に`cargo build -p dxrust --examples`を実行します。
サンプルを加えたら、この試験と`README.md`の表にも加えます。

`tests/documents.rs`は、`docs/api-inventory.csv`とソースコード、`THIRD_PARTY_NOTICES.md`と`Cargo.lock`が一致することを調べます。
公開APIの名前を変えたり、依存関係を変えたりしたときは、これらの文書も直します。

`testing`機能は、`dxrust`自身への開発時の依存で有効になります。利用者のビルドには含まれません。

Linuxでは、次のように検査します。

```sh
cargo test -p dxrust-core -p dxrust-codec -p dxrust-model
cargo test -p dxrust --test documents
cargo clippy --tests --workspace --locked --target x86_64-pc-windows-msvc -- --deny warnings
cargo clippy --workspace --locked --target x86_64-pc-windows-msvc -- --deny warnings
cargo clippy --examples -p dxrust --locked --target x86_64-pc-windows-msvc -- --deny warnings
```

2つ目のclippyは、`testing`機能なしのビルドを調べます。CIでは実行しません。
