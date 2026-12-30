use super::*;
use crate::widgets::{color, icon};
use crate::{Phase, Pointer, Source};
use egui::{Align, ColorImage, Layout, Pos2, Rect, TextureOptions};
use lucide_icons::Icon;
use mousedraw_canvas::{Change, EDGE, rgba16};
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

const W: u32 = 512;
const H: u32 = 234;

mod worker;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Trial {
    pub sixteen: bool,
    pub rgb: [u8; 3],
    pub bg: [u8; 3],
    pub variant: u8,
    pub seed: u64,
    pub speed: f32,
    pub tilt: f32,
    pub pressure: f32,
    pub scale: f32,
}
impl Default for Trial {
    fn default() -> Self {
        Self {
            sixteen: true,
            rgb: [32, 35, 41],
            bg: [255; 3],
            variant: 0,
            seed: 99231,
            speed: 1.35,
            tilt: 43_f32.to_radians(),
            pressure: 1.,
            scale: 1.,
        }
    }
}
impl Trial {
    fn next_seed(&mut self) -> u64 {
        self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        self.seed
    }
    fn spec(&self, mut brush: Brush, tool: Tool, seed: u64, document_per_pixel: f32) -> StrokeSpec {
        brush.background = self.bg.map(|v| u16::from(v) * 257);
        brush.document_per_pixel = document_per_pixel;
        brush.size = (brush.size * self.scale).clamp(1., 1200.);
        StrokeSpec {
            // The tryout stores high-precision words, but its input pose
            // follows the depth of the document the user is working on.
            brush: brush.at_contact(tool, self.sixteen),
            color: rgba(self.rgb),
            tool,
            seed,
        }
    }
}

#[derive(Clone, PartialEq)]
struct Swatch {
    brush: Brush,
    tool: Tool,
    options: Trial,
    small: bool,
}
fn rgba(rgb: [u8; 3]) -> [u16; 4] {
    rgba16([rgb[0], rgb[1], rgb[2], 255])
}
fn make_base(w: u32, h: u32, tool: Tool, bg: [u8; 3], ink: [u8; 3]) -> Editor {
    let mut doc = Document::new(w, h, Depth::Sixteen).unwrap();
    doc.paper = None;
    if tool != Tool::Brush {
        let light = ink.iter().all(|v| *v > 202);
        let a = rgba(if tool == Tool::Eraser && light {
            [80, 102, 122]
        } else {
            ink
        });
        let difference: u16 = ink
            .into_iter()
            .zip(bg)
            .map(|(a, b)| u16::from(a.abs_diff(b)))
            .sum();
        let b = rgba(if difference > 165 {
            bg
        } else if ink.iter().any(|v| *v > 155) {
            [30, 56, 85]
        } else {
            [247, 191, 145]
        });
        let step = ((h as f32 * 0.26).min(w as f32 / 10.).round() as u32).max(9);
        let start = (w / 2) % step;
        for y in 0..h {
            let mut x = 0;
            while x < w {
                let row = doc.active_mut().pixels.row_mut(x, y, w);
                for (i, c) in row.iter_mut().enumerate() {
                    let px = x + i as u32;
                    *c = if tool == Tool::Smudge
                        && px >= start
                        && ((px - start) / step).is_multiple_of(2)
                    {
                        b
                    } else {
                        a
                    };
                }
                x += row.len() as u32;
            }
        }
    }
    Editor::new(doc)
}

// Scratch sheets have one normal layer. Read straight-alpha rows once per
// tile, and submit only changed tiles while the stylus is moving.
fn read(editor: &Editor, [x, y, w, h]: [u32; 4]) -> ColorImage {
    let layer = editor.doc().current_plane();
    let mut image = ColorImage::new([w as usize, h as usize], Color32::TRANSPARENT);
    for dy in 0..h {
        let mut dx = 0;
        while dx < w {
            let row = layer.row(x + dx, y + dy, x + w);
            let dest = (dy * w + dx) as usize;
            for (dst, src) in image.pixels[dest..].iter_mut().zip(row) {
                let [r, g, b, a] = rgba8(*src);
                *dst = Color32::from_rgba_unmultiplied(r, g, b, a);
            }
            dx += row.len() as u32;
        }
    }
    image
}

fn sample_line(w: f32, h: f32, size: f32, opt: Trial) -> impl Iterator<Item = InkPoint> {
    let margin = (size * 0.68).min(w * 0.23).max(12.);
    let span = w - 2. * margin;
    let steps = ((span / 4.).ceil() as u32).clamp(45, 168);
    (0..=steps).map(move |i| {
        let t = i as f32 / steps as f32;
        let phase = t * std::f32::consts::PI;
        let pressure = match opt.variant {
            0 => 0.055 + 0.945 * phase.sin().max(0.).powf(0.72),
            2 => t,
            _ => opt.pressure,
        };
        let y = if opt.variant == 0 {
            0.5 + (2.2 * phase + 0.42).sin() * 0.21
        } else {
            0.5
        };
        let movement = t + 0.08 * (phase * 2.).sin();
        let time_us = ((50. + span * movement / opt.speed) * 1000.).round() as u64;
        let tilt_x = (7. * t).sin() * opt.tilt;
        let tilt_y = (7. * t).cos() * opt.tilt * 0.66;
        InkPoint {
            x: margin + span * t,
            y: y * h,
            pressure,
            time_us,
            tilt_x,
            tilt_y,
            azimuth: tilt_y.atan2(tilt_x),
        }
    })
}

/// A recorded example already has its actual release. Feed the same
/// bounded packets used by the canvas worker. The original event loop is
/// still used on each unsupported brush or short packet.
#[cfg(test)]
fn finish_trace(editor: &mut Editor, moves: &[InkPoint], up: InkPoint,
    output: &mut Vec<mousedraw_ink::Dab>)
{
    finish_if_current(editor, moves, up, output, || true);
}

fn finish_if_current(editor: &mut Editor, moves: &[InkPoint], up: InkPoint,
    output: &mut Vec<mousedraw_ink::Dab>, current: impl Fn() -> bool)
{
    let mut packets = moves.chunks(64).peekable();
    while let Some(points) = packets.next() {
        if !current() { return; }
        output.clear();
        if packets.peek().is_none() {
            if editor.try_end_batch_at(points, up, output).is_some() { return; }
        } else if editor.try_push_batch_into(points, output) {
            continue;
        }
        for &p in points {
            if !current() { return; }
            output.clear();
            editor.push_into(p, output);
        }
    }
    if current() { editor.end_at(up); }
}

#[cfg(test)]
fn example(request: &Swatch) -> ColorImage {
    example_if_current(request, || true).unwrap()
}

#[cfg(test)]
pub(super) fn binding_example(brush: &Brush, sixteen: bool) -> ColorImage {
    example(&Swatch {
        brush: brush.clone(),
        tool: Tool::Brush,
        small: true,
        options: Trial { rgb: [248;3], bg: [0;3], sixteen, ..Trial::default() },
    })
}

