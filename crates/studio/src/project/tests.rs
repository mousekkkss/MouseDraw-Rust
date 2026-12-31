mod gallery_io;
use super::*;
use crate::{Event, desk::Desk};
use mousedraw_canvas::Depth;
use mousedraw_workset::Context;
use std::{fs, time::Instant};
fn desk(dir: &tempfile::TempDir) -> Desk {
    let mut d = Desk::new(dir.path().to_owned(), false, None);
    d.size = [1280, 720];
    d.projects.recovering_scanned = true;
    d
}
fn ink(d: &mut Desk, value: u16) {
    d.editor
        .edit("合成颜色", |doc| {
            let width = doc.width;
            doc.active_mut().pixels.row_mut(0, 0, width)[0] = [value, 129, 55003, 65535];
            Ok(())
        })
        .unwrap();
}
fn until(d: &mut Desk, condition: impl Fn(&Desk) -> bool) {
    let start = Instant::now();
    loop {
        d.tick_projects();
        if condition(d) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timeout: {:?} {}",
            d.projects.current.io.warning(),
            d.message
        );
        std::thread::sleep(Duration::from_millis(3));
    }
}
fn settle(d: &mut Desk) {
    until(d, |d| {
        !d.projects.io_pending() && d.projects.opening.is_none() && d.projects.ready.is_none()
    });
}
fn pixel(doc: &Document) -> u16 {
    doc.active_layer().pixels.pixel(0, 0)[0]
}
fn read(path: &Path) -> Document {
    mds::load(path, &Context::standalone()).unwrap().0
}
#[test]
fn asynchronous_save_of_an_earlier_revision_does_not_clean_new_ink() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = desk(&dir);
    ink(&mut d, 701);
    d.save_project();
    d.tick_projects();
    ink(&mut d, 790);
    settle(&mut d);
    assert!(d.editor.unsaved());
    assert_eq!(pixel(d.editor.doc()), 790);
    let p = d.projects.current.path.clone().unwrap();
    assert_eq!(pixel(&read(&p)), 701);
    assert_eq!(pixel(&read(&d.projects.current.io.log_path)), 790);
    d.now = 0.648;
    d.tick_projects();
    assert!(d.editor.unsaved() && !d.projects.current.io.writing());
    d.now = 0.655;
    settle(&mut d);
    assert!(!d.editor.unsaved());
    assert_eq!(pixel(&read(&p)), 790);
    assert!(!d.projects.current.io.log_path.exists());
    assert!(d.editor.undo());
    d.save_project();
    settle(&mut d);
    assert_eq!(pixel(&read(&p)), 701);
    assert_eq!(mds::history(&p, &Context::standalone()).unwrap().len(), 3);
}
#[test]
fn recovery_journal_shares_large_extensions_and_keeps_the_list_title_inline(){
    let dir=tempfile::tempdir().unwrap();
    let mut d=desk(&dir);
    d.projects.current.title="色板和画板".into();
    let data:std::sync::Arc<str>=format!("\"{}\"","x".repeat(650<<10)).into();
    d.editor.edit("图层描述",|doc|{
        doc.active_mut().metadata.insert("example.large".into(),data.clone());
        Ok(())
    }).unwrap();
    settle(&mut d);
    let path=d.projects.current.io.log_path.clone();
    let first=mds::stamp(&path).unwrap();
    ink(&mut d,41);
    settle(&mut d);
    let next=mds::stamp(&path).unwrap();
    assert_eq!(next.generation,first.generation+1);
    assert!(next.len()-first.len()<65536);
    let mut r=mds::Reader::open(&path).unwrap();
    assert_eq!(r.metadata("mousedraw.recovery.title"),Some("\"色板和画板\""));
    let id=d.editor.doc().active;
    let ctx=Context::standalone();
    assert_eq!(r.read_metadata(Some(id),"example.large",8<<20,&ctx).unwrap().unwrap(),data);
    assert_eq!(pixel(&r.document(32<<20,&ctx).unwrap()),41);
    drop(r);
    d.save_project();
    settle(&mut d);
    assert!(!path.exists());
    let saved=read(d.projects.current.path.as_ref().unwrap());
    assert!(!saved.metadata.contains_key("mousedraw.recovery.title"));
    assert_eq!(saved.active_layer().metadata["example.large"],data);
}

