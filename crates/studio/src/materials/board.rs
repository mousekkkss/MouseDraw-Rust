use super::*;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Reference {
    pub id: String,
    pub zoom: Zoom,
    position: [f32; 2],
    size: [f32; 2],
    #[serde(default)]
    basis: [f32; 2],
}
impl Reference {
    fn new(card: &Card, index: usize) -> Self {
        let ratio = card.meta.width as f32 / card.meta.height as f32;
        let side = 333f32;
        let scale = side / ratio.max(1.);
        Self {
            id: card.id().to_owned(),
            zoom: Zoom::default(),
            position: [
                24. + (index % 5) as f32 * 57.,
                90. + (index % 7) as f32 * 35.,
            ],
            size: [(scale * ratio).max(110.), scale.max(90.)],
            basis: [0.; 2],
        }
    }
    pub fn valid(&self) -> bool {
        self.id.len() <= 88
            && self.zoom.valid()
            && self.size.iter().all(|n| (16.0..=8192.).contains(n))
            && self
                .position
                .iter()
                .all(|p| p.is_finite() && p.abs() < 100_000.)
            && self.basis.iter().all(|p| (0.0..=100_000.).contains(p))
    }
    fn rect(&mut self, canvas: Rect) -> Rect {
        let size = Vec2::from(self.size)
            .min(canvas.size())
            .max(Vec2::splat(1.));
        let basis = Vec2::from(self.basis);
        let mut origin = Vec2::from(self.position);
        if basis != canvas.size() && basis.x > 1. && basis.y > 1. {
            let anchor = (origin + Vec2::from(self.size).min(basis) * 0.5) / basis;
            origin = anchor * canvas.size() - size * 0.5;
        }
        self.basis = canvas.size().into();
        let origin = origin
            .max(Vec2::ZERO)
            .min((canvas.size() - size).max(Vec2::ZERO));
        self.position = origin.into();
        Rect::from_min_size(canvas.min + origin, size)
    }
}

