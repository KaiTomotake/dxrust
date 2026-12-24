//! 音声パケットの復号(仕様の4.3節)。

use std::f64::consts::FRAC_PI_2;

use dxrust_core::SoundDataError;

use super::{
    bits::BitReader,
    header::{Identification, Mapping, Mode, Setup},
    mdct::InverseMdct,
    residue::Work,
};

/// 1つのストリームの復号器。前のブロックの後半を保持し、次のブロックの前半と重ねる。
pub(super) struct Decoder {
    header: Identification,
    setup: Setup,
    /// 短いブロックと長いブロックの変換。
    transforms: [InverseMdct; 2],
    /// ブロックの大きさの半分にわたって、0から1まで上がる窓。
    slopes: [Vec<f32>; 2],
    channels: Vec<Channel>,
    /// チャンネルごとのスペクトル。
    spectra: Vec<Vec<f32>>,
    /// `Channel::previous`に入っているブロックが長いか。まだなければ`None`。
    previous: Option<bool>,
    work: Work,
}

struct Channel {
    /// 包絡線。
    curve: Vec<f32>,
    /// 今のブロックの前半と後半。窓は掛けていない。
    first: Vec<f32>,
    second: Vec<f32>,
    /// 前のブロックの後半。窓は掛けていない。
    previous: Vec<f32>,
}

impl Decoder {
    /// `setup_packet`の表の大きさは、`Setup::read`で確かめてあるものとする。
    pub fn new(header: Identification, setup_packet: &[u8]) -> Result<Self, SoundDataError> {
        let mut budget = usize::MAX;
        let setup = Setup::read(setup_packet, &header, &mut budget)?;
        let channel_count = usize::from(header.channels);
        let half = header.block_sizes[1] / 2;
        Ok(Self {
            header,
            setup,
            transforms: header.block_sizes.map(InverseMdct::new),
            slopes: header.block_sizes.map(slope),
            channels: (0..channel_count)
                .map(|_| Channel {
                    curve: vec![0.0; half],
                    first: vec![0.0; half],
                    second: vec![0.0; half],
                    previous: vec![0.0; half],
                })
                .collect(),
            spectra: vec![Vec::with_capacity(half); channel_count],
            previous: None,
            work: Work::default(),
        })
    }

    /// ブロックの種類を調べる。音声パケットでなければ`None`を返す。
    pub fn is_long(&self, packet: &[u8]) -> Option<bool> {
        let mode = self.setup.modes.read(&mut BitReader::new(packet))?;
        Some(mode.is_long)
    }

    /// パケットを復号し、前のブロックの中央から今のブロックの中央までの標本を`output`に書き込む。
    ///
    /// 標本は、`order`に書いた番号のチャンネルの順に並べる。最初のブロックでは何も書かない。
    /// 音声パケットでなければ無視する。
    pub fn decode(&mut self, packet: &[u8], order: &[usize], output: &mut Vec<f32>) {
        output.clear();
        let mut bits = BitReader::new(packet);
        let Some(mode) = self.setup.modes.read(&mut bits) else {
            return;
        };
        self.synthesize(&mut bits, mode);
        if let Some(previous) = self.previous {
            let previous_size = self.header.block_sizes[usize::from(previous)];
            let size = self.header.block_sizes[usize::from(mode.is_long)];
            let slope = &self.slopes[usize::from(previous && mode.is_long)];
            output.resize((previous_size + size) / 4 * order.len(), 0.0);
            for (index, &channel) in order.iter().enumerate() {
                let channel = &self.channels[channel];
                let output = output.iter_mut().skip(index).step_by(order.len());
                overlap(
                    &channel.previous[..previous_size / 2],
                    &channel.first[..size / 2],
                    slope,
                    output,
                );
            }
        }
        for channel in &mut self.channels {
            std::mem::swap(&mut channel.previous, &mut channel.second);
        }
        self.previous = Some(mode.is_long);
    }

