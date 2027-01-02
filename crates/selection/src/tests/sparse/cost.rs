//! Isolated real A16 combine, history write and cold read. The already
//! rasterized inputs remain live through the combine and are then dropped.
use super::*;
use mousedraw_canvas::{Depth, Document};
use mousedraw_workset::Spool;
use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
    time::Instant,
};

fn memory() -> [usize; 4] {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    ["VmRSS:", "VmHWM:", "VmSize:", "VmPeak:"].map(|field| {
        status.lines().find_map(|s| s.strip_prefix(field)).unwrap()
            .split_ascii_whitespace().next().unwrap().parse().unwrap()
    })
}

fn digest(mask: &Selection) -> u64 {
    let mut hash = DefaultHasher::new();
    mask.size().hash(&mut hash);
    mask.base().hash(&mut hash);
    for (coord, words) in mask.iter() {
        coord.hash(&mut hash);
        words.hash(&mut hash);
    }
    hash.finish()
}

fn page(code: u32, unique: bool) -> Arc<SelectionPage> {
    let mut words = vec![19_121 + code as u16; PIXELS];
    if unique {
        let mut state = code ^ 0x1573_c853;
        for word in &mut words {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            *word = state as u16;
        }
        words[0] = code as u16;
    }
    words[1] = FULL;
    words[PIXELS - 1] = 0;
    Arc::new(SelectionPage::new(words).unwrap())
}

fn large_mask(edge: u32, mode: &str) -> Selection {
    let mut mask = Selection::new([edge; 2], 0);
    let side = edge / EDGE;
    let rows = if mode == "limited" { side / 2 - 2 } else { side - 2 };
    let mut slots = [const { None }; 4];
    for x in 1..side - 1 {
        for y in 1..=rows {
            let slot = if mode == "four" { (x + y) % 4 } else { 0 };
            let p = match mode {
                "unique" => page(x * 128 + y, true),
                "split" => page(0, false),
                _ => Arc::clone(slots[slot as usize].get_or_insert_with(|| page(slot, false))),
            };
            mask.set_shared_page([x, y], p).unwrap();
        }
    }
    assert_eq!(mask.bytes(), ((side - 2) * rows) as usize * PAGE_BYTES);
    mask
}

fn inputs(edge: u32, mode: &str, work: Work<'_>) -> (Selection, Selection, Mode) {
    let large = large_mask(edge, mode);
    if mode == "overlap" {
        let mut other = Selection::new([edge; 2], 0);
        let brush = Arc::new(SelectionPage::new(vec![13_121; PIXELS]).unwrap());
        for (key, _) in large.iter() {
            other.set_shared_page(key, Arc::clone(&brush)).unwrap();
        }
        return (large, other, Mode::Subtract);
    }
    let shape = Shape::Ellipse { a: [263.25, 269.5], b: [373.75, 366.125] };
    let mut drawn = rasterize([edge; 2], &shape, true, work).unwrap();
    assert_eq!(drawn.bytes(), PAGE_BYTES);
    assert!(drawn.page([2, 2]).unwrap().iter().any(|&v| v != FULL && v != 0));
    match mode {
        "reverse" => (drawn, large, Mode::Add),
        "four" => {
            drawn.invert();
            (large, drawn, Mode::Intersect)
        }
        _ => (large, drawn, Mode::Subtract),
    }
}

fn physical(mask: &Selection) -> HashSet<*const SelectionPage> {
    mask.shared_pages().map(|(_, p)| Arc::as_ptr(p)).collect()
}

