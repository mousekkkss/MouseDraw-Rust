use super::*;
use image::{DynamicImage, ImageBuffer, Rgba, RgbaImage};
use mousedraw_canvas::{Depth, Document, Editor, Selection, rgba16};
use std::fs;

const B: usize = 64 * MIB;

#[test]
fn stale_window_cannot_replace_more_recent_classification() {
    let (root, first, card) = workspace();
    let second = Library::new(root.path());
    let mut a = first.scan(&job()).unwrap().book;
    let mut b = second.scan(&job()).unwrap().book;
    a.mark(card.id()).star = true;
    first.save_book(&a).unwrap();
    b.mark(card.id()).hidden = true;
    assert!(second.save_book(&b).is_err());
    let live = second.scan(&job()).unwrap().book;
    assert!(live.marks[card.id()].star);
    assert!(!live.marks[card.id()].hidden);
}
fn job() -> Context {
    Context::standalone()
}
fn sample() -> Material {
    let img = RgbaImage::from_fn(2, 1, |x, _| {
        if x == 0 {
            Rgba([240, 40, 0, 255])
        } else {
            Rgba([0, 60, 210, 255])
        }
    });
    Material::from_image("边角 12", Kind::Pattern, DynamicImage::ImageRgba8(img)).unwrap()
}
fn workspace() -> (tempfile::TempDir, Library, Card) {
    let root = tempfile::tempdir().unwrap();
    let lib = Library::new(root.path());
    let card = lib.store(sample()).unwrap();
    (root, lib, card)
}

#[test]
fn old_header_preserves_original_and_native_classification() {
    let image = sample();
    let raw = image.encode().unwrap();
    assert_eq!(&raw[..8], b"MDMAT\x1a01");
    let n = u32::from_le_bytes(raw[8..12].try_into().unwrap()) as usize;
    let m: serde_json::Value = serde_json::from_slice(&raw[24..24 + n]).unwrap();
    assert_eq!(m["kind"], "image");
    assert_eq!(m["previewWidth"], 2);
    let restored = Material::decode(raw).unwrap();
    assert_eq!(restored.meta.kind, Kind::Pattern);
    assert_eq!(restored.original(), image.original());
}

