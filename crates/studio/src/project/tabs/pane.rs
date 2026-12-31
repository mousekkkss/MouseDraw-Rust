use super::*;
use preview::SourceView;

#[derive(Clone, Copy)]
pub(super) struct Geometry {
    pub main: Rect,
    pub other: Rect,
    pub grip: Rect,
    pub main_title: Rect,
    pub other_title: Rect,
}

impl Split {
    fn limit(self, bounds: Rect) -> f32 {
        match self.axis {
            Axis::Columns => (122. / bounds.width()).min(0.46),
            Axis::Rows => (104. / bounds.height()).min(0.46),
        }
    }
    pub(super) fn geometry(self, bounds: Rect, touch: bool) -> Option<Geometry> {
        if !bounds.is_positive() || !bounds.is_finite() {
            return None;
        }
        let gap = if touch { 14. } else { 7. };
        let head = if touch { 38. } else { 34. };
        let min = self.limit(bounds);
        let amount = self.portion.clamp(min, 1. - min);
        let (mut a, mut b, mut grip) = (bounds, bounds, bounds);
        match self.axis {
            Axis::Columns => {
                let x = bounds.left() + bounds.width() * amount;
                a.max.x = x - gap / 2.;
                b.min.x = x + gap / 2.;
                grip.min.x = a.max.x;
                grip.max.x = b.min.x;
            }
            Axis::Rows => {
                let y = bounds.top() + bounds.height() * amount;
                a.max.y = y - gap / 2.;
                b.min.y = y + gap / 2.;
                grip.min.y = a.max.y;
                grip.max.y = b.min.y;
            }
        }
        if a.width().min(b.width()) < 95. || a.height().min(b.height()) < head + 44. {
            return None;
        }
        let split_title = |mut r: Rect| {
            let mut title = r;
            title.max.y = r.top() + head;
            r.min.y = title.max.y;
            (title, r)
        };
        let (main_title, main) = split_title(if self.second_active { b } else { a });
        let (other_title, other) = split_title(if self.second_active { a } else { b });
        Some(Geometry {
            main,
            other,
            grip,
            main_title,
            other_title,
        })
    }
}

/// Preserve the paper-space point under each viewport's center. Relative
/// coordinates keep matching subjects aligned across different page sizes.
pub(super) fn synchronize(source: &View, target: &mut View) {
    if !source.rect.is_positive()
        || !target.rect.is_positive()
        || source.size.x <= 0.
        || source.size.y <= 0.
    {
        return;
    }
    let at = source.document(source.rect.center()).to_vec2() / source.size;
    if !at.is_finite() {
        return;
    }
    target.zoom = source.zoom;
    target.radians = source.radians;
    target.fitted = false;
    target.pan = Vec2::ZERO;
    target.pan = target.rect.center() - target.screen((at * target.size).to_pos2());
}

fn title(ui: &Ui, r: Rect, text: &str, active: bool) {
    if r.width() < 10. {
        return;
    }
    let c = Chrome::from_visuals(ui.visuals());
    let painter = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    painter.text(
        r.left_center() + vec2(8., 0.),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(12.5),
        if active { c.accent } else { c.text },
    );
}

