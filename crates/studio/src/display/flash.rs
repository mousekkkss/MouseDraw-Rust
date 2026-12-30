//! A short-lived tool sample. The latest desired state replaces earlier
//! states. Only one scheduled trial may hold resources for this view.
use crate::{brushes::{FLASH_MEMORY, flash_sample}, desk::{Desk, slot}};
use egui::{Color32, ColorImage, FontId, Painter, Pos2, Rect, TextureHandle,
    TextureOptions, Ui, Vec2, vec2};
use mousedraw_canvas::{Depth, Tool};
use mousedraw_ink::PaintMode;
use mousedraw_workset::{Priority, Ticket};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
struct Values {
    size: f32,
    hardness: f32,
    flow: f32,
    opacity: f32,
    power: f32,
    clear: bool,
    drag_origin: Option<(f32, f32)>,
}

impl Values {
    fn of(d: &Desk) -> Self {
        let b = d.brush();
        let drag = d.input.resize.as_ref();
        Self {
            size: drag.map_or(b.size, |p| p.size),
            hardness: drag.map_or(b.hardness, |p| p.hardness),
            flow: b.flow, opacity: b.opacity,
            power: if d.tool == Tool::Smudge { b.smudge_strength } else { 0. },
            clear: d.tool == Tool::Brush && (d.shell.transparent || b.ink_mode() == PaintMode::Clear),
            // The real brush remains unchanged until navigation commits.
            drag_origin: drag.map(|_| (b.size, b.hardness)),
        }
    }

    fn change(self, prior: Self) -> Option<(&'static str, String)> {
        if self.drag_origin.is_some()
            || prior.drag_origin.is_some() && (self.size, self.hardness) != (prior.size, prior.hardness)
        {
            let title = "直径 / 硬度";
            return Some((title, format!("{} px  {}%", decimal(self.size), decimal(100. * self.hardness))));
        }
        if self.size != prior.size { return Some(("大小", format!("{} px", decimal(self.size)))); }
        for (name, now, was) in [
            ("硬度", self.hardness, prior.hardness),
            ("不透明度", self.opacity, prior.opacity),
            ("强度", self.power, prior.power),
            ("流量", self.flow, prior.flow),
        ] {
            if now != was { return Some((name, format!("{}%", decimal(100. * now)))); }
        }
        None
    }
}

fn decimal(value: f32) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

struct Pending {
    task: Ticket<ColorImage>,
    cancelled: bool,
}

const TRIAL_DURATION: f64 = 1.;
const HOLD_DURING_SCRUB: f64 = 0.080;

struct Trial {
    title: String,
    value: String,
    colors: [[u8; 3]; 2],
    zoom: f32,
    until: f64,
    pending: bool,
    image: Option<TextureHandle>,
}

#[derive(Default)]
pub(super) struct Flash {
    visible_frame: Option<u64>,
    owner: Option<(u64, Tool, String)>,
    prior: Option<Values>,
    stroke: u64,
    tip: Option<Pos2>,
    trial: Option<Trial>,
    // Same-control predecessor. Its label and pixels must always travel together.
    previous: Option<Trial>,
    worker: Option<Pending>,
    next_submit: f64,
    side: Option<(bool, bool)>,
}

impl Flash {
    fn stop(&mut self) {
        self.trial = None;
        self.previous = None;
        if let Some(job) = &mut self.worker && !job.cancelled {
            job.cancelled = true;
            job.task.cancel();
        }
    }

    fn begin(&mut self, next: Trial) {
        // Only retain an actually presented, matching pair. A second update
        // before the worker finishes must not advance the old sample's age.
        let prior = self.trial.take().filter(|t| t.image.is_some())
            .or_else(|| self.previous.take())
            .filter(|t| t.title == next.title && t.colors == next.colors && t.zoom == next.zoom);
        self.stop();
        self.previous = prior;
        self.trial = Some(next);
    }

