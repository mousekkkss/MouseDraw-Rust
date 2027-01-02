use crate::color::{erase, mul, over, over_span, paint_mask, unit};
use crate::head::Head;
use crate::liquid::Originals;
use crate::symmetry::Projection;
use crate::{Brush, Color, Dab, Surface, Tool};
use std::collections::HashMap;

mod pull;
mod bands;
use bands::Pages;
mod round;
mod packet;
mod coated;
mod bitmap_multiply;
#[cfg(feature = "heap-trace")]
mod bitmap_trace;
#[cfg(test)]
mod bitmap_probe;
pub use coated::MultiplyMask;
mod published;
mod pigment;
use pigment::Pigment;
pub use published::CoatBlock;
use published::Peaks;
mod dual;
mod solid;
mod coverage;

/// A partially opaque stroke composites against the untouched pixel. A hard
/// opaque contour needs extra pages only for pixels on its antialiased edge.
const SIDE: usize = crate::wet::SIDE;

#[derive(Clone, Copy, Default)]
pub(crate) struct Deposit {
    pub(crate) original: Color,
    pub(crate) paint: Color,
}

/// Allocate a second word plane only for brushes whose individual contacts
/// can raise the opacity ceiling. A constant-opacity pen pays no per-pixel
/// cost for this channel.
#[derive(Clone)]
struct Page {
    data: Box<[Deposit]>,
    frozen: Option<published::Stored>,
    pigment: Pigment,
    mono: Option<Mono>,
    peaks: Option<Peaks>,
}

#[cfg(test)]
thread_local! {
    static DENY_PAGE_GROWTH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

// A dry foreground-colour contact only changes coverage. Preserve its
// exact A16 union and the (optional) separate pressure peak. The first
// second colour expands just this 32x32 page before doing the blend.
#[derive(Clone)]
struct Mono {
    tint: Color,
    alpha: Box<[u16]>,
}

impl Mono {
    #[inline]
    fn color(&self, i: usize) -> Color {
        let a = self.alpha[i];
        if a == 0 { return [0; 4]; }
        let [r, g, b, _] = self.tint;
        [r, g, b, a]
    }
}

impl Page {
    // A taper checkpoint is an optional shortcut. Failure here must
    // fall back to the unabridged input log, not fail the stroke itself.
    fn snapshot(&self) -> Option<Self> {
        fn copy<T: Copy>(src: &[T]) -> Option<Box<[T]>> {
            let mut buf = Vec::new();
            buf.try_reserve_exact(src.len()).ok()?;
            buf.extend_from_slice(src);
            Some(buf.into_boxed_slice())
        }
        Some(Self {
            data: copy(&self.data)?,
            frozen: self.frozen.clone(),
            pigment: copy(&self.pigment)?.into(),
            mono: match &self.mono {
                Some(v) => Some(Mono { tint: v.tint, alpha: copy(&v.alpha)? }),
                None => None,
            },
            peaks: match &self.peaks {
                Some(Peaks::Owned(v)) => Some(Peaks::Owned(copy(&v[..])?.try_into().ok()?)),
                Some(Peaks::Shared(v)) => Some(Peaks::Shared(v.clone())),
                None => None,
            },
        })
    }

    #[cfg(test)]
    fn new(dynamic: bool) -> Self {
        Self::for_layer(dynamic, false, None)
    }

    #[cfg(test)]
    fn for_layer(dynamic: bool, shared: bool, ink: Option<Color>) -> Self {
        Self::allocate(dynamic, shared, ink, &crate::StrokeMemory::default()).unwrap()
    }

    fn allocate(dynamic: bool, shared: bool, ink: Option<Color>, mem: &crate::StrokeMemory) -> Option<Self> {
        let n = SIDE * SIDE;
        let mono = match ink.filter(|_| shared) {
            Some(tint) => Some(Mono { tint, alpha: mem.words(0, n)? }),
            None => None,
        };
        Some(Self {
            frozen: None,
            data: if shared { Box::default() } else { mem.words(Deposit::default(), n)? },
            pigment: if shared && mono.is_none() {
                Pigment::blank(mem)?
            } else { Pigment::default() },
            mono,
            peaks: if dynamic { Some(Peaks::Owned(mem.words(0, n)?.try_into().ok()?)) } else { None },
        })
    }

    // A full table can grow inside entry() even for a hit. Pay for a
    // separate lookup only at that boundary. Both real and deferred ink
    // use this gate, before allocating any new pigment or stamp handle.
    #[inline]
    #[cfg_attr(feature = "heap-trace", track_caller)]
    fn slot<'a>(pages: &'a mut Pages, key: Key, mem: &crate::StrokeMemory,
                new: impl FnOnce() -> Option<Self>) -> Option<&'a mut Self> {
        use std::collections::hash_map::Entry;
        let pages = pages.bucket_mut(key);
        if pages.len() == pages.capacity() {
            if mem.refused() { return None; }
            if !pages.is_empty() && pages.contains_key(&key) {
                return pages.get_mut(&key);
            }
            #[cfg(test)]
            if DENY_PAGE_GROWTH.replace(false) {
                mem.refuse();
                return None;
            }
            if !mem.room(pages) {
                #[cfg(feature = "heap-trace")]
                {
                    use std::io::Write;
                    let _ = writeln!(std::io::stderr().lock(),
                        "lean_step page_room len={} capacity={} present={}",
                        pages.len(), pages.capacity(), pages.contains_key(&key));
                }
                return None;
            }
            // Untracked, standalone surfaces retain the standard HashMap
            // allocation policy. Tracked writers already reserved the slot.
            if pages.len() == pages.capacity() { pages.reserve(1); }
        }
        match pages.entry(key) {
            Entry::Occupied(slot) => Some(slot.into_mut()),
            Entry::Vacant(slot) => Some(slot.insert(new()?)),
        }
    }

    #[inline]
    fn prepare<'a>(pages: &'a mut Pages, key: Key,
        mem: &crate::StrokeMemory, dynamic: bool, shared: bool, ink: Option<Color>) -> Option<&'a mut Self>
    {
        let page = Self::slot(pages, key, mem, || Self::allocate(dynamic, shared, ink, mem))?;
        if page.frozen.is_some() { page.thaw(mem)?; }
        Some(page)
    }

    #[cold]
    fn expand_pigment(&mut self, mem: &crate::StrokeMemory) -> bool {
        if let Some(mono) = &self.mono {
            let Some(mut data) = Pigment::blank(mem) else { return false; };
            for (i, color) in data.iter_mut().enumerate() { *color = mono.color(i); }
            self.pigment = data;
            self.mono = None;
        }
        true
    }

    // Reconstruct only the current register value. The old pixel comes
    // from the editor's immutable snapshot, never the last painted row.
    #[inline]
    fn deposit<R: Default>(&mut self, mem: &crate::StrokeMemory, index: usize, original: Option<&[Color]>, i: usize, ink: Color,
                  update: impl FnOnce(&mut Deposit) -> R) -> R {
        if let Some(row) = original {
            if let Some(mono) = &mut self.mono {
                if mono.tint[..3] == ink[..3] {
                    let mut d = Deposit { original: row[i], paint: mono.color(index) };
                    let result = update(&mut d);
                    debug_assert!(d.paint[3] == 0 || d.paint[..3] == ink[..3]);
                    mono.alpha[index] = d.paint[3];
                    return result;
                }
                if !self.expand_pigment(mem) { return R::default(); }
            }
            let mut d = Deposit { original: row[i], paint: self.pigment[index] };
            let result = update(&mut d);
            self.pigment[index] = d.paint;
            result
        } else {
            update(&mut self.data[index])
        }
    }

    fn bytes(&self) -> usize {
        std::mem::size_of_val(&self.data[..])
            + self.frozen.as_ref().map_or(0, published::Stored::bytes)
            + std::mem::size_of_val(&self.pigment[..])
            + self.mono.as_ref().map_or(0, |m| std::mem::size_of_val(&m.alpha[..]))
            + self.peaks.as_ref().map_or(0, Peaks::bytes)
    }
}
#[test]
fn tail_snapshot_retains_all_exact_planes_and_rejects_partial_epochs() {
    let mut raster = Raster::default();
    raster.checkpoint();
    for (x, shared, tint) in [(0, false, None), (1, true, None), (2, true, Some([1, 4, 9, 17]))] {
        let mut src = Page::for_layer(true, shared, tint);
        src.peaks.as_mut().unwrap().raise(&raster.memory, 3, 4711).unwrap();
        if let Some(m) = &mut src.mono { m.alpha[3] = 23; }
        if !src.data.is_empty() { src.data[3].original = [7; 4]; }
        if !src.pigment.is_empty() { src.pigment[3] = [13; 4]; }
        raster.pages.insert((x, 2), src);
        let tail = raster.epochs.last_mut().unwrap();
        tail.save_coverage(&raster.pages, (x, 2));
        raster.pages.remove(&(x, 2));
        tail.save_coverage(&raster.pages, (x, 2));
        let old = tail.pages[&(x, 2)].as_ref().unwrap();
        assert_eq!(old.peaks.as_ref().unwrap()[3], 4711);
        match x {
            0 => assert_eq!(old.data[3].original, [7; 4]),
            1 => assert_eq!(old.pigment[3], [13; 4]),
            _ => assert_eq!(old.mono.as_ref().unwrap().color(3), [1, 4, 9, 23]),
        }
    }
    assert!(raster.has_checkpoints());
    raster.epochs[0].copied = Epoch::LIMIT;
    assert!(!raster.has_checkpoints());
}

