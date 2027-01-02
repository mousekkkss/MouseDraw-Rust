//! Opt-in, foreground-only playback in a disposable Android debug sandbox.
//! The normal release and preview do not compile this module. Every sample
//! crosses the application's real input, history, projection and save paths.
//! Frame timings stop at present return, never at the display or pen sensor.
use crate::{App, Desk, Phase, Pointer, Source};
use mousedraw_canvas::{Depth, Document};
use serde_json::{Value, json};
use source::Item;
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

mod source;
mod layered;
mod playback;
mod navigation;
mod interface;
#[cfg(test)]
mod tests;

type Outcome<T> = Result<T, &'static str>;
const REFERENCE: bool = false;
const LAST: u64 = 40;
const STEP: u64 = 4167;
// The hosted emulator renders in software. The generated 64-preset
// desktop harness includes debug-only checks and unoptimized libraries.
// Keep the shorter safety window on physical ARM devices.
const MAX_SECONDS: u64 = if cfg!(all(target_os = "android", target_arch = "x86_64")) {
    660
} else if cfg!(all(test, target_os = "linux")) {
    420
} else {
    210
};
const ZOOMS: [f32; 7] = [0.05, 0.1, 0.15, 0.25, 0.5, 1., 2.];

enum Step {
    Await,
    Prepare(Instant),
    Start,
    Drawing { origin: Instant, next: u64 },
    Settle(Instant),
    Saved(Instant),
    Verify(Receiver<Outcome<(usize, u64, [u8; 32])>>),
    Navigate(u64),
    CheckNavigation,
    Interface,
}

#[derive(Default, serde::Serialize)]
struct Counts {
    imported: usize,
    rejected: usize,
    warnings: usize,
    notices_by_depth: [source::Notices; 2],
    controls: usize,
    samples: u64,
    commits: u64,
    changed: u64,
    changed_imported: u64,
    unchanged_imported: u64,
    peak_backlog: usize,
    pages: usize,
    undo_redo: usize,
    max_thermal_status: Option<u8>,
    initial_ready_ms: [u64; 2],
    save_wait_ms: [u64; 2],
    reload_us: [u64; 2],
    sheet_layers: [usize; 2],
    mask_layers: [usize; 2],
    // Only generated artwork. Never emit content fingerprints for imports.
    #[serde(skip_serializing_if = "Option::is_none")]
    generated: Option<[[u8; 32]; 2]>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    generated_paths: Vec<u64>,
    gpu_peak_bytes: u64,
    max_upload_bytes: u64,
    gesture_pairs: usize,
    layer_taps: usize,
    dial_frames: usize,
    pick_frames: usize,
}

/// One ordinal per input, independent of path, content and display name.
/// Only present in the private offline sandbox. No per-preset timestamps.
#[derive(Default, serde::Serialize)]
struct Coverage {
    attempts: [u16; 2],
    changed: [u16; 2],
    unchanged: [u16; 2],
    rejected: [u16; 2],
    warnings: [source::Notices; 2],
}

// Cumulative cut points keep the three microsecond totals exactly additive
// even on sub-microsecond callbacks. No absolute timestamps are logged.
#[derive(Default)]
pub(super) struct SurfaceWait([u64; 7]);

impl SurfaceWait {
    pub(super) fn observe(&mut self, request: Instant, enter: Instant, leave: Instant, owner: Instant) {
        let us = |at: Instant| at.saturating_duration_since(request).as_micros() as u64;
        let end = us(owner);
        let read = us(leave).min(end);
        let queue = us(enter).min(read);
        self.0[0] += 1;
        for (i, segment) in [queue, read - queue, end - read].into_iter().enumerate() {
            self.0[1 + i] += segment;
            self.0[4 + i] = self.0[4 + i].max(segment);
        }
    }
}

pub(super) struct Trial {
    root: PathBuf,
    count: usize,
    passes: usize,
    checkpoints_ms: Vec<u64>,
    coverage: Vec<Coverage>,
    layered: bool,
    queue: Receiver<Item>,
    started_at: Instant,
    step: Step,
    sheet: usize,
    line: usize,
    imported: bool,
    prior: (u64, u64),
    counts: Counts,
    playback: playback::Playback,
    stream: Option<playback::Stream>,
    // Requests, completed, interrupted or deferred, wake callbacks, completed wait us.
    pub(super) surface_counts: [u64; 5],
    pub(super) surface_wait: SurfaceWait,
    reports: Vec<Value>,
    controls: Vec<Value>,
    navigation: Vec<Value>,
    ui: Vec<Value>,
    controls_driver: interface::Interface,
}

