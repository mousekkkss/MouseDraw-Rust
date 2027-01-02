use super::*;

#[test]
fn mix_verified_compressed_and_unproven_raw_pages_and_keep_every_read() {
    let tmp = tempdir().unwrap();
    let ctx = Context::standalone();
    let spool = Spool::new(tmp.path(), 1 << 20).unwrap();
    let mut doc = Document::new(3 * EDGE, EDGE, Depth::Sixteen).unwrap();
    let mut mask = Selection::new(doc.dimensions(), 0);
    let mut state = 0xa2c1_1241u32;
    let random: Vec<u16> = (0..PIXELS).map(|_| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as u16
    }).collect();
    let mut few = vec![713u16; PIXELS];
    few[41] = 62401;
    let all = [vec![54321; PIXELS], random, few];
    for (col, values) in all.iter().enumerate() {
        let page = SelectionPage::new(values.clone()).unwrap();
        mask.set_shared_page([col as u32, 0], Arc::new(page)).unwrap();
    }
    doc.selection = Some(mask);
    let bytes = 3 * PIXELS * 2;
    let archived = spool.freeze_history(&doc, None, bytes, &ctx).unwrap();
    let blocks = &archived.0.pages.0.selection;
    assert_eq!(blocks.len(), 3);
    for (xy, record) in blocks {
        assert_eq!(record.identity.proof.is_some(), xy[0] != 1);
    }
    let verify = |document: &Document| {
        let s = document.selection.as_ref().unwrap();
        assert_eq!(s.bytes(), bytes);
        for ([x, y], words) in s.iter() {
            assert_eq!(y, 0);
            assert!(words == &all[x as usize][..]);
        }
    };
    for _ in 0..2 {
        let (io, back) = count(|| archived.history_read(&doc).thaw_with_limit(&ctx, bytes).unwrap());
        assert_eq!((io.reads, io.decodes, io.read_bytes), (3, 1, archived.disk_bytes()));
        verify(&back);
    }
    // Mutating just one live page disconnects its weak witness.
    doc.selection.as_mut().unwrap().row_mut(2 * EDGE, 0)[41] ^= 1;
    let (io, back) = count(|| archived.thaw(&ctx).unwrap());
    assert_eq!((io.reads, io.decodes), (3, 2));
    verify(&back);
    drop((back, doc));
    let (io, cold) = count(|| archived.thaw(&ctx).unwrap());
    assert_eq!((io.reads, io.decodes), (3, 3));
    verify(&cold);
    let (io, warm) = count(|| archived.thaw(&ctx).unwrap());
    assert_eq!((io.reads, io.decodes), (3, 1));
    verify(&warm);
}

#[test]
fn damaged_payload_is_an_error_while_the_selection_page_is_live() {
    use std::io::Read;
    let tmp = tempdir().unwrap();
    let ctx = Context::standalone();
    let spool = Spool::new(tmp.path(), 1 << 20).unwrap();
    let doc = fixture(SMALL, "unique");
    let cap = Spool::restore_charge(&doc);
    let archived = spool.freeze_history(&doc, None, cap, &ctx).unwrap();
    let block = &archived.0.pages.0.selection[1].1;
    assert!(block.identity.proof.is_some());
    let witness = archived.thaw(&ctx).unwrap();
    let pos = SeekFrom::Start(block.offset + HEADER as u64);
    let mut byte = [0u8; 1];
    {
        let mut file = lock(&block.segment.file);
        file.seek(pos).unwrap();
        file.read_exact(&mut byte).unwrap();
        file.seek(pos).unwrap();
        file.write_all(&[byte[0] ^ 1]).unwrap();
    }
    assert!(archived.history_read(&doc).thaw_with_limit(&ctx, cap).is_err());
    assert!(archived.thaw(&ctx).is_err());
    check(&witness, SMALL, "unique");
    {
        let mut file = lock(&block.segment.file);
        file.seek(pos).unwrap();
        file.write_all(&byte).unwrap();
    }
    let (io, restored) = count(|| archived.thaw(&ctx).unwrap());
    assert_eq!((io.reads, io.decodes), (pages(SMALL), 0));
    check(&restored, SMALL, "unique");
}
