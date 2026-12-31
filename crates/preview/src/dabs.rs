//! Preview the same impressions as the high precision pen. The layer is
//! immutable here, including for paper grain, pressure curves and prediction.
mod gpu;
mod planes;
mod surface;

use bytemuck::{Pod, Zeroable};
use egui::{Painter, Pos2, Rect, Vec2, vec2};
use mousedraw_canvas::{Document, StrokeSpec, Tiles, Tool};
use mousedraw_ink::{Brush, Dab, DabShape, Texture};
use planes::{Material, MaterialId, Plane};
use std::{collections::HashMap, ops::Range, sync::atomic::AtomicUsize};

pub(crate) use gpu::{install, trim};
pub use gpu::set_material_budget;
pub use surface::{paint_liquid, paint_liquid_with_baseline, supports_backdrop};

/// Display a single dry brush stroke from the document-space values emitted
/// by [mousedraw_ink::PreviewSampler]. Pass the visible prefix, unconfirmed
/// impressions and prediction as **disjoint** slices, each in stroke order.
/// A bounded prediction fades toward its end and never changes brush state.
///
/// Corners correspond to document (0,0), (w,0), (w,h) and (0,h), in egui
/// points. The caller chooses when the active layer permits an overlay
/// (normal, visible, on top, no masks, no alpha lock). Layer opacity and
/// fill are applied here. Wet pickup, smudge and erase require the substrate.
pub fn paint_dabs(
    painter: &Painter,
    spec: &StrokeSpec,
    doc: &Document,
    corners: [Pos2; 4],
    confirmed: &[Dab],
    pending: &[Dab],
    predicted: &[Dab],
) {
    if doc.edit_mask || doc.selection.is_some() || (pending.is_empty() && predicted.is_empty()) {
        return;
    }
    if spec.tool == Tool::Brush && spec.brush.ink_mode() != spec.brush.paint_mode {
        return paint_liquid(painter,spec,doc,corners,confirmed,pending,predicted);
    }
    let Some(stroke) = Feedback::build(
        spec,
        doc,
        corners,
        painter.clip_rect(),
        painter.ctx().pixels_per_point(),
        confirmed,
        pending,
        predicted,
    ) else {
        return;
    };
    painter.add(egui_wgpu::Callback::new_paint_callback(stroke.area, stroke));
}

// Each participant gets a crop of the unconfirmed region. Confirmed marks
// cannot enlarge the target, even if the stroke crossed the whole canvas.
#[derive(Clone, Copy)]
enum Grid<'a> {
    Screen,
    Layer,
    Stroke(&'a Tiles),
}

struct Feedback {
    #[cfg(feature="diagnostics")]
    evidence:Option<crate::diagnostics::Mark>,
    substrate: Option<surface::Backdrop>,
    area: Rect,
    map: Mapping,
    cap: f32,
    dynamic: bool,
    grain: f32,
    seed: u32,
    dual: f32,
    dual_mode: u32,
    paper: [f32; 4],
    contact_flags:u32,
    batch: Batch,
    split: u32,
    slot: AtomicUsize,
}

#[derive(Clone, Copy)]
struct Mapping {
    origin: Pos2,
    x: Vec2,
    y: Vec2,
    size: Vec2,
    step: f32,
    // Document pixels per cell in the actual projection, before bilinear filtering.
    block: u32,
}

impl Mapping {
    fn new(corners: [Pos2; 4], doc: &Document, ppp: f32) -> Option<Self> {
        if !ppp.is_finite() || ppp <= 0. || corners.iter().any(|p| !p.is_finite()) {
            return None;
        }
        let size = vec2(doc.width as f32, doc.height as f32);
        let origin = corners[0];
        let x = (corners[1] - origin) / size.x;
        let y = (corners[3] - origin) / size.y;
        let scale = x.length().max(y.length()) * ppp;
        let det = x.x * y.y - x.y * y.x;
        if !scale.is_finite() || scale <= 0. || !det.is_finite() || det == 0. {
            return None;
        }
        Some(Self {
            origin,
            x,
            y,
            size,
            step: scale.recip().max(1.),
            block: 1 << (-scale.log2()).floor().clamp(0., 7.) as u32,
        })
    }

