use crate::{Event, Request, View, display::Projection, input::Input};
use egui::{
    Context, FontData, FontDefinitions, FontFamily, Pos2, RawInput, Rect, ViewportId, vec2,
};
use mousedraw_canvas::{Brush, Depth, Document, Editor, Tool, rgba16};
use std::{path::PathBuf, time::Duration};

pub struct Desk {
    pub vault: mousedraw_vault::Vault,
    pub wake: crate::wake::Wake,
    pub context: Context,
    pub fonts: FontDefinitions,
    pub data: PathBuf,
    pub android: bool,
    pub size: [u32; 2],
    pub ppp: f32,
    pub max_texture: usize,
    pub backend: String,
    pub gpu_enabled: bool,
    pub resources: crate::resources::Resources,
    pub shell: crate::shell::Shell,
    pub shortcuts: crate::shortcuts::Shortcuts,
    pub gallery: crate::gallery::Gallery,
    pub filters: crate::filters::Filters,
    pub selections:crate::selection::Selections,
    pub interchange:crate::interchange::Interchange,
    pub typography:crate::typography::Typography,
    pub geometry:crate::geometry::Geometry,
    pub ai:crate::ai::Workspace,
    pub repeat:crate::repeat::Repeat,
    pub paths:crate::paths::Paths,
    pub retouch:crate::retouch::Retouch,
    pub fills:crate::fills::Fills,
    pub patterns:crate::patterns::Patterns,
    pub gradient:crate::gradient::Gradient,
    pub styles:crate::styles::Styles,
    pub bucket:crate::bucket::Bucket,
    pub history_tools:crate::history_tools::HistoryTools,
    pub scaling:crate::scaling::Scaling,
    pub actions:crate::actions::Actions,
    pub measures:crate::measure::Measures,
    pub aids:crate::guides::Guides,
    pub edits:crate::edits::Edits,
    pub materials: crate::materials::Shelf,
    pub projects: crate::project::Projects,
    pub lan: crate::lan::Lan,
    pub raw: RawInput,
    pub requests: Vec<Request>,
    pub refresh: f32,
    pub thermal: Option<u8>,
    pub memory: Option<(u32, u32, bool)>,
    pub editor: Editor,
    pub paint: crate::paint::Paint,
    pub view: View,
    pub projection: Projection,
    pub input: Input,
    pub brushes: [Brush; 3],
    pub catalogue: crate::brushes::Catalogue,
    pub dock: crate::dock::Dock,
    pub preferences: crate::preferences::Preferences,
    pub tool: Tool,
    pub color: [u8; 3],
    pub background: [u8; 3],
    pub controls: crate::gesture::Controls,
    applied_touch: (u8, bool),
    pub focus: bool,
    pub rulers: bool,
    pub tracing:mousedraw_rulers::Rulers,
    pub creative:crate::creative::Creative,
    pub drafting:crate::drafting::Drafting,
    pub grid: bool,
    pub brush_open: bool,
    pub history_open: bool,
    pub prediction: bool,
    pub finger_paint: bool,
    pub seed: u64,
    pub panel: bool,
    pub close: bool,
    pub message: String,
    pub ime: crate::ime::Editor,
    pub frame_count: u64,
    pub now: f64,
    pub timing: crate::timing::Timing,
}

