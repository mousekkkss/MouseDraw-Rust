//! Cross-platform native painting desk. The shell owns its event loop and window.
//! A surface may disappear during rotation or device loss without destroying the desk.
mod brushes;
mod commands;
mod desk;
mod display;
mod dock;
mod edits;
mod filters;
mod gallery;
mod gesture;
mod gpu;
mod guides;
mod input;
mod interchange;
mod lan;
mod materials;
mod paint;
mod platform;
mod preferences;
mod project;
mod resources;
mod selection;
mod typography;
mod geometry;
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
mod ui;
mod view;
mod wake;
mod widgets;
use desk::Desk;
pub use platform::{Event, Phase, Pointer, Request, Source, WindowOp};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
pub use view::View;

pub struct App {
    display: Option<gpu::Display>,
    desk: Desk,
    start: Instant,
}
impl App {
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
        self.desk.wake.bind(wake);
    }
    pub fn new(data: PathBuf, android: bool, font: Option<Vec<u8>>) -> Self {
        Self {
            display: None,
            desk: Desk::new(data, android, font),
            start: Instant::now(),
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
        self.detach();
        // SAFETY: see contract above. No window handle is retained after detach.
        let target = unsafe { gpu::Display::attach(display, window, width, height) }?;
        self.desk.backend = target.gpu.label.clone();
        self.desk.gpu_enabled = target.gpu.composite;
        self.desk.max_texture = target.gpu.max_size as usize;
        self.display = Some(target);
        self.desk.reset_graphics();
        self.resize(width, height, scale);
        Ok(())
    }
    pub fn detach(&mut self) {
        self.desk.interrupt();
        self.display = None;
    }
    pub fn resize(&mut self, width: u32, height: u32, scale: f32) {
        if self.desk.size != [width, height] {
            self.desk.interrupt();
            if let Some(d) = self.display.as_mut() {
                d.resize(width, height);
            }
        }
        self.desk.size = [width, height];
        self.desk.shell.native_scale = if scale.is_finite() {
            scale.clamp(0.5, 6.)
        } else {
            1.
        };
        self.desk.apply_ui_scale();
    }
    pub fn event(&mut self, event: Event) {
        if (matches!(event, Event::MemoryPressure)
            || matches!(event, Event::MemoryBudget { low: true, .. })
                && !self.desk.memory.is_some_and(|m| m.2))
            && let Some(display) = self.display.as_mut()
        {
            mousedraw_preview::trim(&mut display.gpu.renderer);
            mousedraw_composite_gpu::trim(&mut display.gpu.renderer);
        }
        self.desk.event(event);
    }
    pub fn frame(&mut self) -> Result<Option<Duration>, String> {
        let Some(target) = self.display.as_mut() else {
            return Ok(None);
        };
        if self.desk.size.contains(&0) {
            return Ok(None);
        }
        let start = Instant::now();
        let Some(frame) = target.acquire()? else {
            return Ok(Some(Duration::from_millis(8)));
        };
        let acquired = Instant::now();
        self.desk
            .timing
            .surface
            .record(acquired.duration_since(start));
        let (out, next) = self.desk.run(self.start.elapsed());
        let rendered = Instant::now();
        self.desk
            .timing
            .widgets
            .record(rendered.duration_since(acquired));
        if std::mem::take(&mut self.desk.resources.trim_gpu) {
            mousedraw_composite_gpu::trim(&mut target.gpu.renderer);
        }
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
        let work = submitted.duration_since(acquired);
        self.desk.resources.frame_ms = work.as_secs_f32() * 1000.;
        self.desk
            .timing
            .prepared(work, self.desk.refresh, self.desk.paint.busy());
        frame.present();
        self.desk.resources.gpu = mousedraw_composite_gpu::stats(&target.gpu.renderer);
        self.desk.timing.present(start, self.desk.editor.drawing());
        Ok(next.map(|d| d.saturating_sub(acquired.elapsed())))
    }
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.desk.requests)
    }
}