    fn presented(&self, now: f64, dragging: bool) -> Option<&Trial> {
        let current = self.trial.as_ref()?;
        // Never show an old numerical result at release or after a failed
        // request. The controls themselves always draw the actual value.
        if dragging && current.image.is_none()
            && (current.pending || self.worker.as_ref().is_some_and(|j| !j.cancelled))
            && let Some(pair) = &self.previous
            && now < pair.until - TRIAL_DURATION + HOLD_DURING_SCRUB
        {
            return Some(pair);
        }
        Some(current)
    }

    fn receive(&mut self, ctx: &egui::Context) {
        if let Some(job) = &mut self.worker && let Some(done) = job.task.try_take() {
            if !job.cancelled && let Some(active) = &mut self.trial && let Ok(image) = done {
                // Reuse the same texture and bind group during a drag.
                let prior = self.previous.take().and_then(|t| t.image);
                active.image = Some(if let Some(mut handle) = prior.filter(|t| t.size() == image.size) {
                    handle.set_partial([0, 0], image, TextureOptions::LINEAR);
                    handle
                } else {
                    ctx.load_texture("transient tip", image, TextureOptions::LINEAR)
                });
            }
            self.worker = None;
        }
    }

    fn schedule(&mut self, d: &Desk, values: Values, ctx: &egui::Context) {
        let Some(trial) = &mut self.trial else { return; };
        if !trial.pending || self.worker.is_some() { return; }
        if self.next_submit > d.now {
            ctx.request_repaint_after(Duration::from_secs_f64(self.next_submit - d.now));
            return;
        }
        // At most one brush clone per 32 ms. A rejected background job
        // leaves the value visible without retrying on idle frames.
        trial.pending = false;
        self.next_submit = d.now + 0.032;
        let Ok(pool) = d.resources.queue() else { return; };
        let mut brush = d.brush().clone();
        brush.size = values.size;
        brush.hardness = values.hardness;
        if values.clear { brush.paint_mode = PaintMode::Clear; }
        let (tool, colors, zoom) = (d.tool, trial.colors, trial.zoom);
        let sixteen = d.editor.doc().depth == Depth::Sixteen;
        if let Ok(task) = pool.submit(Priority::Background, FLASH_MEMORY, move |ctx| {
            let mut image = flash_sample(brush, tool, colors, zoom, sixteen, ctx)?;
            if tool == Tool::Eraser || values.clear {
                checkers(&mut image);
            }
            Ok(image)
        }) {
            self.worker = Some(Pending { task, cancelled: false });
        }
    }

