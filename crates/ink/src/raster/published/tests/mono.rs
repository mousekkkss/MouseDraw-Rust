use super::*;

const TINT: Color = [47_527, 798, 18_019, 211];

fn planes(i: usize) -> (u16, u16) {
    match i % 17 {
        0 => (0, u16::MAX),
        1 => (u16::MAX, 0),
        2 => (1, u16::MAX),
        3 => (u16::MAX, u16::MAX),
        _ => (sample(i).0[3], sample(i).1),
    }
}

fn page(dynamic: bool) -> Page {
    let mut p = Page::for_layer(dynamic, true, Some(TINT));
    let mem = StrokeMemory::tracked();
    for (i, word) in p.mono.as_mut().unwrap().alpha.iter_mut().enumerate() {
        let (alpha, peak) = planes(i);
        *word = alpha;
        if let Some(v) = &mut p.peaks { v.raise(&mem, i, peak).unwrap(); }
    }
    p
}

fn check(block: &CoatBlock, dynamic: bool, changed: bool) {
    // Odd runs cross 32-pixel row boundaries. Compare both display entry
    // points against straight, scalar source-over, including hidden RGB.
    let mut pixels: Vec<Color> = (0..N).map(|i| {
        [3981, 117, 65_531, [0, 1, 11_211, u16::MAX][i % 4]]
    }).collect();
    let original = pixels.clone();
    for (i, run) in pixels.chunks_mut(37).enumerate() { block.compose(i * 37, run); }
    for (i, &base) in original.iter().enumerate() {
        let (mut alpha, mut peak) = planes(i);
        if changed && i == 11 { alpha = 51_337; }
        if changed && i == 12 { peak = u16::MAX; }
        let ceiling = if dynamic { mul(CAP, peak) } else { CAP };
        let expected = crate::color::over(base, TINT, mul(alpha, ceiling), false);
        assert_eq!(pixels[i], expected);
        assert_eq!(block.pixel(i, base), expected);
    }
}

#[test]
fn projected_rows_match_integer_over_for_half_ties_and_hidden_rgb() {
    let tint = [0, 65535, 32768, 65535];
    let weights = [0, 1, 26213, 26214, 26215, 65534, 65535];
    let mem = StrokeMemory::tracked();
    for dynamic in [false, true] {
        let mut p = Page::for_layer(dynamic, true, Some(tint));
        for (i, a) in p.mono.as_mut().unwrap().alpha.iter_mut().enumerate() {
            let weight = weights[i % weights.len()];
            *a = if dynamic { u16::MAX } else { weight };
            if let Some(peaks) = &mut p.peaks { peaks.raise(&mem, i, weight).unwrap(); }
        }
        let Stored::Mono(v) = p.freeze(&mem, u16::MAX).unwrap() else { panic!("expanded A16") };
        let block = CoatBlock(DisplayBlock::Mono(v.clone()));
        for start in (0..N).step_by(SIDE) {
            // At weight 26214, destination alpha 43690 gives equal
            // contributions. All three channel differences are odd.
            let a = [43690, 0, 1, 65534, 65535][start / SIDE % 5];
            let base = [65535, 0, 32767, a];
            let mut line = [base; SIDE];
            block.compose(start, &mut line);
            for (j, pixel) in line.into_iter().enumerate() {
                let i = start + j;
                let weight = weights[i % weights.len()];
                let want = crate::color::over(base, tint, weight, false);
                assert_eq!(pixel, want, "dynamic={dynamic} i={i}");
                assert_eq!(block.pixel(i, base), want);
                if a == 43690 && weight == 26214 { assert_eq!(pixel[..3], [32768; 3]); }
            }
        }
    }
}

#[test]
fn frozen_mono_keeps_a16_and_charges_only_its_own_registers() {
    // The existing Stamp and weak opening already have space for a tag.
    assert_eq!(size_of::<Option<Stored>>(), size_of::<(Arc<Opening>, [u16; 2], u8)>());
    assert_eq!(size_of::<Option<CoatBlock>>(),
        size_of::<(Arc<Opening>, Weak<Channels>, [u16; 2], u8)>());
    assert_eq!(size_of::<Channels>(), size_of::<(Pigment, Option<Shared>, u16)>());
    for dynamic in [false, true] {
        let mut p = page(dynamic);
        let mem = StrokeMemory::tracked();
        let alpha = p.read_mono().unwrap().alpha.as_ptr();
        let peaks = p.channels().1.map(|v| v.as_ptr());
        let weak = {
            let Stored::Mono(v) = p.freeze(&mem, CAP).unwrap() else { panic!("expanded A16") };
            let block = CoatBlock(DisplayBlock::Mono(v.clone()));
            check(&block, dynamic, false);
            let cost = size_of::<Channels<Mono>>() + 2 * size_of::<usize>() + 2 * N
                + if dynamic { 2 * N + SHARED_BYTES } else { 0 };
            assert_eq!(block.bytes(), cost);
            let mut table = [const { None }; 16];
            table[15] = Some(block);
            assert_eq!(CoatBlock::table_bytes(&table), cost);
            Arc::downgrade(&v.0)
        };
        assert!(p.pigment.is_empty() && p.mono.is_none() && p.peaks.is_none());
        assert_eq!(p.bytes(), Frozen::<Mono>(weak.upgrade().unwrap()).bytes());
        assert_eq!(p.read_mono().unwrap().alpha.as_ptr(), alpha);
        assert!(p.channels().0.is_empty());
        assert_eq!(p.channels().1.map(|v| v.as_ptr()), peaks);
        // The last display is gone. Even a surviving weak handle should
        // permit moving the original allocation back without copying.
        assert_eq!(copies(1, || p.thaw(&mem).unwrap()), [0, 0]);
        assert!(weak.upgrade().is_none());
        assert_eq!(p.read_mono().unwrap().alpha.as_ptr(), alpha);
        assert_eq!(p.channels().1.map(|v| v.as_ptr()), peaks);
        assert!(p.expand_pigment(&mem));
        assert!(p.read_mono().is_none());
        assert_eq!(p.channels().0.len(), N);
        for (i, &color) in p.channels().0.iter().enumerate() {
            let a = planes(i).0;
            let expected = if a == 0 { [0; 4] } else { [TINT[0], TINT[1], TINT[2], a] };
            assert_eq!(color, expected);
        }
    }
}

