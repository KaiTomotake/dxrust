//! フォントデータファイルからのフォントの作成と、ファイルの作成。

use std::{fs::File, io::Write as _, path::Path};

use super::{
    Font,
    FontDataFileOptions,
    FontDataOptions,
    FontImageBitDepth,
    FontOptions,
    FontResource,
    FontType,
    data_file::{DataFile, DataFileBuilder, FontInfo},
    source::Source,
};
use crate::{
    AsyncLoad,
    AsyncLoadTask,
    Dx,
    Error,
    FontError,
    OsError,
    handle::Handle,
    loader::Loader,
};

/// フォントデータファイルの関数です。
///
/// フォントデータファイルは、選んだ文字の字形の画像を保存した、DxLib独自の形式のファイルです。
/// 使うフォントがインストールされていない環境でも、同じ字形で文字を描けます。
impl Dx {
    /// フォントデータファイルからフォントを作ります。`LoadFontDataToHandle`に当たります。
    ///
    /// DxLibで作ったファイルと、[`Dx::create_font_data_file`]で作ったファイルを読めます。
    ///
    /// 作ったフォントは、[`Dx::create_font_to_handle`]で作ったフォントと同じように使えます。ただし、次の点が違います。
    ///
    /// - ファイルにない文字を描くと、[`FontError::GlyphNotFound`]になります。
    ///   [`Dx::add_substitution_font_to_handle`]で、代わりのフォントを登録できます。
    /// - 異体字は持てません。異体字の番号を無視して、元の文字を描きます。
    /// - [`Dx::font_state_to_handle`]は、ファイルを作ったときの設定を返します。ただし、[`FontOptions::font_type`]は、
    ///   画像のビット数が1なら[`FontType::Normal`]、4なら[`FontType::AntiAliasing4x4`]、8なら
    ///   [`FontType::AntiAliasing8x8`]に、[`FontOptions::adjust_size`]は`true`になります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{FontDataOptions, get_color};
    ///
    /// let font = dx.load_font_data_to_handle("title.dft", &FontDataOptions::default())?;
    /// dx.draw_string_to_handle(10, 10, "タイトル", get_color(255, 255, 255), &font)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - ファイルを読めないとき: [`Dx::file_read_fully_load`]と同じエラー
    /// - ほかは、[`Dx::load_font_data_from_mem_to_handle`]と同じです。
    #[doc(alias = "LoadFontDataToHandleWithStrLen")]
    pub fn load_font_data_to_handle(
        &self,
        path: impl AsRef<Path>,
        options: &FontDataOptions,
    ) -> Result<Font, Error> {
        self.create_data_font(self.file_read_fully_load(path)?, options)
    }

    /// メモリにあるフォントデータファイルの内容から、フォントを作ります。`LoadFontDataFromMemToHandle`に当たります。
    ///
    /// 内容は複製するため、作った後で`data`を破棄できます。
    ///
    /// # Errors
    ///
    /// - `options`の`cache_char_num`が0のとき: [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)
    /// - フォントデータファイルではないとき、対応していない版のとき、データが壊れているとき: [`FontError::InvalidDataFile`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`](crate::ImageError::OutOfMemory)
    ///
    /// 圧縮された字形の画像の誤りは、その文字を最初に使うときに、[`FontError::InvalidDataFile`]で返します。
    pub fn load_font_data_from_mem_to_handle(
        &self,
        data: &[u8],
        options: &FontDataOptions,
    ) -> Result<Font, Error> {
        self.create_data_font(data.to_vec(), options)
    }

    fn create_data_font(&self, data: Vec<u8>, options: &FontDataOptions) -> Result<Font, Error> {
        self.enter();
        options.validate()?;
        self.create_font_of(DataFile::parse(data)?, options)
    }

    fn create_font_of(&self, file: DataFile, options: &FontDataOptions) -> Result<Font, Error> {
        let inner = self.enter();
        // 名前などの、`source`で決まる項目は、`with_source`が置き換える。
        let font_options = FontOptions {
            size: file.size,
            thickness: file.thickness,
            italic: file.italic,
            edge_size: options.edge_size,
            cache_char_num: options.cache_char_num,
            cache_color_bit_depth: options.cache_color_bit_depth,
            premul_alpha: options.premul_alpha,
            ..Default::default()
        };
        let resource = FontResource::with_source(inner, Source::File(file), &font_options)?;
        Ok(Font(Handle::new(inner, resource)))
    }

