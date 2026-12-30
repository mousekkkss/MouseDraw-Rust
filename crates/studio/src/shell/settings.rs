use super::{Mode, Theme};
use crate::{desk::Desk, dock::chrome::*, widgets::*};
use egui::{Button, Context, RichText, Sense, Stroke, Ui, vec2};
use lucide_icons::Icon;

impl Desk {
    pub(crate) fn outline_setting(&mut self, ui: &mut Ui) {
        let mut show = self.shell.options.brush_outline.unwrap_or(!self.android);
        if ui.checkbox(&mut show, "显示笔刷光标范围").changed() {
            self.shell.options.brush_outline = Some(show);
        }
    }
    pub(crate) fn layout_switch(&mut self, ui: &mut Ui) {
        let c = color(ui);
        let w = ui.available_width();
        let (bar, _) = ui.allocate_exact_size(vec2(w, 44.), Sense::hover());
        ui.painter().rect_filled(bar, 4., c.field);
        for (i, m) in Mode::ALL.into_iter().enumerate() {
            let r = cell(
                bar.left() + i as f32 * w / 4.,
                bar.top(),
                w / 4.,
                bar.height(),
            )
            .shrink(3.);
            let active = m == self.shell.options.layout;
            let hit = ui.interact(r, ui.id().with(("workspace", i)), Sense::click());
            if active || hit.hovered() {
                ui.painter()
                    .rect_filled(r, 3., if active { c.sheet } else { c.hover });
            }
            let s = if w > 305. {
                format!("{}布局", m.title())
            } else {
                m.title().into()
            };
            center(ui, r, &s, 12.5, if active { c.accent } else { c.sub });
            if hit.clicked() {
                self.choose_layout(m);
            }
        }
        if matches!(self.shell.options.layout,Mode::Sketch|Mode::Tablet){
            let mut use_bar=self.shell.options.creative;
            if ui.checkbox(&mut use_bar,"创作浮条（平板 / 轻绘）").changed(){
                self.creative_toggle();
            }
        }
    }
    fn appearance(&mut self, ui: &mut Ui) {
        ui.weak("绘画区外观");
        ui.horizontal_wrapped(|ui| {
            for (theme, label) in [
                (Theme::Light, "珠白"),
                (Theme::Graphite, "深灰"),
                (Theme::Dark, "暗色"),
            ] {
                let w = (ui.max_rect().width() - 18.) / 3.;
                if ui
                    .add_sized(
                        [w, 34.],
                        Button::new(label).selected(self.shell.options.theme == theme),
                    )
                    .clicked()
                {
                    self.set_theme(theme);
                }
            }
        });
    }
    fn gestures_ui(&mut self, ui: &mut Ui) {
        use crate::gesture::Profile;
        let active = self.controls.profile;
        ui.collapsing(format!("触控预设 · {}", active.title()), |ui| {
            let id = ui.id().with("touch-choice");
            let mut choice = ui.data(|data| data.get_temp::<Profile>(id)).unwrap_or(active);
            ui.horizontal_wrapped(|ui| {
                for profile in [Profile::Auto, Profile::Workbench, Profile::Studio] {
                    ui.selectable_value(&mut choice, profile, profile.title());
                }
            });
            ui.data_mut(|data| data.insert_temp(id, choice));
            ui.label(match choice {
                Profile::Auto => "恢复当前版本的手势判定。只切换规则，保留下面各开关及侧键设置。",
                Profile::Workbench => "主侧键取色，开启悬停笔尖。轻点限时 360 毫秒，长按 420 毫秒取色。双指松开一指后可继续平移。",
                Profile::Studio => "主侧键橡皮，关闭悬停笔尖。轻点限时 300 毫秒，长按 425 毫秒取色。双指松开一指后停止平移。",
            });
            if choice != Profile::Auto {
                ui.small("应用后开启双指撤销、三指重做和长按取色，关闭四指专注。保留手指绘画许可、边缘平移、笔刷光标总开关与压感校准。");
            }
            ui.small(match choice {
                Profile::Auto => "防掌开启时抬笔后短暂过滤手指，并拦截最近笔事件后的宽掌触。",
                Profile::Workbench => "应用后开启防掌。只检查最近笔事件后 360 毫秒内的新宽掌触，普通手指可立即缩放。",
                Profile::Studio => "应用后开启防掌。抬笔后 140 毫秒内忽略新的手指触点。",
            });
            let free = self.input.contact.is_none() && !self.input.gesture.active();
            if ui.add_enabled(free, Button::new("应用所选预设")).clicked() {
                self.controls.apply_profile(choice);
                self.message = format!("已应用{}触控预设", choice.title());
            }
        });
        ui.checkbox(&mut self.controls.palm_guard, "防止手掌误触");
        ui.small("手写笔落笔期间始终优先。宽掌判定需要设备提供触点尺寸。");
        ui.checkbox(&mut self.finger_paint, "允许手指绘画");
        ui.small("关闭后单指平移，双指缩放和旋转。仍可用手写笔和鼠标绘画。");
        ui.checkbox(&mut self.controls.auto_pan, "手写笔靠近边缘自动平移");
        if self.controls.auto_pan {
            ui.small("自由绘画时移到画布视口边缘，短暂停留后自动续画。抬笔、移出或锁定视口即停止。");
        }
        ui.checkbox(&mut self.controls.tap_undo, "双指轻点撤销");
        ui.checkbox(&mut self.controls.tap_redo, "三指轻点重做");
        ui.checkbox(&mut self.controls.hold_pick, "单指长按画布取色");
        ui.checkbox(&mut self.controls.tap_focus, "四指轻点专注模式");
    }
    pub fn panel_settings(&mut self, ctx: &Context) {
        if self.shell.chooser {
            let mut open = true;
            let screen = ctx.screen_rect();
            let w = (screen.width() - 58.).clamp(185., 334.);
            egui::Window::new("界面布局")
                .open(&mut open)
                .default_pos(egui::pos2((screen.width() - w - 36.).max(4.), 66.))
                .default_width(w)
                .max_width(w)
                .max_height((screen.height() - 120.).max(100.))
                .collapsible(false)
                .resizable(false)
                .vscroll(true)
                .show(ctx, |ui| {
                    ui.spacing_mut().interact_size.y = 32.;
                    ui.spacing_mut().item_spacing.y = 9.;
                    self.layout_switch(ui);
                    ui.checkbox(&mut self.shell.options.footer, "显示底部工具栏");
                    let label = if self.slider_right() {
                        "滑杆移到左侧"
                    } else {
                        "滑杆移到右侧"
                    };
                    if ui
                        .add_sized([ui.available_width(), 38.], Button::new(label))
                        .clicked()
                    {
                        self.flip_slider_side();
                    }
                    ui.checkbox(&mut self.shell.options.pinned, "固定面板，落笔时不收起");
                    self.gestures_ui(ui);
                    self.appearance(ui);
                    ui.checkbox(&mut self.controls.pressure_enabled, "启用笔压");
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("压感测试").clicked() {
                            self.catalogue.pen_open = true;
                            self.shell.chooser = false;
                        }
                        if ui.button("更多设置").clicked() {
                            self.shell.chooser = false;
                            self.shell.settings = true;
                        }
                        if ui.button("重置位置").clicked() {
                            self.reset_panels();
                        }
                    });
                });
            if !open {
                self.shell.chooser = false;
            }
        }
        if self.shell.settings {
            self.settings_dialog(ctx);
        }
        if let Some(code) = self.shell.action_dialog {
            let title = self.shortcuts.title(code);
            let mut apply = false;
            let r = egui::Modal::new("name-layer".into()).show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 72.).clamp(170., 372.));
                ui.heading(title);
                ui.add_space(8.);
                ui.label("名称");
                let field = ui.add(
                    egui::TextEdit::singleline(&mut self.shell.action_title)
                        .desired_width(f32::INFINITY)
                        .char_limit(256),
                );
                let ready = !self.shell.action_title.trim().is_empty();
                ui.horizontal(|ui| {
                    if ui.button("取消").clicked() {
                        self.shell.action_dialog = None;
                    }
                    apply = ready
                        && field.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        || ui.add_enabled(ready, Button::new("确定")).clicked();
                });
            });
            if apply {
                let name = self.shell.action_title.trim().to_string();
                self.shell.action_dialog = None;
                self.finish_ink();
                if let Err(e) = self.editor.edit(title, |d| {
                    if code == 109 {
                        let id = d.next_id();
                        let index = d.active_index().ok_or("图层不存在")?;
                        let mut l = mousedraw_canvas::Layer::empty(id, name);
                        let old = d.active_layer();
                        l.parent = if old.group { Some(old.id) } else { old.parent };
                        let at = index + usize::from(!old.group);
                        d.layers.insert(at, l);
                        d.active = id;
                        d.edit_mask = false;
                        d.canonicalize()?;
                    } else {
                        d.active_mut().name = name;
                    }
                    Ok(())
                }) {
                    self.message = e;
                }
            } else if r.should_close() {
                self.shell.action_dialog = None;
            }
        }
    }
    fn settings_dialog(&mut self, ctx: &Context) {
        let s = ctx.screen_rect().size();
        let compact = s.x < 675.;
        let w = (s.x - 58.).clamp(200., 712.);
        let h = (s.y - 98.).clamp(150., 502.);
        let mut close = false;
        let response=egui::Modal::new("desk-settings".into()).show(ctx,|ui|{
            let c=color(ui);
            ui.set_width(w);
            ui.spacing_mut().item_spacing=vec2(6.,8.);
            let (r,_)=ui.allocate_exact_size(vec2(w,38.),Sense::hover());
            glyph(ui,cell(r.left()+4.,r.top(),26.,38.),Icon::Settings2,19.,c.accent);
            label(ui,cell(r.left()+36.,r.top(),w-80.,38.),"工作台设置",17.,c.text);
            close=c.icon(ui,cell(r.right()-36.,r.top()+1.,36.,36.),"关闭设置",Icon::X,17.,false).clicked();
            ui.separator();
            let names=["界面布局","手写笔与绘画性能","触摸与手势","快捷键与操作","工程与存储","关于"];
            let mut choice=self.shell.settings_tab;
            if compact{
                egui::ComboBox::from_id_salt("settings-tab").width(w).selected_text(names[choice]).show_ui(ui,|ui|{
                    for (i,t) in names.iter().enumerate(){ui.selectable_value(&mut choice,i,*t);}
                });
            }
            let body_h=(h-if compact{96.}else{60.}).max(62.);
            let (body,_)=ui.allocate_exact_size(vec2(w,body_h),Sense::hover());
            let mut right=body;
            if !compact{
                let menu=cell(body.left(),body.top(),169.,body.height());
                let mut tabs=section(ui,"tabs",menu);
                egui::ScrollArea::vertical().id_salt("setting-tabs").show(&mut tabs,|ui|{
                    for (i,t) in names.iter().enumerate(){
                        let active=i==choice;
                        let (b,response)=ui.allocate_exact_size(vec2(166.,41.),Sense::click());
                        if active || response.hovered(){ui.painter().rect_filled(b.shrink(1.),4.,if active{c.pink}else{c.hover});}
                        if active{ui.painter().vline(b.left()+1.,b.shrink(6.).y_range(),Stroke::new(2.5,c.accent));}
                        label(ui,b.shrink2(vec2(13.,0.)),t,13.,if active{c.accent}else{c.text});
                        if response.clicked(){choice=i;}
                    }
                });
                right.min.x+=186.;
            }
            self.shell.settings_tab=choice;
            let mut page=section(ui,"settings-page",right);
            page.spacing_mut().item_spacing=vec2(7.,10.);
            page.spacing_mut().interact_size.y=30.;
            egui::ScrollArea::vertical().id_salt(("workbench-options",choice)).show(&mut page,|ui|{
                ui.set_min_width((right.width()-14.).max(90.));
                ui.strong(names[choice]);
                match choice{
                    0=>{
                        self.layout_switch(ui);
                        self.appearance(ui);
                        ui.separator();
                        ui.horizontal_wrapped(|ui|{
                            ui.label("界面缩放");
                            for n in [75,90,100,110,125,150,175]{
                                if ui.selectable_label((self.shell.options.scale*100.).round()==n as f32,format!("{n}%")).clicked(){
                                    self.shell.options.scale=n as f32/100.;
                                    self.apply_ui_scale();
                                    self.shell.hot=None;
                                    ctx.request_repaint();
                                }
                            }
                        });
                        ui.checkbox(&mut self.controls.left_handed,"左手布局");
                        ui.checkbox(&mut self.shell.options.footer,"显示底部工具栏");
                        ui.checkbox(&mut self.shell.options.tools,"显示工具栏");
                        ui.checkbox(&mut self.shell.options.rail,"显示面板");
                        ui.checkbox(&mut self.shell.options.pinned,"固定面板，落笔时不收起");
                        if ui.checkbox(&mut self.shell.options.reduced,"减少动画").changed(){self.configure_ui();}
                        if ui.button("重置面板尺寸和位置").clicked(){self.reset_panels();}
                    }
                    1=>{
                        self.outline_setting(ui);
                        ui.checkbox(&mut self.controls.hover,"悬停显示笔尖");
                        ui.checkbox(&mut self.shell.options.brush_flash,"画笔实时预览")
                            .on_hover_text("调整笔径、硬度、流量、不透明度或涂抹强度时在笔尖旁试画");
                        ui.checkbox(&mut self.shell.options.precise,"精确十字光标");
                        ui.checkbox(&mut self.controls.pressure_enabled,"启用笔压");
                        ui.checkbox(&mut self.prediction,"笔迹预测");
                        ui.small("不透明硬笔可提前显示。半透明、低流量、软边和纹理笔直接显示图层合成结果。");
                        ui.add(egui::ProgressBar::new(self.controls.pressure(self.input.last_pressure)).show_percentage());
                        if ui.button("压感校准与侧键设置…").clicked(){self.catalogue.pen_open=true;close=true;}
                        ui.separator();
                        ui.label(format!("{}　{:.1} Hz",self.backend,self.refresh));
                        ui.horizontal_wrapped(|ui|{
                            if ui.button("绘画性能").clicked(){self.timing.open=true;close=true;}
                            if ui.button("内存、显存和暂存盘…").clicked(){self.resources.settings=true;close=true;}
                        });
                    }
                    2=>{self.gestures_ui(ui);ui.separator();self.pick_options(ui);}
                    3=>{
                        ui.label("可分别编辑 Photoshop 和 CSP 键位、滚轮与常用操作。");
                        for (i,txt) in ["快捷键设置","查找命令","操作指南"].into_iter().enumerate(){
                            if ui.add_sized([ui.available_width(),36.],Button::new(txt)).clicked(){
                                match i{0=>self.shortcuts.settings(),1=>self.shortcuts.search(),_=>self.shortcuts.manual()}
                                close=true;
                            }
                        }
                    }
                    4=>{
                        ui.weak("当前工程目录");
                        ui.label(self.projects.root.display().to_string());
                        if ui.button("工程目录、自动保存和休眠…").clicked(){self.projects.preferences_open=true;close=true;}
                        if ui.button("崩溃恢复…").clicked(){self.projects.restore_open=true;close=true;}
                        if ui.button("迁移本机笔刷备份…").clicked(){self.catalogue.migration_next=true;self.requests.push(crate::Request::Open);close=true;}
                        if ui.button("局域网同步…").clicked(){self.network_window();close=true;}
                        ui.separator();
                        if let Some(note)=self.preferences.recovery_notice(){ui.colored_label(ui.visuals().warn_fg_color,note);}
                        self.preferences_import_ui(ui);
                    }
                    _=>{
                        let (r,_)=ui.allocate_exact_size(vec2(68.,68.),Sense::hover());
                        crate::ui::brand(ui,r);
                        ui.heading(RichText::new("MouseDraw").color(c.accent));
                        ui.label(format!("原生工作台　{}",env!("CARGO_PKG_VERSION")));
                        ui.label(if self.android{"Android"}else{"Windows"});
                        ui.label(&self.backend);
                        ui.weak("预览版本。请保留原工程备份。");
                        ui.weak("界面图标采用 Lucide。");
                    }
                }
                ui.add_space(10.);
            });
        });
        if close || response.should_close() {
            self.shell.import.cancel();
            self.shell.settings = false;
        }
    }
    pub(crate) fn pick_options(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("取样范围");
            egui::ComboBox::from_id_salt("sample-size")
                .selected_text(format!("{0} × {0}", self.shell.options.sample_side))
                .width(99.)
                .show_ui(ui, |ui| {
                    for i in [1, 3, 5, 11, 31, 51, 101] {
                        ui.selectable_value(
                            &mut self.shell.options.sample_side,
                            i,
                            format!("{i} × {i}"),
                        );
                    }
                });
            ui.checkbox(&mut self.shell.options.sample_all, "所有图层");
        });
    }
}
