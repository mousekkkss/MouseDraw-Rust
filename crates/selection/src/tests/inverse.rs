//! The desktop command keeps a previous selection alive. The floating
//! palette submits a checked task. Run one fixture in each Linux process.
use super::*;
use mousedraw_canvas::SelectionPage;
use std::{collections::HashSet, sync::Arc, time::Instant};

fn rss() -> [usize; 2] {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    ["VmRSS:", "VmHWM:"].map(|field| {
        status.lines().find_map(|s| s.strip_prefix(field)).unwrap()
            .split_ascii_whitespace().next().unwrap().parse().unwrap()
    })
}

fn unique(s: &Selection) -> usize {
    s.shared_pages().map(|(_, p)| Arc::as_ptr(p)).collect::<HashSet<_>>().len()
}

fn value(tag: usize, i: usize) -> u16 {
    match i % 128 {
        0 => 0,
        1 => FULL,
        _ => (tag * 313 + i * 911 + 7919) as u16,
    }
}

fn verify(s: &Selection, pages: usize, period: usize, inverse: bool, rows: usize) {
    assert_eq!(s.base(), if inverse { !1327 } else { 1327 });
    assert_eq!(s.value(1, 1), s.base());
    assert_eq!(s.bytes(), pages * PAGE_BYTES);
    for ([x, y], words) in s.iter() {
        let slot = (x as usize - 1) * rows + y as usize - 1;
        assert!(slot < pages && (1..=rows).contains(&(y as usize)));
        let tag = slot % period;
        let expected = |i| if inverse { !value(tag, i) } else { value(tag, i) };
        assert!(words.iter().enumerate().all(|(i, &v)| v == expected(i)));
    }
}

#[test]
#[ignore = "isolated A16 selection inversion and COW memory"]
fn inverse_memory() {
    let edge = std::env::var("MD_A16_EDGE").unwrap().parse::<u32>().unwrap();
    let mode = std::env::var("MD_A16_MODE").unwrap();
    let mode = mode.as_str();
    let side = (edge / EDGE - 2) as usize;
    let rows = if mode == "limited" { side.min(30) } else { side };
    let pages = rows * side;
    let period = match mode {
        "one" | "palette" | "limited" => 1,
        "four" | "palette4" => 4,
        "cycle" => 16,
        "separate" | "single_owner" | "palette_unique" => pages,
        _ => panic!("unknown mode"),
    };
    let mut s = Selection::new([edge; 2], 1327);
    let mut slots = Vec::new();
    for n in 0..pages {
        let tag = n % period;
        if n < period {
            let words = (0..PIXELS).map(|i| value(tag, i)).collect();
            slots.push(Arc::new(SelectionPage::new(words).unwrap()));
        }
        let at = [(n / rows + 1) as u32, (n % rows + 1) as u32];
        s.set_shared_page(at, Arc::clone(&slots[tag])).unwrap();
    }
    drop(slots);
    let input = unique(&s);
    assert_eq!(input, period);
    let palette = mode.starts_with("palette") || mode == "limited";
    let previous = (mode != "single_owner").then(|| s.clone());
    let ctx = Context::standalone();
    let budget_mib = if mode == "limited" { 64 } else { 640 };
    let work = Work::new(&ctx, budget_mib << 20);
    let [initial, _] = rss();
    let t = Instant::now();
    if palette {
        s = invert_task(&s, work).unwrap();
    } else {
        s.invert();
    }
    let invert_us = t.elapsed().as_micros();
    let [held, peak] = rss();
    let output = unique(&s);
    verify(&s, pages, period, true, rows);
    if let Some(original) = &previous {
        verify(original, pages, period, false, rows);
        assert!(!original.same(&s));
        if palette {
            let short = Work::new(&ctx, pages * PAGE_BYTES - 1);
            assert!(matches!(invert_task(original, short), Err(e) if e == LIMITED));
        }
    }
    let mut edited = s.clone();
    edited.row_mut(EDGE + 2, EDGE)[0] ^= 1;
    assert_eq!(edited.value(EDGE + 2, EDGE) ^ 1, s.value(EDGE + 2, EDGE));
    if period < pages {
        let x = (period / rows + 1) as u32 * EDGE + 2;
        let y = (period % rows + 1) as u32 * EDGE;
        assert_eq!(edited.value(x, y), !value(0, 2));
    }
    drop(edited);
    let charge = s.bytes();
    let round = if palette {
        invert_task(&s, work).unwrap()
    } else {
        let mut out = s.clone();
        out.invert();
        out
    };
    verify(&round, pages, period, false, rows);
    eprintln!("a16_inverse edge={edge} mode={mode} pages={pages} source={input} budget_mib={budget_mib} \
        produced={output} charge={charge} invert_us={invert_us} start_rss_kib={initial} \
        held_rss_kib={held} peak_rss_kib={peak}");
}
