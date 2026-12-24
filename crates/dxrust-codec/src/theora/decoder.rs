//! 1つのストリームの復号(仕様の7.11節)。

use super::{
    TheoraError,
    bits::BitReader,
    blocks::FrameBlocks,
    header::{FrameHeader, Identification},
    layout::Layout,
    reconstruct::{References, reconstruct},
    setup::Setup,
    try_vec,
};

pub(super) struct Decoder {
    pub layout: Layout,
    setup: Setup,
    blocks: FrameBlocks,
    /// 復号した画像。`previous`でも`golden`でもないものに、次のフレームを書く。
    images: [Vec<u8>; 3],
    previous: usize,
    golden: usize,
}

/// 最初のキーフレームより前の画像の値。公式のデコーダーと同じ。
const INITIAL_VALUE: u8 = 128;

impl Decoder {
    pub fn new(header: &Identification, setup_packet: &[u8]) -> Result<Self, TheoraError> {
        let setup = Setup::read(setup_packet)?;
        let layout = Layout::new(header)?;
        let image = || try_vec(INITIAL_VALUE, layout.pixel_count());
        let images = [image()?, image()?, image()?];
        Ok(Self {
            blocks: FrameBlocks::new(&layout)?,
            layout,
            setup,
            images,
            previous: 0,
            golden: 0,
        })
    }

    /// 何も復号していない状態に戻す。
    pub fn reset(&mut self) {
        self.previous = 0;
        self.golden = 0;
        self.images[0].fill(INITIAL_VALUE);
    }

    /// 最後のフレームの画像。3つの面をつないだ配列。
    pub fn image(&self) -> &[u8] {
        &self.images[self.previous]
    }

    /// 1つのフレームを復号する。空のパケットと、復号できないパケットでは、画像が変わらない。
    pub fn decode(&mut self, packet: &[u8]) -> Result<(), TheoraError> {
        if packet.is_empty() {
            return Ok(());
        }
        let bits = &mut BitReader::new(packet);
        let Some(header) = FrameHeader::read(bits) else {
            return Ok(());
        };
        self.blocks.read(bits, &header, &self.layout, &self.setup);
        if !self.blocks.has_coded() {
            // 前と同じ画像になる。
            return Ok(());
        }

        let current = (0..3)
            .find(|&index| index != self.previous && index != self.golden)
            .unwrap_or(0);
        let mut output = std::mem::take(&mut self.images[current]);
        let references = References {
            previous: &self.images[self.previous],
            golden: &self.images[self.golden],
        };
        reconstruct(
            &header,
            &self.layout,
            &self.setup,
            &mut self.blocks,
            references,
            &mut output,
        );
        self.images[current] = output;
        self.previous = current;
        if header.is_intra {
            self.golden = current;
        }
        Ok(())
    }
}

/// ほかのフレームを参照せずに復号できるパケットかを調べる。
pub(super) fn is_key_frame(packet: &[u8]) -> bool {
    !packet.is_empty()
        && FrameHeader::read(&mut BitReader::new(packet)).is_some_and(|header| header.is_intra)
}
