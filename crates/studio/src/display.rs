//! Visible display cache. The authoritative layer store never depends on a GPU texture.
#[cfg(test)]
mod benches;
mod isolated;
mod grid;
mod channels;
mod flash;
use crate::{View, desk::Desk};
use egui::{
    Color32, ColorImage, Context, Mesh, Pos2, Rect, Shape, Stroke, TextureHandle, TextureOptions,
    Ui, Vec2, pos2, vec2,
};
use mousedraw_canvas::{Change, Color, Coord, Document, EDGE, SIDE, flatten_tile, rgba8, CompositeRows};
use std::{collections::HashMap, time::Duration};
use mousedraw_composite_gpu::{Lut,LayerMatte};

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
    // A dirty tile with zero parts needs a full image. Otherwise the
    // low nine bits represent the changed centres in the 3x3 footprint.
    parts: u16,
    used: u64,
}
#[derive(Default)]
struct Navigation {
    pose: Option<(Vec2, f32, f32)>,
    expires: Option<f64>,
    atlas: mousedraw_composite_gpu::Navigation,
}
impl Navigation {
    // A tap or a stationary second finger must never trigger a new LOD.
    // Restore normal sampling on release, or on the first idle frame after
    // the last actual transform when the fingers rest on the display.
    fn update(&mut self, view: &View, dragging: bool, now: f64) -> Option<Duration> {
        let pose = (view.pan, view.zoom, view.radians);
        let changed = self.pose.replace(pose).is_some_and(|p| p != pose);
        if dragging {
            if changed { self.expires = Some(now + 0.085); }
            if let Some(end) = self.expires && now < end {
                return Some(Duration::from_secs_f64(end - now));
            }
        }
        self.expires = None;
        self.atlas = Default::default();
        None
    }
}
#[derive(Default)]
pub struct Projection {
    pub(crate) background: mousedraw_canvas::DisplayBackdrop,
    flash: Option<Box<flash::Flash>>,
    navigation: Navigation,
    channels: channels::Tables,
    independent: Option<Box<isolated::Proof>>,
    board: Option<isolated::Board>,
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
    texture(doc,c,level,lut,None)
}
fn texture(doc:&Document,c:Coord,level:u32,lut:Option<&Lut>,matte:Option<LayerMatte>)->ColorImage {
    let mut rows = CompositeRows::new(doc);
    texture_using(doc, c, level, lut, matte, |x, y, line| rows.sample(x, y, true, line))
}
fn texel<'a>(doc: &'a Document, [ox,oy]: Coord, level: u32, lut: Option<&'a Lut>,
             matte: Option<LayerMatte>) -> impl Fn(Color,usize,usize)->Color32 + 'a {
    let block = 1usize << level.min(7);
    move |p:Color,x:usize,y:usize|{
        let p=in_proof(p,lut);
        if let Some(m)=matte {
            let at=|origin:u32,n:usize,limit:u32|origin.saturating_add((n*block)as u32)
                .saturating_sub(block as u32).min(limit-1);
            let bg=m.backdrop(at(ox,x,doc.width),at(oy,y,doc.height),level);
            display_color(mousedraw_canvas::blend(bg,p,u16::MAX,mousedraw_canvas::Blend::Normal))
        } else {
            display_color(p)
        }
    }
}

