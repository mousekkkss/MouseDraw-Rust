use super::*;
use crate::{Kind, Library};
use image::{Rgb, RgbImage, Rgba};
use mousedraw_canvas::Brush;
use std::sync::{Arc, atomic::AtomicBool};

const BUDGET: usize = 18 * MIB;

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let img = DynamicImage::ImageRgba8(RgbaImage::from_pixel(w, h, Rgba(rgba)));
    codec::png(&img).unwrap()
}

#[test]
fn indexed_entries_have_distinct_images_and_only_the_first_can_use_the_single_file_key() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let ctx = Context::standalone();
    let hash = digest(b"synthetic pack");
    let first = format!("{hash}-0");
    let second = format!("{hash}-1");
    let catalog = Library::new(data);
    let cyan = png(2, 7, [4, 176, 237, 255]);
    save_legacy_preview(data, &hash, &cyan, BUDGET, &ctx).unwrap();
    let show = |key: &str| {
        catalog.brush_preview(key, Brush::default(), 300, BUDGET, &ctx).unwrap()
    };
    let standalone = show(&first);
    assert_eq!((standalone.width, standalone.height), (2, 7));
    assert_eq!(standalone.sample(0.2, 0.3), Some([4, 176, 237, 255]));
    assert!(read(&data.join("materials"), &second, 300, BUDGET, &ctx).unwrap().is_none());
    let stroke = show(&second);
    assert_eq!((stroke.width, stroke.height), (300, 108));

    let pink = png(7, 2, [230, 62, 150, 210]);
    let prepared = PreparedPreview::new(&pink, BUDGET, &ctx).unwrap();
    assert!(prepared.memory() > 0);
    prepared.store(data, &second, &ctx).unwrap();
    prepared.store(data, &second, &ctx).unwrap();
    assert!(save_legacy_preview(data, &second, &cyan, BUDGET, &ctx).is_err());
    assert_eq!(show(&second).sample(0., 0.), Some([230, 62, 150, 210]));
    assert_eq!(show(&first).width, 2);
    prepared.store(data, &first, &ctx).unwrap();
    assert_eq!(show(&first).width, 7);
    assert_eq!(show(&hash).width, 2);
    assert!(catalog.scan(&ctx).unwrap().cards.iter().all(|c| c.origin != crate::Origin::Local));
}

#[test]
fn authored_image_survives_serialization_while_placement_uses_the_original() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Library::new(dir.path());
    let ctx = Context::standalone();
    let bytes = png(8, 2, [170, 22, 4, 226]);
    let mut item = Material::from_bytes("合成图案", Kind::Tip, bytes.clone(), BUDGET).unwrap();
    let id = item.meta.id.clone();
    let img = RgbaImage::from_fn(2, 5, |x, _| Rgba([248, 250, 251, if x == 0 { 0 } else { 220 }]));
    let thumb = codec::png(&DynamicImage::ImageRgba8(img)).unwrap();
    item.set_legacy_preview(&thumb, None, BUDGET, &ctx).unwrap();
    assert!(item.meta.preview_dark);
    let before = item.encode().unwrap();
    assert!(item.set_legacy_preview(b"broken", Some(false), BUDGET, &ctx).is_err());
    assert_eq!(item.encode().unwrap(), before);
    let mut item = Material::decode(before).unwrap();
    assert_eq!(item.meta.id, id);
    assert_eq!(item.meta.sha256, digest(&bytes));
    assert_eq!(item.original(), bytes.as_slice());
    item.set_legacy_preview(&thumb, Some(false), BUDGET, &ctx).unwrap();
    assert!(!item.meta.preview_dark);
    let card = catalog.store(item).unwrap();
    assert_eq!((card.meta.width, card.meta.height), (8, 2));
    assert_eq!((card.meta.preview_width, card.meta.preview_height), (2, 5));
    let tile = catalog.preview(&card, 300, BUDGET, &ctx).unwrap();
    let detail = catalog.preview(&card, 960, BUDGET, &ctx).unwrap();
    assert_eq!((tile.width, tile.height), (2, 5));
    assert!(tile.needs_dark_background());
    assert_eq!(tile.sample(0.8, 0.), Some([248, 250, 251, 220]));
    assert_eq!((detail.width, detail.height), (8, 2));
    assert_eq!(detail.sample(0.8, 0.), Some([170, 22, 4, 226]));
}

