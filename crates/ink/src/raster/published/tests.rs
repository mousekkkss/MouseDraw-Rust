use super::*;
use std::cell::Cell;

mod opening;
mod mono;

thread_local! {
    pub(super) static DENY_HEADER: Cell<Option<usize>> = const { Cell::new(None) };
    pub(super) static DEFER_FIRST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static DEFER_AFTER_Y: Cell<u32> = const { Cell::new(u32::MAX) };
    pub(super) static DEFER_MOTION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

const CAP: u16 = 51_773;
const N: usize = SIDE * SIDE;
const KEY: (u32, u32) = (0, 0);
const NEW: Color = [47_529, 2, 41_013, 59_817];

// Count independent RGBA and A16 buffers (alpha or pressure). Deny exactly
// one request to exercise the same sticky rollback as a failed reservation.
thread_local! {
    static COPIES: Cell<Option<([usize; 2], usize)>> = const { Cell::new(None) };
}

pub(super) fn allow_copy(bytes: usize) -> bool {
    COPIES.with(|slot| {
        let Some(([colors, words], deny)) = slot.get() else { return true; };
        let count = match bytes {
            8192 => [colors + 1, words],
            2048 => [colors, words + 1],
            _ => panic!("unexpected copy of {bytes} bytes"),
        };
        slot.set(Some((count, deny)));
        colors + words + 1 != deny
    })
}

fn copies(deny: usize, exercise: impl FnOnce()) -> [usize; 2] {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) { COPIES.with(|slot| slot.set(None)); }
    }
    let _reset = Reset;
    COPIES.with(|slot| assert!(slot.replace(Some(([0; 2], deny))).is_none()));
    exercise();
    COPIES.with(|slot| slot.get().unwrap().0)
}

fn sample(i: usize) -> (Color, u16) {
    let k = i as u16;
    ([k, !k, k.wrapping_mul(173), k.wrapping_mul(319)], k.wrapping_mul(397))
}

fn populated() -> Page {
    let mut page = Page::for_layer(true, true, None);
    let mem = StrokeMemory::tracked();
    let peaks = page.peaks.as_mut().unwrap();
    for (i, pixel) in page.pigment.iter_mut().enumerate() {
        let (color, peak) = sample(i);
        *pixel = color;
        peaks.raise(&mem, i, peak).unwrap();
    }
    page
}

fn freeze_rgb(page: &mut Page, mem: &StrokeMemory) -> Frozen {
    let Stored::Pixels(block) = page.freeze(mem, CAP).unwrap() else {
        panic!("expected RGB registers");
    };
    block.clone()
}

fn verify(view: &Frozen, expected: impl Fn(usize) -> (Color, u16)) {
    for start in (0..N).step_by(SIDE) {
        let mut line = [[3917, 5284, 65_534, 23_693]; SIDE];
        line[0][3] = 0;
        let before = line;
        view.compose(start, &mut line);
        for (x, &base) in before.iter().enumerate() {
            let i = start + x;
            let (color, peak) = expected(i);
            let result = over_span(base, color, mul(color[3], mul(CAP, peak)));
            assert_eq!(view.0.colors[i], color);
            assert_eq!(view.0.peaks.as_ref().unwrap()[i], peak);
            assert_eq!(view.pixel(i, base), result);
            assert_eq!(line[x], result);
        }
    }
}

#[test]
fn unchanged_ceiling_survives_frames_without_pinning_old_colors() {
    assert!(size_of::<Option<Peaks>>() <= size_of::<Option<Box<[u16]>>>());
    let mem = StrokeMemory::tracked();
    let mut page = populated();
    let first = freeze_rgb(&mut page, &mem);
    let old = Arc::downgrade(&first.0);
    let mut frame = first.clone();
    let bytes = frame.bytes();
    assert_eq!(page.bytes(), bytes);
    for step in 0..4 {
        assert_eq!(copies(0, || {
            page.thaw(&mem).unwrap();
            assert_eq!(page.bytes(), 10 * N + SHARED_BYTES);
            for start in (0..N).step_by(SIDE) {
                let row = &frame.0.peaks.as_ref().unwrap()[start..start + SIDE];
                page.peaks.as_mut().unwrap().update(&mem, start, row).unwrap();
            }
            let peaks = page.peaks.as_mut().unwrap();
            assert_eq!(peaks.raise(&mem, 3, 0), Some((sample(3).1, false)));
            page.pigment[step] = NEW;
            frame = freeze_rgb(&mut page, &mem);
        }), [1, 0]);
        assert!(Arc::ptr_eq(first.0.peaks.as_ref().unwrap(), frame.0.peaks.as_ref().unwrap()));
        assert_eq!(frame.bytes(), bytes);
        verify(&frame, |i| if i <= step { (NEW, sample(i).1) } else { sample(i) });
    }
    verify(&first, sample);
    drop(first);
    assert!(old.upgrade().is_none());
    let peaks = Arc::downgrade(frame.0.peaks.as_ref().unwrap());
    drop(frame);
    drop(page);
    assert!(peaks.upgrade().is_none());
}