    fn frame(&mut self, d: &Desk, ui: &Ui) -> bool {
        let ctx = ui.ctx();
        let b = Values::of(d);
        let tip = d.input.resize.as_ref().map(|drag| drag.at).or(d.input.hover);
        let key = &d.catalogue.choices.active[slot(d.tool)];
        let project = d.projects.current.key;
        let switched = self.owner.as_ref().is_none_or(|(p,t,k)|
            *p != project || *t != d.tool || k != key);
        let clear_changed = self.prior.is_some_and(|old| old.clear != b.clear);
        if switched {
            self.owner = Some((project, d.tool, key.clone()));
            self.tip = None;
        }
        if let Some(p) = tip.filter(|p| d.view.rect.contains(*p)) {
            self.tip = Some(p);
        }
        let prior = self.prior.replace(b);
        let drew = std::mem::replace(&mut self.stroke, d.seed) != d.seed;
        let mut changed = prior != Some(b) && (!switched || b.drag_origin.is_some());
        if !changed && self.trial.is_none() && self.worker.is_none() { return false; }
        let blocked = !d.raw.focused || d.input.contact.is_some() || d.editor.drawing()
            || d.paint.busy() || d.input.gesture.active() || d.input.pan.is_some()
            || d.input.turn.is_some() || d.input.sampling.is_some() || d.input.swatch.is_some()
            || d.shell.adjust.numeric_readout() || !d.input.ink_tool()
            || d.selection_tool_id().is_some() || d.repeat.active()
            || d.geometry.active() || d.creative_active() || !d.workbench_available(d.view.rect.center());
        let colors = [d.color, d.background];
        let ended = self.trial.as_ref().is_some_and(|t| d.now >= t.until
            || t.colors != colors || t.zoom != d.view.zoom);
        if blocked || drew || ended || switched || clear_changed {
            self.stop();
            self.side = None;
        }
        if blocked || drew {
            self.receive(ctx);
            return false;
        }
        // Drain a completed sample before the next scrub update can cancel it.
        self.receive(ctx);
        // Keep one accepted label and its matching preview together for
        // up to 32 ms. Otherwise a 120 Hz scrub could cancel every task
        // before a single rendered example ever reaches the screen.
        if changed && self.trial.is_some() && d.now < self.next_submit
            && prior.is_some_and(|old| old.drag_origin == b.drag_origin)
        {
            self.prior = prior;
            changed = false;
            ctx.request_repaint_after(Duration::from_secs_f64(self.next_submit - d.now));
        }
        if changed && let Some(old) = prior {
            // The most recent move may have been coalesced. Compare with
            // the unmodified brush, not the last value shown on screen.
            if b.drag_origin.is_none() && old.drag_origin == Some((b.size, b.hardness)) {
                self.stop();
            } else if let Some((label, value)) = b.change(old) {
                let tool = match d.tool {
                    Tool::Brush if b.clear => "橡皮擦",
                    Tool::Brush => "画笔",
                    Tool::Eraser => "橡皮擦",
                    Tool::Smudge => "涂抹",
                };
                self.begin(Trial {
                    title: format!("{tool} · {label}"), value, colors, zoom: d.view.zoom,
                    until: d.now + TRIAL_DURATION, pending: true, image: None,
                });
            }
        }
        let allow = !d.low_memory() && d.thermal.unwrap_or(0) < 3;
        if !allow {
            self.stop();
            return false;
        }
        self.schedule(d, b, ctx);
        let Some(current) = &self.trial else { return false; };
        let dragging = d.input.resize.is_some() || d.shell.adjust.dragging();
        let Some(trial) = self.presented(d.now, dragging) else { return false; };
        let next = if std::ptr::eq(trial, current) { current.until } else { trial.until - TRIAL_DURATION + HOLD_DURING_SCRUB };
        ctx.request_repaint_after(Duration::from_secs_f64((next - d.now).max(0.)));
        let area = d.view.rect.intersect(ui.clip_rect()).shrink(6.);
        let at = self.tip.filter(|p| area.contains(*p)).unwrap_or_else(|| area.center());
        let Some((panel, side)) = place(area, at, b.size * trial.zoom * 0.5, self.side)
            else { return false; };
        draw(&ui.painter().with_clip_rect(panel), panel, trial, crate::widgets::color(ui));
        self.side = Some(side);
        true
    }
}

fn place(area: Rect, at: Pos2, radius: f32, previous: Option<(bool, bool)>)
    -> Option<(Rect, (bool, bool))>
{
    if !area.is_positive() || !area.is_finite() { return None; }
    let scale = (area.width()/198.).min(area.height()/99.).min(1.);
    if scale < 0.66 { return None; }
    let size = vec2(198., 99.) * scale;
    let delta = at - area.center();
    let (left, below) = previous.unwrap_or((delta.x < 0., delta.y > 0.));
    let gap = (radius + 14.).clamp(24., 124.);
    let left = at.x + gap + size.x > area.right()
        || (at.x - gap - size.x >= area.left() && delta.x < if left { 36. } else { -36. });
    let below = at.y - 18. - size.y < area.top()
        || (at.y + 22. + size.y <= area.bottom() && delta.y > if below { -26. } else { 26. });
    let origin = at + vec2(if left { -size.x - gap } else { gap },
                           if below { 22. } else { -18. - size.y });
    let position = origin.min(area.max - size).max(area.min);
    Some((Rect::from_min_size(position, size), (left, below)))
}

// Composite once on the worker. The tiny derived display texture is the
// only copy that receives checkers. Color32 channels are premultiplied.
fn checkers(image: &mut ColorImage) {
    for (y, row) in image.pixels.chunks_exact_mut(image.size[0]).enumerate() {
        for (x, p) in row.iter_mut().enumerate() {
            if p.a() == 255 { continue; }
            let paper: u16 = if (x / 6 + y / 6).is_multiple_of(2) { 210 } else { 248 };
            let v = ((paper * u16::from(255 - p.a()) + 127) / 255) as u8;
            *p = Color32::from_rgb(p.r().saturating_add(v), p.g().saturating_add(v),
                                   p.b().saturating_add(v));
        }
    }
}