#[test]
fn tinted_page_expands_on_the_first_real_color_change() {
    let red = [63535, 213, 33, 4251];
    let blue = [512, 123, 62778, 64005];
    let mut page = Page::for_layer(true, true, Some(red));
    let mut plain = Page::new(true);
    let row = [[4214, 46113, 517, 0], [65535, 65535, 22145, 61241]];
    assert_eq!(page.bytes(), 4 * SIDE * SIDE);
    for (i, tint, amount) in [(1, red, 4411), (0, red, 1), (0, red, 189),
                              (0, blue, 31577), (1, red, 8135), (1, blue, 100)] {
        let expected = plain.deposit(&crate::StrokeMemory::default(), i, None, i, tint, |d| d.add(row[i], tint, amount));
        let got = page.deposit(&crate::StrokeMemory::default(), i, Some(&row), i, tint, |d| d.add(row[i], tint, amount));
        assert_eq!(got, expected);
    }
    assert!(page.mono.is_none());
    assert_eq!(page.bytes(), 10 * SIDE * SIDE);
}

type Key = (u32, u32);

/// A continuous line uses the maximum coverage of its segments. For a
/// constant-color hard round tip, its fully covered interior cannot change
/// again during this stroke. Retain the last disc only, without an image.
#[derive(Clone, Copy)]
struct Settled {
    x: f32,
    y: f32,
    radius_sq: f32,
}

impl Settled {
    fn new(tip: Dab, prior: Option<Dab>) -> Option<Self> {
        // Avoid assumptions about cancellation on extreme out-of-window
        // projections. A two-pixel guard also excludes the whole AA fringe.
        let bounded = |p: Dab| p.x.abs() <= 65536. && p.y.abs() <= 65536. && p.radius >= 0.5;
        if tip.radius < 12.0
            || tip.hardness != 1.0
            || !bounded(tip)
            || prior.is_some_and(|p| !bounded(p))
        {
            return None;
        }
        Some(Self {
            x: tip.x,
            y: tip.y,
            radius_sq: (tip.radius - 2.0).powi(2),
        })
    }

    fn covered(&self, y: u32) -> Option<(u32, u32)> {
        let d = self.radius_sq - (y as f32 + 0.5 - self.y).powi(2);
        if d <= 0.0 {
            return None;
        }
        let dx = d.sqrt();
        let first = (self.x - dx).ceil() as u32;
        let end = (self.x + dx).floor() as u32;
        (first < end).then_some((first, end))
    }
}

/// Only rows and per-stroke coverage pages that change after this checkpoint
/// need undo data. Earlier pages stay owned by the editor's transaction.
#[derive(Default)]
struct Epoch {
    rows: Originals,
    pages: HashMap<Key, Option<Page>>,
    copied: usize,
}

impl Epoch {
    fn save_coverage(&mut self, pages: &Pages, key: Key) {
        if self.full() { return; }
        if self.pages.len() == self.pages.capacity() && self.pages.try_reserve(1).is_err() {
            self.copied = Self::LIMIT;
            return;
        }
        if let std::collections::hash_map::Entry::Vacant(slot) = self.pages.entry(key) {
            let prior = if let Some(page) = pages.get(&key) {
                self.copied += page.bytes();
                if self.copied >= Self::LIMIT { return; }
                let Some(snapshot) = page.snapshot() else {
                    self.copied = Self::LIMIT;
                    return;
                };
                Some(snapshot)
            } else { None };
            slot.insert(prior);
        }
    }

    const LIMIT: usize = 12 * 1024 * 1024;

    fn full(&self) -> bool {
        self.copied + self.pages.len() * 48 + self.rows.estimated_bytes() >= Self::LIMIT
    }
}

