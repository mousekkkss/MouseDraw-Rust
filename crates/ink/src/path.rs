mod partition;
mod feedback;
use crate::dynamics::{Mark, Signals, Streams};
use crate::liquid::Liquid;
use crate::motion::Motion;
use crate::pull::Pull;
use crate::raster::Raster;
use crate::symmetry::Plan;
use crate::{Brush, Color, Dab, InkPoint, Surface, Tool, finite};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

impl InkPoint {
    fn checked(mut self) -> Option<Self> {
        // Reject invalid device coordinates before computing segment lengths.
        if !self.x.is_finite() || !self.y.is_finite() || self.x.abs() > 1e8 || self.y.abs() > 1e8 {
            return None;
        }
        self.pressure = finite(self.pressure, 1.0).clamp(0.0, 1.0);
        self.tilt_x = finite(self.tilt_x, 0.0).clamp(-FRAC_PI_2, FRAC_PI_2);
        self.tilt_y = finite(self.tilt_y, 0.0).clamp(-FRAC_PI_2, FRAC_PI_2);
        self.azimuth = finite(self.azimuth, 0.0).rem_euclid(TAU);
        Some(self)
    }

    pub(crate) fn between(self, to: Self, t: f64) -> Self {
        if t >= 1.0 {
            return to;
        }
        let lerp = |a: f32, b: f32| (a as f64 + (b as f64 - a as f64) * t) as f32;
        let turn = (to.azimuth - self.azimuth + PI).rem_euclid(TAU) - PI;
        let dt = to.time_us.saturating_sub(self.time_us);
        Self {
            x: lerp(self.x, to.x),
            y: lerp(self.y, to.y),
            pressure: lerp(self.pressure, to.pressure),
            tilt_x: lerp(self.tilt_x, to.tilt_x),
            tilt_y: lerp(self.tilt_y, to.tilt_y),
            azimuth: self.azimuth + turn * t as f32,
            time_us: self.time_us.saturating_add((dt as f64 * t) as u64),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step { Input, Subdivision, Cap }

#[derive(Clone, Copy, Default)]
struct Cursor {
    point: Option<InkPoint>,
    break_before:bool,
    last_center: Option<[f32; 2]>,
    last_dab: Option<Dab>,
    angle: f32,
    initial: Option<f32>,
    speed: f32,
    distance: f64,
    total: Option<f64>,
    next: f64,
    second: f64,
    last_second: Option<[f32; 2]>,
    spray_in: f64,
    streams: Streams,
    liquid: Liquid,
}

impl Cursor{
    fn lift(&mut self,pull:&mut Option<Pull>){
        // Keep the cumulative distance, next pitch, tip sequence, colour
        // state and random streams. A return produces no marks or time.
        self.point=None;
        self.last_center=None;
        self.last_second=None;
        self.last_dab=None;
        self.break_before=true;
        self.speed=0.;
        if let Some(p)=pull{*p=Pull::default();}
    }
}

#[derive(Clone, Copy)]
struct Checkpoint {
    cursor: Cursor,
    consumed: usize,
}

/// The preview path can ask for a prediction without consuming a real sample.
/// Use finish_at for a real up packet, or finish for a contact that ends
/// without an additional device sample.
/// For cancellation the document discards the in-progress transaction.
pub struct Stroke {
    closed: Option<Box<crate::closed::Closed>>,
    ribbon: Option<Box<crate::ribbon::Strip>>,
    brush: Brush,
    symmetry: Plan,
    tool: Tool,
    color: Color,
    seed: u64,
    motion: Motion,
    cursor: Cursor,
    recorded: Vec<InkPoint>,
    // Recorded only when taper or a first tangent requires a replay.
    gaps:Vec<usize>,
    // A lift before the first measurable direction closes the original
    // tap. Do not orient that tap from motion on a different contour.
    isolated_down:bool,
    pull: Option<Pull>,
    checkpoints: Vec<Checkpoint>,
    raster: Raster,
}

impl Stroke {
    /// For editors that own an immutable rollback snapshot. The observer
    /// also survives finish_at(), which consumes the stroke.
    #[must_use]
    pub fn track_memory(&mut self) -> crate::StrokeMemory {
        let memory = self.raster.track_memory();
        if let Some(strip) = &mut self.ribbon { strip.track(&memory); }
        if let Some(path) = &mut self.closed { path.memory = memory.clone(); }
        memory
    }

    pub fn new(brush: Brush, tool: Tool, color: Color, seed: u64) -> Self {
        let brush=brush.normalized().at_contact(tool,true);
        let closed = (tool != Tool::Smudge && brush.controls.closed_fill)
            .then(|| Box::new(crate::closed::Closed::default()));
        let ribbon = if closed.is_none() {
            crate::ribbon::Strip::new(&brush, tool, color, seed)
        } else {
            None
        };
        Self {
            closed,
            ribbon,
            symmetry: Plan::new(brush.symmetry,brush.symmetry_angle),
            pull: Pull::for_tool(&brush, tool),
            brush,
            tool,
            color,
            seed,
            motion: Motion::default(),
            cursor: Cursor {
                streams: Streams::new(seed),
                ..Cursor::default()
            },
            recorded: Vec::new(),
            gaps:Vec::new(),
            isolated_down:false,
            checkpoints: Vec::new(),
            raster: Raster::default(),
        }
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    #[cfg(feature = "heap-trace")]
    #[doc(hidden)]
    pub fn live_blocks(&self) -> [usize; 5] { self.raster.live_blocks() }

    #[cfg(test)]
    pub(crate) fn retained_points(&self) -> usize {
        self.recorded.len()
    }

    #[cfg(test)]
    pub(crate) fn coverage_bytes(&self) -> (usize, usize) {
        self.raster.coverage_bytes()
    }

    #[cfg(test)]
    pub(crate) fn previous_pull(mut self) -> Self {
        self.raster.previous_pull = true;
        self
    }

    #[cfg(test)]
    pub(crate) fn round_strategy(mut self, original: bool, uncached: bool) -> Self {
        self.raster.round_reference = original;
        self.raster.uncached_texture = uncached;
        self
    }

    /// Select the general scalar rasterizer for exact comparison against
    /// specialized span kernels. Call before submitting the first contact.
    pub fn scalar_reference(mut self) -> Self {
        self.raster.scalar = true;
        self
    }

    pub fn push(&mut self, point: InkPoint, surface: &mut impl Surface) -> Vec<Dab> {
        let mut out = Vec::new();
        self.push_into(point, surface, &mut out);
        out
    }

    /// The next sample starts a disconnected segment of this transaction.
    /// No geometry, stabilisation or spray clock bridges the lifted gap.
    pub fn start_segment(&mut self){
        if self.cursor.point.is_none(){return;}
        if let Some(c) = &mut self.closed {
            c.lift();
            self.motion = Motion::default();
            self.cursor.point = None;
            return;
        }
        if let Some(r) = &mut self.ribbon {
            r.lift();
            self.motion = Motion::default();
            self.cursor.point = None;
            return;
        }
        self.isolated_down |= self.cursor.initial.is_none();
        if self.brush.needs_length() {
            if !self.recorded.is_empty(){self.gaps.push(self.recorded.len());}
        } else {
            // The provisional contact can no longer need a tangent replay.
            self.recorded.clear();
        }
        self.motion=Motion::default();
        if self.tool == Tool::Smudge { self.raster.clear_dual(); }
        self.cursor.lift(&mut self.pull);
    }

    /// Whether the worker can combine writes for several measured contacts.
    /// The live surface can still force a per-point fallback.
    pub fn can_batch(&self) -> bool {
        if self.wet_packet() { return true; }
        self.tool == Tool::Brush && self.raster.can_batch(&self.brush, self.color)
    }

    /// A compact writer can try a single underlying RGB. The actual final
    /// span must still prove equality for every channel before committing.
    pub fn packet_pigment(&self) -> Option<[u16; 3]> {
        if self.tool != Tool::Brush || self.closed.is_some() || self.pull.is_some()
            || self.ribbon.is_some() || self.brush.tip.as_ref().is_some_and(|t| t.rgb().is_some())
            || !(self.raster.can_batch(&self.brush, self.color)
                || self.raster.can_coat(&self.brush, self.color))
        {
            return None;
        }
        let [r,g,b,_] = self.color;
        Some([r,g,b])
    }

    /// The editor can additionally guarantee a selection-free immutable
    /// snapshot. Other Surface implementations must explicitly opt in.
    pub fn can_batch_layer(&self) -> bool {
        self.can_batch() || (self.tool == Tool::Brush && self.closed.is_none()
            && self.ribbon.is_none() && self.pull.is_none()
            && self.raster.can_coat(&self.brush, self.color))
    }

    /// A pressure writer may store exact weights from the very first
    /// packet. The coated raster rechecks every span, including its RGB.
    pub fn live_multiply(&self) -> bool {
        self.brush.ink_mode() == crate::PaintMode::Color(crate::blend::Blend::Multiply)
            && self.brush.pigment_strength() == 1.
            && self.brush.tip.as_ref().is_some_and(|t| t.rgb().is_none())
            && self.can_batch_layer()
    }

    /// Limit the projected display path to dry, ordinary RGB material.
    /// It shares the exact pressure and color registers, including the
    /// first mark of a one-event packet.
    pub fn live_color(&self) -> bool {
        self.brush.size >= 1024.
            && self.brush.paint_mode == crate::PaintMode::default()
            && self.brush.tip.as_ref().is_some_and(|t| t.rgb().is_some())
            && self.raster.partition.is_none() && self.can_batch_layer()
    }

    /// Does this contact support lossless published pages? A single
    /// colour page can keep both its exact coverage and its independent
    /// pressure ceiling. Its reader never needs a brush or a recipe.
    pub fn live_display(&self) -> bool {
        self.raster.shared_material || self.live_color()
    }

    /// On an untouched plane the canvas can already keep the projected
    /// result as a single A16 page. Avoid retaining coverage *and* peak
    /// in every frame, but still batch a single mark for that plane.
    pub fn needs_projection(&self, blank: bool) -> bool {
        if self.raster.shared_material { !blank } else { self.live_color() }
    }

    /// Request constrained display storage before sending any samples.
    /// Only an eligible first RGB mark may be regenerated by a late
    /// reader. Single-colour pages keep both unprojected A16 registers
    /// through publication, including a late read of an overlapping tap.
    pub fn enable_opening_replay(&mut self) {
        if self.cursor.point.is_some() || self.cursor.break_before { return; }
        if self.live_color() {
            self.raster.opening_replay = self.brush.contact == crate::Contact::Fine;
        } else if (1024.0..=4096.).contains(&self.brush.size)
            && self.raster.partition.is_none() && self.brush.paper_enabled()
            && self.brush.paint_mode == crate::PaintMode::default()
            && self.brush.tip.as_ref().is_none_or(|tip| tip.rgb().is_none())
            && self.raster.can_coat(&self.brush, self.color) && self.can_batch_layer()
        {
            self.raster.shared_material = true;
        }
    }

    /// Only a resolved byte-target RGB press may offer a Standard
    /// display. Never opt a mask, a retry or a later packet into this mode.
    pub fn enable_standard_display(&mut self) {
        if self.cursor.point.is_none() && !self.cursor.break_before
            && self.brush.size == 4096. && self.brush.contact == crate::Contact::Standard
            && self.brush.paper_enabled() && self.live_color()
        {
            self.raster.opening_replay = true;
        }
    }

    /// Count the first dry colour footprint even on systems with ample
    /// virtual address space. No allocation or change to sample handling.
    pub fn budget_opening_pages(&mut self) {
        if self.raster.opening_replay && self.cursor.point.is_none()
            && self.brush.size == 4096. && self.live_color()
        {
            self.raster.budget_opening = true;
        }
    }

    /// A large, already started contact may finish without another
    /// full group. Do not change isolated taps or the start of a gap.
    pub fn large_tail(&self) -> bool {
        self.brush.size >= 256. && self.cursor.point.is_some() && !self.cursor.break_before
    }

    fn accepts_packet(&self, surface: &impl Surface) -> bool {
        !surface.mask_paint() && !surface.alpha_lock()
            && (self.can_batch() || (surface.immutable_pickup()
                && surface.unmasked_layer() && self.can_batch_layer()))
    }

    fn wet_packet(&self) -> bool {
        let b = &self.brush;
        #[cfg(test)]
        if crate::tests::measurement::serial_wet() { return false; }
        self.tool == Tool::Brush && b.has_wet_edges(self.tool)
            && !self.raster.scalar && self.raster.partition.is_none()
            && self.closed.is_none() && self.ribbon.is_none() && self.pull.is_none()
            && b.dual.is_none() && !b.sample_lower && !b.needs_length()
            && !b.orients_on_move() && b.symmetry == crate::Symmetry::None
    }

    /// Accept a consecutive packet with no lifted gap. Every sensor event
    /// passes through the same filter and walker as push_into. Only a
    /// dry fixed-colour projection or a final wet boundary can be deferred.
    pub fn push_batch_into(
        &mut self, points: &[InkPoint], surface: &mut impl Surface, out: &mut Vec<Dab>,
    ) {
        // Prefer the ordinary heap for the first visible mark. Only
        // a very large recoverable opening may arm direct allocations
        // partway through. A normal down pays no system call per block.
        let first_frame = self.raster.opening_replay && !points.is_empty()
            && self.cursor.point.is_none() && !self.cursor.break_before;
        // Several sensor samples can still produce only the down stamp.
        // Let the coated raster inspect the actual impressions after the
        // walker has consumed the full packet, including pressure updates.
        self.raster.opening_replay = first_frame;
        if (points.len() < 3 && !(surface.recover_multiply() && self.live_multiply())
            && !self.raster.shared_material && !(surface.share_coats() && self.live_color()))
            || !self.accepts_packet(surface)
        {
            for &point in points { self.push_into(point, surface, out); }
            return;
        }
        if self.wet_packet() {
            if !surface.has_baseline() || !surface.immutable_pickup() {
                for &point in points { self.push_into(point, surface, out); }
                return;
            }
            // The sampler still sees every historical event in order. Only
            // the final application of the halo to the surface is postponed.
            // Bound pending dirty spans even for a long imported recording.
            for group in points.chunks(16) {
                self.raster.defer_edges = true;
                for &point in group { self.push_into(point, surface, out); }
                self.raster.defer_edges = false;
                self.raster.resolve_wet(surface, &self.brush, self.tool, self.color[3]);
            }
            return;
        }
        let start = out.len();
        self.trace_packet(points, surface.size(), out);
        self.project_packet(surface, &out[start..], false);
        if first_frame && !out[start..].is_empty() {
            self.raster.release_color_pages();
        }
    }

    /// Consume the last uninterrupted run and a real hardware release. The
    /// final coverage can go straight to the layer since no later packet can
    /// need it. Invalid up samples retain the ordinary synthetic-cap policy.
    pub fn finish_batch_at_into(
        mut self, points: &[InkPoint], raw: InkPoint, surface: &mut impl Surface, out: &mut Vec<Dab>,
    ) -> Option<InkPoint> {
        if self.wet_packet() {
            self.push_batch_into(points, surface, out);
            return self.finish_at_into(raw, surface, out);
        }
        let Some(up) = raw.checked().filter(|_| {
            (points.len() >= 3 || self.large_tail()) && self.accepts_packet(surface)
        }) else {
            self.push_batch_into(points, surface, out);
            return self.finish_at_into(raw, surface, out);
        };
        let size = surface.size();
        let start = out.len();
        self.trace_packet(points, size, out);
        let at = self.cursor.point?;
        let end = Motion::sensors(&self.brush, up);
        if at != end {
            preview(&self.brush, self.tool, self.color, self.seed, size, &mut self.cursor, out)
                .trace(end);
        }
        self.project_packet(surface, &out[start..], true);
        self.raster.finish_opening(surface);
        self.cursor.point
    }

    fn project_packet(&mut self, surface: &mut impl Surface, dabs: &[Dab], terminal: bool) {
        if self.raster.can_coat(&self.brush, self.color) {
            self.raster.coated_packet(surface, &self.brush, self.color, self.seed, dabs, terminal);
        } else {
            self.raster.packet(surface, &self.brush, self.color, self.seed, dabs, terminal);
        }
    }

    fn trace_packet(&mut self, points: &[InkPoint], size: [u32; 2], out: &mut Vec<Dab>) {
        for &raw in points {
            let Some(raw) = raw.checked() else { continue; };
            if self.motion.duplicate(&self.brush, raw) { continue; }
            let accepted = self.motion.filter(&self.brush, self.tool, self.cursor.point, raw);
            preview(&self.brush, self.tool, self.color, self.seed, size, &mut self.cursor, out)
                .trace(accepted);
        }
    }

    /// Append into reusable storage for a batch of historical samples. The
    /// authoritative output is always the surface. Returned impressions are
    /// hints for the preview and may be revised by final-length processing.
    /// They describe the primary trajectory only. Mirrored and rotated arms
    /// are independent contours on the authoritative surface.
    pub fn push_into(&mut self, point: InkPoint, surface: &mut impl Surface, out: &mut Vec<Dab>) {
        self.raster.opening_replay = false;
        let Some(point) = point.checked() else {
            return;
        };
        if self.motion.duplicate(&self.brush, point) {
            return;
        }
        let filtered = self
            .motion
            .filter(&self.brush, self.tool, self.cursor.point, point);
        self.accept(filtered, surface, out);
    }

    fn accept(&mut self, point: InkPoint, surface: &mut impl Surface, out: &mut Vec<Dab>) {
        if self.brush.controls.paper_recipe.is_some() && self.cursor.point.is_none()
            && !self.cursor.break_before && self.ribbon.is_none()
        {
            self.brush.prepare_recipe();
        }
        if let Some(c) = &mut self.closed {
            c.push(&self.brush, self.tool, self.color, self.seed, &self.symmetry, point, surface);
            self.cursor.point = Some(point);
            return;
        }
        if let Some(r) = &mut self.ribbon {
            r.push(&mut self.brush, point, surface, out);
            self.cursor.point = Some(point);
            return;
        }
        // The UI may create an empty transaction just for undo. Only the
        // editor receiving the first real contact ever generates a mask.
        if self.cursor.point.is_none() && !self.cursor.break_before {
            if self.brush.has_procedural() || self.brush.has_head_profile() {
                self.brush.prepare_procedural();
            }
            if self.brush.controls.paper_surface.is_some() {
                self.brush.prepare_surface();
            }
        }
        let wait_for_tangent = self.cursor.initial.is_none() && !self.isolated_down
            && self.brush.orients_on_move();
        let record = self.brush.needs_length() || wait_for_tangent;
        self.raster.capture = !surface.has_baseline() && (record || self.brush.uses_liquid());
        if wait_for_tangent && let Some(start) = self.cursor.point {
            let dx = point.x - start.x;
            let dy = point.y - start.y;
            if dx.hypot(dy) > 0.001 {
                // The first contact is visible immediately. When its initial
                // tangent becomes known, redraw just the waiting contact(s).
                self.replay(surface, None, Some(dy.atan2(dx)));
                if !self.brush.needs_length() {
                    self.recorded.clear();
                    self.gaps.clear();
                    self.raster.capture = !surface.has_baseline() && self.brush.uses_liquid();
                }
            }
        }
        if self.brush.needs_length() || (wait_for_tangent && self.cursor.initial.is_none()) {
            // Before movement, a discrete, untimed pen deposits only its
            // first impression. Retain that and the latest filtered packet
            // (pressure, pose and clock for the first segment). Motion still
            // consumes every raw update. Never compact after movement,
            // where same-position packets can change the damped velocity.
            if self.cursor.distance == 0.
                && self.gaps.is_empty()
                && self.recorded.len() >= 2
                && self.brush.airbrush_hz == 0.
                && point.x == self.recorded[0].x && point.y == self.recorded[0].y
                && !self.brush.continuous(self.tool)
            {
                *self.recorded.last_mut().unwrap() = point;
            } else {
                self.recorded.push(point);
            }
        }
        self.trace(point, surface, out);
        self.checkpoint();
    }

    fn checkpoint(&mut self) {
        if self.brush.taper_end == 0.0
            || self.brush.taper_unit != crate::TaperUnit::Pixels
            || self.brush.dynamics.needs_length()
            || self.brush.controls.needs_length()
            || self.brush.independent_dual()
            // An unfinished pickup may own an A16 mask and a displacement
            // accumulated across a corner. Cursor alone cannot restore it.
            || self.tool == Tool::Smudge
            || self.raster.abandoned
            || self.cursor.initial.is_none()
        {
            return;
        }
        let pitch = 128.0_f64
            .max(self.brush.taper_end as f64)
            .max(self.brush.size as f64 * 0.75);
        let last = self.checkpoints.last().map_or(0.0, |c| c.cursor.distance);
        if self.cursor.distance - last < pitch {
            return;
        }
        if self.checkpoints.len() == 2 {
            self.checkpoints.remove(0);
        }
        self.checkpoints.push(Checkpoint {
            cursor: self.cursor,
            consumed: self.recorded.len(),
        });
        self.raster.checkpoint();
    }

    /// Restore only for brushes whose width or flow depends on the final
    /// path length. Position filtering takes place once, before recording.
    fn replay(&mut self, surface: &mut impl Surface, total: Option<f64>, initial: Option<f32>) {
        let anchor = total.filter(|_| self.raster.has_checkpoints()).and_then(|length| {
            let safe = length - self.brush.taper_end as f64;
            self.checkpoints
                .iter()
                .copied()
                .enumerate()
                .rev()
                .find(|(_, c)| c.cursor.distance <= safe)
        });
        let start = if let Some((index, saved)) = anchor {
            self.raster.restore_tail(index, surface);
            self.cursor = Cursor {
                total,
                ..saved.cursor
            };
            saved.consumed
        } else {
            self.raster.rewind(surface);
            self.cursor = Cursor {
                total,
                initial,
                angle: initial.unwrap_or(0.0),
                streams: Streams::new(self.seed),
                ..Cursor::default()
            };
            0
        };
        self.checkpoints.clear();
        self.raster.capture = !surface.has_baseline()
            && (self.brush.uses_liquid() || (total.is_none() && self.brush.needs_length()));
        let mut scratch = Vec::new();
        let mut gap=self.gaps.partition_point(|&i|i<start);
        for i in start..self.recorded.len() {
            if self.gaps.get(gap)==Some(&i){
                self.cursor.lift(&mut self.pull);
                if self.tool == Tool::Smudge { self.raster.clear_dual(); }
                gap+=1;
            }
            let point = self.recorded[i];
            self.trace(point, surface, &mut scratch);
            scratch.clear();
        }
    }

    /// Consume a real pointer-up exactly once. The final sample bypasses
    /// the moving-point filters but respects fixed sensor overrides.
    /// Do not also submit this sample via push or push_into.
    pub fn finish_at(self, raw: InkPoint, surface: &mut impl Surface) -> Vec<Dab> {
        let mut out = Vec::new();
        let _ = self.finish_at_into(raw, surface, &mut out);
        out
    }

    /// Like push_into, append impressions to reusable storage. Return the
    /// resolved terminal sensor packet, even when spacing permits no new dab.
    pub fn finish_at_into(
        mut self,
        raw: InkPoint,
        surface: &mut impl Surface,
        out: &mut Vec<Dab>,
    ) -> Option<InkPoint> {
        let up = raw.checked();
        if let Some(point) = up {
            self.motion.latest = Some(Motion::sensors(&self.brush, point));
        }
        self.seal(surface, out, up.is_none())
    }

    /// No hardware up sample is available. Preserve the synthetic end cap
    /// for existing geometric paths that explicitly terminate at the last point.
    pub fn finish(self, surface: &mut impl Surface) -> Vec<Dab> {
        let mut out = Vec::new();
        let _ = self.seal(surface, &mut out, true);
        out
    }

    fn seal(
        mut self,
        surface: &mut impl Surface,
        out: &mut Vec<Dab>,
        synthetic: bool,
    ) -> Option<InkPoint> {
        let (Some(end), Some(at)) = (self.motion.latest, self.cursor.point) else {
            return None;
        };
        if self.closed.is_some() {
            if at != end {
                self.accept(end, surface, out);
            }
            return Some(end);
        }
        if let Some(r) = &mut self.ribbon {
            r.seal(&mut self.brush, end, surface, out);
            return Some(end);
        }
        if let Some(pull) = &mut self.pull {
            pull.releasing();
        }
        if self.brush.needs_length() {
            let (dx, dy) = (end.x as f64 - at.x as f64, end.y as f64 - at.y as f64);
            let length = self.cursor.distance + dx.hypot(dy);
            // An actual lift supplies the second sample even when the
            // stylus never travelled. Such a tap is at progress zero.
            // Synthetic path ends and smudge probes retain their old caps.
            let measured = !synthetic && self.tool != Tool::Smudge;
            let tap = measured && length == 0.;
            if length > 0.0 || tap {
                if !tap && at != end {
                    self.recorded.push(end);
                }
                let angle = if self.isolated_down || (self.brush.classic() && !self.brush.follow_initial) {
                    None
                } else {
                    self.cursor.initial.or_else(|| (dx != 0.0 || dy != 0.0).then(|| dy.atan2(dx) as f32))
                };
                let length = if self.brush.classic() {
                    length.max(1.)
                } else if measured {
                    length.max(PROFILE_MIN_DISTANCE)
                } else { length };
                self.replay(surface, Some(length), angle);
                // Replay only the prefix on a hold. Run the real up exactly
                // once, exposing any due spray pulses to the caller. The
                // minimum length never advances the spacing or spray clock.
                if tap && at != end {
                    self.trace(end,surface,out);
                }
            } else if at != end {
                self.accept(end, surface, out);
            }
        } else if at != end {
            self.accept(end, surface, out);
        }
        // An actual up is a last segment, not permission for an extra
        // impression. At low flow a second dab on a short interval visibly
        // darkens the tail. Continuous pens already reach the up position.
        if synthetic || self.tool == Tool::Smudge {
            self.walk(end, surface, out, Step::Cap);
        }
        self.raster.finish_opening(surface);
        self.cursor.point
    }

    pub fn predict(&self, horizon_us: u64) -> Option<InkPoint> {
        if self.brush.path_geometry(self.tool) {
            return None;
        }
        self.motion.predict(&self.brush, horizon_us)
    }

    fn trace(&mut self, point: InkPoint, surface: &mut impl Surface, out: &mut Vec<Dab>) {
        if self.tool == Tool::Smudge && self.pull.is_none()
            && let Some(start) = self.cursor.point
        {
            // Each short pickup consumes only impressions since the last
            // transfer. Never interpolate between two measured segments.
            for pickup in crate::pull::pickups(start, point, self.brush.size) {
                let step = if pickup == point { Step::Input } else { Step::Subdivision };
                self.walk(pickup, surface, out, step);
            }
            return;
        }
        self.walk(point, surface, out, Step::Input);
    }

    fn walk(&mut self, point: InkPoint, surface: &mut impl Surface, out: &mut Vec<Dab>, step: Step) {
        let cap = step == Step::Cap;
        let raster = &mut self.raster;
        let brush = &self.brush;
        let symmetry = &self.symmetry;
        let tool = self.tool;
        if let Some(pull) = &mut self.pull {
            let first = out.len();
            if cap {
                finish_pull(brush, self.color, self.seed, surface.size(), &mut self.cursor, pull, out);
                raster.pull(surface, brush, &out[first..]);
                return;
            }
            let before = self.cursor.point;
            let distance = self.cursor.distance;
            preview(brush, tool, self.color, self.seed, surface.size(), &mut self.cursor, out)
                .trace(point);
            pull.schedule(brush, before, point, distance, out, first);
            raster.pull(surface, brush, &out[first..]);
            return;
        }
        let before = self.cursor.point;
        let first = out.len();
        let mut walk = Walker {
            cursor: &mut self.cursor,
            brush,
            tool,
            color: self.color,
            seed: self.seed,
            size: surface.size(),
            emit: |mut mark: Mark, prior: Option<Dab>, liquid: &mut Liquid, tilt: [f32; 2]| {
                if !mark.secondary() && tool == Tool::Brush && brush.uses_liquid() {
                    if surface.mask_paint() {
                        mark.dab.pickup = None;
                    } else {
                        liquid.pick(
                            brush,
                            &mut mark.dab,
                            self.color,
                            |x, y| raster.originals.read(surface, x, y),
                            surface.size(),
                        );
                        mark.dab.opacity = brush.opacity * mark.dab.flow;
                    }
                    if mark.dab.opacity == 0. {
                        out.push(mark.dab);
                        return;
                    }
                }
                symmetry.visit(brush, tool, surface.size(), mark, prior, |projection| {
                    raster.draw_at(surface, tool, brush, projection, tilt);
                });
                if !mark.secondary() { out.push(mark.dab); }
            },
        };
        if cap {
            walk.cap(point);
        } else {
            walk.trace(point);
        }
        let second = brush.second().map(|v| v.0);
        if second.is_some() || tool == Tool::Smudge {
            let movement = before.map_or([0.; 2], |p| [p.x - point.x, p.y - point.y]);
            // A synthetic midpoint before the next stamp must not consume
            // the down mask and round the transport in two smaller moves.
            // Real reports still delimit pickups, even at a sharp corner.
            if step == Step::Subdivision && first == out.len() && second.is_none() {
                raster.defer_mask(movement);
            } else {
                raster.resolve_masks(surface, brush, second, tool, self.color[3], movement);
            }
        }
        if brush.has_wet_edges(tool) {
            raster.resolve_wet(surface, brush, tool, self.color[3]);
        }
    }
}

const PROFILE_MIN_DISTANCE:f64 = 0.001;

impl Brush {
    #[inline]
    fn segment_speed(&self, prior: f32, start_us: u64, elapsed: f64, length: f64) -> f32 {
        // Only the interpolating sampler has a synthetic 120 Hz interval.
        let ms = if self.classic() {
            if start_us == 0 || elapsed == 0. { return prior; }
            elapsed
        } else if elapsed == 0. { 8.3333 } else { elapsed.min(500.) };
        let speed = (length / ms / self.speed_limit as f64).min(1.) as f32;
        prior + (1. - self.speed_damping) * (speed - prior)
    }

    /// Size controls can contain speed as the main or either extra input.
    /// A held stylus still decelerates. Ignore flat portions of a curve.
    #[inline]
    fn speed_changes_width(&self, before: f32, after: f32) -> bool {
        before != after && !self.classic() && self.controls.size.iter().any(|driver| {
            driver.source == crate::InputSource::Speed && driver.mapped(before) != driver.mapped(after)
        })
    }

    /// An earlier INK6 reader skips a speed-only hold between sweeps.
    /// Filter exactly the stroke inputs, since identical raw positions can
    /// still advance the stabilizer, and a real up bypasses that filter.
    pub fn requires_speed_tiles(&self, tool: Tool, points: &[InkPoint], up: Option<InkPoint>) -> bool {
        if self.classic() || !self.controls.size.iter().any(|d| {
            d.source == crate::InputSource::Speed && d.minimum < 1.
        }) || !self.continuous(tool) {
            return false;
        }
        let mut motion = Motion::default();
        let mut prior = None;
        let mut speed = 0.;
        for (i, &raw) in points.iter().chain(up.iter()).enumerate() {
            let Some(raw) = raw.checked() else { continue; };
            let point = if i == points.len() {
                Motion::sensors(self, raw)
            } else {
                if motion.duplicate(self, raw) { continue; }
                motion.filter(self, tool, prior, raw)
            };
            let Some(start) = prior.replace(point) else { continue; };
            if start == point && i == points.len() { continue; }
            let length = (point.x as f64 - start.x as f64).hypot(point.y as f64 - start.y as f64);
            let elapsed = point.time_us.saturating_sub(start.time_us) as f64 * 0.001;
            let next = self.segment_speed(speed, start.time_us, elapsed, length);
            if length == 0. && point.pressure == start.pressure
                && point.tilt_x == start.tilt_x && point.tilt_y == start.tilt_y
                && self.speed_changes_width(speed, next)
            {
                return true;
            }
            speed = next;
        }
        false
    }

    // Keep the opening correction identical in the ink and display walkers.
    // Scatter and paper can follow the path even with a fixed tip angle.
    fn orients_on_move(&self)->bool {
        ((!self.classic() && self.follow_direction) || self.follow_initial
            || self.controls.force_direction || self.rotation!=0.)
            && !self.follow_azimuth && self.fixed_angle.is_none()
            || !self.scatter_both && (self.scatter>0. || !self.dynamics.tilt_scatter.0.is_empty())
            || self.second().is_some_and(|(_,s)|s.follow || (!s.both && s.scatter>0.))
            || self.controls.paper_motion.is_some_and(|m|
                m.mapping!=crate::PaperMapping::Fixed && self.moving_paper())
    }

    /// Older INK6 receivers leave a held profile at its provisional
    /// full-length value. Check just the affected measured trajectories.
    /// A return to the down coordinate is not sufficient to call it a tap.
    pub fn requires_tap_tiles(&self, tool: Tool, points:&[InkPoint], up:Option<InkPoint>) -> bool {
        let (Some(&first),Some(up))=(points.first(),up) else { return false; };
        if tool == Tool::Smudge || !self.needs_length() { return false; }
        let distance = |a:InkPoint,b:InkPoint| {
            (b.x as f64 - a.x as f64).hypot(b.y as f64 - a.y as f64)
        };
        if distance(first,up) >= PROFILE_MIN_DISTANCE { return false; }
        let mut motion=Motion::default();
        let mut prior=motion.filter(self,tool,None,first);
        let mut length=0.;
        for &p in &points[1..] {
            if motion.duplicate(self,p) { continue; }
            let next=motion.filter(self,tool,Some(prior),p);
            length+=distance(prior,next);
            if length>=PROFILE_MIN_DISTANCE { return false; }
            prior=next;
        }
        length+=distance(prior,up);
        length == 0. || (!self.classic() && length<PROFILE_MIN_DISTANCE)
    }
}

/// Incremental geometry-only front end for GPU preview. It never reads a
/// surface, rasterizes, decodes a tip, or retains a list of points. Wet
/// pigment, symmetry and final-length effects are resolved by the authoritative pen.
pub struct PreviewSampler {
    brush: Brush,
    tool: Tool,
    color: Color,
    seed: u64,
    size: [u32; 2],
    motion: Motion,
    cursor: Cursor,
    pull: Option<Pull>,
}

impl PreviewSampler {
    /// Continuous circles are invariant under this correction. An individual
    /// eraser stamp can instead expose an entirely different part of a layer.
    pub fn needs_opening_direction(&self)->bool {
        self.tool==Tool::Eraser && !self.brush.continuous(self.tool)
            && self.brush.orients_on_move()
    }

    /// Call before appending the input or sealing a directional eraser.
    /// Supply only its complete opening group. Some(true) means the group
    /// now has its final orientation, Some(false) requests another sample.
    /// None means the overlay must yield to the real surface. Never replay
    /// an unbounded stationary spray history on the input thread.
    pub fn orient_opening(
        &mut self, first:InkPoint, raw:InkPoint, release:bool, out:&mut Vec<Dab>,
    )->Option<bool> {
        let at=self.cursor.point?;
        let Some(raw)=raw.checked() else {return Some(false);};
        let filtered=if release {
            Motion::sensors(&self.brush,raw)
        } else {
            if self.motion.duplicate(&self.brush,raw) {return Some(false);}
            // The normal push advances the actual filter exactly once.
            let mut copy=self.motion;
            copy.filter(&self.brush,self.tool,Some(at),raw)
        };
        let dx=filtered.x-at.x;
        let dy=filtered.y-at.y;
        if dx.hypot(dy)<=0.001 {return Some(false);}
        let first=Motion::sensors(&self.brush,first.checked()?);
        if !self.needs_opening_direction() || self.brush.independent_dual()
            || self.cursor.break_before || self.cursor.distance!=0. || self.cursor.initial.is_some()
            || self.brush.airbrush_hz>0. && first.time_us!=at.time_us
            || release && self.brush.needs_length() || out.len()>self.brush.count as usize {
            return None;
        }
        // The opening is one group (at most twelve marks). Any intervening
        // stationary sensor reports changed neither spacing nor randomness.
        // Keep their final pressure, pose and timestamp as the next origin.
        let angle=dy.atan2(dx);
        self.cursor=Cursor {
            streams:Streams::new(self.seed),angle,initial:Some(angle),..Default::default()
        };
        out.clear();
        preview(&self.brush,self.tool,self.color,self.seed,self.size,&mut self.cursor,out)
            .trace(first);
        self.cursor.point=Some(at);
        Some(true)
    }

    /// Same pen-up discontinuity as Stroke::start_segment.
    pub fn start_segment(&mut self){
        if self.cursor.point.is_none(){return;}
        self.motion=Motion::default();
        self.cursor.lift(&mut self.pull);
    }

    pub fn new(brush: Brush, tool: Tool, color: Color, seed: u64, size: [u32; 2]) -> Self {
        let brush = brush.normalized().at_contact(tool, true);
        Self {
            pull: Pull::for_tool(&brush, tool),
            brush,
            tool,
            color,
            seed,
            size,
            motion: Motion::default(),
            cursor: Cursor {
                streams: Streams::new(seed),
                ..Cursor::default()
            },
        }
    }

    pub fn push_into(&mut self, point: InkPoint, out: &mut Vec<Dab>) {
        self.receive(point, out, || true);
    }

    fn receive(&mut self, point: InkPoint, out: &mut Vec<Dab>, permit:impl FnMut()->bool) -> bool {
        if self.brush.path_geometry(self.tool) {
            return true;
        }
        let Some(point) = point.checked() else { return true };
        if self.motion.duplicate(&self.brush, point) {
            return true;
        }
        let filtered = self
            .motion
            .filter(&self.brush, self.tool, self.cursor.point, point);
        let first = out.len();
        let before = self.cursor.point;
        let distance = self.cursor.distance;
        if !preview(
            &self.brush,
            self.tool,
            self.color,
            self.seed,
            self.size,
            &mut self.cursor,
            out,
        ).trace_preview(filtered, self.pull.is_none(), permit) {
            return false;
        }
        if let Some(pull) = &mut self.pull {
            pull.schedule(&self.brush, before, filtered, distance, out, first);
        }
        true
    }

    pub fn predict(&self, horizon_us: u64) -> Option<InkPoint> {
        if self.brush.path_geometry(self.tool) {
            return None;
        }
        self.motion.predict(&self.brush, horizon_us)
    }

    /// A preview can compensate for short delivery delays on a steady line.
    /// Never change the sampling clock or the actual stroke to do this.
    pub fn steady_motion(&self) -> bool {
        self.motion.steady()
    }

    /// Write speculative impressions to a separate transient buffer. Neither
    /// sequence selection nor the real input filter advances.
    pub fn predict_into(&self, horizon_us: u64, out: &mut Vec<Dab>) {
        let Some(point) = self.predict(horizon_us) else {
            return;
        };
        let mut cursor = self.cursor;
        let mut motion = self.motion;
        let filtered = motion.filter(&self.brush, self.tool, cursor.point, point);
        let first = out.len();
        let mut walker = preview(
            &self.brush,
            self.tool,
            self.color,
            self.seed,
            self.size,
            &mut cursor,
            out,
        );
        walker.trace_preview(filtered, self.pull.is_none(), || true);
        if let Some(mut pull) = self.pull {
            drop(walker);
            pull.schedule(&self.brush, self.cursor.point, filtered, self.cursor.distance, out, first);
        } else {
            walker.cap(filtered);
        }
    }

    /// The geometry-only counterpart of Stroke::finish_at.
    pub fn finish_at_into(self, raw: InkPoint, out: &mut Vec<Dab>) {
        let _ = self.finish_sample_into(raw, out);
    }

    /// Return the accepted release as well as appending any remaining
    /// impressions. This also observes lifts shorter than the next spacing.
    pub fn finish_sample_into(mut self, raw: InkPoint, out: &mut Vec<Dab>) -> Option<InkPoint> {
        self.cursor.point?;
        let up = raw.checked();
        if let Some(point) = up {
            self.motion.latest = Some(Motion::sensors(&self.brush, point));
        }
        self.seal(out, up.is_none(), || true)
    }

    /// Append the remaining end of the live trace. Do not send these dabs
    /// back as input, and drop the overlay when the real tiles are confirmed.
    pub fn finish_into(self, out: &mut Vec<Dab>) {
        let _ = self.seal(out, true, || true);
    }

    fn seal(mut self, out: &mut Vec<Dab>, synthetic: bool, permit:impl FnMut()->bool) -> Option<InkPoint> {
        let end = self.motion.latest?;
        if let Some(pull) = &mut self.pull {
            pull.releasing();
        }
        let first = out.len();
        let before = self.cursor.point;
        let distance = self.cursor.distance;
        let mut walker = preview(
            &self.brush,
            self.tool,
            self.color,
            self.seed,
            self.size,
            &mut self.cursor,
            out,
        );
        if walker.cursor.point != Some(end) &&
            !walker.trace_preview(end, self.pull.is_none(), permit) {
            return None;
        }
        if self.pull.is_none() && (synthetic || self.tool == Tool::Smudge) {
            walker.cap(end);
        }
        drop(walker);
        if let Some(pull) = &mut self.pull {
            pull.schedule(&self.brush, before, end, distance, out, first);
            finish_pull(&self.brush, self.color, self.seed, self.size, &mut self.cursor, pull, out);
        }
        self.cursor.point
    }
}

// The last unspent motion of a classic soft disc consumes one more mask.
// Both the document and feedback use the pressure at the last actual move,
// even if the up reports only zero pressure at that same coordinate.
fn finish_pull(
    brush: &Brush,
    color: Color,
    seed: u64,
    size: [u32; 2],
    cursor: &mut Cursor,
    pull: &mut Pull,
    out: &mut Vec<Dab>,
) {
    let Some((point, pickup)) = pull.take_tail(brush) else { return; };
    let first = out.len();
    let distance = cursor.distance;
    preview(brush, Tool::Smudge, color, seed, size, cursor, out).stamp(point, distance, false);
    if let Some(dab) = out.get_mut(first) {
        dab.pickup = Some(pickup);
    }
}

fn preview<'a>(
    brush: &'a Brush,
    tool: Tool,
    color: Color,
    seed: u64,
    size: [u32; 2],
    cursor: &'a mut Cursor,
    out: &'a mut Vec<Dab>,
) -> Walker<'a, impl FnMut(Mark, Option<Dab>, &mut Liquid, [f32; 2]) + 'a> {
    Walker {
        brush,
        tool,
        color,
        seed,
        size,
        cursor,
        emit: move |mark: Mark, _: Option<Dab>, _: &mut Liquid, _: [f32; 2]| {
            if !mark.secondary() { out.push(mark.dab); }
        },
    }
}

/// The canonical renderer and the display-only sampler share one walker.
/// Spacing, dynamics, scattering and orientation cannot drift between them.
struct Walker<'a, F> {
    brush: &'a Brush,
    tool: Tool,
    color: Color,
    seed: u64,
    size: [u32; 2],
    cursor: &'a mut Cursor,
    emit: F,
}

impl<F: FnMut(Mark, Option<Dab>, &mut Liquid, [f32; 2])> Walker<'_, F> {
    fn trace_preview(&mut self, point: InkPoint, general: bool, mut permit:impl FnMut()->bool) -> bool {
        if self.tool == Tool::Smudge && general && let Some(start) = self.cursor.point {
            for pickup in crate::pull::pickups(start, point, self.brush.size) {
                if !self.trace_while(pickup,&mut permit) { return false; }
            }
            true
        } else {
            self.trace_while(point,&mut permit)
        }
    }

    fn cap(&mut self, point: InkPoint) {
        let needs_cap =
            self.tool == Tool::Smudge || (self.brush.scatter == 0.0 && self.brush.spacing <= 1.0);
        if needs_cap && self.cursor.last_center != Some([point.x, point.y]) {
            self.stamp(point, self.cursor.distance, false);
        }
        if let Some((_, second)) = self.brush.second()
            && (self.tool == Tool::Smudge || (second.scatter == 0. && second.spacing <= 1.))
            && self.cursor.last_second != Some([point.x, point.y])
        {
            self.stamp_second(point, self.cursor.distance);
        }
    }

    fn trace(&mut self, point: InkPoint) {
        // The worker always processes every contact. The zero-sized
        // predicate specializes away on that path.
        self.trace_while(point, &mut || true);
    }

    fn trace_while(&mut self, point: InkPoint, permit:&mut impl FnMut()->bool) -> bool {
        let Some(start) = self.cursor.point.replace(point) else {
            if !self.cursor.break_before||self.brush.continuous(self.tool)||self.tool==Tool::Smudge{
                if !permit() { return false; }
                let at=self.cursor.distance;
                self.cursor.next=at+self.stamp(point,at,false);
                if self.brush.independent_dual() {
                    self.cursor.second = at + self.stamp_second(point, at);
                }
            }
            if self.brush.airbrush_hz > 0.0 {
                self.cursor.spray_in = 1000.0 / self.brush.airbrush_hz as f64;
            }
            return true;
        };
        let dx = point.x as f64 - start.x as f64;
        let dy = point.y as f64 - start.y as f64;
        let length = dx.hypot(dy);
        let classic = self.brush.classic();
        let elapsed = point.time_us.saturating_sub(start.time_us) as f64 * 0.001;
        let dt = elapsed.min(500.);
        let previous_speed = self.cursor.speed;
        self.cursor.speed = self.brush.segment_speed(previous_speed, start.time_us, elapsed, length);
        let origin = self.cursor.distance;
        let end = origin + length;
        if length > if classic { 0.01 } else { 0.001 } {
            self.cursor.angle = dy.atan2(dx) as f32;
            self.cursor.initial.get_or_insert(self.cursor.angle);
        }
        if self.brush.continuous(self.tool) {
            if length > 0.0 || point.pressure != start.pressure
                || (!self.brush.controls.size.is_empty() && (point.tilt_x != start.tilt_x
                    || point.tilt_y != start.tilt_y
                    || self.brush.speed_changes_width(previous_speed, self.cursor.speed)))
            {
                let b = self.brush;
                let nonlinear = b.taper_start > 0.0
                    || b.taper_end > 0.0
                    || b.pressure_curve != 1.0
                    || b.pressure_low > 0.0
                    || b.pressure_high < 1.0
                    || !b.dynamics.size.0.is_empty()
                    || !b.controls.size.is_empty()
                    || !b.dynamics.velocity_size.0.is_empty()
                    || !b.dynamics.stroke_size.0.is_empty();
                let steps = if nonlinear && !classic {
                    ((length / (b.size as f64 * 0.4).max(2.0)).ceil() as usize).clamp(1, 2048)
                } else {
                    1
                };
                for i in 1..=steps {
                    if !permit() { return false; }
                    let t = i as f64 / steps as f64;
                    self.stamp(start.between(point, t), origin + length * t, false);
                }
            }
            self.cursor.distance = end;
            return true;
        }
        if length > 0.0 {
            let mut next = self.cursor.next;
            let mut second = self.cursor.second;
            let mut limit = end;
            let [w, h] = self.size;
            // A malformed out-of-window jump must not generate millions of
            // invisible marks. Padding includes scatter and tilt projection.
            if length > w as f64 + h as f64 + self.brush.size as f64 + 4.0 {
                let mut pad =
                    self.brush.size as f64 * (self.brush.scatter as f64 + 1.75) * 2.35 + 3.0;
                if let Some((tip, stroke)) = self.brush.second() {
                    let diameter = (self.brush.size * tip.scale).clamp(0.35, 4100.);
                    let offsets = self.brush.size * (tip.offset_x.abs() + tip.offset_y.abs());
                    pad = pad.max(f64::from(diameter * (stroke.scatter + 1.5) + offsets) + 3.);
                }
                if self.brush.symmetry!=crate::Symmetry::None &&
                    (self.brush.symmetry_center.is_some()||self.brush.symmetry_angle!=0.) {
                    // A shifted pivot can bring an off-page endpoint back
                    // onto the sheet. All pivots are clamped to the sheet.
                    pad+=(w as f64).hypot(h as f64);
                }else if matches!(self.brush.symmetry.base(), crate::Symmetry::Radial(_)) {
                    // A source outside a narrow canvas can rotate into it.
                    // Clip to a box enclosing the full circumscribed circle.
                    pad += 0.5 * ((w as f64).hypot(h as f64) - w.min(h) as f64);
                }
                for (pos, dir, size) in [(start.x, dx, w), (start.y, dy, h)] {
                    if dir == 0.0 {
                        if (pos as f64) < -pad || pos as f64 > size as f64 + pad {
                            limit = origin - 1.0;
                        }
                        continue;
                    }
                    let a = (-pad - pos as f64) / dir * length;
                    let b = (size as f64 + pad - pos as f64) / dir * length;
                    next = next.max(origin + a.min(b));
                    second = second.max(origin + a.min(b));
                    limit = limit.min(origin + a.max(b));
                }
            }
            while next <= limit {
                if !permit() { return false; }
                let t = ((next - origin) / length).clamp(0.0, 1.0);
                let mut contact = start.between(point, t);
                if classic {
                    // The older head sees a single reported tilt for every
                    // intermediate contact. Pressure remains interpolated.
                    contact.tilt_x = point.tilt_x;
                    contact.tilt_y = point.tilt_y;
                    contact.azimuth = point.azimuth;
                }
                let pitch = self.stamp(contact, next, false);
                next += pitch;
            }
            self.cursor.next = if limit == end { next } else { end + 0.42 };
            if self.brush.independent_dual() {
                while second <= limit {
                    if !permit() { return false; }
                    let t = ((second - origin) / length).clamp(0., 1.);
                    second += self.stamp_second(start.between(point, t), second);
                }
                self.cursor.second = if limit == end { second } else { end + 0.42 };
            }
        }
        // A stationary pressure update changes the next interpolation, but
        // advances neither spacing nor the random stream. A timed airbrush
        // and the variable-radius continuous envelope are separate cases.
        if self.brush.airbrush_hz > 0.0 && dt > 0.0 {
            let period = 1000.0 / self.brush.airbrush_hz as f64;
            while self.cursor.spray_in <= dt + 1e-6 {
                if !permit() { return false; }
                let t = (self.cursor.spray_in / dt).clamp(0.0, 1.0);
                self.stamp(start.between(point, t), origin + length * t, true);
                if self.brush.independent_dual() {
                    self.stamp_second(start.between(point, t), origin + length * t);
                }
                self.cursor.spray_in += period;
            }
            self.cursor.spray_in -= dt;
        }
        self.cursor.distance = end;
        true
    }

    fn stamp_second(&mut self, point: InkPoint, distance: f64) -> f64 {
        self.cursor.last_second = Some([point.x, point.y]);
        let signals = Signals {
            point, continuous: false, distance, total: self.cursor.total, speed: self.cursor.speed,
            direction: self.cursor.angle, initial: self.cursor.initial, spray: false,
        };
        let emit = &mut self.emit;
        let liquid = &mut self.cursor.liquid;
        self.brush.secondary_marks(signals, self.seed, &mut self.cursor.streams, |m| {
            emit(m, None, liquid, [0.; 2]);
        })
    }

    fn stamp(&mut self, point: InkPoint, distance: f64, spray: bool) -> f64 {
        let brush = self.brush;
        let signals = Signals {
            point,
            continuous: !brush.controls.size.is_empty() && brush.continuous(self.tool),
            distance,
            total: self.cursor.total,
            speed: self.cursor.speed,
            direction: self.cursor.angle,
            initial: self.cursor.initial,
            spray,
        };
        let frame = brush.frame(signals, self.seed, &mut self.cursor.streams);
        self.cursor.last_center = Some([point.x, point.y]);
        let wash = self.tool == Tool::Brush && brush.classic_wash();
        let local_wash = self.tool == Tool::Brush && brush.contact_wash();
        // Pass the interpolated sensor pose to this contact only. It need
        // not inflate the retained preview history or the wire format.
        let tilt = [point.tilt_x, point.tilt_y];
        for copy in 0..frame.count {
            let mut mark = frame.mark(brush, self.seed, &mut self.cursor.streams, self.color);
            if self.tool == Tool::Brush {
                if wash {
                    mark.dab.pickup = Some(crate::Pickup {
                        source: [point.x, point.y],
                        count: copy,
                    });
                }
                mark.dab.flow *= brush.pigment_load;
                mark.dab.opacity = brush.opacity * mark.dab.flow;
            }
            mark.dab.break_before=self.cursor.break_before;
            let prior = self.cursor.last_dab.replace(mark.dab);
            if mark.dab.opacity > 0.0 {
                self.cursor.break_before=false;
                (self.emit)(mark, prior, &mut self.cursor.liquid, tilt);
            } else if local_wash || (wash && copy == 0) {
                // A transparent contact still advances pigment. Classic
                // groups read once, advanced wash reads each local sample.
                (self.emit)(mark, prior, &mut self.cursor.liquid, tilt);
            }
        }
        frame.pitch(brush, &mut self.cursor.streams)
    }
}