#[test]
fn swapped_or_corrupt_binding_cannot_show_another_brush_and_cancellation_never_renders() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let root = data.join("materials");
    let ctx = Context::standalone();
    let off = Context::from_stop(Arc::new(AtomicBool::new(true)));
    let hash = digest(b"example");
    let key = format!("{hash}-3");
    let other = format!("{hash}-4");
    let bytes = png(3, 2, [20, 30, 42, 255]);
    let prepared = PreparedPreview::new(&bytes, BUDGET, &ctx).unwrap();
    assert!(PreparedPreview::new(&bytes, BUDGET, &off).is_err());
    assert!(prepared.store(data, &key, &off).is_err());
    for suffix in ["-1/../2", "-+1", "-01", "-4294967296", "-", ".png", ":bad"] {
        assert!(prepared.store(data, &format!("{hash}{suffix}"), &ctx).is_err());
    }
    assert!(prepared.store(data, "../example", &ctx).is_err());
    assert!(!root.exists());
    prepared.store(data, &key, &ctx).unwrap();
    let path = |id: &str| root.join("previews").join(format!("{id}.preview"));
    fs::copy(path(&key), path(&other)).unwrap();
    assert!(read(&root, &other, 300, BUDGET, &ctx).is_err());
    assert!(read(&root, &key, 300, 128, &ctx).is_err());
    let catalog = Library::new(data);
    fs::write(path(&key), b"partial").unwrap();
    let fallback = catalog.brush_preview(&key, Brush::default(), 300, BUDGET, &ctx).unwrap();
    assert_eq!(fallback.pixels, crate::brush_preview(Brush::default(), &ctx).unwrap().pixels);
    assert!(catalog.brush_preview(&key, Brush::default(), 300, BUDGET, &off).is_err());
    assert_eq!(fs::read(path(&key)).unwrap().as_slice(), b"partial");
}

#[test]
fn other_raster_formats_are_normalized_and_invalid_sizes_never_reach_storage() {
    let ctx = Context::standalone();
    let rgb = DynamicImage::ImageRgb8(RgbImage::from_pixel(7, 3, Rgb([38, 57, 61])));
    for format in [ImageFormat::Jpeg, ImageFormat::WebP] {
        let mut bytes = Cursor::new(Vec::new());
        rgb.write_to(&mut bytes, format).unwrap();
        let data = PreparedPreview::new(bytes.get_ref(), BUDGET, &ctx).unwrap();
        assert_eq!(image::guess_format(&data.png).unwrap(), ImageFormat::Png);
        let image = codec::decode(&data.png, BUDGET).unwrap();
        assert_eq!((image.width(), image.height()), (7, 3));
    }
    let too_wide = png(4097, 1, [255; 4]);
    assert!(PreparedPreview::new(&too_wide, BUDGET, &ctx).is_err());
    let large = png(2048, 8, [128; 4]);
    assert!(PreparedPreview::new(&large, 2048, &ctx).is_err());
    let cap = PreparedPreview::new(&large, BUDGET, &ctx).unwrap();
    let resized = codec::decode(&cap.png, BUDGET).unwrap();
    assert_eq!((resized.width(), resized.height()), (1024, 4));
}

#[test]
fn transparent_hidden_rgb_does_not_tint_resized_white_ink() {
    let img = RgbaImage::from_fn(2, 2, |x, _| {
        Rgba(if x == 0 { [240, 0, 0, 0] } else { [255, 255, 255, 255] })
    });
    let thumb = codec::png(&DynamicImage::ImageRgba8(img.clone())).unwrap();
    let tiny = scale(img, 1);
    let [r, g, b, a] = tiny.get_pixel(0, 0).0;
    assert_eq!([r, g, b], [255; 3]);
    assert!((127..=128).contains(&a));
    assert!(light_ink(tiny.as_raw()));
    let dir = tempfile::tempdir().unwrap();
    let catalog = Library::new(dir.path());
    let ctx = Context::standalone();
    let mut item = Material::from_bytes("白色笔尖", Kind::Tip, thumb.clone(), BUDGET).unwrap();
    item.set_legacy_preview(&thumb, None, BUDGET, &ctx).unwrap();
    let card = catalog.store(item).unwrap();
    let shown = catalog.preview(&card, 1, BUDGET, &ctx).unwrap();
    assert_eq!(shown.pixels.as_slice(), tiny.as_raw().as_slice());
}

#[test]
#[cfg(unix)]
fn preview_folder_may_not_redirect_reads_or_writes() {
    let dir = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let root = dir.path().join("materials");
    fs::create_dir(&root).unwrap();
    std::os::unix::fs::symlink(external.path(), root.join("previews")).unwrap();
    let key = digest(b"synthetic");
    let ctx = Context::standalone();
    let bytes = png(1, 2, [25, 46, 31, 255]);
    assert!(save_legacy_preview(dir.path(), &key, &bytes, BUDGET, &ctx).is_err());
    assert!(read(&root, &key, 300, BUDGET, &ctx).is_err());
    assert_eq!(fs::read_dir(external.path()).unwrap().count(), 0);
}
