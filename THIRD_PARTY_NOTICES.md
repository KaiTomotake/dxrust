# 第三者の著作権表示

dxrustが参考にしたもの、または含むものの著作権表示です。
依存クレートやアルゴリズムを追加する作業単位が、必要な表示をここに追記します。

## DxLib

dxrustは、DxLibの機能、挙動、ファイル形式を参考にしています。DxLibのソースコードは含みません。
dxrustはDxLibの公式の製品ではありません。

```text
DX Library Copyright (C) 2001-2025 Takumi Yamada.
```

配布元: <https://dxlib.xsrv.jp/index.html>

## encoding_rs

文字コードの変換に使っています。著作権はMozilla Foundationにあり、ライセンスは`Apache-2.0 OR MIT`です。
WHATWGのEncoding Standardから作られた変換表を含み、その部分には次のライセンスが適用されます。

```text
Copyright © WHATWG (Apple, Google, Mozilla, Microsoft).

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its
   contributors may be used to endorse or promote products derived from
   this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

配布元: <https://github.com/hsivonen/encoding_rs>

## Mersenne Twister

乱数(`RandHandle`)は、松本眞と西村拓士が公開したMersenne Twister(MT19937)の漸化式と調律を使っています。
コードは新しく書いたもので、元のプログラムは含みません。元のプログラムの著作権表示と条件は次のとおりです。

```text
Copyright (C) 1997 - 2002, Makoto Matsumoto and Takuji Nishimura,
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

  1. Redistributions of source code must retain the above copyright
     notice, this list of conditions and the following disclaimer.

  2. Redistributions in binary form must reproduce the above copyright
     notice, this list of conditions and the following disclaimer in the
     documentation and/or other materials provided with the distribution.

  3. The names of its contributors may not be used to endorse or promote
     products derived from this software without specific prior written
     permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED.  IN NO EVENT SHALL THE COPYRIGHT OWNER OR
CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL,
EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO,
PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

配布元: <http://www.math.sci.hiroshima-u.ac.jp/m-mat/MT/emt.html>

## jpeg-encoder

JPEGの保存に使っています。著作権はVolker Ströbelにあり、ライセンスは`(MIT OR Apache-2.0) AND IJG`です。
離散コサイン変換は、Independent JPEG Groupのソフトウェアをmozjpegを経てRustに移植したもので、次の条件が適用されます。
実行ファイルだけを配布するときは、付属の文書に次の文を書く必要があります。

> this software is based in part on the work of the Independent JPEG Group

```text
Conditions of distribution and use
==================================

In plain English:

1. We don't promise that this software works.  (But if you find any bugs,
   please let us know!)
2. You can use this software for whatever you want.  You don't have to pay us.
3. You may not pretend that you wrote this software. If you use it in a
   program, you must acknowledge somewhere in your documentation that
   you've used the IJG code.

In legalese:

The authors make NO WARRANTY or representation, either express or implied,
with respect to this software, its quality, accuracy, merchantability, or
fitness for a particular purpose.  This software is provided "AS IS", and you,
its user, assume the entire risk as to its quality and accuracy.

This software is copyright (C) 1991-2020, Thomas G. Lane, Guido Vollbeding.
All Rights Reserved except as specified below.

Permission is hereby granted to use, copy, modify, and distribute this
software (or portions thereof) for any purpose, without fee, subject to these
conditions:
(1) If any part of the source code for this software is distributed, then this
README file must be included, with this copyright and no-warranty notice
unaltered; and any additions, deletions, or changes to the original files
must be clearly indicated in accompanying documentation.
(2) If only executable code is distributed, then the accompanying
documentation must state that "this software is based in part on the work of
the Independent JPEG Group".
(3) Permission for use of this software is granted only if the user accepts
full responsibility for any undesirable consequences; the authors accept
NO LIABILITY for damages of any kind.

These conditions apply to any software derived from or based on the IJG code,
not just to the unmodified library.  If you use our work, you ought to
acknowledge us.

Permission is NOT granted for the use of any IJG author's name or company name
in advertising or publicity relating to this software or products derived from
it. This software may be referred to only as "the Independent JPEG Group's
software".

We specifically permit and encourage the use of this software as the basis of
commercial products, provided that all warranty or liability claims are
assumed by the product vendor.
```

配布元: <https://github.com/vstroebel/jpeg-encoder>

## fax

TIFFのファクス圧縮の展開に使っています。

```text
Copyright © 2021 The pdf-rs contributers.

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the “Software”), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED “AS IS”, WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

配布元: <https://github.com/pdf-rs/fax>

## simd-adler32

PNGの圧縮と展開に使う`fdeflate`などが、検査値の計算に使っています。

```text
MIT License

Copyright (c) [2021] [Marvin Countryman]

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

配布元: <https://github.com/mcountryman/simd-adler32>

## ほかの依存クレート

次のクレートは、`MIT`か`Apache-2.0`を選んで使えます。dxrustは`Apache-2.0`を選びます。条文は[LICENSE-APACHE](LICENSE-APACHE)にあります。
どのクレートにも、`Apache-2.0`が引き継ぎを求める`NOTICE`ファイルはありません。

| クレート | ライセンス | 配布元 |
|---|---|---|
| `adler2` | `0BSD OR MIT OR Apache-2.0` | <https://github.com/oyvindln/adler2> |
| `bitflags` | `MIT OR Apache-2.0` | <https://github.com/bitflags/bitflags> |
| `cfg-if` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/cfg-if> |
| `core_detect` | `MIT OR Apache-2.0` | <https://github.com/thomcc/core_detect> |
| `crc32fast` | `MIT OR Apache-2.0` | <https://github.com/srijs/rust-crc32fast> |
| `fdeflate` | `MIT OR Apache-2.0` | <https://github.com/image-rs/fdeflate> |
| `flate2` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/flate2-rs> |
| `miniz_oxide` | `MIT OR Zlib OR Apache-2.0` | <https://github.com/Frommi/miniz_oxide> |
| `png` | `MIT OR Apache-2.0` | <https://github.com/image-rs/image-png> |
| `scopeguard` | `MIT OR Apache-2.0` | <https://github.com/bluss/scopeguard> |
| `simdutf8` | `MIT OR Apache-2.0` | <https://github.com/rusticstuff/simdutf8> |
| `thiserror` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/thiserror> |
| `weezl` | `MIT OR Apache-2.0` | <https://github.com/image-rs/weezl> |
| `windows` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-collections` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-core` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-future` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-link` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-numerics` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-reference` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-result` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-strings` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-threading` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-time` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `zune-core` | `MIT OR Apache-2.0 OR Zlib` | <https://github.com/etemesi254/zune-image> |
| `zune-jpeg` | `MIT OR Apache-2.0 OR Zlib` | <https://github.com/etemesi254/zune-image> |

## ビルドのときだけ使うクレート

次のクレートは、コードの生成に使うか、選択できる依存として`Cargo.lock`に記録されているだけで、作られるプログラムには含まれません。

| クレート | ライセンス | 配布元 |
|---|---|---|
| `multiversion_no_op` | `Apache-2.0 OR MIT` | <https://github.com/hsivonen/multiversion_no_op> |
| `proc-macro2` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/proc-macro2> |
| `quote` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/quote> |
| `rustversion` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/rustversion> |
| `syn` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/syn> |
| `thiserror-impl` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/thiserror> |
| `unicode-ident` | `(MIT OR Apache-2.0) AND Unicode-3.0` | <https://github.com/dtolnay/unicode-ident> |
| `windows-implement` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-interface` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `zlib-rs` | `Zlib` | <https://github.com/trifectatechfoundation/zlib-rs> |
