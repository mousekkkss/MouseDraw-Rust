//! One asynchronous, bounded display atlas per secondary pane. Camera changes
//! move the existing mesh immediately. Re-sample only when the visible tile
//! range or mip changes; never consume the painting editor's change set.
use super::*;
use crate::display::{pixels, view_lod, in_proof, same_lut};
use mousedraw_composite_gpu::Lut;
use egui::{ColorImage, Mesh, Shape, TextureHandle, TextureOptions, epaint::Vertex};
use mousedraw_canvas::{Document, EDGE, rgba8};
use mousedraw_workset::{Context as Work, Priority, Scheduler, Ticket};

const MIB: usize = 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Patch {
    pub key: u64,
    pub revision: u64,
    pub size: [u32; 2],
    pub bounds: [u32; 4],
    pub level: u32,
}
impl Patch {
    pub(super) fn plan(
        view: &View,
        key: u64,
        revision: u64,
        ppp: f32,
        limit: usize,
        max_side: usize,
    ) -> Option<Self> {
        if !view.rect.is_positive() || !view.rect.is_finite() || !view.size.is_finite() {
            return None;
        }
        let screen = [
            view.rect.left_top(),
            view.rect.right_top(),
            view.rect.right_bottom(),
            view.rect.left_bottom(),
        ];
        let window = Rect::from_points(&screen.map(|p| view.document(p)))
            .intersect(Rect::from_min_size(Pos2::ZERO, view.size));
        if !window.is_positive() {
            return None;
        }
        let [w, h] = [view.size.x as u32, view.size.y as u32];
        let start = |n: f32| ((n as u32) / EDGE).saturating_sub(1) * EDGE;
        let end = |n: f32, cap: u32| ((n.ceil() as u32).div_ceil(EDGE) * EDGE + EDGE).min(cap);
        let bounds = [
            start(window.left()),
            start(window.top()),
            end(window.right(), w),
            end(window.bottom(), h),
        ];
        let mut result = Self {
            key,
            revision,
            size: [w, h],
            bounds,
            level: view_lod(ppp * view.zoom),
        };
        loop {
            let [x, y] = result.texels();
            if x.max(y) <= max_side && x.saturating_mul(y) <= limit / 8 {
                return Some(result);
            }
            if result.level >= 6 {
                return None;
            }
            result.level += 1;
        }
    }
    fn texels(self) -> [usize; 2] {
        let [x, y, r, b] = self.bounds;
        [r - x, b - y].map(|v| v.div_ceil(1 << self.level) as usize)
    }
    pub(super) fn build(self, doc: &Document, work: &Work,lut:Option<&Lut>) -> Result<ColorImage, String> {
        work.checkpoint()?;
        if self.size != doc.dimensions() {
            return Err("画布尺寸已变化".into());
        }
        let [x, y, r, b] = self.bounds;
        let [width, height] = self.texels();
        let mut atlas = ColorImage::new([width, height], paper(doc,lut));
        let lo = [x / EDGE, y / EDGE];
        let hi = [(r - 1) / EDGE, (b - 1) / EDGE];
        for key in doc.content_in(lo, hi) {
            work.checkpoint()?;
            let image = pixels(doc, key, self.level,lut);
            let [ix, iy] = key.map(|k| k * EDGE);
            let left = ((ix - x) >> self.level) as usize;
            let top = ((iy - y) >> self.level) as usize;
            let side = (EDGE >> self.level) as usize;
            let w = side.min(width - left);
            let h = side.min(height - top);
            // The main projection includes a one-texel gutter. Adjacent
            // samples in this atlas already share a single texture.
            for row in 0..h {
                let src = (row + 1) * image.size[0] + 1;
                let dst = (row + top) * width + left;
                atlas.pixels[dst..dst + w].copy_from_slice(&image.pixels[src..src + w]);
            }
        }
        Ok(atlas)
    }
    fn draw(self, painter: &egui::Painter, view: &View, texture: &TextureHandle) {
        let [x, y, r, b] = self.bounds;
        let corners = view.corners(pos2(x as f32, y as f32), pos2(r as f32, b as f32));
        let [width, height] = self.texels();
        let u = (r - x) as f32 / (width << self.level) as f32;
        let v = (b - y) as f32 / (height << self.level) as f32;
        let mut mesh = Mesh::with_texture(texture.id());
        for (pos, uv) in corners
            .into_iter()
            .zip([Pos2::ZERO, pos2(u, 0.), pos2(u, v), pos2(0., v)])
        {
            mesh.vertices.push(Vertex {
                pos,
                uv,
                color: Color32::WHITE,
            });
        }
        mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
        painter.add(mesh);
    }
}
fn paper(doc: &Document,lut:Option<&Lut>) -> Color32 {
    doc.paper
        .map(|p| {
            let [r, g, b, a] = rgba8(in_proof(p,lut));
            Color32::from_rgba_unmultiplied(r, g, b, a)
        })
        .unwrap_or(Color32::TRANSPARENT)
}