#[test]
fn first_bit_change_detaches_once_and_checkpoint_keeps_exact_original() {
    let mem = StrokeMemory::tracked();
    for point_first in [false, true] {
        let mut page = populated();
        let first = freeze_rgb(&mut page, &mem);
        page.thaw(&mem).unwrap();
        let mut checkpoint = page.snapshot().unwrap();
        assert_eq!(checkpoint.bytes(), page.bytes());
        let next = sample(7).1 + 1;
        assert_eq!(copies(0, || {
            let peaks = page.peaks.as_mut().unwrap();
            if point_first {
                assert_eq!(peaks.raise(&mem, 7, next), Some((next, true)));
            } else {
                peaks.update(&mem, 6, &[sample(6).1, next, sample(8).1]).unwrap();
            }
            assert_eq!(peaks.raise(&mem, 7, next), Some((next, false)));
            peaks.update(&mem, N - 1, &[u16::MAX]).unwrap();
            page.pigment[7] = NEW;
        }), [0, 1]);
        let second = freeze_rgb(&mut page, &mem);
        assert!(!Arc::ptr_eq(first.0.peaks.as_ref().unwrap(), second.0.peaks.as_ref().unwrap()));
        verify(&first, sample);
        verify(&second, |i| {
            if i == 7 { (NEW, next) }
            else if i == N - 1 { (sample(i).0, u16::MAX) }
            else { sample(i) }
        });
        let restored = freeze_rgb(&mut checkpoint, &mem);
        verify(&restored, sample);
        assert!(Arc::ptr_eq(first.0.peaks.as_ref().unwrap(), restored.0.peaks.as_ref().unwrap()));
    }
}

#[test]
fn retired_view_reuses_both_payloads_and_never_creates_a_constant_peak() {
    let mem = StrokeMemory::tracked();
    for dynamic in [false, true] {
        let mut page = Page::for_layer(dynamic, true, None);
        let frame = freeze_rgb(&mut page, &mem);
        let pigment = frame.0.colors.as_ptr();
        let peaks = frame.0.peaks.as_ref().map(|v| v.as_ptr());
        drop(frame);
        assert_eq!(copies(0, || {
            page.thaw(&mem).unwrap();
            if let Some(p) = &mut page.peaks {
                assert_eq!(p.raise(&mem, 2, 37), Some((37, true)));
            }
            page.pigment[2] = NEW;
            let next = freeze_rgb(&mut page, &mem);
            assert_eq!(next.0.colors.as_ptr(), pigment);
            assert_eq!(next.0.peaks.as_ref().map(|v| v.as_ptr()), peaks);
            assert_eq!(next.0.peaks.as_ref().map(|v| v[2]), dynamic.then_some(37));
        }), [0, 0]);
    }
}

#[derive(Default)]
struct Display(Option<CoatBlock>);

impl Display {
    fn frozen(&self) -> &Frozen {
        let DisplayBlock::Strong(v) = &self.0.as_ref().unwrap().0 else { panic!("expected held frame") };
        v
    }
}

impl Surface for Display {
    fn size(&self) -> [u32; 2] { [SIDE as u32; 2] }
    fn row(&self, _: u32, _: u32) -> &[Color] { unreachable!() }
    fn row_mut(&mut self, _: u32, _: u32) -> &mut [Color] { unreachable!() }
    fn has_baseline(&self) -> bool { true }
    fn reset_to_baseline(&mut self) { self.0 = None; }
    fn publish_coat(&mut self, tile: [u32; 2], mut blocks: [Option<CoatBlock>; 16]) -> bool {
        assert_eq!(tile, [0, 0]);
        self.0 = blocks[0].take();
        self.0.is_some()
    }
}

#[test]
fn refused_color_or_peak_never_publishes_partial_state_and_replay_is_exact() {
    for deny in [1, 2] {
        let mut raster = Raster::default();
        let mut surface = Display::default();
        let mem = raster.track_memory();
        raster.pages.insert(KEY, populated());
        assert!(raster.publish(&mut surface, 0, 0, CAP, None));
        let first = surface.frozen().clone();
        let checkpoint = raster.pages[&KEY].snapshot().unwrap();
        let exercise = |raster: &mut Raster, mem: &StrokeMemory| -> Option<()> {
            let page = Page::prepare(&mut raster.pages, KEY, mem, true, true, None)?;
            page.pigment[2] = NEW;
            page.peaks.as_mut()?.raise(mem, 3, u16::MAX)?;
            Some(())
        };
        let count = copies(deny, || assert!(exercise(&mut raster, &mem).is_none()));
        assert_eq!(count, [1, deny - 1]);
        assert!(mem.refused());
        assert!(!raster.publish(&mut surface, 0, 0, CAP, None));
        assert!(Arc::ptr_eq(&first.0, &surface.frozen().0));
        verify(&first, sample);
        let (_, heights) = raster.pages[&KEY].channels();
        assert_eq!(heights.unwrap(), &first.0.peaks.as_ref().unwrap()[..]);
        raster.rewind(&mut surface);
        assert!(surface.0.is_none() && raster.pages.is_empty());
        raster.pages.insert(KEY, checkpoint);
        let retry = raster.track_memory();
        assert_eq!(copies(0, || exercise(&mut raster, &retry).unwrap()), [1, 1]);
        assert!(mem.refused() && !retry.refused());
        assert!(raster.publish(&mut surface, 0, 0, CAP, None));
        verify(&first, sample);
        verify(surface.frozen(), |i| match i {
            2 => (NEW, sample(i).1),
            3 => (sample(i).0, u16::MAX),
            _ => sample(i),
        });
    }
}