fn example_if_current(request: &Swatch, current: impl Fn() -> bool) -> Option<ColorImage> {
    if !current() { return None; }
    let opt = request.options;
    let (w, h) = if request.small { (190, 42) } else { (820, 235) };
    let mut editor = make_base(w, h, request.tool, opt.bg, opt.rgb);
    let mut brush = request.brush.clone();
    // The example is already on a worker. Prepare the actual brush at
    // its native size before rendering the small version used by the UI.
    if !request.small && (brush.has_procedural() || brush.has_head_profile()) {
        if !current() { return None; }
        brush.clone().prepare_procedural();
    }
    let size = brush.size.clamp(
        if brush.shape == TipShape::Pixel {
            1.
        } else {
            3.
        },
        h as f32 * 0.58,
    );
    if brush.taper_unit == mousedraw_ink::TaperUnit::Pixels {
        let factor = size / brush.size.max(0.1);
        brush.taper_start *= factor;
        brush.taper_end *= factor;
    }
    brush.size = size;
    let mut spec = Trial { scale: 1., ..opt }.spec(brush, request.tool, opt.seed, 1.);
    if opt.variant == 3 {
        let margin = (size * 0.68).min(w as f32 * 0.23).max(12.);
        let mut offset = 0;
        for (i, hold) in [0, 105, 256, 480].into_iter().enumerate() {
            if !current() { return None; }
            let mut p = InkPoint::new(
                margin + (w as f32 - 2. * margin) * i as f32 / 3.,
                h as f32 * 0.5,
                0.19 + 0.27 * i as f32,
                1000,
            );
            p.tilt_x = opt.tilt;
            spec.seed = opt.seed.wrapping_add(offset);
            editor.begin(spec.clone());
            editor.push(p);
            if !current() { return None; }
            p.time_us += hold * 1000;
            editor.end_at(p);
            offset += if hold == 0 { 1 } else { 2 };
        }
    } else {
        editor.begin(spec);
        let mut points: Vec<_> = sample_line(w as f32, h as f32, size, opt).collect();
        if let Some(up) = points.pop() {
            finish_if_current(&mut editor, &points, up, &mut Vec::new(), &current);
        }
    }
    current().then(|| read(&editor, [0, 0, w, h]))
}

pub(crate) const FLASH_MEMORY: usize = 24 << 20;

/// A bounded, isolated trial for the transient tip display. The caller
/// reserves FLASH_MEMORY on the shared scheduler. No texture decoding,
/// mip construction or procedural rasterization runs on the UI thread.
pub(crate) fn flash_sample(
    mut brush: Brush, tool: Tool, [rgb, bg]: [[u8; 3]; 2], zoom: f32, sixteen: bool,
    ctx: &mousedraw_workset::Context,
) -> Result<ColorImage> {
    ctx.checkpoint()?;
    const WIDTH: u32 = 182;
    const HEIGHT: u32 = 62;
    let scaled = (brush.size * zoom).max(1.);
    let size = if scaled <= 22. { scaled } else { 22. + 18. * (scaled - 22.) / (scaled + 26.) };
    if brush.taper_unit == mousedraw_ink::TaperUnit::Pixels {
        let factor = size / brush.size.max(0.1);
        brush.taper_start *= factor;
        brush.taper_end *= factor;
    }
    brush.size = size;
    brush.symmetry = Default::default();
    brush.symmetry_center = None;
    // Charge shared masks conservatively, including possible reduction
    // levels. Oversized artwork retains its numerical UI and full ink.
    let mut bytes = (4usize << 20).saturating_add(brush.procedural_bytes());
    for image in brush.tip.iter().chain(brush.texture.iter())
        .chain(brush.dual.iter().filter_map(|d| d.tip.as_ref()))
        .chain(brush.sequence.iter().flat_map(|s| s.tips.iter()))
    {
        let cost = if image.rgb().is_some() { 12 } else { 4 };
        bytes = bytes.saturating_add(image.coverage().len().saturating_mul(cost));
    }
    if bytes > FLASH_MEMORY { return Err("画笔试画超出预览预算".into()); }
    let trial = Trial { rgb, bg, sixteen, seed: 4343, speed: 0.7,
        tilt: 15_f32.to_radians(), ..Default::default() };
    // Clear mode needs paint to erase. Retain the brush (and its own
    // settings) for the actual stroke, only borrowing the eraser's base.
    let paper = if tool == Tool::Brush && brush.ink_mode() == mousedraw_ink::PaintMode::Clear {
        Tool::Eraser
    } else { tool };
    let mut editor = make_base(WIDTH, HEIGHT, paper, bg, rgb);
    ctx.checkpoint()?;
    if !editor.begin(trial.spec(brush, tool, trial.seed, 1.)) {
        return Err("无法生成画笔试画".into());
    }
    // The complete trace is known. Use the same bounded packet path as
    // brush cards, with the exact event loop for unsupported paint modes.
    let line: Vec<_> = sample_line(WIDTH as f32, HEIGHT as f32, size, trial).collect();
    if let Some((&up, moves)) = line.split_last() {
        finish_if_current(&mut editor, moves, up, &mut Vec::new(), || ctx.checkpoint().is_ok());
    }
    ctx.checkpoint()?;
    Ok(read(&editor, [0, 0, WIDTH, HEIGHT]))
}

// The view owns the only strong request until the worker starts. A slider
// change or a closed editor invalidates queued work without scanning the
// channel. A second identity check covers races with completed work.
struct Job {
    key: String,
    sample: Weak<Swatch>,
    wake: Option<crate::wake::Wake>,
}

struct Ready {
    key: String,
    sample: Weak<Swatch>,
    image: ColorImage,
}

#[derive(Default)]
struct Renderer {
    send: Option<SyncSender<Job>>,
    ready: Option<Receiver<Ready>>,
    pending: HashMap<String, Arc<Swatch>>,
    staged: VecDeque<(String, Arc<Swatch>, ColorImage)>,
    images: HashMap<String, (Arc<Swatch>, TextureHandle, u64)>,
    tick: u64,
    wake: Option<crate::wake::Wake>,
}
impl Renderer {
    fn clear(&mut self) {
        self.pending.clear();
        self.staged.clear();
        self.images.clear();
    }

    fn render(job: Job, out: &SyncSender<Ready>) -> bool {
        let Some(request) = job.sample.upgrade() else { return true; };
        // We own one strong reference. Losing the other one means the
        // view no longer wants this sample, even before a full image exists.
        let Some(image) = example_if_current(&request, || job.sample.strong_count() > 1) else {
            return true;
        };
        drop(request);
        if job.sample.strong_count() == 0 { return true; }
        if out.send(Ready { key: job.key, sample: job.sample, image }).is_err() { return false; }
        if let Some(wake) = job.wake { wake.notify(); }
        true
    }

