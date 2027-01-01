//! Small counterexamples for the editor's extra uniform-page allowance.
//! Build the wire records explicitly so that identical pixels can have
//! different addresses and encodings, without writer deduplication.
use super::*;
use crate::block::{INDEX, ROOT, SLOT, THUMB_LIMIT, digest};
use crate::read::PageMode;
use mousedraw_canvas::tiles::BYTES;

fn append(file: &mut Vec<u8>, kind: u8, bytes: &[u8]) -> Block {
    let block = Block {
        at: file.len() as u64, kind, stored: bytes.len() as u32,
        raw: bytes.len() as u32, codec: 0, digest: digest(kind, bytes),
    };
    file.extend_from_slice(bytes);
    block
}

// Recompute both outer checksums even when a test forges a page descriptor.
fn grid(count: usize, edit: impl FnOnce(&mut Vec<u8>, &mut [Block])) -> (Vec<u8>, Vec<Block>) {
    let doc = Document::new(count as u32 * 128, 128, Depth::Sixteen).unwrap();
    let base = encode_embedded(&doc, CAP, &Context::standalone()).unwrap();
    let reader = Reader::new(Cursor::new(base)).unwrap();
    let mut manifest = reader.body;
    let mut head = reader.head;
    let mut file = vec![0; START as usize];
    let mut pages = Vec::new();
    for i in 0..count {
        let word = tint(i as u16).map(u16::to_le_bytes);
        let unit = word.as_flattened();
        pages.push(Block {
            at: file.len() as u64, kind: RGBA, stored: 8, raw: BYTES as u32, codec: 2,
            digest: digest(RGBA, &unit.repeat(PIXELS)),
        });
        file.extend_from_slice(unit);
    }
    edit(&mut file, &mut pages);
    let mut index = Vec::new();
    for (i, &block) in pages.iter().enumerate() {
        crate::directory::record(&mut index, [i as u32, 0], block);
    }
    manifest.layers[0].pixels.index = Some(append(&mut file, INDEX, &index));
    let root = crate::fields::encode(&manifest).unwrap().unwrap();
    head.root = append(&mut file, ROOT, &root);
    for slot in [0, STRIDE as usize] {
        file[slot..slot + SLOT].copy_from_slice(&head.wire());
    }
    (file, pages)
}

// Keep the complete reference charge (512 + 256) and cover allowance.
// Only the remaining full-page slots may be multiplied by four.
fn allowance(file: &[u8], slots: usize) -> usize {
    let reader = Reader::new(Cursor::new(file)).unwrap();
    let count = reader.body.layers[0].pixels.count();
    reader.summary().required_bytes - count * BYTES + count * 256 + 2 * THUMB_LIMIT + slots * BYTES
}

fn editable(file: &[u8], cap: usize) -> Result<Document> {
    Reader::new_with_limit(Cursor::new(file), cap)?
        .materialize_checked(cap, false, &Context::standalone(), PageMode::Editable)
        .map(|(doc, _, _)| doc)
}

#[test]
fn ordinary_codecs_keep_the_old_quota_even_if_every_decoded_pixel_is_identical() {
    for reverse in [false, true] {
        let (bytes, _) = grid(64, |file, pages| {
            let mut chunk = snap::raw::Encoder::new();
            for i in 0..32 {
                let block = &mut pages[if reverse { 63 - i } else { i }];
                let raw = block.read(&mut Cursor::new(file.as_slice())).unwrap();
                // Both legal codecs represent actual solid pixels. They
                // still pay for ordinary work, regardless of file order.
                if i == 0 {
                    *block = append(file, RGBA, &raw);
                } else {
                    let compressed = chunk.compress_vec(&raw).unwrap();
                    assert!(compressed.len() < raw.len());
                    block.codec = 1;
                    block.at = file.len() as u64;
                    block.stored = compressed.len() as u32;
                    file.extend_from_slice(&compressed);
                }
            }
        });
        let cap = allowance(&bytes, 8);
        let d = editable(&bytes, cap).unwrap();
        for i in 0..64 {
            assert_eq!(d.current_plane().pixel(i * 128 + 97, 91), tint(i as u16));
        }
        assert_eq!(editable(&bytes, cap - 1).err().as_deref(), Some(BUDGET));
    }
}

