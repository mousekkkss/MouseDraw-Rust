use super::*;
use crate::dock::workspace::{Edge,Sizes};
use egui::{SidePanel, TopBottomPanel};

const TOOLS: [(u16, Icon); 40] = [
    (259, Icon::Brush),
    (260, Icon::Eraser),
    (261, Icon::Pipette),
    (269, Icon::PaintBucket),
    (264, Icon::Move),
    (262, Icon::Hand),
    (271, Icon::SquircleDashed),
    (272, Icon::Lasso),
    (328, Icon::CircleDashed),
    (273, Icon::Wand),
    (270, Icon::Blend),
    (267, Icon::Type),
    (339, Icon::Minus),
    (274, Icon::Square),
    (340, Icon::Circle),
    (341, Icon::Star),
    (342, Icon::ArrowUpRight),
    (343, Icon::Shapes),
    (268, Icon::Crop),
    (276, Icon::Fingerprint),
    (344, Icon::Droplets),
    (345, Icon::Triangle),
    (275, Icon::Stamp),
    (346, Icon::LayoutGrid),
    (277, Icon::Sun),
    (278, Icon::Moon),
    (279, Icon::Bandage),
    (280, Icon::BrushCleaning),
    (281, Icon::SquircleDashed),
    (293, Icon::MousePointer2),
    (294, Icon::Pencil),
    (288, Icon::PenTool),
    (289, Icon::MousePointer2),
    (290, Icon::MousePointer),
    (385, Icon::History),
    (386, Icon::Paintbrush),
    (283, Icon::Waves),
    (266, Icon::ZoomIn),
    (347, Icon::Scan),
    (263, Icon::RotateCw),
];

