//! 包絡線で割ったスペクトル(仕様の8章)。

use dxrust_core::SoundDataError;

use super::{TRUNCATED_SETUP, bits::BitReader, codebook::Codebook, invalid};

/// 値を重ねて表す段の最大の数。
const PASSES: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// 区分の中で、ベクトルの要素を等間隔に離して置く。種類0。
    Spread,
    /// ベクトルを順に並べる。種類1。
    Sequential,
    /// すべてのチャンネルを交互に並べた1本の列を、種類1と同じ方法で表す。種類2。
    Interleaved,
}

pub(super) struct Residue {
    layout: Layout,
    begin: usize,
    end: usize,
    partition_size: usize,
    class_book: usize,
    /// 分類ごと、段ごとの符号表。
    books: Vec<[Option<usize>; PASSES]>,
}

/// 復号に使う作業領域。パケットごとの確保を避けるために使い回す。
#[derive(Default)]
pub(super) struct Work {
    /// 列ごとの、区分の分類。
    classes: Vec<Vec<u8>>,
    interleaved: Vec<f32>,
}

impl Residue {
    pub fn read(bits: &mut BitReader, books: &[Codebook]) -> Result<Self, SoundDataError> {
        let mut read = |count| bits.read(count).ok_or(TRUNCATED_SETUP);
        let layout = match read(16)? {
            0 => Layout::Spread,
            1 => Layout::Sequential,
            2 => Layout::Interleaved,
            _ => return Err(invalid("residueの種類が不正です")),
        };
        let begin = read(24)? as usize;
        let end = read(24)? as usize;
        let partition_size = read(24)? as usize + 1;
        let class_count = read(6)? as usize + 1;
        let class_book = read(8)? as usize;

        let mut cascades = Vec::with_capacity(class_count);
        for _ in 0..class_count {
            let low = read(3)?;
            let high = if read(1)? != 0 { read(5)? } else { 0 };
            cascades.push(high << 3 | low);
        }
        let mut class_books = Vec::with_capacity(class_count);
        for cascade in cascades {
            let mut row = [None; PASSES];
            for (pass, slot) in row.iter_mut().enumerate() {
                if cascade >> pass & 1 != 0 {
                    let book = read(8)? as usize;
                    if !books.get(book).is_some_and(Codebook::has_vectors) {
                        return Err(invalid("residueの符号表が不正です"));
                    }
                    *slot = Some(book);
                }
            }
            class_books.push(row);
        }

        let fits = books.get(class_book).is_some_and(|book| {
            book.dimensions() > 0
                && u32::try_from(book.dimensions())
                    .ok()
                    .and_then(|dimensions| class_count.checked_pow(dimensions))
                    .is_some_and(|combinations| combinations <= book.entries())
        });
        if !fits {
            return Err(invalid("residueの分類の符号表が不正です"));
        }
        Ok(Self {
            layout,
            begin,
            end,
            partition_size,
            class_book,
            books: class_books,
        })
    }

    /// `channels`のうち`targets`の列に、パケットから読んだ値を書き込む。
    ///
    /// `targets`には、チャンネルの番号と、値が書かれているかを並べる。書かれていない列は0にする。
    /// パケットが途中で終わったときは、残りを0にする。
    pub fn decode(
        &self,
        bits: &mut BitReader,
        books: &[Codebook],
        targets: &[(usize, bool)],
        channels: &mut [Vec<f32>],
        work: &mut Work,
    ) {
        for &(channel, _) in targets {
            channels[channel].fill(0.0);
        }
        let coded: Vec<usize> = targets
            .iter()
            .filter(|target| target.1)
            .map(|target| target.0)
            .collect();
        let Some(&first) = coded.first() else {
            return;
        };
        let len = channels[first].len();
        // パケットの途中の終わりは、正しいデータでも起こる。
        if self.layout == Layout::Interleaved {
            // この種類では、1つでも書かれていれば、すべてのチャンネルが含まれる。
            let mut interleaved = std::mem::take(&mut work.interleaved);
            interleaved.clear();
            interleaved.resize(len * targets.len(), 0.0);
            let _ = self.decode_vectors(bits, books, &mut [&mut interleaved], &mut work.classes);
            for (index, &(channel, _)) in targets.iter().enumerate() {
                let source = interleaved.iter().skip(index).step_by(targets.len());
                for (output, &value) in channels[channel].iter_mut().zip(source) {
                    *output = value;
                }
            }
            work.interleaved = interleaved;
        } else {
            let mut vectors: Vec<&mut [f32]> = channels
                .iter_mut()
                .enumerate()
                .filter(|(channel, _)| coded.contains(channel))
                .map(|(_, vector)| vector.as_mut_slice())
                .collect();
            let _ = self.decode_vectors(bits, books, &mut vectors, &mut work.classes);
        }
    }

    /// 同じ長さの列に、値を加える。パケットが途中で終わったら`None`を返す。
    fn decode_vectors(
        &self,
        bits: &mut BitReader,
        books: &[Codebook],
        vectors: &mut [&mut [f32]],
        classes: &mut Vec<Vec<u8>>,
    ) -> Option<()> {
        let len = vectors[0].len();
        let begin = self.begin.min(len);
        let partition_count = self.end.min(len).saturating_sub(begin) / self.partition_size;
        let class_book = &books[self.class_book];
        let group = class_book.dimensions();

        classes.resize_with(vectors.len().max(classes.len()), Vec::new);
        for classes in classes.iter_mut() {
            classes.clear();
            classes.resize(partition_count, 0);
        }
        for pass in 0..PASSES {
            for start in (0..partition_count).step_by(group) {
                let partitions = start..partition_count.min(start + group);
                if pass == 0 {
                    for classes in &mut classes[..vectors.len()] {
                        let mut combined = class_book.decode(bits)? as usize;
                        // 最後の組が区分の数を超える分は捨てる。
                        for partition in (start..start + group).rev() {
                            if let Some(class) = classes.get_mut(partition) {
                                *class = (combined % self.books.len()) as u8;
                            }
                            combined /= self.books.len();
                        }
                    }
                }
                for partition in partitions {
                    let from = begin + partition * self.partition_size;
                    for (vector, classes) in vectors.iter_mut().zip(&*classes) {
                        if let Some(book) = self.books[usize::from(classes[partition])][pass] {
                            let output = &mut vector[from..from + self.partition_size];
                            self.add_partition(bits, &books[book], output)?;
                        }
                    }
                }
            }
        }
        Some(())
    }

    fn add_partition(
        &self,
        bits: &mut BitReader,
        book: &Codebook,
        output: &mut [f32],
    ) -> Option<()> {
        // 仕様では、区分の大きさはベクトルの次元で割り切れる。割り切れない分は捨てる。
        if self.layout == Layout::Spread {
            let step = output.len() / book.dimensions();
            for start in 0..step {
                let vector = book.decode_vector(bits)?;
                let output = output[start..].iter_mut().step_by(step);
                for (output, &value) in output.zip(vector) {
                    *output += value;
                }
            }
        } else {
            for output in output.chunks_mut(book.dimensions()) {
                let vector = book.decode_vector(bits)?;
                for (output, &value) in output.iter_mut().zip(vector) {
                    *output += value;
                }
            }
        }
        Some(())
    }
}
