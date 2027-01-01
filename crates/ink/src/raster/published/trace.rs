//! Synthetic writer diagnostics only. No images, brush parameters, addresses,
//! extra owners or heap-backed sample directory. One interval per worker packet.
use super::{Arc, CoatBlock, Color, Frozen, Mono, Peaks, SHARED_BYTES, Stored};
use crate::raster::{Key, Pages};
use std::cell::{Cell, RefCell};

#[derive(Default)]
struct Counts {
    mono: usize,
    rgb: usize,
    dynamic: usize,
    peak_new: usize,
    mono_peak_new: usize,
    mono_thaw: usize,
    solo: usize,
    both_solo: usize,
    alpha_copy: usize,
    peak_copy: usize,
    sampled: usize,
    same_alpha: usize,
    same_peak: usize,
    same_both: usize,
    held: usize,
    held_unchanged: usize,
    in_place: usize,
}

struct Sample {
    key: Key,
    solo: bool,
    peak_solo: bool,
    alpha_changed: bool,
    peak_changed: bool,
}

impl Counts {
    fn finish(&mut self, sample: Sample) {
        self.sampled += 1;
        self.same_alpha += usize::from(!sample.alpha_changed);
        self.same_peak += usize::from(!sample.peak_changed);
        let same = !sample.alpha_changed && !sample.peak_changed;
        self.same_both += usize::from(same);
        self.held += usize::from(!sample.solo);
        self.held_unchanged += usize::from(!sample.solo && same);
        self.in_place += usize::from(sample.solo && (sample.peak_solo || !sample.peak_changed));
    }
}

#[derive(Default)]
struct Frame {
    counts: Counts,
    // At most 257 consecutive columns in one group. Sample one in 16,
    // staggered across rows. A new row cannot revisit the previous band.
    columns: [Option<Sample>; 32],
}

thread_local! {
    static ENABLED: Cell<bool> = Cell::new(std::env::var_os("MD_TEST_SHALLOW_TRACE")
        .is_some_and(|v| v == "1"));
    static FRAME: RefCell<Frame> = RefCell::new(Frame::default());
}

#[inline]
fn record(f: impl FnOnce(&mut Frame)) {
    if ENABLED.get() { FRAME.with_borrow_mut(f); }
}

// Advisory only. Reader lifetimes may change before detach. The actual
// successful copies below are counted separately from this observation.
fn alone<T>(v: &Arc<T>) -> bool {
    Arc::strong_count(v) == 1 && Arc::weak_count(v) == 0
}

pub(super) fn freeze(mono: bool, peaks: Option<&Peaks>) {
    record(|frame| {
        let c = &mut frame.counts;
        c.mono += usize::from(mono);
        c.rgb += usize::from(!mono);
        c.dynamic += usize::from(peaks.is_some());
        if matches!(peaks, Some(Peaks::Owned(_))) {
            c.peak_new += 1;
            c.mono_peak_new += usize::from(mono);
        }
    });
}

pub(super) fn thaw(b: &Frozen<Mono>) {
    record(|frame| {
        let c = &mut frame.counts;
        c.mono_thaw += 1;
        if alone(&b.0) {
            c.solo += 1;
            c.both_solo += usize::from(b.0.peaks.as_ref().is_none_or(alone));
        }
    });
}

pub(super) fn copied_alpha() { record(|f| f.counts.alpha_copy += 1); }
pub(super) fn copied_peak() { record(|f| f.counts.peak_copy += 1); }

// Compare the exact input registers just before the existing writer updates
// them. Stop looking at each plane after its first changed word. Only a
// previously frozen, dynamic Mono starts a sample, never a fresh block.
#[inline]
pub(in crate::raster) fn span(pages: &Pages, key: Key, at: usize, ink: Color, cap: u16,
                             paint: &[Color], peak: &[u16]) {
    if key.0.wrapping_add(key.1.wrapping_mul(5)) & 15 != 0 { return; }
    record(|frame| {
        let Some(page) = pages.get(&key) else { return; };
        let slot = &mut frame.columns[(key.0 as usize >> 4) & 31];
        if let Some(Stored::Mono(b)) = &page.frozen {
            if let Some(old) = slot.take() { frame.counts.finish(old); }
            let Some(v) = &b.0.peaks else { return; };
            if b.0.cap != cap || b.0.colors.tint[..3] != ink[..3] { return; }
            *slot = Some(Sample {
                key, solo: alone(&b.0), peak_solo: alone(v),
                alpha_changed: false, peak_changed: false,
            });
        }
        let Some(s) = slot.as_mut().filter(|s| s.key == key) else { return; };
        if !s.alpha_changed && let Some(mono) = page.read_mono() {
            s.alpha_changed = mono.alpha[at..at + paint.len()].iter().zip(paint)
                .any(|(&a, p)| a != p[3]);
        }
        if !s.peak_changed && let Some(words) = page.channels().1 {
            s.peak_changed = &words[at..at + peak.len()] != peak;
        }
    });
}

