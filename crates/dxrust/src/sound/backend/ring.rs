//! 機器が繰り返し再生するバッファの、読み書きの位置。

use super::Demand;

/// バッファの大きさより長く数え続ける、フレーム単位の位置。
#[derive(Debug)]
pub(super) struct Ring {
    /// バッファのフレームの数。
    len: u64,
    /// 機器が再生している位置。
    played: u64,
    /// これより前には、書いても間に合わない位置。
    safe: u64,
    /// 次に書く位置。
    written: u64,
    /// 間に合わず、書かずに飛ばしたフレームの数。
    skipped: u64,
}

impl Ring {
    pub(super) fn new(len: u32) -> Self {
        Self {
            len: len.into(),
            played: 0,
            safe: 0,
            written: 0,
            skipped: 0,
        }
    }

    /// 機器が知らせた、バッファの中の再生位置と、書き込める位置を反映する。
    ///
    /// 前に呼んでから、バッファの長さの9割の時間が過ぎる前に呼ばなければならない。
    /// 新しく再生し終えた範囲を返す。
    pub(super) fn advance(&mut self, play: u32, write: u32) -> std::ops::Range<u64> {
        let distance = |from: u64, to: u64| (to % self.len + self.len - from % self.len) % self.len;
        let before = self.played;
        let advanced = distance(before, play.into());
        // わずかに戻ったときは、1周したとみなさない。
        if advanced > self.len * 9 / 10 {
            return before..before;
        }
        self.played += advanced;
        self.safe = self.played + distance(play.into(), write.into());
        if self.written < self.safe {
            self.skipped += self.safe - self.written;
            self.written = self.safe;
        }
        before..self.played
    }

    /// 書き込める位置から`lead`フレーム先まで用意するために、求めるフレームの数を返す。
    pub(super) fn demand(&self, lead: u64) -> Demand {
        // 再生していない部分を上書きしない。
        let end = (self.safe + lead).min(self.played + self.len);
        match end.saturating_sub(self.written) {
            0 => Demand::Wait,
            frames => Demand::Frames(frames as usize),
        }
    }

    /// 続きの`frames`フレームを書く範囲を返す。
    pub(super) fn write(&mut self, frames: usize) -> std::ops::Range<u64> {
        let start = self.written;
        self.written += frames as u64;
        start..self.written
    }

    /// 書いた音のうち、機器が再生し終えたフレームの数を返す。
    pub(super) fn played(&self) -> u64 {
        self.played.saturating_sub(self.skipped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 書き込める位置から先に用意する() {
        let mut ring = Ring::new(100);
        // 開いた直後は、書き込める位置から書き始める。
        assert_eq!(ring.advance(0, 8), 0..0);
        assert_eq!(ring.demand(30), Demand::Frames(30));
        assert_eq!(ring.write(30), 8..38);
        assert_eq!(ring.demand(30), Demand::Wait);
        // 進んだ分だけ、続きに書く。
        assert_eq!(ring.advance(5, 13), 0..5);
        assert_eq!(ring.demand(30), Demand::Frames(5));
        assert_eq!(ring.write(5), 38..43);
        // 飛ばした8フレームは、再生した数に入れない。
        assert_eq!(ring.played(), 0);
        ring.advance(20, 28);
        assert_eq!(ring.played(), 12);
    }

    #[test]
    fn バッファの端を越えて数え続ける() {
        let mut ring = Ring::new(100);
        ring.advance(0, 0);
        for step in 1..=50_u64 {
            let position = step * 30;
            ring.write(30);
            let play = (position % 100) as u32;
            assert_eq!(ring.advance(play, play), position - 30..position);
            assert_eq!(ring.played(), position);
        }
        // 再生位置が終わりの近くで、書き込める位置が先頭に戻っているとき。
        ring.write(20);
        assert_eq!(ring.advance(50, 50), 1500..1550);
        assert_eq!(ring.advance(95, 5), 1550..1595);
        assert_eq!(ring.write(1), 1605..1606);
    }

    #[test]
    fn わずかに戻っても1周したとみなさない() {
        let mut ring = Ring::new(100);
        ring.advance(0, 5);
        ring.write(40);
        ring.advance(20, 25);
        assert_eq!(ring.advance(18, 23), 20..20);
        assert_eq!(ring.demand(20), Demand::Wait);
        assert_eq!(ring.advance(30, 35), 20..30);
        // 大きさの9割までは、進んだとみなす。
        assert_eq!(ring.advance(20, 25), 30..120);
    }

    #[test]
    fn 間に合わなかった分を飛ばす() {
        let mut ring = Ring::new(100);
        ring.advance(0, 0);
        ring.write(10);
        ring.advance(25, 30);
        assert_eq!(ring.demand(20), Demand::Frames(20));
        assert_eq!(ring.write(20), 30..50);
        // 飛ばした20フレームを除いて数える。
        ring.advance(50, 50);
        assert_eq!(ring.played(), 30);
    }

    #[test]
    fn 再生していない部分を上書きしない() {
        let mut ring = Ring::new(100);
        ring.advance(10, 80);
        // 再生位置の1周先までしか求めない。
        assert_eq!(ring.demand(60), Demand::Frames(30));
        ring.write(30);
        assert_eq!(ring.demand(60), Demand::Wait);
    }
}