impl Shelf {
    pub(super) fn pin(&mut self, ids: &[String]) -> Result<()> {
        if ids.is_empty() {
            return Err("请先选择参考图".into());
        }
        let mut refs = self.prefs.refs.clone();
        let mut selected = 0;
        for id in ids {
            let &index = self.results.by_id.get(id).ok_or("找不到原图")?;
            let card = &self.cards[index];
            if card.origin == Origin::Brush {
                return Err("请选择图像素材作为参考图".into());
            }
            if let Some(i) = refs.iter().position(|r| r.id == *id) {
                selected = i;
            } else {
                if refs.len() >= MAX_REFERENCES {
                    return Err("最多可以同时保留 12 张参考图".into());
                }
                selected = refs.len();
                refs.push(Reference::new(card, selected));
            }
        }
        self.current_ref = selected;
        self.prefs.refs = refs;
        self.prefs.hidden = false;
        if ids.len() > 1 {
            self.prefs.single = false;
            self.prefs.tiled_refs = true;
        }
        self.pick = false;
        self.board_tools = true;
        self.remember(ids);
        Ok(())
    }
    pub(super) fn shift_reference(&mut self, index: usize, delta: Vec2) {
        if let Some(r) = self.prefs.refs.get_mut(index) {
            self.prefs.tiled_refs = false;
            r.position = (Vec2::from(r.position) + delta).into();
            self.reference_changed = true;
        }
    }
    fn tile_references(&mut self, canvas: Rect) {
        let count = self.prefs.refs.len();
        if count < 2 || self.prefs.single || !self.prefs.tiled_refs {
            return;
        }
        let strip = if self.touch { 42. } else { 37. };
        let columns = ((canvas.width() - 28.) / strip).floor().max(1.) as usize;
        let controls = if self.board_tools {
            strip * (12_usize.div_ceil(columns) + 1) as f32 + 68.
        } else {
            strip + 14.
        };
        let top = controls.min(canvas.height() * 0.4);
        let room = canvas.size() - vec2(8., top);
        let mut best = (0., 1, Vec2::ZERO);
        for cols in 1..=count {
            let rows = count.div_ceil(cols);
            let cell = room / vec2(cols as f32, rows as f32);
            let quality =
                cell.x.min(cell.y) * (0.7 + 0.3 * cell.x.min(cell.y) / cell.x.max(cell.y));
            if cell.x.min(cell.y) >= 24. && quality > best.0 {
                best = (quality, cols, cell);
            }
        }
        let (_, cols, cell) = best;
        if cell == Vec2::ZERO {
            return;
        }
        for (i, r) in self.prefs.refs.iter_mut().enumerate() {
            let col = i % cols;
            let row = i / cols;
            let size = (cell - Vec2::splat(8.)).min(Vec2::splat(8192.));
            r.size = size.into();
            r.position = (vec2(8., top) + cell * vec2(col as f32, row as f32)).into();
            r.basis = canvas.size().into();
        }
    }
    pub(super) fn reference_board(&mut self, ctx: &Context, canvas: Rect) {
        if !canvas.is_positive()
            || !canvas.is_finite()
            || canvas.width() < 110.
            || canvas.height() < 96.
        {
            return;
        }
        self.current_ref = self.current_ref.min(self.prefs.refs.len() - 1);
        if !self.prefs.hidden {
            self.tile_references(canvas);
            let current = self.current_ref;
            for i in (0..self.prefs.refs.len())
                .filter(|&i| i != current)
                .chain([current])
            {
                if self.prefs.single && i != current {
                    continue;
                }
                self.draw_reference(ctx, canvas, i);
            }
        }
        let count = self.prefs.refs.len();
        let origin = canvas.min + vec2(6., 6.);
        let tools = egui::Area::new("material-reference-tools".into())
            .order(egui::Order::Foreground)
            .movable(false)
            .fixed_pos(origin)
            .show(ctx, |ui| {
                let c = color(ui);
                egui::Frame::new()
                    .fill(c.sheet)
                    .stroke(Stroke::new(1., c.edge))
                    .corner_radius(11)
                    .inner_margin(4)
                    .show(ui, |ui| {
                        let size = if self.touch { 40. } else { 35. };
                        ui.spacing_mut().item_spacing = vec2(2., 2.);
                        if self.prefs.hidden || !self.board_tools {
                            if icon(ui, Icon::Image, "显示参考图与操作", false, size).clicked()
                            {
                                self.prefs.hidden = false;
                                self.board_tools = true;
                                self.dirty = true;
                            }
                            return;
                        }
                        let width = (canvas.width() - 30.).clamp(96., size * 13.);
                        ui.set_max_width(width);
                        ui.horizontal_wrapped(|ui| {
                            if icon(ui, Icon::Minus, "收起参考工具栏", false, size).clicked()
                            {
                                self.board_tools = false;
                            }
                            if icon(ui, Icon::Plus, "从文件添加参考图", false, size).clicked()
                            {
                                self.target(Action::Browse(Next::Reference));
                            }
                            if icon(ui, Icon::Folder, "从素材库选择", false, size).clicked() {
                                self.open = true;
                            }
                            if count > 1
                                && icon(
                                    ui,
                                    Icon::Grid2X2,
                                    "同时显示多张参考图",
                                    !self.prefs.single,
                                    size,
                                )
                                .clicked()
                            {
                                self.prefs.single = !self.prefs.single;
                                self.dirty = true;
                            }
                            if count > 1
                                && icon(
                                    ui,
                                    Icon::LayoutGrid,
                                    "平铺排列参考图",
                                    self.prefs.tiled_refs && !self.prefs.single,
                                    size,
                                )
                                .clicked()
                            {
                                self.prefs.tiled_refs = !self.prefs.tiled_refs || self.prefs.single;
                                self.prefs.single = false;
                                self.dirty = true;
                            }
                            if icon(ui, Icon::Pipette, "从参考图取色", self.pick, size).clicked()
                            {
                                self.pick = !self.pick;
                            }
                            let selected = &mut self.prefs.refs[self.current_ref];
                            if icon(
                                ui,
                                Icon::FlipHorizontal2,
                                "水平翻转",
                                selected.zoom.flipped,
                                size,
                            )
                            .clicked()
                            {
                                selected.zoom.flipped = !selected.zoom.flipped;
                                self.dirty = true;
                            }
                            if icon(ui, Icon::RotateCw, "旋转 90°", false, size).clicked() {
                                selected.zoom.rotation += std::f32::consts::FRAC_PI_2;
                                self.dirty = true;
                            }
                            if icon(ui, Icon::Maximize, "适应参考图窗口", false, size).clicked()
                            {
                                selected.zoom.recenter();
                                self.dirty = true;
                            }
                            if icon(ui, Icon::EyeOff, "隐藏参考图", false, size).clicked() {
                                self.prefs.hidden = true;
                                self.pick = false;
                                self.dirty = true;
                            }
                            if count > 1
                                && icon(ui, Icon::Trash2, "清除全部参考图", false, size).clicked()
                            {
                                self.form = Some(Form::ConfirmClearRefs);
                            }
                            if icon(ui, Icon::X, "移除当前参考图", false, size).clicked() {
                                self.prefs.refs.remove(self.current_ref);
                                self.current_ref = self.current_ref.saturating_sub(1);
                                self.dirty = true;
                                self.pick = false;
                                self.cancel_gesture();
                            }
                        });
                        if self.prefs.refs.is_empty() {
                            return;
                        }
                        let total = self.prefs.refs.len();
                        let r = &mut self.prefs.refs[self.current_ref];
                        ui.horizontal(|ui| {
                            let size = if self.touch { 35. } else { 29. };
                            if icon(ui, Icon::ZoomOut, "缩小", false, size).clicked() {
                                r.zoom.factor = (r.zoom.factor / 1.25).max(0.04);
                                self.dirty = true;
                            }
                            if icon(ui, Icon::ZoomIn, "放大", false, size).clicked() {
                                r.zoom.factor = (r.zoom.factor * 1.25).min(64.);
                                self.dirty = true;
                            }
                            ui.spacing_mut().slider_width = (width - 180.).clamp(34., 150.);
                            let alpha = ui.add(
                                egui::Slider::new(&mut r.zoom.alpha, 0.05..=1.).show_value(false),
                            );
                            if alpha.changed() {
                                self.reference_changed = true;
                            }
                            ui.small(format!("{:.0}%", 100. * r.zoom.alpha));
                            if width > 260. {
                                ui.small(format!("  {} / {}", self.current_ref + 1, total));
                            }
                        });
                        if self.prefs.refs.len() > 1 {
                            egui::ScrollArea::horizontal()
                                .id_salt("reference-film")
                                .max_width(width)
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        for (n, pin) in self.prefs.refs.iter().enumerate() {
                                            let Some(&i) = self.results.by_id.get(&pin.id) else {
                                                continue;
                                            };
                                            let (rect, response) = ui.allocate_exact_size(
                                                vec2(50., 44.),
                                                Sense::click(),
                                            );
                                            if let Some(visual) =
                                                self.cache.show(ui.ctx(), &self.cards[i], 128)
                                            {
                                                Zoom::default().paint(
                                                    ui.painter(),
                                                    rect.shrink(3.),
                                                    visual.display_size(&self.cards[i]),
                                                    &visual,
                                                );
                                            }
                                            if n == self.current_ref {
                                                ui.painter().rect_stroke(
                                                    rect,
                                                    6.,
                                                    Stroke::new(2., c.accent),
                                                    StrokeKind::Inside,
                                                );
                                            }
                                            if response
                                                .on_hover_text(&self.cards[i].title)
                                                .clicked()
                                            {
                                                self.current_ref = n;
                                            }
                                        }
                                    });
                                });
                        }
                    });
            });
        self.board_control = Some(tools.response.rect);
    }
    fn draw_reference(&mut self, ctx: &Context, canvas: Rect, index: usize) {
        let side = self
            .cache
            .reference_size(index == self.current_ref, self.prefs.refs.len());
        let pin = &mut self.prefs.refs[index];
        let rect = pin.rect(canvas);
        let Some(&item) = self.results.by_id.get(&pin.id) else {
            return;
        };
        let visual = self.cache.show(ctx, &self.cards[item], side);
        let selected = index == self.current_ref;
        let key = Id::new(("material-reference", &pin.id));
        let mut zoom = pin.zoom.clone();
        let mut delta = Vec2::ZERO;
        let mut resize = Vec2::ZERO;
        let mut activate = false;
        let mut changed = false;
        let mut sample = None;
        egui::Area::new(key)
            .order(egui::Order::Middle)
            .movable(false)
            .fixed_pos(rect.min)
            .show(ctx, |ui| {
                let (actual, response) =
                    ui.allocate_exact_size(rect.size(), Sense::click_and_drag());
                let control = Rect::from_min_size(actual.max - Vec2::splat(25.), Vec2::splat(25.));
                let handle = ui.interact(control, key.with("resize"), Sense::drag());
                let c = color(ui);
                if handle.dragged() {
                    resize = handle.drag_delta();
                    activate = true;
                } else if response.dragged() && !self.pick {
                    delta = response.drag_delta();
                    activate = true;
                }
                if response.clicked() || response.secondary_clicked() {
                    activate = true;
                }
                if crate::widgets::double(&response) {
                    zoom.recenter();
                    changed = true;
                }
                if response.hovered()
                    && let Some(at) = response.hover_pos()
                {
                    let wheel = ui.input(|i| i.raw_scroll_delta.y);
                    if wheel != 0. {
                        zoom.move_view(actual, at, at, (wheel * 0.003).exp(), 0.);
                        activate = true;
                        changed = true;
                    }
                }
                if let Some(visual) = &visual {
                    let raw = visual.display_size(&self.cards[item]);
                    let mut shown = zoom.clone();
                    if delta != Vec2::ZERO {
                        shown.alpha = 0.43;
                    }
                    shown.paint(ui.painter(), actual, raw, visual);
                    if self.pick
                        && (response.dragged() || response.clicked())
                        && let Some(at) = response.interact_pointer_pos()
                        && let Some(uv) = zoom.uv(actual, raw, at)
                    {
                        sample = visual.color(uv);
                    }
                } else {
                    ui.painter()
                        .rect_filled(actual, 4., c.sheet.gamma_multiply(0.9));
                    ui.painter().text(
                        actual.center(),
                        Align2::CENTER_CENTER,
                        self.cache
                            .failure(&self.cards[item], side)
                            .unwrap_or("载入参考图…"),
                        FontId::proportional(12.),
                        c.sub,
                    );
                }
                let rim = if selected && self.board_tools {
                    c.accent
                } else {
                    C::BLACK.gamma_multiply(0.4)
                };
                ui.painter()
                    .rect_stroke(actual, 1., Stroke::new(1., rim), StrokeKind::Inside);
                if selected || handle.hovered() {
                    for gap in [6., 11., 16.] {
                        ui.painter().line_segment(
                            [actual.max - vec2(gap, 2.), actual.max - vec2(2., gap)],
                            Stroke::new(2., rim),
                        );
                    }
                }
            });
        if activate {
            self.current_ref = index;
            self.board_tools = true;
        }
        if let Some(rgb) = sample {
            self.target(Action::Pick(rgb));
        }
        if changed {
            self.prefs.refs[index].zoom = zoom;
            self.reference_changed = true;
        }
        if delta != Vec2::ZERO {
            self.shift_reference(index, delta);
        }
        if resize != Vec2::ZERO {
            self.prefs.tiled_refs = false;
            let size = (rect.size() + resize)
                .max(vec2(90., 72.))
                .min(canvas.size());
            self.prefs.refs[index].size = size.into();
            self.reference_changed = true;
        }
        if self.form.is_none() {
            self.viewports.push((Target::Reference(index), rect));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tiled_references_fit_after_rotation_and_manual_motion_exits_tiling() {
        let folder = tempfile::tempdir().unwrap();
        let mut shelf = Shelf::new(folder.path());
        shelf.cards = Library::samples(&shelf.book);
        shelf.reindex();
        let ids: Vec<_> = shelf
            .cards
            .iter()
            .take(12)
            .map(|c| c.id().to_owned())
            .collect();
        shelf.pin(&ids).unwrap();
        assert!(shelf.prefs.tiled_refs);
        for size in [vec2(380., 720.), vec2(1280., 740.), vec2(720., 1024.)] {
            let canvas = Rect::from_min_size(pos2(20., 38.), size);
            shelf.tile_references(canvas);
            let mut occupied: Vec<Rect> = Vec::new();
            for r in &mut shelf.prefs.refs {
                let rect = r.rect(canvas);
                assert!(canvas.contains_rect(rect) && r.valid());
                assert!(!occupied.iter().any(|other| other.intersects(rect)));
                occupied.push(rect);
            }
        }
        shelf.shift_reference(0, vec2(20., 52.));
        assert!(!shelf.prefs.tiled_refs);
        let old = shelf.prefs.refs[0].position;
        let small = Rect::from_min_size(pos2(12., 24.), vec2(352., 664.));
        shelf.tile_references(small);
        assert_eq!(shelf.prefs.refs[0].position, old);
        assert!(small.contains_rect(shelf.prefs.refs[0].rect(small)));
    }
}