    /// パケットの残りから、`Channel::first`と`Channel::second`を求める。
    fn synthesize(&mut self, bits: &mut BitReader, mode: Mode) {
        let setup = &self.setup;
        let books = &setup.books;
        let mapping = &setup.mappings[mode.mapping];
        let block = usize::from(mode.is_long);
        let half = self.header.block_sizes[block] / 2;

        // 包絡線のないチャンネルは、最後に必ず無音になる。
        let has_curve: Vec<bool> = self
            .channels
            .iter_mut()
            .zip(&mapping.channels)
            .map(|(channel, &submap)| {
                let floor = &setup.floors[mapping.submaps[submap].floor];
                let curve = &mut channel.curve[..half];
                floor.decode(bits, books, mode.is_long, curve).is_some()
            })
            .collect();
        let mut is_coded = has_curve.clone();
        for &[magnitude, angle] in &mapping.couplings {
            let either = is_coded[magnitude] || is_coded[angle];
            is_coded[magnitude] = either;
            is_coded[angle] = either;
        }
        for spectrum in &mut self.spectra {
            spectrum.resize(half, 0.0);
        }
        for (index, submap) in mapping.submaps.iter().enumerate() {
            let targets: Vec<(usize, bool)> = is_coded
                .iter()
                .copied()
                .enumerate()
                .filter(|&(channel, _)| mapping.channels[channel] == index)
                .collect();
            setup.residues[submap.residue].decode(
                bits,
                books,
                &targets,
                &mut self.spectra,
                &mut self.work,
            );
        }
        uncouple(mapping, &mut self.spectra);

        for ((channel, spectrum), has_curve) in self
            .channels
            .iter_mut()
            .zip(&mut self.spectra)
            .zip(has_curve)
        {
            let first = &mut channel.first[..half];
            let second = &mut channel.second[..half];
            if has_curve {
                for (value, curve) in spectrum.iter_mut().zip(&channel.curve) {
                    *value *= curve;
                }
                self.transforms[block].transform(spectrum, first, second);
            } else {
                first.fill(0.0);
                second.fill(0.0);
            }
        }
    }
}

/// 大きさと角度の組を、2つのチャンネルの値に戻す。
fn uncouple(mapping: &Mapping, spectra: &mut [Vec<f32>]) {
    for &pair in mapping.couplings.iter().rev() {
        // 番号が異なることは、ヘッダーを読むときに確かめている。
        let Ok([magnitudes, angles]) = spectra.get_disjoint_mut(pair) else {
            continue;
        };
        for (magnitude, angle) in magnitudes.iter_mut().zip(angles) {
            let (m, a) = (*magnitude, *angle);
            (*magnitude, *angle) = match (m > 0.0, a > 0.0) {
                (true, true) => (m, m - a),
                (true, false) => (m + a, m),
                (false, true) => (m, m + a),
                (false, false) => (m - a, m),
            };
        }
    }
}

/// `size`の大きさのブロックどうしが重なる部分の、上がる側の窓。
fn slope(size: usize) -> Vec<f32> {
    let len = size / 2;
    (0..len)
        .map(|index| {
            let sin = ((index as f64 + 0.5) / len as f64 * FRAC_PI_2).sin();
            (FRAC_PI_2 * sin * sin).sin() as f32
        })
        .collect()
}

/// 前のブロックの後半と今のブロックの前半を重ね、2つの中央の間の標本を書き込む。
///
/// 重なる部分は、短いほうのブロックの半分の長さで、前のブロックの4分の3の点と、今のブロックの4分の1の点を
/// 中心とする。その外側では、片方の標本をそのまま使う。
fn overlap<'a>(
    previous: &[f32],
    current: &[f32],
    slope: &[f32],
    output: impl Iterator<Item = &'a mut f32>,
) {
    let (before, fading) = previous.split_at((previous.len() - slope.len()) / 2);
    let current = &current[(current.len() - slope.len()) / 2..];
    let (rising, after) = current.split_at(slope.len());
    let mixed = fading
        .iter()
        .zip(rising)
        .zip(slope.iter().zip(slope.iter().rev()))
        .map(|((&fading, &rising), (&up, &down))| fading * down + rising * up);
    let samples = before
        .iter()
        .copied()
        .chain(mixed)
        .chain(after.iter().copied());
    for (output, sample) in output.zip(samples) {
        // 壊れたデータの無限大と非数を、混ぜた音に広げない。
        *output = if sample.is_finite() { sample } else { 0.0 };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 窓は重ねると元の大きさに戻る() {
        for size in (6..=13).map(|exponent| 1 << exponent) {
            let slope = slope(size);
            assert_eq!(slope.len(), size / 2);
            assert!(slope.is_sorted());
            for (index, (up, down)) in slope.iter().zip(slope.iter().rev()).enumerate() {
                // 復元のための条件。
                assert!((up * up + down * down - 1.0).abs() < 1e-6, "{size} {index}");
                // 仕様の4.3.1節の式。
                let inner = ((index as f64 + 0.5) / size as f64 * std::f64::consts::PI).sin();
                let expected = (std::f64::consts::FRAC_PI_2 * inner.powi(2)).sin();
                assert!((f64::from(*up) - expected).abs() < 1e-7, "{size} {index}");
            }
        }
    }
}
