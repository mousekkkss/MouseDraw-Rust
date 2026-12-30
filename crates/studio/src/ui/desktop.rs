use super::*;
use crate::dock::workspace::Edge;
mod status;
mod options;
pub(super) mod strip;
pub(super) mod menus;
use egui::{SidePanel, TopBottomPanel};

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
    pub(super) fn small_desktop_status(&mut self,ui:&mut Ui){
        let r=ui.max_rect();
        let c=color(ui);
        let wide=r.width()>=475.;
        let mut x=r.right();
        for (id,icon) in [(5,Icon::Maximize2),(0,Icon::FlipHorizontal2),(1,Icon::RotateCw),
            (2,Icon::Maximize),(3,Icon::ZoomIn),(4,Icon::ZoomOut)]{
            if !wide&&matches!(id,1|3|4){continue;}
            let (title,on)=match id{
                5=>("专注模式",self.focus),
                0=>("水平翻转",self.view.mirror),
                1=>("顺时针旋转",false),
                2=>("适合窗口",false),
                3=>("放大",false),
                _=>("缩小",false),
            };
            x-=29.;
            if c.icon(ui,cell(x,r.center().y-13.5,27.,27.),title,icon,16.,on).clicked(){
                let p=self.view.rect.center();
                match id{
                    5=>self.focus=!self.focus,
                    0=>self.view.mirror=!self.view.mirror,
                    1=>self.view.gesture(p,p,1.,15_f32.to_radians()),
                    2=>self.view.fit(),
                    3=>self.view.gesture(p,p,1.25,0.),
                    _=>self.view.gesture(p,p,0.8,0.),
                }
            }
        }
        x-=66.;
        let b=cell(x,r.center().y-12.,64.,24.);
        let zoom=ui.interact(b,ui.id().with("small-zoom"),Sense::click());
        if zoom.hovered(){ui.painter().rect_filled(b,4.,c.hover);}
        center(ui,b,&format!("{:.1}%",self.view.zoom*self.ppp*100.),12.,c.sub);
        if zoom.on_hover_text("原始像素").clicked(){
            self.view.gesture(self.view.rect.center(),self.view.rect.center(),1./self.view.zoom/self.ppp,0.);
        }
        let space=cell(r.left(),r.top(),(x-r.left()-4.).max(0.),r.height());
        self.status_fields(ui, space);
    }
    fn desktop_title(&mut self, ui: &mut Ui) {
        let r = ui.max_rect();
        let c = color(ui);
        let w = r.width();
        let y = r.center().y;
        let space=w-self.shell.window_width();
        let expanded = w >= 990.;
        let home = if w > 1290. { 97. } else { 50. };
        let offset = if w > 1280. { 12. } else { 6. };
        self.back_to_library(ui, cell(r.left()+offset,y-17.,home,34.),false);
        let rule_x = r.left()+offset+home+3.;
        rule(ui,rule_x,r,32.);
        let mut x = rule_x + if expanded { 10. } else { 5. };
        let pad = if w <= 1120. { 6. } else if w <= 1280. { 7. }
            else { (w * 0.0064).clamp(7., 13.) };
        let menu_width = if expanded { (27. + pad * 2.) * 8. + 7. }
            else if w >= 760. { 120. } else { 41. };
        let mut menu_ui = section(ui, "main-menu", cell(x, y - 16., menu_width, 32.));
        egui::menu::bar(&mut menu_ui, |ui| {
            ui.set_min_height(32.);
            ui.spacing_mut().item_spacing.x = 1.;
            ui.spacing_mut().button_padding = vec2(pad, 5.);
            ui.spacing_mut().interact_size.y = 32.;
            if !expanded {
                let more = ui.menu_button("    ", |ui| {
                    ui.set_min_width(172.);
                    for name in menus::MENUS {
                        ui.menu_button(name, |ui| self.menu_body(ui, name));
                    }
                });
                let rect = more.response.rect;
                glyph(ui, rect, Icon::Menu, 17., c.text);
                more.response.on_hover_text("工作台菜单");
                #[cfg(test)] self.note_menu("工作台菜单", rect);
                x = rect.right();
            }
            for name in menus::MENUS {
                if !expanded && !(w >= 760. && name == "滤镜") {continue;}
                let item = if expanded {name} else {"滤镜      "};
                let resp = ui.menu_button(RichText::new(item).size(13.).color(c.text), |ui| {
                    self.menu_body(ui, name)
                });
                if !expanded {
                    let b=resp.response.rect;
                    glyph(ui,cell(b.right()-22.,b.center().y-8.,17.,16.),Icon::ChevronDown,12.,c.sub);
                }
                #[cfg(test)] self.note_menu(name, resp.response.rect);
                x = resp.response.rect.right();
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
                space >= 520.,
            ),
            ("生成", Icon::Sparkles, self.ai.visible(), space >= 480.),
            ("素材库", Icon::Library, self.materials.open, w >= 1080. || (750.0..990.0).contains(&w)),
            (
                "导出作品",
                Icon::Download,
                false,
                space >= 410. && self.supports_command(9),
            ),
            ("保存工程", Icon::Save, self.editor.unsaved(), space>270.),
        ] {
            if !enabled {
                continue;
            }
            if title=="生成" {
                let full=w>=695. && end-x>318.;
                let width=if full {93.} else {54.};
                if end-x<width+155.{continue;}
                end-=width+6.;
                let b=cell(end,y-16.,width,32.);
                let mut panel=section(ui,"image-generation",b);
                let active=self.ai.visible();
                if active{panel.painter().rect_filled(b,4,C::from_rgb(162,30,51));}
                crate::dock::chrome::glyph(&panel,cell(b.left()+4.,y-12.,24.,24.),Icon::Sparkles,16.,if active{C::WHITE}else{c.sub});
                panel.painter().text(pos2(b.left()+30.,y),egui::Align2::LEFT_CENTER,if full{"NovelAI"}else{"AI"},egui::FontId::proportional(13.),if active{C::WHITE}else{c.text});
                if panel.allocate_rect(b,egui::Sense::click()).on_hover_text("NovelAI 与 Rat Image AI").clicked(){self.run_command(318);}
                continue;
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
            if end-x<36.{break;}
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
    pub(super) fn desktop_bars(&mut self, ctx: &Context) {
        TopBottomPanel::top("header")
            .exact_height(if ctx.screen_rect().height()<=690.{44.}else if self.android{54.}else{49.})
            .frame(frame(self.shell.panel(), 0, 0))
            .show(ctx, |ui| self.desktop_title(ui));
        let screen=ctx.screen_rect();
        let height=self.dock.layout.sizes.length(Edge::Top,screen,screen.height());
        TopBottomPanel::top("options")
            .exact_height(height)
            .frame(frame(self.shell.bar(),0,0))
            .show(ctx, |ui|{
                let r=ui.max_rect();
                self.option_strip(ui,r);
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
