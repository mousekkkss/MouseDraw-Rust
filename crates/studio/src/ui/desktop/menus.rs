//! Shared main menus for windowed, compact and tablet workspaces.
use super::*;
use mousedraw_edits::geometry::Basis;

pub(in crate::ui) const MENUS: [&str; 8] = [
    "文件", "编辑", "图像", "图层", "选择", "滤镜", "视图", "窗口",
];

impl Desk {
    fn menu_file(&mut self, ui: &mut Ui) {
        self.project_menu(ui);
        self.command_menu(ui, [3, 4, 5, 9, 10, 11]);
        ui.menu_button("导出",|ui|{
            if ui.button(format!("快速导出为 {}",self.interchange.quick_name())).clicked(){
                self.delivery("quick");ui.close_menu();
            }
            if self.has_embedded_source() && ui.button("另存内嵌原件…").clicked() {
                self.delivery("sourceOriginal");
                ui.close_menu();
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
            if self.android && ui.button("从旧版恢复工程副本…").clicked(){
                self.browse_legacy_android();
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
        ui.menu_button("自动", |ui| self.command_menu(ui, [405,401,402,403,404]));
        self.command_menu(ui, [66,169,0,23,24,25]);
        if ui.button("退出").clicked() {
            self.prompt_close(true);
            ui.close_menu();
        }
    }
    fn workspace_menu(&mut self, ui: &mut Ui) {
        if self.shell.active_layout == Mode::Desktop {
            self.dock_tab_menu(ui);
        } else {
            self.command_menu(ui, [316, 354, 414, 315]);
        }
        self.command_menu(ui, [0, 317,314,313,401,318,347,0,106,310,406,296]);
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

    fn edit_menu(&mut self, ui: &mut Ui) {
        self.command_menu(ui, [26,27,317]);
        ui.menu_button("快照与历史", |ui| self.command_menu(ui,[380,381,382,383,384,0,28]));
        self.command_menu(ui, [0,29,30,31,32]);
        self.system_image_menu(ui);
        ui.menu_button("选择性粘贴", |ui| self.command_menu(ui, 33..=35));
        self.command_menu(ui, [0,36,42,44,43,38,39,387]);
        ui.menu_button("其他填充与清除", |ui| self.command_menu(ui,[40,41,388,37,116]));
        self.command_menu(ui,[0,102,103,107,0,45,52,51]);
        ui.menu_button("变换", |ui| self.command_menu(ui, [46,47,48,49,50,53,54,55]));
        self.command_menu(ui, [56,57,0,313,395,396]);
        ui.menu_button("前景色与背景色", |ui| self.command_menu(ui, [303,304,305]));
        self.command_menu(ui, [24,23]);
    }
    fn image_menu(&mut self, ui: &mut Ui) {
        ui.menu_button("模式", |ui| self.command_menu(ui, [58,59]));
        self.command_menu(ui,[112]);
        ui.menu_button("调整", |ui| self.command_menu(ui,78..=95));
        self.command_menu(ui, [74,75,76,77,287]);
        ui.menu_button("分析", |ui| self.command_menu(ui,[354,357,358,398]));
        self.command_menu(ui, [0,60,61,62,63,64,65,67,68,70,0,73,72]);
        self.extra_turn(ui, "旋转 180°", Basis::Half);
        self.command_menu(ui, [71]);
        self.extra_turn(ui, "垂直翻转图像", Basis::FlipY);
        self.command_menu(ui, [0,97]);
        if ui.button("工程设置…").clicked() {
            self.projects.preferences_open = true;
            ui.close_menu();
        }
    }
    fn extra_turn(&mut self, ui: &mut Ui, label: &str, basis: Basis) {
        let ready = self.command_available(71) && !self.geometry.active();
        if ui.add_enabled(ready, egui::Button::new(label)).clicked() {
            self.turn_image(basis);
            ui.close_menu();
        }
    }
    fn view_menu(&mut self, ui: &mut Ui) {
        self.command_menu(ui,[209,210,211,212,213,214,0,397,399,400,0,215,216,217]);
        ui.menu_button("参考线与网格",|ui|self.command_menu(ui,218..=229));
        self.command_menu(ui,[230]);
        ui.menu_button("尺规吸附",|ui|self.command_menu(ui,231..=234));
        self.command_menu(ui,[69,0,235,236,237,238]);
        ui.menu_button("界面布局",|ui|self.command_menu(ui,239..=242));
    }
    pub(in crate::ui) fn menu_body(&mut self, ui: &mut Ui, name: &str) {
        let size = ui.ctx().screen_rect().size();
        let width = (size.x - 28.).clamp(120., 281.);
        let height = (size.y - 72.).max(64.);
        ui.set_width(width);
        ui.set_max_height(height);
        ui.style_mut().spacing.scroll.floating = false;
        ui.spacing_mut().item_spacing = vec2(4., 1.);
        ui.spacing_mut().button_padding = vec2(9., 4.);
        ui.spacing_mut().interact_size.y = if self.android { 36. } else { 28. };
        egui::ScrollArea::vertical()
            .id_salt(("workbench-menu", name))
            .auto_shrink([false, true])
            .max_height(height)
            .show(ui, |ui| {
                // Keep the thumb clear of submenu arrows and shortcut text.
                ui.set_width(width - 9.);
                match name {
                    "文件" => self.menu_file(ui),
                    "编辑" => self.edit_menu(ui),
                    "图像" => self.image_menu(ui),
                    "图层" => self.layer_menu(ui),
                    "选择" => self.selection_menu(ui),
                    "滤镜" => {
                        self.command_menu(ui, [320, 0, 319, 321]);
                        ui.menu_button("模糊画廊", |ui| self.command_menu(ui,348..=353));
                        self.command_menu(ui, [0, 287, 284, 286]);
                    }
                    "视图" => self.view_menu(ui),
                    "窗口" => self.workspace_menu(ui),
                    _ => {}
                }
            });
    }
}

#[cfg(test)]
impl Desk {
    pub(super) fn note_menu(&self, name: &'static str, rect: Rect) {
        self.context.data_mut(|m| m.insert_temp(egui::Id::new(("menu-test", name)), (self.frame_count,rect)));
    }
    pub(crate) fn desktop_menu_example(&mut self, name: &'static str, frame: u64) {
        use crate::{Event, Phase, Pointer, Source};
        let phase = match frame {
            6 => Phase::Hover,
            7 => Phase::Down,
            8 => Phase::Up,
            _ => return,
        };
        let (_,rect) = self.context.data(|m| m.get_temp::<(u64,Rect)>(egui::Id::new(("menu-test",name))))
            .expect("missing menu trigger");
        let pos = rect.center();
        assert!(self.context.screen_rect().contains(pos));
        self.event(Event::Pointer(Pointer {
            id: 93, source: Source::Mouse, phase, x: pos.x*self.ppp, y: pos.y*self.ppp,
            pressure: 1., tilt_x: 0., tilt_y: 0., azimuth: 0.,
            time_us: 400000 + frame * 16000, buttons: u32::from(phase == Phase::Down),
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn inspect(s: &Shape, expected: &str) -> Option<egui::Pos2> {
        match s {
            Shape::Text(t) if t.galley.text() == expected => Some(t.pos + t.galley.size() * 0.5),
            Shape::Vec(shapes) => shapes.iter().find_map(|s| inspect(s, expected)),
            _ => None,
        }
    }
    fn visible(out: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
        out.shapes.iter().find_map(|s| inspect(&s.shape, label).filter(|p| s.clip_rect.contains(*p)))
    }
    fn frame(d: &mut Desk) -> egui::FullOutput {
        d.run(Duration::from_secs_f64(d.now + 0.017)).0
    }
    fn open(d: &mut Desk, menu: &'static str) -> egui::FullOutput {
        for n in 0..13 {
            d.desktop_menu_example(menu,n);
            frame(d);
        }
        frame(d)
    }
    #[test]
    fn scroll_to_last_image_action_while_canvas_stays_still() {
        let mut d=Desk::new(Default::default(),false,None);
        d.size=[1024,480];
        d.choose_layout(Mode::Desktop);
        let start=open(&mut d,"图像");
        let p=visible(&start,"自动颜色").expect("top of Image popup");
        assert!(visible(&start,"垂直翻转图像").is_none());
        let zoom=d.view.zoom;
        for _ in 0..8 {
            d.event(crate::Event::Scroll{x:p.x,y:p.y,dx:0.,dy:-105.});
            frame(&mut d);
        }
        for _ in 0..18{frame(&mut d);}
        assert_eq!(d.view.zoom,zoom);
        assert!(visible(&frame(&mut d),"垂直翻转图像").is_some());
        assert!(!d.editor.can_undo());
    }
    #[test]
    fn overflow_exposes_all_sections_in_split_screen_and_direct_filter_at_tablet_width() {
        for w in [430,759,760,989] {
            let mut d=Desk::new(Default::default(),false,None);
            d.size=[w,655];
            d.choose_layout(Mode::Desktop);
            let out=open(&mut d,"工作台菜单");
            for section in MENUS {assert!(visible(&out,section).is_some(),"{w} {section}");}
            let filter = d.context.data(|m|m.get_temp::<(u64,Rect)>(egui::Id::new(("menu-test","滤镜"))));
            assert_eq!(filter.is_some(),w>=760);
        }
    }
}
