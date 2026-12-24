/// 上位のビットから順に読む(仕様の5章)。
///
/// 終わりを越えて読んだビットは0になる。越えたかは`is_past_end`で調べる。
pub(super) struct BitReader<'a> {
    rest: &'a [u8],
    /// 次に読むビットを最上位に置く。使わない下位のビットは0。
    cache: u64,
    /// `cache`に入っているビットの数。
    cached: u32,
    is_past_end: bool,
}

impl<'a> BitReader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            rest: bytes,
            cache: 0,
            cached: 0,
            is_past_end: false,
        }
    }

    /// `count`ビットの整数を読む。`count`は32以下。
    pub fn read(&mut self, count: u32) -> u32 {
        if self.cached < count {
            self.fill();
        }
        // 32ビットずつに分けて、64ビットのシフトを避ける。
        let value = (self.cache >> 32) >> (32 - count);
        self.cache <<= count;
        match self.cached.checked_sub(count) {
            Some(cached) => self.cached = cached,
            None => {
                self.cached = 0;
                self.is_past_end = true;
            }
        }
        value as u32
    }

    pub fn read_flag(&mut self) -> bool {
        self.read(1) != 0
    }

    pub fn is_past_end(&self) -> bool {
        self.is_past_end
    }

    fn fill(&mut self) {
        while self.cached <= 56
            && let Some((&byte, rest)) = self.rest.split_first()
        {
            self.cache |= u64::from(byte) << (56 - self.cached);
            self.cached += 8;
            self.rest = rest;
        }
    }
}