fn draw(painter: &Painter, rect: Rect, trial: &Trial, c: crate::dock::chrome::Chrome) {
    let scale = rect.width() / 198.;
    let mut body = rect;
    if trial.image.is_none() { body.set_height(28. * scale); }
    painter.rect(body, 11., c.sheet, egui::Stroke::new(1., c.edge), egui::StrokeKind::Inside);
    let labels = |points| {
        let font = FontId::proportional(points);
        (painter.layout_no_wrap(trial.title.clone(), font.clone(), c.text),
         painter.layout_no_wrap(trial.value.clone(), font, c.accent))
    };
    let (mut left, mut right) = labels(12. * scale);
    let width = left.size().x + right.size().x;
    if width > 176. * scale {
        (left, right) = labels(12. * scale * (174. * scale / width));
    }
    let middle = rect.top() + 14. * scale;
    painter.galley(egui::pos2(rect.left() + 8.*scale, middle - left.size().y/2.), left, c.text);
    painter.galley(egui::pos2(rect.right() - 8.*scale - right.size().x, middle - right.size().y/2.),
        right, c.accent);
    if let Some(image) = &trial.image {
        let sample = Rect::from_min_size(rect.min + vec2(8., 29.) * scale, vec2(182., 62.) * scale);
        let [r,g,b] = trial.colors[0].map(u32::from);
        let dark = r * 3 + g * 6 + b > 1560;
        painter.rect_filled(sample, 3., Color32::from_gray(if dark { 62 } else { 235 }));
        painter.image(image.id(), sample, Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.)), Color32::WHITE);
    }
}

pub(super) fn show(d: &mut Desk, ui: &Ui) -> bool {
    if !d.shell.options.brush_flash {
        d.projection.flash = None;
        return false;
    }
    let mut flash = d.projection.flash.take().unwrap_or_default();
    let visible = flash.frame(d, ui);
    flash.visible_frame = visible.then_some(d.frame_count);
    d.projection.flash = Some(flash);
    visible
}

impl super::Projection {
    pub(crate) fn end_brush_trial(&mut self) {
        // Dropping the ticket cancels pending work even if the surface
        // disappears before the next frame.
        self.flash = None;
    }

    pub(crate) fn shows_brush_trial(&self, frame: u64) -> bool {
        self.flash.as_ref().is_some_and(|f| f.visible_frame == Some(frame))
    }
}

/// The numerical fallback remains legible even when the actual tip is
/// larger than the viewport. It never reduces the brush diameter itself.
fn caption_position(area: Rect, size: Vec2, at: Pos2, radius: f32) -> Pos2 {
    let above = at.y - radius - size.y - 10.;
    let below = at.y + radius + 10.;
    let y = if above >= area.top() { above }
        else if below + size.y <= area.bottom() { below }
        else if at.y < area.center().y { at.y + 18. }
        else { at.y - 18. - size.y };
    egui::pos2(at.x - 0.5 * size.x, y).min(area.max - size).max(area.min)
}

pub(super) fn caption(painter: &Painter, at: Pos2, r: f32, size: f32, hardness: f32) {
    let area = painter.clip_rect().shrink(5.);
    if !area.is_positive() { return; }
    let message = format!("{} px    硬度 {}%", decimal(size), decimal(hardness*100.));
    let layout = painter.layout(message, FontId::proportional(13.), Color32::WHITE,
        (area.width()-14.).max(1.));
    let pad = vec2(7., 4.);
    let size = layout.size() + pad*2.;
    let origin = caption_position(area, size, at, r);
    painter.rect_filled(Rect::from_min_size(origin, size), 4., Color32::from_black_alpha(190));
    painter.galley(origin + pad, layout, Color32::WHITE);
}

#[cfg(test)]
mod tests;
