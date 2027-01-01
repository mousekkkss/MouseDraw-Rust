use super::*;
use delta::Delta;
use mousedraw_canvas::{Editor, InkPoint, MAX_SIDE, StrokeSpec};
const MAX_POINTS: usize = 65536;
const MAX_SPEC: usize = 64 << 10;
// Also guard non-framed Replay payloads used in in-memory transports.
const SPEC_LAYOUT: [u8; 4] = *b"INK6";
#[cfg(test)]
mod mask;
#[cfg(test)]
mod speed;

fn read_points<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<InkPoint>, D::Error> {
    crate::protocol::bounded::<D, InkPoint, MAX_POINTS>(d)
}
fn valid_spec(spec: &StrokeSpec) -> bool {
    let b = &spec.brush;
    // Send no image slot, including empty sequence descriptors. Require
    // canonical finite values all the way into dual tips, curves and drivers.
    b.tip.is_none()
        && b.texture.is_none()
        && b.sequence.is_none()
        && b.dual.as_ref().is_none_or(|d| d.tip.is_none())
        && b.clone().normalized() == *b
}

// Keep the MDC6 layout and its original enum tags intact. New sector modes
// and pressure mappings are reproducible locally. Send their exact tiles
// when an earlier peer would interpret a selection of brush inputs differently.
fn compatible(spec:&StrokeSpec)->bool{
    let b=&spec.brush;
    !b.sampling.is_legacy_painter() && b.symmetry.base() == b.symmetry && b.supports_ink6()
        && (spec.tool != mousedraw_canvas::Tool::Smudge || !b.requires_smudge_tiles())
}
// A small independent envelope caps nested controls/texture allocation
// before the general brush deserializer sees any peer-supplied parameters.
fn encode_spec<S: serde::Serializer>(
    spec: &StrokeSpec,
    s: S,
) -> std::result::Result<S::Ok, S::Error> {
    if !compatible(spec) || !valid_spec(spec) {
        return Err(serde::ser::Error::custom(INVALID));
    }
    let data = postcard::to_allocvec(&(SPEC_LAYOUT, spec)).map_err(serde::ser::Error::custom)?;
    if data.len() > MAX_SPEC {
        return Err(serde::ser::Error::custom(LARGE));
    }
    s.serialize_bytes(&data)
}
fn decode_spec<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<StrokeSpec, D::Error> {
    let data = crate::protocol::bounded::<D, u8, MAX_SPEC>(d)?;
    let data = data.strip_prefix(&SPEC_LAYOUT).ok_or_else(|| serde::de::Error::custom(INVALID))?;
    let (spec, extra) =
        postcard::take_from_bytes::<StrokeSpec>(data).map_err(serde::de::Error::custom)?;
    if !extra.is_empty() || !compatible(&spec) || !valid_spec(&spec) {
        return Err(serde::de::Error::custom(INVALID));
    }
    Ok(spec)
}

/// Down followed by real movement samples. Keep the raw lift separate so
/// every participant runs exactly the same end_at path as the sender.
#[derive(Clone)]
pub struct Replay {
    pub layer: u64,
    pub mask: bool,
    pub spec: StrokeSpec,
    pub points: Vec<InkPoint>,
    pub up: Option<InkPoint>,
}

// Check trajectory-dependent compatibility without adding a field or
// cloning any points. The original five fields keep their wire order.
#[derive(Serialize, Deserialize)]
#[serde(remote="Replay")]
struct Ink6Replay {
    pub layer: u64,
    pub mask: bool,
    #[serde(serialize_with = "encode_spec", deserialize_with = "decode_spec")]
    pub spec: StrokeSpec,
    #[serde(deserialize_with = "read_points")]
    pub points: Vec<InkPoint>,
    pub up: Option<InkPoint>,
}

impl Serialize for Replay {
    fn serialize<S:serde::Serializer>(&self,s:S)->std::result::Result<S::Ok,S::Error> {
        if !self.compatible_path() || !self.compatible_speed() {
            return Err(serde::ser::Error::custom(INVALID));
        }
        Ink6Replay::serialize(self,s)
    }
}

impl<'de> Deserialize<'de> for Replay {
    fn deserialize<D:serde::Deserializer<'de>>(d:D)->std::result::Result<Self,D::Error> {
        let s=Ink6Replay::deserialize(d)?;
        if !s.compatible_path() {
            return Err(serde::de::Error::custom(INVALID));
        }
        Ok(s)
    }
}

