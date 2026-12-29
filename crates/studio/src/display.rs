//! Visible display cache. The authoritative layer store never depends on a GPU texture.
use crate::{View, desk::Desk};
use egui::{
    Color32, ColorImage, Context, Mesh, Pos2, Rect, Shape, Stroke, TextureHandle, TextureOptions,
    Ui, Vec2, pos2, vec2,
};
use mousedraw_canvas::{Change, Color, Coord, Document, EDGE, SIDE, flatten_tile, rgba8, sample};
use std::collections::HashMap;
use mousedraw_composite_gpu::Lut;

pub(crate) fn same_lut(a:Option<&Lut>,b:Option<&Lut>)->bool{
    match (a,b){
        (Some(x),Some(y))=>std::sync::Arc::ptr_eq(x,y),
        (None,None)=>true,_=>false
    }
}
#[inline]
pub(crate) fn in_proof(p:Color,lut:Option<&Lut>)->Color{
    if let Some(map)=lut{mousedraw_composite_gpu::proof(p,map)}else{p}
}

struct Cached {
    image: TextureHandle,
    dirty: bool,
    used: u64,
}
#[derive(Default)]
pub struct Projection {
    lut:Option<Lut>,
    tiles: HashMap<(Coord, u32), Cached>,
    tick: u64,
    style_padding:u32,
    style_global:bool,
}
fn display_color(p: Color) -> Color32 {
    let [r, g, b, a] = rgba8(p);
    Color32::from_rgba_unmultiplied(r, g, b, a)
}
pub(crate) fn view_lod(scale: f32) -> u32 {
    if scale >= 1. {
        0
    } else {
        (-scale.log2()).floor().clamp(0., 6.) as u32
    }
}
/// One neighbouring texel on all sides prevents seams at non-integer zoom.
pub(crate) fn pixels(doc: &Document, c: Coord, level: u32,lut:Option<&Lut>) -> ColorImage {
    let tile = flatten_tile(doc, c, true);
    let block = 1i32 << level;
    let n = EDGE as i32 / block;
    let side = (n + 2) as usize;
    let mut image = ColorImage::new([side, side], Color32::TRANSPARENT);
    let [ox, oy] = c.map(|v| (v * EDGE) as i32);
    let get = |x: i32, y: i32| {
        if (0..EDGE as i32).contains(&x)
            && (0..EDGE as i32).contains(&y)
            && ox + x < doc.width as i32
            && oy + y < doc.height as i32
        {
            tile[y as usize * SIDE + x as usize]
        } else {
            let px = (x + ox).clamp(0, doc.width as i32 - 1);
            let py = (y + oy).clamp(0, doc.height as i32 - 1);
            sample(doc, px as u32, py as u32, true)
        }
    };
    for y in -1..=n {
        for x in -1..=n {
            let p = if block == 1 {
                display_color(in_proof(get(x, y),lut))
            } else {
                let mut total = [0u64; 4];
                for v in y * block..(y + 1) * block {
                    for u in x * block..(x + 1) * block {
                        let c = get(u, v);
                        for j in 0..3 {
                            total[j] += u64::from(c[j]) * u64::from(c[3]);
                        }
                        total[3] += u64::from(c[3]);
                    }
                }
                let count = (block * block) as u64;
                let a = total[3].max(1);
                let f = |i: usize| ((total[i] + a / 2) / a) as u16;
                display_color(in_proof([f(0), f(1), f(2), ((total[3] + count / 2) / count) as u16],lut))
            };
            image.pixels[(y + 1) as usize * side + (x + 1) as usize] = p;
        }
    }
    image
}
impl Projection {
    pub(crate) fn invalidate(&mut self, changes: Change) {
        match changes {
            Change::None => {}
            Change::All => self.tiles.clear(),
            Change::Tiles(keys) => {
                let radius=1+self.style_padding.div_ceil(EDGE);
                if self.style_global||radius>8||keys.len()>1024{
                    for entry in self.tiles.values_mut(){entry.dirty=true;}
                    return;
                }
                for [x, y] in keys {
                    for cy in y.saturating_sub(radius)..=y.saturating_add(radius) {
                        for cx in x.saturating_sub(radius)..=x.saturating_add(radius) {
                            for level in 0..=6 {
                                if let Some(v) = self.tiles.get_mut(&([cx, cy], level)) {
                                    v.dirty = true;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    pub(crate) fn draw(
        &mut self,
        ui: &Ui,
        doc: &Document,
        view: &View,
        gpu_budget: u64,
        focus: Option<Pos2>,
        lut: Option<&Lut>,
    ) -> bool {
        (self.style_padding,self.style_global)=doc.style_reach();
        if !same_lut(self.lut.as_ref(),lut){
            self.tiles.clear();
            self.lut=lut.cloned();
        }
        let painter = ui.painter().with_clip_rect(view.rect);
        let bounds = view.corners(Pos2::ZERO, view.size.to_pos2());
        let shadow = bounds.map(|p| p + vec2(0., 3.));
        painter.add(Shape::convex_polygon(
            shadow.to_vec(),
            Color32::from_black_alpha(45),
            Stroke::NONE,
        ));
        let paper = doc
            .paper
            .map(|p| display_color(in_proof(p,lut)))
            .unwrap_or(Color32::from_gray(190));
        painter.add(Shape::convex_polygon(bounds.to_vec(), paper, Stroke::NONE));
        if gpu_budget != 0
            && mousedraw_composite_gpu::paint_proof(&painter, doc, bounds, gpu_budget, focus,lut.cloned())
        {
            self.tiles.clear();
            return true;
        }
        self.tick += 1;
        // Image-size editing can stretch the page without touching the
        // source. Resolve visibility and tile positions in inverse spaces.
        let ratio=view.size/vec2(doc.width as f32,doc.height as f32);
        let to_source=|p| (view.document(p).to_vec2()/ratio).to_pos2();
        let to_view=|p:Pos2| (p.to_vec2()*ratio).to_pos2();
        let level = view_lod(view.zoom * ui.ctx().pixels_per_point()*ratio.x.max(ratio.y));
        let n = (EDGE >> level) as f32;
        let visible = Rect::from_points(
            &[
                view.rect.left_top(),
                view.rect.left_bottom(),
                view.rect.right_top(),
                view.rect.right_bottom(),
            ]
            .map(to_source),
        );
        let tile_at = |p: Pos2| [p.x as u32 / EDGE, p.y as u32 / EDGE];
        let mut keys: Vec<_> = doc
            .content_in(tile_at(visible.min), tile_at(visible.max))
            .into_iter()
            .collect();
        keys.retain(|&[x, y]| {
            let a = pos2((x * EDGE) as f32, (y * EDGE) as f32);
            let corners = view.corners(to_view(a), to_view(a + Vec2::splat(EDGE as f32)));
            view.rect.intersects(Rect::from_points(&corners))
        });
        let tip = to_source(focus.unwrap_or_else(|| view.rect.center()));
        keys.sort_unstable_by_key(|&[x, y]| {
            let mid = pos2(
                ((x * EDGE) + EDGE / 2) as f32,
                ((y * EDGE) + EDGE / 2) as f32,
            );
            mid.distance_sq(tip).to_bits()
        });
        let mut mesh = Mesh::default();
        for key in keys {
            let [x, y] = key;
            let [w, h] = doc.tile_size(key);
            let origin = pos2((x * EDGE) as f32, (y * EDGE) as f32);
            let points = view.corners(to_view(origin), to_view(origin + vec2(w as f32, h as f32)));
            let image = self.ensure(ui.ctx(), doc, key, level);
            mesh.texture_id = image.id();
            let s = 1. / (n + 2.);
            let u = (1. + w as f32 / EDGE as f32 * n) * s;
            let v = (1. + h as f32 / EDGE as f32 * n) * s;
            for (pos, uv) in
                points
                    .into_iter()
                    .zip([pos2(s, s), pos2(u, s), pos2(u, v), pos2(s, v)])
            {
                mesh.vertices.push(egui::epaint::Vertex {
                    pos,
                    uv,
                    color: Color32::WHITE,
                });
            }
            mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
            painter.add(Shape::mesh(std::mem::take(&mut mesh)));
        }
        let tick = self.tick;
        self.tiles
            .retain(|_, v| v.used == tick || (!v.dirty && tick - v.used < 90));
        // Keep neighbouring mip levels across a pinch or scroll. Only entries
        // not referenced by this frame may be evicted before submission.
        let cap = (gpu_budget.max(16 << 20) / 2).min(96 << 20);
        let bytes = |lod: u32| u64::from((EDGE >> lod) + 2).pow(2) * 4;
        let mut used: u64 = self.tiles.keys().map(|k| bytes(k.1)).sum();
        if used > cap {
            let mut old: Vec<_> = self
                .tiles
                .iter()
                .filter(|(_, v)| v.used != tick)
                .map(|(&key, v)| (v.used, key))
                .collect();
            old.sort_unstable();
            for (_, key) in old {
                self.tiles.remove(&key);
                used -= bytes(key.1);
                if used <= cap {
                    break;
                }
            }
        }
        false
    }
    fn ensure(&mut self, ctx: &Context, doc: &Document, key: Coord, level: u32) -> &TextureHandle {
        use std::collections::hash_map::Entry;
        let tile = match self.tiles.entry((key, level)) {
            Entry::Vacant(e) => e.insert(Cached {
                image: ctx.load_texture("canvas", pixels(doc, key, level,self.lut.as_ref()), TextureOptions::LINEAR),
                dirty: false,
                used: self.tick,
            }),
            Entry::Occupied(e) => {
                let t = e.into_mut();
                if t.dirty {
                    t.image.set(pixels(doc, key, level,self.lut.as_ref()), TextureOptions::LINEAR);
                    t.dirty = false;
                }
                t
            }
        };
        tile.used = self.tick;
        &tile.image
    }
}
impl Desk {
    pub fn canvas(&mut self, ui: &mut Ui) {
        let mut bounds = ui.max_rect();
        if self.rulers {
            bounds.min += vec2(20., 20.);
        }
        self.view.layout(bounds);
        self.fit_around_controls(bounds);
        let changes = self.editor.take_change();
        self.projection.invalidate(changes);
        if self.geometry.page_open(){return;}
        let budget = if self.gpu_enabled && self.resources.limits.accelerated {
            self.resources.active_budget(self.low_memory())
        } else {
            0
        };
        let lut=self.filters.display_lut(self.editor.doc());
        let used_gpu = self.geometry.projection(ui,&self.view,budget,self.input.hover,lut.as_ref()).unwrap_or_else(||
            self.projection
                .draw(ui, self.retouch.preview().unwrap_or_else(||self.editor.doc()), &self.view, budget, self.input.hover,lut.as_ref()));
        if !used_gpu && self.resources.gpu.is_some() {
            self.resources.trim_gpu = true;
        }
        let painter = ui.painter().with_clip_rect(self.view.rect);
        self.paint.paint(
            &painter,
            &self.view,
            self.editor.doc(),
            self.prediction,
            self.refresh,
            lut.as_ref(),
        );
        self.bucket_overlay(ui);
        self.gradient_overlay(ui);
        self.region_overlay(ui);
        self.guides(ui);
        self.retouch_overlay(ui);
        self.measure_overlay(ui);
        if !self.geometry.active(){self.selection_overlay(ui);self.paths_overlay(ui);}
        self.geometry_overlay(ui);
        self.render_peers(&painter);
        if let Some((_, at, _, _)) = self.input.resize {
            let b = self.brush();
            let r = b.size * self.view.zoom * 0.5;
            painter.circle_filled(at, r, Color32::from_rgba_unmultiplied(213, 27, 67, 68));
            painter.circle_stroke(
                at,
                r * b.hardness,
                Stroke::new(1., Color32::from_black_alpha(120)),
            );
            painter.text(
                at + vec2(0., -r - 10.),
                egui::Align2::CENTER_BOTTOM,
                format!("{:.0} px    硬度 {:.0}%", b.size, b.hardness * 100.),
                egui::FontId::proportional(13.),
                Color32::LIGHT_RED,
            );
        }
        if let Some(p) = self.input.hover
            && self.view.hit(p)
        {
            use egui::CursorIcon;
            let cursor = if self.input.pan.is_some() {
                CursorIcon::Grabbing
            } else if self.input.space || self.input.pan_tool {
                CursorIcon::Grab
            } else if self.input.zoom_tool {
                if self.raw.modifiers.alt {
                    CursorIcon::ZoomOut
                } else {
                    CursorIcon::ZoomIn
                }
            } else if self.geometry.active()||self.input.extra==Some(264){
                CursorIcon::Move
            } else if self.input.ink_tool() && self.selection_tool_id().is_none() && (self.show_outline() || self.input.hovering_pen) {
                CursorIcon::None
            } else {
                CursorIcon::Crosshair
            };
            ui.ctx().set_cursor_icon(cursor);
        }
        if let Some(p) = self.input.hover
            && self.show_outline()
            && !self.geometry.active()
            && self.view.hit(p)
            && self.input.ink_tool()
            && self.selection_tool_id().is_none()
        {
            if self.shell.options.precise {
                for d in [vec2(10., 0.), vec2(0., 10.)] {
                    painter.line_segment(
                        [p - d, p + d],
                        Stroke::new(2.5, Color32::from_black_alpha(160)),
                    );
                    painter.line_segment([p - d, p + d], Stroke::new(1., Color32::WHITE));
                }
                return;
            }
            let radius = (self.brush().size * self.view.zoom * 0.5).max(2.);
            painter.circle_stroke(
                p,
                radius + 0.6,
                Stroke::new(1., Color32::from_black_alpha(155)),
            );
            painter.circle_stroke(p, radius, Stroke::new(0.8, Color32::from_white_alpha(225)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mousedraw_canvas::Depth;
    #[test]
    fn display_copies_neighbour_and_retains_thin_line() {
        let mut doc = Document::new(256, 256, Depth::Sixteen).unwrap();
        for y in 0..128 {
            doc.active_mut().pixels.row_mut(128, y, 256)[0] = [0, 0, 0, 65535];
        }
        let a = pixels(&doc, [0, 0], 0,None);
        let b = pixels(&doc, [1, 0], 0,None);
        assert_eq!(a[(129, 1)], b[(1, 1)]);
        let small = pixels(&doc, [1, 0], 4,None);
        assert!(small[(1, 1)].r() < 255);
        assert_eq!(small[(2, 1)], Color32::WHITE);
        let lut:Lut=vec![[10*257,100*257,92*257,0];33*33*33].into();
        let expected=Color32::from_rgb(10,100,92);
        for level in [0,1,4]{
            let page=pixels(&doc,[1,0],level,Some(&lut));
            assert_eq!(page[(1,1)],expected);
            assert_eq!(page[(2,1)],expected);
        }
        assert_eq!(small,pixels(&doc,[1,0],4,None));
    }
}
