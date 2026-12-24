use super::OggPage;

/// ページから組み立てたパケット。
pub(crate) struct OggPacket {
    pub data: Vec<u8>,
    /// パケットが始まるページの、ファイルの中の位置。
    pub page_offset: u64,
}

/// 1つの論理ストリームのページから、パケットを組み立てる。
///
/// ページが抜けていると、途中までのパケットを捨てて、次のパケットから続ける。
#[derive(Default)]
pub(crate) struct PacketAssembler {
    /// 次のページに続くパケットの、ここまでのデータ。
    partial: Option<OggPacket>,
    next_sequence: Option<u32>,
}

impl PacketAssembler {
    /// `page`で終わるパケットを、順に返す。
    pub fn push(&mut self, page: &OggPage) -> Vec<OggPacket> {
        let has_gap = self.next_sequence.is_some_and(|next| next != page.sequence);
        self.next_sequence = Some(page.sequence.wrapping_add(1));
        let new_packet = || OggPacket {
            data: Vec::new(),
            page_offset: page.offset,
        };
        let partial = self.partial.take().filter(|_| !has_gap);
        if page.segments.is_empty() {
            // 中身のないページは、パケットの途中にも現れる。
            self.partial = partial;
            return Vec::new();
        }
        // 始まりのないパケットの続きは、`None`のまま読み飛ばす。
        let mut packet = if page.is_continued {
            partial
        } else {
            Some(new_packet())
        };

        let mut packets = Vec::new();
        let mut body = page.body.as_slice();
        for &size in &page.segments {
            let (segment, rest) = body.split_at(usize::from(size).min(body.len()));
            body = rest;
            if let Some(packet) = &mut packet {
                packet.data.extend_from_slice(segment);
            }
            if size < 255 {
                packets.extend(packet.replace(new_packet()));
            }
        }
        // 最後の区画が255なら、パケットは次のページに続く。
        if page.segments.last() == Some(&255) {
            self.partial = packet;
        }
        packets
    }
}
