//! Transient substrate for tools which can remove or transport opacity.
use super::{Batch, Feedback, Grid, Head, Instance, Mapping, Material, Prepare, fade};
use egui::{Painter, Pos2, Rect, pos2, vec2};
use mousedraw_canvas::{Blend, Color, Document, StrokeSpec, Tiles, Tool, sample, sample_span};
use mousedraw_ink::{Dab, PreviewLiquid};

const MAX_PIXELS: u32 = 65_536;
const MAX_SIDE: u32 = 512;
const MAX_LAYER_LOOKUPS: u32 = 196_608;
const MAX_DRAGS: usize = 32;
pub(super) const MAX_DISCS: usize = 1024;

pub(super) const ERASE: u32 = 1;
pub(super) const DRAG: u32 = 2;
pub(super) const WET: u32 = 3;
pub(super) const CONTINUOUS: u32 = 4;

/// Decide before collecting a preview whether its substrate can be read
/// cheaply. A single tap must not expand a layer style, search for global
/// bounds or convolve a large feather mask on the render thread.
pub fn supports_backdrop(doc: &Document) -> bool {
    use mousedraw_canvas::{style,vector_mask};
    let Some(index)=doc.active_index() else { return false; };
    let active=&doc.layers[index];
    active.parent.is_none() && !active.group && !style::active(active)
        && vector_mask::for_layer(doc,active).is_none()
        && !doc.layers[..index].iter().any(|l|
            l.visible && l.opacity!=0 && (style::active(l) || l.mask_halo()!=0))
}

/// Preview erasing, smudging or wet pigment using only the last authoritative
/// document snapshot. Use the same disjoint slices and corners as paint_dabs.
/// Supply the most recent confirmed impression even for an opaque smudge.
/// Only the oldest in-flight stroke can use the confirmed substrate.
///
/// This preview assumes a topmost normal active layer. The document remains
/// read-only. Unsupported layer arrangements wait for the real tile update.
pub fn paint_liquid(
    painter: &Painter,
    spec: &StrokeSpec,
    doc: &Document,
    corners: [Pos2; 4],
    confirmed: &[Dab],
    pending: &[Dab],
    predicted: &[Dab],
) {
    paint_surface(painter,spec,doc,corners,confirmed,pending,predicted,None);
}

/// As [paint_liquid], with a pre-stroke copy-on-write snapshot of the active
/// layer for wet pigment pickup. For queued strokes use the layer state after
/// the previous stroke seals. A continuous pen or eraser also uses this
/// snapshot to resolve already-covered edges during a self-intersection.
#[allow(clippy::too_many_arguments)]
pub fn paint_liquid_with_baseline(
    painter: &Painter,
    spec: &StrokeSpec,
    doc: &Document,
    corners: [Pos2; 4],
    confirmed: &[Dab],
    pending: &[Dab],
    predicted: &[Dab],
    baseline: &Tiles,
) {
    paint_surface(painter,spec,doc,corners,confirmed,pending,predicted,Some(baseline));
}

