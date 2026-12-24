//! TCPの送受信のバッファーと、DxLib独自の通信形式。
//!
//! 独自の形式では、データの前に、その長さを表す4バイトの符号付き整数(リトルエンディアン)を付ける。
//! 受け取る側は、長さの分がすべて届くまで、データを利用者に公開しない。

use std::{collections::VecDeque, io::IoSlice};

use crate::NetworkError;

const HEADER_SIZE: usize = 4;
/// 1回にOSに渡す、データの長さの上限。大きすぎると、WinSockはWSAENOBUFSで失敗することがある。
const MAX_SEND_SIZE: usize = 1 << 20;

fn append(queue: &mut VecDeque<u8>, bytes: &[u8]) -> Result<(), NetworkError> {
    queue
        .try_reserve(bytes.len())
        .map_err(|_| NetworkError::OutOfMemory)?;
    queue.extend(bytes);
    Ok(())
}

/// 受信したデータ。
#[derive(Debug)]
pub(super) struct RecvBuffer {
    framed: bool,
    data: VecDeque<u8>,
    /// `data`のうち、利用者に公開した長さ。
    open: usize,
    header: [u8; HEADER_SIZE],
    /// `header`のうち、届いた長さ。
    header_len: usize,
    /// 受信中のデータの、まだ届いていない長さ。0なら、次に届くのは長さの部分である。
    remaining: usize,
}

impl RecvBuffer {
    pub(super) fn new(framed: bool) -> Self {
        Self {
            framed,
            data: VecDeque::new(),
            open: 0,
            header: [0; HEADER_SIZE],
            header_len: 0,
            remaining: 0,
        }
    }

    /// 届いたバイト列を加える。
    pub(super) fn feed(&mut self, mut bytes: &[u8]) -> Result<(), NetworkError> {
        if !self.framed {
            append(&mut self.data, bytes)?;
            self.open = self.data.len();
            return Ok(());
        }
        while !bytes.is_empty() {
            if self.remaining == 0 {
                let count = bytes.len().min(HEADER_SIZE - self.header_len);
                let (part, rest) = bytes.split_at(count);
                self.header[self.header_len..][..count].copy_from_slice(part);
                self.header_len += count;
                bytes = rest;
                if self.header_len == HEADER_SIZE {
                    let length = i32::from_le_bytes(self.header);
                    self.remaining = usize::try_from(length)
                        .map_err(|_| NetworkError::InvalidDataLength { length })?;
                    self.header_len = 0;
                }
            } else {
                let (part, rest) = bytes.split_at(bytes.len().min(self.remaining));
                append(&mut self.data, part)?;
                self.remaining -= part.len();
                bytes = rest;
                if self.remaining == 0 {
                    self.open = self.data.len();
                }
            }
        }
        Ok(())
    }

    /// 読める長さ。
    pub(super) fn len(&self) -> usize {
        self.open
    }

    /// 先頭から読み、読んだ長さを返す。まだ読めなければ`None`。
    ///
    /// 独自の形式では、`buffer`を満たせるときだけ読む。
    pub(super) fn read(&mut self, buffer: &mut [u8], peek: bool) -> Option<usize> {
        let count = buffer.len().min(self.open);
        if count < buffer.len() && (self.framed || count == 0) {
            return None;
        }
        let (front, back) = self.data.as_slices();
        let middle = count.min(front.len());
        buffer[..middle].copy_from_slice(&front[..middle]);
        buffer[middle..count].copy_from_slice(&back[..count - middle]);
        if !peek {
            self.data.drain(..count);
            self.open -= count;
        }
        Some(count)
    }

    /// 読めるデータを捨てる。受信中のデータは残す。
    pub(super) fn clear(&mut self) {
        self.data.drain(..self.open);
        self.open = 0;
    }
}

/// 送信を待つデータ。
#[derive(Debug)]
pub(super) struct SendBuffer {
    framed: bool,
    data: VecDeque<u8>,
    header: [u8; HEADER_SIZE],
    /// `header`のうち、送った長さ。
    header_sent: usize,
    /// 送信中のデータの、まだ送っていない長さ。
    remaining: usize,
}

impl SendBuffer {
    pub(super) fn new(framed: bool) -> Self {
        Self {
            framed,
            data: VecDeque::new(),
            header: [0; HEADER_SIZE],
            header_sent: HEADER_SIZE,
            remaining: 0,
        }
    }

    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<(), NetworkError> {
        append(&mut self.data, bytes)
    }

    /// 長さの部分を除いた、まだ送っていない長さ。
    pub(super) fn len(&self) -> usize {
        self.data.len()
    }