impl Replay {
    // Preserve the original decoder for recorded INK6 tuples. New proposals
    // with speed-only holds require exact pixels before they can be relayed.
    fn compatible_speed(&self) -> bool {
        !self.spec.brush.requires_speed_tiles(self.spec.tool,&self.points,self.up)
    }

    fn compatible_path(&self)->bool {
        if self.spec.tool == mousedraw_canvas::Tool::Smudge {
            !self.spec.brush.requires_smudge_tail_tiles(&self.points, self.up)
        } else {
            !self.spec.brush.requires_tap_tiles(self.spec.tool,&self.points,self.up)
        }
    }

    // A local bitmap never becomes a serialized brush resource. Excessive
    // work, unsupported resources and non-reproducible edits fall back to a
    // lossless patch of the resulting document.
    pub fn portable(&self) -> bool {
        compatible(&self.spec) && self.within_limits() && self.compatible_path() && self.compatible_speed()
    }

    fn within_limits(&self) -> bool {
        let b = &self.spec.brush;
        if self.layer == 0
            || self.points.is_empty()
            || self.points.len() > MAX_POINTS
            || !valid_spec(&self.spec)
        {
            return false;
        }
        let mut prev = self.points[0];
        let mut length = 0_f64;
        let mut spray_ms = 0u64;
        for p in self.points.iter().chain(self.up.iter()) {
            if ![p.x, p.y, p.pressure, p.tilt_x, p.tilt_y, p.azimuth]
                .into_iter()
                .all(f32::is_finite)
                || !(0.0..=1.0).contains(&p.pressure)
                || p.tilt_x.abs().max(p.tilt_y.abs()) > std::f32::consts::FRAC_PI_2 + 0.0001
                || p.azimuth.abs() > 64.
                || p.x.abs().max(p.y.abs()) > MAX_SIDE as f32 * 4.
                || p.time_us < prev.time_us
            {
                return false;
            }
            length += (p.x as f64 - prev.x as f64).hypot(p.y as f64 - prev.y as f64);
            spray_ms += ((p.time_us - prev.time_us) / 1000).min(500);
            prev = *p;
        }
        let size = b.size as f64 * if b.tilt { 2.35 } else { 1. };
        let pitch = if b.controls.spacing.is_empty() && b.controls.size.is_empty() {
            (size * b.spacing as f64 * 0.15).max(0.42)
        } else {
            0.42
        };
        let stamps = self.points.len() as f64
            + 2.
            + length / pitch
            + (spray_ms as f64 * 0.001 * b.airbrush_hz as f64);
        let impressions = stamps * b.count as f64 * f64::from(b.symmetry.count());
        length < 262_144. && impressions * (size * size).max(512.) < 500_000_000.
    }

    pub fn apply(&self, doc: &Document) -> Result<Document> {
        self.render(doc).map(|(out,_)|out)
    }