    fn bounds(&self, head: &Head) -> Rect {
        let [x, y, rx, ry] = head.size;
        let [cos, sin, _, _] = head.style;
        let u = (self.x * cos + self.y * sin) * (rx + self.step);
        let v = (self.y * cos - self.x * sin) * (ry + self.step);
        let r = vec2(u.x.abs() + v.x.abs(), u.y.abs() + v.y.abs());
        let center = self.origin + self.x * x + self.y * y;
        Rect::from_min_max(center - r, center + r)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Head {
    size: [f32; 4],
    style: [f32; 4],
}

impl Head {
    fn new(dab: &Dab, tip: Option<&Texture>, step: f32) -> (Self, f32) {
        let mut x = dab.x;
        let mut y = dab.y;
        let mut rx = dab.radius;
        let mut ry = rx * dab.ratio;
        // A generated profile changes the Pixel head's density but not
        // its snap grid. An authored bitmap still uses its own orientation.
        let (sin, cos) = if dab.shape == DabShape::Pixel && tip.is_none_or(Texture::is_generated) {
            rx = (2. * rx).round().max(1.) * 0.5;
            ry = (2. * ry).round().max(1.) * 0.5;
            x = (x - rx).round() + rx;
            y = (y - ry).round() + ry;
            (0., 1.)
        } else {
            dab.angle.sin_cos()
        };
        let mut hardness = dab.hardness.clamp(0., 1.);
        let code = if let Some(image) = tip {
            let width = image.width() as f32;
            let height = image.height() as f32;
            let span = width.max(height);
            rx *= width / span;
            ry *= height / span;
            // Sampled tips always have a hard rectangular boundary. The
            // same lane can carry their two mirror flags without changing
            // the instance stride or allocating mirrored texture copies.
            hardness = 1. + f32::from(u8::from(dab.mirror[0]))
                + 2. * f32::from(u8::from(dab.mirror[1]));
            if image.rgb().is_some() { 5. } else { 4. }
        } else {
            match dab.shape {
                DabShape::Round => 0.,
                DabShape::Rectangle => 1.,
                DabShape::Diamond => 2.,
                // Procedural heads use the image branch above. The caller
                // rejects cache misses before a draw batch is built.
                DabShape::Procedural => 4.,
                DabShape::Pixel => 3.,
            }
        };
        // A sub-pixel head needs a minimum reconstruction area. Conserve
        // its integral when that area grows at low document magnification.
        let width = rx.max(0.5 * step);
        let height = ry.max(0.5 * step);
        let gain = (rx / width) * (ry / height);
        (
            Self {
                size: [x, y, width, height],
                style: [cos, sin, hardness, gain],
            },
            code,
        )
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    main: Head,
    second: Head,
    ink: [f32; 4],
    options: [f32; 4],
    drag: [f32; 4],
}

struct Run {
    material: usize,
    range: Range<u32>,
}

#[derive(Default)]
struct Batch {
    instances: Vec<Instance>,
    /// Center, radius and hardness for grouped soft smudges. The document
    /// worker and this transient overlay share the same pickup boundaries.
    discs: Vec<[f32; 4]>,
    materials: Vec<Material>,
    ids: HashMap<MaterialId, usize>,
    runs: Vec<Run>,
}

impl Batch {
    fn push(&mut self, instance: Instance, material: Material) {
        let key = material.id();
        let i = *self.ids.entry(key).or_insert_with(|| {
            self.materials.push(material);
            self.materials.len() - 1
        });
        let start = self.instances.len() as u32;
        self.instances.push(instance);
        if let Some(last) = self.runs.last_mut()
            && last.material == i
        {
            last.range.end += 1;
        } else {
            self.runs.push(Run {
                material: i,
                range: start..start + 1,
            });
        }
    }
}

struct Prepare<'a> {
    tool: Tool,
    brush: &'a Brush,
    map: Mapping,
    paper: Option<Plane>,
    visible: Rect,
    margin: f32,
    sample_step: f32,
}

impl Prepare<'_> {
    fn add(&self, batch: &mut Batch, d: &Dab, fade: f32) -> Option<Rect> {
        if ![
            d.x, d.y, d.radius, d.ratio, d.angle, d.hardness, d.texture, d.depth, d.opacity, d.ceiling,
        ]
        .iter()
        .all(|v| v.is_finite())
            || d.radius <= 0.
            || d.ratio <= 0.
            || d.opacity <= 0.
            || self.tool == Tool::Brush && d.color[3] == 0
        {
            return None;
        }
        let brush = self.brush;
        let image = brush.tip_at(d.tip_index);
        if d.shape == DabShape::Procedural && image.is_none() {
            return None;
        }
        let (main, kind) = Head::new(d, image, self.sample_step);
        let bounds = self
            .map
            .bounds(&main)
            .expand(self.margin)
            .intersect(self.visible);
        if !bounds.is_positive() || !bounds.is_finite() {
            return None;
        }

        let scale = |tex: &Texture, radius: f32| {
            (2. * radius) / (tex.width().max(tex.height()) as f32 * self.map.step)
        };
        let (second, mode, alternate) =
            if let Some(head) = brush.dual.as_ref().filter(|v| v.strength > 0.) {
                let (s, c) = d.angle.sin_cos();
                let width = d.radius * 2.;
                let other = Dab {
                    mirror: [false; 2],
                    shape: head.shape.contact_shape(),
                    x: d.x + width * (head.offset_x * c - head.offset_y * s),
                    y: d.y + width * (head.offset_x * s + head.offset_y * c),
                    radius: d.radius * head.scale,
                    ratio: head.ratio,
                    angle: d.angle + head.angle,
                    hardness: head.hardness,
                    ..*d
                };
                let (second, shape) = Head::new(&other, head.tip.as_ref(), self.sample_step);
                (
                    second,
                    shape,
                    head.tip
                        .as_ref()
                        .map(|tex| Plane::new(tex, scale(tex, other.radius))),
                )
            } else {
                (main, 0., None)
            };
        let count = brush.sequence.as_ref().map_or(1, |seq| seq.tips.len());
        let main_image = image.map(|tex| Plane::primary(tex, scale(tex, d.radius), count));
        let material = Material([main_image, alternate, self.paper.clone()]);
        let [r, g, b, _] = d.color.map(|v| f32::from(v) / 65535.);
        let flow = (d.opacity / brush.opacity).clamp(0., 1.) * fade;
        let strength = if self.paper.is_some() {
            d.texture.clamp(0., 1.)
        } else {
            0.
        };
        batch.push(
            Instance {
                main,
                second,
                ink: [r, g, b, flow],
                options: [kind, mode, d.depth.clamp(0., 1.), strength],
                // Non-smudge impressions use this lane for the independent
                // opacity ceiling. A zero ceiling can still add flow.
                drag: [d.ceiling.clamp(0., 1.), 0., 0., 0.],
            },
            material,
        );
        Some(bounds)
    }
}

impl Feedback {
    #[allow(clippy::too_many_arguments)]
    fn build(
        spec: &StrokeSpec,
        doc: &Document,
        corners: [Pos2; 4],
        clip: Rect,
        ppp: f32,
        confirmed: &[Dab],
        pending: &[Dab],
        predicted: &[Dab],
    ) -> Option<Self> {
        if spec.tool != Tool::Brush {
            return None;
        }
        Self::build_inner(
            spec, doc, corners, clip, ppp, confirmed, pending, predicted, Grid::Screen,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_inner(
        spec: &StrokeSpec,
        doc: &Document,
        corners: [Pos2; 4],
        clip: Rect,
        ppp: f32,
        confirmed: &[Dab],
        pending: &[Dab],
        predicted: &[Dab],
        grid: Grid<'_>,
    ) -> Option<Self> {
        let liquid = !matches!(grid, Grid::Screen);
        let brush = &spec.brush;
        if brush.path_geometry(spec.tool) || brush.moving_paper()
            || brush.independent_dual() || brush.has_deposition(spec.tool) || brush.tilted_paper() {
            return None;
        }
        // A cold program belongs to the worker. Do not substitute a round
        // impression or generate a texture on the foreground thread.
        let mut cached;
        let head = brush.has_procedural() || brush.has_head_profile();
        let sheet = brush.prepared_paper_required();
        let brush = if head || sheet {
            cached = brush.clone();
            if (sheet && !cached.attach_fixed_recipe()) || (head && !cached.attach_prepared()) {
                return None;
            }
            &cached
        } else {
            brush
        };
        let layer = doc.active_layer();
        let layer_gain =
            (f32::from(layer.opacity) / 65535.) * (f32::from(layer.fill_opacity) / 65535.);
        let mut cap = brush.opacity.clamp(0., 1.);
        if spec.tool == Tool::Brush {
            cap *= f32::from(spec.color[3]) / 65535.;
        }
        if !liquid {
            cap *= layer_gain;
        }
        if !layer.visible || cap <= 0. || !cap.is_finite() || layer_gain <= 0. {
            return None;
        }
        let map = Mapping::new(corners, doc, ppp)?;
        // A changed texel contributes to both neighbours, also for a
        // fractional pose at 200% or a rotated, reduced projection.
        let margin = 1. / ppp + if liquid {
            0.5 * map.block as f32 * (map.x.length() + map.y.length())
        } else { 0. };
        let visible = clip.intersect(Rect::from_points(&corners).expand(margin));
        if !visible.is_positive() {
            return None;
        }
        let source = brush
            .texture
            .as_ref()
            .filter(|_| brush.texture_strength > 0.);
        let (paper,scale)=source.map_or(([0.;4],1.),|tex|brush.paper_projection(tex));
        let fine=match brush.contact {
            mousedraw_ink::Contact::Standard=>false,
            mousedraw_ink::Contact::Fine=>true,
            mousedraw_ink::Contact::Legacy=>doc.depth==mousedraw_canvas::Depth::Sixteen &&
                brush.sampling!=mousedraw_ink::Sampling::Classic,
        };
        // Low bit selects analytic soft contacts. The other bits encode the
        // optional material depth plus one, reserving zero for normal texture.
        let material=brush.paper.filter(|_|source.is_some())
            .map_or(0,|p|1+(p.depth.clamp(0.,1.)*65535.).round() as u32);
        let contact_flags=(material<<1)|u32::from(fine);
        let mut prepare = Prepare {
            tool: spec.tool,
            brush,
            map,
            paper: source.map(|tex| Plane::new(tex, scale / map.step)),
            visible,
            margin,
            sample_step: if liquid { 1. } else { map.step },
        };
        let mut area = Rect::NOTHING;
        let mut batch = Batch::default();
        let continuous = liquid && brush.continuous(spec.tool);
        let dynamic = spec.tool != Tool::Smudge && brush.dynamic_ceiling();
        if spec.tool == Tool::Smudge {
            area = prepare.smear(&mut batch, confirmed, pending, predicted)?;
        } else if continuous {
            area = prepare.contour(&mut batch, confirmed.last(), pending, predicted);
        } else {
            for d in pending {
                if let Some(bounds) = prepare.add(&mut batch, d, 1.) {
                    area = area.union(bounds);
                }
            }
            for (i, d) in predicted.iter().enumerate() {
                if let Some(bounds) = prepare.add(&mut batch, d, fade(i, predicted.len())) {
                    area = area.union(bounds);
                }
            }
        }
        let split = batch.instances.len() as u32;
        if split == 0 {
            return None;
        }
        // A swept pen increases coverage monotonically relative to the
        // pre-stroke layer. This works even if it crosses a much older part
        // of the same stroke after the sampler has pruned its point cache.
        let anchored = continuous && matches!(grid, Grid::Stroke(_))
            && (spec.tool == Tool::Eraser || brush.ink_mode() == Default::default());
        let substrate = if liquid {
            let mut source=surface::Backdrop::capture(
                doc, spec, map, area, &batch, layer_gain, continuous,
            )?;
            if anchored && let Grid::Stroke(origin)=grid {
                source.anchor(doc,origin);
            }
            Some(source)
        } else {
            None
        };
        if anchored {
            // Only the immediately preceding point was needed for the join.
        } else if continuous && !confirmed.is_empty() {
            prepare.visible = area;
            prepare.contour(&mut batch, None, confirmed, &[]);
        } else if (dynamic || cap < 1. || brush.ink_mode().index() != 0) && spec.tool != Tool::Smudge {
            prepare.visible = area;
            for d in confirmed {
                // Reject distant confirmed history before trigonometry or
                // looking up a sequence image. Inverse mapping isn't needed.
                let center = map.origin + map.x * d.x + map.y * d.y;
                let extent = (2. * d.radius + 4. * map.step) * (map.x.length() + map.y.length());
                if area.expand(extent).contains(center) {
                    prepare.add(&mut batch, d, 1.);
                }
            }
        }
        Some(Self {
            area,
            map,
            cap,
            dynamic,
            substrate,
            grain: brush.grain.clamp(0., 1.),
            seed: spec.seed as u32 ^ (spec.seed >> 32) as u32,
            dual: brush.dual.as_ref().map_or(0., |v| v.strength.clamp(0., 1.)),
            dual_mode: brush.dual.as_ref().map_or(0, |v| v.mode as u32),
            paper,
            contact_flags,
            batch,
            split,
            #[cfg(feature="diagnostics")]
            evidence:crate::diagnostics::capture(),
            slot: AtomicUsize::new(usize::MAX),
        })
    }
}

fn fade(i: usize, count: usize) -> f32 {
    let t = (i + 1) as f32 / count as f32;
    1. - 0.85 * t * t * (3. - 2. * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;
    use mousedraw_canvas::{Depth, InkPoint};
    use mousedraw_ink::PreviewSampler;

    fn fixture() -> (StrokeSpec, Document, [Pos2; 4], Dab) {
        let doc = Document::new(128, 96, Depth::Sixteen).unwrap();
        let spec = StrokeSpec {
            brush: Brush {
                size: 8.,
                opacity: 0.5,
                ..Default::default()
            },
            tool: Tool::Brush,
            color: [65535, 0, 0, 65535],
            seed: 42,
        };
        let mut dabs = Vec::new();
        PreviewSampler::new(
            spec.brush.clone(),
            spec.tool,
            spec.color,
            spec.seed,
            doc.dimensions(),
        )
        .push_into(InkPoint::new(48.5, 36.5, 1., 500), &mut dabs);
        let corners = [pos2(128., 0.), pos2(0., 0.), pos2(0., 96.), pos2(128., 96.)];
        (spec, doc, corners, dabs[0])
    }

    #[test]
    fn prepared_fixed_sheet_reuses_the_worker_texture_and_never_guesses_a_cold_recipe() {
        let (mut spec, doc, corners, dab) = fixture();
        spec.brush.texture = Texture::new(3, 1, vec![0, 39234, 65535]);
        spec.brush.controls.paper_recipe = Some(mousedraw_ink::PaperRecipe {
            brightness: -0.21, contrast: 0.13, ..Default::default()
        });
        spec.brush.texture_strength = 0.7;
        let dab = Dab { texture: 0.7, ..dab };
        let draw = |s: &StrokeSpec| Feedback::build(s, &doc, corners, Rect::EVERYTHING, 1., &[], &[dab], &[]);
        assert!(draw(&spec).is_none());
        spec.brush.clone().warm_materials(|| true);
        let mut hot = spec.clone();
        assert!(hot.brush.attach_fixed_recipe());
        let ready = draw(&spec).unwrap();
        assert_eq!(ready.paper, hot.brush.paper_projection(hot.brush.texture.as_ref().unwrap()).0);
        assert_eq!(spec.brush.texture.as_ref().unwrap().width(), 3);
        let r = spec.brush.controls.paper_recipe.as_mut().unwrap();
        r.after_stroke = true;
        assert!(draw(&spec).is_none());
        let r = spec.brush.controls.paper_recipe.as_mut().unwrap();
        r.after_stroke = false;
        r.brightness += 0.01;
        assert!(draw(&spec).is_none());
    }

    #[test]
    fn deposition_cannot_be_approximated_with_a_plain_preview_prefix() {
        let (mut spec, doc, corners, dab) = fixture();
        let draw = |s: &StrokeSpec| Feedback::build(s, &doc, corners, Rect::EVERYTHING, 1., &[], &[dab], &[]);
        assert!(draw(&spec).is_some());
        spec.brush.controls.deposition = Some(mousedraw_ink::Deposition { adhesion: 0.57, glaze: 1. });
        assert!(draw(&spec).is_none());
        spec.brush.controls.deposition = None;
        spec.brush.controls.wet_edges = Some(mousedraw_ink::WetEdges { strength: 0.59, width: 0.12 });
        assert!(spec.brush.has_wet_edges(spec.tool));
        assert!(draw(&spec).is_none());
        spec.brush.controls.wet_edges = None;
        spec.brush.controls.paper_recipe = Some(mousedraw_ink::PaperRecipe {
            source: Some(mousedraw_ink::PaperKind::Fibre), ..Default::default()
        });
        spec.brush.texture_strength = 0.67;
        assert!(draw(&spec).is_none());
        spec.brush.controls.paper_recipe = Some(mousedraw_ink::PaperRecipe {
            source: Some(mousedraw_ink::PaperKind::TipNoise), noise: 0.8, ..Default::default()
        });
        assert!(spec.brush.tip_grain() && draw(&spec).is_none());
        spec.brush.controls.paper_recipe = None;
        spec.brush.tilt = true;
        spec.brush.paper = Some(Default::default());
        spec.brush.texture = Texture::new(1,1,vec![65535]);
        spec.brush.texture_strength = 1.;
        spec.brush.controls.paper_gradation = Some(0.37);
        assert!(spec.brush.tilted_paper());
        assert!(draw(&spec).is_none());
    }

    #[test]
    fn crop_ignores_distant_history_and_fades_only_prediction() {
        let (spec, doc, corners, d) = fixture();
        let other = Dab { x: 110., ..d };
        let stroke = Feedback::build(
            &spec,
            &doc,
            corners,
            Rect::EVERYTHING,
            1.,
            &[other, d],
            &[d],
            &[d, d],
        )
        .unwrap();
        assert_eq!(stroke.batch.instances.len(), 4);
        assert_eq!(stroke.split, 3);
        assert!(stroke.area.contains(pos2(79.5, 36.5)));
        assert!(stroke.area.width() < 15.);
        assert_eq!(stroke.batch.instances[0].ink[3], 1.);
        assert!(stroke.batch.instances[1].ink[3] > stroke.batch.instances[2].ink[3]);
        assert_eq!(stroke.batch.instances[3].ink[3], 1.);
        assert_eq!(stroke.batch.runs.len(), 1);
        assert!(
            Feedback::build(&spec, &doc, corners, Rect::EVERYTHING, 1., &[d], &[], &[]).is_none()
        );
    }

    #[test]
    fn pixel_heads_snap_to_document_edges_before_view_rotation() {
        let (_, _, _, d) = fixture();
        let pixel = Dab {
            radius: 2.61,
            ratio: 0.75,
            shape: DabShape::Pixel,
            angle: 1.2,
            ..d
        };
        let (head, shape) = Head::new(&pixel, None, 1.);
        assert_eq!(shape, 3.);
        let [x, y, rx, ry] = head.size;
        assert_eq!([(x - rx).fract(), (y - ry).fract()], [0., 0.]);
        assert_eq!(head.style[0..2], [1., 0.]);
        let mut brush = Brush {
            shape: mousedraw_ink::TipShape::Pixel,
            size: 5.22,
            ..Default::default()
        };
        brush.controls.head_profile = mousedraw_ink::Curve(vec![[0., 0.], [1., 0.5]]);
        brush.prepare_procedural();
        let (mapped, code) = Head::new(&pixel, brush.tip.as_ref(), 1.);
        assert_eq!(code, 4.);
        assert_eq!(mapped.size, head.size);
        assert_eq!(mapped.style[0..2], [1., 0.]);
        let authored = Texture::new(1, 1, vec![32768]).unwrap();
        let (sampled, _) = Head::new(&pixel, Some(&authored), 1.);
        assert_eq!(sampled.size, [pixel.x, pixel.y, pixel.radius, pixel.radius * pixel.ratio]);
        assert_ne!(sampled.style[0..2], [1., 0.]);
    }
}