#[derive(Default)]
pub(super) struct Display {
    lut:Option<Lut>,
    ready: Option<(Patch, TextureHandle)>,
    waiting: Option<(Patch, Ticket<ColorImage>)>,
    desired: Option<(Patch, f64)>,
    error: Option<(Patch, String)>,
}
pub(super) struct SourceView<'a> {
    pub lut:Option<Lut>,
    pub doc: &'a Document,
    pub key: u64,
    pub revision: u64,
    pub view: &'a View,
    pub editing: bool,
    pub max_side: usize,
    pub budget: usize,
    pub pool: Result<Scheduler, String>,
}
impl Display {
    pub fn poll(&mut self, ctx: &Context) {
        let Some((patch, work)) = &mut self.waiting else {
            return;
        };
        let Some(result) = work.try_take() else {
            return;
        };
        match result {
            Ok(image) => {
                let texture = ctx.load_texture("并排画布", image, TextureOptions::LINEAR);
                self.ready = Some((*patch, texture));
                self.error = None;
            }
            Err(e) => self.error = Some((*patch, e)),
        }
        self.waiting = None;
    }
    pub fn draw(&mut self, ui: &Ui, src: SourceView<'_>) -> Option<String> {
        let view = src.view;
        let painter = ui.painter().with_clip_rect(view.rect);
        let paper_corners = view.corners(Pos2::ZERO, view.size.to_pos2());
        let shadow = paper_corners.map(|p| p + vec2(0., 3.));
        painter.add(Shape::convex_polygon(
            shadow.to_vec(),
            Color32::from_black_alpha(44),
            Stroke::NONE,
        ));
        if !same_lut(src.lut.as_ref(),self.lut.as_ref()){
            *self=Self{lut:src.lut.clone(),..Default::default()};
        }
        let base = paper(src.doc,src.lut.as_ref());
        painter.add(Shape::convex_polygon(
            paper_corners.to_vec(),
            if base == Color32::TRANSPARENT {
                Color32::from_gray(190)
            } else {
                base
            },
            Stroke::NONE,
        ));
        if src.doc.stored_tiles() == 0 && !src.editing {
            *self = Self::default();
            return None;
        }
        let Some(patch) = Patch::plan(
            view,
            src.key,
            src.revision,
            ui.ctx().pixels_per_point(),
            src.budget,
            src.max_side,
        ) else {
            self.waiting = None;
            return view
                .hit(view.rect.center())
                .then(|| "预览超出可用缓存".into());
        };
        if let Some((old, image)) = &self.ready
            && old.key == patch.key
            && old.size == patch.size
        {
            old.draw(&painter, view, image);
            if *old == patch {
                self.waiting = None;
                return None;
            }
        }
        if let Some((failed, msg)) = &self.error
            && *failed == patch
        {
            return Some(msg.clone());
        }
        if src.editing {
            // The immediate pen preview is drawn separately by Desk. The
            // background atlas is only built from a committed revision.
            return None;
        }
        if self.waiting.as_ref().is_some_and(|(p, _)| *p == patch) {
            return Some("正在更新…".into());
        }
        self.waiting = None;
        let now = ui.input(|i| i.time);
        if self.desired.is_none_or(|(last, _)| last != patch) {
            let first = self.desired.is_none();
            self.desired = Some((patch, if first { now - 1. } else { now }));
        }
        if self.desired.is_some_and(|(_, time)| now - time < 0.055) {
            ui.ctx().request_repaint_after(Duration::from_millis(60));
            return Some("正在更新…".into());
        }
        let pool = match src.pool {
            Ok(p) => p,
            Err(e) => return Some(e),
        };
        let [width, height] = patch.texels();
        let reserve = width * height * 8 + 2 * MIB;
        let doc = src.doc.clone();
        match pool.submit(Priority::Background, reserve, move |work| {
            patch.build(&doc, work,src.lut.as_ref())
        }) {
            Ok(ticket) => self.waiting = Some((patch, ticket)),
            Err(e) => {
                ui.ctx().request_repaint_after(Duration::from_millis(220));
                return Some(e);
            }
        }
        Some("正在更新…".into())
    }
}