#[test]
fn size_limited_save_keeps_ink_and_journal_until_the_worker_can_retry(){
    let dir=tempfile::tempdir().unwrap();
    let mut d=desk(&dir);
    let pool=d.resources.queue().unwrap();
    pool.set_memory_limit(16<<20);
    ink(&mut d,54321);
    let large:std::sync::Arc<str>=format!("\"{}\"","x".repeat(3<<20)).into();
    d.editor.edit("附加说明",|doc|{
        doc.metadata.insert("example.extra".into(),large.clone());
        Ok(())
    }).unwrap();
    d.save_project();
    settle(&mut d);
    assert!(d.editor.unsaved());
    assert!(d.projects.current.path.is_none());
    assert!(d.projects.current.io.warning().is_some_and(|e|e.contains("内存额度")));
    let path=d.projects.current.io.log_path.clone();
    let journal=read(&path);
    assert_eq!(journal.metadata["example.extra"],large);
    assert_eq!(pixel(&journal),54321);
    pool.set_memory_limit(24<<20);
    d.save_project();
    settle(&mut d);
    assert!(!d.editor.unsaved());
    assert!(!path.exists());
    let saved=read(d.projects.current.path.as_ref().unwrap());
    assert_eq!(saved.metadata["example.extra"],large);
    assert_eq!(pixel(&saved),54321);
    assert!(!saved.metadata.contains_key("mousedraw.recovery.title"));
}

#[test]
fn compact_retries_an_unexpected_large_old_root_without_losing_history(){
    let dir=tempfile::tempdir().unwrap();
    let ctx=Context::standalone();
    let path=dir.path().join("shrunk.mds");
    let mut doc=Document::new(7,4,Depth::Sixteen).unwrap();
    doc.metadata.insert("old".into(),format!("\"{}\"","p".repeat(10<<20)).into());
    let before=mds::checkpoint(&path,&doc,None,1,&ctx).unwrap().stamp;
    doc.metadata.clear();
    let latest=mds::checkpoint(&path,&doc,Some(&before),2,&ctx).unwrap().stamp;
    assert!(mds::compact_reservation(&doc,&latest,2)<before.directory_reservation());
    let mut d=desk(&dir);
    d.resources.queue().unwrap().set_memory_limit(96<<20);
    d.editor=Editor::new(doc);
    let current=&mut d.projects.current;
    current.base=Some(latest);
    current.path=Some(path.clone());
    current.io.request(Destination::Compact(2));
    settle(&mut d);
    assert!(d.projects.current.io.warning().is_none(),"{}",d.message);
    assert_eq!(d.projects.current.io.generation_count,2);
    assert_eq!(mds::history(&path,&ctx).unwrap().len(),2);
    assert_eq!(mds::load_version_with_limit(&path,1,96<<20,&ctx).unwrap()
        .metadata["old"].len(),(10<<20)+2);
    assert!(read(&path).metadata.is_empty());
}