#[test]
fn only_the_editor_receives_extra_work_and_only_exact_aliases_are_free() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("limits.mds");
    let ctx = Context::standalone();
    let cap = 40 * BYTES; // exactly 160 independently verified cells
    let (bytes, _) = grid(161, |_, pages| pages[160] = pages[3]);
    fs::write(&path, &bytes).unwrap();
    let (d, _) = load_for_editing(&path, cap, &ctx).unwrap();
    let page = |x| d.current_plane().tile([x, 0]).unwrap();
    assert!(Arc::ptr_eq(page(3), page(160)));
    assert_eq!(load_for_editing(&path, cap - 1, &ctx).err().as_deref(), Some(BUDGET));
    assert!(load_version_for_editing(&path, 1, cap, &ctx).is_ok());
    assert_eq!(load_with_limit(&path, cap, &ctx).err().as_deref(), Some(BUDGET));
    assert_eq!(load_version_with_limit(&path, 1, cap, &ctx).err().as_deref(), Some(BUDGET));
    assert_eq!(load_for_placement(&path, cap, &ctx).err().as_deref(), Some(BUDGET));
    assert_eq!(decode_with_limit(&bytes, cap, &ctx).err().as_deref(), Some(BUDGET));
    assert_eq!(recover_with_limit(&path, cap, &ctx).err().as_deref(), Some(BUDGET));
    let mut reader = Reader::open(&path).unwrap();
    assert_eq!(reader.read_layer(d.active, cap, &ctx).err().as_deref(), Some(BUDGET));
    assert_eq!(reader.materialize_checked(cap, true, &ctx, PageMode::Editable)
        .err().as_deref(), Some(BUDGET));
    // Placement keeps its old fourfold allowance rather than dropping
    // down to the strict reader's fully expanded limit.
    let imported = allowance(&bytes, 40);
    assert_eq!(load_for_placement(&path, imported - 1, &ctx).err().as_deref(), Some(BUDGET));
    assert!(load_for_placement(&path, imported, &ctx).is_ok());
    assert_eq!(load_with_limit(&path, imported, &ctx).err().as_deref(), Some(BUDGET));
    assert_eq!(fs::read(&path).unwrap(), bytes);

    let (copies, _) = grid(161, |file, pages| {
        let first = pages[3].at as usize;
        file.copy_within(first..first + 8, pages[160].at as usize);
        pages[160].digest = pages[3].digest;
    });
    assert_eq!(editable(&copies, cap).err().as_deref(), Some(BUDGET));
    let larger = editable(&copies, cap + BYTES).unwrap();
    let plane = larger.current_plane();
    assert!(!Arc::ptr_eq(plane.tile([3, 0]).unwrap(), plane.tile([160, 0]).unwrap()));
    assert_eq!(plane.pixel(160 * 128, 0), tint(3));
}

#[test]
fn hidden_rgb_in_a_second_physical_copy_must_pass_full_verification() {
    // The extra slots are still active after 32 pages, so the second
    // physical copy also exercises the grouped solid representation.
    let (mut bytes, pages) = grid(64, |file, pages| {
        let first = pages[0].at as usize;
        file.copy_within(first..first + 8, pages[39].at as usize);
        pages[39].digest = pages[0].digest;
    });
    let cap = allowance(&bytes, 4);
    assert_eq!(editable(&bytes, cap).unwrap().current_plane().pixel(39 * 128, 0), tint(0));
    bytes[pages[39].at as usize] ^= 1;
    let error = editable(&bytes, cap).err().unwrap();
    assert!(error.contains(DAMAGED), "{error}");
    let (short, _) = grid(64, |_, pages| pages[39].stored = 7);
    assert_eq!(editable(&short, allowance(&short, 4)).err().as_deref(), Some(INVALID));
}

#[test]
fn cancelling_an_extra_solid_read_never_starts_the_next_page() {
    let (bytes, pages) = grid(64, |_, _| {});
    let cap = allowance(&bytes, 4);
    let stop = Arc::new(AtomicBool::new(false));
    let ctx = Context::from_stop(stop.clone());
    let mut r = Reader::new(Source {
        bytes: Cursor::new(bytes), fault: Some(pages[39].at), stop: Some(stop),
    }).unwrap();
    let error = r.materialize_checked(cap, false, &ctx, PageMode::Editable).err().unwrap();
    assert_eq!(error, ctx.checkpoint().unwrap_err());
    assert_eq!(r.input.bytes.position(), pages[39].end().unwrap());
    let (again, _, _) = r.materialize_checked(cap, false, &Context::standalone(), PageMode::Editable).unwrap();
    assert_eq!(again.current_plane().pixel(40 * 128, 0), tint(40));
}

#[test]
fn extra_solid_work_never_pays_for_retained_dense_pixels() {
    let (bytes, _) = grid(64, |file, pages| {
        let mut state = 37u32;
        for block in &mut pages[56..] {
            let mut raw = vec![0; BYTES];
            for word in raw.chunks_exact_mut(4) {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                word.copy_from_slice(&state.to_le_bytes());
            }
            *block = append(file, RGBA, &raw);
        }
    });
    // 16 ordinary work slots suffice for eight dense records plus eight
    // solids. The actual pixel bytes still exceed two retained pages.
    assert_eq!(editable(&bytes, allowance(&bytes, 4)).err().as_deref(), Some(BUDGET));
    let d = editable(&bytes, allowance(&bytes, 11)).unwrap();
    assert!(d.current_plane().iter().map(|(_, t)| t.buffer_bytes()).sum::<usize>() >= 8 * BYTES);
}