    /// Combine the normal proof replay with the compatibility check. No
    /// second pass or additional brush/point fields are needed on the wire.
    fn render(&self, doc: &Document) -> Result<(Document,bool)> {
        doc.validate()?;
        if !self.within_limits() {
            return Err("笔迹需要使用结果图块同步".into());
        }
        let target = doc.layer(self.layer).ok_or(CONTEXT)?;
        if self.mask && target.mask.is_none() {
            return Err(CONTEXT.into());
        }
        let focus = Focus::of(doc);
        let mut input = doc.try_history_copy().ok_or(MEMORY)?;
        input.active = self.layer;
        input.edit_mask = self.mask;
        let mut editor = Editor::new(input);
        editor.set_history_limit(0, 1);
        if !editor.begin(self.spec.clone()) {
            return Err(CONTEXT.into());
        }
        let mut dabs = Vec::new();
        for p in &self.points {
            dabs.clear();
            editor.push_into(*p, &mut dabs);
        }
        let (_,safe)=editor.end_replay(self.up);
        let mut out = editor.doc().try_history_copy().ok_or(MEMORY)?;
        focus.apply(&mut out);
        Ok((out,safe))
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) enum Action {
    Ink(Arc<Replay>),
    Tiles(Arc<Delta>),
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Proposal {
    pub device: Device,
    pub seq: u64,
    pub base: Digest,
    pub target: Digest,
    pub context: Digest,
    pub action: Action,
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Commit {
    pub revision: Revision,
    pub proposal: Arc<Proposal>,
}

impl Proposal {
    pub fn valid(&self) -> bool {
        self.device != 0
            && self.seq != 0
            && match &self.action {
                Action::Ink(s) => s.portable(),
                Action::Tiles(t) => t.base == self.base && t.target == self.target,
            }
    }

    /// Prove a replay against the actual local result. This also catches
    /// assists, selections, layer edits or an omitted part of a stroke.
    pub fn prepare(
        device: Device,
        seq: u64,
        from: &Document,
        to: &Document,
        stroke: Option<Replay>,
        budget: usize,
    ) -> Result<Option<Self>> {
        from.validate()?;
        to.validate()?;
        let before = canonical_view(from)?;
        let after = canonical_view(to)?;
        let base = delta::digest(&before)?;
        let target = delta::digest(&after)?;
        if base == target {
            return Ok(None);
        }
        // Preset-only choices added after INK6 stay local. Validate before
        // resolving so discarding an inactive knob cannot hide malformed
        // input. Prove the resolved wire stroke against the edited pixels.
        let stroke = stroke.map(|mut s| {
            if (s.spec.brush.sampling.is_legacy_painter()
                || s.spec.brush.controls.match_sampler_random
                || s.spec.brush.controls.painter_stamps
                || s.spec.brush.controls.neutral_smudge) && valid_spec(&s.spec) {
                s.spec.brush = s.spec.brush.at_contact(s.spec.tool,before.depth==mousedraw_canvas::Depth::Sixteen);
            }
            s
        });
        let action = if let Some(s) = stroke
            && s.portable()
            && let Ok((verified,true)) = s.render(&before)
            && delta::digest(&verified)? == target
        {
            Action::Ink(Arc::new(s))
        } else {
            Action::Tiles(Arc::new(delta::diff(
                &before,
                &after,
                payload_budget(budget),
            )?))
        };
        let op = Self {
            device,
            seq,
            base,
            target,
            context: delta::context(&before)?,
            action,
        };
        if size(&op)? > payload_budget(budget) {
            return Err(LARGE.into());
        }
        Ok(Some(op))
    }

    /// The authority and the speculative replica both rebase an operation
    /// against current pixels. A committed journal entry always uses strict.
    pub fn apply(&self, current: &Document, strict: bool, budget: usize) -> Result<Document> {
        if !self.valid() {
            return Err(INVALID.into());
        }
        let active = canonical_view(current)?;
        let hash = delta::digest(&active)?;
        let exact = hash == self.base;
        if strict && !exact {
            return Err("修订起点不符，需重新对账".into());
        }
        if self.context != delta::context(&active)? {
            return Err(CONTEXT.into());
        }
        let result = match &self.action {
            Action::Ink(s) => {
                let (out,safe)=s.render(&active)?;
                // Older senders can still present an incompatible replay.
                // Reject it even on rebase, where the base digest changed.
                if !safe {return Err("该蒙版笔迹包含已撤回的空页，需要使用结果图块同步".into());}
                out
            }
            Action::Tiles(t) if exact => delta::strict(&active, t, payload_budget(budget))?,
            Action::Tiles(t) => {
                let merged = delta::merge(&active, t, payload_budget(budget))?;
                // A stale structural operation must not remove intervening
                // painting even if its changed directory keys are disjoint.
                if delta::context(&merged)? != self.context {
                    return Err(CONTEXT.into());
                }
                merged
            }
        };
        let mut result = result;
        canonicalize(&mut result);
        if exact && delta::digest(&result)? != self.target {
            return Err("重放结果校验失败".into());
        }
        Ok(result)
    }
    pub fn rebased(&self, current: &Document, result: &Document, budget: usize) -> Result<Self> {
        let current = canonical_view(current)?;
        let base = delta::digest(&current)?;
        let target = delta::digest(result)?;
        if self.base == base && self.target == target {
            return Ok(self.clone());
        }
        let action = match &self.action {
            Action::Ink(r) => Action::Ink(r.clone()),
            Action::Tiles(_) => Action::Tiles(Arc::new(delta::diff(
                &current,
                result,
                payload_budget(budget),
            )?)),
        };
        Ok(Self {
            base,
            target,
            action,
            context: delta::context(&current)?,
            device: self.device,
            seq: self.seq,
        })
    }
}