#[allow(clippy::too_many_arguments)]
fn paint_surface(
    painter:&Painter, spec:&StrokeSpec, doc:&Document, corners:[Pos2;4],
    confirmed:&[Dab], pending:&[Dab], predicted:&[Dab], origin:Option<&Tiles>,
) {
    let grid=origin.map_or(Grid::Layer,Grid::Stroke);
    let baseline=origin.unwrap_or_else(||&doc.active_layer().pixels);
    if pending.is_empty() && predicted.is_empty() {
        return;
    }
    let layer = doc.active_layer();
    if doc.edit_mask
        || doc.selection.is_some()
        || !supports_backdrop(doc)
        || layer.locked
        || !layer.visible
        || layer.blend != Blend::Normal
        || layer.clip
        || (layer.mask_enabled && layer.mask.is_some())
        || doc
            .layers
            .iter()
            .rev()
            .find(|l| l.visible)
            .is_none_or(|l| l.id != layer.id)
        || spec.tool == Tool::Eraser && (layer.alpha_lock || layer.pixels.is_empty())
        || spec.tool == Tool::Smudge && !spec.brush.sample_lower && layer.pixels.is_empty()
    {
        return;
    }
    let clip = painter.clip_rect();
    let ppp = painter.ctx().pixels_per_point();
    let stroke = if spec.tool == Tool::Brush && spec.brush.uses_liquid() {
        // The pen updates its reservoir once per impression. Previews seed
        // a private copy from the current confirmed prefix. A predicted dab
        // can never feed pigment back to the pen or real input filter.
        let mut liquid = PreviewLiquid::with_foreground(spec.color);
        let mut tint = |d: &Dab| {
            liquid.mix(
                &spec.brush,
                *d,
                |x, y| baseline.pixel(x, y),
                doc.dimensions(),
            )
        };
        let history: Vec<_> = confirmed.iter().map(&mut tint).collect();
        let next: Vec<_> = pending.iter().map(&mut tint).collect();
        let guess: Vec<_> = predicted.iter().map(tint).collect();
        Feedback::build_inner(spec, doc, corners, clip, ppp, &history, &next, &guess, grid)
    } else {
        Feedback::build_inner(
            spec, doc, corners, clip, ppp, confirmed, pending, predicted, grid,
        )
    };
    if let Some(mut stroke) = stroke {
        // The irreversible colour operations are applied once to the growth of
        // the deposit over its untouched base, just like the canonical pen.
        if spec.tool == Tool::Brush
            && spec.brush.ink_mode().index() != 0
            && let Some(s) = &mut stroke.substrate
        {
            let [x, y, w, h] = s.crop;
            s.active = read_rows([x, y], [w, h], s.stride, doc, baseline);
        }
        painter.add(egui_wgpu::Callback::new_paint_callback(stroke.area, stroke));
    }
}

impl Mapping {
    fn document(self, p: Pos2) -> Pos2 {
        let d = p - self.origin;
        let det = self.x.x * self.y.y - self.x.y * self.y.x;
        pos2(
            (d.x * self.y.y - d.y * self.y.x) / det,
            (d.y * self.x.x - d.x * self.x.y) / det,
        )
    }
}

impl Head {
    fn extent(self, padding: f32) -> Rect {
        let [x, y, a, b] = self.size;
        let c = self.style[0].abs();
        let s = self.style[1].abs();
        let half = vec2(
            c * (a + padding) + s * (b + padding),
            s * (a + padding) + c * (b + padding),
        );
        let center = pos2(x, y);
        Rect::from_min_max(center - half, center + half)
    }
}