    /// フォントデータファイルを作ります。`CreateFontDataFile`に当たります。
    ///
    /// `save_chars`の文字を、字形の画像にして保存します。`None`なら、U+FFFFまでの文字をすべて保存します。
    /// どちらも、フォントにない文字と、画像も幅もない文字は保存しません。重複した文字は1つにまとめます。
    /// 続けて並べる文字の組ごとの間隔の調整も、保存した文字どうしの分を保存します。
    ///
    /// フォントの字形を配布してよいかは、フォントの使用許諾で確認してください。
    /// 同じ名前のファイルがあれば上書きします。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{FontDataFileOptions, FontImageBitDepth};
    ///
    /// let options = FontDataFileOptions {
    ///     name: Some("Yu Gothic".into()),
    ///     size: 48,
    ///     bit_depth: FontImageBitDepth::Bit4,
    ///     ..Default::default()
    /// };
    /// dx.create_font_data_file("title.dft", &options, Some("タイトル 0123456789"))?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - `options`の値が、[`FontDataFileOptions`]の説明にある範囲にないとき: [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)
    /// - フォントを作れないとき、字形を得られないとき: [`Error::Font`]
    /// - 字形の大きさやデータの量が、ファイルで表せる範囲を超えるとき: [`FontError::DataFileTooLarge`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`](crate::ImageError::OutOfMemory)
    /// - ファイルを書き込めないとき: [`FontError::Save`]。途中まで書いたファイルが残ることがあります。
    #[doc(alias = "CreateFontDataFileWithStrLen")]
    pub fn create_font_data_file(
        &self,
        path: impl AsRef<Path>,
        options: &FontDataFileOptions,
        save_chars: Option<&str>,
    ) -> Result<(), Error> {
        let font = FontResource::new(self.enter(), &options.to_font_options())?;
        // 画像でできたフォントの字形は、必ず2段階になる。
        let bit_depth = match font.metrics().font_type {
            FontType::Normal => FontImageBitDepth::Bit1,
            _ => options.bit_depth,
        };
        let mut builder = DataFileBuilder::new(bit_depth);
        let mut push = |ch: char| {
            if !font.source.has_glyph(ch)? {
                return Ok(());
            }
            let glyph = font.create_glyph(ch, None)?;
            // 見えず、幅もない文字は、保存しても意味がない。
            if glyph.body.is_none() && glyph.advance == 0 {
                return Ok(());
            }
            builder.push(ch, &glyph)
        };
        match save_chars {
            Some(chars) => chars.chars().try_for_each(&mut push)?,
            None => ('\u{1}'..='\u{ffff}').try_for_each(&mut push)?,
        }
        let (tables, images) = builder.finish(&FontInfo {
            metrics: font.metrics(),
            size: options.size,
            thickness: options.thickness,
            italic: options.italic,
            max_width: font.max_width,
            height: font.height,
        })?;
        let path = path.as_ref();
        File::create(path)
            .and_then(|mut file| {
                file.write_all(&tables)?;
                file.write_all(&images)
            })
            .map_err(|error| {
                FontError::Save {
                    path: path.to_owned(),
                    source: OsError::from_io("フォントデータファイルへの書き込み", &error),
                }
                .into()
            })
    }
}

/// フォントの作成です。
impl AsyncLoad<'_> {
    /// [`Dx::create_font_to_handle`]を、[`Dx::process_message`]の中で行います。
    pub fn create_font_to_handle(&self, options: &FontOptions) -> AsyncLoadTask<Font> {
        let options = options.clone();
        self.defer(move |dx| dx.create_font_to_handle(&options))
    }

    /// [`Dx::load_font_data_to_handle`]の、別のスレッドで行う版です。
    pub fn load_font_data_to_handle(
        &self,
        path: impl AsRef<Path>,
        options: &FontDataOptions,
    ) -> AsyncLoadTask<Font> {
        self.load_data_font(
            self.dx.async_load_path(path.as_ref()),
            options,
            |loader, path| loader.file_read_fully_load(&path),
        )
    }

    /// [`Dx::load_font_data_from_mem_to_handle`]の、別のスレッドで行う版です。
    pub fn load_font_data_from_mem_to_handle(
        &self,
        data: impl Into<Vec<u8>>,
        options: &FontDataOptions,
    ) -> AsyncLoadTask<Font> {
        self.load_data_font(data.into(), options, |_, data| Ok(data))
    }

    fn load_data_font<P: Send + 'static>(
        &self,
        source: P,
        options: &FontDataOptions,
        read: fn(&Loader, P) -> Result<Vec<u8>, Error>,
    ) -> AsyncLoadTask<Font> {
        let options = options.clone();
        let work_options = options.clone();
        self.start(
            Ok(source),
            move |loader, source| {
                let data = read(loader, source)?;
                work_options.validate()?;
                DataFile::parse(data)
            },
            move |dx, file| dx.create_font_of(file, &options),
        )
    }
}