fn texture_using(doc:&Document,c:Coord,level:u32,lut:Option<&Lut>,matte:Option<LayerMatte>,
                 mut sample: impl FnMut(u32, u32, &mut [Color])) -> ColorImage {
    let tile = flatten_tile(doc, c, true);
    let block = 1usize << level.min(7);
    let side = SIDE / block + 2;
    let mut image = ColorImage::new([side, side], Color32::TRANSPARENT);
    let [ox,oy] = c.map(|v|v.saturating_mul(EDGE));
    let color = texel(doc, [ox,oy], level, lut, matte);
    let x0 = ox.saturating_sub(block as u32).min(doc.width-1);
    let x1 = ox.saturating_add(EDGE + block as u32).min(doc.width);
    let left = block.saturating_sub(ox as usize);
    let right = left + (x1-x0) as usize;
    let inner = doc.width.saturating_sub(ox).min(EDGE) as usize;
    // One texel of padding at 1:64 covers 49152 source pixels. Compose
    // neighbouring spans once per row instead of walking the full layer
    // tree for each pixel. Repeated clamped rows reuse the same scanline.
    let mut scratch = [[0_u16;4];SIDE*3];
    let line = &mut scratch[..side*block];
    let mut sums = [[0_u64;4];SIDE/2+2];
    let mut prior = None;
    for (y, output) in image.pixels.chunks_exact_mut(side).enumerate() {
        for dy in 0..block {
            let py = oy.saturating_add((y*block+dy) as u32)
                .saturating_sub(block as u32).min(doc.height-1);
            if prior != Some(py) {
                let valid = &mut line[left..right];
                if py>=oy && py-oy<EDGE && inner!=0 {
                    let (before, remaining)=valid.split_at_mut((ox-x0) as usize);
                    let (center,after)=remaining.split_at_mut(inner);
                    let at=(py-oy) as usize*SIDE;
                    center.copy_from_slice(&tile[at..at+inner]);
                    if !before.is_empty() { sample(x0,py,before); }
                    if !after.is_empty() { sample(ox+inner as u32,py,after); }
                } else {
                    sample(x0,py,valid);
                }
                let (first,last)=(line[left],line[right-1]);
                line[..left].fill(first);
                line[right..].fill(last);
                prior=Some(py);
            }
            if block==1 {
                for (x,(dst,&p)) in output.iter_mut().zip(line.iter()).enumerate() {
                    *dst=color(p,x,y);
                }
                continue;
            }
            for (total,group) in sums.iter_mut().zip(line.chunks_exact(block)) {
                for c in group {
                    let a=u64::from(c[3]);
                    for j in 0..3 { total[j]+=u64::from(c[j])*a; }
                    total[3]+=a;
                }
            }
        }
        if block>1 {
            let count=(block*block) as u64;
            for (x,(dst,total)) in output.iter_mut().zip(sums.iter_mut()).enumerate() {
                let a=total[3].max(1);
                let f=|j:usize| ((total[j]+a/2)/a) as u16;
                let p=[f(0),f(1),f(2),((total[3]+count/2)/count) as u16];
                *dst=color(p,x,y);
                *total=[0;4];
            }
        }
    }
    image
}
impl Projection {
    pub(crate) fn invalidate(&mut self, changes: Change) {
        if matches!(&changes,Change::All){
            self.independent=None;
        }else if let Some(view)=self.independent.as_mut(){
            view.surface.dirty(&changes);
        }
        self.dirty(&changes);
    }
    fn dirty(&mut self,changes:&Change){
        match changes {
            Change::None => {}
            Change::All => {
                self.tiles.clear();
                self.background.clear();
                self.navigation = Navigation::default();
            }
            Change::Tiles(keys) => {
                if self.tiles.is_empty() || keys.is_empty() { return; }
                let radius=1+self.style_padding.div_ceil(EDGE);
                if self.style_global||radius>8||keys.len()>1024{
                    for entry in self.tiles.values_mut(){entry.dirty=true;entry.parts=0;}
                    return;
                }
                // A close-up can own very few display textures while one
                // broad stroke touches many source tiles. Inspect those
                // textures once instead of hashing every halo at seven LODs.
                if self.tiles.len() <= keys.len() * (2 * radius as usize + 1).pow(2) {
                    for (&([cx, cy], _), entry) in &mut self.tiles {
                        let xs = cx.saturating_sub(radius)..=cx.saturating_add(radius);
                        let (lo, hi) = (cy.saturating_sub(radius), cy.saturating_add(radius));
                        for x in xs {
                            for &src in keys.range([x, lo]..=[x, hi]) {
                                entry.mark([cx, cy], src, self.style_padding == 0);
                                if entry.parts == 0 { break; }
                            }
                            if entry.dirty && entry.parts == 0 { break; }
                        }
                    }
                    return;
                }
                for &[x, y] in keys {
                    for cy in y.saturating_sub(radius)..=y.saturating_add(radius) {
                        for cx in x.saturating_sub(radius)..=x.saturating_add(radius) {
                            for level in 0..=6 {
                                if let Some(v) = self.tiles.get_mut(&([cx, cy], level)) {
                                    v.mark([cx, cy], [x, y], self.style_padding == 0);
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
            self.background.clear();
            self.lut=lut.cloned();
        }
        let painter = ui.painter().with_clip_rect(view.rect);
        let bounds = view.corners(Pos2::ZERO, view.size.to_pos2());
        if self.board.is_none(){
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
        }
        let moving = self.navigation.expires.is_some();
        // A warm CPU view already owns display textures. Keep that path
        // through this gesture instead of transiently allocating a second
        // atlas, then reconsider the normal backend on release.
        if gpu_budget != 0 && (!moving || self.tiles.is_empty()) {
            let scheduled = mousedraw_composite_gpu::paint_frame(
                &painter, doc, bounds, gpu_budget, if self.board.is_some() { None } else { focus },
                lut.cloned(), mousedraw_composite_gpu::Presentation {
                    navigation: moving.then_some(&mut self.navigation.atlas),
                    matte: self.board.as_ref().map(|board| board.matte),
                    channels: Some(&mut self.channels),
                },
            );
            if self.channels.waiting {
                ui.ctx().request_repaint_after(Duration::from_millis(40));
            }
            if scheduled {
                self.tiles.clear();
                self.background.clear();
                return true;
            }
        }
        self.tick += 1;
        // Image-size editing can stretch the page without touching the
        // source. Resolve visibility and tile positions in inverse spaces.
        let ratio=view.size/vec2(doc.width as f32,doc.height as f32);
        let to_source=|p| (view.document(p).to_vec2()/ratio).to_pos2();
        let to_view=|p:Pos2| (p.to_vec2()*ratio).to_pos2();
        let level = view_lod(view.zoom * ui.ctx().pixels_per_point()*ratio.x.max(ratio.y));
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
        let tint=if let Some(board)=self.board.as_mut(){
            board.gaps(&painter,doc,view,visible,level,&keys);
            board.tint()
        }else{Color32::WHITE};
        let tip = to_source(focus.unwrap_or_else(|| view.rect.center()));
        keys.sort_unstable_by_key(|&[x, y]| {
            let mid = pos2(
                ((x * EDGE) + EDGE / 2) as f32,
                ((y * EDGE) + EDGE / 2) as f32,
            );
            mid.distance_sq(tip).to_bits()
        });
        let mut frame = self.prepare_cells(doc, level, &keys);
        let mut mesh = Mesh::default();
        for key in keys {
            let [x, y] = key;
            let [w, h] = doc.tile_size(key);
            let origin = pos2((x * EDGE) as f32, (y * EDGE) as f32);
            let points = view.corners(to_view(origin), to_view(origin + vec2(w as f32, h as f32)));
            let draw_level = self.draw_level(key,level);
            let n = (EDGE >> draw_level) as f32;
            let image = self.ensure_frame(ui.ctx(), &mut frame, key, draw_level);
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
                    color: tint,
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
        if self.tiles.len() as u64 * bytes(0) <= cap { return false; }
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
    fn prepare_cells<'a>(&self, doc: &'a Document, level: u32, keys: &[Coord]) -> grid::Frame<'a> {
        let cold = keys.iter().copied().filter(|&k| {
            self.draw_level(k, level) == level
                && self.tiles.get(&(k,level)).is_none_or(|v|v.dirty)
        });
        grid::Frame::new(doc, level, cold)
    }

    fn draw_level(&self, key: Coord, requested: u32) -> u32 {
        if self.navigation.expires.is_none() || self.tiles.contains_key(&(key,requested)) {
            return requested;
        }
        // Never borrow a stale image across an edit. If every nearby LOD
        // is missing, compute the requested tile rather than leave a hole.
        for distance in 1..=2 {
            for lod in [requested.checked_sub(distance), Some(requested + distance)].into_iter().flatten(){
                if lod<=6 && self.tiles.get(&(key,lod)).is_some_and(|tile|!tile.dirty) {
                    return lod;
                }
            }
        }
        requested
    }
    #[cfg(test)]
    fn ensure(&mut self, ctx: &Context, doc: &Document, key: Coord, level: u32) -> &TextureHandle {
        let mut frame = grid::Frame::new(doc, level, std::iter::empty());
        self.ensure_frame(ctx, &mut frame, key, level)
    }
    fn ensure_frame(&mut self, ctx: &Context, frame: &mut grid::Frame<'_>, key: Coord,
                    level: u32) -> &TextureHandle {
        use std::collections::hash_map::Entry;
        let matte=self.board.as_ref().map(|b|b.matte);
        let tile = match self.tiles.entry((key, level)) {
            Entry::Vacant(e) => e.insert(Cached {
                image: ctx.load_texture("canvas", frame.image(key, level, self.lut.as_ref(), matte), TextureOptions::LINEAR),
                dirty: false,
                parts: 0,
                used: self.tick,
            }),
            Entry::Occupied(e) => {
                let t = e.into_mut();
                if t.dirty {
                    if self.style_global || self.style_padding > 0 ||
                        !frame.patch(t, key, level, self.lut.as_ref(), matte, &mut self.background) {
                        t.image.set(frame.image(key, level, self.lut.as_ref(), matte), TextureOptions::LINEAR);
                    }
                    t.dirty = false;
                    t.parts = 0;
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
        // The visible tile prefix and the pending preview suffix must be
        // captured together. No acknowledgement may land between them.
        self.paint.before_canvas(&mut self.editor,&mut self.timing);
        let changes = self.editor.take_change();
        self.projection.invalidate(changes);
        if self.geometry.page_open(){return;}
        let dragging = (self.input.gesture.navigating() || self.input.pan.is_some() || self.input.turn.is_some())
            && self.input.contact.is_none() && !self.paint.busy() && !self.repeat.active() && !self.geometry.active();
        if let Some(delay)=self.projection.navigation.update(&self.view,dragging,self.now){
            ui.ctx().request_repaint_after(delay);
        }
        let budget = self.composition_budget();
        let queue = if budget != 0 && !self.low_memory() {
            self.resources.queue().ok()
        } else { None };
        self.projection.channels.setup(queue);
        let previous=self.projection.independent.take();
        self.projection.independent=self.layer_view_fade()
            .filter(|&fade|fade!=0)
            .map(|fade|isolated::Proof::select(previous,self.editor.doc(),self.layer_view_targets(),
                LayerMatte{fade,touch:self.android}));
        let (budget,second)=isolated::budgets(budget,self.projection.independent.is_some());
        let lut=self.filters.display_lut(self.editor.doc());
        let mut used_gpu = self.repeat.projection(ui,&self.view,budget,self.input.hover,lut.as_ref())
            .or_else(||self.geometry.projection(ui,&self.view,budget,self.input.hover,lut.as_ref())).unwrap_or_else(||
            self.projection
                .draw(ui, self.retouch.preview().unwrap_or_else(||self.editor.doc()), &self.view, budget, self.input.hover,lut.as_ref()));
        if let Some(proof)=self.projection.independent.as_mut(){
            // One deadline is sufficient for both projections. The ink
            // preview remains above them until the exact tiles arrive.
            proof.surface.navigation.expires=self.projection.navigation.expires;
            if proof.surface.navigation.expires.is_none(){
                proof.surface.navigation.atlas=Default::default();
            }
            used_gpu |= proof.draw(ui,self.editor.doc(),&self.view,second,lut.as_ref());
        }
        if !used_gpu && self.resources.gpu.is_some() {
            self.resources.trim_gpu = true;
        }
        let painter = ui.painter().with_clip_rect(self.view.rect);
        #[cfg(feature="diagnostics")]
        if self.paint.diagnostics.active()&&!self.geometry.active()&&!self.repeat.active()&&self.retouch.preview().is_none(){
            self.paint.diagnostics.canvas(self.projects.current.key,self.editor.revision(),self.editor.doc().active);
            #[cfg(feature = "device-trial")]
            crate::paint::diagnostics::trial_frames::canvas(used_gpu, self.paint.backlog());
        }
        self.paint.paint(
            &painter,
            &self.view,
            self.editor.doc(),
            self.prediction,
            self.refresh,
            lut.as_ref(),
        );
        // Mask inspection replaces or tints the paper. Draw it before
        // interactive guides, handles and cursors so targets stay visible.
        if !self.geometry.active(){self.mask_overlay(ui);}
        self.bucket_overlay(ui);
        self.gradient_overlay(ui);
        self.region_overlay(ui);
        self.guides(ui);
        self.ai_overlay(ui);
        self.creative_overlay(ui);
        self.drafting_overlay(ui);
        self.retouch_overlay(ui);
        self.measure_overlay(ui);
        if !self.geometry.active(){self.selection_overlay(ui);self.paths_overlay(ui);}
        self.geometry_overlay(ui);
        self.repeat_overlay(ui);
        self.render_peers(&painter);
        let showing_sample = flash::show(self, ui);
        if !showing_sample && let Some(b) = &self.input.resize {
            let at = b.at;
            let r = b.size * self.view.zoom * 0.5;
            painter.circle_filled(at, r, Color32::from_rgba_unmultiplied(213, 27, 67, 68));
            painter.circle_stroke(
                at,
                r * b.hardness,
                Stroke::new(1., Color32::from_black_alpha(120)),
            );
            flash::caption(&painter, at, r, b.size, b.hardness);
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
            } else if self.repeat.active()||self.geometry.active()||self.input.extra==Some(264){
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
            && !showing_sample
            && !self.input.gesture.active() && self.input.pan.is_none()
            && !self.input.space && self.input.resize.is_none()
            && !self.repeat.active() && !self.geometry.active()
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
            let (axes, angle, shape) = self.screen_tip(p);
            paint_tip(&painter, p, axes, angle, shape);
        }
    }
}

fn paint_tip(painter: &egui::Painter, center: Pos2, [x, y]: [f32; 2],
             angle: f32, shape: mousedraw_ink::DabShape) {
    use mousedraw_ink::DabShape;
    if !angle.is_finite() || !x.is_finite() || !y.is_finite() { return; }
    let dark = Color32::from_black_alpha(155);
    let light = Stroke::new(0.8, Color32::from_white_alpha(225));
    if matches!(shape, DabShape::Round | DabShape::Procedural) && (x - y).abs() < 0.25 {
        painter.circle_stroke(center, x + 0.6, Stroke::new(1., dark));
        painter.circle_stroke(center, x, light);
        return;
    }
    // Every outline, including the diamond, contains a circle with this
    // radius. At extreme zoom its whole border can be outside the viewport.
    let clip = painter.clip_rect();
    if clip.contains(center) && x.min(y) > (clip.size().length() + 3.) * std::f32::consts::SQRT_2 {
        return;
    }
    let turn = egui::emath::Rot2::from_angle(angle);
    let project = |v: Vec2| center + turn * v;
    let points = match shape {
        DabShape::Rectangle | DabShape::Pixel =>
            [vec2(-x,-y), vec2(x,-y), vec2(x,y), vec2(-x,y)].map(project).to_vec(),
        DabShape::Diamond =>
            [vec2(0.,-y), vec2(x,0.), vec2(0.,y), vec2(-x,0.)].map(project).to_vec(),
        DabShape::Round | DabShape::Procedural => {
            let n = (4.5 * x.max(y).sqrt()).ceil().clamp(16., 256.) as usize;
            (0..n).map(|step| {
                let (s, c) = (std::f32::consts::TAU * step as f32 / n as f32).sin_cos();
                project(vec2(x * c, y * s))
            }).collect()
        }
    };
    painter.add(Shape::closed_line(points.clone(), Stroke::new(2.3, dark)));
    painter.add(Shape::closed_line(points, light));
}

#[cfg(test)]
mod tests {
    use super::*;
    use mousedraw_canvas::Depth;

    #[test]
    fn navigation_requires_motion_and_never_extends_an_idle_deadline() {
        let mut view=View::new([4096,4096]);
        view.layout(Rect::from_min_size(Pos2::ZERO,vec2(1100.,700.)));
        let mut nav=Navigation::default();
        assert_eq!(nav.update(&view,false,0.),None);
        assert_eq!(nav.update(&view,true,0.1),None);
        view.zoom=0.51;
        assert_eq!(nav.update(&view,true,0.2),Some(Duration::from_millis(85)));
        assert_eq!(nav.update(&view,true,0.22),Some(Duration::from_millis(65)));
        view.pan.x+=3.;
        assert_eq!(nav.update(&view,true,0.24),Some(Duration::from_millis(85)));
        assert_eq!(nav.update(&view,true,0.33),None);
        assert_eq!(nav.update(&view,true,3.),None);
        view.radians=0.17;
        assert!(nav.update(&view,true,3.01).is_some());
        assert_eq!(nav.update(&view,false,3.011),None);
        assert!(nav.expires.is_none());
    }

    #[test]
    fn cpu_navigation_reuses_only_clean_adjacent_levels_and_releases_full_precision() {
        let mut projection=Projection::default();
        let mut doc=Document::new(260,200,Depth::Sixteen).unwrap();
        doc.active_mut().pixels.row_mut(0,0,260)[0]=[244,17,65500,52761];
        let mut view=View::new(doc.dimensions());
        let context=Context::default();
        let key=[0,0];
        projection.ensure(&context,&doc,key,2);
        assert!(projection.navigation.update(&view,false,0.).is_none());
        assert_eq!(projection.draw_level(key,1),1);
        view.zoom=0.41;
        assert!(projection.navigation.update(&view,true,1.).is_some());
        assert_eq!(projection.draw_level(key,1),2);
        assert_eq!(projection.draw_level(key,3),2);
        assert_eq!(projection.draw_level(key,5),5);
        assert_eq!(projection.draw_level([1,0],1),1);
        assert!(projection.navigation.update(&view,false,1.01).is_none());
        assert_eq!(projection.draw_level(key,1),1);
        view.zoom=0.49;
        assert!(projection.navigation.update(&view,true,1.02).is_some());
        assert_eq!(projection.draw_level(key,1),2);
        projection.invalidate(Change::Tiles([[1,0]].into()));
        assert_eq!(projection.draw_level(key,1),1);
        projection.invalidate(Change::All);
        assert!(projection.tiles.is_empty()&&projection.navigation.expires.is_none());
    }

    #[test]
    fn sparse_edits_and_close_up_textures_invalidate_the_same_halo_at_every_lod() {
        let context = Context::default();
        let image = context.load_texture("sample", ColorImage::new([1, 1], Color32::WHITE), TextureOptions::LINEAR);
        for padding in [0, EDGE + 2] {
            let radius = 1 + padding.div_ceil(EDGE);
            for side in [2, 19] {
                let mut projection = Projection { style_padding: padding, ..Default::default() };
                for x in 0..side {
                    for y in 0..side {
                        for level in 0..=6 {
                            projection.tiles.insert(([x * 2, y * 2], level), Cached {
                                image: image.clone(), dirty: level == 3, parts: 0, used: 0,
                            });
                        }
                    }
                }
                let edits = [[0, 0], [1, 5], [27, 24], [33, 35]];
                projection.invalidate(Change::Tiles(edits.into()));
                for (&([cx, cy], level), entry) in &projection.tiles {
                    let hit = edits.iter().any(|&[x, y]| cx.abs_diff(x).max(cy.abs_diff(y)) <= radius);
                    assert_eq!(entry.dirty, hit || level == 3, "at {cx} {cy} LOD {level}");
                }
            }
        }
    }

    #[test]
    fn row_composition_matches_individual_rgba16_samples_even_at_partial_edges() {
        let mut doc=Document::new(139,133,Depth::Sixteen).unwrap();
        for y in 0..doc.height {
            for start in [0,EDGE] {
                let width=doc.width;
                let row=doc.active_mut().pixels.row_mut(start,y,width);
                for (dx,p) in row.iter_mut().enumerate(){
                    let x=start+dx as u32;
                    let v=(x*3173+y*1477) as u16;
                    let a=if (x+y).is_multiple_of(5){0}else{v.rotate_left(7)};
                    *p=[v,v.rotate_left(3),u16::MAX-v,a];
                }
            }
        }
        for (paper,key) in [(None,[0,0]),(None,[1,1]),(Some([429,1911,48000,u16::MAX]),[1,0])]{
            doc.paper=paper;
            for level in [0,1,3,6]{
                let actual=pixels(&doc,key,level,None);
                let side=1_i32<<level;
                for (index,&pixel) in actual.pixels.iter().enumerate(){
                    let col=(index%actual.size[0])as i32-1;
                    let row=(index/actual.size[0])as i32-1;
                    let origin_x=(key[0]*EDGE) as i32+col*side;
                    let origin_y=(key[1]*EDGE) as i32+row*side;
                    let mut sum=[0u64;4];
                    for y in origin_y..origin_y+side{
                        for x in origin_x..origin_x+side{
                            let p=mousedraw_canvas::sample(&doc,x.clamp(0,doc.width as i32-1)as u32,
                                y.clamp(0,doc.height as i32-1)as u32,true);
                            for i in 0..3{sum[i]+=u64::from(p[i])*u64::from(p[3]);}
                            sum[3]+=u64::from(p[3]);
                        }
                    }
                    let count=(side*side)as u64;
                    let a=sum[3].max(1);
                    let expected=display_color([
                        ((sum[0]+a/2)/a) as u16, ((sum[1]+a/2)/a) as u16,
                        ((sum[2]+a/2)/a) as u16, ((sum[3]+count/2)/count) as u16,
                    ]);
                    assert_eq!(pixel,expected,"tile {key:?}, level {level}, ({col},{row})");
                }
            }
        }
    }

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
