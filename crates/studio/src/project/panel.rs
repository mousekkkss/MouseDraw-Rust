use super::*;
mod new;
use crate::widgets::icon;
use egui::{Context, Ui, Window};
use lucide_icons::Icon;
pub use new::New;

impl Desk {
    pub fn project_menu(&mut self, ui: &mut Ui) {
        let mut clicked = false;
        for (item, key) in [
            ("新建工程", 0),
            ("导入为工程", 1),
            ("保存工程", 2),
            ("工程另存为", 3),
            ("保存工程副本到设备", 4),
            ("导出兼容版 MDS 1…", 5),
            ("历史版本…", 6),
            ("已打开的工程…", 7),
            ("恢复副本…", 8),
            ("尝试修复工程…", 9),
            ("工程设置…", 10),
            ("局域网同步…", 12),
            ("关闭工程", 11),
        ] {
            if matches!(key, 2 | 6 | 8 | 10) {
                ui.separator();
            }
            let hint = match key {
                0 => "Ctrl+N",
                1 => "Ctrl+O",
                2 => "Ctrl+S",
                3 => "Ctrl+Shift+S",
                7 => "Ctrl+Tab",
                11 => "Ctrl+W",
                _ => "",
            };
            if ui
                .add_enabled(
                    key != 6 || self.projects.current.path.is_some(),
                    egui::Button::new(item).shortcut_text(hint),
                )
                .clicked()
            {
                match key {
                    0 => self.new_project_dialog(),
                    1 => self.file_picker(false),
                    2 => self.save_project(),
                    3 => self.project_copy(false, true),
                    4 => self.project_copy(false, false),
                    5 => self.project_copy(true, false),
                    6 => self.file_history(),
                    7 => self.projects.manage = true,
                    8 => {
                        self.projects.restore_open = true;
                        if let Ok(pool) = self.resources.queue() {
                            self.scan_recovery(&pool);
                        }
                    }
                    9 => self.file_picker(true),
                    10 => self.projects.preferences_open = true,
                    12 => self.network_window(),
                    _ => self.prompt_close(false),
                }
                clicked = true;
            }
        }
        if clicked {
            ui.close_menu();
        }
        ui.separator();
    }
    pub fn save_icon(&mut self, ui: &mut Ui) {
        let dirty = self.editor.unsaved();
        let text = if let Some(w) = self.projects.current.io.warning() {
            w
        } else {
            "保存工程  Ctrl+S"
        };
        if icon(ui, Icon::Save, text, dirty, 31.).clicked() {
            self.save_project();
        }
    }
    fn projects_window(&mut self, ctx: &Context) {
        let mut open = true;
        let mut choice = None;
        Window::new("已打开的工程")
            .open(&mut open)
            .default_width(456.)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.strong(format!(
                    "{}　·　{}",
                    self.projects.current.title,
                    self.projects.current.status(self.editor.unsaved())
                ));
                if let Some(p) = &self.projects.current.path {
                    ui.small(p.display().to_string());
                }
                if !self.projects.current.warning.is_empty()
                    && ui.button("查看兼容性说明").clicked()
                {
                    self.projects.report_open = true;
                }
                ui.separator();
                let allow = self.resources.limits.scratch != 0;
                for t in &mut self.projects.tabs {
                    ui.push_id(t.file.key, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(&t.file.title).clicked() {
                                choice = Some(t.file.key);
                            }
                            let state = if t.busy() {
                                "处理中"
                            } else if t.resident() {
                                t.file.status(t.dirty())
                            } else {
                                "休眠"
                            };
                            ui.weak(format!("{state}   {:.1} MiB", t.bytes() as f64 / 1048576.));
                            if t.resident()
                                && allow
                                && ui
                                    .add_enabled(!t.busy(), egui::Button::new("休眠"))
                                    .clicked()
                            {
                                if t.dirty() {
                                    t.file.io.request(Destination::Library);
                                }
                                t.force = true;
                                ctx.request_repaint();
                            }
                        });
                        if let Some(err) = t.file.io.warning() {
                            ui.colored_label(egui::Color32::LIGHT_RED, err);
                        }
                    });
                }
                if self.projects.tabs.is_empty() {
                    ui.weak("仅打开了当前工程");
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("新建工程").clicked() {
                        self.new_project_dialog();
                    }
                    if ui.button("导入工程").clicked() {
                        self.file_picker(false);
                    }
                    if ui.button("关闭当前").clicked() {
                        self.prompt_close(false);
                    }
                });
            });
        self.projects.manage = open && choice.is_none();
        if let Some(key) = choice {
            self.choose_tab(key);
        }
    }
    fn recovery_window(&mut self, ctx: &Context) {
        let mut open = true;
        let mut choice = None;
        let mut trash = None;
        let mut refresh = false;
        Window::new("恢复副本").open(&mut open).default_width(460.).vscroll(true).show(ctx,|ui|{
            ui.label("恢复会新建工程，保留原文件。系统清理应用数据或卸载后，私有目录中的副本也可能被清除。");
            if self.projects.rescan.is_some(){ui.spinner();}
            else if self.projects.recovery.is_empty(){ui.weak("没有待恢复的本地副本");}
            for r in &self.projects.recovery{
                ui.separator();
                ui.horizontal_wrapped(|ui|{
                    ui.strong(&r.title);
                    ui.small(format!("{} 分钟前　{:.2} MiB",r.age.as_secs()/60,r.len as f64/1048576.));
                    if ui.button("恢复").clicked(){choice=Some((r.path.clone(),ReadMode::Resume));}
                    if ui.button("修复").clicked(){choice=Some((r.path.clone(),ReadMode::Repair));}
                    if ui.small_button("移入暂存").on_hover_text("保留文件，移出恢复列表").clicked(){trash=Some(r.path.clone());}
                });
            }
            ui.separator();
            refresh=ui.button("刷新").clicked();
        });
        self.projects.restore_open = open && choice.is_none();
        if let Some((path, mode)) = choice {
            self.read_project(path, mode);
        }
        if let Some(path) = trash {
            let dest = self.projects.store.join("Archived");
            if let Ok(pool) = self.resources.queue()
                && path.parent() == Some(self.projects.store.as_path())
                && path.is_absolute()
            {
                let source = path.clone();
                let result = pool.submit(Priority::Save, 1 << 16, move |ctx| {
                    ctx.checkpoint()?;
                    std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
                    let to = dest.join(source.file_name().ok_or("副本名无效")?);
                    if to.try_exists().map_err(|e| e.to_string())? {
                        return Err("同名副本已经存在".into());
                    }
                    std::fs::rename(&source, to).map_err(|e| e.to_string())
                });
                match result {
                    Ok(t) => self.projects.archiving = Some((path, t)),
                    Err(e) => self.message = e,
                }
            }
        }
        if refresh && let Ok(pool) = self.resources.queue() {
            self.scan_recovery(&pool);
        }
    }
    fn versions_window(&mut self, ctx: &Context) {
        let mut open = true;
        let mut choice = None;
        let mut compact = false;
        Window::new("历史版本")
            .open(&mut open)
            .default_width(466.)
            .vscroll(true)
            .show(ctx, |ui| {
                let file = &self.projects.current;
                ui.strong(&file.title);
                ui.small("打开历史版本会新建独立工程。整理前请保留需要的旧版本。");
                if self.projects.listing.is_some() {
                    ui.spinner();
                }
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                for v in &self.projects.versions {
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(format!("版本 {}", v.generation));
                        ui.label(format!(
                            "修订 {}　{} 分钟前",
                            v.revision,
                            now.saturating_sub(v.unix_ms) / 60000
                        ));
                        if ui.button("打开副本").clicked() {
                            choice = Some(v.generation);
                        }
                    });
                }
                ui.separator();
                if self.projects.versions.len() > 1 {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("整理时保留最近");
                        ui.add(
                            egui::DragValue::new(&mut self.projects.keep)
                                .range(1..=self.projects.versions.len()),
                        );
                        ui.label("个版本");
                        if ui
                            .add_enabled(
                                !self.editor.unsaved() && !file.io.busy(),
                                egui::Button::new("整理…"),
                            )
                            .clicked()
                        {
                            self.projects.confirm_compact = true;
                        }
                    });
                    if self.projects.confirm_compact {
                        ui.label("未保留的旧版本会从此工程文件中永久移除。");
                        ui.horizontal(|ui| {
                            if ui.button("取消").clicked() {
                                self.projects.confirm_compact = false;
                            }
                            compact = ui.button("确认整理历史").clicked();
                        });
                    }
                }
            });
        if compact {
            self.projects
                .current
                .io
                .request(Destination::Compact(self.projects.keep.max(1)));
            self.projects.confirm_compact = false;
        }
        self.projects.history_open = open && choice.is_none() && !compact;
        if let Some(n) = choice
            && let Some(path) = self.projects.current.path.clone()
        {
            self.read_project(path, ReadMode::Version(n));
        }
    }
    fn project_preferences(&mut self, ctx: &Context) {
        let mut open = true;
        let p = &mut self.projects;
        Window::new("工程设置").open(&mut open).default_width(426.).vscroll(true).show(ctx,|ui|{
            ui.strong("工程管理");
            ui.label(p.root.display().to_string());
            if !self.android && ui.button("选择工程目录…").clicked(){
                p.select_root=true;self.requests.push(Request::PickDirectory{title:"选择工程目录".into()});
            }
            ui.add(egui::Slider::new(&mut p.delay_ms,250..=3000).step_by(50.).text("自动保存间隔").suffix(" ms"));
            ui.add(egui::Slider::new(&mut p.dormant_after,0..=600).step_by(10.).text("非活动工程休眠").suffix(" 秒"));
            ui.small("设置为 0 可关闭定时休眠。内存紧张时仍可将已保存的非活动工程转到暂存盘。");
            ui.separator();
            ui.strong("保存状态");
            ui.label(p.current.status(self.editor.unsaved()));
            if !p.latest.is_empty(){ui.label(&p.latest);}
            if let Some(msg)=p.current.io.warning(){ui.colored_label(egui::Color32::LIGHT_RED,msg);}
            if let Some([p50,p95,p99,max])=p.stats.summary(){
                ui.small(format!("保存发起 · {} 次　P50 {p50:.3}　P95 {p95:.3}　P99 {p99:.3}　最大 {max:.3} ms",p.stats.count()));
                ui.small("统计主线程生成快照和提交任务的用时，不含后台写入。");
                if ui.button("重置记录").clicked(){p.reset_timing();}
            }
        });
        p.preferences_open = open;
    }
    fn project_close_dialog(&mut self, ctx: &Context) {
        if self.projects.refused_on_leave {
            let acknowledged = egui::Modal::new("refused-stroke".into()).show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 54.).clamp(200., 430.));
                ui.heading("有笔画未能保留");
                ui.strong(&self.projects.current.title);
                ui.label(Self::REFUSED_STROKE);
                ui.label("已保留当前工程。请检查画面后再决定是否关闭或切换。");
                ui.button("返回画布").clicked()
            });
            if acknowledged.inner {
                self.cancel_close();
            }
            return;
        }
        let mut save = false;
        let mut discard = false;
        let mut cancel = false;
        let mode = self.projects.closing.unwrap_or(Closing::All);
        egui::Modal::new("close-project".into()).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 54.).clamp(200., 430.));
            ui.heading(if mode == Closing::All {
                "退出 MouseDraw"
            } else {
                "关闭工程"
            });
            ui.label("以下工程有未保存的更改");
            if self.editor.unsaved() {
                ui.strong(&self.projects.current.title);
            }
            if mode == Closing::All {
                for t in &self.projects.tabs {
                    if t.dirty() {
                        ui.strong(&t.file.title);
                    }
                }
            }
            if let Some(msg) = self.projects.current.io.warning() {
                ui.colored_label(egui::Color32::LIGHT_RED, msg);
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                cancel = ui.button("继续绘画").clicked();
                discard = ui.button("丢弃未保存的更改").clicked();
                save = ui
                    .button(if mode == Closing::All {
                        "保存并退出"
                    } else {
                        "保存并关闭"
                    })
                    .clicked();
            });
        });
        if cancel {
            self.cancel_close();
            return;
        }
        if discard || save {
            self.projects.closing = None;
            self.close = false;
            self.projects.leaving = Some(mode);
            if discard {
                self.projects.current.io.confirm_discard(&self.editor);
                if mode == Closing::All {
                    for t in &mut self.projects.tabs {
                        t.discard();
                    }
                }
            } else {
                if self.editor.unsaved() {
                    self.save_project();
                }
                if mode == Closing::All {
                    for t in &mut self.projects.tabs {
                        if t.dirty() {
                            t.file.io.request(Destination::Library);
                        }
                    }
                }
            }
            ctx.request_repaint();
        }
    }
    pub fn project_windows(&mut self, ctx: &Context) {
        if self.projects.manage {
            self.projects_window(ctx);
        }
        if self.projects.restore_open {
            self.recovery_window(ctx);
        }
        if self.projects.history_open {
            self.versions_window(ctx);
        }
        if self.projects.preferences_open {
            self.project_preferences(ctx);
        }
        if self.projects.report_open {
            Window::new("工程读取报告")
                .open(&mut self.projects.report_open)
                .default_width(450.)
                .vscroll(true)
                .show(ctx, |ui| {
                    for msg in &self.projects.current.warning {
                        ui.label(msg);
                    }
                });
        }
        if self.projects.new_dialog.is_some() {
            self.new_window(ctx);
        }
        if self.close {
            self.project_close_dialog(ctx);
        }
        if self.projects.leaving.is_some() {
            egui::Modal::new("closing".into()).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("正在完成保存…");
                });
            });
        }
    }
}