    fn start(&mut self) {
        let (tx, inbox) = mpsc::sync_channel(10);
        let (out, rx) = mpsc::sync_channel(5);
        if std::thread::Builder::new()
            .name("brush-examples".into())
            .spawn(move || {
                while let Ok(job) = inbox.recv() {
                    if !Renderer::render(job, &out) { break; }
                }
            })
            .is_ok()
        {
            self.send = Some(tx);
            self.ready = Some(rx);
        }
    }
    fn completed(&mut self, key: &str, b: &Swatch) -> Option<(Arc<Swatch>, ColorImage)> {
        if let Some(rx) = &self.ready {
            while let Ok(item) = rx.try_recv() {
                let Some(live) = self.pending.get(&item.key) else { continue; };
                if !item.sample.ptr_eq(&Arc::downgrade(live)) { continue; }
                let sample = self.pending.remove(&item.key).unwrap();
                // Other visible catalogue rows are requested later in the
                // frame. Hold their small CPU images until they are used.
                if self.staged.len() >= 16 { self.staged.pop_front(); }
                self.staged.push_back((item.key, sample, item.image));
            }
        }
        let i = self.staged.iter().position(|(k, _, _)| k == key)?;
        let (_, sample, image) = self.staged.remove(i)?;
        (sample.as_ref() == b).then_some((sample, image))
    }

    /// False requests a timed retry. A full queue may contain only
    /// cancelled jobs, so it cannot be relied on to produce a wake.
    fn request(&mut self, key: &str, b: &Swatch) -> bool {
        if self.pending.get(key).is_some_and(|p| p.as_ref() == b) { return true; }
        self.pending.remove(key);
        let Some(tx) = &self.send else { return false; };
        let sample = Arc::new(b.clone());
        let job = Job {
            key: key.to_owned(), sample: Arc::downgrade(&sample), wake: self.wake.clone(),
        };
        match tx.try_send(job) {
            Ok(()) => {
                self.pending.insert(key.to_owned(), sample);
                true
            }
            Err(mpsc::TrySendError::Full(_)) => false,
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.send = None;
                self.ready = None;
                self.pending.clear();
                false
            }
        }
    }

    fn get(&mut self, ui: &Ui, key: &str, b: &Swatch) -> Option<&TextureHandle> {
        self.tick = self.tick.saturating_add(1);
        if self.send.is_none() { self.start(); }
        if let Some((sample, image)) = self.completed(key, b) {
            if let Some((old, tex, tick)) = self.images.get_mut(key) {
                tex.set(image, TextureOptions::LINEAR);
                *old = sample;
                *tick = self.tick;
            } else {
                let tex = ui.ctx().load_texture("brush-preview", image, TextureOptions::LINEAR);
                self.images.insert(key.to_owned(), (sample, tex, self.tick));
            }
        }
        if self.images.len() > 80
            && let Some(oldest) = self
                .images
                .iter()
                .filter(|(k, _)| k.as_str() != key)
                .min_by_key(|(_, v)| v.2)
                .map(|(k, _)| k.clone())
        {
            self.images.remove(&oldest);
        }
        if self.images.get(key).is_some_and(|(stored, _, _)| stored.as_ref() == b) {
            self.pending.remove(key);
        } else if self.send.is_some()
            && (!self.request(key, b) || !self.wake.as_ref().is_some_and(|w| w.active()))
        {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        self.images.get_mut(key).map(|t| {
            t.2 = self.tick;
            &t.1
        })
    }
}