impl Prepare<'_> {
    pub(super) fn contour(
        &self,
        batch: &mut Batch,
        start: Option<&Dab>,
        pending: &[Dab],
        predicted: &[Dab],
    ) -> Rect {
        let mut area = Rect::NOTHING;
        let mut previous = start.copied();
        let mut previous_gain = 1.;
        for (i, &d) in pending.iter().chain(predicted).enumerate() {
            if !d.x.is_finite() || !d.y.is_finite() || !d.radius.is_finite() || d.radius <= 0. {
                previous = None;
                continue;
            }
            if d.break_before{previous=None;previous_gain=1.;}
            let a = previous.replace(d).unwrap_or(d);
            let last = previous_gain;
            let gain = if i < pending.len() {
                1.
            } else {
                fade(i - pending.len(), predicted.len())
            };
            previous_gain = gain;
            let head = |v: Dab| Head {
                size: [v.x, v.y, v.radius, v.radius],
                style: [1., 0., v.hardness, 1.],
            };
            let main = head(a);
            let second = head(d);
            let bounds = self
                .map
                .bounds(&main)
                .union(self.map.bounds(&second))
                .expand(self.margin)
                .intersect(self.visible);
            if !bounds.is_positive() || !bounds.is_finite() {
                continue;
            }
            let dist = vec2(d.x - a.x, d.y - a.y);
            let len = dist.length();
            let unit = if len > 1.0e-5 {
                dist / len
            } else {
                vec2(1., 0.)
            };
            let dr = d.radius - a.radius;
            let slope = dr / (len * len - dr * dr).max(1.0e-10).sqrt();
            batch.push(
                Instance {
                    main,
                    second,
                    ink: [last, gain, 0., 1.],
                    options: [
                        6.,
                        d.color[0] as f32 / 65535.,
                        d.color[1] as f32 / 65535.,
                        d.color[2] as f32 / 65535.,
                    ],
                    drag: [unit.x, unit.y, len, slope],
                },
                Material([None, None, None]),
            );
            area = area.union(bounds);
        }
        area
    }

    pub(super) fn smear(
        &self,
        batch: &mut Batch,
        confirmed: &[Dab],
        pending: &[Dab],
        predicted: &[Dab],
    ) -> Option<Rect> {
        let brush = self.brush;
        if brush.smudge_gain() <= 0. || brush.drag <= 0. {
            return None;
        }
        if pending.iter().chain(predicted).any(|d| d.pickup.is_some()) {
            return self.grouped_smear(batch, pending, predicted);
        }
        let mut previous = confirmed.last().copied();
        let mut area = Rect::NOTHING;
        let reach = (brush.size * 0.25).max(2.);
        // The formal ink worker processes every dab. If that worker is far
        // behind, bound the render passes while preserving the last contact
        // and the total motion between retained contacts.
        let stride = (pending.len() + predicted.len())
            .div_ceil(MAX_DRAGS - 1)
            .max(1);
        for (marks, guess) in [(pending, false), (predicted, true)] {
            let mut endpoint = 0;
            for chunk in marks.chunks(stride) {
                let d = *chunk.last()?;
                endpoint += chunk.len();
                // The coalesced endpoint can belong to another hatch. Even
                // under load never transport colour across a lifted return.
                if let Some(start)=chunk.iter().rev().find(|m|m.break_before){
                    previous=Some(*start);
                }
                let Some(a) = previous.replace(d) else {
                    continue;
                };
                let offset = vec2(a.x - d.x, a.y - d.y);
                if !offset.is_finite() || offset.length_sq() == 0. {
                    continue;
                }
                let delta = offset * (2. * brush.drag * reach / offset.length().max(reach));
                let gain = if guess {
                    fade(endpoint - 1, marks.len())
                } else {
                    1.
                };
                let Some(bounds) = self.add(batch, &d, gain) else {
                    continue;
                };
                let inst = batch.instances.last_mut()?;
                let extent = inst.main.extent(1.);
                let blur = brush.smudge_blur.clamp(0., 1.);
                let span = if blur > 0. {
                    (extent.width().min(extent.height()) * 0.045 * blur)
                        .round()
                        .clamp(1., 6.)
                } else {
                    0.
                };
                inst.drag = [delta.x, delta.y, span, blur * 0.2];
                inst.ink[3] *= brush.smudge_gain() as f32 * d.ceiling;
                area = area.union(bounds);
            }
        }
        area.is_positive().then_some(area)
    }

    /// Each group is sampled once, including the down mask if required.
    /// Keep a complete prefix when the worker falls behind. Splitting or
    /// silently skipping a group would change every subsequent pickup.
    fn grouped_smear(&self, batch: &mut Batch, pending: &[Dab], predicted: &[Dab]) -> Option<Rect> {
        let mut area = Rect::NOTHING;
        let doc = Rect::from_min_size(Pos2::ZERO, self.map.size);
        let blur = self.brush.smudge_blur.clamp(0., 1.);
        'packets: for (marks, guess) in [(pending, false), (predicted, true)] {
            for (i, d) in marks.iter().enumerate() {
                let Some(pickup) = d.pickup else { continue };
                let count = pickup.count as usize;
                if count == 0 || count > i + 1 || !pickup.source.iter().all(|x| x.is_finite()) {
                    return None;
                }
                let [dx, dy] = pickup.source;
                if dx == 0. && dy == 0. {
                    continue;
                }
                let start = batch.discs.len();
                if batch.instances.len() >= MAX_DRAGS || count > MAX_DISCS - start {
                    break 'packets;
                }
                let group = &marks[i + 1 - count..=i];
                let mut rect = Rect::NOTHING;
                for m in group {
                    if ![m.x, m.y, m.radius, m.hardness].into_iter().all(f32::is_finite)
                        || m.radius <= 0. {
                        return None;
                    }
                    let size = egui::Vec2::splat(m.radius * 2.);
                    rect = rect.union(Rect::from_center_size(pos2(m.x, m.y), size));
                }
                let main = Head {
                    size: [rect.center().x, rect.center().y, 0.5 * rect.width(), 0.5 * rect.height()],
                    style: [1., 0., 1., 1.],
                };
                let bounds = self.map.bounds(&main).expand(self.margin).intersect(self.visible);
                if !bounds.is_positive() || !bounds.is_finite() {
                    continue;
                }
                let zone = rect.expand(2.).intersect(doc);
                let width = zone.max.x.ceil() - zone.min.x.floor();
                let height = zone.max.y.ceil() - zone.min.y.floor();
                let span = if blur > 0. {
                    (width.min(height) * 0.045 * blur).round().clamp(1., 6.)
                } else { 0. };
                let gain = if guess { fade(i, marks.len()) } else { 1. };
                batch.discs.extend(group.iter().map(|m| [m.x, m.y, m.radius, m.hardness.min(0.98)]));
                batch.push(
                    Instance {
                        main,
                        second: main,
                        ink: [0., 0., 0., self.brush.smudge_gain() as f32 * gain],
                        options: [7., start as f32, count as f32, 0.],
                        drag: [dx, dy, span, blur * 0.2],
                    },
                    Material([None, None, None]),
                );
                area = area.union(bounds);
            }
        }
        area.is_positive().then_some(area)
    }
}