#[test]
fn checkpoint_survives_unexpected_shutdown_and_opens_only_as_copy() {
    let dir = tempfile::tempdir().unwrap();
    let journal = {
        let mut d = desk(&dir);
        d.projects.current.title = "断电前".into();
        ink(&mut d, 4321);
        settle(&mut d);
        assert!(d.projects.current.path.is_none());
        d.projects.current.io.log_path.clone()
    };
    assert!(journal.exists());
    let mut d = desk(&dir);
    d.projects.recovering_scanned = false;
    until(&mut d, |d| d.projects.rescan.is_none());
    assert_eq!(d.projects.recovery.len(), 1);
    assert_eq!(d.projects.recovery[0].title, "断电前");
    d.read_project(journal.clone(), ReadMode::Resume);
    settle(&mut d);
    assert!(d.projects.current.title.starts_with("断电前"));
    assert_ne!(d.projects.current.path.as_ref(), Some(&journal));
    assert!(journal.exists() && d.projects.current.path.as_ref().unwrap().exists());
    assert_eq!(pixel(d.editor.doc()), 4321);
    assert!(
        !d.editor
            .doc()
            .metadata
            .contains_key("mousedraw.recovery.title")
    );
}
#[test]
fn two_live_projects_keep_undo_views_and_saves_while_one_sleeps() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = desk(&dir);
    ink(&mut d, 22);
    d.save_project();
    d.tick_projects();
    let k = d.projects.current.key;
    let next = Opened {
        doc: Document::new(320, 320, Depth::Sixteen).unwrap(),
        title: "独立文档".into(),
        origin: None,
        base: None,
        warnings: Vec::new(),
    };
    d.view.zoom = 2.5;
    d.view.fitted = false;
    d.install_project(next);
    ink(&mut d, 95);
    d.save_project();
    settle(&mut d);
    let other = d.projects.current.key;
    assert_eq!(d.projects.tabs.len(), 1);
    assert_eq!(pixel(&read(d.projects.current.path.as_ref().unwrap())), 95);
    assert_eq!(
        pixel(&read(d.projects.tabs[0].file.path.as_ref().unwrap())),
        22
    );
    d.projects.tabs[0].force = true;
    until(&mut d, |d| !d.projects.tabs[0].resident());
    d.choose_tab(k);
    until(&mut d, |d| d.projects.current.key == k);
    assert_eq!(d.view.zoom, 2.5);
    assert_eq!(pixel(d.editor.doc()), 22);
    d.undo();
    let start = Instant::now();
    while d.resources.cold.busy() {
        d.poll_resources();
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(pixel(d.editor.doc()), 0);
    d.choose_tab(other);
    until(&mut d, |d| d.projects.current.key == other);
    assert_eq!(pixel(d.editor.doc()), 95);
}
#[test]
fn foreign_v2_import_and_history_restore_never_mutate_source() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("original.mds");
    let mut doc = Document::new(130, 131, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(0, 0, 130)[0] = [4401, 2231, 55, 0];
    mds::save(&original, &doc, None, 8, &Context::standalone()).unwrap();
    let bytes = fs::read(&original).unwrap();
    let mut d = desk(&dir);
    d.event(Event::Open(original.clone()));
    settle(&mut d);
    assert_eq!(pixel(d.editor.doc()), 4401);
    assert_ne!(d.projects.current.path.as_ref(), Some(&original));
    let p = d.projects.current.path.clone().unwrap();
    let generation = d.projects.current.base.as_ref().unwrap().generation;
    ink(&mut d, 5555);
    d.save_project();
    settle(&mut d);
    d.read_project(p.clone(), ReadMode::Version(generation));
    settle(&mut d);
    assert_eq!(pixel(d.editor.doc()), 4401);
    assert_ne!(d.projects.current.path.as_ref(), Some(&p));
    assert_eq!(pixel(&read(&p)), 5555);
    assert_eq!(fs::read(&original).unwrap(), bytes);
}
#[test]
fn conflict_retains_unsaved_work_and_blocks_exit() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = desk(&dir);
    ink(&mut d, 4);
    d.save_project();
    settle(&mut d);
    let path = d.projects.current.path.clone().unwrap();
    fs::write(&path, b"different document").unwrap();
    ink(&mut d, 64);
    d.projects.leaving = Some(Closing::All);
    d.save_project();
    settle(&mut d);
    assert!(d.editor.unsaved() && d.close);
    assert!(d.projects.current.io.warning().is_some());
    assert!(!d.requests.iter().any(|r| matches!(r, Request::Exit)));
    assert_eq!(fs::read(path).unwrap(), b"different document");
    assert_eq!(pixel(&read(&d.projects.current.io.log_path)), 64);
}
#[test]
fn writes_that_collide_with_a_destination_leave_it_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = desk(&dir);
    let path = dir.path().join("taken.mds");
    fs::write(&path, b"sentinel").unwrap();
    ink(&mut d, 122);
    d.project_copy(false, true);
    d.project_destination(Some(path.clone()));
    settle(&mut d);
    assert_eq!(fs::read(&path).unwrap(), b"sentinel");
    assert!(d.editor.unsaved());
    assert_eq!(safe_name("  .CON  "), "_CON");
    assert!(!safe_name("../x\\b:*.mds").contains(['/', '\\', ':', '*']));
}
#[test]
fn old_mds_is_migrated_to_a_new_file_with_its_sub_byte_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = desk(&dir);
    ink(&mut d, 12051);
    let p = dir.path().join("legacy.mds");
    mousedraw_legacy::write(&p, d.editor.doc(), &[], &Context::standalone()).unwrap();
    let original = fs::read(&p).unwrap();
    d.file_opened(p.clone());
    settle(&mut d);
    assert_eq!(pixel(d.editor.doc()), 12051);
    assert!(!d.projects.current.warning.is_empty());
    let saved = d.projects.current.path.clone().unwrap();
    assert_ne!(saved, p);
    assert_eq!(pixel(&read(&saved)), 12051);
    assert_eq!(fs::read(p).unwrap(), original);
}

