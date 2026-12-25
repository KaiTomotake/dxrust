/// 混ぜたステレオの音を、出力機器のサンプリング周波数に変換します。
///
/// 続けて呼ぶと、前の続きから変換します。間の標本は、前後の標本から直線で補います。
#[derive(Debug, Clone)]
pub struct RateConverter {
    from: u64,
    to: u64,
    /// `history[0]`から見た次の出力の位置。1フレームを`to`として数え、常に`to`より小さい。
    phase: u64,
    /// 前に受け取った最後の2フレーム。
    history: [[f32; 2]; 2],
}

impl RateConverter {
    /// 元の周波数と、変換した後の周波数を指定して作ります。
    ///
    /// # Panics
    ///
    /// どちらかが0のとき。
    pub fn new(from: u32, to: u32) -> Self {
        assert!(from > 0 && to > 0, "周波数は1以上にしてください");
        Self {
            from: from.into(),
            to: to.into(),
            phase: 0,
            history: [[0.0; 2]; 2],
        }
    }

    /// 次に`output_len`フレームを作るために必要な、元のフレームの数を返します。
    pub fn needed(&self, output_len: usize) -> usize {
        ((self.phase + output_len as u64 * self.from) / self.to) as usize
    }

    /// `output`を満たす分だけ変換します。
    ///
    /// # Panics
    ///
    /// `input`の長さが、[`needed`](Self::needed)の値と異なるとき。
    pub fn convert(&mut self, input: &[[f32; 2]], output: &mut [[f32; 2]]) {
        assert_eq!(
            input.len(),
            self.needed(output.len()),
            "元のフレームの数が合いません"
        );
        let history = self.history;
        let frame = |index: usize| match index.checked_sub(history.len()) {
            Some(index) => input[index],
            None => history[index],
        };
        let mut position = self.phase;
        for output in output {
            let index = (position / self.to) as usize;
            let rate = (position % self.to) as f32 / self.to as f32;
            let (a, b) = (frame(index), frame(index + 1));
            *output = [0, 1].map(|channel| a[channel] + (b[channel] - a[channel]) * rate);
            position += self.from;
        }
        self.history = [frame(input.len()), frame(input.len() + 1)];
        self.phase = position % self.to;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 左が`index + 1`、右が`-2 * (index + 1)`の音。
    fn ramp(range: std::ops::Range<usize>) -> Vec<[f32; 2]> {
        range
            .map(|index| [(index + 1) as f32, -2.0 * (index + 1) as f32])
            .collect()
    }

    fn convert(converter: &mut RateConverter, input: &[[f32; 2]], len: usize) -> Vec<[f32; 2]> {
        let mut output = vec![[f32::NAN; 2]; len];
        converter.convert(input, &mut output);
        output
    }

    #[test]
    fn 間の標本を直線で補う() {
        // 2倍にすると、元の標本と、隣との中間の値が交互に並ぶ。始めの2フレームは無音。
        let mut converter = RateConverter::new(100, 200);
        assert_eq!(converter.needed(8), 4);
        let output = convert(&mut converter, &ramp(0..4), 8);
        let left = [0.0, 0.0, 0.0, 0.5, 1.0, 1.5, 2.0, 2.5];
        assert_eq!(output, left.map(|left| [left, -2.0 * left]));
        // 続きは、前の標本からつながる。
        let output = convert(&mut converter, &ramp(4..6), 4);
        assert_eq!(output, [3.0, 3.5, 4.0, 4.5].map(|left| [left, -2.0 * left]));
    }

    #[test]
    fn 周波数を下げるときは間を飛ばす() {
        let mut converter = RateConverter::new(300, 100);
        assert_eq!(converter.needed(3), 9);
        let output = convert(&mut converter, &ramp(0..9), 3);
        assert_eq!(output, [0.0, 2.0, 5.0].map(|left| [left, -2.0 * left]));
        let output = convert(&mut converter, &ramp(9..12), 1);
        assert_eq!(output, [[8.0, -16.0]]);
    }

    #[test]
    fn 分け方によらず同じ結果になる() {
        for (from, to) in [(44100, 48000), (48000, 44100), (44100, 192_000), (7, 7)] {
            let mut whole = RateConverter::new(from, to);
            let input: Vec<_> = (0..whole.needed(1000))
                .map(|index| [(index * 37 % 101) as f32, (index * 53 % 89) as f32])
                .collect();
            let expected = convert(&mut whole, &input, 1000);

            let mut parts = RateConverter::new(from, to);
            let (mut output, mut rest) = (Vec::new(), &input[..]);
            for len in [1, 0, 2, 147, 350, 500] {
                let (head, tail) = rest.split_at(parts.needed(len));
                output.extend(convert(&mut parts, head, len));
                rest = tail;
            }
            assert!(rest.is_empty());
            assert_eq!(output, expected, "{from}Hzから{to}Hz");
        }
    }

    #[test]
    fn 長く続けても数がずれない() {
        let mut converter = RateConverter::new(44100, 48000);
        let mut total = 0;
        for _ in 0..1000 {
            let needed = converter.needed(480);
            total += needed;
            converter.convert(&vec![[0.0; 2]; needed], &mut [[0.0; 2]; 480]);
        }
        assert_eq!(total, 441_000);
    }

    #[test]
    #[should_panic(expected = "元のフレームの数が合いません")]
    fn 元のフレームの数が違うとpanicする() {
        RateConverter::new(1, 1).convert(&[[0.0; 2]; 2], &mut [[0.0; 2]; 3]);
    }

    #[test]
    #[should_panic(expected = "周波数は1以上にしてください")]
    fn 周波数が0だとpanicする() {
        RateConverter::new(44100, 0);
    }
}
