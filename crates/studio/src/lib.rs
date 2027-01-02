//! Cross-platform native painting desk. The shell owns its event loop and window.
//! A surface may disappear during rotation or device loss without destroying the desk.
mod brushes;
mod commands;
mod creative;
mod drafting;
mod desk;
mod display;
mod dock;
mod edits;
mod filters;
mod gallery;
#[cfg(feature = "open-probe")]
mod open_probe;
mod gesture;
mod gpu;
mod frame_wait;
mod guides;
mod ime;
mod input;
mod layout_input;
mod interchange;
mod lan;

// Explicit opt-in for the isolated peer test executable only. The
// workbench and offline drawing trial never enable this feature.
#[cfg(all(feature = "peer-trial", not(test)))]
#[doc(hidden)]
pub mod synthetic_peer {
    pub use crate::lan::tests::process::{replica, separate_host};
    pub use crate::lan::tests::process::direct::{receive_direct, source_peer};
}
mod materials;
mod paint;
mod dry;
mod platform;
mod preferences;
mod project;
mod resources;
mod selection;
mod typography;
mod geometry;
mod ai;
mod repeat;
mod paths;
mod retouch;
mod fills;
mod patterns;
mod gradient;
mod workbench;
mod styles;
mod bucket;
mod history_tools;
mod scaling;
mod actions;
mod measure;
mod shell;
mod shortcuts;
#[cfg(test)]
mod tests;
mod timing;
#[cfg(feature = "device-trial")]
mod trial;
mod ui;
mod view;
mod wake;
mod widgets;
use desk::Desk;
pub use platform::{Event, Phase, Pointer, Request, Source, WindowOp};
pub use edits::system::{ImageClipboard, ImageFormat, Prepared as PreparedImage};
pub use mousedraw_interchange::camera::EXTENSIONS as CAMERA_EXTENSIONS;
#[cfg(test)]
#[path="../../interchange/src/camera/fixture.rs"]
pub(crate) mod camera_fixture;
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
pub use view::View;

pub struct App {
    display: Option<gpu::Display>,
    intake: frame_wait::Intake,
    recovering: Option<([u32; 2], f32)>,
    layout_input: layout_input::Pending,
    desk: Desk,
    start: Instant,
    #[cfg(feature = "device-trial")]
    trial: Option<trial::Trial>,
}
impl App {
    /// Platform code supplies the device-local vault before the window
    /// starts. Database and credential operations only run on workers.
    pub fn set_vault(&mut self, vault: mousedraw_vault::Vault) {
        self.desk.vault = vault;
    }