impl Trial {
    pub(super) fn open(data: &Path, android: bool) -> Option<Self> {
        let (root, count) = source::open(data, android)?;
        let passes = source::passes(&root, count)?;
        let layered = source::scenario(&root)?;
        if REFERENCE && !layered { return None; }
        let stream = source::owner_clock(&root, layered)?.then(playback::Stream::default);
        let queue = source::stream(root.clone(), count, passes, layered)?;
        Some(Self {
            root,
            count: count * passes,
            passes,
            checkpoints_ms: Vec::with_capacity(2 * passes),
            coverage: (0..count).map(|_| Coverage::default()).collect(),
            layered,
            queue,
            started_at: Instant::now(),
            step: Step::Await,
            sheet: 0,
            line: 0,
            imported: false,
            prior: (0, 0),
            counts: Counts::default(),
            playback: playback::Playback::new((count * passes).max(source::CONTROLS)),
            stream,
            surface_counts: [0; 5],
            surface_wait: SurfaceWait::default(),
            reports: vec![],
            controls: vec![],
            navigation: vec![],
            ui: vec![],
            controls_driver: interface::Interface::default(),
        })
    }

    pub(super) fn workspace(&self) -> PathBuf {
        self.root.join("workspace")
    }

    pub(super) fn started(&self) -> bool {
        self.sheet != 0
    }

    pub(super) fn streaming(&self) -> bool {
        self.stream.is_some() && matches!(self.step, Step::Drawing { .. })
    }

    fn deadline(&self) -> Option<Instant> {
        match self.step {
            Step::Drawing { origin, next } => Some(origin + Duration::from_micros(next * STEP)),
            _ => None,
        }
    }

    pub(super) fn arm_stream(&mut self, wake: Option<&playback::Notify>) -> Outcome<()> {
        if self.streaming() && let Some(at) = self.deadline() {
            self.stream.as_mut().unwrap().arm(at, wake)?;
        }
        Ok(())
    }

    pub(super) fn disarm_stream(&self) {
        if let Some(clock) = &self.stream {
            clock.set(None);
        }
    }

    fn begin_import(&mut self, d: &mut Desk, warnings: Option<source::Notices>) -> Outcome<()> {
        let depth = self.sheet.checked_sub(1).filter(|&i| i < 2).ok_or("sheet")?;
        let n = self.line.checked_sub(source::CONTROLS).filter(|&n| n < self.count).ok_or("count")?;
        if self.controls.len() < self.sheet {
            let report = d.paint.diagnostics.end_trial().ok_or("control")?;
            self.controls.push(self.playback.finish(report)?);
            d.paint.diagnostics.begin_pen_trial(self.layered);
        }
        let ordinal = n % self.coverage.len();
        if let Some(warnings) = warnings {
            self.counts.imported += 1;
            self.counts.warnings += self.counts.notices_by_depth[depth].include(warnings);
            self.coverage[ordinal].warnings[depth] = warnings;
        } else {
            // Rejection consumes a numbered input but no pen samples.
            // Preserve every subsequent track, swatch and coverage slot.
            self.counts.rejected += 1;
            self.coverage[ordinal].rejected[depth] += 1;
            self.line += 1;
        }
        Ok(())
    }

