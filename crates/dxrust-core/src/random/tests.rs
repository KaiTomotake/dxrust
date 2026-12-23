//! 期待値は、公開された漸化式と原典の初期化式から、この実装とは別に求めた。

use super::*;

/// 確かめる位置。状態を更新する前後と、漸化式の参照が一周する前後を含む。
const POSITIONS: [usize; 15] = [
    0, 1, 2, 3, 4, 226, 227, 396, 397, 622, 623, 624, 1247, 1248, 1999,
];

const EXPECTED: [(u32, [u32; 15]); 5] = [
    (
        0,
        [
            0x1c75_c7c9,
            0xda96_49c5,
            0x84e2_43e5,
            0xa75c_2a2f,
            0xaa87_96b4,
            0xb6ef_a61e,
            0xbcab_c18e,
            0xa495_47f8,
            0x3388_1848,
            0xa426_aad0,
            0x35a2_b6df,
            0x50c6_b262,
            0xfb65_b469,
            0x1ae6_144d,
            0x75c4_80b3,
        ],
    ),
    (
        1,
        [
            0xd3f6_b9e5,
            0xef28_4157,
            0x0d36_39c7,
            0x22f2_8abf,
            0xc806_1f7e,
            0xbcd3_9bcb,
            0xfcf2_50f8,
            0x082c_e7ce,
            0x0921_fd20,
            0x09a6_e95d,
            0x9679_c2d7,
            0x8e15_31aa,
            0x0dda_6bb4,
            0x44f9_6883,
            0xe7af_0e6d,
        ],
    ),
    (
        4357,
        [
            0xaae6_4ac3,
            0x5e7c_47da,
            0xb98e_8121,
            0xb010_f327,
            0x92da_86b4,
            0x06d1_7803,
            0xbe2e_fdaf,
            0x8811_447a,
            0x1c73_6072,
            0xbc77_82dd,
            0x2321_9742,
            0x3e44_719d,
            0x13b4_082c,
            0xf5e3_6508,
            0x5dd8_00da,
        ],
    ),
    (
        0x7fff_ffff,
        [
            0xe4ef_3b47,
            0xe23e_33a4,
            0xd608_44a2,
            0x3256_3655,
            0x2139_2c17,
            0xbd44_0e2b,
            0x93c6_f26c,
            0xedee_87e9,
            0x2296_5839,
            0x1999_3b13,
            0x3f8b_fa07,
            0x765b_205f,
            0xfb81_5d55,
            0x2603_13fb,
            0xca1a_8262,
        ],
    ),
    (
        0xffff_ffff,
        [
            0x4ad3_d4d0,
            0x4c02_dc33,
            0x7834_ab35,
            0x9c6a_d9c2,
            0x8f05_c380,
            0x1378_e1bc,
            0x5bd6_4078,
            0x25fe_35fd,
            0xea86_ea2d,
            0xb7a5_d484,
            0xb0b1_3fd5,
            0xf961_e58d,
            0x2a9b_f901,
            0xf719_b7af,
            0xe863_4665,
        ],
    ),
];

fn values(random: &mut RandHandle, count: usize) -> Vec<u32> {
    (0..count).map(|_| random.mersenne_twister_rand()).collect()
}

#[test]
fn 原典と同じ乱数列を返す() {
    for (seed, expected) in EXPECTED {
        let values = values(&mut RandHandle::new(seed), 2000);
        assert_eq!(POSITIONS.map(|i| values[i]), expected, "初期値{seed:#x}");
    }
}

#[test]
fn 範囲を指定した乱数を返す() {
    // 初期値1の最初の10個に101を掛けた、上位32ビット。
    let mut random = RandHandle::new(1);
    let values: [u32; 10] = std::array::from_fn(|_| random.rand(100));
    assert_eq!(values, [83, 94, 5, 13, 78, 34, 82, 88, 24, 99]);
}

#[test]
fn 範囲の境界を扱う() {
    let mut random = RandHandle::new(1);
    assert_eq!(random.rand(0), 0);
    // 最大値では、加工しない値と同じになる。0を返したときも、1個進んでいる。
    assert_eq!(random.rand(u32::MAX), 0xef28_4157);
    // 0x0d3639c7 * 0x80000000 の上位32ビット。
    assert_eq!(random.rand(0x7fff_ffff), 0x069b_1ce3);

    let mut seen = [false; 2];
    for _ in 0..100 {
        seen[random.rand(1) as usize] = true;
    }
    assert_eq!(seen, [true; 2]);
}

#[test]
fn 初期値を設定し直すと最初から始まる() {
    let mut random = RandHandle::new(0);
    values(&mut random, 700);
    random.srand(1);
    assert_eq!(values(&mut random, 2), [0xd3f6_b9e5, 0xef28_4157]);
}

#[test]
fn 複製は独立して進む() {
    let mut first = RandHandle::new(1);
    first.mersenne_twister_rand();
    let mut second = first.clone();
    assert_eq!(values(&mut first, 2), [0xef28_4157, 0x0d36_39c7]);
    assert_eq!(second.mersenne_twister_rand(), 0xef28_4157);
}