    /// 次に送る内容。送信中のデータがなければ、待っているデータをまとめて1つのデータとする。
    ///
    /// 長さとデータを1回で送れるように、まとめて返す。別々に送ると、相手の確認を待つ間、データの送信が
    /// 遅れることがある。
    pub(super) fn next_slices(&mut self) -> [IoSlice<'_>; 3] {
        if self.remaining == 0 && !self.data.is_empty() {
            let length = i32::try_from(self.data.len()).unwrap_or(i32::MAX);
            self.remaining = length as usize;
            if self.framed {
                self.header = length.to_le_bytes();
                self.header_sent = 0;
            }
        }
        let (front, back) = self.data.as_slices();
        let count = self.remaining.min(MAX_SEND_SIZE);
        let middle = count.min(front.len());
        [
            IoSlice::new(&self.header[self.header_sent..]),
            IoSlice::new(&front[..middle]),
            IoSlice::new(&back[..count - middle]),
        ]
    }

    /// `next_slices`が返した内容の、先頭から`count`バイトを送り終えたことにする。
    pub(super) fn advance(&mut self, count: usize) {
        let header = count.min(HEADER_SIZE - self.header_sent);
        self.header_sent += header;
        self.data.drain(..count - header);
        self.remaining -= count - header;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(buffer: &mut RecvBuffer, len: usize) -> Option<Vec<u8>> {
        let mut bytes = vec![0; len];
        let count = buffer.read(&mut bytes, false)?;
        bytes.truncate(count);
        Some(bytes)
    }

    #[test]
    fn 独自の形式ではすべて届くまで公開しない() {
        let stream = [3, 0, 0, 0, 10, 11, 12, 2, 0, 0, 0, 20, 21];
        // 何バイトずつ届いても、結果は同じである。
        for size in 1..=stream.len() {
            let mut buffer = RecvBuffer::new(true);
            let mut fed = 0;
            for part in stream.chunks(size) {
                buffer.feed(part).unwrap();
                fed += part.len();
                let expected = match fed {
                    0..7 => 0,
                    7..13 => 3,
                    _ => 5,
                };
                assert_eq!(buffer.len(), expected, "{size}バイトずつ、{fed}バイト目");
            }
            assert_eq!(read(&mut buffer, 6), None);
            assert_eq!(read(&mut buffer, 4), Some(vec![10, 11, 12, 20]));
            assert_eq!(buffer.len(), 1);
            assert_eq!(read(&mut buffer, 1), Some(vec![21]));
            assert_eq!(read(&mut buffer, 1), None);
            assert_eq!(read(&mut buffer, 0), Some(vec![]));
        }
    }

    #[test]
    fn 届いた途中のデータは読めず捨てられない() {
        let mut buffer = RecvBuffer::new(true);
        buffer.feed(&[1, 0, 0, 0, 9, 3, 0, 0, 0, 1, 2]).unwrap();
        assert_eq!(buffer.len(), 1);
        assert_eq!(read(&mut buffer, 2), None);
        buffer.clear();
        assert_eq!(buffer.len(), 0);
        buffer.feed(&[3, 1, 0, 0, 0, 4]).unwrap();
        assert_eq!(read(&mut buffer, 4), Some(vec![1, 2, 3, 4]));
    }

    #[test]
    fn 長さが0のデータを読み飛ばす() {
        let mut buffer = RecvBuffer::new(true);
        buffer
            .feed(&[0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 7])
            .unwrap();
        assert_eq!(read(&mut buffer, 1), Some(vec![7]));
    }

    #[test]
    fn 負の長さはエラーにする() {
        let mut buffer = RecvBuffer::new(true);
        buffer.feed(&[1, 0, 0, 0, 7]).unwrap();
        assert_eq!(
            buffer.feed(&(-2_i32).to_le_bytes()),
            Err(NetworkError::InvalidDataLength { length: -2 })
        );
        // 先に届いたデータは読める。
        assert_eq!(read(&mut buffer, 1), Some(vec![7]));
    }

    #[test]
    fn 最大の長さを受け取っても届くまでメモリを確保しない() {
        let mut buffer = RecvBuffer::new(true);
        buffer.feed(&i32::MAX.to_le_bytes()).unwrap();
        buffer.feed(&[1; 100]).unwrap();
        assert_eq!(buffer.len(), 0);
        assert_eq!(buffer.remaining, i32::MAX as usize - 100);
        assert!(buffer.data.capacity() < 10_000);
    }

    #[test]
    fn 形式を使わなければ届いた分だけ読む() {
        let mut buffer = RecvBuffer::new(false);
        assert_eq!(read(&mut buffer, 4), None);
        assert_eq!(read(&mut buffer, 0), Some(vec![]));
        buffer.feed(&[1, 0, 0]).unwrap();
        assert_eq!(buffer.len(), 3);
        assert_eq!(read(&mut buffer, 2), Some(vec![1, 0]));
        buffer.feed(&[5]).unwrap();
        assert_eq!(read(&mut buffer, 9), Some(vec![0, 5]));
        assert_eq!(read(&mut buffer, 9), None);
        buffer.feed(&[5]).unwrap();
        buffer.clear();
        assert_eq!(buffer.len(), 0);
    }

    #[test]
    fn 先に見るだけでは取り除かない() {
        for framed in [false, true] {
            let mut buffer = RecvBuffer::new(framed);
            if framed {
                buffer.feed(&[3, 0, 0, 0]).unwrap();
            }
            buffer.feed(&[1, 2, 3]).unwrap();
            let mut bytes = [0; 2];
            assert_eq!(buffer.read(&mut bytes, true), Some(2));
            assert_eq!(bytes, [1, 2]);
            assert_eq!(buffer.len(), 3);
            assert_eq!(read(&mut buffer, 3), Some(vec![1, 2, 3]));
        }
    }

    #[test]
    fn 読み書きを繰り返しても順序を保つ() {
        // バッファーの終わりから始めに回り込む場合を含む。
        let mut buffer = RecvBuffer::new(false);
        let (mut written, mut expected) = (0_u32, 0_u32);
        let mut wrapped = 0;
        for step in 0..2000 {
            for _ in 0..step % 7 {
                buffer.feed(&[written as u8]).unwrap();
                written += 1;
            }
            // 残っているデータが少ないと、回り込みにくい。
            let count = buffer.len().saturating_sub(20).min(step % 11);
            if count == 0 {
                continue;
            }
            wrapped += u32::from(buffer.data.as_slices().0.len() < count);
            let next: Vec<u8> = (expected..).take(count).map(|i| i as u8).collect();
            let mut bytes = vec![0; count];
            assert_eq!(buffer.read(&mut bytes, true), Some(count));
            assert_eq!(bytes, next);
            assert_eq!(read(&mut buffer, count), Some(next));
            expected += count as u32;
        }
        assert!(wrapped > 10, "{wrapped}");
    }

    #[test]
    fn 長いデータは分けて渡す() {
        let data: Vec<u8> = (0..MAX_SEND_SIZE * 2 + 5)
            .map(|i| (i % 251) as u8)
            .collect();
        let mut buffer = SendBuffer::new(true);
        buffer.push(&data).unwrap();
        let mut sent = Vec::new();
        for expected in [4 + MAX_SEND_SIZE, MAX_SEND_SIZE, 5] {
            let bytes = buffer.next_slices().concat_bytes();
            assert_eq!(bytes.len(), expected);
            buffer.advance(expected);
            sent.extend(bytes);
        }
        assert_eq!(buffer.len(), 0);
        // 分けて渡しても、長さは先頭に1回だけ付ける。
        assert_eq!(sent[..4], (data.len() as u32).to_le_bytes());
        assert!(sent[4..] == data);
    }

    /// 1回に最大`size`バイトずつ送ったときの、送った内容。
    fn send_all(buffer: &mut SendBuffer, size: usize) -> Vec<u8> {
        let mut sent = Vec::new();
        loop {
            let mut bytes = buffer.next_slices().concat_bytes();
            bytes.truncate(size);
            if bytes.is_empty() {
                return sent;
            }
            buffer.advance(bytes.len());
            sent.extend(bytes);
        }
    }

    trait ConcatBytes {
        fn concat_bytes(&self) -> Vec<u8>;
    }

    impl ConcatBytes for [IoSlice<'_>; 3] {
        fn concat_bytes(&self) -> Vec<u8> {
            self.iter().flat_map(|slice| slice.to_vec()).collect()
        }
    }

    #[test]
    fn 待っているデータをまとめて長さを付ける() {
        for size in 1..=9 {
            let mut buffer = SendBuffer::new(true);
            assert_eq!(send_all(&mut buffer, size), []);
            buffer.push(&[1, 2]).unwrap();
            buffer.push(&[]).unwrap();
            buffer.push(&[3]).unwrap();
            assert_eq!(buffer.len(), 3);
            assert_eq!(send_all(&mut buffer, size), [3, 0, 0, 0, 1, 2, 3]);
            assert_eq!(buffer.len(), 0);
        }
    }

    #[test]
    fn 送信中に加えたデータは次のデータにする() {
        // 長さの途中と、データの途中で加える。
        for first in [2, 5] {
            let mut buffer = SendBuffer::new(true);
            buffer.push(&[1, 2]).unwrap();
            let mut sent = buffer.next_slices().concat_bytes();
            sent.truncate(first);
            buffer.advance(first);
            buffer.push(&[3]).unwrap();
            assert_eq!(buffer.len(), 3 - first.saturating_sub(4));
            sent.extend(send_all(&mut buffer, 100));
            assert_eq!(sent, [2, 0, 0, 0, 1, 2, 1, 0, 0, 0, 3]);
        }
    }

    #[test]
    fn 形式を使わなければそのまま送る() {
        let mut buffer = SendBuffer::new(false);
        buffer.push(&[1, 2]).unwrap();
        assert_eq!(buffer.next_slices().concat_bytes(), [1, 2]);
        buffer.advance(1);
        buffer.push(&[3]).unwrap();
        assert_eq!(buffer.len(), 2);
        assert_eq!(send_all(&mut buffer, 100), [2, 3]);
    }
}
