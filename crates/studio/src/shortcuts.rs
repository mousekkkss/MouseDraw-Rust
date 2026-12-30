//! Native keyboard profiles, search and the compact quick actions panel.
//! The shell supplies physical key names where available. Shared dispatch
//! still checks the live command list before offering or invoking an action.
mod catalog;
mod config;
mod input;
#[cfg(test)]
mod tests;
mod ui;
pub(crate) use ui::symbol as command_symbol;

use crate::{Request, desk::Desk};
use catalog::{CATALOG, Command, get};
use config::{Bindings, Index};
use egui::{Context, Pos2};
use mousedraw_workset::{Priority, Ticket};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Page {
    #[default]
    Closed,
    Settings,
    Commands,
    Manual,
    Quick,
}

#[derive(Default)]
struct Filter {
    text: String,
    group: String,
    selected: usize,
    delta: i32,
    activate: bool,
    focus: bool,
    reset_scroll: bool,
}
impl Filter {
    fn reset(&mut self) {
        self.selected = 0;
        self.reset_scroll = true;
    }
}

struct Recording {
    code: u16,
    captured: String,
    touch: bool,
    modifiers: egui::Modifiers,
    key: String,
}
impl Recording {
    fn new(code: u16, touch: bool) -> Self {
        Self {
            code,
            captured: String::new(),
            touch,
            modifiers: Default::default(),
            key: String::new(),
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Keys,
    Toolbar,
    Wheel,
}
struct Draft {
    keys: Bindings,
    record: Option<Recording>,
    tab: Tab,
    reset: bool,
    restoring: Option<u16>,
}
impl Draft {
    fn new(keys: Bindings) -> Self {
        Self {
            keys,
            record: None,
            tab: Tab::Keys,
            reset: false,
            restoring: None,
        }
    }
}
enum FileChoice {
    Import,
    Export,
}
enum Done {
    Read(Bindings),
    Wrote(PathBuf),
    Applied(Bindings, Index),
}
#[derive(Default)]
enum Action {
    #[default]
    None,
    Cancel,
    Apply,
    Import,
    Export,
    Settings(Option<u16>),
    Search,
    Manual,
    Run(u16),
}

pub struct Shortcuts {
    active: Bindings,
    index: Index,
    path: Option<PathBuf>,
    page: Page,
    filter: Filter,
    draft: Option<Draft>,
    status: String,
    warning: String,
    selection: Option<FileChoice>,
    job: Option<Ticket<Done>>,
    anchor: Pos2,
    touch: bool,
    keys: input::Keyboard,
}
impl Shortcuts {
    pub fn new(data: &Path) -> Self {
        let path = data.is_absolute().then(|| data.join("shortcuts.json"));
        let mut warning = String::new();
        let active = path
            .as_deref()
            .filter(|p| p.is_file())
            .and_then(|p| {
                Bindings::read(p)
                    .map_err(|why| warning = format!("已保留原键位文件并临时使用默认方案。{why}"))
                    .ok()
            })
            .unwrap_or_default();
        let index = active.index().expect("validated shortcut profiles");
        Self {
            active,
            index,
            path,
            page: Page::Closed,
            filter: Default::default(),
            draft: None,
            status: String::new(),
            warning,
            selection: None,
            job: None,
            anchor: Pos2::ZERO,
            touch: false,
            keys: Default::default(),
        }
    }
    pub fn modal(&self) -> bool {
        self.page != Page::Closed
    }
    pub fn importing(&self) -> bool {
        matches!(self.selection, Some(FileChoice::Import))
    }
    pub fn exporting(&self) -> bool {
        matches!(self.selection, Some(FileChoice::Export))
    }
    pub(crate) fn busy(&self) -> bool {
        self.job.is_some() || self.selection.is_some()
    }
    pub fn label(&self, code: u16) -> String {
        get(code)
            .and_then(|c| self.active.keys(c).first())
            .cloned()
            .unwrap_or_default()
    }
    pub fn title(&self, code: u16) -> &'static str {
        get(code).map_or("", |c| c.title)
    }
    pub fn category(&self, code: u16) -> &'static str {
        get(code).map_or("", |c| c.group)
    }
    fn open(&mut self, page: Page) {
        if self.busy() {
            return;
        }
        self.page = page;
        self.filter = Filter {
            focus: page == Page::Commands,
            ..Default::default()
        };
        self.draft = None;
        self.status.clear();
        self.keys.reset_numbers();
    }
    pub fn settings(&mut self) {
        if self.busy() {
            return;
        }
        self.open(Page::Settings);
        self.draft = Some(Draft::new(self.active.clone()));
        self.status.clone_from(&self.warning);
    }
    pub fn manual(&mut self) {
        self.open(Page::Manual);
    }
    pub fn search(&mut self) {
        self.open(Page::Commands);
    }
    fn quick(&mut self, anchor: Pos2) {
        self.open(Page::Quick);
        self.anchor = anchor;
        self.filter.group = "常用".into();
    }
    fn back(&mut self) -> bool {
        if !self.modal() {
            return false;
        }
        if self.busy() {
            return true;
        }
        if let Some(edit) = &mut self.draft {
            if edit.record.take().is_some()
                || std::mem::take(&mut edit.reset)
                || edit.restoring.take().is_some()
            {
                self.status.clear();
                return true;
            }
        }
        self.open(Page::Closed);
        true
    }
}

