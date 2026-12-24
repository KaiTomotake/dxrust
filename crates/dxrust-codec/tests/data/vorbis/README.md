# Ogg Vorbisの試験データ

すべて、この試験のために作ったデータです。ライセンスはdxrustと同じ`MIT OR Apache-2.0`です。

| ファイル | 内容 |
|---|---|
| `mono.ogg`、`stereo.ogg`、`stereo_low.ogg`、`surround.ogg` | `reference.c`が計算で作った音を、公式の符号化器で変換したもの |
| `random_番号.ogg` | `tests/common/random_vorbis.rs`の`random_stream`に番号を渡して作ったもの。公式の符号化器が使わない設定を含む |
| `*.f32` | 同じ名前の`.ogg`を、公式のライブラリで復号した標本。32ビット浮動小数点数(リトルエンディアン)を、Vorbisのチャンネルの順に並べたもの |

公式のライブラリは、Xiph.Org Foundationのlibvorbis 1.3.7とlibogg 1.3.5です(Ubuntu 24.04の`libvorbis-dev` 1.3.7-1build3と`libogg-dev` 1.3.5-3build1)。

作り直すときは、このフォルダーで次のように実行します。

```sh
gcc -O2 -o /tmp/reference reference.c -lvorbisfile -lvorbisenc -lvorbis -logg -lm
/tmp/reference encode .
/tmp/reference decode *.ogg
```

`random_番号.ogg`が生成の処理と一致することは、試験`乱数で作ったデータは生成の処理と一致する`が確かめます。
