use super::*;
use egui::{Color32, Context, Slider, Window};

impl Desk {
    pub fn resource_panel(&mut self, ctx: &Context) {
        if !self.resources.settings {
            self.resources.draft = None;
            return;
        }
        let low = self.low_memory();
        let android = self.android;
        // Show the live renderer limit independently of the uncommitted sliders.
        let active_mib = self.composition_budget() >> 20;
        let r = &mut self.resources;
        let compact = r.compact();
        let hot = r.hot_history(self.history_tools.hot_limit(android), low) / MIB;
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        let mut reset = false;
        let d = r.draft.get_or_insert_with(|| r.limits.clone());
        let cap = (ctx.screen_rect().width() - 48.).clamp(195., 510.);
        let height = (ctx.screen_rect().height() - 96.).max(160.);
        Window::new("性能设置")
            .id("working-memory".into())
            .open(&mut open)
            .default_width(cap)
            .default_height(height.min(560.))
            .max_width(cap)
            .resizable(true)
            .max_height(height)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong("绘画与显示");
                    ui.weak(&self.backend);
                });
                ui.label(format!("性能自适应 · {}", r.adaptive.status()));
                ui.label(format!(
                    "屏幕 {:.0} Hz　上帧处理 {:.1} ms　待绘 {} 点",
                    self.refresh, r.frame_ms, self.paint.backlog()
                ));
                if let Some((available, total, _)) = self.memory {
                    ui.label(format!("系统可用 {available} / {total} MiB"));
                }
                if compact {
                    ui.label("轻量模式 · 已按设备内存调整缓存和后台并发");
                }
                if low {
                    ui.colored_label(
                        Color32::from_rgb(252, 168, 133),
                        "内存紧张，已收紧缓存和后台任务预算",
                    );
                }
                ui.add(
                    Slider::new(&mut d.ram, 128..=32768)
                        .logarithmic(true)
                        .suffix(" MiB")
                        .text("工作内存上限"),
                );
                ui.small("限制后台任务的内存预留和历史缓存。当前工程、驱动及系统占用另计。");
                ui.checkbox(&mut d.accelerated, "使用 GPU 合成图层");
                ui.add_enabled(
                    d.accelerated,
                    Slider::new(&mut d.vram, 16..=4096)
                        .logarithmic(true)
                        .suffix(" MiB")
                        .text("合成显存缓存"),
                );
                if active_mib != 0 && active_mib < u64::from(r.limits.vram) {
                    let reason = if compact { "随可用内存动态调整" } else { "内存恢复后自动还原" };
                    ui.label(format!("当前缓存上限 {active_mib} MiB，{reason}"));
                }
                if let Some(s) = r.gpu {
                    ui.label(format!(
                        "合成缓存 {:.1} MiB　可见 {} 块　复用 {} 块",
                        s.atlas_bytes as f32 / MIB as f32,
                        s.visible_tiles,
                        s.reused_tiles
                    ));
                    ui.small(format!(
                        "本帧新合成 {} 块　上传 {} KiB　缩放层级 {}",
                        s.composited_tiles,
                        s.upload_bytes >> 10,
                        s.level
                    ));
                } else if !self.gpu_enabled {
                    ui.small("当前设备使用 CPU 合成图层。");
                }
                ui.separator();
                ui.strong("历史记录与暂存盘");
                ui.add(
                    Slider::new(&mut d.steps, 1..=2048)
                        .logarithmic(true)
                        .text("撤销步数"),
                );
                ui.add(
                    Slider::new(&mut d.scratch, 0..=262144)
                        .logarithmic(true)
                        .suffix(" MiB")
                        .text("磁盘暂存上限"),
                );
                ui.label(format!(
                    "内存历史 {:.1} MiB　磁盘历史 {} 步　已用 {:.1} MiB",
                    self.editor.history_bytes() as f32 / MIB as f32,
                    r.cold.older.len(),
                    r.spool.as_ref().map_or(0, |(_, s)| s.used_bytes()) as f32 / MIB as f32
                ));
                if android {
                    ui.small("暂存文件位于应用私有目录。");
                } else {
                    ui.label("暂存盘位置");
                    ui.add(
                        egui::TextEdit::singleline(&mut d.path)
                            .hint_text("留空则使用应用数据目录")
                            .desired_width(ui.available_width()),
                    );
                    ui.small(
                        "更改位置后，新的暂存数据会写到新目录。现有撤销记录在释放前保留原位置。",
                    );
                }
                if compact && r.limits.scratch != 0 {
                    ui.small(format!("历史估算超过 {hot} MiB 时，空闲期间优先暂存较早的记录。"));
                }
                if d.scratch == 0 {
                    ui.small("不再写入磁盘暂存。达到内存限制时会淘汰较早的撤销记录。");
                }
                if !r.warning.is_empty() {
                    ui.colored_label(Color32::LIGHT_RED, &r.warning);
                }
                ui.separator();
                ui.strong("后台任务");
                match &r.pool {
                    Ok(pool) => {
                        let s = pool.stats();
                        if s.parallel_limit < s.memory_limit {
                            ui.small(format!("并行预留目标 {} MiB，较大任务将单独运行。", s.parallel_limit / MIB));
                        }
                        ui.label(format!(
                            "正在运行 {} / {}　等待 {}　已完成 {}",
                            s.running, s.workers, s.queued, s.completed
                        ));
                        ui.small(format!(
                            "当前后台并发上限 {}　预留 {:.1} MiB　取消 {}　拒绝 {}",
                            s.background_limit,
                            s.running_bytes as f32 / MIB as f32,
                            s.cancelled,
                            s.rejected
                        ));
                    }
                    Err(e) => {
                        ui.colored_label(Color32::LIGHT_RED, e);
                    }
                }
                ui.separator();
                let valid = d.path.is_empty() || Path::new(&d.path).is_absolute();
                if !valid {
                    ui.colored_label(Color32::LIGHT_RED, "请填写完整的本机目录路径");
                }
                ui.horizontal_wrapped(|ui| {
                    reset = ui.button("恢复默认").clicked();
                    cancel = ui.button("取消").clicked();
                    apply = ui.add_enabled(valid, egui::Button::new("应用")).clicked();
                });
            });
        if reset {
            r.draft = Some(Budget::default_for(android));
        }
        if apply && let Some(b) = r.draft.take() {
            r.configure(b.validated(android));
        }
        r.settings = open && !cancel && !apply;
        if !r.settings {
            r.draft = None;
        }
    }
}