#[derive(Clone)]
struct Trace {
    seed: u64,
    samples: Arc<Vec<InkPoint>>,
    pixels: f32,
    tool: Tool,
}
struct Entry {
    document: Document,
    trace: Option<Trace>,
}
struct Sheet {
    editor: Editor,
    history: VecDeque<Entry>,
    cursor: usize,
    seed: u64,
    hold: Option<Instant>,
    queue: VecDeque<worker::Pending>,
    lane: Option<worker::Worker>,
    wake: Option<crate::wake::Wake>,
    change: Change,
    failed: bool,
}
impl Sheet {
    fn new(tool: Tool, trial: Trial) -> Self {
        let editor = make_base(W, H, tool, trial.bg, trial.rgb);
        let history = VecDeque::from([Entry {
            document: editor.doc().clone(),
            trace: None,
        }]);
        Self {
            editor,
            history,
            cursor: 0,
            seed: trial.seed,
            hold: None,
            queue: VecDeque::new(),
            lane: None,
            wake: None,
            change: Change::All,
            failed: false,
        }
    }
    fn cancel(&mut self) {
        self.hold = None;
        // A lift already in the input log is a finished stroke, even if
        // its last pixels have not been returned by the worker yet.
        if self.queue.back().is_some_and(|p| !p.released || p.replay) {
            self.queue.pop_back();
            if self.queue.is_empty() {
                if let Some(lane) = &self.lane { lane.reset(); }
                self.restore();
            }
        }
    }
    fn restore(&mut self) {
        self.editor = Editor::new(self.history[self.cursor].document.clone());
        self.change = Change::All;
    }
    fn physical(&self) -> bool {
        self.queue.front().is_some_and(|p| !p.replay)
    }
    fn step(&mut self, forward: bool) {
        self.cancel();
        if self.physical() { return; }
        self.cursor = if forward {
            (self.cursor + 1).min(self.history.len() - 1)
        } else {
            self.cursor.saturating_sub(1)
        };
        self.restore();
    }
    fn record(&mut self, trace: Option<Trace>, replace: bool) {
        // The scratch log owns all earlier snapshots and replay data.
        self.editor.set_history_limit(0, 1);
        if !replace {
            self.cursor += 1;
        }
        self.history.truncate(self.cursor);
        self.history.push_back(Entry {
            document: self.editor.doc().clone(),
            trace,
        });
        while self.history.len() > 14 {
            self.history.pop_front();
            self.cursor -= 1;
        }
    }
    fn clear(&mut self, tool: Tool, trial: Trial) {
        self.cancel();
        if self.physical() { return; }
        self.editor = make_base(W, H, tool, trial.bg, trial.rgb);
        self.change = Change::All;
        self.record(None, false);
    }
    fn begin(&mut self, trial: Trial, brush: Brush, tool: Tool, pixels: f32) -> bool {
        if self.queue.back().is_some_and(|p| !p.released) { return false; }
        if self.queue.front().is_some_and(|p| p.replay) { self.cancel(); }
        self.seed = self.seed.wrapping_add(1);
        let spray = brush.airbrush_hz > 0.;
        self.hold = spray.then(Instant::now);
        let trace = Trace {
            seed: self.seed,
            samples: Arc::new(Vec::with_capacity(96)),
            pixels,
            tool,
        };
        self.queue.push_back(worker::Pending::new(trace, trial, brush, false));
        true
    }
    fn push(&mut self, point: InkPoint, up: bool) {
        let Some(p) = self.queue.back_mut().filter(|p| !p.released) else { return; };
        Arc::make_mut(&mut p.trace.samples).push(point);
        p.released = up;
        if up { self.hold = None; }
        else if self.hold.is_some() { self.hold = Some(Instant::now()); }
        self.pump();
    }
    fn pulse(&mut self, ctx: &egui::Context) {
        if !self.failed && !self.queue.is_empty() &&
            self.lane.as_ref().is_some_and(|w| {
                !w.in_flight || self.wake.as_ref().is_none_or(|wake| !wake.active())
            })
            && self.needs_poll()
        {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        let Some(start) = self.hold else {
            return;
        };
        let delta = start.elapsed();
        if delta >= Duration::from_millis(26)
            && let Some(mut p) = self.queue.back().and_then(|t| t.trace.samples.last()).copied()
        {
            p.time_us = p
                .time_us
                .saturating_add(delta.as_micros().min(500_000) as u64);
            self.push(p, false);
        }
        ctx.request_repaint_after(Duration::from_millis(32));
    }
    fn replay(&mut self, trial: Trial, brush: Brush) {
        self.cancel();
        if self.physical() || self.cursor == 0 { return; }
        let Some(trace) = self.history[self.cursor].trace.clone() else { return; };
        self.queue.push_back(worker::Pending::new(trace, trial, brush, true));
        self.pump();
    }
    fn update(&mut self, ui: &Ui, tex: &mut Option<TextureHandle>) {
        let change = std::mem::take(&mut self.change);
        if let Some(handle) = tex {
            match change {
                Change::None => {}
                Change::Tiles(keys) => {
                    for [cx, cy] in keys {
                        let (x, y) = (cx * EDGE, cy * EDGE);
                        let img = read(&self.editor, [x, y, EDGE.min(W - x), EDGE.min(H - y)]);
                        handle.set_partial([x as usize, y as usize], img, TextureOptions::LINEAR);
                    }
                }
                Change::All => handle.set(read(&self.editor, [0, 0, W, H]), TextureOptions::LINEAR),
            }
        } else {
            *tex = Some(ui.ctx().load_texture(
                "test-ink",
                read(&self.editor, [0, 0, W, H]),
                TextureOptions::LINEAR,
            ));
        }
    }
    fn stats(&self) -> Option<String> {
        let path = &self
            .queue
            .back()
            .map(|p| &p.trace)
            .or(self.history[self.cursor].trace.as_ref())?
            .samples;
        let p = path.last()?;
        let speed = path.iter().rev().nth(1).map_or(0., |q| {
            (p.x - q.x).hypot(p.y - q.y)
                / (p.time_us.saturating_sub(q.time_us) as f32 * 0.001).max(1.)
        });
        Some(format!(
            "压力 {:.2}　倾角 {:.0}°　{speed:.2} px/ms",
            p.pressure,
            p.tilt_x.hypot(p.tilt_y).to_degrees()
        ))
    }
}

#[derive(Default)]
pub(super) struct Preview {
    gallery: Renderer,
    studio: Renderer,
    sheet: Option<Sheet>,
    tex: Option<TextureHandle>,
    dark: bool,
    strip_dark: bool,
    before: bool,
    pub expanded: bool,
    pub trial: Trial,
    pub defaults: Trial,
    restore: Option<(Tool, [u8; 3], [u8; 3])>,
    surface: Option<(Rect, Rect, egui::LayerId)>,
    contact: Option<(Source, u64)>,
    pressure: f32,
}
fn show_image(ui: &Ui, tex: &TextureHandle, rect: Rect) {
    ui.painter().image(
        tex.id(),
        rect,
        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        Color32::WHITE,
    );
}
fn paper(ui: &Ui, r: Rect, dark: bool, dots: bool) {
    let paper = if dark {
        Color32::from_rgb(39, 39, 44)
    } else {
        Color32::from_rgb(252, 251, 251)
    };
    ui.painter().rect_filled(r, 4., paper);
    if dots && ui.is_rect_visible(r) {
        let ink = if dark {
            Color32::from_gray(67)
        } else {
            Color32::from_gray(222)
        };
        let mut y = r.top() + 11.;
        while y < r.bottom() - 4. {
            let mut x = r.left() + 6.;
            while x < r.right() - 4. {
                ui.painter().circle_filled(pos2(x, y), 0.85, ink);
                x += 18.;
            }
            y += 18.;
        }
    }
}
impl Preview {
    pub(super) fn set_wake(&mut self, wake: &crate::wake::Wake) {
        if self.studio.wake.is_none() {
            // A toolbar strip may have been submitted earlier in this
            // frame without a wake. Its timer will resubmit with a wake.
            self.studio.pending.clear();
            self.gallery.pending.clear();
            self.studio.wake = Some(wake.clone());
            self.gallery.wake = Some(wake.clone());
        }
    }

