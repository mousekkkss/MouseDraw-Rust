//! Every fixture is synthetic. No project, brush or machine-specific data.
use super::*;
use crate::block::{self, RGBA, START, STRIDE};
use mousedraw_canvas::{Blend, Depth, Layer, Selection, Tiles};
use std::{
    fs::{self, OpenOptions},
    io::{Cursor, Read, Seek, SeekFrom, Write},
    path::Path,
};
use tempfile::tempdir;
mod extended;
mod listing;
mod layered;
pub(crate) mod load_profile;
mod io_pressure;
mod protection;
mod rebind;
mod incomplete;
#[cfg(any(target_os = "linux", windows))]
pub(crate) mod termination;
mod reservation;
pub(crate) mod repack_map;
pub(crate) mod save_buffers;
pub(crate) mod raw_blocks;
pub(crate) mod selection_cache;
mod selection_history;
mod selection_pages;
mod shared;
mod stamp_cost;
mod styled;

fn scene() -> Document {
    let mut d = Document::new(257, 129, Depth::Sixteen).unwrap();
    d.dpi = 321.125;
    d.paper = Some([17, 33, 511, 45901]);
    d.metadata
        .insert("test".into(), Arc::from(r#" { "raw" : 0.00010 } "#));
    d.assets
        .insert("odd/name".into(), Arc::from([0u8, 2, 0, 3, 4]));
    d.assets.insert("empty".into(), Arc::from([]));
    let mut g = Layer::empty(2, "组");
    g.group = true;
    g.passthrough = true;
    g.expanded = false;
    g.opacity = 57033;
    g.mask = Some(Tiles::default());
    g.mask_default = 47555;
    g.mask_density = 53551;
    g.mask_linked = false;
    let child = d.active_mut();
    child.pixels.row_mut(0, 0, 257)[0] = [123, 411, 1, 0];
    child.pixels.row_mut(128, 0, 257)[0] = [123, 411, 1, 0];
    child.pixels.row_mut(256, 128, 257)[0] = [123, 411, 65281, 65535];
    child.parent = Some(2);
    child.alpha_lock = true;
    child.lock_position = true;
    child.lock_pixels = true;
    child.tag = 4;
    child.link = Some(2);
    child.visible = false;
    child.blend = Blend::SoftLight;
    child.fill_opacity = 49991;
    child.mask = Some(Tiles::default());
    child.mask_enabled = false;
    child.mask_default = 65535;
    child.mask.as_mut().unwrap().row_mut(1, 0, 257)[0] = [1, 12, 31, 255];
    child
        .metadata
        .insert("test.unknown".into(), Arc::from(r#"{"shape":"△"}"#));
    let extra = child.pixels.clone();
    d.planes.insert("channel".into(), extra);
    d.layers.push(g);
    d.edit_mask = true;
    let mut selection = Selection::new(d.dimensions(), 32769);
    for [x, y] in [[0, 0], [128, 0], [0, 128], [256, 128]] {
        selection.row_mut(x, y)[0] = (x + y + 1) as u16;
    }
    d.selection = Some(selection);
    d
}

fn assert_same(d: &Document, r: &Document) {
    assert_eq!(d.dimensions(), r.dimensions());
    assert_eq!(d.dpi, r.dpi);
    assert_eq!(d.depth, r.depth);
    assert_eq!(d.paper, r.paper);
    assert_eq!(d.metadata, r.metadata);
    assert_eq!(d.assets, r.assets);
    assert_eq!(d.active, r.active);
    assert_eq!(d.edit_mask, r.edit_mask);
    assert_eq!(d.layers.len(), r.layers.len());
    let same = |a: &Tiles, b: &Tiles| {
        assert_eq!(a.len(), b.len());
        for (coord, tile) in a.iter() {
            assert_eq!(tile.pixels(), b.tile(coord).unwrap().pixels());
        }
    };
    for (a, b) in d.layers.iter().zip(&r.layers) {
        assert_eq!(a.id, b.id);
        assert_eq!(a.name, b.name);
        assert_eq!(a.group, b.group);
        assert_eq!(a.parent, b.parent);
        assert_eq!(a.passthrough, b.passthrough);
        assert_eq!(a.expanded, b.expanded);
        assert_eq!(a.visible, b.visible);
        assert_eq!(a.locked, b.locked);
        assert_eq!(a.lock_pixels, b.lock_pixels);
        assert_eq!(a.link, b.link);
        assert_eq!(a.tag, b.tag);
        assert_eq!(a.lock_position, b.lock_position);
        assert_eq!(a.alpha_lock, b.alpha_lock);
        assert_eq!(a.opacity, b.opacity);
        assert_eq!(a.fill_opacity, b.fill_opacity);
        assert_eq!(a.clip, b.clip);
        assert_eq!(a.blend, b.blend);
        assert_eq!(a.mask_enabled, b.mask_enabled);
        assert_eq!(a.mask_default, b.mask_default);
        assert_eq!(a.mask_density, b.mask_density);
        assert_eq!(a.mask_linked, b.mask_linked);
        assert_eq!(a.metadata, b.metadata);
        same(&a.pixels, &b.pixels);
        assert_eq!(a.mask.is_some(), b.mask.is_some());
        if let Some(m) = &a.mask {
            same(m, b.mask.as_ref().unwrap());
        }
    }
    assert_eq!(d.planes.len(), r.planes.len());
    for (key, plane) in &d.planes {
        same(plane, &r.planes[key]);
    }
    assert_eq!(d.selection.is_some(), r.selection.is_some());
    if let Some(s) = &d.selection {
        let other = r.selection.as_ref().unwrap();
        assert_eq!(s.base(), other.base());
        assert!(s.iter().eq(other.iter()));
    }
}

fn flip(path: &Path, position: u64) {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    file.seek(SeekFrom::Start(position)).unwrap();
    let mut one = [0];
    file.read_exact(&mut one).unwrap();
    one[0] ^= 0x40;
    file.seek(SeekFrom::Start(position)).unwrap();
    file.write_all(&one).unwrap();
    file.sync_all().unwrap();
}

#[test]
fn streaming_snapshot_checks_reservation_and_never_replaces_existing_content(){
    let ctx=Context::standalone();
    let d=scene();
    let needed=snapshot_reservation(&d);
    let mut sink=Cursor::new(Vec::new());
    assert!(write_snapshot(&mut sink,&d,45,needed-1,&ctx).is_err());
    assert!(sink.get_ref().is_empty());
    write_snapshot(&mut sink,&d,45,needed,&ctx).unwrap();
    let original=sink.get_ref().clone();
    for slot in [0,STRIDE as usize]{
        assert_eq!(&original[slot..slot+8],MAGIC);
        let mut single=original.clone();
        single[slot+24]^=0x80;
        assert_same(&d,&decode_with_limit(&single,32<<20,&ctx).unwrap());
    }
    let mut reader=Reader::new(Cursor::new(&original)).unwrap();
    assert_eq!(reader.summary().version.revision,45);
    assert!(reader.preview().unwrap().starts_with(b"\x89PNG"));
    assert_same(&d,&reader.document(32<<20,&ctx).unwrap());
    sink.set_position(0);
    assert!(write_snapshot(&mut sink,&d,46,needed,&ctx).is_err());
    assert_eq!(sink.into_inner(),original);
    let mut arbitrary=Cursor::new(b"prior".to_vec());
    assert!(write_snapshot(&mut arbitrary,&d,47,needed,&ctx).is_err());
    assert_eq!(arbitrary.into_inner(),b"prior");
}

#[test]
fn interruption_before_publication_leaves_no_head_and_releases_the_temporary_file(){
    use mousedraw_workset::{Priority,Scheduler};
    use std::sync::mpsc::{Sender,Receiver,channel};
    use std::time::Duration;
    struct Hold{
        file:tempfile::NamedTempFile,
        signal:Option<Sender<()>>,
        resume:Receiver<()>,
    }
    impl Write for Hold{
        fn write(&mut self,b:&[u8])->std::io::Result<usize>{self.file.write(b)}
        fn flush(&mut self)->std::io::Result<()>{
            self.file.flush()?;
            if let Some(tx)=self.signal.take(){
                tx.send(()).unwrap();
                self.resume.recv_timeout(Duration::from_secs(10)).unwrap();
            }
            Ok(())
        }
    }
    impl Seek for Hold{
        fn seek(&mut self,at:SeekFrom)->std::io::Result<u64>{self.file.as_file_mut().seek(at)}
    }
    let (tx,ready)=channel();
    let (release,resume)=channel();
    let file=tempfile::NamedTempFile::new().unwrap();
    let path=file.path().to_owned();
    let mut gate=Hold{file,signal:Some(tx),resume};
    let pool=Scheduler::new(1,2,64<<20).unwrap();
    let task=pool.submit(Priority::Save,32<<20,move|ctx|{
        let status=write_snapshot(&mut gate,&scene(),9,32<<20,ctx);
        drop(gate);
        status
    }).unwrap();
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    let incomplete=fs::read(&path).unwrap();
    assert!(incomplete.len()>START as usize);
    assert!(Reader::new(Cursor::new(incomplete)).is_err());
    task.cancel();
    release.send(()).unwrap();
    assert!(task.join().is_err());
    assert!(!path.exists());
}

#[test]
fn sparse_preview_preserves_masks_clip_groups_and_dissolve_in_source_space() {
    let ctx = Context::standalone();
    let mut d = scene();
    d.layers[0].visible = true;
    d.layers[0].mask_enabled = true;
    d.layers[0].mask_default = 47231;
    let mut clipped = Layer::empty(3, "剪贴");
    clipped.clip = true;
    clipped.blend = Blend::Dissolve;
    clipped.opacity = 49203;
    for y in 0..d.height {
        for x in 0..d.width {
            if x % 5 != 1 || y % 3 == 0 {
                d.layers[0].pixels.row_mut(x, y, d.width)[0] = [159, 48136, 1309, 53211];
                clipped.pixels.row_mut(x, y, d.width)[0] = [62001, 2804, 777, 58432];
            }
            if x < 128 {
                d.layers[1].mask.as_mut().unwrap().row_mut(x, y, d.width)[0] = [0, 0, 0, 11500];
            }
        }
    }
    d.layers.push(clipped);
    let mut coverage=mousedraw_canvas::Selection::new(d.dimensions(),42121);
    for y in 0..d.height{
        coverage.row_mut(0,y).fill(32768);
        coverage.row_mut(128,y)[0]=0;
    }
    mousedraw_canvas::vector_mask::set(&mut d,3,Some(&coverage)).unwrap();
    d.validate().unwrap();
    let bytes = encode(&d, 13, &ctx).unwrap();
    let mut reader = Reader::new(Cursor::new(bytes)).unwrap();
    for edge in [1, 47, 129, 256, 1920] {
        let ([width, height], out) = reader.preview_pixels(edge, 8 << 20, &ctx).unwrap();
        assert_eq!(width, edge.min(d.width));
        assert_eq!(out.len(), (width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let sx = (x * 2 + 1) * d.width / (2 * width);
                let sy = (y * 2 + 1) * d.height / (2 * height);
                let at = (4 * (y * width + x)) as usize;
                let pixel = mousedraw_canvas::rgba8(mousedraw_canvas::sample(&d, sx, sy, true));
                assert_eq!(&out[at..at + 4], &pixel);
            }
        }
    }
    assert!(reader.preview_pixels(1920, 128, &ctx).is_err());
    assert!(reader.preview_pixels(0, 8 << 20, &ctx).is_err());
    assert_same(&d, &reader.document(16 << 20, &ctx).unwrap());
}

#[test]
fn preview_skips_large_extension_planes_and_never_replaces_editor_data() {
    let ctx = Context::standalone();
    let mut d = Document::new(8192, 4096, Depth::Sixteen).unwrap();
    d.paper = None;
    let [x, y] = [4100, 2052];
    let original = [34667, 307, 16433, 40175];
    d.active_mut().pixels.row_mut(x, y, 8192)[0] = original;
    let mut extra = Tiles::default();
    let tile = d.active_layer().pixels.tile([32, 16]).unwrap().clone();
    for i in 0..320 {
        extra.set([i % 64, i / 64], Some(tile.clone()));
        // 128 different pages = 16 MiB even after verified sharing. Keep
        // the other 192 references shared with the visible 16-bit page.
        if i<128 {
            extra.row_mut(i%64*128,i/64*128,8192)[0]=[i as u16+1,17,257,0];
        }
    }
    d.planes.insert("large".into(), extra);
    let bytes = encode(&d, 9, &ctx).unwrap();
    let mut reader = Reader::new(Cursor::new(bytes)).unwrap();
    let budget = 12 << 20;
    assert_eq!(reader.document(budget, &ctx).err().as_deref(),Some(BUDGET));
    let (size, rgba) = reader.preview_pixels(1024, budget, &ctx).unwrap();
    assert_eq!(size, [1024, 512]);
    assert_eq!(&rgba[0..4], &[0; 4]);
    let offset = 4 * (256 * 1024 + 512);
    let source = mousedraw_canvas::sample(&d, 4100, 2052, true);
    assert_eq!(&rgba[offset..offset + 4], &mousedraw_canvas::rgba8(source));
    let real = reader
        .read_tile(d.active, false, [32, 16], &ctx)
        .unwrap()
        .unwrap();
    assert_eq!(real.pixels()[4 * 128 + 4], original);
    let full=reader.document(24<<20,&ctx).unwrap();
    assert_eq!(full.planes["large"].pixel(63*128,128),[128,17,257,0]);
    assert!(Arc::ptr_eq(full.planes["large"].tile([0,2]).unwrap(),
        full.active_layer().pixels.tile([32,16]).unwrap()));
}

#[test]
fn snapshot_is_portable_preserves_extensions_and_shares_identical_pages() {
    let ctx = Context::standalone();
    let d = scene();
    let bytes = encode(&d, 17, &ctx).unwrap();
    assert_eq!(&bytes[..8], MAGIC);
    assert_eq!(&bytes[4096..4104], MAGIC);
    let mut reader = Reader::new(Cursor::new(&bytes)).unwrap();
    let summary = reader.summary();
    assert_eq!(summary.version.revision, 17);
    assert!(summary.has_preview);
    let image = image::load_from_memory(&reader.preview().unwrap()).unwrap();
    assert_eq!(image.width(), 257);
    assert_eq!(image.height(), 129);
    let r = decode(&bytes, &ctx).unwrap();
    assert_same(&d, &r);
    let t = r.active_layer().pixels.tile([0, 0]).unwrap();
    assert!(Arc::ptr_eq(
        t,
        r.active_layer().pixels.tile([1, 0]).unwrap()
    ));
    assert!(Arc::ptr_eq(t, r.planes["channel"].tile([1, 0]).unwrap()));
    assert!(decode_with_limit(&bytes, summary.required_bytes - 1, &ctx).is_err());
    assert_same(
        &d,
        &decode_with_limit(&bytes, summary.required_bytes, &ctx).unwrap(),
    );
}

#[test]
fn no_clobber_incremental_save_cow_and_undo_versions() {
    let ctx = Context::standalone();
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("copy.mds");
    let mut d = scene();
    let first = save(&path, &d, None, 55, &ctx).unwrap();
    assert!(first.stats.deduplicated_blocks > 0);
    assert_eq!(first.stamp, stamp(&path).unwrap());
    assert_eq!(first.stats.written_bytes, first.stamp.len());
    assert!(save(&path, &d, None, 56, &ctx).is_err());
    let before = d.clone();
    d.active_mut().pixels.row_mut(0, 0, 257)[0][2] = 2;
    let second = save(&path, &d, Some(&first.stamp), 56, &ctx).unwrap();
    assert_eq!(second.stats.encoded_tiles, 1);
    assert_eq!(
        second.stats.written_bytes,
        second.stamp.len() - first.stamp.len() + block::SLOT as u64
    );
    assert!(second.stats.shared_tiles >= 8);
    assert!(second.stats.shared_planes >= 3);
    assert_eq!(second.stats.shared_assets, 2);
    let raw = fs::read(&path).unwrap();
    assert!(save(&path, &before, Some(&first.stamp), 57, &ctx).is_err());
    assert_eq!(raw, fs::read(&path).unwrap());
    let third = save(&path, &before, Some(&second.stamp), 55, &ctx).unwrap();
    assert_eq!(third.stats.encoded_tiles, 0);
    let versions = history(&path, &ctx).unwrap();
    assert_eq!(
        versions.iter().map(|x| x.revision).collect::<Vec<_>>(),
        [55, 56, 55]
    );
    assert_same(&before, &load_version(&path, 1, &ctx).unwrap());
    assert_same(&d, &load_version(&path, 2, &ctx).unwrap());
    let (mut reopened, token) = load(&path, &ctx).unwrap();
    assert_eq!(token, third.stamp);
    reopened.active_mut().name = "rename".into();
    let meta = save(&path, &reopened, Some(&token), 58, &ctx).unwrap();
    assert_eq!(meta.stats.encoded_tiles, 0);
    assert_eq!(meta.stats.encoded_blocks, 1);
    assert_same(&reopened, &load(&path, &ctx).unwrap().0);
}

#[test]
fn compact_preserves_recent_history_and_current_cow_tokens() {
    let ctx = Context::standalone();
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("log.mds");
    let mut d = scene();
    let mut token = None;
    for i in 0..5 {
        d.active_mut().pixels.row_mut(0, 0, 257)[0][2] = i;
        token = Some(
            checkpoint(&path, &d, token.as_ref(), u64::from(i), &ctx)
                .unwrap()
                .stamp,
        );
    }
    assert!(preview(&path).is_err());
    let before = token.unwrap();
    let mut already_open = fs::File::open(&path).unwrap();
    let packed = compact(&path, &before, 2, &ctx).unwrap();
    // A background reader keeps its old file identity; a new open sees the
    // compacted version. Neither can observe an empty or partly written path.
    assert_eq!(already_open.metadata().unwrap().len(), before.len());
    assert_eq!(Head::read(&mut already_open).unwrap(), before.head);
    drop(already_open);
    assert_eq!(packed.stamp.generation, 5);
    assert!(packed.stamp.len() < before.len());
    assert_eq!(history(&path, &ctx).unwrap().len(), 2);
    assert!(load_version(&path, 3, &ctx).is_err());
    assert_eq!(
        load_version(&path, 4, &ctx)
            .unwrap()
            .active_layer()
            .pixels
            .pixel(0, 0)[2],
        3
    );
    assert_same(&d, &load(&path, &ctx).unwrap().0);
    let saved = checkpoint(&path, &d, Some(&packed.stamp), 9, &ctx).unwrap();
    assert_eq!(saved.stats.encoded_tiles, 0);
    assert!(saved.stats.shared_planes >= 4);
    assert!(compact(&path, &before, 1, &ctx).is_err());
    let final_stamp = compact(&path, &saved.stamp, 1, &ctx).unwrap().stamp;
    assert_eq!(final_stamp, stamp(&path).unwrap());
    assert_eq!(history(&path, &ctx).unwrap().len(), 1);
    assert_same(&d, &load(&path, &ctx).unwrap().0);
}

#[test]
fn reader_checks_manifest_budget_before_loading_or_advancing() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("bounded.mds");
    let ctx = Context::standalone();
    let mut d = scene();
    let first = checkpoint(&path, &d, None, 1, &ctx).unwrap().stamp;
    d.active_mut().pixels.row_mut(0, 0, 257)[0] = [99; 4];
    checkpoint(&path, &d, Some(&first), 2, &ctx).unwrap();
    let bytes = fs::read(path).unwrap();
    assert!(Reader::new_with_limit(Cursor::new(&bytes), 128).is_err());
    let cap = 32 << 20;
    let mut reader = Reader::new_with_limit(Cursor::new(&bytes), cap).unwrap();
    assert_eq!(reader.summary().version.revision, 2);
    assert!(reader.previous_with_limit(0).is_err());
    assert_eq!(reader.summary().version.revision, 2);
    assert_same(&d, &reader.document(cap, &ctx).unwrap());
    assert!(reader.previous_with_limit(cap).unwrap());
    assert_eq!(reader.summary().version.revision, 1);
    assert_same(&scene(), &reader.document(cap, &ctx).unwrap());
    assert!(!reader.previous_with_limit(0).unwrap());
}

#[test]
fn damaged_shared_block_is_reported_at_each_reference_without_harming_source() {
    let ctx = Context::standalone();
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("source.mds");
    let d = scene();
    save(&path, &d, None, 1, &ctx).unwrap();
    let mut original = Reader::open(&path).unwrap();
    let grid = original.body.grid();
    let pages = original.body.layers[0]
        .pixels
        .entries(&mut original.input, grid, RGBA)
        .unwrap();
    let pos = pages[0].1.at;
    drop(original);
    flip(&path, pos);
    let damaged = fs::read(&path).unwrap();
    assert!(load(&path, &ctx).is_err());
    // A healthy page, attachment, different layer and cover remain readable.
    let mut reader = Reader::open(&path).unwrap();
    assert!(reader.read_tile(1, false, [0, 0], &ctx).is_err());
    assert!(reader.read_tile(1, false, [2, 1], &ctx).unwrap().is_some());
    assert!(reader.read_tile(1, false, [2, 0], &ctx).unwrap().is_none());
    assert!(reader.read_layer(2, 1000, &ctx).is_ok());
    assert_eq!(
        reader.read_asset("odd/name", 1000, &ctx).unwrap(),
        d.assets["odd/name"]
    );
    assert!(preview(&path).is_ok());
    let recovered = recover(&path, &ctx).unwrap();
    assert_eq!(recovered.warnings.len(), 4);
    assert_eq!(recovered.doc.active_layer().pixels.pixel(0, 0), [0; 4]);
    assert_eq!(
        recovered.doc.active_layer().pixels.pixel(256, 128),
        [123, 411, 65281, 65535]
    );
    assert_eq!(damaged, fs::read(&path).unwrap());
    let copy = tmp.path().join("recovered.mds");
    save(&copy, &recovered.doc, None, 2, &ctx).unwrap();
    assert_same(&recovered.doc, &load(copy, &ctx).unwrap().0);
    assert_eq!(damaged, fs::read(&path).unwrap());
}

#[test]
fn incomplete_appends_and_torn_commit_records_leave_an_openable_prior_revision() {
    let ctx = Context::standalone();
    let dir = tempdir().unwrap();
    let path = dir.path().join("torn.mds");
    let mut d = Document::new(1, 1, Depth::Eight).unwrap();
    let first = checkpoint(&path, &d, None, 10, &ctx).unwrap();
    d.active_mut().pixels.row_mut(0, 0, 1)[0] = [65535; 4];
    let second = checkpoint(&path, &d, Some(&first.stamp), 11, &ctx).unwrap();
    assert_eq!(second.stamp.head.slot, 1);
    let bytes = fs::read(&path).unwrap();
    for cut in [first.stamp.len() as usize, bytes.len() - 1] {
        let restored = decode(&bytes[..cut], &ctx).unwrap();
        assert_eq!(restored.active_layer().pixels.pixel(0, 0), [0; 4]);
    }
    flip(&path, STRIDE + 40);
    let (copy, s) = load(&path, &ctx).unwrap();
    assert_eq!(s.generation, 1);
    assert_eq!(copy.active_layer().pixels.pixel(0, 0), [0; 4]);
    assert!(!recover(&path, &ctx).unwrap().warnings.is_empty());
    let third = checkpoint(&path, &d, Some(&s), 12, &ctx).unwrap();
    assert_eq!(third.stamp.generation, 2);
    assert_same(&d, &load(&path, &ctx).unwrap().0);
    flip(&path, third.stamp.head.root.at);
    assert!(load(&path, &ctx).is_err());
    let recovered = recover(&path, &ctx).unwrap();
    assert!(!recovered.warnings.is_empty());
    assert_eq!(recovered.doc.active_layer().pixels.pixel(0, 0), [0; 4]);
}

#[test]
fn protect_foreign_files_external_changes_and_locks() {
    let ctx = Context::standalone();
    let dir = tempdir().unwrap();
    let path = dir.path().join("foreign.mds");
    let d = Document::new(1, 1, Depth::Eight).unwrap();
    fs::write(&path, b"MDS\x1a0001older").unwrap();
    assert!(save(&path, &d, None, 0, &ctx).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"MDS\x1a0001older");
    let path = dir.path().join("two-writers.mds");
    let base = checkpoint(&path, &d, None, 1, &ctx).unwrap().stamp;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    mousedraw_workset::try_lock_exclusive(&lock).unwrap();
    assert!(checkpoint(&path, &d, Some(&base), 2, &ctx).is_err());
    drop(lock);
    let mut append = OpenOptions::new().append(true).open(&path).unwrap();
    append.write_all(b"another writer").unwrap();
    drop(append);
    let modified = fs::read(&path).unwrap();
    assert!(save(&path, &d, Some(&base), 4, &ctx).is_err());
    assert!(compact(&path, &base, 1, &ctx).is_err());
    assert_eq!(modified, fs::read(&path).unwrap());
}

#[test]
fn a_contended_saved_document_and_journal_accept_the_same_revision_after_release() {
    let ctx = Context::standalone();
    let dir = tempdir().unwrap();
    for journal in [false, true] {
        let path = dir.path().join(if journal { "11-12-13.mds" } else { "busy.mds" });
        let mut doc = Document::new(8, 8, Depth::Sixteen).unwrap();
        let write = |doc: &Document, base: Option<&Stamp>, revision| {
            if journal {
                checkpoint_log(&path, doc, base, revision, &ctx)
            } else {
                save(&path, doc, base, revision, &ctx)
            }
        };
        let base = write(&doc, None, 1).unwrap().stamp;
        let original = fs::read(&path).unwrap();
        doc.active_mut().pixels.row_mut(0, 0, 8)[0] = [537, 914, 117, 65535];
        let competing = OpenOptions::new().read(true).write(true).open(&path).unwrap();
        mousedraw_workset::try_lock_exclusive(&competing).unwrap();
        let refused = write(&doc, Some(&base), 2);
        #[cfg(not(windows))]
        assert_eq!(refused.err().as_deref(), Some(BUSY));
        // Windows can reject the read-only stamp check before try_lock.
        #[cfg(windows)]
        assert!(refused.is_err());
        drop(competing);
        assert_eq!(fs::read(&path).unwrap(), original);
        let next = write(&doc, Some(&base), 2).unwrap().stamp;
        assert_eq!(next.generation, base.generation + 1);
        let (read, _) = load(&path, &ctx).unwrap();
        assert_eq!(read.active_layer().pixels.pixel(0, 0), [537, 914, 117, 65535]);
    }
}

#[test]
fn malformed_lengths_and_unknown_codecs_fail_before_allocations() {
    let ctx = Context::standalone();
    let d = Document::new(65536, 65536, Depth::Sixteen).unwrap();
    let original = encode(&d, 2, &ctx).unwrap();
    assert!(original.len() < 64 << 10);
    let head = Head::read(&mut Cursor::new(&original)).unwrap();
    for i in 0..5 {
        let mut h = head;
        match i {
            0 => h.root.at = u64::MAX - 1,
            1 => h.root.at = START - 1,
            2 => h.root.raw = u32::MAX,
            3 => h.root.codec = 255,
            _ => h.root.stored = 0,
        }
        let mut bytes = original.clone();
        for at in [0, 4096] {
            bytes[at..at + block::SLOT].copy_from_slice(&h.wire());
        }
        assert!(decode(&bytes, &ctx).is_err());
    }
    assert!(decode_with_limit(&original, 1, &ctx).is_err());
    assert_eq!(
        decode(&original, &ctx).unwrap().dimensions(),
        [65536, 65536]
    );
}

#[test]
fn independent_one_pixel_wire_fixture_does_not_use_the_writer() {
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let hash = |kind: u8, bytes: &[u8]| -> [u8; 32] {
        Sha256::new()
            .chain_update([kind])
            .chain_update(bytes)
            .finalize()
            .into()
    };
    let mut bytes = vec![0u8; 8192];
    let pixel = [0x34u8, 0x12, 0xcd, 0xab, 0x00, 0xff, 0x00, 0x00];
    bytes.extend(pixel);
    let mut index = [0u8; 56];
    index[4..12].copy_from_slice(&8192u64.to_le_bytes());
    index[12..16].copy_from_slice(&8u32.to_le_bytes());
    index[16..20].copy_from_slice(&131072u32.to_le_bytes());
    index[20] = 2;
    index[21] = 1;
    index[24..].copy_from_slice(&hash(1, &pixel.repeat(16384)));
    bytes.extend(index);
    let body = json!({
        "version":{"generation":1,"revision":7,"unix_ms":0},
        "previous":null,"preview":null,"size":[1,1],"dpi":96,"depth":"Sixteen",
        "paper":null,"active":42,"edit_mask":false,"selection":null,
        "metadata":{},"assets":{},"planes":{},"layers":[{
            "id":42,"name":"fixture","visible":true,"locked":false,
            "lock_position":false,"lock_pixels":false,"link":null,"tag":0,
            "parent":null,"group":false,"expanded":true,"passthrough":false,
            "alpha_lock":false,"clip":false,"opacity":65535,"fill_opacity":65535,
            "blend":"Normal","pixels":{"index":{
                "at":8200,"stored":56,"raw":56,"codec":0,"kind":3,"digest":hash(3,&index)
            }},
            "mask":null,"mask_enabled":true,"mask_default":65535,"mask_density":65535,
            "mask_linked":false,"metadata":{}
        }]
    })
    .to_string()
    .into_bytes();
    bytes[..8].copy_from_slice(b"MDS\x1a0002");
    bytes[8] = 1;
    bytes[16] = 7;
    bytes[32..40].copy_from_slice(&8256u64.to_le_bytes());
    let n = (body.len() as u32).to_le_bytes();
    bytes[40..44].copy_from_slice(&n);
    bytes[44..48].copy_from_slice(&n);
    bytes[49] = 6;
    bytes[52..84].copy_from_slice(&hash(6, &body));
    let sum = Sha256::digest(&bytes[..224]);
    bytes[224..256].copy_from_slice(&sum);
    bytes.extend(body);
    let doc = decode(&bytes, &Context::standalone()).unwrap();
    assert_eq!(doc.active, 42);
    assert_eq!(
        doc.active_layer().pixels.pixel(0, 0),
        [0x1234, 0xabcd, 0xff00, 0]
    );
}

#[test]
fn resave_after_truncation_prevents_a_dormant_pointer_from_becoming_active() {
    let ctx = Context::standalone();
    let dir = tempdir().unwrap();
    let path = dir.path().join("truncated.mds");
    let mut doc = Document::new(3, 3, Depth::Sixteen).unwrap();
    let base = checkpoint(&path, &doc, None, 1, &ctx).unwrap().stamp;
    doc.active_mut().pixels.row_mut(0, 0, 3)[0] = [3; 4];
    let next = checkpoint(&path, &doc, Some(&base), 2, &ctx).unwrap().stamp;
    OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(next.len() - 1)
        .unwrap();
    let (_, prior) = load(&path, &ctx).unwrap();
    assert_eq!(prior.generation, 1);
    doc.active_mut().pixels.row_mut(0, 0, 3)[0] = [5; 4];
    checkpoint(&path, &doc, Some(&prior), 3, &ctx).unwrap();
    let (restored, saved) = load(&path, &ctx).unwrap();
    assert_eq!(saved.revision, 3);
    assert_same(&doc, &restored);
}

#[test]
fn a_damaged_part_drops_the_entire_attachment_and_corrupt_index_only_its_plane() {
    let ctx = Context::standalone();
    let dir = tempdir().unwrap();
    let path = dir.path().join("parts.mds");
    let mut d = scene();
    d.assets
        .insert("multi".into(), Arc::from(vec![19u8; 2 * block::PART + 1]));
    checkpoint(&path, &d, None, 1, &ctx).unwrap();
    let reader = Reader::open(&path).unwrap();
    let parts = &reader.body.assets["multi"].parts;
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0], parts[1]);
    let pos = parts[2].at;
    let index = reader.body.layers[0].mask.unwrap().index.unwrap().at;
    drop(reader);
    flip(&path, pos);
    flip(&path, index);
    let before = fs::read(&path).unwrap();
    assert!(load(&path, &ctx).is_err());
    assert!(compact(&path, &stamp(&path).unwrap(), 1, &ctx).is_err());
    let rescued = recover(&path, &ctx).unwrap();
    assert_eq!(rescued.warnings.len(), 2);
    assert!(!rescued.doc.assets.contains_key("multi"));
    assert_eq!(rescued.doc.assets["odd/name"], d.assets["odd/name"]);
    assert!(rescued.doc.active_layer().mask.as_ref().unwrap().is_empty());
    assert_eq!(rescued.doc.active_layer().mask_default, 65535);
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn concurrent_commit_is_compare_and_swap_even_when_revision_numbers_match() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("race.mds");
    let ctx = Context::standalone();
    let d = Document::new(3, 3, Depth::Sixteen).unwrap();
    let base = checkpoint(&path, &d, None, 1, &ctx).unwrap().stamp;
    let barrier = std::sync::Barrier::new(2);
    let submit = |n: u16| {
        let mut copy = d.clone();
        copy.active_mut().pixels.row_mut(0, 0, 3)[0] = [n; 4];
        barrier.wait();
        checkpoint(&path, &copy, Some(&base), 2, &Context::standalone())
    };
    let (a, b) = std::thread::scope(|scope| {
        let a = scope.spawn(|| submit(7));
        let b = scope.spawn(|| submit(11));
        (a.join().unwrap(), b.join().unwrap())
    });
    assert_ne!(a.is_ok(), b.is_ok());
    let (r, s) = load(&path, &ctx).unwrap();
    assert_eq!(s.generation, 2);
    assert_eq!(
        r.active_layer().pixels.pixel(0, 0),
        [if a.is_ok() { 7 } else { 11 }; 4]
    );
}

#[test]
fn cancellation_during_encoding_never_publishes_an_uncommitted_block_address() {
    use mousedraw_workset::{Priority, Scheduler};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::Duration;
    struct Gate {
        notify: Option<Sender<()>>,
        go: Receiver<()>,
    }
    impl Write for Gate {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if let Some(tx) = self.notify.take() {
                tx.send(()).unwrap();
                self.go.recv_timeout(Duration::from_secs(10)).unwrap();
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let ctx = Context::standalone();
    let dir = tempdir().unwrap();
    let path = dir.path().join("cancel.mds");
    let mut d = scene();
    let first = checkpoint(&path, &d, None, 1, &ctx).unwrap().stamp;
    let original = fs::read(&path).unwrap();
    d.active_mut().pixels.row_mut(0, 0, 257)[0] = [200; 4];
    let copy = d.clone();
    let token = first.clone();
    let (notify, ready) = channel();
    let (release, go) = channel();
    let pool = Scheduler::new(1, 2, 16 << 20).unwrap();
    let task = pool
        .submit(Priority::Save, 1 << 20, move |ctx| {
            let mut gate = Gate {
                notify: Some(notify),
                go,
            };
            write::stage(
                &mut gate,
                &copy,
                write::Capture {
                    version: write::version(2, 2),
                    at: token.len(),
                    previous: Some(token.head),
                    prior: token.cache.as_deref(),
                    cover: write::Cover::Skip,
                    disk: None,
                },
                ctx,
            )?;
            Ok(())
        })
        .unwrap();
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    task.cancel();
    release.send(()).unwrap();
    assert!(task.join().is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
    let retry = checkpoint(&path, &d, Some(&first), 2, &ctx).unwrap();
    assert_eq!(retry.stats.encoded_tiles, 1);
    assert_same(&d, &load(&path, &ctx).unwrap().0);
}

#[test]
fn constrained_load_packs_visible_layers_and_enabled_masks_before_the_first_frame() {
    use mousedraw_canvas::tiles::BYTES;
    use mousedraw_workset::{Priority, Scheduler};
    let ctx = Context::standalone();
    let mut original = scene();
    original.layers[0].visible = true;
    original.layers[1].mask_enabled = true;
    original.layers[1].mask.as_mut().unwrap().row_mut(45, 3, 257)[0] = [0, 0, 0, 32368];
    let bytes = encode(&original, 3, &ctx).unwrap();
    let normal = decode(&bytes, &ctx).unwrap();
    assert_eq!(normal.layers[0].pixels.tile([0, 0]).unwrap().buffer_bytes(), BYTES);
    let pool = Scheduler::new(1, 4, 32 << 20).unwrap();
    pool.set_parallel_limits(Some((8 << 20, 1)));
    let mut compact = pool.submit(Priority::Interactive, 32 << 20, move |work| {
        decode_with_limit(&bytes, 32 << 20, work)
    }).unwrap().join().unwrap();
    let paint = compact.layers[0].pixels.tile([0, 0]).unwrap();
    let mask = compact.layers[1].mask.as_ref().unwrap().tile([0, 0]).unwrap();
    assert!(Arc::ptr_eq(paint, compact.planes["channel"].tile([0, 0]).unwrap()));
    assert!(paint.buffer_bytes() < 4096 && mask.buffer_bytes() < 4096);
    let saved = encode(&compact, 4, &ctx).unwrap();
    assert!(paint.buffer_bytes() < 4096 && mask.buffer_bytes() < 4096);
    assert_same(&original, &decode(&saved, &ctx).unwrap());
    compact.layers[0].pixels.row_mut(0, 0, 257)[0] = [13; 4];
    assert_eq!(compact.planes["channel"].pixel(0, 0), [123, 411, 1, 0]);
    assert!(compact.planes["channel"].tile([0, 0]).unwrap().buffer_bytes() < 4096);
}

#[test]
fn hidden_and_disabled_pages_can_be_resaved_without_pinning_an_expansion() {
    let ctx = Context::standalone();
    let mut d = scene();
    d.layers[0].visible = false;
    d.layers[1].mask_enabled = false;
    d.layers[1].mask.as_mut().unwrap().row_mut(45, 3, 257)[0] = [0,0,0,32368];
    let doc = decode(&encode(&d, 3, &ctx).unwrap(), &ctx).unwrap();
    let cold = doc.layers[0].pixels.tile([0,0]).unwrap();
    let mask = doc.layers[1].mask.as_ref().unwrap().tile([0,0]).unwrap();
    let sizes = [cold.buffer_bytes(), mask.buffer_bytes()];
    assert!(sizes.iter().all(|&b| b < 4*1024));
    assert_eq!(doc.layers[0].pixels.pixel(0,0), [123,411,1,0]);
    assert!(Arc::ptr_eq(cold, doc.planes["channel"].tile([0,0]).unwrap()));
    let bytes = encode(&doc, 4, &ctx).unwrap();
    let another = decode(&bytes, &ctx).unwrap();
    assert_eq!(sizes, [cold.buffer_bytes(), mask.buffer_bytes()]);
    assert_same(&d, &another);
}

#[test]
fn exact_row_repacking_can_reuse_a_saved_block_only_until_a_pixel_changes() {
    use mousedraw_canvas::{Editor, history::standby::Cursor};
    let temp = tempdir().unwrap();
    let path = temp.path().join("idle.mds");
    let ctx = Context::standalone();
    let mut doc = Document::new(256, 256, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(0, 1, 256)[0] = [123, 456, 789, 0];
    doc.active_mut().visible = false;
    let mut e = Editor::new(doc);
    let first = save(&path, e.doc(), None, 1, &ctx).unwrap();
    let mut cursor = Cursor::default();
    let pending = cursor.next(&e).unwrap().run(|| Ok(())).unwrap();
    assert!(cursor.adopt(&mut e, pending) > 0);
    let second = save(&path, e.doc(), Some(&first.stamp), 2, &ctx).unwrap();
    assert_eq!(second.stats.shared_tiles, 1);
    assert_eq!(second.stats.encoded_tiles, 0);
    e.edit("change", |doc| {
        doc.active_mut().pixels.row_mut(0, 1, 256)[0] = [123, 456, 790, 0];
        Ok(())
    }).unwrap();
    let third = save(&path, e.doc(), Some(&second.stamp), 3, &ctx).unwrap();
    assert_eq!(third.stats.encoded_tiles, 1);
    assert_eq!(load(&path, &ctx).unwrap().0.active_layer().pixels.pixel(0, 1), [123, 456, 790, 0]);
}
