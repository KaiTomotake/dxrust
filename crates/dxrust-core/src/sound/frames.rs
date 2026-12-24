//! 左右にまとめた標本の列。

use std::collections::VecDeque;

use crate::SoundDataError;

/// 1つの塊に入れる組の数。1回に解放する大きさと、短い標本をまとめる大きさを決める。
const CHUNK_FRAMES: usize = 4096;

/// 左右にまとめた標本の列です。[`SamplePlayer::to_stereo`](crate::SamplePlayer::to_stereo)で作り、
/// [`SamplePlayer::add`](crate::SamplePlayer::add)に渡します。
///
/// 小さな塊に分けて持つため、長い列でも、標本を複製せずに短い時間でつなげられます。
#[derive(Debug, Default)]
pub struct StereoFrames {
    /// どの塊も空ではない。
    chunks: VecDeque<Vec<[f32; 2]>>,
    /// 先頭の塊のうち、使い終えた数。
    start: usize,
    /// 使い終えていない数。
    len: usize,
}

impl StereoFrames {
    pub(super) fn new(
        mut frames: impl ExactSizeIterator<Item = [f32; 2]>,
    ) -> Result<Self, SoundDataError> {
        let len = frames.len();
        let mut chunks = VecDeque::new();
        chunks
            .try_reserve_exact(len.div_ceil(CHUNK_FRAMES))
            .map_err(|_| SoundDataError::OutOfMemory)?;
        while frames.len() > 0 {
            let count = frames.len().min(CHUNK_FRAMES);
            let mut chunk = Vec::new();
            chunk
                .try_reserve_exact(count)
                .map_err(|_| SoundDataError::OutOfMemory)?;
            chunk.extend(frames.by_ref().take(count));
            chunks.push_back(chunk);
        }
        Ok(Self {
            chunks,
            start: 0,
            len,
        })
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    /// 先頭の組と、その次の組。
    pub(super) fn first_two(&self) -> [Option<[f32; 2]>; 2] {
        let Some(chunk) = self.chunks.front() else {
            return [None; 2];
        };
        let second = chunk
            .get(self.start + 1)
            .or_else(|| self.chunks.get(1)?.first());
        [chunk.get(self.start).copied(), second.copied()]
    }

    /// `other`を後ろにつなげる。`other`は、まだ先頭を取り除いていないもの。失敗したときは何も変えない。
    pub(super) fn append(&mut self, mut other: Self) -> Result<(), SoundDataError> {
        debug_assert_eq!(other.start, 0);
        if let Some(last) = self.chunks.back_mut()
            && last.capacity() - last.len() >= other.len
        {
            last.extend(other.chunks.iter().flatten());
        } else {
            if let Some(last) = other.chunks.back_mut() {
                // 次の短い標本を、同じ塊に入れられるようにする。
                last.try_reserve_exact(CHUNK_FRAMES.saturating_sub(last.len()))
                    .map_err(|_| SoundDataError::OutOfMemory)?;
            }
            self.chunks
                .try_reserve(other.chunks.len())
                .map_err(|_| SoundDataError::OutOfMemory)?;
            self.chunks.append(&mut other.chunks);
        }
        self.len += other.len;
        Ok(())
    }

    /// 先頭から`count`組までを取り除き、取り除いた数を返す。
    pub(super) fn advance(&mut self, count: usize) -> usize {
        let count = count.min(self.len);
        self.len -= count;
        self.start += count;
        while let Some(chunk) = self.chunks.front()
            && self.start >= chunk.len()
        {
            self.start -= chunk.len();
            self.chunks.pop_front();
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `start`から1ずつ増える値を左に、その符号を変えた値を右に並べる。
    fn count_up(start: usize, len: usize) -> StereoFrames {
        let frames = (start..start + len).map(|value| [value as f32, -(value as f32)]);
        StereoFrames::new(frames).unwrap()
    }

    #[test]
    fn どこで分けてつなげても順に取り出せる() {
        let mut frames = StereoFrames::default();
        assert_eq!(frames.first_two(), [None; 2]);
        let mut total = 0;
        for len in [
            1,
            1,
            0,
            CHUNK_FRAMES - 3,
            2,
            CHUNK_FRAMES,
            CHUNK_FRAMES + 1,
            5,
            3 * CHUNK_FRAMES,
            1,
        ] {
            frames.append(count_up(total, len)).unwrap();
            total += len;
            assert_eq!(frames.len(), total);
        }
        let mut position = 0;
        for count in [0, 1, 2, 1, 2 * CHUNK_FRAMES, 7].into_iter().cycle() {
            let expected = [position, position + 1]
                .map(|value| (value < total).then(|| [value as f32, -(value as f32)]));
            assert_eq!(frames.first_two(), expected, "{position}");
            if position == total {
                break;
            }
            let advanced = frames.advance(count);
            assert_eq!(advanced, count.min(total - position));
            position += advanced;
            assert_eq!(frames.len(), total - position);
        }
        assert!(frames.chunks.is_empty());
        // 空になった後も、先頭から取り出せる。
        frames.append(count_up(3, 2)).unwrap();
        assert_eq!(frames.first_two(), [Some([3.0, -3.0]), Some([4.0, -4.0])]);
    }

    #[test]
    fn 塊の境目でも次の組を返す() {
        let total = 2 * CHUNK_FRAMES + 3;
        let mut frames = count_up(0, total);
        for position in 0..=total {
            let expected = [position, position + 1]
                .map(|value| (value < total).then(|| [value as f32, -(value as f32)]));
            assert_eq!(frames.first_two(), expected, "{position}");
            frames.advance(1);
        }
    }

    #[test]
    fn 長い標本を複製せずにつなげる() {
        let mut frames = count_up(0, 10);
        let added = count_up(10, 3 * CHUNK_FRAMES);
        let addresses: Vec<_> = added.chunks.iter().map(|chunk| chunk.as_ptr()).collect();
        assert_eq!(addresses.len(), 3);
        frames.append(added).unwrap();
        let moved = frames.chunks.iter().skip(1).map(|chunk| chunk.as_ptr());
        assert!(moved.eq(addresses));
    }

    #[test]
    fn 短い標本を同じ塊にまとめる() {
        let mut frames = StereoFrames::default();
        for index in 0..3 * CHUNK_FRAMES {
            frames.append(count_up(index, 1)).unwrap();
        }
        assert!(frames.chunks.len() <= 3);
        // 塊は大きくなり続けず、鳴らし終えた分から解放できる。
        assert!(
            frames
                .chunks
                .iter()
                .all(|chunk| chunk.len() < 2 * CHUNK_FRAMES)
        );
        assert_eq!(frames.len(), 3 * CHUNK_FRAMES);
    }
}