#[test]
fn held_mono_detaches_just_alpha_then_only_a_changed_ceiling() {
    for dynamic in [false, true] {
        let mut r = Raster::default();
        let mut view = Display::default();
        let mem = r.track_memory();
        r.pages.insert(KEY, page(dynamic));
        assert!(r.publish(&mut view, 0, 0, CAP, None));
        let first = view.0.clone().unwrap();
        let checkpoint = r.pages[&KEY].snapshot().unwrap();
        let alpha = checkpoint.read_mono().unwrap().alpha.as_ptr();
        let peaks = checkpoint.channels().1.map(|v| v.as_ptr());
        assert_eq!(copies(0, || {
            let p = Page::prepare(&mut r.pages, KEY, &mem, dynamic, true, Some(TINT)).unwrap();
            assert_ne!(p.read_mono().unwrap().alpha.as_ptr(), alpha);
            assert_eq!(p.channels().1.map(|v| v.as_ptr()), peaks);
            p.mono.as_mut().unwrap().alpha[11] = 51_337;
            if let Some(ceiling) = &mut p.peaks {
                ceiling.update(&mem, 12, &[planes(12).1]).unwrap();
            }
        }), [0, 1]);
        assert_eq!(copies(0, || {
            if let Some(v) = &mut r.pages.get_mut(&KEY).unwrap().peaks {
                v.raise(&mem, 12, u16::MAX).unwrap();
                v.raise(&mem, 12, u16::MAX).unwrap();
                assert_ne!(Some(v.as_ptr()), peaks);
            }
        }), [0, usize::from(dynamic)]);
        assert!(r.publish(&mut view, 0, 0, CAP, None));
        let second = view.0.clone().unwrap();
        r.rewind(&mut view);
        assert!(r.pages.is_empty() && view.0.is_none());
        assert_eq!(checkpoint.read_mono().unwrap().alpha[11], planes(11).0);
        assert_eq!(checkpoint.channels().1.map(|v| v[12]), dynamic.then_some(planes(12).1));
        drop(checkpoint);
        check(&first, dynamic, false);
        check(&second, dynamic, true);
    }
}

#[test]
fn refused_mono_copies_do_not_replace_the_reader_or_the_checkpoint() {
    for deny in [1, 2] {
        let mut r = Raster::default();
        let mut view = Display::default();
        let mem = r.track_memory();
        r.pages.insert(KEY, page(true));
        assert!(r.publish(&mut view, 0, 0, CAP, None));
        let first = view.0.clone().unwrap();
        let checkpoint = r.pages[&KEY].snapshot().unwrap();
        let edit = |r: &mut Raster, mem: &StrokeMemory| -> Option<()> {
            let p = Page::prepare(&mut r.pages, KEY, mem, true, true, Some(TINT))?;
            p.mono.as_mut()?.alpha[11] = 51_337;
            p.peaks.as_mut()?.raise(mem, 12, u16::MAX)?;
            Some(())
        };
        assert_eq!(copies(deny, || assert!(edit(&mut r, &mem).is_none())), [0, deny]);
        assert!(mem.refused() && !r.publish(&mut view, 0, 0, CAP, None));
        let DisplayBlock::Mono(old) = &first.0 else { unreachable!() };
        let DisplayBlock::Mono(shown) = &view.0.as_ref().unwrap().0 else { unreachable!() };
        assert!(Arc::ptr_eq(&old.0, &shown.0));
        if deny == 1 {
            let Some(Stored::Mono(saved)) = &r.pages[&KEY].frozen else { panic!("lost A16") };
            assert!(Arc::ptr_eq(&old.0, &saved.0));
        }
        assert_eq!(r.pages[&KEY].channels().1.unwrap()[12], planes(12).1);
        r.rewind(&mut view);
        r.pages.insert(KEY, checkpoint);
        let retry = r.track_memory();
        assert_eq!(copies(0, || edit(&mut r, &retry).unwrap()), [0, 2]);
        assert!(mem.refused() && !retry.refused());
        assert!(r.publish(&mut view, 0, 0, CAP, None));
        check(&first, true, false);
        check(view.0.as_ref().unwrap(), true, true);
    }
}