pub(super) struct Backdrop {
    pub mode: u32,
    pub bits: u32,
    pub crop: [u32; 4],
    pub stride: u32,
    pub base: [f32; 4],
    pub active: Vec<Color>,
    pub origin: Vec<Color>,
    pub below: Vec<Color>,
}

fn read_rows(
    origin: [u32; 2],
    size: [u32; 2],
    step: u32,
    doc: &Document,
    tiles: &Tiles,
) -> Vec<Color> {
    let [w, h] = size;
    let mut pixels = Vec::with_capacity((w * h) as usize);
    if tiles.is_empty() {
        return vec![[0; 4]; (w * h) as usize];
    }
    for row in 0..h {
        let y = (origin[1] + row * step + step / 2).min(doc.height - 1);
        if step == 1 {
            let end = origin[0] + w;
            let mut x = origin[0];
            while x < end {
                let span = tiles.row(x, y, end);
                pixels.extend_from_slice(span);
                x += span.len() as u32;
            }
        } else {
            for column in 0..w {
                let x = (origin[0] + column * step + step / 2).min(doc.width - 1);
                pixels.push(tiles.pixel(x, y));
            }
        }
    }
    pixels
}

impl Backdrop {
    pub fn capture(
        doc: &Document,
        spec: &StrokeSpec,
        map: Mapping,
        area: Rect,
        batch: &Batch,
        gain: f32,
        continuous: bool,
    ) -> Option<Self> {
        let mode = match spec.tool {
            Tool::Eraser | Tool::Brush if continuous => CONTINUOUS,
            Tool::Eraser => ERASE,
            Tool::Smudge => DRAG,
            Tool::Brush => WET,
        };
        let visible = Rect::from_points(
            &[
                area.left_top(),
                area.right_top(),
                area.right_bottom(),
                area.left_bottom(),
            ]
            .map(|p| map.document(p)),
        );
        let mut dirty = Rect::NOTHING;
        for mark in &batch.instances {
            let mut bounds = mark.main.extent(map.step);
            if continuous {
                bounds = bounds.union(mark.second.extent(map.step));
            }
            let bounds = bounds.intersect(visible);
            if !bounds.is_positive() {
                continue;
            }
            dirty = dirty.union(bounds);
            if mode == DRAG {
                let [dx, dy, blur, _] = mark.drag;
                dirty = dirty.union(bounds.translate(vec2(dx, dy)).expand(blur + 1.));
            }
        }
        // Include a complete neighbour cell on both axes. A partial cell
        // at the document edge repeats its last texel just like the atlas.
        dirty = dirty
            .expand(2. + map.block as f32)
            .intersect(Rect::from_min_size(Pos2::ZERO, map.size));
        if !dirty.is_positive() || !dirty.is_finite() {
            return None;
        }
        let index = doc.active_index()?;
        let layer = &doc.layers[index];
        let budget = MAX_PIXELS.min(MAX_LAYER_LOOKUPS / (index as u32).max(1));
        // Bound the number of taps per projected cell even at extreme zoom.
        let mut step = (map.block / 16).max(1);
        let (origin, size) = loop {
            // Pin the sample grid in document space to avoid phase jumps
            // as the pending crop follows the pointer across tile seams.
            let x = (dirty.left().floor() as u32) / step * step;
            let y = (dirty.top().floor() as u32) / step * step;
            let w = (dirty.right().ceil() as u32 - x).div_ceil(step);
            let h = (dirty.bottom().ceil() as u32 - y).div_ceil(step);
            if w.max(h) <= MAX_SIDE && w.saturating_mul(h) <= budget {
                break ([x, y], [w, h]);
            }
            step *= 2;
        };
        let [w, h] = size;
        if w == 0 || h == 0 {
            return None;
        }
        let active = read_rows(origin, size, step, doc, &layer.pixels);
        let below = match &doc.layers[..index] {
            [] => Vec::new(),
            [under] if !under.visible || under.clip || under.pixels.is_empty() => Vec::new(),
            [under]
                if under.opacity == u16::MAX
                    && under.fill_opacity == u16::MAX
                    && !under.group && under.parent.is_none()
                    && under.blend == Blend::Normal
                    && mousedraw_canvas::vector_mask::for_layer(doc,under).is_none()
                    && !mousedraw_canvas::effect::adjustment(under)
                    && (!under.mask_enabled || under.mask.is_none()) =>
            {
                read_rows(origin, size, step, doc, &under.pixels)
            }
            _ => {
                // Clipping, layer masks, opacity and blend modes must agree
                // with the document projection. Tiles remain Arc snapshots.
                let lower = doc.below(doc.active);
                let mut pixels = Vec::with_capacity((w * h) as usize);
                for i in 0..h {
                    let y = (origin[1] + i * step + step / 2).min(doc.height - 1);
                    if step == 1 {
                        let start = pixels.len();
                        pixels.resize(start + w as usize, [0; 4]);
                        sample_span(&lower, origin[0], y, false, &mut pixels[start..]);
                    } else {
                        for j in 0..w {
                            let x = (origin[0] + j * step + step / 2).min(doc.width - 1);
                            pixels.push(sample(&lower, x, y, false));
                        }
                    }
                }
                pixels
            }
        };
        let ink = if spec.tool == Tool::Brush {
            1 + spec.brush.ink_mode().index()
        } else {
            0
        };
        // Bits 0..7 are layer flags, 8..15 the ink operation. Store the
        // inverse pigment gain in the spare top word. Zero keeps the old
        // full-strength path, including all normal toolbar modes.
        let inverse = if spec.tool == Tool::Brush {
            ((1. - spec.brush.pigment_strength()) * 65535.).round() as u32
        } else { 0 };
        let bits = (inverse << 16) | (ink << 8)
            | u32::from(layer.alpha_lock)
            | (u32::from(spec.brush.sample_lower) << 1)
            | (u32::from(!below.is_empty()) << 2);
        let fallback = 190. / 255.;
        let [r, g, b, a] = doc.paper.unwrap_or([0; 4]).map(|v| f32::from(v) / 65535.);
        let rgb = [r, g, b].map(|v| v * a + fallback * (1. - a));
        Some(Self {
            mode,
            bits,
            crop: [origin[0], origin[1], w, h],
            stride: step,
            base: [rgb[0], rgb[1], rgb[2], gain],
            active,
            origin:Vec::new(),
            below,
        })
    }

