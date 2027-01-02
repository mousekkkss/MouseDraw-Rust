//! One synthetic MDS round trip per process. Directory identity, read
//! duration and memory are measurements, never part of the pixel oracle.
#![cfg(target_os = "linux")]

use super::*;
use mousedraw_canvas::{EDGE, Editor, HistoryId, PIXELS, SelectionPage};
use mousedraw_workset::{FrozenDocument, Spool};
use std::{collections::HashSet, time::Instant};

const BASE: u16 = 17;
const STEPS: usize = 4;
const LIMIT: usize = 512 << 20;

fn memory() -> [usize; 4] {
    let status = fs::read_to_string("/proc/self/status").unwrap();
    ["VmRSS:", "VmHWM:", "VmSize:", "VmPeak:"].map(|field| {
        status.lines().find_map(|s| s.strip_prefix(field)).unwrap()
            .split_ascii_whitespace().next().unwrap().parse().unwrap()
    })
}

fn fill(words: &mut [u16], mode: &str, [x, y]: Coord) {
    let code = match mode {
        "four" => (x + y) % 4,
        "unique" => x + 128 * y,
        _ => 0,
    };
    words.fill(19_121 + code as u16);
    words[0] = u16::MAX;
    words[PIXELS - 1] = 0;
}

fn pigment(i: usize) -> [u16; 4] {
    [937 + i as u16, 51_089, 1971, if i % 2 == 0 { 0 } else { 49151 }]
}

fn plane(i: usize) -> Tiles {
    let mut p = Tiles::default();
    let tile = Tile::from_pixels(vec![pigment(i); PIXELS]).unwrap();
    p.set([1, 1], Some(Arc::new(tile)));
    p
}

fn seed(path: &Path, edge: u32, layers: u32, mode: &str, ctx: &Context) {
    let mut doc = Document::new(edge, edge, Depth::Sixteen).unwrap();
    doc.active_mut().pixels = plane(0);
    for id in 2..=layers {
        let mut layer = Layer::empty(u64::from(id), "sparse");
        layer.visible = false;
        if id % 8 == 0 {
            layer.mask = Some(Tiles::default());
            layer.mask_default = 701 + id as u16;
        }
        doc.layers.push(layer);
    }
    let mut selection = Selection::new([edge; 2], BASE);
    let mut common = [const { None }; 4];
    for y in 1..edge / EDGE - 1 {
        for x in 1..edge / EDGE - 1 {
            let make = || {
                let mut values = vec![0; PIXELS];
                fill(&mut values, mode, [x, y]);
                Arc::new(SelectionPage::new(values).unwrap())
            };
            let k = if mode == "four" { (x + y) as usize % 4 } else { 0 };
            let page = if mode == "unique" { make() } else {
                Arc::clone(common[k].get_or_insert_with(make))
            };
            selection.set_shared_page([x, y], page).unwrap();
        }
    }
    doc.selection = Some(selection);
    checkpoint(path, &doc, None, 0, ctx).unwrap();
}

fn physical(s: &Selection) -> usize {
    s.shared_pages().map(|(_, p)| Arc::as_ptr(p)).collect::<HashSet<_>>().len()
}