#[test]
fn saved_log_goes_quiet_then_wakes_incrementally_as_an_independent_recovery(){
    let dir=tempfile::tempdir().unwrap();
    let mut d=desk(&dir);
    let mut seed=47557u32;
    d.editor.edit("高精度样本",|doc|{
        let w=doc.width;
        assert!(w>=384&&doc.height>=160);
        for y in 0..160{
            for x in [0,128,256]{
                for px in doc.active_mut().pixels.row_mut(x,y,w){
                    for v in px{
                        seed=seed.wrapping_mul(1664525).wrapping_add(1013904223);
                        *v=(seed>>16)as u16;
                    }
                }
            }
        }
        Ok(())
    }).unwrap();
    ink(&mut d,725);
    settle(&mut d);
    let log=d.projects.current.io.log_path.clone();
    let seed_stamp=mds::stamp(&log).unwrap();
    assert!(seed_stamp.len()>256<<10);
    d.save_project();
    settle(&mut d);
    assert!(d.projects.journal_cache.remaining().is_some());
    assert!(!log.exists());
    let base=d.projects.current.path.clone().unwrap();
    let durable=mds::stamp(&base).unwrap();
    // A separate workbench may scan at any time. It cannot restore or
    // evict a still-active session's clean checkpoint.
    let mut other=desk(&dir);
    other.projects.recovering_scanned=false;
    until(&mut other,|x|x.projects.rescan.is_none());
    assert!(other.projects.recovery.is_empty());
    let bytes=d.projects.current.io.journal_written;
    ink(&mut d,923);
    settle(&mut d);
    assert_eq!(d.projects.current.io.journal_resumes,1);
    assert_eq!(mds::stamp(&log).unwrap().generation,seed_stamp.generation+1);
    assert!(d.projects.current.io.journal_written-bytes<seed_stamp.len()/2);
    assert_eq!(mds::stamp(&base).unwrap(),durable);
    assert_eq!(pixel(&read(&base)),725);
    drop(d);
    fs::remove_file(base).unwrap();
    other.projects.recovering_scanned=false;
    until(&mut other,|x|x.projects.rescan.is_none());
    assert_eq!(other.projects.recovery.len(),1);
    assert_eq!(other.projects.recovery[0].path,log);
    assert_eq!(pixel(&read(&log)),923);
}

#[test]
fn android_recovery_returns_an_independent_copy_even_with_a_separate_picker_open() {
    let dir=tempfile::tempdir().unwrap();
    let mut d=desk(&dir);
    let source=dir.path().join("old.mds");
    ink(&mut d,0x1234);
    mousedraw_legacy::write(&source,d.editor.doc(),&[],&Context::standalone()).unwrap();
    let untouched=fs::read(&source).unwrap();
    d.requests.clear();
    d.browse_legacy_android();
    assert!(d.requests.is_empty());
    d.event(Event::AndroidCopy(source.clone()));
    assert!(d.projects.opening.is_none());
    d.android=true;
    d.browse_legacy_android();
    assert!(matches!(d.requests.pop(),Some(Request::RestoreAndroid)));
    d.event(Event::AndroidCopy("relative.mds".into()));
    assert!(d.projects.opening.is_none());
    assert!(matches!(d.requests.pop(),Some(Request::ReleaseAndroidCopy(_))));
    d.file_picker(true);
    d.catalogue.import_next=true;
    d.event(Event::AndroidCopy(source.clone()));
    assert_eq!(d.projects.android_staged.as_ref(),Some(&source));
    d.event(Event::AndroidCopy(source.clone()));
    assert!(matches!(d.requests.as_slice(),[Request::Open]));
    let second=dir.path().join("another.mds");
    d.event(Event::AndroidCopy(second.clone()));
    assert!(matches!(d.requests.pop(),Some(Request::ReleaseAndroidCopy(p)) if p==second));
    settle(&mut d);
    assert!(matches!(d.requests.pop(),Some(Request::ReleaseAndroidCopy(p)) if p==source));
    assert!(d.projects.android_staged.is_none());
    assert!(d.catalogue.import_next);
    assert!(d.projects.launch==Some(ReadMode::Repair));
    assert!(d.projects.current.path.as_ref().is_some_and(|p|p!=&source));
    assert_eq!(pixel(d.editor.doc()),0x1234);
    assert_eq!(fs::read(&source).unwrap(),untouched);
}