impl Desk {
    fn other_camera(&self) -> Option<View> {
        let s = self.projects.tabs_ui.split?;
        if let Some(camera) = s.twin {
            return Some(camera);
        }
        let tab = self.projects.tabs.iter().find(|t| t.file.key == s.key)?;
        tab.resident().then_some(tab.view)
    }
    fn save_camera(&mut self, camera: View) {
        let Some(s) = &mut self.projects.tabs_ui.split else {
            return;
        };
        if let Some(twin) = s.twin.as_mut() {
            *twin = camera;
        } else if let Some(tab) = self.projects.tabs.iter_mut().find(|t| t.file.key == s.key) {
            tab.view = camera;
        }
    }
    fn select_secondary(&mut self) {
        if self.tab_interaction_locked() {
            return;
        }
        let Some(s) = self.projects.tabs_ui.split else {
            return;
        };
        if s.twin.is_some() {
            self.projects.tabs_ui.swap = true;
        } else {
            self.choose_tab(s.key);
        }
        self.context.request_repaint();
    }
    pub fn cancel_split_gesture(&mut self) {
        self.projects.tabs_ui.contacts = Default::default();
    }
    pub fn split_pointer(&mut self, p: Pointer, pos: Pos2) -> bool {
        if p.source != Source::Finger || !pos.is_finite() {
            return false;
        }
        if self.focus || self.gallery.open {
            self.cancel_split_gesture();
            return false;
        }
        let Some(split) = self.projects.tabs_ui.split else {
            return false;
        };
        let Some(rect) = self.projects.tabs_ui.outside else {
            return false;
        };
        if p.phase == Phase::Down {
            if self.materials.modal()
                || self.shell.settings
                || self.shortcuts.modal()
                || self.catalogue.studio
                || self.tab_interaction_locked()
                || self.input.ui.is_some()
                || self.catalogue.pen_open
                || self.shell.action_dialog.is_some()
                || self.shell.adjust.modal()
                || self
                    .context
                    .layer_id_at(pos)
                    .is_some_and(|l| l.order > egui::Order::Background)
                || self.other_camera().is_none()
            {
                return false;
            }
            let g = &mut self.projects.tabs_ui.contacts;
            if !rect.contains(pos) {
                return !g.points.is_empty();
            }
            if g.points.len() >= 2 {
                return true;
            }
            if g.points.is_empty() {
                g.moved = 0.;
                g.multiple = false;
            } else {
                g.multiple = true;
            }
            g.points.insert(p.id, pos);
            return true;
        }
        let g = &mut self.projects.tabs_ui.contacts;
        let Some(&from) = g.points.get(&p.id) else {
            return false;
        };
        if p.phase == Phase::Move {
            g.moved += from.distance(pos);
            let anchor = g
                .points
                .iter()
                .find(|(id, _)| **id != p.id)
                .map(|(_, p)| *p);
            g.points.insert(p.id, pos);
            if let Some(mut camera) = self.other_camera() {
                if let Some(anchor) = anchor {
                    let a = from - anchor;
                    let b = pos - anchor;
                    if a.length() > 4. && b.length() > 4. {
                        camera.gesture(
                            anchor + a * 0.5,
                            anchor + b * 0.5,
                            b.length() / a.length(),
                            b.angle() - a.angle(),
                        );
                    }
                } else {
                    camera.gesture(from, pos, 1., 0.);
                }
                if split.sync {
                    synchronize(&camera, &mut self.view);
                }
                self.save_camera(camera);
                self.context.request_repaint();
            }
        } else if matches!(p.phase, Phase::Up | Phase::Cancel | Phase::Leave) {
            g.points.remove(&p.id);
            if p.phase == Phase::Up
                && g.points.is_empty()
                && !g.multiple
                && g.moved + from.distance(pos) < 7.
                && rect.contains(pos)
            {
                self.select_secondary();
            }
        }
        true
    }
    fn divider(&mut self, ui: &mut Ui, bounds: Rect, split: &mut Split) -> Option<Geometry> {
        let touch = self.android || self.shell.active_layout == crate::shell::Mode::Tablet;
        let mut pieces = split.geometry(bounds, touch)?;
        let hit = ui.interact(
            pieces.grip,
            ui.id().with("view-divider"),
            Sense::click_and_drag(),
        );
        if crate::widgets::double(&hit) {
            split.portion = 0.5;
        } else if hit.dragged()
            && let Some(pos) = hit.interact_pointer_pos()
        {
            let fraction = match split.axis {
                Axis::Columns => (pos.x - bounds.left()) / bounds.width(),
                Axis::Rows => (pos.y - bounds.top()) / bounds.height(),
            };
            let min = split.limit(bounds);
            split.portion = fraction.clamp(min, 1. - min);
        }
        if hit.dragged() || crate::widgets::double(&hit) {
            pieces = split.geometry(bounds, touch)?;
            self.context.request_repaint();
        }
        let c = Chrome::from_visuals(ui.visuals());
        let hot = hit.hovered() || hit.dragged();
        let (cursor, size) = match split.axis {
            Axis::Columns => (egui::CursorIcon::ResizeHorizontal, vec2(2., 24.)),
            Axis::Rows => (egui::CursorIcon::ResizeVertical, vec2(24., 2.)),
        };
        if hot {
            ui.ctx().set_cursor_icon(cursor);
        }
        ui.painter().rect_filled(pieces.grip, 0., c.mist);
        ui.painter().rect_filled(
            Rect::from_center_size(pieces.grip.center(), size),
            2.,
            if hot { c.accent } else { c.grip },
        );
        Some(pieces)
    }