    pub(super) fn reset(&mut self) {
        self.cancel();
        self.tex = None;
        self.studio.clear();
        self.gallery.clear();
    }
    pub(super) fn cancel(&mut self) {
        self.surface = None;
        self.contact = None;
        if let Some(sheet) = &mut self.sheet {
            sheet.cancel();
        }
    }
    pub(super) fn close_session(&mut self) {
        self.studio.clear();
        self.cancel();
        self.sheet = None;
        self.tex = None;
        self.before = false;
        self.expanded = false;
        self.dark = false;
        self.strip_dark = false;
    }
    pub(super) fn start(&mut self, rgb: [u8; 3], bg: [u8; 3], sixteen: bool) {
        self.close_session();
        self.defaults = Trial {
            rgb,
            bg,
            sixteen,
            ..Trial::default()
        };
        self.trial = self.defaults;
    }
    fn strip_request(&self, ui: &Ui, brush: &Brush) -> Swatch {
        let rgb = if ui.visuals().dark_mode {
            [248; 3]
        } else {
            [38; 3]
        };
        Swatch {
            brush: brush.clone(),
            tool: Tool::Brush,
            small: true,
            options: Trial {
                rgb,
                bg: [0; 3],
                sixteen: self.trial.sixteen,
                ..Trial::default()
            },
        }
    }
    pub(super) fn strip(&mut self, ui: &Ui, key: &str, brush: &Brush, rect: Rect) {
        let req = self.strip_request(ui, brush);
        if let Some(tex) = self.gallery.get(ui, key, &req) {
            show_image(ui, tex, rect);
        }
    }
    /// Editors can show the previous frame while adjusting their sliders.
    /// A confirmation view must only approve its own pixels.
    pub(super) fn exact_strip(&mut self, ui: &Ui, key: &str, brush: &Brush, rect: Rect) -> bool {
        let req = self.strip_request(ui, brush);
        let _ = self.gallery.get(ui, key, &req);
        if let Some((stored, image, _)) = self.gallery.images.get(key)
            && stored.as_ref() == &req
        {
            show_image(ui, image, rect);
            return true;
        }
        false
    }
    pub(super) fn panel(
        &mut self,
        ui: &mut Ui,
        brush: &Brush,
        original: &Brush,
        tool: Tool,
        finger: bool,
    ) {
        let width = ui.available_width().max(32.);
        let wide = width > 344.;
        let expanded = self.expanded;
        let before = self.before && !expanded;
        let sample = if before { original } else { brush };
        ui.horizontal(|ui| {
            ui.strong(if expanded {
                "试笔工作区"
            } else if before {
                "初始笔迹"
            } else {
                "笔迹预览"
            });
            let value = (sample.size * 10.).round() / 10.;
            ui.colored_label(color(ui).sub, format!("{value} px"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon(
                    ui,
                    if expanded {
                        Icon::Minimize2
                    } else {
                        Icon::Maximize
                    },
                    if expanded {
                        "返回调笔"
                    } else {
                        "展开试笔"
                    },
                    expanded,
                    28.,
                )
                .clicked()
                {
                    self.expanded = !expanded;
                    self.cancel();
                }
                if !expanded && wide {
                    if icon(
                        ui,
                        if before { Icon::EyeOff } else { Icon::Eye },
                        "对比修改前",
                        before,
                        28.,
                    )
                    .clicked()
                    {
                        self.before = !before;
                    }
                    if icon(ui, Icon::Dices, "更换随机种子", false, 28.).clicked() {
                        self.trial.next_seed();
                    }
                }
            });
        });
        if !expanded {
            let (rect, resp) = ui
                .allocate_exact_size(vec2(width, (width / 3.49).clamp(68., 166.)), Sense::click());
            if crate::widgets::double(&resp.on_hover_text("双击切换预览底色")) {
                self.strip_dark = !self.strip_dark;
            }
            paper(ui, rect, self.strip_dark, false);
            let req = Swatch {
                brush: sample.clone(),
                tool,
                small: false,
                options: self.trial,
            };
            if let Some(tex) = self.studio.get(ui, "studio", &req) {
                show_image(ui, tex, rect);
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 28.;
            if !expanded {
                for (i, t) in ["波形", "直线", "渐压", "点按"].iter().enumerate() {
                    if i < 3 || tool != Tool::Smudge {
                        ui.selectable_value(&mut self.trial.variant, i as u8, *t);
                    }
                }
            }
            if wide {
                ui.add_space((ui.available_width() - 108.).max(0.));
            }
            ui.color_edit_button_srgb(&mut self.trial.rgb);
            if icon(ui, Icon::ArrowLeftRight, "交换试笔颜色", false, 24.).clicked() {
                std::mem::swap(&mut self.trial.rgb, &mut self.trial.bg);
            }
            ui.color_edit_button_srgb(&mut self.trial.bg);
        });
        ui.separator();
        let key = (tool, self.trial.rgb, self.trial.bg);
        if self.sheet.is_none()
            || self.restore.is_none_or(|p| {
                p.0 != tool
                    || p != key
                        && tool != Tool::Brush
                        && self
                            .sheet
                            .as_ref()
                            .is_some_and(|s| s.history.len() == 1 && s.queue.is_empty())
            })
        {
            self.sheet = Some(Sheet::new(tool, self.trial));
            self.restore = Some(key);
            self.tex = None;
        }
        let Some(sheet) = &mut self.sheet else {
            return;
        };
        if sheet.wake.is_none() { sheet.wake = self.studio.wake.clone(); }
        sheet.check_replay(self.trial, brush);
        // Commit before the toolbar is laid out. The final worker wake
        // may be the last frame until the next pen event.
        sheet.pump();
        ui.horizontal(|ui| {
            ui.strong("试笔");
            if sheet.failed {
                if ui.button("重试绘制").clicked() { sheet.retry(); }
            } else if sheet.queue.front().is_some_and(|p| p.replay) {
                if ui.button("停止回放").clicked() { sheet.cancel(); }
            } else if self.contact.is_none() && sheet.physical() {
                ui.small("正在绘制");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = if wide { 11. } else { 2. };
                if self.contact.is_some() || sheet.physical() {
                    ui.disable();
                }
                let side = if wide { 29. } else { 24. };
                if icon(
                    ui,
                    Icon::Trash2,
                    if tool == Tool::Brush {
                        "清空试笔区"
                    } else {
                        "重置试笔底图"
                    },
                    false,
                    side,
                )
                .clicked()
                {
                    sheet.clear(tool, self.trial);
                    self.tex = None;
                }
                if icon(
                    ui,
                    if self.dark { Icon::Sun } else { Icon::Moon },
                    "切换试笔底色",
                    self.dark,
                    side,
                )
                .clicked()
                {
                    self.dark = !self.dark;
                }
                if ui
                    .add_enabled_ui(sheet.cursor + 1 < sheet.history.len(), |ui| {
                        icon(ui, Icon::Redo2, "重做试笔", false, side)
                    })
                    .inner
                    .clicked()
                {
                    sheet.step(true);
                    self.tex = None;
                }
                if ui
                    .add_enabled_ui(sheet.cursor > 0, |ui| {
                        icon(ui, Icon::Undo2, "撤销试笔", false, side)
                    })
                    .inner
                    .clicked()
                {
                    sheet.step(false);
                    self.tex = None;
                }
                let replay = sheet.cursor > 0 && sheet.history[sheet.cursor].trace.is_some();
                if ui
                    .add_enabled_ui(replay, |ui| {
                        icon(ui, Icon::RefreshCw, "用当前设置回放上一笔", false, side)
                    })
                    .inner
                    .clicked()
                {
                    sheet.replay(self.trial, brush.clone());
                    ui.ctx().request_repaint();
                }
            });
        });
        let (r, _) =
            ui.allocate_exact_size(vec2(width, width * H as f32 / W as f32), Sense::hover());
        self.surface = Some((r, r.intersect(ui.clip_rect()), ui.layer_id()));
        sheet.pulse(ui.ctx());
        sheet.update(ui, &mut self.tex);
        paper(ui, r, self.dark, true);
        if let Some(image) = &self.tex {
            show_image(ui, image, r);
        }
        if let Some(stats) = sheet.stats() {
            ui.small(stats);
        } else {
            ui.small(match tool {
                Tool::Eraser => "擦除试笔底图",
                Tool::Smudge => "横向拖动混合两色",
                _ if !finger => "已关闭手指绘画",
                _ => "使用画笔、鼠标或手指试画",
            });
        }
    }
}

impl Desk {
    fn sketch_swatch(&self, dark: bool) -> Swatch {
        let mut brush = self.brush().clone();
        brush.size = brush.size.clamp(1., 56.);
        let rgb = match self.tool {
            Tool::Brush if dark => [245, 245, 246],
            Tool::Brush => [50, 54, 60],
            _ => self.color,
        };
        Swatch {
            brush,
            tool: self.tool,
            options: Trial {
                rgb, bg: self.background, sixteen: self.editor.doc().depth == Depth::Sixteen,
                seed: 2701, speed: 0.77, tilt: 0., ..Trial::default()
            },
            small: true,
        }
    }