// Full comparison against a separately generated page for every logical
// position, including implicit coverage and hidden RGB. Outside timings.
fn check(doc: &Document, edge: u32, layers: u32, mode: &str, revision: usize) -> u32 {
    assert_eq!(doc.dimensions(), [edge; 2]);
    assert_eq!(doc.depth, Depth::Sixteen);
    assert_eq!(doc.layers.len(), layers as usize);
    assert_eq!(doc.current_plane().len(), 1);
    let page = doc.current_plane().tile([1, 1]).unwrap();
    assert!(page.read_pixels().iter().all(|&word| word == pigment(revision)));
    for layer in doc.layers.iter().skip(1) {
        assert!(layer.pixels.is_empty() && !layer.visible);
        assert_eq!(layer.mask.is_some(), layer.id % 8 == 0);
        if layer.mask.is_some() { assert_eq!(layer.mask_default, 701 + layer.id as u16); }
    }
    let s = doc.selection.as_ref().unwrap();
    assert_eq!(s.size(), [edge; 2]);
    assert_eq!(s.base(), if mode == "invert" { !BASE } else { BASE });
    assert_eq!(s.value(0, 0), s.base());
    let side = edge / EDGE;
    assert_eq!(s.bytes(), (side as usize - 2).pow(2) * PIXELS * 2);
    let mut expected = vec![0; PIXELS];
    let mut crc = crc32fast::Hasher::new();
    crc.update(&s.base().to_le_bytes());
    for (key, words) in s.iter() {
        assert!(key.iter().all(|v| (1..side - 1).contains(v)));
        fill(&mut expected, mode, key);
        if mode == "pixel" && key == [2, 2] { expected[1] = 31337; }
        if mode == "invert" { for word in &mut expected { *word = !*word; } }
        assert!(words == expected.as_slice(), "selection mismatch at {key:?}");
        crc.update(bytemuck::cast_slice(&key));
        crc.update(bytemuck::cast_slice(words));
    }
    crc.finalize()
}

type Bank = Vec<(HistoryId, FrozenDocument)>;

fn park(editor: &mut Editor, spool: &Spool, bank: &mut Bank, ctx: &Context) -> u128 {
    let (key, snap) = editor.cold_snapshot(0).unwrap();
    let previous = bank.last().map(|(_, f)| f);
    let t = Instant::now();
    let frozen = spool.freeze_snapshot(snap, previous, LIMIT, ctx).unwrap();
    let elapsed = t.elapsed().as_micros();
    assert!(editor.park(key));
    bank.push((key, frozen));
    assert_eq!(editor.history_bytes(), 0);
    elapsed
}