fn rule(ui: &Ui, x: f32, r: Rect, h: f32) {
    ui.painter().vline(
        x,
        (r.center().y - h * 0.5)..=(r.center().y + h * 0.5),
        Stroke::new(1., color(ui).edge),
    );
}
fn line(ui: &Ui, r: Rect) {
    ui.painter().hline(
        r.x_range(),
        r.bottom() - 0.5,
        Stroke::new(1., color(ui).edge),
    );
}
impl Desk {
    pub(super) fn menu_file(&mut self, ui: &mut Ui) {
        self.project_menu(ui);
        self.command_menu(ui, [3, 4, 5, 9, 10, 11]);
        ui.menu_button("导出",|ui|{
            if ui.button(format!("快速导出为 {}",self.interchange.quick_name())).clicked(){
                self.delivery("quick");ui.close_menu();
            }
            for (label,id) in [("导出为…","export"),("存储为 Web 所用格式…","exportWeb"),
                ("导出图层…","exportLayers"),("批量导出…","batchExport"),("导出设置…","exportSettings")]{
                if ui.button(label).clicked(){self.delivery(id);ui.close_menu();}
            }
        });
        ui.menu_button("多工程与视图", |ui| self.command_menu(ui, 13..=21));
        ui.menu_button("导入", |ui| {
            if ui.button("笔刷…").clicked() {
                self.catalogue.import_next = true;
                self.requests.push(Request::Open);
                ui.close_menu();
            }
            if ui.button("迁移本机笔刷备份…").clicked() {
                self.catalogue.migration_next = true;
                self.requests.push(Request::Open);
                ui.close_menu();
            }
            if ui.button("添加到素材库…").clicked() {
                self.import_material();
                ui.close_menu();
            }
            if ui.button("悬浮参考图…").clicked() {
                self.reference_from_file();
                ui.close_menu();
            }
        });
        if ui.button("退出").clicked() {
            self.prompt_close(true);
            ui.close_menu();
        }
    }
    fn workspace_menu(&mut self, ui: &mut Ui) {
        self.command_menu(ui, [313, 314, 315, 316, 317, 0, 318, 347]);
        if ui.button("素材库    F8").clicked() {
            self.materials.open = true;
            ui.close_menu();
        }
        if ui.button("悬浮参考图…").clicked() {
            self.reference_from_file();
            ui.close_menu();
        }
        ui.separator();
        ui.checkbox(&mut self.shell.options.tools, "显示工具栏");
        ui.checkbox(&mut self.shell.options.rail, "显示面板");
        ui.checkbox(&mut self.shell.options.footer, "显示状态栏");
        ui.checkbox(&mut self.shell.options.overlay, "浮动面板");
        if ui.button("还原面板位置").clicked() {
            self.reset_panels();
            ui.close_menu();
        }
        ui.separator();
        ui.checkbox(&mut self.timing.open, "绘画性能");
        ui.checkbox(&mut self.resources.settings, "内存与暂存盘");
        if ui.button("笔与触摸…").clicked() {
            self.catalogue.pen_open = true;
            ui.close_menu();
        }
        self.command_menu(ui, [22, 23, 24, 25]);
    }
    fn menu_body(&mut self, ui: &mut Ui, name: &str) {
        ui.set_min_width(183.);
        ui.spacing_mut().item_spacing = vec2(5., 3.);
        match name {
            "文件" => self.menu_file(ui),
            "编辑" => {
                self.command_menu(ui, 26..=55);
                ui.separator();
                self.command_menu(ui, [116, 0, 303, 304, 305, 0, 313, 24, 23]);
            }
            "图像" => {
                self.command_menu(ui, 56..=73);
                ui.menu_button("调整",|ui|self.command_menu(ui,78..=95));
                self.command_menu(ui,74..=77);
                self.command_menu(ui, [97, 381]);
                if ui.button("工程设置…").clicked() {
                    self.projects.preferences_open = true;
                    ui.close_menu();
                }
            }
            "图层" => self.layer_menu(ui),
            "选择" => self.selection_menu(ui),
            "滤镜" => self.command_menu(ui, [319, 320, 321]),
            "视图" => {
                self.command_menu(ui, 209..=238);
                ui.separator();
                self.command_menu(ui, 239..=242);
            }
            "窗口" => self.workspace_menu(ui),
            _ => {}
        }
    }
    fn desktop_title(&mut self, ui: &mut Ui) {
        let r = ui.max_rect();
        let c = color(ui);
        let w = r.width();
        let y = r.center().y;
        self.back_to_library(ui, cell(r.left() + 12., y - 17., 97., 34.), false);
        rule(ui, r.left() + 112., r, 32.);
        let menus = [
            "文件", "编辑", "图像", "图层", "选择", "滤镜", "视图", "窗口",
        ];
        let mut x = r.left() + 125.;
        let width = if w < 937. { 41. } else { 48. };
        let mut menu_ui = section(
            ui,
            "main-menu",
            cell(x, y - 16., width * menus.len() as f32 + 15., 32.),
        );
        let menu_count = if w < 815. {
            4
        } else if w < 930. {
            6
        } else {
            8
        };
        egui::menu::bar(&mut menu_ui, |ui| {
            ui.set_min_height(32.);
            ui.spacing_mut().item_spacing.x = 0.;
            ui.spacing_mut().button_padding = vec2((width - 26.) * 0.5, 5.);
            ui.spacing_mut().interact_size.y = 32.;
            for name in &menus[..menu_count] {
                if *name == "滤镜" && !self.supports_command(319) {
                    continue;
                }
                let resp = ui.menu_button(RichText::new(*name).size(13.).color(c.text), |ui| {
                    self.menu_body(ui, name)
                });
                x = resp.response.rect.right();
            }
            if menu_count < menus.len() {
                let more = ui.menu_button("•••", |ui| {
                    for name in &menus[menu_count..] {
                        if *name == "滤镜" && !self.supports_command(319) {
                            continue;
                        }
                        ui.menu_button(*name, |ui| self.menu_body(ui, name));
                    }
                });
                x = more.response.rect.right();
            }
        });
        let edge = r.right() - self.shell.window_width();
        let mut end = edge - 8.;
        if self.shell.window_width() > 0. {
            self.window_buttons(ui, r);
            rule(ui, end - 5., r, 32.);
            end -= 14.;
        }
        for (title, icon, active, enabled) in [
            ("设置", Icon::Settings2, self.shell.settings, true),
            ("界面布局", Icon::Tablet, self.shell.chooser, true),
            (
                "局域网同步",
                Icon::MonitorSmartphone,
                self.lan.active(),
                w > 893.,
            ),
            ("素材库", Icon::Library, self.materials.open, w > 890.),
            (
                "导出作品",
                Icon::Download,
                false,
                w > 906. && self.supports_command(9),
            ),
            ("保存工程", Icon::Save, self.editor.unsaved(), true),
        ] {
            if !enabled {
                continue;
            }
            if title=="素材库"&&w>1060.&&end-x>355.{
                end-=99.;
                let b=cell(end,y-16.,93.,32.);
                let mut panel=section(ui,"image-generation",b);
                let active=self.ai.visible();
                if active{panel.painter().rect_filled(b,4,C::from_rgb(162,30,51));}
                crate::dock::chrome::glyph(&panel,cell(b.left()+4.,y-12.,24.,24.),Icon::Sparkles,16.,if active{C::WHITE}else{c.sub});
                panel.painter().text(pos2(b.left()+30.,y),egui::Align2::LEFT_CENTER,"NovelAI",egui::FontId::proportional(13.),if active{C::WHITE}else{c.text});
                if panel.allocate_rect(b,egui::Sense::click()).on_hover_text("NovelAI 与 Rat Image AI").clicked(){self.run_command(318);}
            }
            end -= 35.;
            let b = cell(end, y - 16., 32., 32.);
            if title == "保存工程" {
                self.save_icon(&mut section(ui, "file-save", b));
            } else if c.icon(ui, b, title, icon, 16., active).clicked() {
                match title {
                    "设置" => self.shell.settings = true,
                    "界面布局" => self.shell.chooser = !self.shell.chooser,
                    "局域网同步" => self.network_window(),
                    "素材库" => self.materials.open = true,
                    "导出作品" => {
                        self.run_command(9);
                    }
                    _ => {}
                }
            }
        }
        end -= 9.;
        rule(ui, end, r, 18.);
        end -= 5.;
        for redo in [true, false] {
            end -= 34.;
            self.undo_icon(ui, cell(end, y - 15., 32., 30.), redo, 16.);
        }
        if self.interchange.psd_updated() && end-x>89. {
            end-=87.;
            if ui.put(cell(end,y-13.,83.,26.),egui::Button::new(RichText::new("PSD 有更新").color(c.accent))).clicked(){
                self.delivery("exchange");
            }
        }
        if end - x > 150. {
            let mut quick = section(
                ui,
                "quick-tools",
                cell(x + 6., y - 15., (end - x - 169.).clamp(30., 174.), 30.),
            );
            quick.horizontal(|ui| self.shortcut_bar(ui, false));
            x = quick.min_rect().right() + 6.;
        }
        let remaining = cell(x, y - 20., end - x, 40.);
        if remaining.is_positive() {
            self.window_drag(ui, remaining);
            let size = remaining.width().min(245.);
            let mid = r.center().x.clamp(
                remaining.left() + size / 2.,
                (remaining.right() - size / 2.).max(remaining.left() + size / 2.),
            );
            self.project_title(ui, cell(mid - size / 2., y - 16., size, 32.), false);
        }
        line(ui, r);
    }
    fn brush_card(&mut self, ui: &mut Ui, w: f32) {
        let c = color(ui);
        let i = slot(self.tool);
        let (r, hit) = ui.allocate_exact_size(vec2(w, 31.), Sense::click());
        ui.painter().rect(
            r,
            4.,
            if hit.hovered() {
                c.hover
            } else {
                self.shell.panel()
            },
            Stroke::new(1., c.edge),
            StrokeKind::Inside,
        );
        let sample = (w * 0.405).min(65.);
        self.catalogue.option_strip(
            ui,
            &self.brushes[i],
            cell(r.left() + 8., r.top() + 3., sample, 25.),
        );
        label(
            ui,
            cell(r.left() + sample + 17., r.top(), w - sample - 36., 31.),
            &self.catalogue.title[i],
            12.,
            c.text,
        );
        glyph(
            ui,
            cell(r.right() - 21., r.top(), 16., 31.),
            Icon::ChevronDown,
            12.,
            c.sub,
        );
        if hit.on_hover_text(&self.catalogue.title[i]).clicked() {
            self.brush_open = !self.brush_open;
        }
    }
    fn desktop_options(&mut self, ui: &mut Ui) {
        let c = color(ui);
        let bar = ui.max_rect();
        let width = bar.width();
        let wrap=bar.height()>=72.;
        let options=|ui:&mut Ui|{
            ui.spacing_mut().item_spacing.y=3.;
            ui.spacing_mut().item_spacing.x = if width > 1400. { 13. } else { 8. };
            if self.geometry.active()&&self.geometry_options(ui,false){return;}
            let name = self.tool_id();
            let symbol = TOOLS
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, v)| *v)
                .unwrap_or(Icon::Paintbrush);
            let (r, res) = ui.allocate_exact_size(
                vec2(if width > 1400. { 46. } else { 53. }, 32.),
                Sense::click(),
            );
            glyph(ui, cell(r.left(), r.top(), 20., 32.), symbol, 16., c.accent);
            label(
                ui,
                cell(r.left() + 25., r.top(), 50., 32.),
                self.shortcuts.title(name),
                13.,
                c.accent,
            );
            popup(ui, "toolbar-tools", &res, |ui| self.tool_menu(ui));
            sep(ui, 22.);
            if self.geometry_options(ui,false){return;}
            if self.input.picker||matches!(self.input.extra,Some(243..=246)){
                self.measure_options(ui);return;
            }
            if self.input.extra==Some(269){self.bucket_options(ui);return;}
            if self.input.extra==Some(270){self.gradient_options(ui);return;}
            if self.input.extra.is_some_and(Self::retouch_tool){
                self.retouch_options(ui);return;
            }
            if self.input.extra.is_some_and(Self::paths_tool){
                self.paths_options(ui);return;
            }
            if self.selection_tool_id().is_some(){
                self.selection_options(ui);
                return;
            }
            if self.input.extra==Some(267){
                if ui.button("添加文字").clicked(){
                    let p=self.view.document(self.view.rect.center());self.add_text([p.x,p.y]);
                }
                if crate::typography::is_text(self.editor.doc().active_layer()){
                    if ui.button("编辑文字…").clicked(){self.edit_text(self.editor.doc().active);}
                    if ui.button("栅格化图层").clicked(){self.run_command(137);}
                }
                return;
            }
            if self.input.picker {
                self.pick_options(ui);
                ui.checkbox(&mut self.input.pick_background, "取样为背景色");
                return;
            }
            if self.input.pan_tool || self.input.zoom_tool || self.input.turn_tool {
                for code in [209, 210, 211, 212, 213, 214, 215, 217] {
                    if ui.button(self.shortcuts.title(code)).clicked() {
                        self.run_command(code);
                    }
                }
                return;
            }
            self.brush_card(ui, if width < 960.&&!wrap { 125. } else { 158. });
            if (wrap||width>1040.) && self.tool == Tool::Brush {
                let mode = &mut self.brush_mut().paint_mode;
                egui::ComboBox::from_id_salt("brush-ink-mode")
                    .width(128.)
                    .selected_text(mode.name())
                    .show_ui(ui, |ui| {
                        for option in PaintMode::all() {
                            ui.selectable_value(mode, option, option.name());
                        }
                    })
                    .response
                    .on_hover_text("当前画笔混合模式");
            }
            let smudge = self.tool == Tool::Smudge;
            let extra = if matches!(
                self.shell.options.symmetry.base(),
                mousedraw_ink::Symmetry::Radial(_)
            ) {
                64.
            } else {
                0.
            };
            let trailing = if width > 1020. { 295. } else { 194. } + extra;
            let spacing = ui.spacing().item_spacing.x;
            let budget = if wrap{(ui.available_width()+width-trailing-60.).max(300.)}else{ui.available_width()-trailing};
            let count =
                ((budget / (154. + spacing)).floor() as usize).clamp(1, if smudge { 5 } else { 4 });
            let size = (budget / count as f32 - spacing).clamp(137., 224.);
            let b = self.brush_mut();
            let mut left = count;
            for (title, value, limits, unit) in [
                ("大小", &mut b.size, (1., 1000.), "px"),
                ("涂抹强度", &mut b.smudge_strength, (0., 1.), "%"),
                ("不透明度", &mut b.opacity, (0., 1.), "%"),
                ("防抖", &mut b.stabilization, (0., 1.), "%"),
                ("流量", &mut b.flow, (0., 1.), "%"),
            ] {
                if title == "涂抹强度" && !smudge {
                    continue;
                }
                if left == 0 {
                    break;
                }
                let (r, _) = ui.allocate_exact_size(vec2(size, 30.), Sense::hover());
                control(ui, r, title, value, limits, unit, false);
                left -= 1;
            }
            if icon(
                ui,
                Icon::PenTool,
                "压感开关",
                self.controls.pressure_enabled,
                31.,
            )
            .clicked()
            {
                self.run_command(324);
            }
            if icon(
                ui,
                Icon::SlidersHorizontal,
                "笔刷设置",
                self.catalogue.studio,
                31.,
            )
            .clicked()
            {
                self.run_command(313);
            }
            if wrap||ui.available_width() >= 91. + extra {
                self.symmetry(ui);
            }
            if ui.available_width() >= 90. {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (r, res) = ui.allocate_exact_size(vec2(89., 30.), Sense::click());
                    ui.painter().rect(
                        r,
                        4.,
                        if res.hovered() {
                            c.hover
                        } else {
                            self.shell.bar()
                        },
                        Stroke::new(1., c.edge),
                        StrokeKind::Inside,
                    );
                    glyph(
                        ui,
                        cell(r.left() + 5., r.top(), 24., 30.),
                        Icon::Pencil,
                        15.,
                        c.sub,
                    );
                    label(
                        ui,
                        cell(r.left() + 32., r.top(), 55., 30.),
                        "笔与触摸",
                        12.,
                        c.text,
                    );
                    if res.clicked() {
                        self.catalogue.pen_open = true;
                    }
                });
            }
        };
        if wrap{ui.horizontal_wrapped(options);}else{ui.horizontal_centered(options);}
    }
    fn desktop_tools(&mut self, ui: &mut Ui) {
        let c = color(ui);
        let r = ui.max_rect();
        let start = pos2(r.left() + 4., r.top() + 7.);
        let columns=Sizes::columns(r.width());
        let small=columns==1;
        let colors=if small{78.}else{56.};
        let area=cell(r.left(),r.top()+6.,r.width(),(r.height()-colors-9.).max(1.));
        let mut tools = section(ui, "toolbar", area);
        let tool = self.tool_id();
        let selected = C::from_rgb(166, 29, 48);
        egui::ScrollArea::vertical()
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .id_salt("left-tools")
            .auto_shrink([false, false])
            .show(&mut tools, |ui| {
                let len = TOOLS
                    .iter()
                    .filter(|(id, _)| self.supports_command(*id))
                    .count();
                let pitch=(area.width()-9.)/columns as f32;
                let height=if ui.ctx().screen_rect().height()<=690.{32.}else{34.};
                let gap=height+3.;
                let p=ui.min_rect().min+vec2(4.,1.);
                ui.set_min_height(gap*len.div_ceil(columns)as f32+5.);
                let mut at = 0;
                for (code, symbol) in TOOLS {
                    if !self.supports_command(code) {
                        continue;
                    }
                    let pos=p+vec2((at%columns)as f32*pitch,(at/columns)as f32*gap+if at>=columns{4.}else{0.});
                    let b=Rect::from_min_size(pos,vec2(pitch-1.,height));
                    at += 1;
                    let response = ui.interact(b, ui.id().with(code), Sense::click());
                    let active = code == tool;
                    if active || response.hovered() {
                        ui.painter()
                            .rect_filled(b, 4., if active { selected } else { c.hover });
                        if active {
                            let fill = cell(
                                b.left() + 1.,
                                b.center().y,
                                b.width() - 2.,
                                b.height() / 2. - 1.,
                            );
                            ui.painter().rect_filled(fill, 3., C::from_white_alpha(12));
                        }
                    }
                    let ink=if active { C::WHITE } else { c.text };
                    match code{
                        270=>{
                            let a=Rect::from_center_size(b.center(),vec2(16.,14.));
                            let mut mesh=egui::Mesh::default();
                            for p in [a.left_top(),a.left_bottom(),a.right_top(),a.right_bottom()]{
                                mesh.colored_vertex(p,if p.x==a.left(){C::WHITE}else{C::from_gray(28)});
                            }
                            mesh.add_triangle(0,1,2);mesh.add_triangle(1,2,3);
                            ui.painter().add(egui::Shape::mesh(mesh));
                            ui.painter().rect_stroke(a,1.,Stroke::new(1.,ink),egui::StrokeKind::Inside);
                        }
                        339=>{let v=vec2(6.3,-6.3);ui.painter().line_segment([b.center()-v,b.center()+v],Stroke::new(1.7,ink));}
                        _=>glyph(ui,b,symbol,17.7,ink),
                    }
                    if response.clicked() {
                        self.run_command(code);
                    }
                    if crate::widgets::double(&response) && matches!(code, 259 | 260 | 276) {
                        self.brush_open = true;
                    }
                    if response.secondary_clicked() && matches!(code, 259 | 260 | 276) {
                        self.run_command(code);
                        self.run_command(313);
                    }
                    if response.hovered() {
                        response.on_hover_text(format!(
                            "{}    {}",
                            self.shortcuts.title(code),
                            self.shortcuts.label(code)
                        ));
                    }
                }
            });
        let y = r.bottom() - colors;
        ui.painter()
            .hline(start.x..=r.right() - 5., y, Stroke::new(1., c.edge));
        for foreground in [false, true] {
            let base=if small{cell(r.center().x-16.,y+7.,23.,23.)}else{cell(r.center().x-30.,y+10.,26.,26.)};
            let square = if foreground {
                base
            } else {
                base.translate(vec2(10., 10.))
            };
            let [red, g, b] = if foreground {
                self.color
            } else {
                self.background
            };
            let hit = ui.interact(
                square,
                ui.id().with(("paint-color", foreground)),
                Sense::click(),
            );
            ui.painter().rect(
                square,
                3.,
                C::from_rgb(red, g, b),
                Stroke::new(1., if hit.hovered() { c.accent } else { c.edge }),
                StrokeKind::Outside,
            );
            if foreground && self.shell.transparent {
                ui.painter().line_segment(
                    [square.left_bottom(), square.right_top()],
                    Stroke::new(2., C::WHITE),
                );
            }
            if hit
                .on_hover_text(if foreground { "前景色" } else { "背景色" })
                .clicked()
            {
                self.shell.foreground = Some(foreground);
                self.shell.palette = true;
            }
        }
        if c.icon(
            ui,
            if small{cell(r.center().x-12.,y+44.,24.,27.)}else{cell(r.center().x+8.,y+16.,23.,25.)},
            "交换前后景色  X",
            Icon::ArrowLeftRight,
            14.,
            false,
        )
        .clicked()
        {
            self.run_command(303);
        }
        let edge = if self.controls.left_handed {
            r.left()
        } else {
            r.right() - 1.
        };
        ui.painter()
            .vline(edge, r.y_range(), Stroke::new(1., c.edge));
        self.dock.layout.sizes.divider(ui,Edge::Strip,r,r.width(),self.controls.left_handed,c);
    }
    pub(super) fn desktop_bars(&mut self, ctx: &Context) {
        TopBottomPanel::top("header")
            .exact_height(49.)
            .frame(frame(self.shell.panel(), 0, 0))
            .show(ctx, |ui| self.desktop_title(ui));
        let screen=ctx.screen_rect();
        let height=self.dock.layout.sizes.length(Edge::Top,screen,screen.height());
        TopBottomPanel::top("options")
            .exact_height(height)
            .frame(frame(self.shell.bar(),0,0))
            .show(ctx, |ui|{
                let r=ui.max_rect();
                let inner=r.shrink2(vec2(14.,3.));
                let mut body=section(ui,"desktop-options",inner);
                if inner.height()>=72.{
                    egui::ScrollArea::vertical().auto_shrink([false,false]).id_salt("option-rows").show(&mut body,|ui|self.desktop_options(ui));
                }else{self.desktop_options(&mut body);}
                self.dock.layout.sizes.divider(ui,Edge::Top,r,r.height(),false,color(ui));
            });
        self.tab_bar(ctx);
        if self.shell.options.footer {
            TopBottomPanel::bottom("status")
                .exact_height(35.)
                .frame(frame(self.shell.bar(), 12, 2))
                .show(ctx, |ui| self.status(ui));
        }
        if self.shell.options.tools {
            let tools = if self.controls.left_handed {
                SidePanel::right("tools")
            } else {
                SidePanel::left("tools")
            };
            tools
                .resizable(false)
                .show_separator_line(false)
                .exact_width(self.dock.layout.sizes.length(Edge::Strip,screen,screen.width()))
                .frame(frame(self.shell.bar(), 0, 0))
                .show(ctx, |ui| self.desktop_tools(ui));
        }
        if self.shell.options.rail {
            self.desktop_dock(ctx);
        }
    }
}
