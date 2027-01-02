//! Keep a large owned RGBA source in its original exact allocation.
//! The two reader slices are always ordered RGB triples, then A16.
//! Decoders already producing separate planes keep those allocations.
use super::*;

impl Texture {
    pub(super) fn packed_input(
        width: u32, height: u32, pixels: Vec<crate::Color>, mut alpha: Vec<u16>,
    ) -> Option<Self> {
        let n = pixels.len();
        if n < 1024 || pixels.capacity() != n { return None; }
        let mut words = pixels.into_flattened();
        if alpha.capacity() >= n {
            alpha.resize(n, 0);
            split(&mut words, &mut alpha);
        } else {
            split_small(&mut words);
        }
        drop(alpha);
        Some(Self {
            width, height, coverage: Arc::new(words), rgb: None, prepared: Arc::default(),
            response: None, generated: false,
        })
    }
}

fn split(words: &mut [u16], alpha: &mut [u16]) {
    let n = alpha.len();
    debug_assert_eq!(4 * n, words.len());
    // The destination of each triple is at or behind its source.
    for (i, a) in alpha.iter_mut().enumerate() {
        *a = words[4 * i + 3];
        words.copy_within(4 * i..4 * i + 3, 3 * i);
    }
    words[3 * n..].copy_from_slice(alpha);
}

/// No heap allocation, even when the smaller alpha reservation was
/// refused. A balanced split bounds both recursion and movement.
#[cold]
fn split_small(words: &mut [u16]) {
    let n = words.len() / 4;
    if n <= 256 {
        split(words, &mut [0; 256][..n]);
        return;
    }
    let left = n / 2;
    let (a, b) = words.split_at_mut(4 * left);
    split_small(a);
    split_small(b);
    // rgbL alphaL rgbR alphaR -> rgbL rgbR alphaL alphaR
    words[3 * left..4 * left + 3 * (n - left)].rotate_left(left);
}

pub(super) fn planes<'a>(
    w: u32, h: u32, words: &'a [u16], rgb: Option<&'a [[u16; 3]]>,
) -> View<'a> {
    let n = (w * h) as usize;
    let (extra, data) = words.split_at(words.len() - n);
    let rgb = if extra.is_empty() {
        rgb
    } else {
        debug_assert!(rgb.is_none() && extra.len() == 3 * n);
        Some(extra.as_chunks::<3>().0)
    };
    View { w, h, data, rgb }
}

// Serialize only logical planes. Do not expose padding, layout choices,
// response curves, mip levels or duplicate data from the backing buffer.
impl Serialize for Texture {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        #[serde(rename = "Texture")]
        struct Logical<'a> {
            width: u32,
            height: u32,
            coverage: &'a [u16],
            #[serde(skip_serializing_if = "Option::is_none")]
            rgb: Option<&'a [[u16; 3]]>,
        }
        Logical {
            width: self.width, height: self.height, coverage: self.coverage(), rgb: self.rgb(),
        }.serialize(serializer)
    }
}