impl Deposit {
    /// Connected line segments describe one geometric union. Repeated input
    /// or subdividing a segment must not darken its antialiased edge.
    fn grow(&mut self, pixel: Color, ink: Color, amount: u16) -> Option<(Color, Color)> {
        if amount <= self.paint[3] {
            return None;
        }
        if self.paint[3] == 0 {
            self.original = pixel;
        }
        self.paint = [ink[0], ink[1], ink[2], amount];
        Some((self.original, self.paint))
    }

    fn add(&mut self, pixel: Color, ink: Color, amount: u16) -> (Color, Color) {
        if self.paint[3] == 0 {
            self.original = pixel;
        }
        if self.paint[..3] == ink[..3] {
            self.paint[3] += mul(u16::MAX - self.paint[3], amount);
        } else {
            self.paint = over(self.paint, ink, amount, false);
        }
        (self.original, self.paint)
    }

    // Round only after the new density has been applied to the remaining
    // coverage. Quantizing a weak contact first biases every repetition.
    #[inline]
    pub(crate) fn add_density(&mut self,pixel:Color,ink:Color,density:f64)->(Color,Color) {
        let old=f64::from(self.paint[3]);
        let next=old+(65535.-old)*density;
        if old==0. {
            self.original=pixel;
            self.paint=ink;
        } else if self.paint[..3]!=ink[..3] {
            // Preserve chroma even if the final alpha is a single low bit.
            let gain=65535.*density/next.max(1.);
            for (channel,source) in self.paint[..3].iter_mut().zip(ink) {
                let before=f64::from(*channel);
                *channel=(before+(f64::from(source)-before)*gain+0.5) as u16;
            }
        }
        self.paint[3]=(next+0.5) as u16;
        (self.original,self.paint)
    }
}

#[derive(Default)]
pub(crate) struct Raster {
    // For independent, dry image stamps only. Two workers traverse the
    // identical path but own disjoint checkerboard sets of whole tiles.
    pub partition: Option<(u32, bool)>,
    pub originals: Originals,
    pub capture: bool,
    pub scalar: bool,
    pub(crate) opening_replay: bool,
    // Only set before an eligible first mark. Never reconfigure an
    // existing projection in response to a later platform event.
    pub(crate) budget_opening: bool,
    // A fixed dry material can publish its A16 union and pressure
    // registers as the live projection. No recovered display recipes.
    pub(crate) shared_material: bool,
    // Valid only until another dab mutates the unprojected registers.
    opening_live: Option<std::sync::Arc<coated::Opening>>,
    settled: Option<Settled>,
    other_settled: Vec<Option<Settled>>,
    pages: Pages,
    memory: crate::StrokeMemory,
    coverage: coverage::Coverage,
    epochs: Vec<Epoch>,
    pub abandoned: bool,
    changes: Vec<Color>,
    drag: DragRows,
    dual: Option<Box<dual::Layers>>,
    wet: Option<Box<crate::wet::Pending>>,
    pub defer_edges: bool,
    pull: pull::Rows,
    paper: round::Samples,
    #[cfg(test)]
    pub round_reference: bool,
    #[cfg(test)]
    pub uncached_texture: bool,
    #[cfg(test)]
    pub previous_pull: bool,
}

impl Raster {
    pub(crate) fn release_color_pages(&self) { self.memory.release_color_pages(); }

    pub(crate) fn track_memory(&mut self) -> crate::StrokeMemory {
        self.memory = crate::StrokeMemory::tracked();
        self.coverage.1 = self.memory.clone();
        self.memory.clone()
    }

    pub(crate) fn resolve_wet(
        &mut self, surface: &mut impl Surface, brush: &Brush, tool: Tool, alpha: u16,
    ) {
        if self.defer_edges && self.wet.as_ref().is_none_or(|p| p.can_defer()) { return; }
        if let Some(mut pending) = self.wet.take() {
            pending.resolve(self, surface, brush, tool, alpha);
            self.wet = Some(pending);
        }
    }

    pub fn checkpoint(&mut self) {
        if self.epochs.len() == 2 {
            self.epochs.remove(0);
        }
        self.epochs.push(Epoch::default());
    }

    pub fn has_checkpoints(&self) -> bool {
        // No visible change in the final span can mean that flush was
        // skipped after an unsuccessful coverage snapshot.
        !self.abandoned && !self.epochs.iter().any(Epoch::full)
    }

    pub fn restore_tail(&mut self, index: usize, surface: &mut impl Surface) {
        self.settled = None;
        self.other_settled.clear();
        for mut epoch in self.epochs.drain(index..).rev() {
            epoch.rows.restore(surface);
            for (key, old) in epoch.pages {
                if let Some(page) = old {
                    *self.pages.get_mut(&key).expect("restoring prior pigment") = page;
                } else {
                    self.pages.remove(&key);
                }
            }
        }
        self.epochs.clear();
    }

    pub fn rewind(&mut self, surface: &mut impl Surface) {
        self.clear_dual();
        self.settled = None;
        self.other_settled.clear();
        self.epochs.clear();
        if surface.has_baseline() {
            surface.reset_to_baseline();
        } else {
            self.originals.restore(surface);
        }
        self.pages.clear();
        self.opening_live = None;
        self.coverage.clear();
    }

    #[inline]
    fn flush(&mut self, surface: &mut impl Surface, x: u32, y: u32, first: usize, last: usize) {
        self.flush_row(surface, x, y, first, last, None);
    }

    // Bounded packet paths have their own fixed row. Keep the identical
    // capture, replay and partial-write contract for both storage choices.
    fn flush_row(&mut self, surface: &mut impl Surface, x: u32, y: u32,
                 mut first: usize, last: usize, output: Option<&[Color]>) {
        // A transparent eraser, a selection hole or paint identical
        // to its background must not allocate or dirty a tile.
        if self.capture && first < last {
            self.originals
                .save(surface, x + first as u32, x + last as u32, y);
        }
        if let Some(epoch) = self.epochs.last_mut() {
            if epoch.full() || (first < last &&
                (!epoch.rows.try_save(surface, x + first as u32, x + last as u32, y)
                    || epoch.full()))
            {
                // The input log and the original document still exist.
                // Fall back to a full replay without reducing quality.
                self.epochs.clear();
                self.abandoned = true;
            }
        }
        let row = output.unwrap_or(&self.changes);
        while first < last {
            let len = surface.write_span(x + first as u32, y, &row[first..last]);
            assert!(len > 0 && len <= last - first, "invalid writable surface span");
            first += len;
        }
    }

    #[cfg(test)]
    pub(crate) fn draw(
        &mut self, surface: &mut impl Surface, tool: Tool, brush: &Brush, projection: Projection<'_>,
    ) {
        self.draw_at(surface, tool, brush, projection, [0.; 2]);
    }