fn released(d: &Desk, path: &Path) -> usize {
    d.requests.iter().filter(|r| {
        matches!(r, Request::ReleaseAndroidCopy(p) if p == path)
    }).count()
}

#[test]
fn android_import_survives_release_and_a_fresh_gallery_open() {
    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let source = cache.path().join("同名.mds");
    let mut d = desk(&dir);
    d.android = true;
    ink(&mut d, 0x2b2c);
    mds::save(&source, d.editor.doc(), None, 1, &Context::standalone()).unwrap();
    let untouched = fs::read(&source).unwrap();
    ink(&mut d, 0x0102);
    d.file_picker(false);
    d.event(Event::Open(source.clone()));
    assert_eq!(d.projects.android_staged.as_ref(), Some(&source));
    d.file_picker(true);
    d.event(Event::Open(source.clone())); // Duplicate arrival while a worker owns it.
    assert!(d.projects.launch == Some(ReadMode::Repair));
    d.event(Event::OpenCancelled);
    assert_eq!(released(&d, &source), 0);
    let other = dir.path().join("同名.mds");
    d.file_picker(false);
    d.event(Event::Open(other.clone()));
    assert_eq!(released(&d, &other), 1);
    assert_eq!(released(&d, &source), 0);
    until(&mut d, |x| released(x, &source) == 1);
    assert_eq!(fs::read(&source).unwrap(), untouched);
    fs::remove_file(&source).unwrap(); // Model Android consuming the exact claim.
    settle(&mut d);
    assert_eq!(released(&d, &source), 1);
    assert!(d.projects.android_staged.is_none());
    assert_eq!(pixel(d.editor.doc()), 0x2b2c);
    let saved = d.projects.current.path.clone().unwrap();
    assert!(saved.starts_with(dir.path()));
    assert_eq!(pixel(&read(&saved)), 0x2b2c);
    drop(d);

    let mut restarted = desk(&dir);
    restarted.android = true;
    restarted.projects.recovering_scanned = false;
    restarted.open_gallery_file(saved.clone());
    settle(&mut restarted);
    until(&mut restarted, |x| x.projects.rescan.is_none());
    assert_eq!(pixel(restarted.editor.doc()), 0x2b2c);
    assert_eq!(restarted.projects.current.path.as_ref(), Some(&saved));
    assert!(restarted.projects.current.source.is_none());
    assert!(restarted.projects.recovery.iter().all(|p| p.path != source));
    assert_eq!(released(&restarted, &saved), 0);
}

#[test]
fn android_failed_read_and_cancelled_picker_have_distinct_lifetimes() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = desk(&dir);
    d.android = true;
    let key = d.projects.current.key;
    let broken = dir.path().join("bad.clip");
    fs::write(&broken, b"CSFCHUNK").unwrap();
    d.file_picker(false);
    d.event(Event::OpenCancelled);
    assert!(d.projects.launch.is_none());
    assert_eq!(released(&d, &broken), 0);
    d.file_picker(false);
    d.event(Event::Open(broken.clone()));
    assert_eq!(released(&d, &broken), 0);
    settle(&mut d);
    assert_eq!(d.projects.current.key, key);
    assert!(d.projects.android_staged.is_none());
    assert_eq!(released(&d, &broken), 1);
    assert!(broken.exists());
    // A non-picker arrival, for instance an already-owned LAN file.
    d.file_opened(broken.clone());
    settle(&mut d);
    assert_eq!(released(&d, &broken), 1);
}