#[test]
#[ignore = "One MD_A16_EDGE and MD_A16_MODE per isolated Linux process"]
fn cold_selection_round_trip() {
    let edge = std::env::var("MD_A16_EDGE").unwrap().parse::<u32>().unwrap();
    let mode = std::env::var("MD_A16_MODE").unwrap();
    let mode = mode.as_str();
    assert!(matches!(mode, "repeat" | "four" | "unique" | "split" | "pixel" | "invert"));
    let layers = match edge {
        4096 => 48,
        8192 => 128,
        16384 if matches!(mode, "repeat" | "four" | "pixel") => 256,
        _ => panic!("unsupported fixture"),
    };
    let count = (edge as usize / EDGE as usize - 2).pow(2);
    let dir = tempdir().unwrap();
    let path = dir.path().join("selection.mds");
    let ctx = Context::standalone();
    seed(&path, edge, layers, mode, &ctx);
    let t = Instant::now();
    let (mut doc, mut stamp) = load_with_limit(&path, LIMIT, &ctx).unwrap();
    let load_us = t.elapsed().as_micros();
    let mask = doc.selection.as_mut().unwrap();
    let loaded = physical(mask);
    assert_eq!(loaded, match mode { "unique" => count, "four" => 4, _ => 1 });
    match mode {
        "split" => {
            for x in 1..edge / EDGE - 1 {
                for y in 1..edge / EDGE - 1 {
                    mask.row_mut(x * EDGE, y * EDGE)[0] = u16::MAX;
                }
            }
        }
        "pixel" => mask.row_mut(2 * EDGE + 1, 2 * EDGE)[0] = 31337,
        "invert" => mask.invert(),
        _ => {}
    }
    let source = physical(mask);
    assert_eq!(source, match mode {
        "split" | "unique" | "invert" => count, "pixel" => 2, "four" => 4, _ => 1,
    });
    let token = mask.token();
    if matches!(mode, "split" | "pixel" | "invert") {
        stamp = checkpoint(&path, &doc, Some(&stamp), 0, &ctx).unwrap().stamp;
    }
    let crc = check(&doc, edge, layers, mode, 0);
    let [start_rss, _, start_vm, _] = memory();
    let spool = Spool::new(dir.path().join("history"), LIMIT as u64).unwrap();
    let mut bank = Bank::new();
    let mut editor = Editor::new(doc);
    let mut freeze_us = 0;
    for i in 1..=STEPS {
        editor.edit_plane("edit", plane(i), [[1, 1]].into_iter().collect()).unwrap();
        freeze_us += park(&mut editor, &spool, &mut bank, &ctx);
    }
    let first_disk = spool.used_bytes();
    let mut peak_disk = first_disk;
    let mut switch_us = [0u128; 2];
    let mut repark_us = 0;
    let mut same_root = 0;
    let mut charge = 0;
    for redo in [false, true] {
        for i in 1..=STEPS {
            let target = editor.waiting_for(redo).unwrap();
            let slot = bank.iter().position(|(id, _)| *id == target).unwrap();
            let (_, frozen) = bank.remove(slot);
            let t = Instant::now();
            let request = frozen.history_read(editor.doc());
            let bytes = request.restore_bytes();
            assert!(bytes >= count * PIXELS * 2 && bytes <= LIMIT);
            charge += bytes;
            let image = spool.restore_history(request, &ctx, bytes).unwrap();
            assert!(editor.resume_history(redo, target, image).unwrap());
            switch_us[usize::from(redo)] += t.elapsed().as_micros();
            drop(frozen);
            let revision = if redo { i } else { STEPS - i };
            assert_eq!(editor.revision(), revision as u64);
            same_root += usize::from(token.matches(editor.doc().selection.as_ref().unwrap()));
            assert_eq!(check(editor.doc(), edge, layers, mode, revision), crc);
            repark_us += park(&mut editor, &spool, &mut bank, &ctx);
            peak_disk = peak_disk.max(spool.used_bytes());
        }
    }
    assert_eq!(editor.history_cursor(), STEPS);
    assert_eq!(editor.history_len(), STEPS + 1);
    assert_eq!(editor.parked().count(), STEPS);
    let [held_rss, _, held_vm, _] = memory();
    let t = Instant::now();
    let save = save_with_limit(&path, editor.doc(), Some(&stamp), editor.revision(), LIMIT, &ctx).unwrap();
    let save_us = t.elapsed().as_micros();
    let stats = &save.stats;
    let bytes = fs::metadata(&path).unwrap().len();
    drop((editor, bank));
    spool.collect();
    assert_eq!(spool.used_bytes(), 0);
    let t = Instant::now();
    let (final_doc, reopened) = load_with_limit(&path, LIMIT, &ctx).unwrap();
    let reopen_us = t.elapsed().as_micros();
    assert_eq!(reopened.revision, STEPS as u64);
    assert_eq!(reopened.generation, stamp.generation + 1);
    assert_eq!(check(&final_doc, edge, layers, mode, STEPS), crc);
    let [_, peak_rss, _, peak_vm] = memory();
    eprintln!(
        "a16_history edge={edge} layers={layers} mode={mode} pages={count} loaded={loaded} source={source} \
         steps={STEPS} crc={crc} charge={charge} first_disk={first_disk} peak_disk={peak_disk} \
         same_root={same_root} shared_planes={} shared_tiles={} encoded={} written={} file={bytes} \
         load_us={load_us} freeze_us={freeze_us} undo_us={} redo_us={} repark_us={repark_us} \
         save_us={save_us} reopen_us={reopen_us} start_rss_kib={start_rss} held_rss_kib={held_rss} \
         peak_rss_kib={peak_rss} start_vm_kib={start_vm} held_vm_kib={held_vm} peak_vm_kib={peak_vm}",
        stats.shared_planes, stats.shared_tiles, stats.encoded_blocks, stats.written_bytes,
        switch_us[0], switch_us[1],
    );
}
