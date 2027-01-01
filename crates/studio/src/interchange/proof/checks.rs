use super::*;
#[cfg(target_os = "linux")]
mod postframe;

#[test]
fn bounded_growth_rewrite_and_seek_gaps_preserve_position_and_bytes_on_refusal() {
    for cap in [13, 129, (448 << 10) / 6] {
        let mut out = Limited { file: Cursor::new(Vec::new()), cap };
        let payload = vec![91; cap / 2 + 1];
        out.write_all(&payload).unwrap();
        out.write_all(&[82]).unwrap();
        assert!(out.file.get_ref().capacity() <= cap);
        out.seek(SeekFrom::Start(cap as u64 - 1)).unwrap();
        out.write_all(&[75]).unwrap();
        assert!(out.file.get_ref().capacity() <= cap);
        out.seek(SeekFrom::Start(1)).unwrap();
        out.write_all(&[1, 2]).unwrap();
        let expected = out.file.get_ref().clone();
        assert_eq!(expected.len(), cap);
        assert_eq!(expected[..4], [91, 1, 2, 91]);
        assert_eq!(expected[payload.len()], 82);
        assert!(expected[payload.len() + 1..cap - 1].iter().all(|&b| b == 0));
        assert_eq!(expected[cap - 1], 75);
        for pos in [cap as u64 - 1, u64::MAX] {
            out.seek(SeekFrom::Start(pos)).unwrap();
            assert!(out.write_all(&[3, 4]).is_err());
            assert_eq!(out.file.position(), pos);
            assert_eq!(out.file.get_ref(), &expected);
        }
    }
}

#[test]
fn encoded_native_png_proof_retains_the_original_preview_after_decoding() {
    let mut doc = Document::new(139, 79, Depth::Sixteen).unwrap();
    doc.paper = None;
    for (x, pixel) in [(0, [7, 19, 39, 0]), (127, [60117, 359, 3814, 22561]),
                       (128, [1, 3072, 63000, 65535])] {
        doc.active_mut().pixels.row_mut(x, 26, 139)[0] = pixel;
    }
    let key = Key { recipe: Batch::default(), index: 0, pair: true, full: true, edge: 139 };
    let shot = work(doc, key, 32 * MIB, &Work::standalone()).unwrap();
    assert_eq!(shot.size, [139, 79]);
    assert!(shot.bytes.is_some_and(|n| n > 0));
    let original = shot.original.unwrap();
    assert_eq!(shot.output.size, original.size);
    assert_eq!(shot.output.pixels, original.pixels);
}

#[test]
fn mapped_proof_matches_the_original_egui_conversion_at_all_alpha_values() {
    let mut doc = Document::new(256, 5, Depth::Sixteen).unwrap();
    doc.paper = None;
    for x in 0..256 {
        let v = x as u16 * 257;
        doc.active_mut().pixels.row_mut(x, 2, 256)[0] = [65535 - v, 17951, v, v];
    }
    let ctx = Work::standalone();
    for edge in [256, 129] {
        let settings = Settings::default();
        let raw = output::preview(&doc, &settings, edge, 8 * MIB, &ctx).unwrap();
        let expected = egui::ColorImage::from_rgba_unmultiplied(
            [raw.width as usize, raw.height as usize], &raw.rgba,
        );
        let mapped = image(&doc, &settings, edge, 8 * MIB, &ctx).unwrap();
        assert_eq!(mapped.size, expected.size);
        assert_eq!(mapped.pixels, expected.pixels);
    }
}

#[test]
fn proof_snapshot_refusal_releases_stale_textures_and_retry_refreshes_the_same_key() {
    let mut desk = Desk::new(PathBuf::new(), false, None);
    let doc = Document::new(31, 17, Depth::Sixteen).unwrap();
    desk.editor = mousedraw_canvas::Editor::new(doc);
    let revision = desk.editor.revision();
    let ctx = desk.context.clone();
    let key = Key { recipe: Batch::default(), index: 0, pair: true, full: false, edge: 31 };
    let old = ctx.load_texture("old-proof", egui::ColorImage::new([1, 1], C::BLACK),
        TextureOptions::LINEAR);
    let mut proof = Proof {
        key: Some(key.clone()), due: Some(Instant::now()),
        ready: Some(Ready { output: old.clone(), original: Some(old), name: String::new(),
            size: [1, 1], bytes: Some(1) }),
        ..Default::default()
    };
    // Deterministically inject the result of a refused layer-directory
    // reserve, without imposing an address limit on the normal test suite.
    proof.submit(&desk, key.clone(), None);
    assert!(proof.ready.is_none() && proof.due.is_none() && proof.task.is_none());
    assert_eq!(proof.ready().unwrap_err(), "校样预览内存不足，请直接导出");
    proof.refresh(&desk, &ctx, key.clone());
    assert!(proof.due.is_none() && proof.task.is_none() && proof.ready().is_err());

    proof.retry(&ctx);
    proof.refresh(&desk, &ctx, key.clone());
    assert!(proof.error.is_empty() && !proof.ready().unwrap());
    proof.due = Some(Instant::now());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        proof.refresh(&desk, &ctx, key.clone());
        if proof.ready().unwrap() { break; }
        assert!(Instant::now() < deadline, "proof retry did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    let ready = proof.ready.unwrap();
    assert_eq!(ready.size, [31, 17]);
    assert_eq!(ready.output.size(), [31, 17]);
    assert_eq!(ready.original.unwrap().size(), [31, 17]);
    assert_eq!(desk.editor.revision(), revision);
}