    fn tick(&mut self, app: &mut App) -> Outcome<bool> {
        let d = &mut app.desk;
        if let Some(stats) = d.resources.gpu {
            self.counts.gpu_peak_bytes = self.counts.gpu_peak_bytes.max(stats.resident_bytes);
            self.counts.max_upload_bytes = self.counts.max_upload_bytes.max(stats.upload_bytes);
        }
        self.counts.max_thermal_status = self.counts.max_thermal_status.max(d.thermal);
        if d.thermal.is_some_and(|v| v >= 3) || d.memory.is_some_and(|m| m.2) {
            return Err("resource");
        }
        if self.started_at.elapsed() > Duration::from_secs(MAX_SECONDS) {
            return Err("timeout");
        }
        if !d.raw.focused || d.size.contains(&0) || d.frame_count < 3 {
            return Ok(true);
        }
        if d.projects.current.io.warning().is_some() {
            return Err("write");
        }
        match &self.step {
            Step::Await => match self.queue.try_recv() {
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => return Err("source"),
                Ok(Item::Done) => {
                    let expected = (self.count + source::CONTROLS) * 2;
                    if self.counts.rejected != 0 {
                        return Err("import");
                    }
                    if self.coverage.iter().any(|c| c.attempts != [self.passes as u16; 2])
                        || self.checkpoints_ms.len() != self.passes * 2
                        || self.sheet != 2 || self.reports.len() != 2 || self.counts.undo_redo != 2
                        || self.navigation.len() != 2 || self.controls.len() != 2 || self.ui.len() != 2
                        || self.counts.commits != expected as u64
                        || self.counts.samples != (LAST + 1) * expected as u64
                    {
                        return Err("count");
                    }
                    return Ok(false);
                }
                Ok(Item::Sheet(doc)) => {
                    self.sheet += 1;
                    self.line = 0;
                    d.gallery.open = false;
                    d.projects.delay_ms = 650;
                    self.step = Step::Prepare(Instant::now());
                    d.open_generated(doc, format!("Offline {}", self.sheet));
                }
                Ok(Item::Rejected) => self.begin_import(d, None)?,
                Ok(Item::Stroke { tool, brush, imported, warnings }) => {
                    self.imported = imported;
                    if imported {
                        self.begin_import(d, Some(warnings))?;
                    } else {
                        self.counts.controls += 1;
                    }
                    d.select_tool(tool);
                    *d.brush_mut() = *brush;
                    // Successive presets revisit the same two layers and seven
                    // tracks. Use a new swatch on each pass so an opaque stroke
                    // can still be observed over a previous stroke of that width.
                    d.color = if imported {
                        let n = self.line - source::CONTROLS;
                        [107, 57, 131].map(|step| (30 + n * step % 200) as u8)
                    } else if self.line % 2 == 0 {
                        [26, 42, 80]
                    } else {
                        [178, 39, 16]
                    };
                    d.activate_panel_layer(1 + (self.line % 2) as u64, false);
                    d.view.fitted = false;
                    d.view.zoom = ZOOMS[self.line % ZOOMS.len()];
                    d.view.pan = egui::Vec2::ZERO;
                    d.view.radians = (self.line % 5) as f32 * 0.055 - 0.11;
                    d.message = format!("离线验收 · {} / 2 · {} / {}",
                        self.sheet, self.line + 1, self.count + source::CONTROLS);
                    self.step = Step::Start;
                }
                Ok(Item::Save) => {
                    let rev = d.editor.revision();
                    d.step_history(false);
                    if !d.editor.can_redo() || d.editor.revision() == rev {
                        return Err("undo");
                    }
                    d.step_history(true);
                    if d.editor.revision() != rev {
                        return Err("redo");
                    }
                    self.counts.undo_redo += 1;
                    // Exercise automatic save on one sheet and the explicit
                    // action on the other. Both pass through the project queue.
                    if self.sheet == 2 {
                        d.save_project();
                    }
                    self.step = Step::Saved(Instant::now());
                }
            },
            Step::Prepare(start) => {
                if ready(d) && d.view.rect.is_positive() && d.view.rect.is_finite() {
                    let depth = if self.sheet == 1 { Depth::Eight } else { Depth::Sixteen };
                    let (size, layers) = if self.layered { layered::spec(depth) } else { ([5760, 3240], 2) };
                    let doc = d.editor.doc();
                    if doc.depth != depth || doc.dimensions() != size || doc.layers.len() != layers {
                        return Err("sheet");
                    }
                    self.counts.initial_ready_ms[self.sheet - 1] = start.elapsed().as_millis() as u64;
                    self.counts.sheet_layers[self.sheet - 1] = doc.layers.len();
                    self.counts.mask_layers[self.sheet - 1] = doc.layers.iter().filter(|l| l.mask.is_some()).count();
                    d.paint.diagnostics.begin_pen_trial(self.layered);
                    self.step = Step::Await;
                }
            }
            Step::Start => {
                self.prior = (d.paint.committed, d.editor.revision());
                self.step = Step::Drawing { origin: Instant::now(), next: 0 };
            }
            Step::Drawing { .. } => {}
            Step::Settle(scheduled_lift) => {
                self.counts.peak_backlog = self.counts.peak_backlog.max(d.paint.backlog());
                if !d.paint.busy() && !d.editor.drawing() {
                    if d.paint.committed != self.prior.0 + 1 || d.input.contact.is_some() {
                        return Err("commit");
                    }
                    self.playback.settled(*scheduled_lift, Instant::now())?;
                    self.counts.commits += 1;
                    let changed = d.editor.revision() != self.prior.1;
                    if self.imported {
                        let ordinal = (self.line - source::CONTROLS) % self.coverage.len();
                        let c = &mut self.coverage[ordinal];
                        c.attempts[self.sheet-1] += 1;
                        c.changed[self.sheet-1] += u16::from(changed);
                        c.unchanged[self.sheet-1] += u16::from(!changed);
                        self.counts.unchanged_imported += u64::from(!changed);
                    }
                    if changed {
                        self.counts.changed += 1;
                        self.counts.changed_imported += u64::from(self.imported);
                    }
                    self.line += 1;
                    if self.imported && (self.line - source::CONTROLS) % (self.count / self.passes) == 0 {
                        self.checkpoints_ms.push(self.started_at.elapsed().as_millis() as u64);
                    }
                    self.step = Step::Await;
                }
            }
            Step::Saved(start) => {
                if ready(d) {
                    self.counts.save_wait_ms[self.sheet - 1] = start.elapsed().as_millis() as u64;
                    let report = d.paint.diagnostics.end_trial().ok_or("recorder")?;
                    self.reports.push(self.playback.finish(report)?);
                    let path = d.projects.current.path.clone().ok_or("missing")?;
                    if !path.starts_with(self.workspace()) {
                        return Err("directory");
                    }
                    let expected = d.editor.doc().clone();
                    let rev = d.editor.revision();
                    let (tx, rx) = mpsc::sync_channel(1);
                    std::thread::Builder::new().name("trial-reload".into()).spawn(move || {
                        let _ = tx.send(verify(path, expected, rev));
                    }).map_err(|_| "thread")?;
                    self.step = Step::Verify(rx);
                }
            }
            Step::Verify(rx) => match rx.try_recv() {
                Ok(result) => {
                    let (pages, us, digest) = result?;
                    if self.layered {
                        self.counts.generated.get_or_insert([[0; 32]; 2])[self.sheet - 1] = digest;
                    }
                    self.counts.pages += pages;
                    self.counts.reload_us[self.sheet - 1] = us;
                    d.view.fitted = false;
                    d.view.zoom = navigation::ZOOM;
                    d.view.radians = 0.;
                    d.view.pan = egui::Vec2::ZERO;
                    d.message = "离线验收 · 双指缩放、旋转和移动".into();
                    self.prior = (d.paint.committed, d.editor.revision());
                    self.step = Step::Navigate(0);
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => return Err("verify"),
            },
            Step::Navigate(frame) => {
                let frame = *frame;
                if frame == 0 {
                    d.paint.diagnostics.begin_trial();
                }
                navigation::pair(app, frame, self.started_at);
                self.counts.gesture_pairs += 1;
                self.step = if frame == navigation::END {
                    Step::CheckNavigation
                } else {
                    Step::Navigate(frame + 1)
                };
            }
            Step::CheckNavigation => {
                if !navigation::finished(d) || self.prior != (d.paint.committed, d.editor.revision())
                    || d.editor.unsaved() || d.input.contact.is_some()
                {
                    return Err("gesture");
                }
                self.navigation.push(d.paint.diagnostics.end_trial().ok_or("gesture")?);
                self.controls_driver.begin(d, self.sheet);
                self.step = Step::Interface;
            }
            Step::Interface => {
                let running = self.controls_driver.tick(app, self.started_at, &mut self.counts)?;
                let d = &mut app.desk;
                if self.prior != (d.paint.committed, d.editor.revision())
                    || d.editor.unsaved() || d.input.contact.is_some() || d.editor.drawing()
                {
                    return Err("unwantedink");
                }
                if !running {
                    self.ui.push(d.paint.diagnostics.end_trial().ok_or("interface")?);
                    self.step = Step::Await;
                }
            }
        }
        if matches!(self.step, Step::Drawing { .. }) {
            self.deliver_due(app, Instant::now())?;
        }
        Ok(true)
    }

    // The only packet builder for both delivery modes. Never advance the
    // rest of the trial state machine, poll the final seal, or present here.
    fn deliver_due(&mut self, app: &mut App, packet: Instant) -> Outcome<usize> {
        let mut delivered_records = 0;
        if let Step::Drawing { origin, mut next } = self.step {
            let through = (packet.checked_duration_since(origin).ok_or("clock")?.as_micros() as u64 / STEP).min(LAST);
            if through >= next {
                // The generated stream is exactly one pen, Down / Move* / Up.
                // A delayed packet containing the Down must never use the
                // same-contact Move* / Up hint from android/src/packet.rs.
                let records = (through - next + 1) as usize;
                let lift = playback::lift_eligible(next, through, LAST);
                let accepted = if lift {
                    app.begin_lift_batch(records)
                } else {
                    app.begin_pointer_batch(records)
                };
                while next <= through {
                    let at = origin + Duration::from_micros(next * STEP);
                    // The simulated sensor and the host frame scheduler have
                    // different clocks. Keep every point, including the time
                    // delta for the 180 Hz airbrush, independent of render cost.
                    let us = if self.layered {
                        (self.sheet as u64 * 1024 + self.line as u64) * 300_000 + next * STEP
                    } else {
                        at.duration_since(self.started_at).as_micros() as u64
                    };
                    let point = pointer(&app.desk, self.line, next, us + 1_000_000);
                    if self.layered {
                        if next == 0 { self.counts.generated_paths.push(0); }
                        let key = self.counts.generated_paths.last_mut().ok_or("path")?;
                        *key = playback::generated_path(*key, point);
                    }
                    let delivered = Instant::now();
                    app.pointer_at(point, at);
                    self.playback.point(at, packet, delivered)?;
                    if self.layered && next == 0 {
                        // All motion is already known, down to the last
                        // sample. Never invent a stationary dwell on a late
                        // software-rendered frame. The brush still deposits
                        // every timed pulse between the supplied samples.
                        app.desk.input.spray = None;
                    }
                    if next == 0 && app.desk.input.contact != Some((point.source, point.id)) {
                        return Err("down");
                    }
                    next += 1;
                    self.counts.samples += 1;
                }
                app.end_pointer_batch();
                self.playback.packet(packet, Instant::now(), records, lift, accepted)?;
                self.counts.peak_backlog = self.counts.peak_backlog.max(app.desk.paint.backlog());
                delivered_records = records;
            }
            self.step = if next > LAST {
                Step::Settle(origin + Duration::from_micros(LAST * STEP))
            } else {
                Step::Drawing { origin, next }
            };
        }
        Ok(delivered_records)
    }

    fn held_packet(&mut self, app: &mut App, packet: Instant) -> Outcome<bool> {
        if !self.streaming() { return Ok(false); }
        let d = &app.desk;
        if !d.raw.focused || d.size.contains(&0) { return Err("focus"); }
        if d.thermal.is_some_and(|v| v >= 3) || d.memory.is_some_and(|m| m.2) {
            return Err("resource");
        }
        if self.started_at.elapsed() > Duration::from_secs(MAX_SECONDS) { return Err("timeout"); }
        let records = self.deliver_due(app, packet)?;
        if records == 0 { return Ok(false); }
        let next = self.deadline();
        let clock = self.stream.as_mut().unwrap();
        clock.packet(self.sheet, self.imported, records);
        clock.set(next);
        Ok(true)
    }

    fn finish(self, d: &mut Desk, status: &'static str) {
        if d.paint.diagnostics.active() {
            let _ = d.paint.diagnostics.end_trial();
        }
        if status != "ok" {
            d.interrupt();
        }
        // A complete replay can legitimately include indistinguishable
        // strokes. Report the stronger per-input requirement separately.
        let expected = [self.passes as u16; 2];
        let all_imports_changed = self.counts.rejected == 0
            && self.coverage.iter().all(|c| c.attempts == expected && c.changed == expected);
        let mut report = json!({
            "surface_counts": self.surface_counts,
            "surface_wait_us": self.surface_wait.0,
            "schema": 3, "reference_engine": REFERENCE, "layered_synthetic": self.layered, "status": status, "counts": self.counts,
            "coverage": self.coverage, "all_imports_changed": all_imports_changed,
            "passes_per_depth": self.passes, "checkpoints_ms": self.checkpoints_ms,
            "interface": self.ui, "interface_layouts": ["tablet", "sketch"],
            "navigation": self.navigation, "controls": self.controls, "imports": self.reports, "elapsed_ms": self.started_at.elapsed().as_millis() as u64,
            "step_us": STEP, "depth_order": [8,16], "zoom_percent": [5,10,15,25,50,100,200],
            "input": "synthetic_pressure_and_tilt", "origin": "app_present_return",
            "playback_version": 1,
            "playback_clock": "synthetic_monotonic_frame_thread_us",
            "playback_precision": "exact_nearest_rank_truncated_us",
            "optical_latency": false, "physical_pen": false,
        });
        if let Some(clock) = &self.stream {
            report["playback_clock"] = json!("synthetic_monotonic_owner_wake_us");
            clock.report(&mut report);
        }
        d.message = match status {
            "ok" if all_imports_changed => "离线验证完成".into(),
            "ok" => format!("离线回放完成，{} 次导入笔刷绘制未改变画面", self.counts.unchanged_imported),
            "import" => "离线验证未通过，部分输入无法完整导入".into(),
            _ => "离线验证已停止".into(),
        };
        if let Ok(mut temp) = tempfile::NamedTempFile::new_in(&self.root)
            && serde_json::to_writer(&mut temp, &report).is_ok()
            && temp.flush().is_ok()
        {
            let _ = temp.persist_noclobber(self.root.join("result.json"));
        }
    }
}

fn pointer(d: &Desk, line: usize, index: u64, time_us: u64) -> Pointer {
    let f = index as f32 / LAST as f32;
    let phase = match index {
        0 => Phase::Down,
        LAST => Phase::Up,
        _ => Phase::Move,
    };
    let a = f * std::f32::consts::PI;
    let width = (d.view.rect.width() / d.view.zoom * 0.51).min(352.);
    let x = (f - 0.5) * width;
    let y = (a * 2.).sin() * 26. + ((line % 7) as f32 - 3.) * 10.;
    let [w, h] = d.editor.doc().dimensions();
    let p = d.view.screen(egui::pos2(w as f32 * 0.5 + x, h as f32 * 0.5 + y)) * d.ppp;
    Pointer {
        source: Source::Pen,
        phase,
        id: 37,
        x: p.x,
        y: p.y,
        pressure: if index == LAST { 0. } else { 0.24 + 0.72 * a.sin() },
        tilt_x: 0.32 * a.cos(),
        tilt_y: -0.28,
        azimuth: 0.25 + a * 0.5,
        buttons: u32::from(index != LAST),
        time_us,
    }
}

fn ready(d: &Desk) -> bool {
    !d.projects.current.io.busy() && !d.editor.committed_unsaved()
        && d.projects.current.path.is_some()
}

fn verify(path: PathBuf, expected: Document, revision: u64) -> Outcome<(usize, u64, [u8; 32])> {
    let ctx = mousedraw_workset::Context::standalone();
    let started = Instant::now();
    let (doc, stamp) = mousedraw_mds::load_for_editing(path, 256 << 20, &ctx).map_err(|_| "reload")?;
    let us = started.elapsed().as_micros() as u64;
    if revision != stamp.revision || doc.dimensions() != expected.dimensions()
        || doc.depth != expected.depth || doc.layers.len() != expected.layers.len()
        || doc.active != expected.active
    {
        return Err("metadata");
    }
    let mut pages = 0;
    for (before, after) in expected.layers.iter().zip(doc.layers.iter()) {
        if before.id != after.id || before.pixels.len() != after.pixels.len() {
            return Err("layers");
        }
        for (coord, tile) in before.pixels.iter() {
            let saved = after.pixels.tile(coord).ok_or("tile")?;
            if saved.read_pixels().as_ref() != tile.read_pixels().as_ref() {
                return Err("pixel");
            }
            pages += 1;
        }
    }
    let digest = mousedraw_delta::digest(&expected).map_err(|_| "before")?;
    if pages == 0 || digest
        != mousedraw_delta::digest(&doc).map_err(|_| "after")?
    {
        return Err("contents");
    }
    Ok((pages, us, digest))
}

impl App {
    // Called only on the Android render owner, while a real acquisition
    // is outstanding. The ordinary input guard still stops a run on a real
    // down. Only our own synthetic packet temporarily borrows the trial.
    pub(super) fn held_trial_packet(&mut self) -> bool {
        let Some(mut trial) = self.trial.take() else { return false; };
        match trial.held_packet(self, Instant::now()) {
            Ok(sent) => {
                self.trial = Some(trial);
                sent
            }
            Err(status) => {
                trial.finish(&mut self.desk, status);
                false
            }
        }
    }

    pub(super) fn step_trial(&mut self) {
        // Only our own synthetic calls bypass the stop-on-input guard.
        if let Some(mut trial) = self.trial.take() {
            match trial.tick(self) {
                Ok(true) => self.trial = Some(trial),
                Ok(false) => trial.finish(&mut self.desk, "ok"),
                Err(status) => trial.finish(&mut self.desk, status),
            }
        }
    }

    pub(super) fn stop_trial(&mut self, status: &'static str) {
        if let Some(trial) = self.trial.take() {
            trial.finish(&mut self.desk, status);
        }
    }
}
