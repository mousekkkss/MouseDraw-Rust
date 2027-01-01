use super::*;
use std::io::Cursor;

const HIDDEN: &[u8] = &[0x91, 0x17, 0x06, 0xf2, 0x22, 0x73, 0, 0];
const COVERAGE: &[u8] = &[0x07, 0x80];

fn record(kind: u8, value: &[u8]) -> (Block, Vec<u8>) {
    let bytes = value.repeat(PIXELS);
    let block = Block {
        at: START + 3,
        stored: value.len() as u32,
        raw: bytes.len() as u32,
        codec: 2,
        kind,
        digest: digest(kind, &bytes),
    };
    (block, bytes)
}

#[test]
fn expands_exact_wire_bytes_in_unaligned_windows_without_packed_scratch() {
    let cases: [(u8, &[u8]); 6] = [
        (RGBA, HIDDEN), (RGBA, &[0; 8]), (RGBA, &[255; 8]),
        (ALPHA, COVERAGE), (ALPHA, &[0; 2]), (ALPHA, &[255; 2]),
    ];
    for (kind, value) in cases {
        let (block, expected) = record(kind, value);
        let mut input = Cursor::new([&[0xed; 3][..], value, &[0xbb]].concat());
        let mut output = vec![0xa5; expected.len() + 2];
        let mut packed = Vec::new();
        block.read_into(&mut input, START, &mut output[1..=expected.len()], &mut packed).unwrap();
        assert_eq!(input.position(), 3 + value.len() as u64);
        assert_eq!(output[0], 0xa5);
        assert_eq!(output[expected.len() + 1], 0xa5);
        assert!(&output[1..=expected.len()] == expected.as_slice());
        assert_eq!(packed.capacity(), 0);
    }
}

#[test]
fn short_units_never_expand_and_wrong_values_never_pass_verification() {
    for (kind, value) in [(RGBA, HIDDEN), (ALPHA, COVERAGE)] {
        let (block, mut raw) = record(kind, value);
        for n in 0..value.len() {
            raw.fill(0xa5);
            let mut short = Cursor::new(&value[..n]);
            let result = block.read_into(&mut short, block.at, &mut raw, &mut Vec::new());
            assert_eq!(result.unwrap_err(), DAMAGED);
            assert!(raw[value.len()..].iter().all(|&b| b == 0xa5));
        }
        let mut changed = value.to_vec();
        changed[0] ^= 1;
        let result = block.read_into(&mut Cursor::new(changed), block.at, &mut raw, &mut Vec::new());
        assert_eq!(result.unwrap_err(), DAMAGED);
    }
}

#[test]
fn invalid_descriptors_and_output_lengths_are_rejected_before_io() {
    for (kind, value) in [(RGBA, HIDDEN), (ALPHA, COVERAGE)] {
        let (block, _) = record(kind, value);
        let reject = |bad: Block, len: usize| {
            let mut input = Cursor::new([0u8; 16]);
            let mut output = vec![0xa5; len];
            let result = bad.read_into(&mut input, START, &mut output, &mut Vec::new());
            assert_eq!(result.unwrap_err(), INVALID);
            assert_eq!(input.position(), 0);
            assert!(output.iter().all(|&b| b == 0xa5));
        };
        for bad in [
            Block { stored: 0, ..block },
            Block { stored: if kind == RGBA { 2 } else { 8 }, ..block },
            Block { stored: block.stored + 1, ..block },
            Block { raw: block.raw - 1, ..block },
            Block { raw: block.raw + block.stored, ..block },
            Block { kind: BLOB, ..block },
        ] {
            reject(bad, bad.raw as usize);
        }
        reject(block, block.raw as usize - 1);
        reject(block, block.raw as usize + 1);
    }
}
