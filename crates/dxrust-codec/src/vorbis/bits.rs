/// パケットを、各バイトの下位のビットから順に読む。
///
/// 一度でも足りなくなると、その後の読み取りはすべて`None`になる。
pub(super) struct BitReader<'a> {
    data: &'a [u8],
    /// 次に読むビットの位置。
    position: usize,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, position: 0 }
    }

    /// 続く32ビットを、最初のビットを最下位として返す。足りない分は0にする。
    pub fn peek(&self) -> u32 {
        let rest = self.data.get(self.position / 8..).unwrap_or_default();
        let value = if let Some(bytes) = rest.first_chunk::<8>() {
            u64::from_le_bytes(*bytes)
        } else {
            let mut bytes = [0; 8];
            bytes[..rest.len()].copy_from_slice(rest);
            u64::from_le_bytes(bytes)
        };
        (value >> (self.position % 8)) as u32
    }

    /// `count`ビット進む。
    pub fn skip(&mut self, count: u32) -> Option<()> {
        // パケットはメモリにあるため、`len`の8倍は、32ビット環境でだけあふれうる。
        let end = self.data.len().saturating_mul(8);
        let next = self.position.saturating_add(count as usize);
        self.position = next.min(end);
        if next > end {
            self.data = &[];
            return None;
        }
        Some(())
    }

    /// `count`ビットの符号なし整数を読む。`count`は32以下でなければならない。
    pub fn read(&mut self, count: u32) -> Option<u32> {
        debug_assert!(count <= 32);
        let value = self.peek();
        self.skip(count)?;
        Some(value & u32::MAX.checked_shr(32 - count).unwrap_or(0))
    }

    pub fn flag(&mut self) -> Option<bool> {
        self.read(1).map(|bit| bit != 0)
    }
}

/// 値を表すのに必要なビット数。仕様の`ilog`。
pub(super) fn ilog(value: u32) -> u32 {
    u32::BITS - value.leading_zeros()
}
