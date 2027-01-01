//! Streaming VP8L for an already rendered RGBA8 frame. No second image,
//! token stream, or encoded file is kept in memory. Formats follow
//! https://developers.google.com/speed/webp/docs/webp_lossless_bitstream_specification
//! and https://developers.google.com/speed/webp/docs/riff_container .
use super::*;
use std::borrow::Cow;
mod tree;
use tree::{Bits, Book};

#[cfg(test)]
mod tests;

// Device targets include both steady small machines and transient OS
// pressure. An address-space limit can be tighter than physical RAM.
pub(super) fn bounded(ctx: &Context, frame: usize) -> bool {
    if ctx.preferred_workspace().is_some() { return true; }
    #[cfg(any(target_os = "android", target_os = "linux"))]
    if frame >= 256 << 10 {
        fn value(path: &str, field: &str) -> Option<u64> {
            use std::io::Read;
            let mut buf = [0; 4096];
            let n = std::fs::File::open(path).ok()?.read(&mut buf).ok()?;
            std::str::from_utf8(&buf[..n]).ok()?.lines().find_map(|line| {
                line.strip_prefix(field)?.split_whitespace().next()?.parse().ok()
            })
        }
        if let Some(limit) = value("/proc/self/limits", "Max address space") {
            let Some(kib) = value("/proc/self/status", "VmSize:") else { return true; };
            // One frame is already resident. Apply the remaining four
            // frames of the normal encoder's charge to available space.
            return limit.saturating_sub(kib.saturating_mul(1024)) < frame as u64 * 4;
        }
    }
    #[cfg(not(any(target_os = "android", target_os = "linux")))]
    let _ = frame;
    false
}

pub(super) fn write<W: Write>(
    sink: W, doc: &Document, s: &Settings, size: Coord, bytes: &mut [u8], ctx: &Context,
) -> Result<()> {
    // Reuse embedded profiles instead of duplicating up to 8 MiB.
    let profile: Cow<'_, [u8]> = if s.embed && !s.convert_srgb
        && let Some(data) = doc.assets.get(interchange::ICC_KEY)
    {
        if data.len() > 8 << 20 { return Err("RGB 配置超过 8 MiB".into()); }
        Cow::Borrowed(data.as_ref())
    } else {
        Cow::Owned(render::profile(doc, s)?)
    };
    let xmp = metadata(s);
    let (pixels, tail) = bytes.as_chunks_mut::<4>();
    if !tail.is_empty() { return Err(LIMIT.into()); }
    encode(sink, size, pixels, &profile, xmp.as_bytes(), ctx)
}

type Pixel = [u8; 4];
const ALPHABETS: [usize; 5] = [280, 256, 256, 256, 40];

// Mode 1 predicts from the left. The first column uses the preceding
// row's first original word; the origin predicts opaque black.
fn predict(pixels: &mut [Pixel], width: usize, ctx: &Context) -> Result<bool> {
    let mut above = [0, 0, 0, 255];
    let mut alpha = false;
    for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
        if y % 16 == 0 { ctx.checkpoint()?; }
        let mut left = above;
        above = row[0];
        for p in row {
            let old = *p;
            alpha |= old[3] != 255;
            *p = std::array::from_fn(|k| old[k].wrapping_sub(left[k]));
            left = old;
        }
    }
    Ok(alpha)
}

struct Prefix {
    index: usize,
    extra: u32,
    bits: u8,
}

fn prefix(value: usize) -> Prefix {
    let n = value - 1;
    if n < 4 { return Prefix { index: n, extra: 0, bits: 0 }; }
    let bits = n.ilog2() as u8 - 1;
    Prefix {
        index: 2 * usize::from(bits) + (n >> bits),
        extra: (n & ((1 << bits) - 1)) as u32,
        bits,
    }
}

enum Token {
    Literal(Pixel),
    Copy(Prefix, Prefix),
}