    pub(crate) fn draw_at(
        &mut self,
        surface: &mut impl Surface,
        tool: Tool,
        brush: &Brush,
        projection: Projection<'_>,
        tilt: [f32; 2],
    ) {
        if self.memory.refused() { return; }
        self.opening_live = None;
        let Projection {
            mark,
            prior,
            arm,
            index,
            mut overlaps,
            all,
            crop,
        } = projection;
        let dab = mark.dab;
        let flow = dab.flow;
        let mask_paint = surface.mask_paint();
        let deposition = brush.deposition(tool, mask_paint);
        let wet = brush.has_wet_edges(tool);
        let locked = !mask_paint && surface.alpha_lock();
        let custom =
            tool == Tool::Brush && !mask_paint && brush.ink_mode() != crate::PaintMode::default();
        if custom
            && locked
            && matches!(
                brush.paint_mode,
                crate::PaintMode::Clear | crate::PaintMode::Behind
            )
        {
            return;
        }
        if tool == Tool::Eraser && locked {
            return;
        }
        let dynamic = brush.dynamic_ceiling();
        let material=brush.paper_enabled() || brush.fixed_overlay();
        let local_cap = unit(dab.ceiling);
        let cap = match tool {
            Tool::Brush => mul(unit(brush.opacity), dab.color[3]),
            Tool::Eraser => unit(brush.opacity),
            Tool::Smudge if brush.drag == 0. || brush.smudge_gain() == 0. || dab.ceiling == 0. => return,
            Tool::Smudge => u16::MAX,
        };
        if cap == 0 {
            return;
        }
        let [w, h] = surface.size();
        let mut head = Head::new(brush, mark, self.scalar, arm, [w, h]);
        if brush.tilted_paper() { head.tilt_paper(brush, &dab, arm, tilt); }
        let continuous = brush.continuous(tool);
        let fine=brush.contact==crate::Contact::Fine && !continuous && tool!=Tool::Smudge;
        if continuous && let Some(from) = prior {
            head.contour = Some(crate::contour::Contour::new(from, dab));
        }
        let settled = if !self.scalar && continuous {
            let slot = if index == 0 {
                &mut self.settled
            } else {
                if self.other_settled.len() < index {
                    self.other_settled.resize_with(index, || None);
                }
                &mut self.other_settled[index - 1]
            };
            std::mem::replace(slot, Settled::new(dab, prior))
        } else {
            None
        };
        let [mut left, mut top, mut right, mut bottom] = head.bounds(w, h);
        // Coincident centers are rare except for deliberate axis strokes.
        // Unite the orientations without charging the flow a second time.
        let mut variants = Vec::with_capacity(overlaps.count_ones() as usize);
        while overlaps != 0 {
            let i = overlaps.trailing_zeros() as usize;
            overlaps &= overlaps - 1;
            let mut variant = Head::new(brush, mark, self.scalar, all[i], [w, h]);
            if brush.tilted_paper() { variant.tilt_paper(brush, &dab, all[i], tilt); }
            let [l, t, r, b] = variant.bounds(w, h);
            left = left.min(l);
            top = top.min(t);
            right = right.max(r);
            bottom = bottom.max(b);
            variants.push(variant);
        }
        if left >= right || top >= bottom {
            return;
        }
        let mut oval = None;
        if dab.ratio < 1.
            && dab.shape == crate::DabShape::Round
            && !self.scalar
            && variants.is_empty()
            && let Some((bands, [l, t, r, b])) = head.oval()
        {
            left = left.max(l);
            right = right.min(r);
            top = top.max(t);
            bottom = bottom.min(b);
            if left >= right || top >= bottom {
                return;
            }
            oval = Some(bands);
        }
        let independent = brush.independent_dual();
        if independent || tool == Tool::Smudge {
            // Only the dry, persistent A plane can borrow the original
            // document. Transport reads the live surface on every pickup,
            // and wet edges need complete, independently readable cells.
            let share = tool == Tool::Brush && brush.size >= 128. && !self.scalar
                && !wet && !self.capture && self.epochs.is_empty() && !brush.needs_length()
                && !brush.uses_liquid() && surface.immutable_pickup();
            let layers = self.dual.get_or_insert_with(Default::default);
            let plane = layers.plane(if tool == Tool::Smudge { index } else { 0 }, arm);
            let peaks = dynamic || material;
            for y in top..bottom {
                let (x, stop) = crop.map_or((left, right), |(region, pivot)| {
                    region.row(left, right, y, pivot)
                });
                let (x, stop) = oval.as_ref().map_or((x, stop), |r| r.clip(y, x, stop));
                if x < stop {
                    plane.record(surface, x, stop, y, tool, mark, &head, &variants, peaks,
                        material, fine, wet, !independent, share, &self.memory);
                    if self.memory.refused() { return; }
                }
            }
            return;
        }
        // The capped brush needs both its accumulated density and the
        // untouched colour. It cannot use the direct source-over loop.
        let material_round = tool == Tool::Brush && material;
        #[cfg(test)]
        let material_round = material_round && !self.round_reference
            && !crate::tests::measurement::original_material();
        let capped_round = tool == Tool::Brush && (fine || cap != u16::MAX || material_round);
        #[cfg(test)]
        let capped_round = capped_round && !self.round_reference;
        let circle = if self.scalar
            || deposition.is_some()
            || !variants.is_empty()
            || (dynamic && !material_round)
            || (fine && !capped_round)
            || custom
            || mask_paint
            || locked
            || continuous
            || (!capped_round && cap != u16::MAX)
        {
            None
        } else if material_round {
            head.material_circle(flow)
        } else {
            head.circle(flow, capped_round)
        };
        // Widely separated contacts seldom revisit a sample. Huge heads
        // would replace cached rows before the next dab can reuse them.
        let cache = (64.0..=960.0).contains(&brush.size) && brush.spacing <= 0.35;
        #[cfg(test)]
        let cache = cache && !self.uncached_texture;
        let rectangle = if self.scalar || !variants.is_empty() {
            None
        } else {
            oval.or_else(|| head.rectangle())
        };
        let image = tool == Tool::Brush && circle.is_none() && !self.scalar
            && deposition.is_none()
            && !locked && !mask_paint && !wet && !continuous && variants.is_empty()
            && (brush.tip.is_some() || brush.sequence.is_some());
        #[cfg(test)]
        let image = image && !crate::tests::measurement::original_image();
        let image_quads = image && brush.size >= 2048.
            && self.bitmap_quads(brush, &head, &dab, dynamic, top);
        let image_blend = (image && custom).then(|| bitmap_multiply::Custom::new(brush, dab.color));
        #[cfg(feature = "heap-trace")]
        let footprint = bitmap_trace::Trace::new(brush, dab.color, self.partition, None);
        // The same inset disc that permits skipping a confirmed interior
        // on the next dab can fill an opaque, ordinary hard brush in spans
        // now. Leave the fringe and every masked or capped pixel untouched
        // by this shortcut. Checkpoints require their exact capture ranges.
        let ordinary = !self.scalar && continuous && index == 0
            && variants.is_empty() && !locked && !mask_paint && !custom && !dynamic
            && flow == 1. && !self.capture && self.epochs.is_empty()
            && brush.symmetry == crate::Symmetry::None && w <= 1 << 22;
        // Choose the compact union for the whole contact, including tiny
        // starting radii and its lift. A tail checkpoint needs its own
        // restorable coverage pages and stays on the general path.
        let opaque = ordinary && tool == Tool::Brush && cap == u16::MAX;
        let compact = ordinary && (tool == Tool::Brush || cap < u16::MAX)
            && brush.taper_end == 0. && surface.immutable_pickup();
        // A single down, short packet and standalone up must see the
        // very same density as the multi-contact packet kernel.
        let dry = !continuous && tool == Tool::Brush && circle.is_some()
            && surface.immutable_pickup()
            && self.can_batch(brush, dab.color);
        // The choice is stable for the whole stroke. These dry brushes
        // cannot use the fixed-color packet path. The pressure ceiling
        // remains a separate exact word. Independent masks, wet edges,
        // taper checkpoints and reads from a live surface keep full pages.
        let reuse = tool == Tool::Brush && !continuous && brush.size >= 128.
            && (brush.tip.is_some() || custom || dynamic)
            && (dynamic || custom || fine || unit(brush.opacity) != u16::MAX)
            && !self.scalar && !wet && !locked && !mask_paint && brush.dual.is_none()
            && !self.capture && self.epochs.is_empty() && !brush.needs_length()
            && !brush.uses_liquid() && surface.immutable_pickup();
        let solid = if (compact || opaque)
            && prior.is_none_or(|p| p.hardness == 1.) && dab.ratio == 1.
        {
            self.settled
        } else { None };
        let mut current_scan = crate::EMPTY_SCAN;
        let mut prior_scan = crate::EMPTY_SCAN;
        for y in top..bottom {
            let arc = circle.as_ref().map(|c| c.row(y));
            let (mut x, mut stop) = if let Some(row) = &arc {
                row.clip(left, right)
            } else if let Some(rect) = &rectangle {
                rect.clip(y, left, right)
            } else {
                head.contour
                    .as_ref()
                    .map_or((left, right), |line| {
                        if self.scalar || !variants.is_empty() { line.row_span(y, left, right) }
                        else { line.clipped_row(y, left, right) }
                    })
            };
            if let Some((crop,pivot))=crop{
                (x,stop)=crop.row(x,stop,y,pivot);
            }
            if x >= stop {
                continue;
            }
            let stamp = if image { head.image_row(y) } else { None };
            let skip = settled.as_ref().and_then(|disc| disc.covered(y));
            let fill = solid.as_ref().and_then(|disc| disc.covered(y));
            while x < stop {
                let mut right = stop;
                if let Some((edge, odd)) = self.partition {
                    let cell = x / edge;
                    right = right.min((cell + 1).saturating_mul(edge));
                    if (((cell ^ (y / edge)) & 1) != 0) != odd {
                        x = right;
                        continue;
                    }
                }
                if let Some((first, end)) = skip {
                    if x < first {
                        right = right.min(first);
                    } else if x < end {
                        x = end;
                        continue;
                    }
                }
                let pixels = surface.scan(x, y, &mut current_scan);
                // A selection clips the transfer, not the underlying
                // pigment. Otherwise its border would produce a dark rim.
                let mask = if wet { None } else { surface.mask(x, y) };
                let mut n = pixels.len().min((right - x) as usize);
                if let Some(values) = mask {
                    n = n.min(values.len());
                }
                let saved = if reuse || compact || dry {
                    let row = surface.scan_baseline(x, y, &mut prior_scan)
                        .expect("immutable pickup requires a baseline");
                    n = n.min(row.len());
                    assert!(n > 0, "empty brush baseline");
                    Some(row)
                } else { None };
                let original = if reuse { saved } else { None };
                let base = if compact || dry { saved } else { None };
                // Keep all unmasked edges in one store for the entire stroke,
                // even at small radii where there is no interior to fill.
                if opaque && mask.is_none() && (compact || fill.is_some()) {
                    assert!(n > 0, "empty brush interior");
                    let (first, end) = self.solid_row(
                        &head, [x, y], &pixels[..n], dab.color, fill.unwrap_or_default(), base,
                    );
                    self.flush(surface, x, y, first, end);
                    x += n as u32;
                    continue;
                }
                if let Some(base) = base {
                    let span = coverage::Span {
                        x, y, pixels: &pixels[..n], base, mask, ink: dab.color,
                        erase: tool == Tool::Eraser, cap,
                    };
                    let (first, end) = if dry && let Some(paper) = head.texture() {
                        self.textured_coverage(span, arc.as_ref().unwrap(), paper, cache, fine)
                    } else if dry {
                        self.coverage.round(&mut self.changes, span, arc.as_ref().unwrap(), fine)
                    } else {
                        self.coverage.union(&mut self.changes, span, &head, fill)
                    };
                    self.flush(surface, x, y, first, end);
                    x += n as u32;
                    continue;
                }
                if let Some(row) = &stamp && mask.is_none() {
                    // Preserve the exact capture and rollback spans. Ordinary
                    // image stamps may borrow a whole destination tile row
                    // while retaining independent 32-pixel density blocks.
                    let split = self.capture || !self.epochs.is_empty() || wet;
                    #[cfg(test)]
                    let split = split || crate::tests::measurement::split_image_spans();
                    if split && (custom || dynamic || fine || cap != u16::MAX) {
                        n = n.min(SIDE - x as usize % SIDE);
                    }
                    assert!(n > 0, "empty image scanline");
                    let (first, end) = if dynamic {
                        self.image_row::<true>(row, x, y, &pixels[..n], &dab, cap, fine, cache, original,
                            image_blend.as_ref(), image_quads, #[cfg(feature = "heap-trace")] &footprint)
                    } else {
                        self.image_row::<false>(row, x, y, &pixels[..n], &dab, cap, fine, cache, original,
                            image_blend.as_ref(), image_quads, #[cfg(feature = "heap-trace")] &footprint)
                    };
                    self.flush(surface, x, y, first, end);
                    x += n as u32;
                    continue;
                }
                if let Some(row) = &arc
                    && mask.is_none()
                {
                    assert!(n > 0, "empty round scanline");
                    if capped_round {
                        let span = round::Span { row, x, y, pixels: &pixels[..n], ink: dab.color, cap, original };
                        let (first, end) = if material_round {
                            let paper = head.texture().expect("material circle");
                            self.material_row(span, paper, cache, fine, dab.ceiling)
                        } else {
                            self.capped_row(span, head.texture(), cache, fine)
                        };
                        self.flush(surface, x, y, first, end);
                        x += n as u32;
                        continue;
                    }
                    let dest = &mut self.changes;
                    let (first, last) = match tool {
                        Tool::Brush => row.apply(x, &pixels[..n], dest, |old, amount, _| {
                            over_span(old, dab.color, amount)
                        }),
                        Tool::Eraser => {
                            row.apply(x, &pixels[..n], dest, |old, amount, _| erase(old, amount))
                        }
                        Tool::Smudge => unreachable!("smudges have a separate pickup mask"),
                    };
                    self.flush(surface, x, y, first, last);
                    x += n as u32;
                    continue;
                }
                // Non-linear ink must see the original pixel throughout a stroke.
                let capped = custom || dynamic || fine || deposition.is_some()
                    || mask.is_some() || cap != u16::MAX || (mask_paint && continuous);
                if capped || continuous {
                    n = n.min(SIDE - x as usize % SIDE);
                }
                assert!(n > 0, "empty surface span inside the canvas");
                if mask.is_some_and(|values| values[..n].iter().all(|v| *v == 0)) {
                    x += n as u32;
                    continue;
                }
                // At most one page lookup per span. An empty span and a
                // fully opaque interior perform no page lookup at all.
                let mut pending = Some(&mut self.pages);
                let mut page = None;
                let mut first = n;
                let mut last = 0;
                self.changes.clear();
                self.changes.extend_from_slice(&pixels[..n]);
                for i in 0..n {
                    let src = pixels[i];
                    if !wet && (locked || tool == Tool::Eraser) && src[3] == 0 {
                        continue;
                    }
                    if continuous
                        && !capped
                        && tool == Tool::Brush
                        && (locked || src[3] == u16::MAX)
                        && src[..3] == dab.color[..3]
                    {
                        continue;
                    }
                    let px = x as f32 + i as f32 + 0.5;
                    let py = y as f32 + 0.5;
                    let mut coverage = head.coverage(px, py);
                    for other in &variants {
                        coverage = coverage.max(other.coverage(px, py));
                    }
                    let amount = unit(coverage * flow);
                    if amount == 0 && !(fine && dynamic && coverage>0. && flow>0.) {
                        continue;
                    }
                    let mut limit = mask.map_or(cap, |values| mul(cap, values[i]));
                    if limit == 0 {
                        continue;
                    }
                    let ink = if tool == Tool::Brush {
                        if variants.is_empty() {
                            head.source(px, py, dab.color)
                        } else {
                            head.shared_source(&variants, px, py, coverage, dab.color)
                        }
                    } else {
                        dab.color
                    };
                    let mut peak = u16::MAX;
                    let (base, paint) = if capped || (continuous && amount < u16::MAX) {
                        if page.is_none() {
                            let pages = pending.take().expect("uninitialized coverage span");
                            let key = (x / SIDE as u32, y / SIDE as u32);
                            if let Some(epoch) = self.epochs.last_mut() {
                                epoch.save_coverage(pages, key);
                            }
                            page = Page::prepare(pages, key, &self.memory, dynamic, reuse,
                                (ink[..3] == dab.color[..3]).then_some(ink));
                        }
                        let Some(tile) = page.as_deref_mut() else { return; };
                        let index = (y as usize % SIDE) * SIDE + (x as usize % SIDE) + i;
                        if continuous {
                            let Some(pair) = tile.data[index].grow(src, ink, amount) else {
                                continue;
                            };
                            pair
                        } else {
                            let mut raised = false;
                            if let Some(peaks) = &mut tile.peaks {
                                let local_cap=if material {
                                    unit(dab.ceiling*head.shared_limit(&variants,px,py))
                                } else { local_cap };
                                let Some((high, changed)) = peaks.raise(&self.memory, index, local_cap) else {
                                    return;
                                };
                                raised = changed;
                                if deposition.is_some() { peak = high; }
                                else { limit = mul(limit, high); }
                            }
                            // Even a saturated constant-color pixel may
                            // become more opaque if the pen presses harder.
                            let Some(pair) = tile.deposit(&self.memory, index, original, i, ink, |d| {
                                if !self.scalar && !raised && d.paint[3] == u16::MAX
                                    && d.paint[..3] == ink[..3] {
                                    return None;
                                }
                                Some(if fine {
                                    d.add_density(src, ink, f64::from(coverage) * f64::from(flow))
                                } else {
                                    d.add(src, ink, amount)
                                })
                            }) else { continue; };
                            pair
                        }
                    } else {
                        let mut paint = ink;
                        paint[3] = amount;
                        (src, paint)
                    };
                    if wet { continue; }
                    let density = deposition.map_or(paint[3], |effect| {
                        effect.coverage(paint[3], peak, base[3])
                    });
                    let weight = mul(density, limit);
                    let color = match tool {
                        Tool::Brush | Tool::Eraser if mask_paint => {
                            paint_mask(base, paint, weight, tool == Tool::Eraser)
                        }
                        Tool::Brush if custom => {
                            brush.lay_ink(base, paint, weight, locked, x + i as u32, y)
                        }
                        Tool::Brush if weight == u16::MAX && !locked => {
                            [paint[0], paint[1], paint[2], weight]
                        }
                        Tool::Brush if !self.scalar && !locked => over_span(base, paint, weight),
                        Tool::Brush => over(base, paint, weight, locked),
                        Tool::Eraser => erase(base, weight),
                        Tool::Smudge => unreachable!("smudges have a separate pickup mask"),
                    };
                    if color != src {
                        self.changes[i] = color;
                        first = first.min(i);
                        last = i + 1;
                    }
                }
                if wet {
                    if page.is_some() {
                        self.wet.get_or_insert_with(|| crate::wet::Pending::new(&self.memory)).touch(x, y, n);
                    }
                } else {
                    self.flush(surface, x, y, first, last);
                }
                x += n as u32;
            }
        }
    }
}

impl crate::wet::Source for Raster {
    fn contains_ink(&self, key: Key) -> bool {
        match &self.dual {
            Some(layers) => layers.ink(key).is_some(),
            None => self.pages.get(&key).is_some(),
        }
    }

    fn read_ink(&self, key: Key, patch: crate::wet::Patch<'_>,
        brush: &Brush, transfer: crate::deposition::Transfer)
    {
        let (page, mask, tip) = if let Some(layers) = &self.dual {
            let Some((page, mask)) = layers.ink(key) else { return };
            (page, mask, brush.dual.as_ref())
        } else {
            let Some(page) = self.pages.get(&key) else { return };
            // A paired, same-centre dual head is already part of coverage.
            (page, None, None)
        };
        patch.read(|k| {
            let peak = page.peaks.as_ref().map_or(u16::MAX, |v| v[k]);
            let second = mask.map_or(0, |v| v[k]);
            crate::wet::Cell::from(page.data[k], peak, second, tip, transfer)
        });
    }

    fn apply_ink(&mut self, dst: &mut impl Surface, x: u32, y: u32, pixels: &[Color]) {
        self.changes.clear();
        self.changes.extend_from_slice(pixels);
        self.flush(dst, x, y, 0, pixels.len());
    }
}

/// Bilinear weights and the final destination are kept premultiplied until
/// the last rounding. Rounding an intermediate horizontal mix loses low bits.
#[derive(Clone, Copy)]
struct Pick {
    rgb: [f64; 3],
    alpha: f64,
}

impl Pick {
    /// Positive binary64 values round to nearest with ties away from zero.
    /// Explicitly exclude values immediately below 0.5, where adding 0.5
    /// could itself round to 1.0. Keep the three divisions in binary64.
    #[inline]
    fn blend_span(&self, dst: Color, amount: f64) -> Color {
        if amount == 0. {
            return dst;
        }
        let word = |v: f64| if v < 0.5 { 0_u16 } else { (v + 0.5) as u16 };
        let keep = dst[3] as f64 * (1.0 - amount);
        let alpha = self.alpha * amount + keep;
        let a = word(alpha);
        if a == 0 {
            return [dst[0], dst[1], dst[2], 0];
        }
        let channel = |i: usize| word((self.rgb[i] * amount + dst[i] as f64 * keep) / alpha);
        [channel(0), channel(1), channel(2), a]
    }

    #[inline]
    fn blend(&self, dst: Color, amount: f64, locked: bool) -> Color {
        if amount == 0. || (locked && (dst[3] == 0 || self.alpha == 0.0)) {
            return dst;
        }
        let mut out = dst;
        let keep = if locked {
            65535.0 - self.alpha * amount
        } else {
            dst[3] as f64 * (1.0 - amount)
        };
        let alpha = self.alpha * amount + keep;
        if !locked {
            out[3] = alpha.round() as u16;
        }
        if out[3] != 0 {
            for i in 0..3 {
                out[i] = ((self.rgb[i] * amount + dst[i] as f64 * keep) / alpha).round() as u16;
            }
        }
        out
    }
}

/// The blur footprint can reach into a row that a previous scanline of
/// the same dab just modified. Pin the moving read window, at most 16 rows.
/// The next impression deliberately observes the previous one's result.
#[derive(Default)]
struct DragRows {
    #[cfg(test)]
    previous: bool,
    rows: Vec<SourceRow>,
    samples: Vec<Pick>,
    first_sample: usize,
    direct: Option<Bilinear>,
    lower: bool,
    diffusion: f64,
    span: usize,
}

#[derive(Default)]
struct SourceRow {
    y: Option<u32>,
    pixels: Vec<Color>,
}

#[test]
fn binary64_smudge_rounding_matches_the_general_path_around_ties() {
    let dst = [17, 213, 64431, 0];
    for i in [0, 1, 3, 7, 15, 255, 256, 1023, 32767, 65534] {
        let tie = i as f64 + 0.5;
        let rgb = Pick {
            rgb: [tie.next_down(), tie, tie.next_up()],
            alpha: 1.,
        };
        assert_eq!(rgb.blend_span(dst, 1.), rgb.blend(dst, 1., false));
        for alpha in [tie.next_down(), tie, tie.next_up()] {
            let sample = Pick {
                rgb: [0., alpha * 765., alpha * 65535.],
                alpha,
            };
            assert_eq!(
                sample.blend_span(dst, 1.),
                sample.blend(dst, 1., false)
            );
        }
    }
}

#[derive(Clone, Copy)]
struct Bilinear {
    first: usize,
    second: usize,
    weights: [f64; 4],
}

impl DragRows {
    /// A zero-diffusion brush can read its four operands directly from the
    /// pinned scanlines. No temporary premultiplied row is materialized.
    #[inline]
    fn sample(&self, i: usize) -> Pick {
        let Some(filter) = self.direct else {
            return self.samples[i - self.first_sample];
        };
        let top = &self.rows[filter.first].pixels;
        let bottom = &self.rows[filter.second].pixels;
        let (a, b, c, d) = (top[i], top[i + 1], bottom[i], bottom[i + 1]);
        let [wa, wb, wc, wd] = filter.weights;
        let wa = wa * a[3] as f64;
        let wb = wb * b[3] as f64;
        let wc = wc * c[3] as f64;
        let wd = wd * d[3] as f64;
        Pick {
            rgb: std::array::from_fn(|k| {
                wa * a[k] as f64 + wb * b[k] as f64 + wc * c[k] as f64 + wd * d[k] as f64
            }),
            alpha: wa + wb + wc + wd,
        }
    }

    #[inline]
    fn blend_pickup(&self, start: usize, src: &[Color], masks: &[u16], gain: f64,
        output: &mut Vec<Color>) -> (usize, usize) {
        let mut bounds=(src.len(),0);
        output.clear();
        output.extend_from_slice(src);
        let mut store=|i:usize,p:&mut Color,mask:u16,sample:Pick|{
            let amount=f64::from(mask)/65535.*gain;
            let result=sample.blend_span(*p,amount);
            if result!=*p{
                *p=result;
                bounds.0=bounds.0.min(i);
                bounds.1=i+1;
            }
        };
        if let Some(op)=self.direct{
            let top=&self.rows[op.first].pixels[start..=start+src.len()];
            let lower=&self.rows[op.second].pixels[start..=start+src.len()];
            let [wa,wb,wc,wd]=op.weights;
            for (i,((dst,&mask),(a,b))) in output.iter_mut().zip(masks)
                .zip(top.windows(2).zip(lower.windows(2))).enumerate() {
                if mask==0 {continue;}
                let (p,q,r,s)=(a[0],a[1],b[0],b[1]);
                let u=wa*f64::from(p[3]);
                let v=wb*f64::from(q[3]);
                let w=wc*f64::from(r[3]);
                let z=wd*f64::from(s[3]);
                let read=Pick{
                    rgb:std::array::from_fn(|i| u*f64::from(p[i])+v*f64::from(q[i])
                        +w*f64::from(r[i])+z*f64::from(s[i])),
                    alpha:u+v+w+z,
                };
                store(i,dst,mask,read);
            }
        }else{
            let from = start - self.first_sample;
            let inputs=&self.samples[from..from+src.len()];
            for (i,((p,&mask),&sample)) in output.iter_mut().zip(masks).zip(inputs).enumerate(){
                if mask!=0{store(i,p,mask,sample);}
            }
        }
        bounds
    }

    fn begin(&mut self, brush: &Brush, w: u32, h: u32) {
        self.lower = brush.sample_lower;
        self.diffusion = brush.smudge_blur as f64 * 0.2;
        self.span = if self.diffusion > 0.0 {
            ((w.min(h) as f32 * 0.045 * brush.smudge_blur).round() as usize).clamp(1, 6)
        } else {
            0
        };
        if self.rows.len() < 4 + self.span * 2 {
            self.rows.resize_with(4 + self.span * 2, SourceRow::default);
        }
        for row in &mut self.rows {
            row.y = None;
        }
    }

    fn read(
        &mut self,
        surface: &impl Surface,
        left: u32,
        right: u32,
        y: u32,
        delta: [f32; 2],
        fast: bool,
        covered: std::ops::Range<usize>,
    ) {
        let [w, h] = surface.size();
        let sx = delta[0].clamp(-(w as f32), w as f32);
        let sy = delta[1].clamp(-(h as f32), h as f32);
        let tx = (sx - sx.floor()) as f64;
        let ty = (sy - sy.floor()) as f64;
        let span = self.span;
        let x0 = left as i64 + sx.floor() as i64 - span as i64;
        let y0 = y as i64 + sy.floor() as i64;
        let center = y0 + (ty >= 0.5) as i64;
        let len = (right - left) as usize;
        let capacity = self.rows.len();
        let composite = fast;
        #[cfg(test)]
        let composite = composite && !self.previous;
        let mut pin = |source_y: i64| {
            let y = source_y.clamp(0, h as i64 - 1) as u32;
            let slot = y as usize % capacity;
            let row = &mut self.rows[slot];
            if row.y != Some(y) {
                read_span(
                    surface,
                    x0,
                    y,
                    len + 1 + 2 * span,
                    self.lower,
                    composite,
                    &mut row.pixels,
                );
                row.y = Some(y);
            }
            slot
        };
        if (center - y as i64).unsigned_abs() < span as u64 {
            // This row will become part of a future diffusion neighborhood.
            pin(y as i64);
        }
        let first = pin(y0);
        let second = if ty > 0.0 { pin(y0 + 1) } else { first };
        if fast && span == 0 {
            self.direct = Some(Bilinear {
                first,
                second,
                weights: [
                    (1.0 - tx) * (1.0 - ty),
                    tx * (1.0 - ty),
                    (1.0 - tx) * ty,
                    tx * ty,
                ],
            });
            return;
        }
        self.direct = None;
        let middle = if ty >= 0.5 { second } else { first };
        let upper = if span > 0 {
            pin(center - span as i64)
        } else {
            middle
        };
        let lower = if span > 0 {
            pin(center + span as i64)
        } else {
            middle
        };
        let top = &self.rows[first].pixels;
        let bottom = &self.rows[second].pixels;
        let center_row = &self.rows[middle].pixels;
        // All source rows stay pinned across the full dab. Only materialize
        // samples between the first and last active destination of this row.
        let range = if composite { covered } else { 0..len };
        debug_assert!(range.start <= range.end && range.end <= len);
        self.first_sample = range.start;
        self.samples.clear();
        self.samples.reserve(range.len());
        let upper_row = &self.rows[upper].pixels;
        let lower_row = &self.rows[lower].pixels;
        for k in span+range.start..span+range.end {
            let (a, b) = (top[k], top[k + 1]);
            let (c, d) = (bottom[k], bottom[k + 1]);
            let wa = (1.0 - tx) * (1.0 - ty) * a[3] as f64;
            let wb = tx * (1.0 - ty) * b[3] as f64;
            let wc = (1.0 - tx) * ty * c[3] as f64;
            let wd = tx * ty * d[3] as f64;
            let mut sample = Pick {
                rgb: std::array::from_fn(|i| {
                    wa * a[i] as f64 + wb * b[i] as f64 + wc * c[i] as f64 + wd * d[i] as f64
                }),
                alpha: wa + wb + wc + wd,
            };
            if span > 0 {
                let j = k + (tx >= 0.5) as usize;
                let base_weight = 1.0 - 4.0 * self.diffusion;
                sample.alpha *= base_weight;
                for v in &mut sample.rgb {
                    *v *= base_weight;
                }
                for pixel in [
                    center_row[j - span],
                    center_row[j + span],
                    upper_row[j], lower_row[j],
                ] {
                    let strength = pixel[3] as f64 * self.diffusion;
                    sample.alpha += strength;
                    for (value, channel) in sample.rgb.iter_mut().zip(pixel) {
                        *value += strength * channel as f64;
                    }
                }
            }
            self.samples.push(sample);
        }
    }
}

fn read_span(
    surface: &impl Surface,
    left: i64,
    y: u32,
    len: usize,
    lower: bool,
    fast: bool,
    out: &mut Vec<Color>,
) {
    let w = surface.size()[0];
    let edge = |x: u32| {
        let active = surface.pixel(x, y);
        if lower
            && active[3] != u16::MAX
            && let Some(below) = surface.lower_row(x, y)
        {
            over(below[0], active, active[3], false)
        } else {
            active
        }
    };
    out.clear();
    if left < 0 {
        out.resize(len.min((-left) as usize), edge(0));
    }
    let mut current_scan = crate::EMPTY_SCAN;
    while out.len() < len {
        let x = left + out.len() as i64;
        if x >= w as i64 {
            out.resize(len, edge(w - 1));
            break;
        }
        let row = surface.scan(x as u32, y, &mut current_scan);
        let n = row.len().min(len - out.len());
        assert!(n > 0, "empty smudge source span");
        if lower
            && row[..n].iter().any(|p| p[3] != u16::MAX)
            && let Some(back) = surface.lower_row(x as u32, y)
        {
            assert!(!back.is_empty(), "empty substrate span");
            let m=n.min(back.len());
            if fast && back[..m].iter().all(|p|p[3]==u16::MAX) {
                out.extend(row[..m].iter().zip(&back[..m])
                    .map(|(&a,&b)|crate::color::mix_rgb(b,a,a[3])));
            } else if fast {
                out.extend(row[..m].iter().zip(&back[..m])
                    .map(|(&a,&b)|over_span(b,a,a[3])));
            } else {
                out.extend(row[..m].iter().zip(&back[..m])
                    .map(|(&a,&b)|over(b,a,a[3],false)));
            }
        } else {
            out.extend_from_slice(&row[..n]);
        }
    }
}