impl Desk {
    pub fn shortcut_back(&mut self) -> bool {
        self.shortcuts.back()
    }

    fn submit_shortcuts(&mut self, task: impl FnOnce() -> Result<Done, String> + Send + 'static) {
        match self.resources.queue().and_then(|pool| {
            pool.submit(Priority::Save, 2 << 20, move |ctx| {
                ctx.checkpoint()?;
                task()
            })
        }) {
            Ok(ticket) => {
                self.shortcuts.job = Some(ticket);
                self.shortcuts.status = "正在处理键位…".into();
            }
            Err(msg) => self.shortcuts.status = msg,
        }
    }

    /// Only the response to our currently outstanding system chooser belongs
    /// here. In particular a dropped file may never become an export target.
    pub fn shortcut_file(&mut self, path: Option<&Path>) -> bool {
        let Some(kind) = self.shortcuts.selection.take() else {
            return false;
        };
        self.shortcuts.status.clear();
        let Some(path) = path.map(Path::to_path_buf) else {
            return true;
        };
        match kind {
            FileChoice::Import => {
                self.submit_shortcuts(move || Bindings::read(&path).map(Done::Read))
            }
            FileChoice::Export => {
                let Some(draft) = self.shortcuts.draft.as_ref() else {
                    return true;
                };
                let keys = draft.keys.clone();
                if !path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("json"))
                {
                    self.shortcuts.status = "导出文件请使用 .json 扩展名".into();
                } else if self.shortcuts.path.as_ref() == Some(&path) {
                    self.shortcuts.status = "这是本机键位文件，请选择其他导出位置".into();
                } else {
                    self.submit_shortcuts(move || {
                        keys.write(&path)?;
                        Ok(Done::Wrote(path))
                    });
                }
            }
        }
        true
    }

    fn finish_shortcut_io(&mut self, ctx: &Context) {
        let Some(job) = &mut self.shortcuts.job else {
            return;
        };
        let Some(reply) = job.try_take() else {
            if !self.wake.active() {
                ctx.request_repaint_after(Duration::from_millis(45));
            }
            return;
        };
        self.shortcuts.job = None;
        match reply {
            Err(why) => self.shortcuts.status = why,
            Ok(Done::Read(keys)) => {
                self.shortcuts.draft = Some(Draft::new(keys));
                self.shortcuts.filter = Filter::default();
                self.shortcuts.status = "键位已导入草稿。点击「应用」后生效。".into();
            }
            Ok(Done::Wrote(path)) => {
                if self.android {
                    self.requests.push(Request::Share(path));
                    self.shortcuts.status = "已生成键位文件，请选择保存位置".into();
                } else {
                    self.shortcuts.status = "已导出键位文件".into();
                }
            }
            Ok(Done::Applied(keys, index)) => {
                self.message = format!("已应用 {} 键位", keys.profile.title());
                self.shortcuts.warning.clear();
                self.shortcuts.active = keys;
                self.shortcuts.index = index;
                self.shortcuts.open(Page::Closed);
                ctx.request_repaint();
            }
        }
    }

    fn shortcut_action(&mut self, action: Action) {
        if self.shortcuts.busy() {
            return;
        }
        match action {
            Action::None => return,
            Action::Cancel => {
                self.shortcut_back();
            }
            Action::Run(code) => {
                self.shortcuts.open(Page::Closed);
                if self.supports_command(code) {
                    self.run_command(code);
                }
            }
            Action::Settings(code) => {
                self.shortcuts.settings();
                if let Some(c) = code.and_then(get) {
                    self.shortcuts.filter.text = c.id.into();
                }
            }
            Action::Search => self.shortcuts.search(),
            Action::Manual => self.shortcuts.manual(),
            Action::Import => {
                self.shortcuts.selection = Some(FileChoice::Import);
                self.requests.push(Request::Open);
            }
            Action::Export => {
                self.shortcuts.selection = Some(FileChoice::Export);
                self.requests.push(Request::SaveAs {
                    name: "MouseDraw-快捷键.json".into(),
                });
            }
            Action::Apply => {
                let Some(edit) = self.shortcuts.draft.as_ref() else {
                    return;
                };
                if edit.record.is_some() {
                    return;
                }
                let keys = edit.keys.clone();
                let path = self.shortcuts.path.clone();
                self.submit_shortcuts(move || {
                    let index = keys.index()?;
                    if let Some(path) = path {
                        keys.write(&path)?;
                    }
                    Ok(Done::Applied(keys, index))
                });
            }
        }
        self.context.request_repaint();
    }

    pub fn shortcut_windows(&mut self, ctx: &Context) {
        self.settle_temporary_tool();
        self.finish_shortcut_io(ctx);
        if !self.shortcuts.modal() || self.other_shortcut_modal() {
            return;
        }
        self.shortcuts.touch = self.android;
        let available: Vec<&'static Command> = CATALOG
            .iter()
            .filter(|c| self.supports_command(c.code))
            .collect();
        let action = self.shortcuts.show(ctx, &available);
        self.shortcut_action(action);
    }
}