// Both passes reproduce the same decisions. A missed dictionary entry
// can only cost space. Every referenced word is checked in full, including
// the alpha byte and the colour of a fully transparent source pixel.
fn scan(
    pixels: &[Pixel], width: usize, slots: &mut [u32], ctx: &Context,
    mut emit: impl FnMut(Token) -> Result<()>,
) -> Result<()> {
    slots.fill(0);
    let mut at = 0;
    let mut checkpoint = 0;
    while at < pixels.len() {
        if at >= checkpoint {
            ctx.checkpoint()?;
            checkpoint = at + 65536;
        }
        let limit = 4096.min(pixels.len() - at);
        let mut best = (0, 0);
        if limit >= 4 {
            let mut consider = |distance: usize| {
                if distance > at || best.0 == limit || distance > (1 << 20) - 120 { return; }
                let from = at - distance;
                if pixels[from] != pixels[at] { return; }
                let mut n = 1;
                while n < limit && pixels[from + n] == pixels[at + n] { n += 1; }
                if n > best.0 { best = (n, distance); }
            };
            consider(1);
            if width != 1 { consider(width); }
            if !slots.is_empty() {
                let pair = u32::from_le_bytes(pixels[at])
                    ^ u32::from_le_bytes(pixels[at + 1]).rotate_left(13);
                let key = (pair.wrapping_mul(0x9e37_79b1) >> 18) as usize & (slots.len() - 1);
                let last = std::mem::replace(&mut slots[key], (at + 1) as u32);
                if last != 0 { consider(at + 1 - last as usize); }
            }
        }
        if best.0 >= 4 {
            let (count, distance) = best;
            let code = if distance == width { 1 } else if distance == 1 { 2 } else { distance + 120 };
            emit(Token::Copy(prefix(count), prefix(code)))?;
            at += count;
        } else {
            emit(Token::Literal(pixels[at]))?;
            at += 1;
        }
    }
    Ok(())
}

fn header<W: Write>(bits: &mut Bits<W>, books: &[Book; 5]) -> Result<()> {
    // A uniform sub-resolution image selects left prediction. Each of
    // its five single-symbol tables consumes zero bits per block.
    bits.put(1, 1)?;
    bits.put(0, 2)?;
    bits.put(7, 3)?;
    bits.put(0, 1)?;
    for symbol in [1, 0, 0, 255, 0] { bits.constant(symbol)?; }
    bits.put(0, 3)?; // end transforms, no colour cache, one prefix group
    for book in books { book.header(bits)?; }
    Ok(())
}

