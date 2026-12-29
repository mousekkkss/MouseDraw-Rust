use crate::Texture;
use serde::{Deserialize, Serialize, de};
use std::fmt;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SequenceMode {
    #[default]
    Cycle,
    Bounce,
    Random,
    Shuffle,
    Pressure,
    Tilt,
    Speed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TipSequence {
    /// Includes the first tip. An empty set is valid in a style-only record.
    #[serde(deserialize_with = "read_tips")]
    pub tips: Vec<Texture>,
    pub mode: SequenceMode,
    pub repeat: u32,
}

impl Default for TipSequence {
    fn default() -> Self {
        Self {
            tips: Vec::new(),
            mode: SequenceMode::Cycle,
            repeat: 1,
        }
    }
}

fn read_tips<'de, D: de::Deserializer<'de>>(decoder: D) -> Result<Vec<Texture>, D::Error> {
    struct Tips;
    impl<'de> de::Visitor<'de> for Tips {
        type Value = Vec<Texture>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("up to 24 brush tips")
        }
        fn visit_seq<S: de::SeqAccess<'de>>(self, mut seq: S) -> Result<Vec<Texture>, S::Error> {
            let mut tips = Vec::new();
            while let Some(tip) = seq.next_element::<Texture>()? {
                if tips.len() == 24 {
                    return Err(de::Error::custom("too many brush tips"));
                }
                tips.push(tip);
            }
            Ok(tips)
        }
    }
    decoder.deserialize_seq(Tips)
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Picker {
    next: u64,
    cycle: Option<u64>,
    order: [u8; 24],
}

fn permutation(mut bits: u32) -> u32 {
    bits ^= bits >> 16;
    bits = bits.wrapping_mul(0x7feb_352d);
    bits ^= bits >> 15;
    bits = bits.wrapping_mul(0x846c_a68b);
    bits ^ (bits >> 16)
}

impl Picker {
    pub fn choose(
        &mut self,
        seq: &TipSequence,
        seed: u32,
        pressure: f32,
        tilt: f32,
        speed: f32,
    ) -> usize {
        let n = seq.tips.len().min(24) as u64;
        if n <= 1 {
            return 0;
        }
        let step = self.next / seq.repeat.max(1) as u64;
        self.next = self.next.wrapping_add(1);
        let input = |v: f32| ((v * n as f32) as usize).min(n as usize - 1);
        const STRIDE: u32 = 0x9e37_79b1;
        match seq.mode {
            SequenceMode::Cycle => (step % n) as usize,
            SequenceMode::Bounce => {
                let offset = step % (2 * (n - 1));
                offset.min(2 * (n - 1) - offset) as usize
            }
            SequenceMode::Pressure => input(pressure),
            SequenceMode::Tilt => input(tilt),
            SequenceMode::Speed => input(speed),
            SequenceMode::Random => {
                let salt = STRIDE.wrapping_mul((step as u32).wrapping_add(1));
                (permutation(seed.wrapping_add(salt)) % n as u32) as usize
            }
            SequenceMode::Shuffle => {
                let cycle = step / n;
                if self.cycle != Some(cycle) {
                    self.cycle = Some(cycle);
                    for (i, pos) in self.order.iter_mut().enumerate() {
                        *pos = i as u8;
                    }
                    let base = if n == 2 {
                        seed
                    } else {
                        seed.wrapping_add(cycle as u32)
                    };
                    let mut state = permutation(base);
                    for i in (1..n as usize).rev() {
                        state = permutation(state.wrapping_add(STRIDE));
                        self.order.swap(i, state as usize % (i + 1));
                    }
                    if cycle > 0 && n > 2 {
                        let prior =
                            permutation(permutation(base.wrapping_sub(1)).wrapping_add(STRIDE));
                        if prior % n as u32 == self.order[0] as u32 {
                            self.order.swap(0, 1);
                        }
                    }
                }
                self.order[(step % n) as usize] as usize
            }
        }
    }
}