#[test]
fn android_cancelled_reader_releases_its_copy_only_after_completion() {
    use std::sync::mpsc::channel;
    let dir = tempfile::tempdir().unwrap();
    let mut d = desk(&dir);
    d.android = true;
    let key = d.projects.current.key;
    let input = dir.path().join("repair.mds");
    mds::save(&input, d.editor.doc(), None, 1, &Context::standalone()).unwrap();
    let (ready, started) = channel();
    let (release, wait) = channel();
    let timeout = Duration::from_secs(10);
    let blocker = d.resources.queue().unwrap()
        .submit(Priority::Interactive, d.resources.limits.bytes(), move |_| {
            ready.send(()).unwrap();
            wait.recv_timeout(timeout).unwrap();
            Ok(())
        }).unwrap();
    started.recv_timeout(timeout).unwrap();
    d.file_picker(true);
    d.event(Event::Open(input.clone()));
    assert_eq!(d.projects.android_staged.as_ref(), Some(&input));
    d.projects.opening.as_ref().unwrap().cancel();
    assert_eq!(released(&d, &input), 0);
    release.send(()).unwrap();
    blocker.join().unwrap();
    settle(&mut d);
    assert_eq!(d.projects.current.key, key);
    assert_eq!(released(&d, &input), 1);
    assert!(d.projects.android_staged.is_none());
}

#[test]
fn close_only_discards_the_approved_revision_while_an_old_save_is_finishing() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = desk(&dir);
    ink(&mut d, 1601);
    d.save_project();
    d.tick_projects();
    ink(&mut d, 1602);
    d.projects.current.io.confirm_discard(&d.editor);
    d.projects.leaving = Some(Closing::All);
    ink(&mut d, 1603);
    settle(&mut d);
    assert!(d.projects.current.io.discard.is_none());
    assert!(d.close && d.editor.committed_unsaved());
    assert!(!d.requests.iter().any(|r| matches!(r, Request::Exit)));
    let saved = d.projects.current.path.clone().unwrap();
    assert_eq!(pixel(&read(&saved)), 1601);
    assert_eq!(pixel(&read(&d.projects.current.io.log_path)), 1603);
    d.cancel_close();
    d.save_project();
    settle(&mut d);
    assert_eq!(pixel(&read(&saved)), 1603);
}

#[test]
fn cancelled_close_all_keeps_discarded_live_tabs_dirty_and_recoverable() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = desk(&dir);
    ink(&mut d, 1701);
    d.keep_current();
    d.open_generated(Document::new(64, 64, Depth::Sixteen).unwrap(), "临时图层".into());
    ink(&mut d, 1702);
    settle(&mut d);
    d.projects.current.io.confirm_discard(&d.editor);
    d.projects.tabs[0].discard();
    d.projects.leaving = Some(Closing::All);
    assert!(!d.projects.tabs[0].needs_save());
    ink(&mut d, 1703);
    until(&mut d, |d| d.close);
    assert!(d.projects.tabs[0].needs_save());
    d.cancel_close();
    d.flush_projects();
    settle(&mut d);
    assert_eq!(pixel(&read(d.projects.tabs[0].file.path.as_ref().unwrap())), 1701);
    assert_eq!(pixel(&read(d.projects.current.path.as_ref().unwrap())), 1703);
}

#[test]
fn close_waits_for_a_live_stroke_and_does_not_swallow_the_next_edit() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = desk(&dir);
    d.projects.leaving = Some(Closing::Tab);
    let key = d.projects.current.key;
    assert!(d.editor.begin(mousedraw_canvas::StrokeSpec {
        brush: Default::default(),
        tool: mousedraw_canvas::Tool::Brush,
        color: [11, 12, 13, 65535],
        seed: 23,
    }));
    d.poll_close();
    assert!(d.projects.leaving == Some(Closing::Tab) && !d.close);
    d.editor.cancel();
    ink(&mut d, 1801);
    d.poll_close();
    assert!(d.close && d.projects.closing == Some(Closing::Tab));
    assert_eq!(d.projects.current.key, key);
}

#[test]
fn an_unchanged_discard_closes_only_the_requested_tab_and_retires_its_log() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = desk(&dir);
    ink(&mut d, 1901);
    settle(&mut d);
    let key = d.projects.current.key;
    let path = d.projects.current.io.log_path.clone();
    assert!(path.exists());
    d.projects.current.io.confirm_discard(&d.editor);
    d.projects.leaving = Some(Closing::Tab);
    until(&mut d, |d| d.projects.current.key != key);
    assert!(!path.exists());
    assert!(!d.close && !d.requests.iter().any(|r| matches!(r, Request::Exit)));
}

