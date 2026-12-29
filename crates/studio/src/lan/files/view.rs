use super::*;
use crate::Request as Platform;
use egui::Ui;
use ex::Mutation;
impl Lan {
    pub fn awaits_path(&self) -> bool {
        self.files.picking || self.files.importing
    }
    pub fn cancel_picker(&mut self) {
        self.files.picking = false;
        self.files.importing = false;
    }
    pub fn selected_path(&mut self, path: PathBuf) {
        if self.files.picking {
            self.files.local = Some(path);
        } else if self.files.importing {
            if path.extension().and_then(|s| s.to_str()).is_some_and(|v| {
                matches!(
                    v.to_ascii_lowercase().as_str(),
                    "mds" | "png" | "jpg" | "jpeg" | "webp"
                )
            }) {
                self.files.upload = Some(path);
            } else {
                self.files.msg = "这里只能选择工程或普通图片，不接受笔刷和其他文件".into();
            }
        }
        self.cancel_picker();
    }
    fn file_action(&mut self, command: User) {
        if self.command(Cmd::Files(command)) {
            self.files.waiting = true;
            self.files.msg.clear();
        }
    }
}
impl Library {
    pub(in crate::lan) fn clear_session(&mut self) {
        let paths = std::mem::take(&mut self.downloads);
        *self = Self::default();
        self.downloads = paths;
    }
    fn list(&self, after: Option<String>) -> User {
        let action = if self.bins {
            Action::TrashList { after }
        } else {
            Action::List {
                folder: self.folder.clone(),
                after,
            }
        };
        User::Query(action)
    }
    fn reset_selection(&mut self) {
        self.selected.clear();
        self.remove = false;
        self.edit = None;
        self.name.clear();
    }
    fn enter(&mut self, folder: String) -> User {
        self.reset_selection();
        self.folder = folder;
        self.next = None;
        self.items.clear();
        self.trash.clear();
        self.list(None)
    }
    pub(in crate::lan) fn receive(&mut self, update: Update) {
        self.waiting = false;
        match update {
            Update::Offline => {
                self.enabled = false;
                self.msg = "已离线，保留未完成的文件和进度".into();
            }
            Update::Grant(enabled) => {
                self.enabled = enabled;
                if !enabled {
                    self.reset_selection();
                    self.listing = false;
                    self.items.clear();
                    self.trash.clear();
                    self.next = None;
                    self.folder.clear();
                    self.msg.clear();
                } else {
                    self.msg = "已开启工程目录共享".into();
                }
            }
            Update::Error(e) => {
                self.progress.busy = false;
                self.msg = e;
            }
            Update::Transfer(progress, paths) => {
                self.downloads.extend(paths);
                if progress.total > 0 && !progress.busy {
                    self.msg = format!("传输完成 {} / {} 项", progress.completed, progress.total);
                }
                self.progress = progress;
            }
            Update::Answer(reply) => match *reply {
                ex::Reply::Listing { items, next } => {
                    self.items = items;
                    self.next = next;
                    self.listing = true;
                    self.reset_selection();
                }
                ex::Reply::Trash { items, next } => {
                    self.trash = items;
                    self.next = next;
                    self.listing = true;
                    self.reset_selection();
                }
                ex::Reply::Batch(changes) => {
                    let done = changes.iter().filter(|c| c.is_ok()).count();
                    let why = changes
                        .iter()
                        .find_map(|r| r.as_ref().err())
                        .cloned()
                        .unwrap_or_default();
                    self.msg = format!("已处理 {done} / {} 项    {why}", changes.len());
                    self.listing = false;
                    self.reset_selection();
                }
                ex::Reply::Trashed(_) => {
                    self.msg = "已移至电脑回收站".into();
                    self.listing = false;
                    self.reset_selection();
                }
                ex::Reply::Entry(item) => {
                    self.msg = format!("已更新 {}", item.name);
                    self.listing = false;
                    self.reset_selection();
                }
                _ => {}
            },
        }
    }
    fn guest(&mut self, ui: &mut Ui, pick: &mut bool) -> Option<User> {
        let mut cmd = None;
        let busy = self.waiting || self.progress.busy;
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.selectable_label(!self.bins, "共享目录").clicked() {
                    self.bins = false;
                    cmd = Some(self.enter(String::new()));
                }
                if ui.selectable_label(self.bins, "回收站").clicked() {
                    self.bins = true;
                    cmd = Some(self.enter(String::new()));
                }
                if ui
                    .button(if self.listing {
                        "刷新"
                    } else {
                        "读取列表"
                    })
                    .clicked()
                {
                    cmd = Some(self.list(None));
                }
                if let Some(next) = &self.next
                    && ui.button("下一页").clicked()
                {
                    cmd = Some(self.list(Some(next.clone())));
                }
                if !self.bins && !self.folder.is_empty() && ui.button("上一级").clicked() {
                    let parent = self
                        .folder
                        .rsplit_once('/')
                        .map_or("", |(p, _)| p)
                        .to_string();
                    cmd = Some(self.enter(parent));
                }
            });
            if !self.bins {
                ui.weak(format!("电脑 / {}", self.folder));
            }
            if self.listing {
                let mut open = None;
                let count = if self.bins {
                    self.trash.len()
                } else {
                    self.items.len()
                };
                if count == 0 {
                    ui.weak("这里还没有内容");
                }
                egui::ScrollArea::vertical()
                    .max_height(192.)
                    .id_salt("remote-files")
                    .show_rows(ui, 27., count, |ui, rows| {
                        for index in rows {
                            let (entry, token) = if self.bins {
                                let t = &self.trash[index];
                                (&t.entry, Some(&t.token))
                            } else {
                                (&self.items[index], None)
                            };
                            ui.push_id(index, |ui| {
                                ui.horizontal(|ui| {
                                    let label = if entry.folder {
                                        format!("▸  {}", entry.name)
                                    } else {
                                        entry.name.clone()
                                    };
                                    let mut selected = self.selected.contains(&entry.path);
                                    if token.is_none() && ui.checkbox(&mut selected, "").changed() {
                                        if selected {
                                            self.selected.insert(entry.path.clone());
                                        } else {
                                            self.selected.remove(&entry.path);
                                        }
                                        self.remove = false;
                                    }
                                    let max = (ui.available_width() - 91.).max(80.);
                                    let activated = ui
                                        .add_sized(
                                            [max, 26.],
                                            egui::Label::new(label)
                                                .truncate()
                                                .sense(egui::Sense::click()),
                                        )
                                        .on_hover_text(&entry.name);
                                    if activated.clicked() && token.is_none() {
                                        if entry.folder {
                                            open = Some(entry.path.clone());
                                        } else if !self.selected.insert(entry.path.clone()) {
                                            self.selected.remove(&entry.path);
                                        }
                                    }
                                    if let Some(token) = token {
                                        if ui.button("还原").clicked() {
                                            cmd = Some(User::Query(Action::Restore {
                                                token: token.clone(),
                                            }));
                                        }
                                    } else if !entry.folder {
                                        ui.weak(format!("{:.1} MiB", entry.len as f64 / 1048576.));
                                    }
                                });
                            });
                        }
                    });
                if let Some(folder) = open {
                    cmd = Some(self.enter(folder));
                }
            }
            if self.bins {
                return;
            }
            let chosen: Vec<_> = self
                .items
                .iter()
                .filter(|e| self.selected.contains(&e.path))
                .collect();
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        !chosen.is_empty() && chosen.iter().all(|e| !e.folder),
                        egui::Button::new("保存到本机"),
                    )
                    .clicked()
                {
                    cmd = Some(User::Download(chosen.iter().copied().cloned().collect()));
                }
                if ui.button("从设备复制…").clicked() {
                    *pick = true;
                }
                if chosen.len() == 1 && ui.button("重命名").clicked() {
                    self.edit = Some(chosen[0].clone());
                    self.name = chosen[0].name.clone();
                }
                if ui
                    .add_enabled(
                        !chosen.is_empty() && chosen.len() <= ex::MAX_BATCH,
                        egui::Button::new("移至回收站…"),
                    )
                    .clicked()
                {
                    self.remove = true;
                }
            });
            if self.remove && !chosen.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("将电脑上的 {} 项移入回收站？", chosen.len()));
                    if ui.button("取消").clicked() {
                        self.remove = false;
                    }
                    if ui.button("确认移入").clicked() {
                        cmd = Some(User::Query(Action::Batch {
                            ops: chosen
                                .iter()
                                .map(|e| Mutation::Trash {
                                    path: e.path.clone(),
                                    version: e.version,
                                })
                                .collect(),
                        }));
                    }
                });
            }
            ui.horizontal_wrapped(|ui| {
                let rename = self.edit.is_some();
                ui.add(
                    egui::TextEdit::singleline(&mut self.name)
                        .char_limit(128)
                        .desired_width(136.)
                        .hint_text(if rename {
                            "新名称"
                        } else {
                            "文件夹名称"
                        }),
                );
                if ui
                    .add_enabled(
                        !self.name.trim().is_empty(),
                        egui::Button::new(if rename {
                            "确认更名"
                        } else {
                            "新建文件夹"
                        }),
                    )
                    .clicked()
                {
                    let name = self.name.trim().to_string();
                    cmd = Some(User::Query(if let Some(item) = &self.edit {
                        Action::Rename {
                            path: item.path.clone(),
                            version: item.version,
                            name,
                        }
                    } else {
                        Action::Folder {
                            folder: self.folder.clone(),
                            name,
                        }
                    }));
                }
                if rename && ui.button("取消").clicked() {
                    self.edit = None;
                    self.name.clear();
                }
            });
            if let Some(file) = &self.upload {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                ui.label(format!(
                    "将「{name}」复制到电脑此目录。工程会包含历史版本与附件。"
                ));
                ui.horizontal(|ui| {
                    if ui.button("取消").clicked() {
                        self.upload = None;
                    }
                    if ui.button("确认复制").clicked()
                        && let Some(path) = self.upload.take()
                    {
                        cmd = Some(User::Upload(vec![path], self.folder.clone()));
                    }
                });
            }
        });
        if self.progress.busy {
            let p = &self.progress;
            ui.label(format!(
                "{}　{}/{}　{}",
                if p.upload { "发送" } else { "接收" },
                p.completed,
                p.total,
                p.current
            ));
            ui.add(egui::ProgressBar::new(p.offset as f32 / p.len.max(1) as f32).show_percentage());
            if ui.button("暂停传输").clicked() {
                cmd = Some(User::Cancel);
            }
        } else if self.waiting {
            ui.spinner();
        }
        cmd
    }
}
impl Desk {
    pub(in crate::lan) fn library_section(&mut self, ui: &mut Ui, host: bool) {
        ui.separator();
        let mut cmd = None;
        let mut pick = false;
        let lib = &mut self.lan.files;
        if host {
            ui.strong("共享工程目录");
            if lib.enabled {
                if let Some(dir) = &lib.local {
                    ui.label(dir.display().to_string());
                }
                if ui.button("关闭目录共享").clicked() {
                    cmd = Some(User::Revoke);
                }
            } else {
                ui.weak("可另选专用目录。配对设备可浏览、复制、重命名和回收其中的工程及普通图片。工程包含原有历史与附件，请勿选择笔刷库、个人目录或密钥目录。");
                if ui
                    .add_enabled(!lib.waiting, egui::Button::new("选择专用目录…"))
                    .clicked()
                {
                    lib.picking = true;
                    self.requests.push(Platform::PickDirectory {
                        title: "选择本次共享的工程目录".into(),
                    });
                }
                if let Some(dir) = &lib.local {
                    ui.label(dir.display().to_string());
                    if ui
                        .add_enabled(!lib.waiting, egui::Button::new("允许已配对设备读写此目录"))
                        .clicked()
                    {
                        if dir.starts_with(&self.data) || self.data.starts_with(dir) {
                            lib.msg = "请选择应用数据目录之外的专用目录".into();
                        } else {
                            cmd = Some(User::Authorize(dir.clone()));
                        }
                    }
                }
            }
        } else if lib.enabled {
            ui.strong("电脑工程库");
            cmd = lib.guest(ui, &mut pick);
            if pick {
                lib.importing = true;
                self.requests.push(Platform::Open);
            }
        } else {
            ui.weak("电脑未共享额外工程目录");
        }
        let mut open = None;
        if !lib.downloads.is_empty() {
            ui.collapsing("本机已接收", |ui| {
                for item in lib.downloads.iter().rev().take(32) {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            item.file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .as_ref(),
                        );
                        if item
                            .extension()
                            .is_some_and(|x| x.eq_ignore_ascii_case("mds"))
                            && ui.button("以副本打开").clicked()
                        {
                            open = Some(item.clone());
                        }
                        if ui
                            .button(if self.android {
                                "导出到设备"
                            } else {
                                "显示位置"
                            })
                            .clicked()
                        {
                            self.requests.push(Platform::Share(item.clone()));
                        }
                    });
                }
            });
        }
        if !lib.msg.is_empty() {
            ui.weak(&lib.msg);
        }
        if let Some(cmd) = cmd {
            self.lan.file_action(cmd);
        }
        if let Some(path) = open {
            self.lan.hide();
            self.file_opened(path);
        }
    }
}
