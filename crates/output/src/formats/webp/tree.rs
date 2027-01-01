//! VP8L canonical prefix tables and little-endian bit packing.
//! https://developers.google.com/speed/webp/docs/webp_lossless_bitstream_specification
use super::*;

pub(super) struct Bits<W> {
    sink: W,
    bytes: [u8; 4096],
    position: usize,
    written: u64,
    word: u64,
    pending: u8,
}

impl<W: Write> Bits<W> {
    pub(super) fn new(sink: W) -> Self {
        Self { sink, bytes: [0; 4096], position: 0, written: 0, word: 0, pending: 0 }
    }

    #[inline]
    pub(super) fn put(&mut self, bits: u32, width: u8) -> Result<()> {
        debug_assert!(width <= 32 && (width == 32 || bits < 1u32 << width));
        self.word |= u64::from(bits) << self.pending;
        self.pending += width;
        if self.pending >= 32 {
            self.bytes[self.position..self.position + 4]
                .copy_from_slice(&(self.word as u32).to_le_bytes());
            self.word >>= 32;
            self.pending -= 32;
            self.position += 4;
            if self.position == self.bytes.len() {
                self.sink.write_all(&self.bytes).map_err(err)?;
                self.written += self.bytes.len() as u64;
                self.position = 0;
            }
        }
        Ok(())
    }

    pub(super) fn len(&self) -> u64 {
        (self.written + self.position as u64) * 8 + u64::from(self.pending)
    }

    pub(super) fn finish(mut self) -> Result<()> {
        let n = self.pending.div_ceil(8) as usize;
        self.bytes[self.position..self.position + n].copy_from_slice(&self.word.to_le_bytes()[..n]);
        self.sink.write_all(&self.bytes[..self.position + n]).map_err(err)
    }

    // One symbol consumes no bits in the encoded image.
    pub(super) fn constant(&mut self, symbol: u8) -> Result<()> {
        self.put(1, 2)?;
        self.put(u32::from(symbol > 1), 1)?;
        self.put(u32::from(symbol), if symbol > 1 { 8 } else { 1 })
    }
}

#[derive(Copy, Clone, Default)]
struct Code {
    bits: u16,
    width: u8,
}

pub(super) struct Book {
    codes: [Code; 280],
    constant: Option<u8>,
    size: usize,
}

// Split the most frequent symbols near half the remaining weight.
// Reserve enough leaves for both children to fit within depth 15.
// This always constructs a full tree, including heavily skewed inputs.
fn split(symbols: &[(u32, u16)], depth: u8, codes: &mut [Code]) {
    if let &[(_, symbol)] = symbols {
        codes[symbol as usize].width = depth;
        return;
    }
    let capacity = 1usize << (14 - depth);
    let first = symbols.len().saturating_sub(capacity).max(1);
    let last = (symbols.len() - 1).min(capacity);
    let total = symbols.iter().map(|s| u64::from(s.0)).sum::<u64>();
    let mut best = (u64::MAX, 0);
    let mut sum = 0;
    for (i, &(weight, _)) in symbols[..last].iter().enumerate() {
        sum += u64::from(weight);
        if i + 1 >= first { best = best.min((total.abs_diff(2 * sum), i + 1)); }
    }
    let (left, right) = symbols.split_at(best.1);
    split(left, depth + 1, codes);
    split(right, depth + 1, codes);
}

impl Book {
    pub(super) fn new(counts: &[u32]) -> Self {
        let mut book = Self { codes: [Code::default(); 280], constant: None, size: counts.len() };
        let mut order = [(0u32, 0u16); 280];
        let mut used = 0;
        for (i, &n) in counts.iter().enumerate() {
            if n != 0 {
                order[used] = (n, i as u16);
                used += 1;
            }
        }
        if used <= 1 {
            // The first token of a nonempty image must be a literal.
            // A singleton green symbol therefore always fits in a byte.
            debug_assert!(order[0].1 < 256);
            book.constant = Some(order[0].1 as u8);
            return book;
        }
        order[..used].sort_unstable_by_key(|&(n, i)| (std::cmp::Reverse(n), i));
        split(&order[..used], 0, &mut book.codes);
        // Canonical codes are assigned in increasing symbol order at
        // each length. Their first bit must be packed at the low end.
        let mut next = [0u32; 16];
        for c in &book.codes {
            if c.width != 0 { next[c.width as usize] += 1; }
        }
        let mut at = 0;
        for n in next.iter_mut().skip(1) {
            at <<= 1;
            let count = *n;
            *n = at;
            at += count;
        }
        debug_assert_eq!(at, 1 << 15);
        for c in &mut book.codes {
            if c.width == 0 { continue; }
            let code = &mut next[c.width as usize];
            c.bits = (*code as u16).reverse_bits() >> (16 - c.width);
            *code += 1;
        }
        book
    }

    pub(super) fn cost(&self, counts: &[u32]) -> u64 {
        counts.iter().zip(&self.codes).map(|(&n, c)| u64::from(n) * u64::from(c.width)).sum()
    }

    #[inline]
    pub(super) fn emit<W: Write>(&self, out: &mut Bits<W>, symbol: usize) -> Result<()> {
        let c = self.codes[symbol];
        out.put(u32::from(c.bits), c.width)
    }

    pub(super) fn header<W: Write>(&self, out: &mut Bits<W>) -> Result<()> {
        if let Some(symbol) = self.constant { return out.constant(symbol); }
        // A single fixed complete tree for the length alphabet. Symbols
        // 0..12 have width four and 13..18 have width five.
        out.put(0, 1)?;
        out.put(15, 4)?;
        for i in [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15] {
            out.put(if i < 13 { 4 } else { 5 }, 3)?;
        }
        out.put(0, 1)?;
        for run in self.codes[..self.size].chunk_by(|a, b| a.width == b.width) {
            let width = run[0].width;
            let mut n = run.len();
            if width != 0 {
                length(out, width)?;
                n -= 1;
                while n >= 3 {
                    let copies = n.min(6);
                    length(out, 16)?;
                    out.put((copies - 3) as u32, 2)?;
                    n -= copies;
                }
            } else {
                while n >= 11 {
                    let zeros = n.min(138);
                    length(out, 18)?;
                    out.put((zeros - 11) as u32, 7)?;
                    n -= zeros;
                }
                if n >= 3 {
                    length(out, 17)?;
                    out.put((n - 3) as u32, 3)?;
                    n = 0;
                }
            }
            for _ in 0..n { length(out, width)?; }
        }
        Ok(())
    }
}

fn length<W: Write>(out: &mut Bits<W>, symbol: u8) -> Result<()> {
    let (code, width) = if symbol < 13 { (symbol, 4) } else { (symbol + 13, 5) };
    out.put(u32::from(code.reverse_bits() >> (8 - width)), width)
}