    pub(super) fn anchor(&mut self, doc:&Document, origin:&Tiles) {
        // An empty pre-stroke plane is implicit. An unchanged plane can
        // share the existing GPU binding with the confirmed pixels.
        self.bits |= 8;
        if origin.is_empty() {
            self.bits |= 16;
        } else if origin.same(&doc.active_layer().pixels) {
            self.bits |= 32;
        } else {
            let [x,y,w,h]=self.crop;
            self.origin=read_rows([x,y],[w,h],self.stride,doc,origin);
        }
    }
    pub fn copy_rect(&self, mark: &Instance, step: f32) -> [u32; 4] {
        let [x, y, w, h] = self.crop;
        let r = mark.main.extent(step);
        let offset = |value: f32, origin: u32| (value - origin as f32) / self.stride as f32;
        let left = (offset(r.left(), x).floor() as u32).min(w);
        let top = (offset(r.top(), y).floor() as u32).min(h);
        let right = (offset(r.right(), x).ceil() as u32).min(w);
        let bottom = (offset(r.bottom(), y).ceil() as u32).min(h);
        [
            left,
            top,
            right.saturating_sub(left),
            bottom.saturating_sub(top),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mousedraw_canvas::{Brush, Depth, InkPoint, Layer};
    use mousedraw_ink::PreviewSampler;

    #[test]
    fn hidden_edit_mask_or_selection_never_gets_a_second_unmasked_overlay(){
        let mut doc=Document::new(64,64,Depth::Sixteen).unwrap();
        let spec=StrokeSpec{tool:Tool::Brush,brush:Brush::default(),color:[1200,4800,910,65535],seed:1};
        let corners=[pos2(0.,0.),pos2(64.,0.),pos2(64.,64.),pos2(0.,64.)];
        let mut sampler=PreviewSampler::new(spec.brush.clone(),spec.tool,spec.color,spec.seed,doc.dimensions());
        let mut points=Vec::new();
        sampler.push_into(InkPoint::new(31.5,31.5,1.,2000),&mut points);
        let count=|doc:&Document|{
            let ctx=egui::Context::default();
            let output=ctx.run(egui::RawInput{
                screen_rect:Some(Rect::from_min_max(corners[0],corners[2])),..Default::default()
            },|ctx|{
                let painter=ctx.layer_painter(egui::LayerId::background());
                super::super::paint_dabs(&painter,&spec,doc,corners,&[],&points,&[]);
                paint_liquid(&painter,&spec,doc,corners,&[],&points,&[]);
                paint_liquid_with_baseline(&painter,&spec,doc,corners,&[],&points,&[],&doc.active_layer().pixels);
            });
            output.shapes.iter().filter(|s|matches!(&s.shape,egui::Shape::Callback(_))).count()
        };
        assert_eq!(count(&doc),3);
        doc.selection=Some(mousedraw_canvas::Selection::rectangle(doc.dimensions(),[0,0],[8,8]));
        assert_eq!(count(&doc),0);
        doc.selection=None;
        doc.active_mut().mask=Some(Tiles::default());
        doc.active_mut().mask_enabled=false;
        doc.edit_mask=true;
        assert_eq!(count(&doc),0);
        doc.edit_mask=false;
        assert_eq!(count(&doc),3);
    }

    #[test]
    fn a_single_lower_layer_keeps_vector_coverage_and_dissolve_at_each_texel() {
        use mousedraw_canvas::{Selection,vector_mask};
        for depth in [Depth::Eight,Depth::Sixteen] {
            let mut doc=Document::new(145,39,depth).unwrap();
            for y in 0..39 {
                for x in 0..145 {
                    doc.active_mut().pixels.row_mut(x,y,145)[0]=[371,57003,8201,33349];
                }
            }
            doc.layers.push(Layer::empty(2,"top"));
            doc.active=2;
            let spec=StrokeSpec{
                brush:Brush{size:30.,hardness:1.,pressure_size:false,..Default::default()},
                color:[0;4],seed:3,tool:Tool::Eraser,
            };
            let mut marks=vec![];
            PreviewSampler::new(spec.brush.clone(),spec.tool,spec.color,3,doc.dimensions())
                .push_into(InkPoint::new(127.5,20.5,1.,10),&mut marks);
            let corners=[pos2(0.,0.),pos2(145.,0.),pos2(145.,39.),pos2(0.,39.)];
            for blend in [Blend::Normal,Blend::Dissolve] {
                doc.layers[0].blend=blend;
                let mut vector=Selection::rectangle(doc.dimensions(),[128,0],[145,39]);
                vector.row_mut(127,20)[0]=20193;
                vector_mask::set(&mut doc,1,(blend==Blend::Normal).then_some(&vector)).unwrap();
                assert!(supports_backdrop(&doc));
                let feedback=Feedback::build_inner(&spec,&doc,corners,Rect::EVERYTHING,
                    1.,&[],&marks,&[],Grid::Layer).unwrap();
                let source=feedback.substrate.unwrap();
                let lower=doc.below(doc.active);
                let [left,top,w,h]=source.crop;
                assert!(left<127 && left+w>128);
                assert_eq!(source.stride,1);
                assert_eq!(source.below.len(),(w*h) as usize);
                for y in 0..h {for x in 0..w {
                    let actual=source.below[(y*w+x) as usize];
                    assert_eq!(actual,sample(&lower,left+x,top+y,false));
                }}
            }
        }
    }

    #[test]
    fn confirmed_eraser_or_smudge_must_not_bridge_a_discontinuity(){
        let doc=Document::new(160,64,Depth::Sixteen).unwrap();
        let mut spec=StrokeSpec{tool:Tool::Eraser,color:[65535;4],seed:7,
            brush:Brush{size:8.,hardness:1.,pressure_size:false,..Default::default()}};
        let corners=[pos2(0.,0.),pos2(160.,0.),pos2(160.,64.),pos2(0.,64.)];
        let mut marks=Vec::new();
        let mut preview=PreviewSampler::new(spec.brush.clone(),spec.tool,spec.color,7,doc.dimensions());
        preview.push_into(InkPoint::new(10.,10.,1.,2000),&mut marks);
        preview.start_segment();
        preview.push_into(InkPoint::new(130.,40.,1.,4000),&mut marks);
        let stroke=Feedback::build_inner(&spec,&doc,corners,Rect::EVERYTHING,1.,
            &marks[..1],&marks[1..],&[],Grid::Layer).unwrap();
        assert_eq!(stroke.batch.instances.len(),1);
        assert_eq!(stroke.batch.instances[0].drag[2],0.);
        spec.tool=Tool::Smudge;
        assert!(Feedback::build_inner(&spec,&doc,corners,Rect::EVERYTHING,1.,
            &marks[..1],&marks[1..],&[],Grid::Layer).is_none());
    }

    #[test]
    fn dense_smudges_retain_a_complete_prefix_of_pickups() {
        let doc = Document::new(128, 96, Depth::Sixteen).unwrap();
        let spec = StrokeSpec {
            tool: Tool::Smudge,
            brush: Brush {
                size: 32.,
                spacing: 1. / 32.,
                pressure_size: false,
                ..Brush::studio_default(Tool::Smudge)
            },
            color: [0; 4],
            seed: 1,
        };
        let mut line = PreviewSampler::new(spec.brush.clone(), spec.tool, spec.color, 1, doc.dimensions());
        let mut dabs = Vec::new();
        for i in 0..100 {
            let x = if i % 2 == 0 { 32.5 } else { 35.5 };
            line.push_into(InkPoint::new(x, 36.5, 1., 8000 * i), &mut dabs);
        }
        let feedback = Feedback::build_inner(
            &spec,
            &doc,
            [pos2(0., 0.), pos2(128., 0.), pos2(128., 96.), pos2(0., 96.)],
            Rect::EVERYTHING,
            1.,
            &dabs[..1],
            &dabs[1..],
            &[],
            Grid::Layer,
        ).unwrap();
        assert_eq!(feedback.batch.instances.len(), MAX_DRAGS);
        assert_eq!(feedback.batch.discs.len(), 1 + 3 * MAX_DRAGS);
        assert_eq!(feedback.batch.instances[0].options, [7., 0., 4., 0.]);
        assert_eq!(feedback.batch.instances[0].drag[0], -3.);
        assert_eq!(feedback.batch.instances[1].options, [7., 4., 3., 0.]);
        assert_eq!(feedback.batch.instances[1].drag[0], 3.);
        assert_eq!(doc.stored_tiles(), 0);
    }

    #[test]
    fn deposits_keep_document_centres_and_a_projection_halo_at_five_percent() {
        let doc = Document::new(4000, 4000, Depth::Sixteen).unwrap();
        let spec = StrokeSpec {
            tool:Tool::Brush, color:[65535;4], seed:2,
            brush: Brush { size: 3., pressure_size:false, ..Brush::studio_default(Tool::Brush) },
        };
        let mut dabs=Vec::new();
        PreviewSampler::new(spec.brush.clone(),spec.tool,spec.color,2,doc.dimensions())
            .push_into(InkPoint::new(127.25,128.75,1.,0),&mut dabs);
        for corners in [
            [pos2(0.,0.),pos2(200.,0.),pos2(200.,200.),pos2(0.,200.)],
            [pos2(0.,0.),pos2(0.,200.),pos2(200.,200.),pos2(200.,0.)]
        ] {
            let f=Feedback::build_inner(&spec,&doc,corners,Rect::EVERYTHING,1.,&[],&dabs,&[],Grid::Layer).unwrap();
            assert_eq!(f.map.block,16);
            assert_eq!(f.batch.instances[0].main.size, [127.25,128.75,1.5,1.5]);
            let src=f.substrate.unwrap();
            let [x,y,w,h]=src.crop;
            assert_eq!(src.stride,1);
            assert!(x<=96 && y<=96 && x+w>=160 && y+h>=160);
            assert!(src.active.len()<=MAX_PIXELS as usize);
        }
        assert_eq!(doc.stored_tiles(),0);
    }

    #[test]
    fn substrate_rows_are_exact_across_tile_boundaries() {
        let mut doc = Document::new(65536, 65536, Depth::Sixteen).unwrap();
        for x in 125..133 {
            doc.active_mut().pixels.row_mut(x, 127, 65536)[0] = [x as u16, 0, 0, 65535];
        }
        let got = read_rows([125, 127], [8, 2], 1, &doc, &doc.active_layer().pixels);
        assert_eq!(got.len(), 16);
        assert_eq!(got[2], [127, 0, 0, 65535]);
        assert_eq!(got[3], [128, 0, 0, 65535]);
        assert!(got[8..].iter().all(|p| *p == [0; 4]));
        assert_eq!(doc.stored_tiles(), 2);
    }

    #[test]
    fn wide_eraser_and_dense_drag_have_independent_cost_limits() {
        let mut doc = Document::new(65536, 65536, Depth::Sixteen).unwrap();
        doc.layers.push(Layer::empty(2, "active"));
        doc.active = 2;
        let corners = [
            pos2(0., 0.),
            pos2(1024., 0.),
            pos2(1024., 1024.),
            pos2(0., 1024.),
        ];
        let mut spec = StrokeSpec {
            brush: Brush {
                size: 4096.,
                hardness: 1.,
                sample_lower: true,
                ..Default::default()
            },
            tool: Tool::Eraser,
            color: [0; 4],
            seed: 7,
        };
        let mut marks = Vec::new();
        PreviewSampler::new(
            spec.brush.clone(),
            spec.tool,
            spec.color,
            spec.seed,
            doc.dimensions(),
        )
        .push_into(InkPoint::new(500., 500., 1., 1000), &mut marks);
        let a = marks[0];
        let b = Dab {
            x: 65000.,
            y: 65000.,
            ..a
        };
        let feedback = Feedback::build_inner(
            &spec,
            &doc,
            corners,
            Rect::EVERYTHING,
            1.,
            &[],
            &[a, b],
            &[],
            Grid::Layer,
        )
        .unwrap();
        let src = feedback.substrate.unwrap();
        assert!(src.active.len() <= MAX_PIXELS as usize);
        assert!(src.stride > 1);
        assert!(src.crop[2] <= MAX_SIDE && src.crop[3] <= MAX_SIDE);
        assert_eq!(src.mode, CONTINUOUS);
        spec.tool = Tool::Smudge;
        let dabs: Vec<_> = (1..=4000)
            .map(|i| Dab {
                x: 500. + i as f32,
                ..a
            })
            .collect();
        let stroke = Feedback::build_inner(
            &spec,
            &doc,
            corners,
            Rect::EVERYTHING,
            1.,
            &[a],
            &dabs,
            &[b],
            Grid::Layer,
        )
        .unwrap();
        assert!(stroke.batch.instances.len() <= MAX_DRAGS);
        assert_eq!(stroke.batch.instances.last().unwrap().main.size[0], b.x);
        assert_eq!(doc.stored_tiles(), 0);
    }
}
