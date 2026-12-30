//! The desktop material switch didn't erase the curves it bypassed.
//! Keep those values out of active ink, including the sampler decision.
use mousedraw_ink::{Curve, Dynamics};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct InactiveMaterial {
    #[serde(with = "bounded")]
    pub velocity_size: Curve,
    #[serde(with = "bounded")]
    pub pressure_scatter: Curve,
    #[serde(with = "bounded")]
    pub velocity_scatter: Curve,
}

impl InactiveMaterial {
    pub(crate) fn take(d: &mut Dynamics) -> Option<Box<Self>> {
        if d.velocity_size.0.is_empty()
            && d.pressure_scatter.0.is_empty()
            && d.velocity_scatter.0.is_empty()
        {
            return None;
        }
        Some(Box::new(Self {
            velocity_size: std::mem::take(&mut d.velocity_size),
            pressure_scatter: std::mem::take(&mut d.pressure_scatter),
            velocity_scatter: std::mem::take(&mut d.velocity_scatter),
        }))
    }
}

// The legacy record contains up to 64 coordinates per curve. Reject
// oversized native copies during parsing instead of collecting a large
// array and truncating it later. Equal neighbouring x values are valid.
mod bounded {
    use super::*;
    use serde::{Deserializer, Serializer, de::{SeqAccess, Visitor}};

    const LIMIT: usize = 32;
    const MESSAGE: &str = "原始画材曲线超出范围";

    fn valid(nodes: &[[f32; 2]]) -> bool {
        nodes.len() != 1 && nodes.len() <= LIMIT
            && nodes.iter().flatten().all(|v| (0.0..=1.0).contains(v))
            && nodes.windows(2).all(|pair| pair[0][0] <= pair[1][0])
    }

    pub(super) fn serialize<S: Serializer>(curve: &Curve, s: S) -> Result<S::Ok, S::Error> {
        if !valid(&curve.0) {
            return Err(serde::ser::Error::custom(MESSAGE));
        }
        curve.0.serialize(s)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Curve, D::Error> {
        struct Read;
        impl<'de> Visitor<'de> for Read {
            type Value = Curve;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("至多 32 个画材曲线节点")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut input: A) -> Result<Curve, A::Error> {
                let mut nodes = Vec::new();
                while let Some(p) = input.next_element::<[f32; 2]>()? {
                    if nodes.len() == LIMIT {
                        return Err(serde::de::Error::custom(MESSAGE));
                    }
                    nodes.push(p);
                }
                if !valid(&nodes) {
                    return Err(serde::de::Error::custom(MESSAGE));
                }
                Ok(Curve(nodes))
            }
        }
        d.deserialize_seq(Read)
    }
}