    /// The gallery worker already coalesces requests by key. A stale cached
    /// texture from another tool must not stand in for this sample while busy.
    pub(crate) fn sketch_sample(&mut self, ui: &Ui, rect: Rect) {
        const KEY: &str = "sketch-quick-sample";
        if !ui.is_rect_visible(rect) { return; }
        let dark = ui.visuals().dark_mode;
        paper(ui, rect, dark, self.tool == Tool::Eraser);
        let swatch = self.sketch_swatch(dark);
        let gallery = &mut self.catalogue.preview.gallery;
        if gallery.get(ui, KEY, &swatch).is_some()
            && let Some((stored, tex, _)) = gallery.images.get(KEY)
            && stored.as_ref() == &swatch
        {
            let width = rect.width().min(rect.height() * (190. / 42.));
            let size = vec2(width, width * (42. / 190.));
            show_image(ui, tex, Rect::from_center_size(rect.center(), size));
        }
    }

    pub(crate) fn end_tryout(&mut self) {
        self.projection.end_brush_trial();
        self.catalogue.preview.cancel();
    }
    pub(crate) fn tryout(&mut self, p: Pointer, pos: Pos2) -> bool {
        let cat = &mut self.catalogue;
        if !cat.studio || self.close {
            return false;
        }
        let Some(draft) = cat
            .draft
            .as_ref()
            .filter(|d| d.valid(self.tool, cat) && !d.saving && d.copy_name.is_none())
        else {
            return false;
        };
        let pad = &mut cat.preview;
        let Some((r, visible, layer)) = pad.surface else {
            return false;
        };
        let Some(sheet) = pad.sheet.as_mut() else {
            return false;
        };
        if let Some(active) = pad.contact {
            if active != (p.source, p.id) {
                return true;
            }
        } else {
            if p.phase != Phase::Down
                || !visible.contains(pos)
                || self.context.layer_id_at(pos) != Some(layer)
                || p.source == Source::Mouse && p.buttons & 6 != 0
            {
                return false;
            }
            if p.source == Source::Finger && !self.finger_paint {
                return false;
            }
            let tool = if p.source == Source::Eraser {
                Tool::Eraser
            } else {
                draft.tool
            };
            let brush = if tool == draft.tool {
                draft.value.effective()
            } else {
                self.brushes[slot(tool)].clone()
            };
            if !sheet.begin(pad.trial, brush, tool, W as f32 / r.width() / self.ppp) {
                return false;
            }
            pad.contact = Some((p.source, p.id));
            pad.pressure = 0.005;
        }
        if matches!(p.phase, Phase::Down | Phase::Move | Phase::Up) {
            if matches!(p.source, Source::Mouse | Source::Finger) {
                pad.pressure = pad.trial.pressure;
            } else if !self.controls.pressure_enabled {
                pad.pressure = 1.;
            } else if p.pressure.is_finite() && p.pressure > 0. {
                pad.pressure = self.controls.pressure(p.pressure);
            }
            let xy = (pos - r.min) * W as f32 / r.width();
            sheet.push(
                InkPoint {
                    x: xy.x,
                    y: xy.y,
                    pressure: pad.pressure,
                    time_us: p.time_us,
                    tilt_x: p.tilt_x,
                    tilt_y: p.tilt_y,
                    azimuth: p.azimuth,
                },
                p.phase == Phase::Up,
            );
        }
        if p.phase == Phase::Cancel {
            sheet.cancel();
        }
        if matches!(p.phase, Phase::Up | Phase::Cancel) {
            pad.contact = None;
        }
        self.context.request_repaint();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_confirmation_never_uses_a_stale_same_slot_texture() {
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut preview = Preview::default();
                let (send, jobs) = mpsc::sync_channel(2);
                let (reply, ready) = mpsc::sync_channel(2);
                preview.gallery.send = Some(send);
                preview.gallery.ready = Some(ready);
                let mut brush = swatch(21.).brush;
                brush.tip = mousedraw_ink::Texture::new(2,1,vec![65535,0]);
                let rect = Rect::from_min_size(ui.min_rect().min, vec2(190.,42.));
                let key = "binding-copy";
                assert!(!preview.exact_strip(ui,key,&brush,rect));
                assert!(Renderer::render(jobs.try_recv().unwrap(),&reply));
                assert!(preview.exact_strip(ui,key,&brush,rect));
                brush.tip = mousedraw_ink::Texture::new(2,1,vec![0,65535]);
                assert!(!preview.exact_strip(ui,key,&brush,rect));
                assert!(preview.gallery.images.contains_key(key));
                assert!(Renderer::render(jobs.try_recv().unwrap(),&reply));
                assert!(preview.exact_strip(ui,key,&brush,rect));
            });
        });
    }

    fn swatch(size: f32) -> Swatch {
        Swatch {
            brush: Brush { size, ..Brush::studio_default(Tool::Brush) },
            tool: Tool::Brush,
            options: Trial::default(),
            small: true,
        }
    }

    #[test]
    fn sketch_sample_uses_the_open_slot_and_depth_without_changing_the_real_tip() {
        let mut d = Desk::new(Default::default(), true, None);
        d.editor = Editor::new(Document::new(60, 40, Depth::Eight).unwrap());
        d.color = [197, 75, 11];
        d.background = [51, 92, 136];
        for tool in [Tool::Eraser, Tool::Smudge, Tool::Brush] {
            d.select_tool(tool);
            d.brush_mut().size = 941.;
            let before = d.brushes.clone();
            let request = d.sketch_swatch(false);
            assert_eq!(request.tool, tool);
            assert!(!request.options.sixteen && request.small);
            assert_eq!(request.brush.size, 56.);
            assert_eq!(request.options.bg, d.background);
            if tool != Tool::Brush { assert_eq!(request.options.rgb, d.color); }
            assert_eq!(d.brushes, before);
        }
        let light = d.sketch_swatch(false);
        assert_ne!(light.options.rgb, d.sketch_swatch(true).options.rgb);
        d.editor = Editor::new(Document::new(60, 40, Depth::Sixteen).unwrap());
        assert!(d.sketch_swatch(false).options.sixteen);
    }

    #[test]
    fn edited_swatches_stop_in_progress_on_strokes_and_held_sprays() {
        use std::cell::Cell;
        for variant in [0, 3] {
            let mut request = swatch(7.);
            request.small = false;
            request.options.variant = variant;
            if variant == 3 { request.brush.airbrush_hz = 36.; }
            let checks = Cell::new(0);
            let aborted = example_if_current(&request, || {
                checks.set(checks.get() + 1);
                checks.get() < 4
            });
            assert!(aborted.is_none());
            // No more than the final pre-upload guard may run after
            // cancellation. The remaining dabs must not be evaluated.
            assert!((4..=5).contains(&checks.get()));
            checks.set(0);
            let complete = example_if_current(&request, || {
                checks.set(checks.get() + 1);
                true
            }).unwrap();
            assert!(checks.get() >= 5);
            assert!(complete.pixels.iter().any(|c| c.a() > 0));
        }
    }

    #[test]
    fn slider_changes_cancel_waiting_work_and_reject_late_results_before_upload() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let mut renderer = Renderer::default();
        let (tx, jobs) = mpsc::sync_channel(2);
        let (out, rx) = mpsc::sync_channel(4);
        renderer.send = Some(tx);
        renderer.ready = Some(rx);
        let count = Arc::new(AtomicUsize::new(0));
        let hits = count.clone();
        let wake = crate::wake::Wake::default();
        wake.bind(Arc::new(move || { hits.fetch_add(1, Ordering::Relaxed); }));
        wake.begin();
        renderer.wake = Some(wake.clone());
        let (old, new) = (swatch(5.), swatch(19.));
        assert!(renderer.request("studio", &old));
        assert!(renderer.request("studio", &old));
        assert!(renderer.request("studio", &new));
        let obsolete = jobs.try_recv().unwrap();
        assert!(obsolete.sample.upgrade().is_none());
        assert!(Renderer::render(obsolete, &out));
        assert_eq!(count.load(Ordering::Relaxed), 1); // initial wake from bind
        let stale = jobs.try_recv().unwrap();
        assert!(jobs.try_recv().is_err());
        assert!(renderer.request("studio", &old));
        assert!(out.try_send(Ready {
            key: stale.key, sample: stale.sample, image: ColorImage::new([1, 1], Color32::RED),
        }).is_ok());
        assert!(renderer.completed("studio", &old).is_none());
        assert!(renderer.pending.contains_key("studio"));
        let final_job = jobs.try_recv().unwrap();
        assert!(Renderer::render(final_job, &out));
        assert_eq!(count.load(Ordering::Relaxed), 2);
        let (actual, image) = renderer.completed("studio", &old).unwrap();
        assert!(actual.as_ref() == &old);
        assert_eq!(image.pixels, example(&old).pixels);
        assert!(renderer.pending.is_empty());
        assert!(renderer.request("studio", &new));
        let abandoned = jobs.try_recv().unwrap();
        renderer.clear();
        wake.begin();
        assert!(Renderer::render(abandoned, &out));
        assert_eq!(count.load(Ordering::Relaxed), 2);
        assert!(renderer.completed("studio", &new).is_none());
    }

    #[test]
    fn queue_saturation_and_out_of_order_gallery_items_keep_only_relevant_images() {
        let mut renderer = Renderer::default();
        let (tx, jobs) = mpsc::sync_channel(1);
        let (out, rx) = mpsc::sync_channel(2);
        renderer.send = Some(tx);
        renderer.ready = Some(rx);
        let (first, second) = (swatch(7.), swatch(13.));
        assert!(renderer.request("a", &first));
        assert!(!renderer.request("a", &second));
        assert!(renderer.pending.is_empty());
        assert!(jobs.try_recv().unwrap().sample.upgrade().is_none());
        assert!(renderer.request("a", &second));
        let a = jobs.try_recv().unwrap();
        assert!(renderer.request("b", &first));
        let b = jobs.try_recv().unwrap();
        assert!(Renderer::render(b, &out));
        assert!(Renderer::render(a, &out));
        assert!(renderer.completed("a", &second).is_some());
        assert_eq!(renderer.staged.len(), 1);
        // A different gallery key drained the queue. Reject b's completed
        // sample if the user has changed its parameters in the meantime.
        assert!(renderer.completed("b", &second).is_none());
        assert!(renderer.staged.is_empty());
    }

    #[test]
    fn tryout_packets_match_serial_rgba16_and_preserve_the_actual_release() {
        for sixteen in [false, true] {
            for material in [false, true] {
                let trial = Trial { sixteen, ..Trial::default() };
                let mut brush = Brush {
                    size: 136., hardness: 0.55, opacity: 0.62, spacing: 0.17,
                    texture: mousedraw_ink::Texture::new(5, 1, vec![1, 3521, 65535, 46877, 117]),
                    texture_strength: 0.83, texture_angle: 0.37,
                    ..Brush::studio_default(Tool::Brush)
                };
                if material {
                    brush.paper = Some(mousedraw_ink::Paper { depth: 0.71, stretch: 1.31 });
                }
                let mut raw = sample_line(W as f32, H as f32, brush.size, trial).collect::<Vec<_>>();
                let mut up = raw.pop().unwrap();
                assert!(raw.len() > 67);
                up.pressure = 0.;
                up.x += 7.625;
                up.y += 0.125;
                let spec = trial.spec(brush, Tool::Brush, 619, 1.);
                let stroke = mousedraw_ink::Stroke::new(
                    spec.brush.clone().for_precision(true), spec.tool, spec.color, spec.seed,
                );
                assert_eq!(stroke.can_batch(), !material);
                let mut prior = make_base(W, H, Tool::Brush, trial.bg, trial.rgb);
                let mut now = make_base(W, H, Tool::Brush, trial.bg, trial.rgb);
                assert!(prior.begin(spec.clone()) && now.begin(spec));
                for &p in &raw { prior.push(p); }
                prior.end_at(up);
                finish_trace(&mut now, &raw, up, &mut Vec::new());
                assert!(!now.drawing());
                let reference = prior.doc().current_plane();
                let actual = now.doc().current_plane();
                for y in 0..H {
                    let mut x = 0;
                    while x < W {
                        let row = reference.row(x, y, W);
                        assert_eq!(row, actual.row(x, y, W));
                        x += row.len() as u32;
                    }
                }
            }
        }
    }

    #[test]
    fn thumbnail_has_authentic_pressure_and_no_background() {
        let p = Swatch {
            brush: Brush::studio_default(Tool::Brush),
            tool: Tool::Brush,
            options: Trial {
                rgb: [200; 3],
                ..Trial::default()
            },
            small: true,
        };
        let image = example(&p);
        assert!(image.pixels.iter().any(|p| p.a() == 255));
        assert_eq!(image[(0, 0)].a(), 0);
        let erased = example(&Swatch {
            tool: Tool::Eraser,
            small: false,
            ..p
        });
        assert!(erased.pixels.iter().any(|p| p.a() < 40));
        assert_eq!(erased[(0, 0)].a(), 255);
    }

    #[test]
    fn tryout_uses_the_open_document_pose_without_downgrading_its_scratch_sheet() {
        use mousedraw_ink::Sampling;
        let brush = Brush {
            tilt: true,
            hardness: 0.55,
            ..Brush::studio_default(Tool::Brush)
        };
        for (sixteen, sampling) in [(false, Sampling::Classic), (true, Sampling::Native)] {
            let trial = Trial { sixteen, ..Trial::default() };
            let mut sheet = Sheet::new(Tool::Brush, trial);
            let resolved = trial.spec(brush.clone(), Tool::Brush, 12, 1.);
            assert_eq!(resolved.brush.sampling, sampling);
            assert!(sheet.begin(trial, brush.clone(), Tool::Brush, 1.));
            assert_eq!(sheet.editor.doc().depth, Depth::Sixteen);
        }
        assert_eq!(brush.sampling, Sampling::Legacy);
    }

    #[test]
    fn legacy_wave_lifts_at_the_raw_endpoint_and_has_an_independent_mouse_pressure() {
        let trial = Trial::default();
        let line: Vec<_> = sample_line(820., 235., 14., trial).collect();
        assert_eq!(line.len(), 169);
        assert_eq!(line[0].x, 12.);
        assert_eq!(line[0].time_us, 50000);
        assert!((line[0].pressure - 0.055).abs() < 1e-6);
        assert!((line[84].pressure - 1.).abs() < 1e-6);
        assert_eq!(line[168].x, 808.);
        assert!(line.windows(2).all(|p| p[0].time_us < p[1].time_us));
        let mouse = Trial {
            pressure: 0.37,
            variant: 1,
            ..trial
        };
        assert!(sample_line(820., 235., 14., mouse).all(|p| p.pressure == 0.37 && p.y == 117.5));
        let ramp = sample_line(
            820.,
            235.,
            14.,
            Trial {
                variant: 2,
                ..trial
            },
        );
        assert_eq!(ramp.last().unwrap().pressure, 1.);
    }

    #[test]
    fn scratch_replays_only_the_last_contact_without_losing_pressure_or_seed() {
        let tool = Tool::Brush;
        let trial = Trial::default();
        let brush = Brush {
            stabilization: 0.72,
            pressure_smoothing: 0.79,
            size_jitter: 0.3,
            ..Brush::studio_default(tool)
        };
        let mut s = Sheet::new(tool, trial);
        let samples = [
            InkPoint::new(14., 23., 0.7, 1000),
            InkPoint::new(55., 51., 0.08, 4000),
            InkPoint::new(81., 80., 0.99, 9000),
        ];
        assert!(s.begin(trial, brush.clone(), tool, 1.));
        s.push(samples[0], false);
        s.push(samples[1], false);
        s.push(samples[2], true);
        s.settle();
        let seed = s.seed;
        let mut expected = make_base(W, H, tool, trial.bg, trial.rgb);
        expected.begin(trial.spec(brush.clone(), tool, seed, 1.));
        expected.push(samples[0]);
        expected.push(samples[1]);
        expected.end_at(samples[2]);
        let region = [0, 0, 120, 120];
        let reference = read(&expected, region).pixels;
        assert_eq!(read(&s.editor, region).pixels, reference);
        assert_eq!(s.history[1].trace.as_ref().unwrap().samples.as_slice(), samples);
        s.replay(trial, brush.clone());
        s.settle();
        assert_eq!(s.cursor, 1);
        assert_eq!(s.history[1].trace.as_ref().unwrap().seed, seed);
        assert_eq!(read(&s.editor, region).pixels, reference);
        s.replay(
            Trial {
                rgb: [244, 89, 27],
                ..trial
            },
            brush.clone(),
        );
        s.settle();
        assert_ne!(read(&s.editor, region).pixels, reference);
        s.step(false);
        assert!(read(&s.editor, region).pixels.iter().all(|p| p.a() == 0));
        s.step(true);
        s.replay(trial, brush.clone());
        s.settle();
        s.clear(tool, trial);
        s.step(false);
        assert_eq!(read(&s.editor, region).pixels, reference);
        assert!(s.begin(trial, brush, tool, 1.));
        s.push(InkPoint::new(32., 72., 1., 0), false);
        s.cancel();
        assert_eq!(read(&s.editor, region).pixels, reference);
    }

    #[test]
    fn studio_pen_coordinates_and_lift_are_isolated_from_document_and_colors() {
        let mut desk = Desk::new(PathBuf::new(), false, None);
        desk.size = [2560, 1600];
        desk.ppp = 2.;
        desk.catalogue.studio = true;
        for i in 1..=4 {
            let _ = desk.run(Duration::from_millis(i * 16));
        }
        let saved = desk.brush().clone();
        let colors = (desk.color, desk.background);
        let d = desk.catalogue.draft.as_mut().unwrap();
        d.value.brush.size = 93.;
        d.value.brush.pressure_smoothing = 0.9;
        desk.catalogue.preview.trial.rgb = [43, 61, 9];
        let (bounds, visible, _) = desk.catalogue.preview.surface.unwrap();
        let center = visible.center();
        assert!(visible.height() > 60.);
        for (i, (phase, pressure)) in [(Phase::Down, 0.12), (Phase::Move, 0.8), (Phase::Up, 0.)]
            .into_iter()
            .enumerate()
        {
            let pos = center + vec2(i as f32 * 8., 0.);
            desk.pointer(Pointer {
                phase,
                pressure,
                source: Source::Pen,
                id: 31,
                x: pos.x * 2.,
                y: pos.y * 2.,
                time_us: 1000 + 8000 * i as u64,
                tilt_x: 0.35,
                tilt_y: 0.1,
                azimuth: 0.19,
                buttons: if phase == Phase::Up { 0 } else { 1 },
            });
        }
        let sheet = desk.catalogue.preview.sheet.as_mut().unwrap();
        sheet.settle();
        assert_eq!(sheet.cursor, 1);
        let samples = &sheet.history[1].trace.as_ref().unwrap().samples;
        assert_eq!(samples.len(), 3);
        let expected = (center.x + 16. - bounds.left()) * W as f32 / bounds.width();
        assert!((samples[2].x - expected).abs() < 0.01);
        assert_eq!(samples[2].pressure, desk.controls.pressure(0.8));
        assert_eq!(samples[2].tilt_x, 0.35);
        assert_eq!(samples[2].time_us, 17000);
        desk.controls.pressure_enabled=false;
        for (i,phase) in [Phase::Down,Phase::Move,Phase::Up].into_iter().enumerate(){
            let pos=center+vec2(i as f32*8.,-14.);
            desk.pointer(Pointer{
                phase,source:Source::Pen,id:32,x:pos.x*2.,y:pos.y*2.,
                time_us:24000+8000*i as u64,pressure:0.,buttons:u32::from(phase!=Phase::Up),
                tilt_x:0.,tilt_y:0.,azimuth:0.,
            });
        }
        let sheet=desk.catalogue.preview.sheet.as_mut().unwrap();
        sheet.settle();
        assert_eq!(sheet.cursor,2);
        let samples=&sheet.history[2].trace.as_ref().unwrap().samples;
        assert_eq!(samples.len(),3);
        assert!(samples.iter().all(|s|s.pressure==1.));
        assert!(!desk.editor.unsaved());
        desk.event(crate::Event::Back);
        let _ = desk.run(Duration::from_millis(90));
        assert!(desk.catalogue.draft.is_none());
        assert_eq!(desk.brush(), &saved);
        assert_eq!((desk.color, desk.background), colors);
    }
}
