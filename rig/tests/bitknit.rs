mod common;

use trove_rig::compression::bitknit::{self, decompress, decompress_parts};

const TEXT: &[u8] = b"tick tock tick tock, tick tick tock tick tock tick tock tick tock tick tock";
const PACKED_TEXT: [u8; 36] = [
    0xb1, 0x75, 0x01, 0x14, 0x36, 0xd1, 0xee, 0x76, 0x30, 0x79, 0x4c, 0x04, 0xb8, 0xf9, 0x7d, 0x7c,
    0x3a, 0xb7, 0xbf, 0x82, 0x0d, 0xba, 0x0c, 0x81, 0xe0, 0x7f, 0xea, 0x03, 0x7f, 0xb7, 0xe8, 0x04,
    0x64, 0x00, 0x64, 0x00,
];

#[test]
fn unpacks_coded_blocks() {
    assert_eq!(decompress(&PACKED_TEXT, TEXT.len()).unwrap(), TEXT);
}

#[test]
fn matches_run_past_the_end_of_a_block() {
    let packed = [
        0xb1, 0x75, 0xf5, 0x08, 0x3d, 0xdf, 0x54, 0xc9, 0xb4, 0x0e, 0xc7, 0x73, 0xa4, 0xda, 0x9b,
        0xa9, 0xaf, 0x02, 0xff, 0xff, 0x54, 0x13, 0x01, 0x00, 0xff, 0xff, 0xff, 0xff, 0x1a, 0x80,
        0x9a, 0x81, 0xff, 0x7f, 0xff, 0xff, 0x14, 0x80, 0x01, 0x80, 0xff, 0x7f, 0xff, 0x0f, 0x10,
        0x00, 0x14, 0x00, 0x04, 0xc9, 0xff, 0x7f, 0x50, 0xa0, 0x05, 0x81, 0x64, 0x00,
    ];
    let unpacked = decompress(&packed, 70000).unwrap();
    assert!(unpacked.iter().eq(b"Trove ".iter().cycle().take(70000)));
}

#[test]
fn unpacks_stored_blocks() {
    assert_eq!(decompress(b"\xb1\x75\0\0Trove\0", 5).unwrap(), b"Trove");
    assert_eq!(decompress(b"\xb1\x75\0\0Troves", 6).unwrap(), b"Troves");
    assert_eq!(decompress(b"\xb1\x75\0\0Trove", 5), None);

    let mut expected: Vec<u8> = (0..=255).flat_map(|byte| [byte; 256]).collect();
    let mut packed = b"\xb1\x75\0\0".to_vec();
    packed.extend(&expected);
    packed.extend([0x51, 0x00, 0x8f, 0xfd, 0xea, 0x7f, 0x04, 0x7f, 0xf2, 0xc2]);
    expected.extend([65; 24]);
    assert_eq!(decompress(&packed, expected.len()), Some(expected));
}

#[test]
fn refuses_damaged_data() {
    let size = TEXT.len();
    for length in 0..PACKED_TEXT.len() {
        assert_eq!(decompress(&PACKED_TEXT[..length], size), None);
    }
    for size in [size - 1, size + 1, usize::MAX] {
        assert_eq!(decompress(&PACKED_TEXT, size), None);
    }
    for bit in 0..PACKED_TEXT.len() * 8 {
        let mut packed = PACKED_TEXT;
        packed[bit / 8] ^= 1 << (bit % 8);
        assert_ne!(decompress(&packed, size).as_deref(), Some(TEXT));
    }
}

#[test]
fn unpacks_parts_one_after_another() {
    let mut packed = PACKED_TEXT.to_vec();
    packed.extend(b"\xb1\x75\xb1\x75\0\0Troves");
    let (first, size) = (TEXT.len(), TEXT.len() + 6);
    let unpacked = decompress_parts(&packed, size, [first, first]).unwrap();
    assert_eq!(unpacked, [TEXT, b"Troves"].concat());
    assert_eq!(decompress_parts(&packed, size, [first, first - 1]), None);
    assert_eq!(decompress_parts(&packed, size, [first, size + 1]), None);
}

#[test]
fn packs_what_it_unpacks() {
    let mut random = common::random(3);
    for round in 0..300 {
        let size = (random() * [4.0, 300.0, 200_000.0][round % 3]) as usize;
        let data = common::some_data(&mut random, size);
        let back = bitknit::decompress(&bitknit::compress(&data), size).unwrap();
        assert!(back == data, "{size} bytes");
        let first = (random() * (size + 1) as f32) as usize;
        let stops = [
            first,
            first + (random() * (size - first + 1) as f32) as usize,
        ];
        let packed = bitknit::compress_parts(&data, stops).unwrap();
        let back = bitknit::decompress_parts(&packed, size, stops).unwrap();
        assert!(back == data, "{size} bytes with stops {stops:?}");
    }
}
