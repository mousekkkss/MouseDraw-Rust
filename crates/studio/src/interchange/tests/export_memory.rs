//! A real directory allocation failure in the picker response. No allocator
//! hook, no changes to the parent test runner or the render scheduler.
use super::*;
#[path = "../../../../output/src/tests/boundary.rs"]
mod boundary;

#[test]
#[ignore = "Linux address-space limit in a fresh export picker process"]
fn export_snapshot_pressure() {
    const NAME: usize = 8 << 20;
    const COLOR: [u16; 4] = [17, 30001, 65522, 65535];
    let case = boundary::Case {
        test: "interchange::tests::export_memory::export_snapshot_pressure",
        name: "export_snapshot_tight",
        headroom: 2 << 20,
        request: NAME,
        file: Some("retry.png"),
        allow_refusal: false,
        pixels: 18 * 13,
        icc: 0,
    };
    case.run(
        || {
            let mut d = Desk::new(PathBuf::new(), false, None);
            d.gallery.open = false;
            d.editor = mousedraw_canvas::Editor::new(Document::new(18, 13, Depth::Sixteen).unwrap());
            d.editor.edit("ink", |doc| {
                doc.paper = None;
                doc.active_mut().name = "x".repeat(NAME);
                doc.active_mut().pixels.row_mut(2, 1, 18)[0] = COLOR;
                Ok(())
            }).unwrap();
            d.delivery("quick");
            assert!(matches!(d.requests.pop(), Some(Request::SaveAs { .. })));
            // Drop this disposable mapping only after the attempted export.
            // The retry then has room without raising the process limit.
            let spare = std::hint::black_box(vec![0u8; 64 << 20]);
            (d, spare)
        },
        |(mut d, spare)| {
            let revision = d.editor.revision();
            let dir = std::env::current_dir().unwrap();
            assert!(d.interchange_save(Some(dir.join("first.png"))));
            drop(spare);
            assert!(d.interchange.problem.as_deref().is_some_and(|s| s.contains("内存")));
            assert!(d.interchange.selected.is_none() && !d.interchange.busy());
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
            assert!(d.editor.unsaved() && d.editor.can_undo());
            assert_eq!(d.editor.doc().active_layer().name.len(), NAME);
            assert_eq!(d.editor.doc().current_plane().pixel(2, 1), COLOR);
            assert!(d.interchange_back());

            d.delivery("quick");
            assert!(matches!(d.requests.pop(), Some(Request::SaveAs { .. })));
            assert!(d.interchange_save(Some(dir.join("retry.png"))));
            let started = Instant::now();
            while d.interchange.busy() {
                assert!(started.elapsed() < Duration::from_secs(15));
                std::thread::sleep(Duration::from_millis(2));
                d.tick_interchange();
            }
            assert!(d.interchange.problem.is_none(), "{:?}", d.interchange.problem);
            assert_eq!(d.editor.revision(), revision);
            assert!(d.editor.unsaved() && d.editor.can_undo());
            true
        },
        |path| {
            let doc = mousedraw_interchange::open(path, 48 << 20, &Work::standalone()).unwrap().doc;
            assert_eq!(doc.depth, Depth::Sixteen);
            assert_eq!(doc.layers[0].pixels.pixel(2, 1), COLOR);
        },
    );
}