    pub fn shortcut_key(
        &mut self,
        key: &str,
        pressed: bool,
        repeat: bool,
        modifiers: egui::Modifiers,
    ) -> bool {
        self.desk.shortcut_key(key, pressed, repeat, modifiers)
    }
    pub fn set_waker(&mut self, wake: std::sync::Arc<dyn Fn() + Send + Sync + 'static>) {
        // Acquisition completions must not be hidden behind an ink wake
        // that has already been scheduled for this very frame.
        if self.desk.android { self.intake.wake = Some(wake.clone()); }
        self.desk.wake.bind(wake);
    }
    pub fn new(data: PathBuf, android: bool, font: Option<Vec<u8>>) -> Self {
        #[cfg(feature = "device-trial")]
        let trial = trial::Trial::open(&data, android);
        #[cfg(feature = "open-probe")]
        open_probe::start(&data, android);
        #[cfg(feature = "device-trial")]
        let data = trial.as_ref().map_or(data, trial::Trial::workspace);
        Self {
            #[cfg(feature = "device-trial")]
            trial,
            display: None,
            intake: Default::default(),
            recovering: None,
            layout_input: Default::default(),
            desk: Desk::new(data, android, font),
            start: Instant::now(),
        }
    }
    /// Release the GPU after a temporary device failure on the same live
    /// window. A real window replacement must still call `detach`, even if
    /// a retry has not acquired a display yet.
    pub fn suspend_graphics(&mut self) {
        self.cancel_intake();
        self.display = None;
        self.recovering.get_or_insert((self.desk.size, self.desk.shell.native_scale));
    }
    fn native_scale(value: f32) -> f32 {
        if value.is_finite() && value > 0. { value.clamp(0.5, 6.) } else { 1. }
    }
    fn prepare_attach(&mut self, size: [u32; 2], scale: f32) {
        let scale = Self::native_scale(scale);
        let compatible = self.display.is_none()
            && self.recovering == Some((size, scale))
            && self.desk.size == size
            && self.desk.shell.native_scale == scale
            && !size.contains(&0);
        if !compatible {
            self.detach();
        } else if self.desk.input.contact.is_none() {
            // Captures belonging to an old GUI context cannot cross a
            // context reset. The CPU brush and its sample log can.
            self.desk.interrupt();
        }
    }
    /// # Safety
    /// Both handles must be valid native handles for a single window. The platform
    /// must call detach on the owner thread before destroying or releasing either.
    pub unsafe fn attach(
        &mut self,
        display: RawDisplayHandle,
        window: RawWindowHandle,
        width: u32,
        height: u32,
        scale: f32,
    ) -> Result<(), String> {
        self.prepare_attach([width, height], scale);
        // SAFETY: see contract above. No window handle is retained after detach.
        let mut target = unsafe { gpu::Display::attach(display, window, width, height) }?;
        let startup_notice = target.gpu.startup_notice.take();
        self.desk.backend = target.gpu.label.clone();
        self.desk.gpu_enabled = target.gpu.composite;
        self.desk.max_texture = target.gpu.max_size as usize;
        self.display = Some(target);
        self.restore_viewport(width, height, scale);
        if let Some(notice) = startup_notice {
            self.desk.event(Event::Status(notice));
        }
        Ok(())
    }
    fn restore_viewport(&mut self, width: u32, height: u32, scale: f32) {
        self.recovering = None;
        self.desk.reset_graphics();
        self.resize(width, height, scale);
    }
    pub fn detach(&mut self) {
        self.cancel_intake();
        self.recovering = None;
        self.layout_input.invalidate(self.desk.frame_count);
        self.desk.suspend_editor();
        self.desk.interrupt();
        self.display = None;
    }
    pub fn window_limited(&self)->bool {
        self.display.as_ref().is_some_and(gpu::Display::oversized)
    }
    pub fn resize(&mut self, width: u32, height: u32, scale: f32) {
        let scale = Self::native_scale(scale);
        let pixels_changed = self.desk.size != [width, height];
        if pixels_changed || self.desk.shell.native_scale != scale {
            self.cancel_intake();
            // A monitor/density change can leave exactly the same number of
            // physical pixels but change every pointer-to-document mapping.
            self.recovering = None;
            self.layout_input.invalidate(self.desk.frame_count);
            self.desk.interrupt();
        }
        if let Some(d) = self.display.as_mut()
            && let Some(limit) = d.resize(width,height)
        {
            // Recovery on a different adapter can lower its limit even
            // with unchanged dimensions. Preserve any actual ink first.
            if self.desk.input.contact.is_some(){self.desk.interrupt();}
            self.layout_input.invalidate(self.desk.frame_count);
            self.desk.requests.push(Request::WindowLimit(limit));
        }
        self.desk.size = [width, height];
        self.desk.shell.native_scale = scale;
        self.desk.apply_ui_scale();
    }
    /// Native platforms with a comparable monotonic sample clock can
    /// backdate the preview without changing any recorded point or pressure.
    pub fn pointer_at(&mut self, p: Pointer, sampled: Instant) {
        #[cfg(feature = "device-trial")]
        if matches!(p.phase, Phase::Down) {
            self.stop_trial("input");
        }
        self.route_pointer(p,Some(sampled));
    }
    fn deliver_pointer(&mut self,p:Pointer,sampled:Option<Instant>) {
        // A pen may replace a finger stroke. A second touch over a live
        // pen must not change its packet or worker policy.
        if p.phase == Phase::Down && self.desk.thermal.is_some()
            && self.desk.input.contact.is_none_or(|(owner, _)| {
                owner == Source::Finger && matches!(p.source, Source::Pen | Source::Eraser)
            })
        {
            self.desk.contact_heat(self.start);
        }
        #[cfg(feature="diagnostics")]
        self.desk.paint.diagnostics.clock(sampled);
        self.desk.event(Event::Pointer(p));
        #[cfg(feature="diagnostics")]
        self.desk.paint.diagnostics.clock(None);
        if matches!(p.phase, Phase::Down | Phase::Move)
            && self.desk.input.contact == Some((p.source, p.id))
            && let Some(sampled)=sampled
        {
            self.desk.paint.date_sample(p.time_us, sampled);
        }
    }
    pub fn event(&mut self, event: Event) {
        if matches!(event, Event::Pause | Event::Close | Event::Focus(false) | Event::Interrupted
            | Event::MemoryPressure | Event::MemoryBudget { low: true, .. })
        {
            self.cancel_intake();
        }
        #[cfg(feature = "device-trial")]
        if matches!(event, Event::MemoryPressure | Event::MemoryBudget {low:true,..}) {
            self.stop_trial("memory");
        } else if matches!(event, Event::Pointer(Pointer {phase:Phase::Down,..}) | Event::Scroll{..}) {
            self.stop_trial("input");
        } else if matches!(event, Event::Back | Event::Close | Event::Pause) {
            self.stop_trial("interrupted");
        } else if matches!(event, Event::Focus(false) | Event::Interrupted)
            && self.trial.as_ref().is_some_and(trial::Trial::started)
        {
            self.stop_trial("focus");
        }
        match event {
            Event::Pointer(p)=>return self.route_pointer(p,None),
            Event::Scroll{x,y,dx,dy}=>return self.route_scroll(x,y,dx,dy),
            Event::ThermalLevel(level) => {
                self.desk.resources.adaptive.note_heat(self.start.elapsed().as_secs_f64(), level);
            }
            Event::Pause|Event::Focus(false)|Event::Interrupted|Event::Close=>{
                self.layout_input.discard();
            }
            Event::Back if self.layout_input.cancel_press()=>return,
            Event::Ui(egui::Event::Key {
                key: egui::Key::Escape, pressed: true, repeat: false, ..
            }) if self.cancel_layout_gesture() => return,
            _=>{}
        }
        if (matches!(event, Event::MemoryPressure)
            || matches!(event, Event::MemoryBudget { low: true, .. })
                && !self.desk.memory.is_some_and(|m| m.2))
            && let Some(display) = self.display.as_mut()
        {
            mousedraw_preview::trim(&mut display.gpu.renderer);
            display.gpu.refine.trim(&mut display.gpu.renderer);
            mousedraw_composite_gpu::trim(&mut display.gpu.renderer);
        }
        self.desk.event(event);
    }
    /// Hint for a complete, already delivered native batch. There is no
    /// buffering or timer across callbacks. Pair with end_pointer_batch.
    pub fn begin_pointer_batch(&mut self, records: usize) -> bool {
        self.desk.paint.begin_native_history(records)
    }
    /// A contiguous run of moves from one stylus, ending in its real up.
    /// Only for native bridges which have inspected the whole buffer.
    pub fn begin_lift_batch(&mut self, records: usize) -> bool {
        self.desk.paint.begin_lift_history(records)
    }
    /// Call once after a native pointer batch, including historical points.
    /// No new render request or synthetic pointer is created here.
    pub fn end_pointer_batch(&mut self) {
        self.desk.paint.packet_complete(&mut self.desk.editor,&mut self.desk.timing,Instant::now());
    }
    /// Called by the owner after consuming a native worker notification.
    /// When another contact is waiting for its predecessor's pixels, arm
    /// both notification layers *before* polling. The ordinary path still
    /// coalesces completions until the next display frame.
    pub fn worker_ready(&mut self, rearm_native: impl FnOnce()) {
        let held = self.frame_pending();
        #[cfg(feature = "device-trial")]
        if held && let Some(trial) = &mut self.trial { trial.surface_counts[3] += 1; }
        if self.desk.paint.queued_contact() || held {
            rearm_native();
            self.desk.wake.begin();
        }
        // A replay packet uses the same end_pointer_batch as a frame-
        // delivered packet. Never refill twice for one descriptor event.
        #[cfg(feature = "device-trial")]
        if !(held && self.desk.android
            && self.trial.as_ref().is_some_and(trial::Trial::streaming)
            && !self.frame_ready() && self.held_trial_packet())
        {
            self.end_pointer_batch();
        }
        #[cfg(not(feature = "device-trial"))]
        self.end_pointer_batch();
        // The normal packet refill can leave a completed prefix queued
        // when all motion is already dispatched. During a slow Android
        // acquire, use the same prefix-only gate as layout. A ready surface
        // goes straight to its continuation. The final seal stays for poll.
        if held && self.desk.android && self.desk.paint.busy() && !self.frame_ready() {
            self.desk.paint.before_canvas(&mut self.desk.editor, &mut self.desk.timing);
        }
    }
    pub fn frame(&mut self) -> Result<Option<Duration>, String> {
        if !self.display.as_ref().is_some_and(|d| d.ready(self.desk.size)) {
            if self.frame_pending() { self.cancel_intake(); }
            return Ok(None);
        }
        let continuation = self.intake.held.take();
        let (start, acquiring, asynchronous) = if let Some((start, acquiring)) = continuation {
            #[cfg(feature = "device-trial")]
            if let Some(trial) = &self.trial { trial.disarm_stream(); }
            (start, acquiring, false)
        } else {
            #[cfg(feature = "device-trial")]
            self.step_trial();
            // Poll and start pigment work once, even when the continuation
            // is reached via a watchdog instead of the original fd signal.
            let start = Instant::now();
            let asynchronous = self.desk.android && self.intake.enabled(start,
                self.desk.raw.focused, self.desk.low_memory(), self.desk.memory);
            // Clear the desk latch before taking any replies. A completion
            // racing the poll must still be able to refill the next slot.
            if asynchronous { self.desk.wake.begin(); }
            self.desk.paint.before_acquire(&mut self.desk.editor,&mut self.desk.timing);
            (start, Instant::now(), asynchronous)
        };
        let intake = acquiring.duration_since(start);
        let Some(target) = self.display.as_mut() else { return Ok(None); };
        let result = if continuation.is_some() {
            target.acquire_async(None, false)
        } else if asynchronous {
            target.acquire_async(self.intake.wake.clone(), true)
        } else {
            target.acquire()
        };
        #[cfg(feature = "device-trial")]
        if continuation.is_some() && result.is_err() && let Some(trial) = &mut self.trial {
            trial.surface_counts[2] += 1;
        }
        let frame = match result? {
            gpu::Acquisition::Frame(frame) => frame,
            gpu::Acquisition::Pending => {
                self.intake.held = Some((start, acquiring));
                #[cfg(feature = "device-trial")]
                if let Some(trial) = &mut self.trial {
                    if continuation.is_none() { trial.surface_counts[0] += 1; }
                    if let Err(status) = trial.arm_stream(self.intake.wake.as_ref()) {
                        self.stop_trial(status);
                    }
                }
                return Ok(None);
            }
            gpu::Acquisition::Later(delay) => {
                #[cfg(feature = "device-trial")]
                if continuation.is_some() && let Some(trial) = &mut self.trial { trial.surface_counts[2] += 1; }
                return Ok(Some(delay));
            }
        };
        let acquired = Instant::now();
        if self.desk.android {
            self.intake.observe(acquired, acquired.duration_since(acquiring), self.desk.refresh);
        }
        #[cfg(feature = "device-trial")]
        if continuation.is_some() && let Some(trial) = &mut self.trial {
            trial.surface_counts[1] += 1;
            trial.surface_counts[4] += acquired.duration_since(acquiring).as_micros() as u64;
            if let Some([start, returned]) = target.completed_read() {
                trial.surface_wait.observe(acquiring, start, returned, acquired);
            }
        }
        #[cfg(feature="diagnostics")]
        self.desk.paint.diagnostics.before_frame();
        self.desk
            .timing
            .surface
            .record(acquired.duration_since(acquiring));
        target.gpu.refine.register(&target.gpu.device,&mut target.gpu.renderer,&mut self.desk);
        let (out, next) = self.desk.run(self.start.elapsed());
        target.gpu.refine.stage(&self.desk);
        let rendered = Instant::now();
        self.desk
            .timing
            .widgets
            .record(intake + rendered.duration_since(acquired));
        if std::mem::take(&mut self.desk.resources.trim_gpu) {
            mousedraw_composite_gpu::trim(&mut target.gpu.renderer);
            self.desk.resources.gpu = None;
        }
        let material_budget = self.desk.limit_previews().then(|| {
            (self.desk.resources.active_budget(self.desk.low_memory()) / 2) as usize
        });
        mousedraw_preview::set_material_budget(
            &mut target.gpu.renderer, material_budget, self.desk.paint.busy(),
        );
        let view = frame.texture.create_view(&Default::default());
        target
            .gpu
            .draw(&self.desk.context, out, &view, self.desk.size);
        let submitted = Instant::now();
        self.desk
            .timing
            .submit
            .record(submitted.duration_since(rendered));
        // Waiting for the previous flip is not CPU saturation. In particular
        // don't throttle all work on a perfectly paced high-refresh surface.
        let work = intake + submitted.duration_since(acquired);
        self.desk.resources.frame_ms = work.as_secs_f32() * 1000.;
        self.desk
            .timing
            .prepared(work, self.desk.refresh, self.desk.paint.busy());
        frame.present();
        #[cfg(feature = "open-probe")]
        open_probe::presented(&self.desk, rendered, submitted);
        #[cfg(feature="diagnostics")]
        if self.desk.paint.diagnostics.active(){
            let active=self.desk.paint.busy()||self.desk.timing.interacting();
            self.desk.paint.diagnostics.present(paint::diagnostics::Frame{
                start,acquiring,acquired,rendered,submitted,returned:Instant::now(),active,refresh:self.desk.refresh,
            });
        }
        let projection = mousedraw_composite_gpu::take_prepared(&mut target.gpu.renderer);
        self.desk.resources.observe_projection(projection);
        // An advisory budget change can leave a previously visible canvas
        // without any callback. Release it even if there is no next frame.
        if projection.is_none() && std::mem::take(&mut self.desk.resources.trim_gpu) {
            mousedraw_composite_gpu::trim(&mut target.gpu.renderer);
        }
        self.desk.timing.present(start, self.desk.editor.drawing());
        if self.publish_layout() {
            return Ok(Some(Duration::ZERO));
        }
        #[cfg(feature = "device-trial")]
        if self.trial.is_some() {
            return Ok(Some(Duration::ZERO));
        }
        let now = Instant::now();
        let next = next.map(|d| d.saturating_sub(now.duration_since(acquired)));
        Ok(self.desk.paint.next_frame(now, next))
    }
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.desk.requests)
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    use mousedraw_canvas::Tiles;

    fn with_pen_down(android: bool) -> App {
        let mut app = App::new(PathBuf::new(), android, None);
        app.resize(1024, 720, 1.);
        for n in 1..=3 {
            let _ = app.desk.run(Duration::from_millis(16 * n));
        }
        sample(&mut app, Phase::Down, 0);
        assert_eq!(app.desk.input.contact, Some((Source::Pen, 31)));
        app
    }
    fn sample(app: &mut App, phase: Phase, n: u64) {
        let center = app.desk.view.rect.center() * app.desk.ppp;
        app.pointer_at(Pointer {
            id: 31,
            source: Source::Pen,
            phase,
            x: center.x - 46. + 23. * n as f32,
            y: center.y + if n == 2 { 27. } else { 0. },
            time_us: 100_000 + 4167 * n,
            pressure: 0.96 - 0.15 * n as f32,
            tilt_x: 0.17,
            tilt_y: -0.25,
            azimuth: 0.5,
            buttons: u32::from(matches!(phase, Phase::Down | Phase::Move)),
        }, Instant::now());
    }
    fn stroke(android: bool, retry: bool) -> Tiles {
        let mut app = with_pen_down(android);
        sample(&mut app, Phase::Move, 1);
        if retry {
            app.suspend_graphics();
            app.prepare_attach([1024, 720], 1.);
            // A failed first acquisition, then another real motion event
            // before a later retry can rebuild the GUI context.
            app.suspend_graphics();
        }
        sample(&mut app, Phase::Move, 2);
        if retry {
            app.prepare_attach([1024, 720], 1.);
            app.restore_viewport(1024, 720, 1.);
            assert_eq!(app.desk.input.contact, Some((Source::Pen, 31)));
            assert!(app.recovering.is_none());
        }
        sample(&mut app, Phase::Move, 3);
        sample(&mut app, Phase::Up, 4);
        app.desk.finish_ink();
        assert_eq!(app.desk.paint.committed, 1);
        assert_eq!(app.desk.editor.history().count(), 1);
        let result = app.desk.editor.doc().current_plane().clone();
        assert!(app.desk.editor.undo());
        assert_eq!(app.desk.editor.doc().stored_tiles(), 0);
        result
    }
    #[test]
    fn graphics_retry_in_the_same_window_keeps_every_real_sample() {
        for android in [true, false] {
            let expected = stroke(android, false);
            let actual = stroke(android, true);
            assert!(!expected.is_empty());
            assert_eq!(expected.len(), actual.len());
            for (key, tile) in expected.iter() {
                assert_eq!(tile.pixels(), actual.tile(key).unwrap().pixels());
            }
        }
    }
    #[test]
    fn density_change_at_constant_pixel_size_commits_only_the_old_contact() {
        let mut app = with_pen_down(true);
        sample(&mut app, Phase::Move, 1);
        app.resize(1024,720,1.);
        assert_eq!(app.desk.input.contact, Some((Source::Pen,31)));
        app.resize(1024,720,1.5);
        assert!(app.desk.input.contact.is_none());
        assert_eq!(app.desk.editor.history().count(),1);
        assert_eq!(app.desk.paint.committed,1);
        let revision=app.desk.editor.revision();
        sample(&mut app,Phase::Move,2);
        sample(&mut app,Phase::Up,3);
        app.resize(1024,720,1.);
        assert_eq!(app.desk.editor.revision(),revision);
        assert_eq!(app.desk.paint.committed,1);
        assert!(app.desk.editor.undo());
        assert_eq!(app.desk.editor.doc().stored_tiles(),0);
    }
    #[test]
    fn hidden_window_retry_respects_cancel_lift_rotation_and_focus_loss() {
        for boundary in 0..6 {
            let mut app = with_pen_down(true);
            app.suspend_graphics();
            sample(&mut app, Phase::Move, 1);
            match boundary {
                0 => sample(&mut app, Phase::Cancel, 2),
                1 => sample(&mut app, Phase::Up, 2),
                2 => app.prepare_attach([720, 1024], 1.),
                3 => app.prepare_attach([1024, 720], 2.),
                4 => app.event(Event::Focus(false)),
                _ => app.detach(),
            }
            assert!(app.desk.input.contact.is_none());
            app.detach();
            assert!(app.recovering.is_none());
            assert_eq!(app.desk.editor.history().count(), usize::from(boundary != 0));
            assert_eq!(app.desk.editor.doc().stored_tiles() == 0, boundary == 0);
        }
    }
}
