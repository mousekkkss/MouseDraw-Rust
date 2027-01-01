//! Small, device-private preferences. Imported images remain in the local library.
//! A busy input loop coalesces updates. Only a completed temp file can replace a preference file.
use crate::{
    brushes::{Choices, atomic_write},
    desk::{Desk, slot},
    gesture::Controls,
};
use mousedraw_canvas::{Brush, Tool};
mod import;
mod recovery;
#[cfg(test)]
mod deferred;
pub use import::{IMPORT_LIMIT,ImportPreview,preview_import};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::mpsc::{self, Receiver, SyncSender},
    thread::JoinHandle,
    time::Duration,
};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    geometry:crate::geometry::Settings,
    #[serde(default)]
    gradient:crate::gradient::Settings,
    #[serde(default)]
    bucket:crate::bucket::Settings,
    #[serde(default)]
    paths:crate::paths::Preferences,
    #[serde(default)]
    aids:crate::guides::Preferences,
    #[serde(default)]
    history:crate::history_tools::Preferences,
    #[serde(default)]
    measures:crate::measure::Preferences,
    #[serde(default)]
    selection:crate::selection::Preferences,
    #[serde(default)]
    shell: Option<crate::shell::Options>,
    #[serde(default)]
    dock: Option<crate::dock::Layout>,
    #[serde(default)]
    project: Option<ProjectPreferences>,
    #[serde(default)]
    budget: Option<crate::resources::Budget>,
    choices: Choices,
    color: [u8; 3],
    background: [u8; 3],
    controls: Controls,
    prediction: bool,
    finger_paint: bool,
    tool: Tool,
    panel: bool,
    #[serde(default)]
    layer_strip:Option<bool>,
    #[serde(default)]
    grid: bool,
    #[serde(default)]
    rulers: bool,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct ProjectPreferences {
    delay: u32,
    hibernate: u32,
    root: std::path::PathBuf,
    presets: Vec<(String, u32, u32, u32)>,
}
// Open and validate the original file immediately, but reserve a thread
// only when a debounced update or a foreground flush actually needs it.
enum Sink {
    Deferred { store: recovery::Store, rewrite: bool },
    Running(Writer),
}
fn write_state(store: &mut recovery::Store, state: &State) -> Result<(), String> {
    serde_json::to_vec(state).map_err(|_| "设置编码失败".to_string())
        .and_then(|bytes| store.save(bytes))
}
struct Writer {
    send: Option<SyncSender<State>>,
    errors: Receiver<String>,
    handle: Option<JoinHandle<()>>,
}
impl Writer {
    fn start(mut store: recovery::Store) -> Option<Self> {
        let (tx, rx) = mpsc::sync_channel::<State>(1);
        let (alert, errors) = mpsc::sync_channel(1);
        let handle = std::thread::Builder::new()
            .name("local-preferences".into())
            .spawn(move || {
                for state in rx {
                    if let Err(e) = write_state(&mut store, &state) {
                        let _ = alert.try_send(format!("无法保存本机设置  {e}"));
                    }
                }
            })
            .ok()?;
        Some(Self { send: Some(tx), errors, handle: Some(handle) })
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        self.send.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
#[derive(Default)]
pub struct Preferences {
    last: Option<State>,
    recovered: Option<recovery::Groups>,
    notice:Option<String>,
    failed:bool,
    brushes: Option<[Brush; 3]>,
    sink: Option<Sink>,
    changed_at: Option<f64>,
}
const LIMIT: u64 = 8 << 20;
impl Preferences {
    pub fn recovery_notice(&self)->Option<&str>{self.notice.as_deref()}
    pub fn new(data: &Path) -> Self {
        if !data.is_absolute() {
            return Self::default();
        }
        let recovery::Opened{state:mut last,groups:recovered,store,note:notice}=recovery::open(data.join("preferences.json"));
        // Restored groups and legacy dock settings still need their first
        // protected write, even when the in-memory snapshot matches.
        let rewrite = notice.is_some() || last.as_ref().is_some_and(|s| s.dock.is_none());
        if let Some(state) = &mut last
            && state.dock.is_none()
        {
            state.dock = recovery::dock(&data.join("desktop-dock.json"));
        }
        Preferences {
            last,
            sink: store.map(|store| Sink::Deferred { store, rewrite }),
            recovered,
            notice,
            ..Default::default()
        }
    }
}
impl Desk {
    fn preference_state(&self,tool:Tool,color:[u8;3],background:[u8;3])->State{
        let mut shell = self.shell.options.clone();
        if let Some(swatch) = self.input.swatch { swatch.rollback_anchor(&mut shell); }
        State {
            geometry:self.geometry.settings,
            gradient:self.gradient.settings.clone(),
            bucket:self.bucket.settings.clone(),
            paths:self.paths.preferences().clone(),
            aids:self.aids.preferences().clone(),
            history:self.history_tools.prefs.clone(),
            measures:self.measures.preferences().clone(),
            selection:self.selections.preferences(),
            shell: Some(shell),
            dock: Some(self.dock.layout.clone()),
            project: Some(ProjectPreferences {
                delay: self.projects.delay_ms,
                hibernate: self.projects.dormant_after,
                root: self.projects.root.clone(),
                presets: self.projects.presets.clone(),
            }),
            budget: Some(self.resources.limits.clone()),
            choices: self.catalogue.choices.clone(),
            controls: self.controls,
            prediction: self.prediction,
            finger_paint: self.finger_paint,
            tool,
            color,
            background,
            panel: self.panel,
            layer_strip:Some(self.shell.layer_strip),
            grid: self.grid,
            rulers: self.rulers,
        }
    }
    pub fn restore_preferences(&mut self) {
        if let Some(note)=self.preferences.recovery_notice(){self.message=note.into();}
        if let Some(groups)=self.preferences.recovered.take(){
            let mut base=self.preferences.last.take()
                .unwrap_or_else(||self.preference_state(self.tool,self.color,self.background));
            groups.merge(&mut base);
            self.preferences.last=Some(base);
        }
        if let Some(state) = &self.preferences.last {
            self.selections.restore_preferences(state.selection.clone());
            self.geometry.settings=state.geometry;
            self.gradient.settings=state.gradient.clone().validated();
            self.bucket.settings=state.bucket.clone();
            self.paths.restore_preferences(state.paths.clone());
            self.aids.restore_preferences(state.aids.clone());
            self.history_tools.prefs=state.history.clone();
            self.measures.restore_preferences(state.measures.clone());
            if let Some(layout) = &state.dock {
                self.dock.layout = layout.clone().validated();
            }
            if let Some(opts) = &state.shell {
                self.shell.options = opts.clone().validated();
            }
            if let Some(p) = &state.project {
                self.projects.delay_ms = p.delay.clamp(250, 3000);
                self.projects.dormant_after = p.hibernate.min(600);
                if !self.android && p.root.is_absolute() {
                    self.projects.root = p.root.clone();
                    self.projects.current.directory = p.root.clone();
                }
                self.projects.presets = p
                    .presets
                    .iter()
                    .filter(|(s, w, h, dpi)| {
                        !s.trim().is_empty()
                            && s.chars().count() <= 40
                            && (1..=65536).contains(w)
                            && (1..=65536).contains(h)
                            && (1..=2400).contains(dpi)
                    })
                    .take(512)
                    .cloned()
                    .collect();
            }
            if let Some(budget) = &state.budget {
                self.resources
                    .configure(budget.clone().validated(self.android));
            }
            self.catalogue.choices = state.choices.clone();
            self.controls = state.controls;
            self.color = state.color;
            self.background = state.background;
            self.prediction = state.prediction;
            self.finger_paint = state.finger_paint;
            self.tool = state.tool;
            self.panel = state.panel;
            if let Some(visible)=state.layer_strip{self.shell.layer_strip=visible;}
            self.grid = state.grid;
            self.rulers = state.rulers;
            for t in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
                if let Some(brush) = self.catalogue.restore(t) {
                    self.brushes[slot(t)] = brush;
                }
            }
        }
    }
    pub fn save_preferences(&mut self, flush: bool) {
        self.persist_preferences(flush, false);
    }
    fn persist_preferences(&mut self, flush: bool, exiting: bool) {
        let (tool, color, background) = self.committed_ink();
        let prefs = &mut self.preferences;
        let Some(sink) = prefs.sink.as_ref() else {
            return;
        };
        if let Sink::Running(writer) = sink && let Ok(msg) = writer.errors.try_recv() {
            self.message = msg.clone();
            prefs.notice=Some(msg);
            prefs.failed=true;
        }
        if !flush && (self.input.contact.is_some() || self.input.swatch.is_some()
            || self.context.input(|i| i.pointer.any_down()))
        {
            return;
        }
        let same = prefs.last.as_ref().is_some_and(|s| {
            s.controls == self.controls
                && self.selections.matches_preferences(&s.selection)
                && self.geometry.settings==s.geometry
                && self.gradient.settings==s.gradient
                && self.bucket.settings==s.bucket
                && self.paths.preferences()==&s.paths
                && self.aids.preferences()==&s.aids
                && self.history_tools.prefs==s.history
                && self.measures.preferences()==&s.measures
                && s.dock.as_ref() == Some(&self.dock.layout)
                && s.shell.as_ref() == Some(&self.shell.options)
                && s.budget.as_ref() == Some(&self.resources.limits)
                && s.project.as_ref().is_some_and(|p| {
                    p.delay == self.projects.delay_ms
                        && p.hibernate == self.projects.dormant_after
                        && p.root == self.projects.root
                        && p.presets == self.projects.presets
                })
                && s.prediction == self.prediction
                && s.finger_paint == self.finger_paint
                && s.color == color
                && s.background == background
                && s.tool == tool
                && s.panel == self.panel
                && s.layer_strip==Some(self.shell.layer_strip)
                && self.grid == s.grid
                && self.rulers == s.rulers
                && s.choices == self.catalogue.choices
        }) && prefs.brushes.as_ref() == Some(&self.brushes);
        if same && !(flush&&prefs.failed) {
            prefs.changed_at = None;
            return;
        }
        if !flush && self.now - *prefs.changed_at.get_or_insert(self.now) < 0.25 {
            self.context
                .request_repaint_after(Duration::from_millis(265));
            return;
        }
        for t in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
            self.catalogue.remember(t, &self.brushes[slot(t)]);
        }
        let next=self.preference_state(tool,color,background);
        let prefs=&mut self.preferences;
        if let Some(Sink::Deferred { rewrite, .. }) = &prefs.sink {
            // On first observation the brush snapshot is still empty.
            // Compare after remember() so the first tuning is not lost.
            if !*rewrite && prefs.last.as_ref() == Some(&next) {
                prefs.brushes = Some(self.brushes.clone());
                prefs.changed_at = None;
                return;
            }
            let Some(Sink::Deferred { mut store, .. }) = prefs.sink.take() else { unreachable!() };
            if exiting {
                // No writes in flight. Teardown would immediately join a
                // new worker, which may not fit under address-space pressure.
                let _ = write_state(&mut store, &next);
                return;
            }
            let Some(writer) = Writer::start(store) else {
                self.message = "无法启动本机设置保存线程，本次更改不会写入磁盘。".into();
                prefs.notice = Some(self.message.clone());
                return;
            };
            prefs.sink = Some(Sink::Running(writer));
        }
        let Some(Sink::Running(writer)) = &prefs.sink else {
            return;
        };
        let Some(tx) = &writer.send else { return; };
        let sent = if flush {
            tx.send(next.clone()).is_ok()
        } else {
            tx.try_send(next.clone()).is_ok()
        };
        if sent {
            prefs.failed=false;
            prefs.brushes = Some(self.brushes.clone());
            prefs.last = Some(next);
            prefs.changed_at = None;
        } else if !flush {
            self.context
                .request_repaint_after(Duration::from_millis(200));
        }
    }
}
impl Drop for Desk {
    fn drop(&mut self) {
        self.persist_preferences(true, true);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn temporary_quick_mask_colors_are_not_saved_as_paint_preferences(){
        let dir=tempfile::tempdir().unwrap();
        {
            let mut d=Desk::new(dir.path().into(),false,None);
            d.gallery.open=false;
            d.color=[40,173,211];d.background=[204,180,7];d.tool=Tool::Smudge;
            assert!(d.run_command(204));
            assert_eq!(d.color,[0;3]);
            d.save_preferences(true);
        }
        let reopened=Desk::new(dir.path().into(),false,None);
        assert_eq!(reopened.color,[40,173,211]);
        assert_eq!(reopened.background,[204,180,7]);
        assert_eq!(reopened.tool,Tool::Smudge);
    }
    #[test]
    fn persisted_independent_eraser_and_pen_pressure() {
        let dir = tempfile::tempdir().unwrap();
        let mk = || Desk::new(dir.path().into(), false, None);
        {
            let mut d = mk();
            d.brushes[0].size = 15.;
            d.brushes[1].size = 99.;
            d.brushes[2].smudge_strength = 0.234;
            d.color = [12, 56, 42];
            d.controls.peak = 0.85;
            d.save_preferences(true);
        }
        let d = mk();
        assert_eq!(d.color, [12, 56, 42]);
        assert_eq!(d.controls.peak, 0.85);
        assert_eq!(d.brushes[0].size, 15.);
        assert_eq!(d.brushes[1].size, 99.);
        assert_eq!(d.brushes[2].smudge_strength, 0.234);
    }
}
