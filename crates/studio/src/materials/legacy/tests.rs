use super::*;
use mousedraw_ink::{Brush, Texture};
use mousedraw_materials::{Kind, Material, Origin, texture_image};
use serde_json::{Value, json};
use std::{fs::File, io::Write, path::PathBuf, sync::{Arc, atomic::AtomicBool}};
use zip::{ZipWriter, write::SimpleFileOptions};

const MEMORY: usize = 64 * MIB;

fn png(alpha: u8) -> Vec<u8> {
    let tex = Texture::new(2, 1, vec![u16::from(alpha) * 257, 24_765]).unwrap();
    Material::from_image("样本", Kind::Tip, texture_image(&tex)).unwrap().original().to_vec()
}

#[derive(Default)]
struct Archive(Vec<(String, Vec<u8>)>);

impl Archive {
    fn add(&mut self, path: &str, bytes: &[u8]) {
        self.0.push((path.to_string(), bytes.to_vec()));
    }
    fn json(&mut self, name: &str, data: Value) {
        self.add(name, &serde_json::to_vec(&data).unwrap());
    }
    fn save(self, dir: &Path) -> PathBuf {
        let path = dir.join("migration.zip");
        let mut writer = ZipWriter::new(File::create(&path).unwrap());
        for (name, raw) in self.0 {
            writer.start_file(name, SimpleFileOptions::default()).unwrap();
            writer.write_all(&raw).unwrap();
        }
        writer.finish().unwrap();
        path
    }
}

fn picture(id: &str, raw: &[u8], thumb: &[u8]) -> Value {
    json!({
        "id":id, "kind":"tip", "name":"试验笔尖", "set":"样张", "category":"纹理",
        "tags":["浅色","浅色","纹理"], "ordinal":3, "format":"mask",
        "width":2, "height":1, "sha256":digest(raw), "bytes":raw.len(),
        "previewWidth":2, "previewHeight":1, "previewDark":true, "previewHash":digest(thumb)
    })
}

#[test]
fn split_archives_keep_original_sixteen_bit_plane_and_distinct_preview() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let lib = Library::new(dir);
    let ctx = Context::standalone();
    let (original, preview) = (png(11), png(219));
    let records = json!({"version":1, "records":[
        picture("fake-item-one", &original, &preview),
        picture("fake-item-two", &original, &preview)
    ]});
    for id in ["fake-item-two", "fake-item-one", "fake-item-one"] {
        let mut zip = Archive::default();
        zip.json(r"Assets\materials\catalog.json", records.clone());
        zip.add(&format!("Assets/materials/image/{id}.png"), &original);
        zip.add(&format!("Assets/materials/preview/{id}.png"), &preview);
        let out = import(&lib, dir, &zip.save(dir), MEMORY, &ctx).unwrap();
        assert_eq!(out.collection.cards.len(), 1);
        assert_eq!((out.previews, out.skipped), (0, 0));
        let card = &out.collection.cards[0];
        assert_eq!(card.id(), id);
        assert_eq!(card.kind, Kind::Tip);
        assert_eq!(card.meta.tags.len(), 2);
        assert!(card.meta.preview_dark);
        assert_eq!(lib.load(card, MEMORY).unwrap().original(), original.as_slice());
        assert_eq!(lib.preview(card, 300, MEMORY, &ctx).unwrap().pixels[3], 219);
        assert_eq!(lib.preview(card, 640, MEMORY, &ctx).unwrap().pixels[3], 11);
    }
    assert_eq!(lib.scan(&ctx).unwrap().cards.iter().filter(|c| c.origin == Origin::Local).count(), 2);
}

