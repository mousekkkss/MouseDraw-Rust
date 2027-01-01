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
