//! The menu, toolbar, physical keys and touch bindings use one dispatcher.
//! Availability is explicit so a command cannot be displayed as functional
//! just because a legacy binding or translated title exists.
use crate::{desk::Desk, shell::Mode};
use mousedraw_canvas::{Blend, Layer, PaintMode, Selection, Tool};

fn command_mode(code: u16) -> Option<PaintMode> {
    use Blend::*;
    const ORDER: [Blend; 27] = [
        Normal,
        Multiply,
        Darken,
        ColorBurn,
        Lighten,
        Screen,
        ColorDodge,
        Add,
        Overlay,
        SoftLight,
        HardLight,
        Difference,
        Exclusion,
        Hue,
        Saturation,
        Color,
        Luminosity,
        Dissolve,
        LinearBurn,
        DarkerColor,
        LighterColor,
        VividLight,
        LinearLight,
        PinLight,
        HardMix,
        Subtract,
        Divide,
    ];
    match code {
        441..=467 => Some(PaintMode::Color(ORDER[usize::from(code - 441)])),
        468 => Some(PaintMode::Behind),
        469 => Some(PaintMode::Clear),
        _ => None,
    }
}

impl Desk {
    pub fn supports_command(&self, code: u16) -> bool {
        Self::tabs_supports(code)
            || matches!(code,52|310|318|347)
            || matches!(code,3..=5|9|10|136|137|139..=146|267)
            || Self::selection_supports(code)
            || Self::geometry_supports(code)
            || Self::paths_supports(code)
            || Self::guides_supports(code)
            || Self::retouch_supports(code)
            || Self::actions_supports(code)
            || Self::measure_supports(code)
            || Self::fill_supports(code)
            || matches!(code,380|382..=388|406..=412)
            || matches!(code,29..=43|113|114|119|164..=167)
            || self.supports_filter_command(code)
            || matches!(code,
            1|2|6..=8|11..=14|22..=28|96..=99|109..=111|115..=118|120..=133|135|138|153..=163
            |176..=183|190|209..=214|235..=242|259..=263|266|276|298|303..=309|311..=317
            |322..=327|373..=379|381|441..=469)
    }
    pub(crate) fn command_available(&self, code: u16) -> bool {
        if self.ai.modal()||self.repeat.active()||self.edits.modal()||self.actions.modal(){return false;}
        if self.retouch.editing()||self.retouch.modal()||self.history_tools.modal()||self.scaling.modal()||self.patterns.modal()||self.gradient.modal()||self.styles.modal()||self.bucket.modal(){return false;}
        if !self.supports_command(code) || self.input.contact.is_some() && !matches!(code, 26..=28)
        {
            return false;
        }
        if self.gallery.open && !matches!(code,1|2|11..=14|22..=25|237..=242) {
            return false;
        }
        true
    }
    pub(crate) fn run_command(&mut self, code: u16) -> bool {
        if !self.command_available(code) {return false;}
        // Layer-mask shortcuts must not accept an unfinished quick mask or
        // a selection path via the general selection_finish below.
        if matches!(code,130|131) && !self.can_edit_layer_mask(){return false;}
        if matches!(code,318|347){return self.ai_command(code);}
        if Self::actions_supports(code){return self.actions_command(code);}
        // Saving an original is an explicit file operation. Never capture
        // the source bytes or a destination in a reusable drawing action.
        if code != 142 { self.action_invoked(code); }
        if code==52&&!self.geometry.active(){return self.scale_command();}
        if Self::geometry_supports(code)||code==203{return self.geometry_command(code);}
        if self.geometry.active()&&!matches!(code,26..=28|209..=217|235..=238){return false;}
        if Self::guides_supports(code){return self.guides_command(code);}
        if Self::measure_supports(code){return self.measure_command(code);}
        if Self::retouch_supports(code){return self.retouch_command(code);}
        if Self::fill_supports(code){return self.fill_command(code);}
        if Self::paths_supports(code){return self.paths_command(code);}
        if (self.paths.busy()||self.paths.editing()||self.paths.modal())&&
            !matches!(code,26..=28|209..=217|235..=238|262|263|266) && !self.paths_finish(){return false;}
        if code==310{return self.style_command(code);}
        if Self::selection_supports(code){return self.selection_command(code);}
        if matches!(code,29..=208|319..=321) && !self.selection_finish(){return false;}
        if self.supports_filter_command(code){return self.filter_command(code);}
        if (96..=208).contains(&code) {
            self.finish_ink();
        }
        let p = self.view.rect.center();
        let title = self.shortcuts.title(code);
        match code {
            1 => self.new_project_dialog(),
            2 => self.file_picker(false),
            3 => self.delivery("place"),
            4 => self.delivery("placeEmbedded"),
            5 => self.delivery("placeLinked"),
            9 => self.delivery("export"),
            10 => self.delivery("exchange"),
            6 => self.save_project(),
            7 | 8 => self.project_copy(false, code == 7),
            11 => self.show_gallery(),
            12 => self.prompt_close(false),
            13 | 14 => self.next_project(code == 14),
            15..=21 => return self.tabs_command(code),
            22 => self.network_window(),
            23 => self.shell.settings = true,
            24 => self.shortcuts.settings(),
            25 => self.shortcuts.manual(),
            26 | 28 => self.undo(),
            27 => self.redo(),
            29..=43|113|114|119|164..=167=>return self.edit_command(code,self.selected_layers()),
            109 | 118 => {
                self.shell.action_title = if code == 109 {
                    format!("图层 {}", self.editor.doc().layers.len() + 1)
                } else {
                    self.editor.doc().active_layer().name.clone()
                };
                self.shell.action_dialog = Some(code);
            }
            111 | 120 | 127 | 132 | 176..=179 => {
                let prev = self.editor.doc().selection.clone();
                let last = self.shell.last_selection.clone();
                let res = self.editor.edit(title, |d| {
                    let size = d.dimensions();
                    match code {
                        111 => {
                            let id = d.next_id();
                            let index = d.active_index().ok_or("未找到活动图层")?;
                            let mut l = Layer::empty(id, format!("图层 {}", d.layers.len() + 1));
                            l.parent = d.active_layer().parent;
                            d.layers.insert(index, l);
                            d.active = id;
                            d.edit_mask = false;
                            d.canonicalize()?;
                        }
                        120 => {
                            for l in &mut d.layers {
                                if !l.locked {
                                    l.clip = false;
                                }
                            }
                        }
                        127 => d.active_mut().visible = !d.active_layer().visible,
                        132 => {
                            if d.active_layer().mask.is_some() || d.active_layer().locked {
                                return Err("图层锁定或已有蒙版".into());
                            }
                            let mut s = Selection::from_alpha(size, &d.active_layer().pixels, 0);
                            s.invert();
                            s.install_mask(d.active_mut());
                            d.edit_mask = true;
                        }
                        176 => d.selection = Some(Selection::new(size, 65535)),
                        177 => {
                            d.selection.take().ok_or("没有选区")?;
                        }
                        178 => {
                            d.selection = Some(
                                last.filter(|m| m.size() == size)
                                    .ok_or("没有可恢复的选区")?,
                            )
                        }
                        179 => d
                            .selection
                            .get_or_insert_with(|| Selection::new(size, 0))
                            .invert(),
                        _ => unreachable!(),
                    }
                    Ok(())
                });
                if let Err(e) = res {
                    self.message = e;
                } else if matches!(code, 176..=179) && prev.is_some() {
                    self.shell.last_selection = prev;
                }
            }
            96..=99
            | 110
            | 115..=117
            | 121..=126
            | 128..=131
            | 133
            | 135
            | 138
            | 153..=163
            | 180..=183
            | 190 => {
                return self.layer_command(code);
            }
            209 => self.view.fit(),
            210 => self.view.gesture(p, p, 1. / self.ppp / self.view.zoom, 0.),
            211 | 212 => self
                .view
                .gesture(p, p, if code == 211 { 1.25 } else { 0.8 }, 0.),
            213 => self.view.mirror = !self.view.mirror,
            214 => self.view.gesture(p, p, 1., -self.view.radians),
            235 => self.focus = !self.focus,
            236 => {
                let next = !self.shell.options.tools;
                self.shell.options.tools = next;
                self.shell.options.rail = next;
            }
            237 => {
                if self.focus {
                    self.focus = false;
                    if self.shell.fullscreen {
                        self.fullscreen();
                    }
                } else if self.shell.fullscreen {
                    self.focus = true;
                } else {
                    self.fullscreen();
                }
            }
            238 => self.fullscreen(),
            239 => self.choose_layout(Mode::Tablet),
            240 => self.choose_layout(Mode::Float),
            241 => self.choose_layout(Mode::Sketch),
            242 => self.choose_layout(Mode::Desktop),
            136 => self.delivery("smart"),
            139 => self.delivery("smartCopy"),
            140 => self.delivery("smartEdit"),
            141 => self.delivery("smartReplace"),
            142 => self.delivery("smartExport"),
            143 => self.delivery("smartReset"),
            144 => self.delivery("smartUnpack"),
            145 => self.delivery("smartUpdate"),
            146 => self.delivery("smartEmbed"),
            137=>{
                if self.rasterize_smart(self.editor.doc().active){return true;}
                let doc=self.editor.doc();
                if crate::typography::is_text(doc.active_layer()){self.rasterize_text(doc.active);}
                else if mousedraw_canvas::effect::vector(doc.active_layer()){self.rasterize_path(doc.active);}
                else if mousedraw_canvas::effect::gradient(doc.active_layer()){
                    self.edit_pixels("栅格化填充图层",|doc,_|{
                        if !doc.editable(doc.active)||doc.active_layer().lock_pixels{return Err("请先解锁并显示填充图层".into());}
                        mousedraw_fill::detach(doc.active_mut())
                    });
                }
                else{self.message="请选择可栅格化的图层".into();}
            }
            267=>{
                if !self.selection_finish(){return false;}
                self.finish_ink();self.selection_tool_reset();self.input.clear_tools();
                self.input.extra=Some(267);self.shell.chooser=false;
            }
            259 => self.select_tool(Tool::Brush),
            260 => self.select_tool(Tool::Eraser),
            261 | 262 | 263 | 266 => {
                self.selection_tool_reset();
                self.input.clear_tools();
                self.input.picker = code == 261;
                self.input.pan_tool = code == 262;
                self.input.turn_tool = code == 263;
                self.input.zoom_tool = code == 266;
            }
            276 => self.select_tool(Tool::Smudge),
            298 => {
                self.catalogue
                    .remember(self.tool, &self.brushes[crate::desk::slot(self.tool)]);
                self.select_tool(Tool::Brush);
                let Some(brush) = self.catalogue.use_material_brush("base-0", self.tool) else {
                    return false;
                };
                self.brushes[0] = brush;
            }
            303 => {
                self.shell.transparent = false;
                std::mem::swap(&mut self.color, &mut self.background);
            }
            304 => {
                self.shell.transparent = false;
                self.color = [0; 3];
                self.background = [255; 3];
            }
            305 => self.shell.transparent = !self.shell.transparent,
            306..=309 if self.adjust_special_tip(code) => {}
            306 => self.brush_mut().size = (self.brush().size * 0.87).floor().max(1.),
            307 => self.brush_mut().size = (self.brush().size * 1.16).ceil().min(4096.),
            308 | 309 => {
                self.brush_mut().hardness =
                    (self.brush().hardness + if code == 308 { -0.25 } else { 0.25 }).clamp(0., 1.)
            }
            311 | 312 => self.step_brush(if code == 311 { -1 } else { 1 }),
            313 => {
                self.catalogue.name = self.catalogue.title[crate::desk::slot(self.tool)].clone();
                self.catalogue.studio = !self.catalogue.studio;
            }
            314 => self.brush_open = !self.brush_open,
            315 if self.shell.active_layout == Mode::Desktop => self.dock.toggle_color_editor(),
            315 => self.shell.palette = !self.shell.palette,
            316 => {
                self.shell.options.rail = true;
                self.panel = self.shell.active_layout==Mode::Desktop&&self.dock.show_layers()||!self.panel;
            }
            317 => self.history_open = !self.history_open,
            322 => self.finger_paint = !self.finger_paint,
            323 => self.shell.options.footer = !self.shell.options.footer,
            324 => self.controls.pressure_enabled = !self.controls.pressure_enabled,
            325 => self.shell.options.precise = !self.shell.options.precise,
            326 | 327 | 441..=469 if self.retouch_blend_command(code, command_mode(code)) => {}
            326 | 327 | 441..=469 => {
                let pen = self.input.ink_tool() && self.tool == Tool::Brush;
                let current = if pen {
                    self.brush().paint_mode.index()
                } else {
                    self.editor.doc().active_layer().blend as u32
                };
                let count = if pen { 29 } else { 27 };
                let next = match code {
                    326 => (current + 1) % count,
                    327 => (current + count - 1) % count,
                    _ => command_mode(code).unwrap().index(),
                };
                let mode = PaintMode::all().nth(next as usize).unwrap();
                if pen || next >= 27 {
                    self.select_tool(Tool::Brush);
                    self.brush_mut().paint_mode = mode;
                    self.shell.transparent = false;
                } else if let PaintMode::Color(m) = mode {
                    self.finish_ink();
                    if let Err(e) = self.editor.edit("混合模式", |d| {
                        if d.active_layer().locked {
                            return Err("图层已锁定".into());
                        }
                        d.active_mut().blend = m;
                        d.active_mut().passthrough = false;
                        Ok(())
                    }) {
                        self.message = e;
                    }
                }
            }
            373..=379 => {
                if code == 375 && self.shell.active_layout == Mode::Desktop && !self.shell.palette {
                    self.panel = true;
                    self.shell.options.rail = true;
                    self.dock.swatches();
                } else {
                    self.dock.color_page(code);
                    self.shell.palette = true;
                }
            }
            380|382..=388|406..=412 => self.history_command(code),
            381 => {
                self.finish_ink();
                self.open_generated(
                    self.editor.snapshot().1,
                    format!("{} - 当前状态", self.projects.current.title),
                );
            }
            _ => return false,
        }
        self.context.request_repaint();
        true
    }
    pub fn command_menu(&mut self, ui: &mut egui::Ui, codes: impl IntoIterator<Item = u16>) {
        for code in codes {
            if code == 0 {
                ui.separator();
                continue;
            }
            if !self.supports_command(code) {
                continue;
            }
            let label = if code == 36 { "清除" } else { self.shortcuts.title(code) };
            let key = self.shortcuts.label(code);
            if ui
                .add(egui::Button::new(label).shortcut_text(key))
                .clicked()
            {
                self.run_command(code);
                ui.close_menu();
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migration_table_and_live_dispatch_agree() {
        let d = Desk::new(Default::default(), false, None);
        let mut wired = 0;
        for row in include_str!("../../../docs/commands.tsv").lines().skip(1) {
            let id = row.split_once('\t').unwrap().0;
            let code = id[1..].parse().unwrap();
            let status = row.rsplit_once('\t').unwrap().1;
            let found = d.supports_command(code);
            assert_eq!(
                found,
                matches!(status, "已接入·待验收" | "已验收"),
                "{id} {status}"
            );
            wired += usize::from(found);
        }
        println!("命令接入数 {wired}");
    }
    #[test]
    fn choosing_pen_blend_does_not_edit_the_layer() {
        let mut d = Desk::new(Default::default(), false, None);
        for i in 441..=469 {
            assert!(d.run_command(i));
            assert_eq!(d.brush().paint_mode, command_mode(i).unwrap());
        }
        assert_eq!(d.editor.revision(), 0);
        assert_eq!(d.editor.doc().active_layer().blend, Blend::Normal);
        assert!(d.run_command(262));
        assert!(d.run_command(442));
        assert_eq!(d.editor.doc().active_layer().blend, Blend::Multiply);
        assert!(d.editor.can_undo());
    }
    #[test]
    fn unknown_and_excluded_commands_do_not_mutate_state() {
        let mut d = Desk::new(Default::default(), false, None);
        for code in [0, 389, 394, 421, 440, 470, 65535] {
            assert!(!d.run_command(code));
        }
        assert_eq!(d.editor.revision(), 0);
    }
}