pub fn slot(t: Tool) -> usize {
    match t {
        Tool::Brush => 0,
        Tool::Eraser => 1,
        Tool::Smudge => 2,
    }
}
impl Desk {
    pub fn new(data: PathBuf, android: bool, font: Option<Vec<u8>>) -> Self {
        let mut fonts = FontDefinitions::default();
        fonts.font_data.insert(
            "lucide".into(),
            FontData::from_static(lucide_icons::LUCIDE_FONT_BYTES).into(),
        );
        fonts
            .families
            .insert(FontFamily::Name("lucide".into()), vec!["lucide".into()]);
        if let Some(bytes) = font {
            let font = FontData::from_owned(bytes);
            fonts.font_data.insert("system-cjk".into(), font.into());
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .push("system-cjk".into());
            }
        }
        let doc = Document::new(1920, 1080, Depth::Sixteen).unwrap();
        let view = View::new(doc.dimensions());
        let wake = crate::wake::Wake::default();
        let resources = crate::resources::Resources::new(android);
        if let Ok(pool) = resources.queue() {
            let w = wake.clone();
            pool.on_completion(std::sync::Arc::new(move || w.notify()));
        }
        let mut gallery = crate::gallery::Gallery::default();
        gallery.open = data.is_absolute();
        let mut desk = Self {
            vault: Default::default(),
            gallery,
            filters: Default::default(),
            selections:Default::default(),
            interchange:Default::default(),
            typography:Default::default(),
            geometry:Default::default(),
            ai:Default::default(),
            repeat:Default::default(),
            paths:Default::default(),
            retouch:Default::default(),
            fills:Default::default(),
            patterns:Default::default(),
            gradient:Default::default(),
            styles:Default::default(),
            bucket:Default::default(),
            history_tools:Default::default(),
            scaling:Default::default(),
            actions:Default::default(),
            measures:Default::default(),
            aids:Default::default(),
            edits:Default::default(),
            shortcuts: crate::shortcuts::Shortcuts::new(&data),
            materials: crate::materials::Shelf::new(&data),
            wake: wake.clone(),
            context: Context::default(),
            fonts,
            catalogue: crate::brushes::Catalogue::with_wake(&data, wake.clone()),
            projects: crate::project::Projects::new(&data),
            lan: Default::default(),
            shell: crate::shell::Shell::new(android),
            preferences: crate::preferences::Preferences::new(&data),
            dock: Default::default(),
            data,
            android,
            size: [0, 0],
            ppp: 1.,
            max_texture: 4096,
            backend: String::new(),
            gpu_enabled: false,
            resources,
            raw: RawInput::default(),
            requests: Vec::new(),
            refresh: 60.,
            thermal: None,
            memory: None,
            editor: Editor::new(doc),
            paint: crate::paint::Paint::with_wake(wake),
            view,
            projection: Projection::default(),
            input: Input::default(),
            brushes: [Tool::Brush, Tool::Eraser, Tool::Smudge].map(Brush::studio_default),
            tool: Tool::Brush,
            color: [157, 21, 38],
            background: [255; 3],
            controls: Default::default(),
            applied_touch: (0, true),
            focus: false,
            rulers: false,
            tracing: Default::default(),
            creative:Default::default(),drafting:Default::default(),
            grid: false,
            brush_open: false,
            history_open: false,
            prediction: true,
            finger_paint: false,
            seed: 0,
            panel: !android,
            close: false,
            message: String::new(),
            ime: Default::default(),
            frame_count: 0,
            timing: Default::default(),
            now: 0.,
        };
        desk.restore_preferences();
        desk.apply_ui_scale();
        desk.reset_graphics();
        desk
    }
    pub fn reset_graphics(&mut self) {
        self.ai.reset_graphics();
        self.projects.tabs_ui.release_textures();
        self.gallery.release_textures();
        self.filters.reset_graphics();
        self.selections.release_textures();
        self.interchange.reset_graphics();
        self.typography.reset_graphics();
        self.geometry.reset_graphics();self.repeat.reset_graphics();
        self.retouch.reset_graphics();self.patterns.reset_graphics();self.gradient.reset_graphics();self.styles.reset_graphics();self.bucket.reset_graphics();
        self.history_tools.reset_graphics();self.scaling.reset_graphics();
        self.creative.reset_graphics();
        self.measures.release_textures();
        self.aids.release_textures();
        self.materials.reset_graphics();
        self.shell.cursor = None;
        self.shell.hot = None;
        self.catalogue.reset_graphics();
        self.dock.release_textures();
        self.projection = Projection::default();
        let restore = self.ime.focused_id(&self.context)
            .and_then(|id| egui::TextEdit::load_state(&self.context, id).map(|s| (id, s)));
        self.suspend_editor();
        self.context = Context::default();
        if let Some((id, state)) = restore {
            egui::TextEdit::store_state(&self.context, id, state);
            self.context.memory_mut(|m| m.request_focus(id));
        }
        self.context.set_fonts(self.fonts.clone());
        self.configure_ui();
    }
    pub fn color16(&self) -> [u16; 4] {
        rgba16([self.color[0], self.color[1], self.color[2], 255])
    }
    pub fn brush(&self) -> &Brush {
        &self.brushes[slot(self.tool)]
    }
    pub fn brush_mut(&mut self) -> &mut Brush {
        &mut self.brushes[slot(self.tool)]
    }
    pub fn select_tool(&mut self, t: Tool) {
        self.cancel_pick();
        self.cancel_swatch();
        if !self.geometry_finish()||!self.paths_finish()||!self.guides_finish()||!self.retouch_finish()||!self.measure_finish(){return;}
        if self.input.contact.is_none() {
            self.dismiss_editor();
            self.selection_tool_reset();
            self.tool = t;
            self.input.clear_tools();
        }
    }
    pub fn interrupt(&mut self) {
        self.ai_interrupt();
        self.drafting_interrupt();
        self.cancel_ruler_drag();
        self.geometry_interrupt();
        self.repeat_interrupt();
        self.paths_interrupt();
        self.retouch_interrupt();
        self.gradient_interrupt();
        self.bucket_interrupt();
        self.measure_interrupt();
        self.guides_interrupt();
        self.selection_interrupt();
        self.cancel_layer_drag();
        self.cancel_split_gesture();
        self.cancel_adjust();
        self.cancel_swatch();
        self.gallery.cancel_gesture();
        self.materials.cancel_gesture();
        self.release_shortcuts();
        self.finish_ink();
        self.end_tryout();
        if let Some((source, id, button)) = self.input.ui.take() {
            let pos = egui::pos2(-999., -999.);
            if source==crate::Source::Finger&&let Some(cancel)=crate::gesture::ui_touch(id,crate::Phase::Cancel,pos){
                self.raw.events.push(cancel);
            }
            self.raw.events.push(egui::Event::PointerMoved(pos));
            self.raw.events.push(egui::Event::PointerButton {
                pos,
                button,
                pressed: false,
                modifiers: self.raw.modifiers,
            });
        }
        // Losing focus releases captures, but preserves the selected workbench tool.
        let i=&self.input;
        self.input=Input{pan_tool:i.pan_tool,picker:i.picker,extra:i.extra,pick_background:i.pick_background,
            zoom_tool:i.zoom_tool,turn_tool:i.turn_tool,..Default::default()};
        self.raw.events.push(egui::Event::PointerGone);
    }
    pub fn event(&mut self, event: Event) {
        if self.ai_file(&event)||self.preferences_file(&event)||self.pattern_file(&event)||self.style_file(&event)||self.gradient_file(&event)||self.retouch_file(&event)||self.actions_file(&event)||self.regions_file(&event)||self.measure_file(&event)||self.paths_file(&event)||self.filter_file(&event){return;}
        match event {
            Event::Pointer(p) => self.pointer(p),
            Event::Scroll { x, y, dx, dy } => {
                self.input.brush_buttons.cancel();
                let pos = egui::pos2(x / self.ppp, y / self.ppp);
                if self.ai_scroll(pos,dy){return;}
                if self.in_canvas(pos) && !self.editor.drawing() {
                    if self.shortcut_wheel(pos, dx, dy) {
                        return;
                    }
                    self.timing.transform();
                    let delta = dy.clamp(-250., 250.);
                    if self.raw.modifiers.alt {
                        self.view
                            .gesture(pos, pos, 1., (-delta.signum() * 5.).to_radians());
                    } else {
                        self.view.gesture(pos, pos, (delta * 0.0016).exp(), 0.);
                    }
                } else {
                    self.timing.control();
                    self.raw.events.push(egui::Event::PointerMoved(pos));
                    self.raw.events.push(egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: vec2(dx, dy),
                        modifiers: self.raw.modifiers,
                    });
                }
            }
            Event::Modifiers(m) => self.raw.modifiers = m,
            Event::Ui(mut ev) => {
                self.timing.control();
                #[cfg(feature = "open-probe")]
                let entering = self.gallery.open && matches!(ev, egui::Event::Key {
                    key: egui::Key::Enter, pressed: true, ..
                });
                #[cfg(feature = "open-probe")]
                if entering {
                    crate::open_probe::event("key_received");
                    if !self.raw.focused { crate::open_probe::event("key_blurred"); }
                    if self.ime.active() { crate::open_probe::event("key_ime"); }
                    if self.context.wants_keyboard_input() { crate::open_probe::event("key_widget"); }
                }
                if self.editor_event(&mut ev) {
                    #[cfg(feature = "open-probe")]
                    if entering { crate::open_probe::event("key_editor"); }
                    return;
                }
                if !self.shortcut_event(&ev) && !self.shortcut(&ev) {
                    self.raw.events.push(ev);
                    #[cfg(feature = "open-probe")]
                    if entering { crate::open_probe::event("key_queued"); }
                }
            }
            Event::Paste(s) => {
                if let Some(s) = self.lan.paste(s)
                    && !s.is_empty()
                {
                    let mut paste = egui::Event::Paste(s);
                    if !self.editor_event(&mut paste) {
                        self.raw.events.push(paste);
                    }
                }
            }
            Event::Pairing(text) => self.lan.pairing(text),
            Event::Close => self.prompt_close(true),
            Event::WindowState {
                custom,
                maximized,
                fullscreen,
            } => {
                self.shell.custom_window = custom;
                self.shell.maximized = maximized;
                self.shell.fullscreen = fullscreen;
            }
            Event::Focus(f) => {
                self.raw.focused = f;
                if !f {
                    self.suspend_editor();
                    self.interrupt();
                    self.raw.modifiers = Default::default();
                }
                self.raw.events.push(egui::Event::WindowFocused(f));
            }
            Event::RefreshHz(hz) => {
                if hz.is_finite() {
                    self.refresh = hz.clamp(24., 480.);
                    self.paint.set_refresh(self.refresh);
                }
            }
            Event::ThermalLevel(n) => self.thermal = Some(n.min(6)),
            Event::PowerSaver(enabled) => self.resources.adaptive.set_saving(enabled),
            Event::MemoryBudget {
                available_mib,
                total_mib,
                low,
            } => {
                #[cfg(feature = "open-probe")]
                let (available_mib, total_mib) = crate::open_probe::app_limit(available_mib, total_mib);
                let already_low = self.memory.is_some_and(|m| m.2);
                self.resources.observe_capacity(total_mib);
                self.memory = Some((available_mib, total_mib, low));
                self.paint.observe_opening_pressure(available_mib, total_mib, low);
                if low && !already_low {
                    self.event(Event::MemoryPressure);
                }
            }
            Event::MemoryPressure => {
                self.resources.trim_history_buffers();
                mousedraw_canvas::trim_layer_caches();
                self.ai.pressure();
                self.projects.tabs_ui.release_textures();
                self.gallery.release_textures();
                self.materials.reset_graphics();
                self.typography.reset_graphics();
                self.geometry.reset_graphics();self.repeat.reset_graphics();
                self.retouch.reset_graphics();self.patterns.reset_graphics();self.gradient.reset_graphics();self.styles.reset_graphics();self.bucket.reset_graphics();
                self.history_tools.reset_graphics();self.scaling.reset_graphics();
        self.creative.reset_graphics();
        self.measures.release_textures();
        self.aids.release_textures();
                self.dock.release_textures();
                self.catalogue.reset_graphics();
                self.projection = Projection::default();
                #[cfg(any(target_os = "linux", target_os = "android"))]
                self.paint.protect_active_handoff(&self.editor);
                self.resources.pressure_until = self.now + 15.;
                self.resources.trim_gpu = true;
            }
            Event::Pause | Event::Interrupted => {
                if matches!(event, Event::Pause) {
                    self.raw.focused = false;
                    self.suspend_editor();
                }
                self.interrupt();
                self.flush_projects();
                self.save_preferences(true);
            }
            Event::Resume => self.raw.focused = true,
            Event::Back => {
                if self.dismiss_editor() { return; }
                if self.cancel_swatch() || self.cancel_pick() || self.abort_finger_hold() { return; }
                if self.cancel_navigation() { return; }
                if self.ai_back()||self.repeat_cancel()||self.creative_cancel()||self.drafting_cancel()||self.cancel_ruler_drag(){return;}
                if self.cancel_edit() || self.typography_back() || self.cancel_filter() || self.interchange_back(){return;}
                if self.bucket_cancel()||self.style_cancel()||self.pattern_cancel()||self.gradient_cancel()||self.scale_cancel()||self.history_back()||self.measure_cancel()||self.retouch_cancel()||self.guides_cancel()||self.geometry_cancel()||self.paths_cancel(){return;}
                if self.cancel_adjust() || self.cancel_layer_drag() || self.shortcut_back() {
                    return;
                }
                if self.selections.modal()&&self.selection_cancel(){return;}
                if self.escape_side_palette(){return;}
                if self.input.contact.is_none()&&self.actions_cancel(){return;}
                if self.input.contact.is_some() {
                    self.paint.cancel(&mut self.editor);
                    self.timing.cancel();
                    self.input = Input::default();
                } else if self.lan.open {
                    self.lan.hide();
                } else if self.catalogue.pen_open {
                    self.catalogue.pen_open = false;
                } else if self.catalogue.studio {
                    self.end_tryout();
                    self.catalogue.studio = false;
                } else if self.brush_open {
                    self.brush_open = false;
                } else if self.projects.new_dialog.take().is_some() {
                    self.context.request_repaint();
                } else if self.close {
                    self.cancel_close();
                } else if self.shell.dismiss() || self.materials.back() || self.gallery_back() {
                    self.context.request_repaint();
                } else if self.selection_cancel()||self.end_layer_view(){
                    self.context.request_repaint();
                } else if self.focus {
                    self.focus = false;
                } else if self.android && !self.gallery.open && self.data.is_absolute() {
                    self.show_gallery();
                } else {
                    self.prompt_close(true);
                }
            }
            Event::Status(msg) => self.message = msg,
            Event::Open(ref path) if self.typography_open(Some(path.clone())) => {}
            Event::SavePath(ref path) if self.typography_save(path.clone()) => {}
            Event::OpenCancelled if self.typography_open(None)||self.typography_save(None)=>{}
            Event::Open(ref path) if self.interchange_open(Some(path.clone())) => {}
            Event::SavePath(ref path) if self.interchange_save(path.clone()) => {}
            Event::OpenCancelled if self.interchange_open(None)||self.interchange_save(None)=>{}
            Event::Open(path) if self.gallery.choosing_organization() => {
                self.gallery.organization_path(Some(path));
            }
            Event::Open(path) if self.lan.awaits_path() => self.lan.selected_path(path),
            Event::Open(path) if self.shortcuts.importing() => {
                self.shortcut_file(Some(&path));
            }
            Event::SavePath(path) if self.shortcuts.exporting() => {
                self.shortcut_file(path.as_deref());
            }
            Event::Open(path) if self.dock.importing() => self.dock.color_file(Some(path)),
            Event::SavePath(path) if self.dock.exporting() => self.dock.color_file(path),
            Event::OpenCancelled if self.dock.importing() || self.dock.exporting() => {
                self.dock.color_file(None)
            }
            Event::Open(path) if self.materials.accepts(&path) => self.material_opened(path),
            Event::SavePath(path) if self.materials.exporting() => self.material_destination(path),
            Event::Open(path) if self.catalogue.migration_next => self.catalogue.migrate(path),
            Event::Open(path)
                if self.catalogue.import_next || crate::brushes::brush_extension(&path) =>
            {
                self.catalogue.import(path)
            }
            Event::SavePath(path) if self.catalogue.exporting() => self.catalogue.export_to(path),
            Event::AndroidCopy(path) => self.import_android_copy(path),
            Event::Open(path) => self.file_opened(path),
            Event::BatchFiles(_) => {} // A dismissed batch panel must not open stale picker results.
            Event::SavePath(path) => {
                if !self.gallery.export_path(path.clone()) {
                    self.project_destination(path);
                }
            }
            Event::OpenCancelled => {
                self.gallery.organization_path(None);
                self.materials.cancel_picker();
                self.gallery.export_path(None);
                if self.shortcuts.importing() || self.shortcuts.exporting() {
                    self.shortcut_file(None);
                }
                self.lan.cancel_picker();
                self.projects.select_root = false;
                self.projects.launch = None;
                self.catalogue.import_next = false;
                self.catalogue.migration_next = false;
            }
        }
    }
    pub fn finish_ink(&mut self) {
        self.resources.cold.interrupt_preparation();
        self.cancel_pick();
        self.cancel_swatch();
        self.abort_finger_hold();
        self.input.edge = None;
        self.flush_ruler_pending();
        self.paint.finish_all(&mut self.editor, &mut self.timing);
        self.input.contact = None;
        self.input.last = None;
        self.input.spray=None;
    }
    pub fn undo(&mut self) {
        self.step_history(false);
    }
    pub fn redo(&mut self) {
        self.step_history(true);
    }
    pub fn run(&mut self, time: Duration) -> (egui::FullOutput, Option<Duration>) {
        self.wake.begin();
        self.paint.poll(&mut self.editor, &mut self.timing);
        self.receive_brushes();
        let spray = self.spray();
        self.frame_count += 1;
        self.now = time.as_secs_f64();
        if std::mem::take(&mut self.paint.trim_after_shortage) {
            self.event(Event::MemoryPressure);
        }
        // A queued close or tab switch can run before this frame is shown.
        // Leave the signal available to those guards through UI dispatch.
        let refusal = self.paint.refused_contact.then_some(self.paint.last_refused_id);
        if refusal.is_some() {
            self.message = Self::REFUSED_STROKE.into();
        }
        self.poll_resources();
        self.tick_lan();
        self.tick_selection();
        self.tick_interchange();
        self.tick_typography();
        self.tick_edits();
        self.tick_geometry();
        self.tick_repeat();
        self.tick_paths();
        self.tick_guides();
        self.tick_retouch();
        self.tick_history_tools();
        self.tick_scaling();
        self.tick_patterns();
        self.tick_gradient();
        self.tick_styles();
        self.tick_bucket();
        self.tick_actions();
        self.tick_measure();
        self.tick_ai();
        self.tick_projects();
        self.tick_tabs();
        self.tick_colors();
        self.flush_pick();
        self.tick_gallery();
        self.poll_materials();
        // Move the camera exactly once per delivered frame. egui may run
        // its layout closure more than once during the same frame.
        let edge = if self.input.edge.is_some() {
            self.advance_edge(std::time::Instant::now())
        } else { None };
        let size = vec2(self.size[0] as f32, self.size[1] as f32) / self.ppp;
        self.raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, size));
        self.raw.max_texture_side = Some(self.max_texture);
        self.raw.time = Some(self.now);
        self.raw.predicted_dt = 1. / self.refresh;
        self.raw
            .viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(self.ppp);
        let ctx = self.context.clone();
        let raw = self.take_frame_input();
        let delay_blur = self.ime.delay_blur(&raw);
        let mut editor = None;
        let out = ctx.run(raw, |ctx| {
            self.ime.begin(ctx, delay_blur);
            crate::widgets::begin_clicks(ctx);
            self.tick_finger_hold(ctx);
            if let Some(p) = self.input.gesture.timer(ctx) {
                self.pick(p);
            }
            self.ui(ctx);
            self.tick_brush_button(ctx);
            self.ime.draw(ctx);
            // Only publish the last layout pass to the platform.
            editor = crate::ime::editor_target(ctx);
            if !self.raw.events.is_empty() {
                ctx.request_repaint();
            }
            self.resource_wake(ctx);
            if self.timing.interacting() {
                // A quiet frame must release the short background throttle
                // after the last scroll or slider event, even on an idle desk.
                ctx.request_repaint();
            }
            self.project_wake(ctx);
            self.lan_wake(ctx);
            self.brush_wake(ctx);
            if let Some(period) = spray {
                ctx.request_repaint_after(period);
            }
            if let Some(period) = edge {
                ctx.request_repaint_after(period);
            }
            self.save_preferences(false);
        });
        if refusal == Some(self.paint.last_refused_id) && self.message == Self::REFUSED_STROKE {
            self.paint.refused_contact = false;
        }
        self.prepare_selected_brush();
        self.input.palette_packets.clear();
        let profile = self.controls.profile.platform_code();
        let palm = self.controls.palm_guard;
        if self.applied_touch != (profile, palm) {
            self.applied_touch = (profile, palm);
            self.requests.push(Request::TouchPolicy { profile, palm });
        }
        self.sync_editor(editor);
        if !self.android && self.shell.cursor != Some(out.platform_output.cursor_icon) {
            self.shell.cursor = Some(out.platform_output.cursor_icon);
            self.requests.push(Request::Window(crate::WindowOp::Cursor(
                out.platform_output.cursor_icon,
            )));
        }
        for cmd in &out.platform_output.commands {
            if let egui::OutputCommand::CopyText(s) = cmd {
                self.requests.push(Request::Copy(s.clone()));
            }
        }
        let next = out
            .viewport_output
            .get(&ViewportId::ROOT)
            .map(|o| o.repaint_delay)
            .filter(|&d| d < Duration::from_secs(3600));
        (
            out,
            if !self.wake.active()
                && self.paint.busy()
                && (self.paint.backlog() > 0 || self.input.contact.is_none())
            {
                Some(Duration::ZERO)
            } else {
                next
            },
        )
    }
}