fn take(frame: &mut Frame) -> Counts {
    for slot in &mut frame.columns {
        if let Some(old) = slot.take() { frame.counts.finish(old); }
    }
    std::mem::take(&mut frame.counts)
}

impl CoatBlock {
    /// Flush on the writer itself, even when seal or refusal removed its raster.
    #[doc(hidden)]
    pub fn trace_writer_packet() {
        record(|frame| {
            let c = take(frame);
            eprintln!(concat!(
                "lean_step ink_freeze mono={} rgb={} dynamic={} peak_new={} peak_unit={}",
                " mono_peak_new={} mono_thaw={} solo={} both_solo={} alpha_copy={} peak_copy={}",
                " sampled={} same_alpha={} same_peak={} same_both={} held={} held_unchanged={} in_place={}"
            ), c.mono, c.rgb, c.dynamic, c.peak_new, SHARED_BYTES, c.mono_peak_new,
                c.mono_thaw, c.solo, c.both_solo, c.alpha_copy, c.peak_copy, c.sampled,
                c.same_alpha, c.same_peak, c.same_both, c.held, c.held_unchanged, c.in_place);
        });
    }
}

#[cfg(test)]
#[test]
fn packet_counts_distinguish_new_pressure_held_alpha_and_late_changes() {
    use crate::{StrokeMemory, raster::Page};

    let was_enabled = ENABLED.replace(true);
    let drain = || FRAME.with_borrow_mut(take);
    let _ = drain();
    let mem = StrokeMemory::tracked();
    let mut pages = Pages::default();
    let ink = [2, 3, 7, 0];
    let key = (0, 0);
    let cap = 12345;
    let mut page = Page::for_layer(true, true, Some(ink));
    let saved = page.freeze(&mem, cap).unwrap().clone();
    page.freeze(&mem, cap).unwrap(); // already frozen, no new allocation
    pages.insert(key, page);
    let first = drain();
    assert_eq!((first.mono, first.dynamic, first.peak_new, first.mono_peak_new), (1, 1, 1, 1));

    // A reader retains the first version even across a completely unchanged
    // write. The next version is private but its pressure still has a reader.
    let write = |pages: &mut Pages, a, p| {
        span(pages, key, 0, ink, cap, &[ink], &[0]);
        Page::prepare(pages, key, &mem, true, true, Some(ink)).unwrap();
        let mut color = ink;
        color[3] = a;
        span(pages, key, 1023, ink, cap, &[color], &[p]);
        let page = pages.get_mut(&key).unwrap();
        page.mono.as_mut().unwrap().alpha[1023] = a;
        page.peaks.as_mut().unwrap().update(&mem, 1023, &[p]).unwrap();
        page.freeze(&mem, cap).unwrap();
        drain()
    };
    let same = write(&mut pages, 0, 0);
    assert_eq!((same.sampled, same.same_both, same.held_unchanged, same.in_place), (1, 1, 1, 0));
    assert_eq!((same.alpha_copy, same.peak_copy, same.peak_new), (1, 0, 0));
    let alpha = write(&mut pages, 1, 0);
    assert_eq!((alpha.solo, alpha.both_solo, alpha.same_alpha, alpha.same_peak, alpha.in_place),
        (1, 0, 0, 1, 1));
    let peak = write(&mut pages, 1, 1);
    assert_eq!((peak.peak_new, peak.peak_copy, peak.same_alpha, peak.same_peak, peak.in_place),
        (1, 1, 1, 0, 0));
    let Stored::Mono(old) = saved else { panic!("missing reader"); };
    assert_eq!(old.0.colors.alpha[1023], 0);
    assert_eq!(old.0.peaks.as_ref().unwrap()[1023], 0);
    let private = write(&mut pages, 2, 2);
    assert_eq!((private.mono_thaw, private.both_solo, private.in_place, private.peak_new), (1, 1, 1, 0));
    assert_eq!(drain().sampled, 0);
    ENABLED.set(was_enabled);
}