fn encode<W: Write>(
    mut sink: W, [w, h]: Coord, pixels: &mut [Pixel], icc: &[u8], xmp: &[u8], ctx: &Context,
) -> Result<()> {
    if !(1..=16384).contains(&w) || !(1..=16384).contains(&h)
        || pixels.len() != (w * h) as usize { return Err(LIMIT.into()); }
    let width = w as usize;
    let alpha = predict(pixels, width, ctx)?;
    let mut slots = Vec::new();
    let capacity = pixels.len().next_power_of_two().min(1 << 14);
    // At most 64 KiB. On a refused reserve we still compress adjacent
    // runs and vertical copies using the already transformed pixels.
    if slots.try_reserve_exact(capacity).is_ok() { slots.resize(capacity, 0); }
    let mut counts = [[0u32; 280]; 5];
    let mut bit_length = 0u64;
    scan(pixels, width, &mut slots, ctx, |token| {
        match token {
            Token::Literal([r, g, b, a]) => {
                counts[0][g as usize] += 1;
                counts[1][r as usize] += 1;
                counts[2][b as usize] += 1;
                counts[3][a as usize] += 1;
            }
            Token::Copy(len, dist) => {
                counts[0][256 + len.index] += 1;
                counts[4][dist.index] += 1;
                bit_length += u64::from(len.bits + dist.bits);
            }
        }
        Ok(())
    })?;
    let books: [Book; 5] = std::array::from_fn(|i| Book::new(&counts[i][..ALPHABETS[i]]));
    for (book, histogram) in books.iter().zip(&counts) { bit_length += book.cost(histogram); }
    let mut measure = Bits::new(io::sink());
    header(&mut measure, &books)?;
    bit_length += measure.len();
    let payload = u32::try_from(5 + bit_length.div_ceil(8)).map_err(|_| LIMIT)?;
    ctx.checkpoint()?;
    container(&mut sink, [w, h], alpha, payload, icc, xmp)?;
    let mut bits = Bits::new(&mut sink);
    header(&mut bits, &books)?;
    scan(pixels, width, &mut slots, ctx, |token| {
        match token {
            Token::Literal([r, g, b, a]) => {
                books[0].emit(&mut bits, g as usize)?;
                books[1].emit(&mut bits, r as usize)?;
                books[2].emit(&mut bits, b as usize)?;
                books[3].emit(&mut bits, a as usize)?;
            }
            Token::Copy(len, dist) => {
                books[0].emit(&mut bits, 256 + len.index)?;
                bits.put(len.extra, len.bits)?;
                books[4].emit(&mut bits, dist.index)?;
                bits.put(dist.extra, dist.bits)?;
            }
        }
        Ok(())
    })?;
    if bits.len() != bit_length { return Err(LIMIT.into()); }
    bits.finish()?;
    if payload & 1 != 0 { sink.write_all(&[0]).map_err(err)?; }
    ctx.checkpoint()?;
    if !xmp.is_empty() { chunk(&mut sink, b"XMP ", xmp)?; }
    Ok(())
}

fn chunk(sink: &mut impl Write, name: &[u8; 4], data: &[u8]) -> Result<()> {
    let size = u32::try_from(data.len()).map_err(|_| LIMIT)?;
    sink.write_all(name).map_err(err)?;
    sink.write_all(&size.to_le_bytes()).map_err(err)?;
    sink.write_all(data).map_err(err)?;
    if size & 1 != 0 { sink.write_all(&[0]).map_err(err)?; }
    Ok(())
}

fn container(
    sink: &mut impl Write, [w, h]: Coord, alpha: bool, payload: u32, icc: &[u8], xmp: &[u8],
) -> Result<()> {
    // https://developers.google.com/speed/webp/docs/riff_container
    let extended = !icc.is_empty() || !xmp.is_empty();
    let padded = |n: u64| 8 + n + (n & 1);
    let mut size = 4 + padded(u64::from(payload));
    if extended { size += padded(10); }
    if !icc.is_empty() { size += padded(icc.len() as u64); }
    if !xmp.is_empty() { size += padded(xmp.len() as u64); }
    if size > u64::from(u32::MAX) - 9 { return Err(LIMIT.into()); }
    sink.write_all(b"RIFF").map_err(err)?;
    sink.write_all(&(size as u32).to_le_bytes()).map_err(err)?;
    sink.write_all(b"WEBP").map_err(err)?;
    if extended {
        let mut flags = [0; 10];
        flags[0] = u8::from(!icc.is_empty()) << 5 | u8::from(alpha) << 4 | u8::from(!xmp.is_empty()) << 2;
        flags[4..7].copy_from_slice(&(w - 1).to_le_bytes()[..3]);
        flags[7..].copy_from_slice(&(h - 1).to_le_bytes()[..3]);
        chunk(sink, b"VP8X", &flags)?;
        if !icc.is_empty() { chunk(sink, b"ICCP", icc)?; }
    }
    sink.write_all(b"VP8L").map_err(err)?;
    sink.write_all(&payload.to_le_bytes()).map_err(err)?;
    sink.write_all(&[0x2f]).map_err(err)?;
    let dims = (w - 1) | (h - 1) << 14 | u32::from(alpha) << 28;
    sink.write_all(&dims.to_le_bytes()).map_err(err)
}