#[test]
fn independent_legacy_fixture_and_bad_crc() {
    let image = sample();
    let source = image.original();
    let meta = serde_json::json!({
        "id":"sample-8","name":"合成","kind":"image","original":"demo","set":"手工",
        "category":"测试","ordinal":13,"width":2,"height":1,"previewWidth":2,"previewHeight":1,
        "tags":["测试","测试"],"format":"rgba","sha256":image.meta.sha256,"bytes":source.len()
    })
    .to_string();
    let mut data = b"MDMAT\x1a01".to_vec();
    for n in [meta.len(), source.len(), source.len(), 0] {
        data.extend_from_slice(&(n as u32).to_le_bytes());
    }
    data.extend_from_slice(meta.as_bytes());
    data.extend_from_slice(source);
    data.extend_from_slice(source);
    let crc = crc32fast::hash(&data[24..]);
    data[20..24].copy_from_slice(&crc.to_le_bytes());
    let parsed = Material::decode(data.clone()).unwrap();
    assert_eq!(parsed.meta.tags, ["测试"]);
    *data.last_mut().unwrap() ^= 1;
    assert!(Material::decode(data.clone()).is_err());
    let crc = crc32fast::hash(&data[24..]);
    data[20..24].copy_from_slice(&crc.to_le_bytes());
    assert!(Material::decode(data).is_err());
}
#[test]
fn no_traversal_or_allocation_by_declared_size() {
    let mut item = sample();
    item.meta.id = "../invalid".into();
    assert!(item.encode().is_err());
    let mut bytes = sample().encode().unwrap();
    bytes[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Material::decode(bytes).is_err());
    assert!(dimensions(8192, 8192).is_err());
    assert!(dimensions(17_000, 1).is_err());
}
#[test]
fn folder_tree_rejects_cycles_without_changing_book() {
    let mut b = Book::default();
    let a = b.folder(None, "", "动物").unwrap();
    let c = b.folder(None, &a, "图案").unwrap();
    let old = b.clone();
    assert!(b.folder(Some(&a), &c, "外层").is_err());
    assert_eq!(old, b);
    assert!(b.folder(None, &a, "图案").is_err());
    b.mark("test-id").folder = Some(c.clone());
    b.dissolve(&c);
    assert_eq!(b.marks["test-id"].folder.as_deref(), Some(a.as_str()));
}
#[test]
fn search_normalizes_width_and_matches_ancestors_and_whole_numbers() {
    let mut book = Book::default();
    let a = book.folder(None, "", "手绘").unwrap();
    let b = book.folder(None, &a, "图案").unwrap();
    let meta = sample().meta;
    let m = book.mark(&meta.id);
    m.folder = Some(b);
    m.tags = Some(tags("ＡＢＣ，蓝；蓝 abc"));
    m.star = true;
    let mut cards = [Card::new(meta, Origin::Local, 10, &book)];
    let mut q = Query {
        scope: Scope::Folder(a),
        text: "abc 手绘 １２".into(),
        tags: vec!["蓝".into()],
        ..Query::default()
    };
    assert_eq!(q.select(&cards), [0]);
    q.text = "边角 1".into();
    assert!(q.select(&cards).is_empty());
    assert_eq!(cards[0].keywords.len(), 2);
    book.mark(cards[0].id()).hidden = true;
    cards[0].update(&book);
    assert!(!Scope::Star.includes(&cards[0]));
    assert!(Scope::Hidden.includes(&cards[0]));
}
#[test]
fn corrupted_primary_uses_previous_book_and_keeps_damaged_bytes() {
    let (dir, lib, card) = workspace();
    let mut book = Book::default();
    book.mark(card.id()).star = true;
    lib.save_book(&book).unwrap();
    book.remember(card.id(), 47);
    lib.save_book(&book).unwrap();
    let index = dir.path().join("materials/分类.mdmaterials");
    fs::write(index, b"{broken").unwrap();
    let result = lib.scan(&job()).unwrap();
    assert!(result.recovered);
    assert!(
        result
            .cards
            .iter()
            .find(|c| c.id() == card.id())
            .unwrap()
            .favorite
    );
    lib.save_book(&result.book).unwrap();
    assert!(
        fs::read_dir(dir.path().join("materials"))
            .unwrap()
            .flatten()
            .any(|e| e.path().extension().is_some_and(|s| s == "damaged"))
    );
}
#[test]
fn collection_restores_selected_items_only_and_refuses_overwrite() {
    let (root, lib, card) = workspace();
    let mut b = Book::default();
    b.mark(card.id()).star = true;
    b.mark("unrelated-key").name = Some("未选项".into());
    b.layout = Some(serde_json::json!({"x":1}));
    let path = root.path().join("images.mdcollection");
    lib.export(
        &path,
        Export::Collection,
        std::slice::from_ref(&card),
        &b,
        B,
        &job(),
    )
    .unwrap();
    let before = fs::read(&path).unwrap();
    assert!(
        lib.export(
            &path,
            Export::Png,
            std::slice::from_ref(&card),
            &b,
            B,
            &job()
        )
        .is_err()
    );
    assert_eq!(before, fs::read(&path).unwrap());
    let other = Library::new(&root.path().join("second"));
    let result = other.import(&path, Kind::Image, B, &job()).unwrap();
    assert_eq!(result.cards.len(), 1);
    assert!(result.cards[0].favorite);
    assert!(result.book.layout.is_none());
    assert_eq!(result.book.marks.len(), 1);
    assert_eq!(
        other.load(&result.cards[0], B).unwrap().original(),
        lib.load(&card, B).unwrap().original()
    );
}
#[test]
fn unsafe_archive_is_rejected_before_publication() {
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};
    let (root, lib, card) = workspace();
    let path = root.path().join("bad.mdcollection");
    let mut z = ZipWriter::new(fs::File::create(&path).unwrap());
    z.start_file("分类.mdmaterials", SimpleFileOptions::default())
        .unwrap();
    z.write_all(&Book::default().encode().unwrap()).unwrap();
    z.start_file(
        format!("../{}.mdmaterial", card.id()),
        SimpleFileOptions::default(),
    )
    .unwrap();
    z.write_all(&sample().encode().unwrap()).unwrap();
    z.finish().unwrap();
    assert!(lib.import(&path, Kind::Image, B, &job()).is_err());
    assert_eq!(
        lib.scan(&job())
            .unwrap()
            .cards
            .iter()
            .filter(|c| c.origin == Origin::Local)
            .count(),
        1
    );
}
#[test]
fn sixteen_bit_capture_keeps_low_bytes_and_selection_alpha() {
    let mut doc = Document::new(129, 2, Depth::Sixteen).unwrap();
    let value = [1001, 2002, 6003, 65535];
    doc.active_mut().pixels.row_mut(128, 1, 129)[0] = value;
    let image = capture(&doc, Capture::Layer, true, B, &job()).unwrap();
    assert_eq!(image.as_rgba16().unwrap().get_pixel(0, 0).0, value);
    let mut select = Selection::new(doc.dimensions(), 0);
    select.row_mut(128, 1)[0] = 2048;
    doc.selection = Some(select);
    let masked = capture(&doc, Capture::Selection, false, B, &job()).unwrap();
    assert_eq!(
        masked.as_rgba16().unwrap().get_pixel(0, 0).0,
        [1001, 2002, 6003, 2048]
    );
}
#[test]
fn mirrored_pattern_is_seamless_and_single_undo_restores_canvas() {
    let (_dir, lib, c) = workspace();
    let mut editor = Editor::new(Document::new(6, 1, Depth::Sixteen).unwrap());
    let opts = Placement {
        repeat: Repeat::Mirror,
        origin: true,
        embed: true,
        ..Placement::default()
    };
    let next = insert(editor.doc().clone(), &lib, &[c], &opts, B, &job()).unwrap();
    let red = rgba16([240, 40, 0, 255]);
    let blue = rgba16([0, 60, 210, 255]);
    let layer = next.active_layer();
    assert_eq!(layer.pixels.row(0, 0, 6), [red, blue, blue, red, red, blue]);
    assert_eq!(
        Material::embedded(&next, B).unwrap().original(),
        sample().original()
    );
    editor
        .edit("置入", move |d| {
            *d = next;
            Ok(())
        })
        .unwrap();
    assert!(editor.undo());
    assert_eq!(editor.doc().layers.len(), 1);
    assert!(editor.doc().assets.is_empty());
}
#[test]
fn grid_partitions_odd_selection_without_crossing_edges() {
    let (_dir, lib, card) = workspace();
    let mut doc = Document::new(9, 3, Depth::Eight).unwrap();
    doc.selection = Some(Selection::rectangle(doc.dimensions(), [1, 1], [8, 2]));
    let opts = Placement {
        selection: true,
        arrange: Arrange::Grid,
        columns: 2,
        fit: Fit::Stretch,
        ..Placement::default()
    };
    let target = insert(doc, &lib, &[card.clone(), card], &opts, B, &job()).unwrap();
    assert_eq!(target.layers.len(), 4);
    assert!(target.layers.last().unwrap().mask.is_some());
    for x in 0..9 {
        let visible = target
            .layers
            .iter()
            .filter(|l| l.pixels.pixel(x, 1)[3] != 0)
            .count();
        assert_eq!(visible, usize::from((1..8).contains(&x)));
    }
}
#[test]
fn large_paper_rejected_before_allocating_canvas() {
    let (_dir, lib, card) = workspace();
    let doc = Document::new(16384, 16384, Depth::Sixteen).unwrap();
    let opts = Placement {
        repeat: Repeat::Tile,
        ..Placement::default()
    };
    assert!(insert(doc, &lib, &[card], &opts, B, &job()).is_err());
}
#[test]
fn transparent_channels_do_not_produce_color_fringes() {
    let root = tempfile::tempdir().unwrap();
    let lib = Library::new(root.path());
    let image = ImageBuffer::from_fn(2, 1, |x, _| {
        if x == 0 {
            Rgba([255, 0, 0, 255])
        } else {
            Rgba([0, 255, 0, 0])
        }
    });
    let card = lib
        .store(Material::from_image("测试", Kind::Image, DynamicImage::ImageRgba8(image)).unwrap())
        .unwrap();
    let options = Placement {
        fit: Fit::Stretch,
        ..Placement::default()
    };
    let doc = insert(
        Document::new(3, 1, Depth::Sixteen).unwrap(),
        &lib,
        &[card],
        &options,
        B,
        &job(),
    )
    .unwrap();
    assert_eq!(doc.active_layer().pixels.pixel(1, 0), [65535, 0, 0, 32768]);
}
#[test]
fn preview_texture_and_palette_are_bounded() {
    let (_dir, lib, c) = workspace();
    let preview = lib.preview(&c, 100, B, &job()).unwrap();
    assert_eq!(preview.palette.len(), 2);
    assert_eq!(preview.sample(0., 0.), Some([240, 40, 0, 255]));
    assert!(preview.sample(2., 0.).is_none());
    let tip = sample().texture(Tone::Color, false, false, B).unwrap();
    assert!(tip.rgb().is_some());
    let image = texture_image(&tip);
    assert_eq!(image.to_rgba8().get_pixel(0, 0).0, [240, 40, 0, 255]);
}
#[test]
fn bundled_recipes_and_ink_stroke_are_generated_offline() {
    let root = tempfile::tempdir().unwrap();
    let lib = Library::new(root.path());
    let report = lib.scan(&job()).unwrap();
    assert!(report.cards.iter().all(|c| c.origin == Origin::Stock));
    for item in report.cards {
        let p = lib.preview(&item, 120, B, &job()).unwrap();
        assert!(!p.palette.is_empty());
        assert!(p.width.max(p.height) <= 120);
    }
    let p = brush_preview(mousedraw_ink::Brush::default(), &job()).unwrap();
    assert!(p.pixels.chunks_exact(4).any(|c| c[3] > 0));
}
