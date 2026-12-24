/// CRC-32のハッシュ値を計算します。DxLibの`HashCRC32`に当たります。
///
/// zipやPNGと同じ、多項式`0x04C11DB7`のCRC-32です。
///
/// ```
/// # use dxrust_core::hash_crc32;
/// assert_eq!(hash_crc32("123456789"), 0xcbf4_3926);
/// ```
pub fn hash_crc32(data: impl AsRef<[u8]>) -> u32 {
    !data.as_ref().iter().fold(u32::MAX, |crc, &byte| {
        TABLE[usize::from(crc as u8 ^ byte)] ^ (crc >> 8)
    })
}

const TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut index = 0;
    while index < table.len() {
        let mut value = index as u32;
        let mut bit = 0;
        while bit < 8 {
            let is_odd = value & 1 != 0;
            value >>= 1;
            if is_odd {
                // `0x04C11DB7`のビットを逆順にした値。
                value ^= 0xedb8_8320;
            }
            bit += 1;
        }
        table[index] = value;
        index += 1;
    }
    table
};
