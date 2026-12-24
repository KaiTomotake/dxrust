# Ogg Theoraの試験データ

すべて、この試験のために作ったデータです。ライセンスはdxrustと同じ`MIT OR Apache-2.0`です。

| ファイル | 内容 |
|---|---|
| `yuv420.ogv`、`yuv422.ogv`、`yuv444.ogv`、`cropped.ogv` | `reference.c`が計算で作った画像を、公式の符号化器で変換したもの |
| `random_番号.ogv` | `tests/common/random_theora.rs`の`random_stream`に、番号と、大きさの上限の3を渡して作ったもの。公式の符号化器が使わない設定を含む |
| `truncated.ogv` | `random_167.ogv`の映像のパケットを、それぞれ先頭の3分の2に切り詰めたもの |
| `*.yuv` | 同じ名前の`.ogv`を、公式のライブラリで復号した画像。フレームごとに、表示する範囲のY'、Cb、Crの面を、上の行から並べたもの |

公式のライブラリは、Xiph.Org Foundationのlibtheora 1.1.1とlibogg 1.3.5です。libtheoraは、Ubuntuの[libtheora_1.1.1+dfsg.1.orig.tar.gz](http://archive.ubuntu.com/ubuntu/pool/main/libt/libtheora/libtheora_1.1.1+dfsg.1.orig.tar.gz)(SHA-256は`c59b0f07a7314dfe2ade15c41bc9f637f8a450fc6b340af61b81760629f28f90`)を、アセンブリを使わない設定でビルドしたものです。liboggは、Ubuntu 24.04の`libogg-dev` 1.3.5-3build1です。

アセンブリを使わないのは、x86用の処理の結果が仕様と異なるためです。仕様の7.9.3節の逆変換は、最後の`(値 + 8) >> 4`を、16ビットに収まらない値でも正しく計算します。x86用の処理は16ビットで計算するため、あふれることがあります。通常の動画では起きませんが、`random_1303.ogv`では結果が変わります。

作り直すときは、このフォルダーで次のように実行します。`<libtheora>`は、展開したソースのフォルダーです。

```sh
(cd <libtheora> && ./configure --prefix=/tmp/libtheora --disable-asm --disable-shared --disable-examples --disable-spec && make install)
gcc -O2 -I/tmp/libtheora/include -o /tmp/reference reference.c -L/tmp/libtheora/lib -ltheoraenc -ltheoradec -logg -lm
/tmp/reference encode .
/tmp/reference decode *.ogv
```

`random_番号.ogv`と`truncated.ogv`が生成の処理と一致することは、試験`乱数で作ったデータは生成の処理と一致する`が確かめます。