    fn split_headers(
        &mut self,
        ui: &Ui,
        layout: Geometry,
        split: Split,
        other: &mut View,
    ) -> (bool, bool) {
        let c = Chrome::from_visuals(ui.visuals());
        let active = layout.main_title;
        let peer = layout.other_title;
        ui.painter().rect_filled(active, 0., c.sheet);
        ui.painter().rect_filled(peer, 0., c.mist);
        ui.painter().hline(
            active.x_range(),
            active.bottom() - 1.,
            Stroke::new(2., c.accent),
        );
        let cell = |r: Rect, n: f32| {
            let side = r.height() - 2.;
            Rect::from_center_size(
                pos2(r.right() - (n + 0.5) * side - 2., r.center().y),
                Vec2::splat(side),
            )
        };
        let exit = c
            .icon(ui, cell(active, 0.), "退出并排视图", Icon::X, 15., false)
            .clicked();
        let mut reserved = 1.;
        if active.width() > 114. {
            if c.icon(
                ui,
                cell(active, 1.),
                "同步缩放、位置和旋转",
                Icon::RefreshCw,
                15.,
                split.sync,
            )
            .clicked()
            {
                self.tabs_command(21);
            }
            reserved = 2.;
        }
        if active.width() > 214. {
            if c.icon(
                ui,
                cell(active, 2.),
                "切换并排方向",
                Icon::PanelLeft,
                15.,
                split.axis == Axis::Rows,
            )
            .clicked()
                && let Some(s) = &mut self.projects.tabs_ui.split
            {
                s.axis = if split.axis == Axis::Columns {
                    Axis::Rows
                } else {
                    Axis::Columns
                };
                ui.ctx().request_repaint();
            }
            reserved = 3.;
        }
        let mut label = active;
        label.max.x = cell(active, reserved - 1.).left();
        let suffix = if active.width() > 290. {
            format!(" · {:.0}%", 100. * self.view.zoom)
        } else {
            String::new()
        };
        title(
            ui,
            label,
            &format!("{}{}", self.projects.current.title, suffix),
            true,
        );

        let mut changed = false;
        let mut controls = 1.;
        if c.icon(ui, cell(peer, 0.), "适应副画布", Icon::Maximize, 15., false)
            .clicked()
        {
            other.fit();
            changed = true;
        }
        if peer.width() > 182. {
            for (n, name, symbol, factor) in [
                (1., "放大副画布", Icon::ZoomIn, 1.2),
                (2., "缩小副画布", Icon::ZoomOut, 1. / 1.2),
            ] {
                if c.icon(ui, cell(peer, n), name, symbol, 15., false)
                    .clicked()
                {
                    let center = other.rect.center();
                    other.gesture(center, center, factor, 0.);
                    changed = true;
                }
            }
            controls = 3.;
        }
        if peer.width() > 286. {
            if c.icon(ui, cell(peer, 3.), "旋转副画布", Icon::RotateCw, 15., false)
                .clicked()
            {
                let center = other.rect.center();
                other.gesture(center, center, 1., std::f32::consts::FRAC_PI_2);
                changed = true;
            }
            controls = 4.;
        }
        let mut label = peer;
        label.max.x = cell(peer, controls - 1.).left();
        let name = if split.twin.is_some() {
            "新视图"
        } else {
            self.projects
                .tabs
                .iter()
                .find(|t| t.file.key == split.key)
                .map_or("副画布", |t| &t.file.title)
        };
        let text = if peer.width() > 240. {
            format!("{name} · {:.0}%", 100. * other.zoom)
        } else {
            name.to_owned()
        };
        title(ui, label, &text, false);
        let select = ui
            .interact(label, ui.id().with("other-project-title"), Sense::click())
            .on_hover_text("切换到此画布")
            .clicked();
        if select {
            self.select_secondary();
        }
        (exit, changed)
    }