#[test]
#[ignore = "one MD_A16_EDGE and MD_A16_MODE per isolated Linux process"]
fn combine_to_cold_history() {
    let edge = std::env::var("MD_A16_EDGE").unwrap().parse::<u32>().unwrap();
    let mode = std::env::var("MD_A16_MODE").unwrap();
    let mode = mode.as_str();
    assert!(matches!(edge, 4096 | 8192));
    let ctx = Context::standalone();
    let mib = match mode {
        "limited" => 64,
        "repeat" | "four" | "unique" | "split" => 224,
        "reverse" | "overlap" => 640,
        _ => panic!("unsupported fixture"),
    };
    let work = Work::new(&ctx, mib << 20);
    let (a, b, op) = inputs(edge, mode, work);
    let mut sources = physical(&a);
    sources.extend(physical(&b));
    let source = sources.len();
    let pages = a.bytes().max(b.bytes()) / PAGE_BYTES;
    let drawn = b.bytes();
    let mut doc = Document::new(edge, edge, Depth::Sixteen).unwrap();
    let [start_rss, _, start_vm, _] = memory();
    let t = Instant::now();
    // Mirror the selection tool's reservation for the just-rasterized input.
    let output = combine(Some(&a), &b, op, work.reserve(drawn).unwrap()).unwrap();
    let combine_us = t.elapsed().as_micros();
    let [held_rss, combine_peak, held_vm, combine_peak_vm] = memory();
    check(&a, &b, op, &output);
    let charge = output.bytes();
    assert_eq!(charge, pages * PAGE_BYTES);
    let physical_out = physical(&output);
    let fresh = physical_out.difference(&sources).count();
    let reused = output.shared_pages().filter(|(coord, p)| {
        [a.page(*coord), b.page(*coord)].into_iter().flatten()
            .any(|words| std::ptr::eq(words, p.values()))
    }).count();
    let produced = physical_out.len();
    let expected = digest(&output);
    let weak = Arc::downgrade(output.shared_pages().next().unwrap().1);
    doc.selection = Some(output);
    drop((physical_out, sources, a, b));
    // The spool uses anonymous scratch files; no paths, masks or project
    // bytes are sent to logs or retained after the process completes.
    let spool = Spool::new(std::env::temp_dir(), 512 << 20).unwrap();
    let t = Instant::now();
    let frozen = spool.freeze_history(&doc, None, charge, &ctx).unwrap();
    let freeze_us = t.elapsed().as_micros();
    assert_eq!(frozen.page_count(), pages);
    assert_eq!(frozen.restore_bytes(), charge);
    assert_eq!(frozen.raw_bytes(), charge);
    let disk = spool.used_bytes();
    assert_eq!(disk, frozen.disk_bytes());
    drop(doc);
    assert!(weak.upgrade().is_none());
    assert!(frozen.thaw_with_limit(&ctx, charge - 1).is_err());
    let t = Instant::now();
    let cold = frozen.thaw_with_limit(&ctx, charge).unwrap();
    let cold_us = t.elapsed().as_micros();
    let mask = cold.selection.as_ref().unwrap();
    assert_eq!(mask.bytes(), charge);
    assert_eq!(digest(mask), expected);
    let [_, peak_rss, _, peak_vm] = memory();
    drop((cold, frozen));
    spool.collect();
    assert_eq!(spool.used_bytes(), 0);
    // Keep this refusal out of the timings and high-water observations.
    if edge == 8192 && mode == "repeat" {
        let low = Work::new(&ctx, 64 << 20);
        let (a, b, op) = inputs(edge, mode, low);
        assert!(matches!(combine(Some(&a), &b, op, low.reserve(b.bytes()).unwrap()),
            Err(reason) if reason == LIMITED));
    }
    eprintln!(
        "a16_combine edge={edge} mode={mode} budget_mib={mib} pages={pages} drawn={drawn} \
         charge={charge} source={source} produced={produced} reused={reused} fresh={fresh} \
         fresh_bytes={} digest={expected} disk={disk} combine_us={combine_us} freeze_us={freeze_us} \
         cold_us={cold_us} start_rss_kib={start_rss} held_rss_kib={held_rss} \
         combine_peak_kib={combine_peak} peak_rss_kib={peak_rss} start_vm_kib={start_vm} \
         held_vm_kib={held_vm} combine_peak_vm_kib={combine_peak_vm} peak_vm_kib={peak_vm}",
        fresh * PAGE_BYTES,
    );
}
