//! Drive controls through routing and hit testing, without platform automation.
//! Only aggregate observations leave this state. Never store coordinates,
//! swatches, imported brush settings, layer identifiers or sampled pixels.
use super::*;
use crate::shell::Mode;
use egui::{Pos2, pos2, vec2};
use mousedraw_canvas::Tool;

const TAPS: usize = 12;
const DRAG: usize = 18;
const WARM: usize = 4;

#[derive(Default)]
pub(super) struct Interface {
    frame: usize,
    initial: u64,
    previous: Option<(Mode, bool, bool, bool, bool)>,
    handle: Pos2,
    moved: bool,
    target: Pos2,
    swatch: [u8; 3],
}

fn packet(app: &mut App, start: Instant, at: Pos2, source: Source, phase: Phase) {
    let now = Instant::now();
    let p = at * app.desk.ppp;
    app.pointer_at(Pointer {
        source, id: 93, phase, x: p.x, y: p.y, pressure: 1.,
        tilt_x: 0., tilt_y: 0., azimuth: 0., buttons: u32::from(phase != Phase::Up),
        time_us: 1_000_000 + now.duration_since(start).as_micros() as u64,
    }, now);
}

impl Interface {
    pub(super) fn begin(&mut self, d: &mut Desk, sheet: usize) {
        *self = Self { initial: d.editor.doc().active, ..Self::default() };
        self.previous = Some((d.shell.options.layout, d.panel, d.shell.layer_strip,
            d.shell.options.rail, d.shell.options.pad_layer_strip));
        d.choose_layout(if sheet == 1 { Mode::Tablet } else { Mode::Sketch });
        d.panel = sheet == 1;
        d.shell.layer_strip = true;
        d.shell.options.rail = true;
        d.shell.options.pad_layer_strip = true;
        d.select_tool(Tool::Brush);
        d.brush_mut().size = 32.;
        d.message = "离线验收 · 切换图层、调整笔径与拖动取色".into();
    }

    pub(super) fn tick(&mut self, app: &mut App, origin: Instant, counts: &mut Counts) -> Outcome<bool> {
        let frame = self.frame;
        self.frame += 1;
        if frame < WARM { return Ok(true); }
        let frame = frame - WARM;
        if frame == 0 { app.desk.paint.diagnostics.begin_trial(); }
        if frame < TAPS {
            // One down/up pair before a single layout is common for short taps.
            let expected = if frame % 2 == 0 { 3 - self.initial } else { self.initial };
            let target = app.desk.trial_layer_target(expected).ok_or("row")?;
            for phase in [Phase::Down, Phase::Up] {
                packet(app, origin, target, Source::Finger, phase);
            }
            app.end_pointer_batch();
            if app.desk.editor.doc().active != expected { return Err("activate"); }
            counts.layer_taps += 1;
            return Ok(true);
        }
        let frame = frame - TAPS;
        if frame <= DRAG {
            if frame == 0 {
                self.handle = app.desk.shell.adjust.size_center().ok_or("diameter")?;
                packet(app, origin, self.handle, Source::Finger, Phase::Down);
            }
            let point = self.handle + vec2(0., -12. - 36. * (frame as f32 * 0.17).sin());
            let phase = if frame == DRAG { Phase::Up } else { Phase::Move };
            packet(app, origin, point, Source::Finger, phase);
            app.end_pointer_batch();
            self.moved |= (app.desk.brush().size - 32.).abs() > 0.01;
            if app.desk.shell.adjust.dragging() != (frame < DRAG) { return Err("capture"); }
            counts.dial_frames += 1;
            return Ok(true);
        }
        let frame = frame - DRAG - 1;
        if frame <= DRAG {
            if frame == 0 {
                if !self.moved || app.desk.shell.adjust.modal() { return Err("adjust"); }
                let d = &mut app.desk;
                let start = d.shell.hot.ok_or("dot")?.button.center();
                // Pick a real pixel using the rotated, panned view just verified.
                // Round-trip via physical points exactly as the release will.
                let (p, swatch) = [0., -135., 136., -177., 178.].into_iter().find_map(|dx| {
                    let [w, h] = d.editor.doc().dimensions();
                    let p = d.view.screen(pos2(w as f32 * 0.5 + 0.5 + dx, h as f32 * 0.5 + 0.5));
                    let physical = p * d.ppp;
                    d.sample_color(physical / d.ppp).map(|value| (p, value))
                }).ok_or("sample")?;
                self.target = p;
                self.swatch = swatch;
                d.color = swatch.map(|c| 255 - c);
                packet(app, origin, start, Source::Pen, Phase::Down);
            }
            let last = frame == DRAG;
            let point = self.target + vec2((DRAG - frame) as f32 * 1.5, 0.);
            packet(app, origin, point, Source::Pen, if last { Phase::Up } else { Phase::Move });
            app.end_pointer_batch();
            let expected = if last { self.swatch } else { self.swatch.map(|c| 255 - c) };
            if app.desk.color != expected || app.desk.input.swatch.is_some() == last {
                return Err("pickup");
            }
            counts.pick_frames += 1;
            return Ok(true);
        }
        if app.desk.tool != Tool::Brush || app.desk.shell.palette || app.desk.input.gesture.active()
            || app.desk.editor.doc().active != self.initial || app.desk.input.picker
        {
            return Err("control");
        }
        let (mode, panel, strip, rail, pad) = self.previous.take().ok_or("layout")?;
        let d = &mut app.desk;
        d.choose_layout(mode);
        d.panel = panel;
        d.shell.layer_strip = strip;
        d.shell.options.rail = rail;
        d.shell.options.pad_layer_strip = pad;
        Ok(false)
    }
}