    pub fn split_ui(&mut self, ui: &mut Ui) -> Rect {
        let whole = ui.max_rect();
        self.projects.tabs_ui.outside = None;
        let Some(mut split) = self.projects.tabs_ui.split else {
            return whole;
        };
        let mut bounds = whole;
        if matches!(
            self.shell.active_layout,
            crate::shell::Mode::Float | crate::shell::Mode::Sketch
        ) {
            // The floating tab strip is an overlay at logical y=61. Keep
            // the title bars and both painting surfaces clear of its hits.
            let top = if self.projects.tabs.is_empty() {
                61.
            } else {
                99.
            };
            bounds.min.y = bounds.top().max(ui.ctx().screen_rect().top() + top);
        }
        let Some(layout) = self.divider(ui, bounds, &mut split) else {
            self.cancel_split_gesture();
            return whole;
        };
        self.projects.tabs_ui.split = Some(split);
        let mut rect = layout.main;
        if self.rulers {
            rect.min += vec2(20., 20.);
        }
        self.view.layout(rect);
        self.fit_around_controls(rect);
        let primary = self.view;
        let camera = self.other_camera();
        let mut other = camera.unwrap_or(primary);
        let twin = split.twin.is_some();
        let dimensions = if twin {
            self.editor.doc().dimensions()
        } else if let Some(tab) = self.projects.tabs.iter().find(|t| t.file.key == split.key)
            && let Body::Live(editor) = &tab.body
        {
            editor.doc().dimensions()
        } else {
            [1, 1]
        };
        if other.size != vec2(dimensions[0] as f32, dimensions[1] as f32) {
            other = View::new(dimensions);
        }
        other.layout(layout.other);
        if split.sync {
            synchronize(&primary, &mut other);
        }
        let (exit, mut changed) = self.split_headers(ui, layout, split, &mut other);
        if exit {
            self.leave_split();
            ui.ctx().request_repaint();
            return whole;
        }
        if camera.is_none() {
            ui.painter().text(
                layout.other.center(),
                Align2::CENTER_CENTER,
                "正在唤醒工程…",
                FontId::proportional(13.),
                ui.visuals().text_color(),
            );
            return layout.main;
        }
        self.projects.tabs_ui.outside = Some(layout.other);
        let hit = ui.interact(
            layout.other,
            ui.id().with("other-project"),
            Sense::click_and_drag(),
        );
        if hit.hovered()
            && let Some(pos) = hit.hover_pos()
        {
            let (dy, rotate) =
                ui.input(|i| (i.raw_scroll_delta.y.clamp(-250., 250.), i.modifiers.alt));
            if dy != 0. {
                let (factor, angle) = if rotate {
                    (1., (-dy.signum() * 5.).to_radians())
                } else {
                    ((dy * 0.0016).exp(), 0.)
                };
                other.gesture(pos, pos, factor, angle);
                changed = true;
            }
        }
        if hit.dragged() {
            let center = other.rect.center();
            other.gesture(center, center + hit.drag_delta(), 1., 0.);
            changed = true;
        } else if hit.clicked() {
            self.select_secondary();
        }
        if changed && split.sync {
            synchronize(&other, &mut self.view);
        }
        self.save_camera(other);
        let budget = if self.limit_previews() {
            8
        } else if self.android {
            24
        } else {
            48
        };
        let budget = ((budget as usize) << 20).min(self.resources.limits.bytes() / 3);
        let pool = self.resources.queue();
        let editor = if twin {
            &self.editor
        } else if let Some(tab) = self.projects.tabs.iter().find(|t| t.file.key == split.key)
            && let Body::Live(editor) = &tab.body
        {
            editor.as_ref()
        } else {
            return layout.main;
        };
        let lut=self.filters.display_lut(editor.doc());
        let source = SourceView {
            lut:lut.clone(),
            doc: editor.doc(),
            key: split.key,
            revision: editor.revision(),
            view: &other,
            editing: editor.drawing() || twin && self.paint.busy(),
            max_side: self.max_texture,
            budget,
            pool,
        };
        let status = self.projects.tabs_ui.preview.draw(ui, source);
        let painter = ui.painter().with_clip_rect(layout.other);
        if twin {
            self.paint.paint(
                &painter,
                &other,
                editor.doc(),
                self.prediction,
                self.refresh,
                lut.as_ref(),
            );
        }
        if let Some(text) = status {
            let c = Chrome::from_visuals(ui.visuals());
            let galley = painter.layout_no_wrap(text, FontId::proportional(12.), c.text);
            let corner = layout.other.left_bottom() + vec2(7., -galley.size().y - 11.);
            painter.rect_filled(
                Rect::from_min_size(corner, galley.size() + vec2(12., 6.)),
                4.,
                c.sheet.gamma_multiply(0.94),
            );
            painter.galley(corner + vec2(6., 3.), galley, c.text);
        }
        layout.main
    }
}
