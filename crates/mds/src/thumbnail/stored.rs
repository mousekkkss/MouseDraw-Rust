//! Bounded PNG fallback for a cover, never for painting data. One unfiltered
//! scanline per stored DEFLATE block. Write only into a pre-reserved buffer,
//! without the normal encoder's infallible, growing IDAT allocation.
use crate::{DAMAGED, Result, block::THUMB_LIMIT, write::LOW_MEMORY};

fn crc(out: &mut Vec<u8>, from: usize) {
    let checksum = crc32fast::hash(&out[from..]);
    out.extend_from_slice(&checksum.to_be_bytes());
}

pub(super) fn encode(out: &mut Vec<u8>, pixels: &[u8], w: u32, h: u32) -> Result<()> {
    if !out.is_empty() || !(1..=384).contains(&w) || !(1..=384).contains(&h)
        || pixels.len() != (w * h * 4) as usize
    {
        return Err(DAMAGED.into());
    }
    let stride = 4 * w as usize;
    let block = (stride + 1) as u16;
    // Two zlib header bytes, a five-byte block header and filter byte
    // per row, then Adler-32. All three PNG chunks include length and CRC.
    let idat = 2 + (stride + 6) * h as usize + 4;
    let total = 8 + 12 * 3 + 13 + idat;
    if total > THUMB_LIMIT { return Err(DAMAGED.into()); }
    out.try_reserve_exact(total).map_err(|_| LOW_MEMORY)?;
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    out.extend_from_slice(&13u32.to_be_bytes());
    let start = out.len();
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&w.to_be_bytes());
    out.extend_from_slice(&h.to_be_bytes());
    out.extend_from_slice(&[8, 6, 0, 0, 0]);
    crc(out, start);

    out.extend_from_slice(&(idat as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(b"IDAT");
    out.extend_from_slice(&[0x78, 0x01]);
    let mut adler = adler2::Adler32::new();
    for (i, row) in pixels.chunks_exact(stride).enumerate() {
        out.push(u8::from(i + 1 == h as usize));
        out.extend_from_slice(&block.to_le_bytes());
        out.extend_from_slice(&(!block).to_le_bytes());
        out.push(0);
        out.extend_from_slice(row);
        adler.write_slice(&out[out.len() - stride - 1..]);
    }
    out.extend_from_slice(&adler.checksum().to_be_bytes());
    crc(out, start);
    out.extend_from_slice(&0u32.to_be_bytes());
    let start = out.len();
    out.extend_from_slice(b"IEND");
    crc(out, start);
    debug_assert_eq!(out.len(), total);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_allocation_and_exact_rgba_even_for_odd_extents_and_transparent_rgb() {
        for (w, h) in [(1, 1), (1, 384), (384, 1), (31, 73), (257, 129), (384, 384)] {
            let pixels: Vec<_> = (0..w * h * 4)
                .map(|i: u32| if i % 8 == 3 { 0 } else { i.wrapping_mul(3119) as u8 })
                .collect();
            let mut bytes = Vec::with_capacity(pixels.len() + 6 * h as usize + 63);
            let initial = bytes.as_ptr();
            encode(&mut bytes, &pixels, w, h).unwrap();
            assert_eq!(bytes.as_ptr(), initial);
            assert_eq!(bytes.len(), pixels.len() + 6 * h as usize + 63);
            super::super::validate(&bytes).unwrap();
            let rgb = image::load_from_memory(&bytes).unwrap().to_rgba8();
            assert_eq!(rgb.dimensions(), (w, h));
            assert_eq!(rgb.as_raw(), &pixels);
        }
    }

    #[test]
    fn reject_bad_extents_and_partial_input_before_writing() {
        let mut bytes = Vec::new();
        for (w, h) in [(0, 1), (1, 0), (385, 1), (1, 385), (2, 2), (u32::MAX, 3)] {
            assert!(encode(&mut bytes, &[1; 4], w, h).is_err());
            assert!(bytes.is_empty());
        }
    }
}