#[test]
fn exact_bundle_slots_receive_catalogue_images_without_importing_a_single_preset() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let lib = Library::new(dir);
    let ctx = Context::standalone();
    let mut zip = Archive::default();
    let mut catalog = Vec::new();
    let mut brushes = Vec::new();
    let mut aliases = Vec::new();
    let mut slots = Vec::new();
    for n in 0..121u32 {
        let brush = format!("fixture {n}").into_bytes();
        let thumb = png((n + 10) as u8);
        let source = digest(&brush);
        let (group, index) = if n < 87 {
            let mid = 10_000 + n;
            let path = format!("downloads/preview/{mid}.png");
            zip.add(&format!("Assets/{path}"), &thumb);
            // Both full packages and preview-only imports must work.
            if n % 2 == 0 {
                zip.add(&format!("Assets/downloads/brush/{mid}.mdbrush"), &brush);
            }
            catalog.push(json!({"type":"brush","mid":mid,"preview":format!("./{path}"),
                "sha256":digest(&thumb),"size":thumb.len()}));
            brushes.push(json!({"mid":mid,"sha256":source,"size":brush.len()}));
            (n % 7, n / 7)
        } else {
            zip.add(&format!("Assets/prbr/fixture-{n}.prbr"), &brush);
            zip.add(&format!("Assets/prbr/fixture-{n}.png"), &thumb);
            (7, n - 87)
        };
        let pack = digest(format!("bundle-{group}").as_bytes());
        aliases.push(json!({"source":source, "pack":pack, "index":index}));
        slots.push((format!("{pack}-{index}"), (n + 10) as u8));
    }
    zip.json("Assets/downloads/brushes.json", json!(brushes));
    zip.json("Assets/downloads/catalog.json", json!({"version":1,"records":catalog}));
    zip.json("preview-map.json", json!({"version":1,"records":aliases}));
    let out = import(&lib, dir, &zip.save(dir), MEMORY, &ctx).unwrap();
    assert!(out.collection.cards.is_empty());
    assert_eq!((out.previews, out.skipped), (121, 0));
    for (key, expected) in slots {
        let preview = lib.brush_preview(&key, Brush::default(), 300, MEMORY, &ctx).unwrap();
        assert_eq!((preview.width, preview.height, preview.pixels[3]), (2, 1, expected));
    }
    assert!(!lib.scan(&ctx).unwrap().cards.iter().any(|c| c.origin == Origin::Local));
}

#[test]
fn mapping_is_optional_but_ambiguity_or_wrong_fingerprints_do_not_publish() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let lib = Library::new(dir);
    let ctx = Context::standalone();
    let original = png(33);
    let preview = png(75);
    let pack = digest(b"pack");
    let source = digest(b"individual");
    for fault in ["invalid-preview", "alias-collision", "broken-source", "mismatched-file"] {
        let mut zip = Archive::default();
        zip.add("decals/image/test-row.png", &original);
        zip.add("decals/preview/test-row.png", &preview);
        zip.json("decals/catalog.json", json!({"version":1,"records":[
            picture("test-row",&original,&preview)
        ]}));
        zip.add("prbr/test.prbr", b"individual");
        zip.add("prbr/test.png", if fault == "invalid-preview" { b"broken" } else { &preview });
        match fault {
            "alias-collision" => zip.json("preview-map.json", json!({"version":1,"records":[
                {"pack":pack,"source":source,"index":0},
                {"pack":pack,"source":digest(b"other"),"index":0}
            ]})),
            "broken-source" => zip.json("prbr/catalog.json", json!([{"id":"test","hash":"../x"}])),
            "mismatched-file" => zip.json("prbr/catalog.json", json!([{"id":"test","hash":pack}])),
            _ => {}
        }
        assert!(import(&lib, dir, &zip.save(dir), MEMORY, &ctx).is_err(), "{fault}");
        assert!(!dir.join("materials").exists());
    }
    let mut plain = Archive::default();
    plain.add("archive/prbr/test.png", &preview);
    plain.add("archive/prbr/test.prbr", b"individual");
    let path = plain.save(dir);
    for _ in 0..2 {
        assert_eq!(import(&lib, dir, &path, MEMORY, &ctx).unwrap().previews, 1);
    }
    let key = format!("{source}-0");
    let thumb = lib.brush_preview(&key, Brush::default(), 300, MEMORY, &ctx).unwrap();
    assert_eq!(thumb.pixels[3], 75);
}