fn assert_draft_visible(d: &Desk, key: u64) {
    assert!(d.typography.modal());
    assert_eq!(d.projects.current.key, key);
    assert!(!d.close && d.projects.leaving.is_none() && d.projects.closing.is_none());
    assert!(!d.requests.iter().any(|r| matches!(r, Request::Exit)));
}

#[test]
fn a_text_draft_on_an_unmodified_canvas_survives_close_tab_close_and_manual_save() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = desk(&dir);
    d.gallery.open = false;
    d.typography_example();
    let key = d.projects.current.key;
    assert!(!d.editor.unsaved() && !d.editor.can_undo());
    d.event(Event::Close);
    assert_eq!(d.message, "请先应用或取消文字编辑");
    assert_draft_visible(&d, key);
    d.prompt_close(false);
    d.save_project();
    assert!(!d.projects.current.io.busy());
    d.show_gallery();
    assert!(!d.gallery.open);
    assert_draft_visible(&d, key);
    assert!(d.typography_back());
    if d.typography.modal() { assert!(d.typography_back()); }
    assert!(!d.typography.modal());
    d.prompt_close(true);
    // An isolated data root still starts the brush and material libraries.
    // Drive the real frame loop so those async guards can finish normally.
    let start = Instant::now();
    while d.projects.leaving.is_some() && start.elapsed() < Duration::from_secs(8) {
        let _ = d.run(start.elapsed());
        std::thread::sleep(Duration::from_millis(3));
    }
    assert_eq!(d.requests.iter().filter(|r| matches!(r, Request::Exit)).count(), 1,
        "close waiting: {} / {} / {} / {}", d.message, d.catalogue.busy(), d.materials.busy(), d.typography.busy());
}

#[test]
fn final_close_rechecks_a_late_draft_and_revokes_an_earlier_discard() {
    for mode in [Closing::Tab, Closing::All] {
        let dir = tempfile::tempdir().unwrap();
        let mut d = desk(&dir);
        d.gallery.open = false;
        ink(&mut d, 2012);
        let key = d.projects.current.key;
        let before = d.editor.revision();
        d.projects.current.io.confirm_discard(&d.editor);
        d.projects.leaving = Some(mode);
        d.typography_example();
        d.poll_close();
        assert_draft_visible(&d, key);
        assert!(d.projects.current.io.discard.is_none());
        assert_eq!(before, d.editor.revision());
        assert_eq!(pixel(d.editor.doc()), 2012);
    }
}

#[test]
fn completed_load_is_an_independent_tab_if_typing_started_during_decode() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = desk(&dir);
    d.gallery.open = false;
    let key = d.projects.current.key;
    d.typography_example();
    let mut doc = Document::new(128, 256, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(0, 0, 128)[0] = [17923; 4];
    d.projects.ready = Some(Opened {
        doc, title: "Second".into(), origin: None, base: None, warnings: vec![],
    });
    d.tick_projects();
    assert_draft_visible(&d, key);
    assert!(d.projects.ready.is_none() && d.projects.tabs.len() == 1);
    let other = d.projects.tabs[0].file.key;
    assert_eq!(pixel(d.project_editor(other).unwrap().doc()), 17923);
    d.choose_tab(other);
    assert!(d.projects.activate.is_none());
    // A tap accepted before the new draft must not win on a later tick.
    d.projects.activate = Some(other);
    d.tick_projects();
    assert!(d.projects.activate.is_none());
    assert_draft_visible(&d, key);
    assert!(d.typography_back());
    if d.typography.modal() { assert!(d.typography_back()); }
    d.choose_tab(other);
    until(&mut d, |d| d.projects.current.key == other);
    assert_eq!(pixel(d.editor.doc()), 17923);
    settle(&mut d);
}

#[test]
fn close_never_treats_a_filter_or_gradient_preview_as_a_clean_idle_canvas() {
    for filter in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let mut d = desk(&dir);
        d.gallery.open = false;
        if filter { d.tablet_fx_example(1); }
        else { d.gradient_example("gradient-solid"); }
        assert!(d.pending_canvas_draft().is_some());
        let revision = d.editor.revision();
        d.event(Event::Close);
        assert!(!d.close && d.projects.leaving.is_none());
        assert_eq!(d.editor.revision(), revision);
        assert!(d.pending_canvas_draft().is_some());
        assert!(!d.requests.iter().any(|r| matches!(r, Request::Exit)));
    }
}
