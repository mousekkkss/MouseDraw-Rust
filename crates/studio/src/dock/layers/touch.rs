use super::*;
use egui::{Area, ScrollArea, Vec2};

impl LayerPanel {
    fn touch_range(&mut self,desk:&mut Desk,rows:&[LayerId],id:LayerId){
        let active=desk.editor.doc().active;
        let project=desk.projects.current.key;
        let anchor=self.touch.range
            .filter(|&(key,from,last)| key==project && active==last && self.selected.contains(&from))
            .map_or(active,|(_,from,_)|from);
        let Some(to)=rows.iter().position(|&key|key==id) else{return;};
        let from=rows.iter().position(|&key|key==anchor).unwrap_or(to);
        self.selected.clear();
        self.selected.extend(rows[from.min(to)..=from.max(to)].iter().copied().filter(|&key|key!=PAPER));
        self.touch.range=Some((project,rows[from],id));
        desk.activate_panel_layer(id,true);
    }

    pub(in crate::dock) fn tablet(&mut self, ui: &mut Ui, desk: &mut Desk, r: Rect, c: Chrome,pending:&mut Option<crate::dock::Jump>) {
        let mut tools = section(
            ui,
            "touch-layer-actions",
            cell(r.left(), r.top(), r.width(), 51.),
        );
        let bar = &mut tools;
        let commands = [
            ("搜索图层", Icon::Search),
            ("图层独立编辑", Icon::Focus),
            ("多选图层", Icon::CheckCheck),
            ("新建调整图层",Icon::Contrast),
            ("建立图层组", Icon::FolderPlus),
            ("图层操作", Icon::Ellipsis),
            ("新建图层", Icon::Plus),
        ];
        let unit = (r.width() - 8.) / commands.len() as f32;
        for (i, (tip, symbol)) in commands.into_iter().enumerate() {
            let b = cell(
                r.left() + 5. + unit * i as f32,
                r.top() + 6.,
                unit - 5.,
                38.,
            );
            let active = i==0&&self.search||i==1&&desk.projects.current.layer_view||i==2&&self.multi||i==6;
            let hit = c.icon(bar, b, tip, symbol, if i == 6 { 20. } else { 18. }, active);
            if i==6 {self.add_button(bar,desk,hit,pending);}
            else if i==3{Self::adjustment_menu(bar,&hit,pending);}
            else if i == 5 {
                popup(bar, "layer-operations", &hit, |ui| {
                    ScrollArea::vertical()
                        .max_height((ui.ctx().screen_rect().height() - 190.).max(100.))
                        .show(ui, |ui| self.menu(ui, desk));
                });
            } else if hit.clicked() {
                match i {
                    0 => self.toggle_search(),
                    1=>desk.toggle_layer_view(),
                    2=>self.toggle_multi(desk),
                    4=>self.run(desk,Action::Group),
                    _=>{}
                }
            }
        }
        let mut start = r.top() + 51.;
        if self.search||self.filtering(){
            self.filter_line(ui,cell(r.left()+10.,start,r.width()-20.,31.),c);
            start+=38.;
        }
        if self.isolated.is_some(){
            if ui.put(cell(r.left()+9.,start,r.width()-18.,34.),egui::Button::new("隔离图层　×　解除隔离").fill(c.pink)).clicked(){self.isolated=None;}
            start+=38.;
        }
        let rows = cell(r.left() + 7., start, r.width() - 14., r.bottom() - start);
        self.touch_list(ui, desk, rows, c, false);
    }
    pub(in crate::dock) fn strip(&mut self, ctx: &Context, desk: &mut Desk, c: Chrome) {
        if desk.creative_rail_hidden(){return}
        let s = ctx.screen_rect();
        let w = if s.width() < 580. { 54. } else { 69. };
        let h = (55. + (desk.editor.doc().layers.len() + 1) as f32 * (w - 3.))
            .min((s.height() - 65.).max(42.));
        let x = if desk.controls.left_handed {
            s.left()
        } else {
            s.right() - w
        };
        let p = pos2(x, s.top() + 54.);
        let size = vec2(w, h);
        Area::new("sketch-layer-strip".into())
            .fixed_pos(p)
            .movable(false)
            .fade_in(false)
            .default_size(size)
            .constrain(false)
            .show(ctx, |ui| {
                let r = Rect::from_min_size(ui.min_rect().min, size);
                ui.set_min_size(size);
                ui.painter().rect_filled(r, 8., if desk.creative_active(){crate::creative::BASE}else{c.mist});
                if c.icon(
                    ui,
                    cell(x + 2., r.top() + 1., w - 4., 39.),
                    "新建图层",
                    Icon::Plus,
                    20.,
                    false,
                )
                .clicked()
                {
                    self.run(desk, Action::Add);
                }
                self.touch_list(
                    ui,
                    desk,
                    cell(r.left() + 3., r.top() + 42., w - 6., h - 45.),
                    c,
                    true,
                );
            });
    }
    fn touch_list(&mut self, ui: &mut Ui, desk: &mut Desk, area: Rect, c: Chrome, strip: bool) {
        if area.width() < 18. || area.height() < 12. {
            return;
        }
        let mut list = section(ui, "touch-rows", area);
        let rows=self.row_ids(desk.editor.doc(),strip);
        if !strip{
            if self.search||self.filtering(){
                end(ui,cell(area.right()-98.,area.top()-if self.isolated.is_some(){76.}else{38.},67.,31.),&rows.len().to_string(),12.,c.sub);
            }
            self.select_result(desk,&rows);
        }
        let height = if strip { area.width() + 3. } else { 74. };
        if rows.is_empty() {
            center(
                ui,
                cell(area.left(), area.top(), area.width(), 36.),
                "没有匹配的图层",
                13.,
                c.sub,
            );
        }
        let manual=self.touch.prepare(desk,&list,area,strip);
        let mut scroll=ScrollArea::vertical()
            .auto_shrink([false, false])
            .id_salt("tablet-layers")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
        if let Some(y)=manual{scroll=scroll.vertical_scroll_offset(y);}
        let scrolled=scroll.show_rows(&mut list, height, rows.len(), |ui, range| {
                for i in range {
                    let id = rows[i];
                    let paper = id == PAPER;
                    let (area, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                    let r = area.shrink2(vec2(0., 1.8)).translate(self.touch.shift(id));
                    let doc = desk.editor.doc();
                    let Some(layer) = doc.layer(id).or_else(|| paper.then(|| doc.active_layer()))
                    else {
                        continue;
                    };
                    let visible = if paper {
                        doc.paper.is_some()
                    } else {
                        layer.visible
                    };
                    let name = if paper { paper::title(doc) } else { layer.name.as_str() };
                    let on = doc.active == id || self.selected.contains(&id);
                    let eye = if strip&&desk.creative_active(){
                        let side=(r.width()*0.53).clamp(23.,32.);
                        cell(r.right()-side,r.top(),side,side)
                    }else if strip {
                        cell(r.right() - 21., r.top(), 21., 19.)
                    } else {
                        cell(r.right() - 41., r.top() + 6., 38., r.height() - 12.)
                    };
                    let main = if strip {
                        r
                    } else {
                        cell(r.left(), r.top(), r.width() - 43., r.height())
                    };
                    let response = ui.interact(main, ui.id().with(("pick", id)), Sense::click());
                    if !strip {
                        ui.painter().rect(
                            r,
                            13.,
                            if on {
                                c.pink
                            } else if response.hovered() {
                                c.hover
                            } else {
                                c.field
                            },
                            Stroke::new(
                                1.,
                                if on {
                                    c.accent.gamma_multiply(0.36)
                                } else {
                                    C::TRANSPARENT
                                },
                            ),
                            StrokeKind::Inside,
                        );
                    }
                    if !strip&&!paper&&let Some(color)=classify::swatch(layer.tag){
                        ui.painter().rect_filled(cell(r.left()+2.,r.top()+10.,3.,r.height()-20.),1.,color);
                    }
                    let sz = if strip {
                        r.width().min(r.height()) - 2.
                    } else {
                        48.
                    };
                    let thumb = if strip {
                        Rect::from_center_size(r.center(), Vec2::splat(sz))
                    } else {
                        cell(r.left() + 8., r.center().y - sz / 2., sz, sz)
                    };
                    let mut tx = thumb.right() + 11.;
                    if !paper&&paper::reference(layer)&&!strip{
                        glyph(ui,cell(tx,r.center().y-18.,17.,30.),Icon::Scan,15.,c.accent);tx+=19.;
                    }
                    let quick=!strip&&!paper&&self.touch.quick==Some(id);
                    self.touch.rows.push(swipe::Row{id,body:main,thumb,eye,can_sort:!paper&&!layer.locked&&!layer.lock_position});
                    let mut is_mask = false;
                    if paper {
                        let [r, g, b, a] =
                            rgba8(doc.paper.or_else(||paper::hidden(doc)).unwrap_or([65535; 4]));
                        let tint = C::from_rgba_unmultiplied(r, g, b, a);
                        ui.painter().circle(
                            thumb.center(),
                            (sz * 0.4).min(19.),
                            tint,
                            Stroke::new(1., c.edge),
                        );
                    } else if layer.group {
                        glyph(
                            ui,
                            thumb,
                            if layer.expanded {
                                Icon::FolderOpen
                            } else {
                                Icon::Folder
                            },
                            23.,
                            c.sub,
                        );
                    } else {
                        self.thumbs(
                            ui,
                            desk,
                            thumb,
                            layer,
                            (false, !strip && on && !doc.edit_mask),
                            c,
                        );
                    }
                    if !paper && !strip && !quick && r.width() > 249. && layer.mask.is_some() {
                        let mask = thumb.translate(vec2(55., 0.));
                        self.thumbs(ui, desk, mask, layer, (true, doc.edit_mask && on), c);
                        if !layer.mask_enabled {
                            ui.painter().line_segment([mask.left_top(),mask.right_bottom()],
                                Stroke::new(1.5,c.accent));
                        }
                        tx = mask.right() + 11.;
                        is_mask = response.interact_pointer_pos().is_some_and(|p| mask.contains(p));
                    }
                    if !visible {
                        ui.painter()
                            .rect_filled(thumb, 1., C::from_black_alpha(138));
                    }
                    self.touch.highlight(ui,id,r,c);
                    if quick{self.quick_strip(ui,desk,id,r,c);continue;}
                    let tint = if on {
                        c.accent
                    } else if visible {
                        c.text
                    } else {
                        c.grip
                    };
                    if strip {
                        if on {
                            ui.painter().rect_stroke(
                                r,
                                3.,
                                Stroke::new(2., c.accent),
                                StrokeKind::Inside,
                            );
                        }
                        ui.painter()
                            .rect_filled(eye.shrink(2.), 5., C::from_black_alpha(90));
                    } else {
                        let blend = cell(eye.left() - 50., r.center().y - 18., 50., 36.);
                        let title = cell(tx, r.center().y - 22., blend.left() - tx, 24.);
                        if self.edit.as_ref().is_some_and(|a| a.id == id) {
                            self.rename(ui, desk, title);
                        } else {
                            label(ui, title, name, 13.5, tint);
                            let info = if paper {
                                "背景".to_owned()
                            } else if !visible {
                                "隐藏".into()
                            } else {
                                format!(
                                    "{}{:.0}%",
                                    if layer.clip { "剪贴 · " } else { "" },
                                    percent(layer.opacity)
                                )
                            };
                            label(ui, title.translate(vec2(0., 22.)), &info, 11.5, c.sub);
                            if paper || layer.locked {
                                glyph(ui, blend, Icon::Lock, 14., c.sub);
                            } else {
                                center(
                                    ui,
                                    blend,
                                    if layer.blend == Blend::Normal {
                                        "N"
                                    } else {
                                        layer.blend.name()
                                    },
                                    12.,
                                    tint,
                                );
                            }
                        }
                    }
                    let eye_hit = ui.interact(eye, ui.id().with(("show", id)), Sense::click());
                    glyph(
                        ui,
                        eye,
                        if self.multi&&!strip&&!paper {
                            if on{Icon::Check}else{Icon::Square}
                        }else if visible { Icon::Eye } else { Icon::EyeOff },
                        if strip&&!desk.creative_active() { 12. } else { 17. },
                        if strip { C::WHITE } else { tint },
                    );
                    if !paper && (eye_hit.secondary_clicked() || (eye_hit.clicked()
                        && (!self.multi||strip) && release_keys(ui,eye).alt)){
                        self.touch.range=None;
                        self.solo_layer(desk,id);
                        continue;
                    }
                    if eye_hit.clicked() {
                        self.touch.range=None;
                        if self.multi&&!strip&&!paper{
                            self.toggle_member(desk,id);
                            continue;
                        }
                        self.solo=None;
                        edit(desk, "切换图层显示", |doc| {
                            set_visible(
                                doc,
                                &Sweep {
                                    show: !visible,
                                    previous: i,
                                    ids: HashSet::from([id]),
                                },
                            )
                        });
                        continue;
                    }
                    if response.clicked() || response.secondary_clicked() {
                        let pt = response.interact_pointer_pos();
                        let keys=release_keys(ui,main);
                        let primary=response.clicked() && !paper;
                        if primary && (keys.ctrl || keys.command) {
                            self.touch.quick=None;
                            desk.load_layer_alpha(id,is_mask,keys);
                            continue;
                        }
                        if primary && is_mask{
                            self.touch.range=None;
                            self.selected.clear();
                            desk.activate_panel_layer(id,true);
                            desk.editor.edit_mask(true);
                            if keys.shift{self.run(desk,Action::Mask);}
                            continue;
                        }
                        if primary && !is_mask && keys.shift {
                            self.touch_range(desk,&rows,id);
                            continue;
                        }
                        self.touch.range=None;
                        if paper {
                            desk.paper_dialog(if paper::has_paper(desk.editor.doc()){97}else{96},false);
                        } else if self.multi && !strip || primary && keys.alt && !is_mask {
                            self.toggle_member(desk,id);
                        } else {
                            let (old,_) = desk.activate_panel_layer(id,true);
                            let folder = desk.editor.doc().layer(id).is_some_and(|l| l.group);
                            self.selected.clear();
                            desk.editor.edit_mask(is_mask);
                            if folder && pt.is_some_and(|p| thumb.contains(p)) {
                                edit(desk, "折叠图层组", |doc| {
                                    doc.active_mut().expanded = !doc.active_layer().expanded
                                });
                            } else if strip && old == id {
                                if desk.creative_active(){self.run(desk,Action::Options);}
                                else{desk.panel = true;}
                            } else if !strip && pt.is_some_and(|p| p.x >= eye.left() - 50.) {
                                self.run(desk, Action::Options);
                            } else if crate::widgets::double(&response) && !strip {
                                if crate::typography::is_text(desk.editor.doc().active_layer()){
                                    desk.edit_text(id);
                                }else if !is_mask&&mousedraw_canvas::effect::gradient(desk.editor.doc().active_layer()){
                                    desk.gradient_command(0);
                                }else if mousedraw_canvas::effect::adjustment(desk.editor.doc().active_layer()){
                                    desk.edit_adjustment();
                                }else{self.run(desk, Action::Rename);}
                            }
                        }
                    }
                    if !paper {
                        response.context_menu(|ui| self.menu(ui, desk));
                    }
                }
            });
        self.touch.offset=scrolled.state.offset.y;
        self.touch.max_offset=(scrolled.content_size.y-scrolled.inner_rect.height()).max(0.);
        self.finish_thumbnail(desk,ui);
        self.thumbs.retain(|_, t| t.used == desk.frame_count);
    }
}