#[test]
fn unsafe_zip_names_duplicates_cancellation_and_low_memory_do_not_create_files() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let lib = Library::new(dir);
    let ctx = Context::standalone();
    for bad in ["../prbr/test.png", "C:/prbr/test.png", "PRBR/TEST.PNG", "x/prbr/test.png"] {
        let mut zip = Archive::default();
        zip.add("prbr/test.png", &png(19));
        zip.add("prbr/test.prbr", b"test");
        zip.add(bad, &png(99));
        let path = zip.save(dir);
        assert!(import(&lib, dir, &path, MEMORY, &ctx).is_err(), "{bad}");
    }
    let mut zip = Archive::default();
    zip.add("prbr/test.png", &png(49));
    zip.add("prbr/test.prbr", b"fixture");
    let path = zip.save(dir);
    let stopped = Context::from_stop(Arc::new(AtomicBool::new(true)));
    assert!(import(&lib, dir, &path, MEMORY, &stopped).is_err());
    assert!(import(&lib, dir, &path, 1024, &ctx).is_err());
    assert!(!dir.join("materials").exists());
}

#[test]
fn guarded_handoff_keeps_bundle_suffixes_and_only_supplies_each_hash_once() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let lib = Library::new(dir);
    let ctx = Context::standalone();
    let mut archive = Archive::default();
    let native = serde_json::to_vec(&json!([{"name":"合成画笔","size":23,"tip":"round"}])).unwrap();
    let compressed = b"opaque application bundle fixture";
    archive.add("Assets/packs/a.JSON", &native);
    archive.add("Assets/packs/again.json", &native);
    archive.add("Assets/packs/b.przp", compressed);
    archive.json("preview-map.json", json!({"version":1,"records":[
        {"source":digest(b"first"), "pack":digest(&native), "index":0},
        {"source":digest(b"second"), "pack":digest(compressed), "index":0}
    ]}));
    let out = import(&lib, dir, &archive.save(dir), MEMORY, &ctx).unwrap();
    assert_eq!(out.packs.len(), 2);
    let mut temporary = Vec::new();
    for bundle in &out.packs {
        let path = bundle.path.to_path_buf();
        assert_eq!(path.parent(), Some(dir));
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(digest(&bytes), bundle.hash);
        if bytes == native {
            assert_eq!(path.extension().unwrap(), "json");
            let name = path.file_name().unwrap().to_str().unwrap();
            let presets = mousedraw_brushio::import(name, &bytes).unwrap();
            assert_eq!(presets.len(), 1);
            assert_eq!(presets[0].brush.size, 23.);
        } else {
            assert_eq!(path.extension().unwrap(), "przp");
            assert_eq!(bytes.as_slice(), compressed.as_slice());
        }
        temporary.push(path);
    }
    drop(out);
    assert!(temporary.iter().all(|path| !path.exists()));
}

#[test]
fn unexpected_or_excess_bundles_are_dropped_before_any_publish() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let lib = Library::new(dir);
    for count in [1, 17] {
        let mut archive = Archive::default();
        for slot in 0..count {
            archive.add(&format!("packs/preset-{slot}.json"), b"[]");
        }
        let expected = if count == 1 { digest(b"modified") } else { digest(b"[]") };
        archive.json("preview-map.json", json!({"version":1,"records":[
            {"source":digest(b"source"),"pack":expected,"index":0}
        ]}));
        let path = archive.save(dir);
        assert!(import(&lib, dir, &path, MEMORY, &Context::standalone()).is_err());
        assert_eq!(dir.read_dir().unwrap().count(), 1);
    }
}
