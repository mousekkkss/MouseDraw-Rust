//! Generated fixtures, no installation data or gallery photographs.
use super::*;
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use mousedraw_canvas::{Depth, Document};
use mousedraw_workset::Context;
use std::{
    fs,
    io::{Read, Write},
    sync::Arc,
};
use tempfile::tempdir;

fn synthetic(names: &[&str]) -> (tempfile::TempDir, Bank) {
    let dir = tempdir().unwrap();
    for name in names {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, name.as_bytes()).unwrap();
    }
    let bank = scan(dir.path(), false, &Context::standalone()).unwrap();
    (dir, bank)
}

#[test]
fn search_and_recent_address_real_files_without_expanding_a_stack() {
    let (_dir, bank) = synthetic(&[
        "work/frame10.mds",
        "work/frame2.mds",
        "study.mdraw",
        "sky.png",
        "hidden.prbr",
    ]);
    let ctx = Context::standalone();
    let mut state = State {
        sort: Sort::Name,
        asc: true,
        ..Default::default()
    };
    state.recent("work/frame2.mds");
    state.recent("study.mdraw");
    let q = Query::default();
    let first = select(&bank, &state, &q, &ctx).unwrap();
    assert_eq!(first.counts, [3, 2, 0, 3, 1, 3]);
    assert_eq!(first.items[0].title, "frame2");
    let target = &first.items[0].key;
    let moved = first.items[1].key.clone();
    state
        .layout
        .arrange(
            &first.items,
            "",
            std::slice::from_ref(&moved),
            target,
            Place::Stack,
            "帧",
        )
        .unwrap();
    state.sort = Sort::Manual;
    let all = select(&bank, &state, &q, &ctx).unwrap();
    assert_eq!(all.items.len(), 2);
    let id = all.items[0].key.clone();
    assert_eq!(all.items[0].members.len(), 2);
    assert_eq!(all.items[0].source().key, *target);
    let found = select(
        &bank,
        &state,
        &Query {
            search: "FRAME".into(),
            ..q.clone()
        },
        &ctx,
    )
    .unwrap();
    assert_eq!(found.eligible, 2);
    let recent = select(
        &bank,
        &state,
        &Query {
            mode: Mode::Recent,
            ..q.clone()
        },
        &ctx,
    )
    .unwrap();
    assert_eq!(recent.items[0].key, "study.mdraw");
    let nested = select(
        &bank,
        &state,
        &Query {
            inside: id.clone(),
            ..q.clone()
        },
        &ctx,
    )
    .unwrap();
    state
        .layout
        .arrange(
            &nested.items,
            &id,
            std::slice::from_ref(&moved),
            target,
            Place::Before,
            "",
        )
        .unwrap();
    assert_eq!(state.layout.stack(&id).unwrap().paths[0], moved);
    state.layout.release(&id, &[moved]);
    assert_eq!(state.layout.stack(&id).unwrap().paths.len(), 1);
    state.layout.release(&id, &[]);
    assert_eq!(select(&bank, &state, &q, &ctx).unwrap().eligible, 3);
}

#[test]
fn layout_migration_preserves_offline_members_and_isolates_roots() {
    let dir = tempdir().unwrap();
    let data = dir.path();
    let root = data.join("work");
    let bytes=serde_json::to_vec(&serde_json::json!({
        "md:gallery.layout.1:local":r#"{"manual":true,"order":[":stack/team"],"stacks":[{"id":":stack/team","title":"图集","paths":["group/x.mds","archive/y.mds","../other.mds"]}]}"#,
        "md:recent:local":["group/x.mds","../escape.mds"],
        "md:stars:local":["group/x.mds"],
        "md:view":"grid","md:gallery.zoom":1.6
    })).unwrap();
    let mut state = State::from_legacy(&bytes, "local").unwrap();
    assert_eq!(state.recent, ["group/x.mds"]);
    assert_eq!(state.sort, Sort::Manual);
    assert_eq!(state.layout.stacks[0].paths.len(), 2);
    state.remap("group", Some("v2"));
    assert!(state.stars.contains("v2/x.mds"));
    assert_eq!(state.layout.stacks[0].paths, ["v2/x.mds", "archive/y.mds"]);
    state.store(data, &root, &Context::standalone()).unwrap();
    assert_eq!(State::load(data, &root).unwrap(), state);
    assert_eq!(
        State::load(data, &data.join("other")).unwrap(),
        State::default()
    );
}

#[test]
fn damaged_layout_preserves_bytes_and_recovers_only_its_own_library() {
    let dir = tempdir().unwrap();
    let data = dir.path();
    let root = data.join("workspace");
    let ctx = Context::standalone();
    let mut state = State::default();
    state.recent("journey.mds");
    state.stars.insert("journey.mds".into());
    state.store(data, &root, &ctx).unwrap();
    let private = data.join("Gallery");
    let all = || {
        fs::read_dir(&private)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>()
    };
    let primary = all()
        .into_iter()
        .find(|p| !p.to_string_lossy().contains(".recovery."))
        .unwrap();
    let mirror = primary.with_extension("recovery.json");
    let broken = br#"{"partial":"#;
    fs::write(&primary, broken).unwrap();
    assert!(State::load(data, &root).is_err());
    let (again, note) = State::recover(data, &root, &ctx).unwrap();
    assert_eq!(again, state);
    assert!(note.is_some());
    assert_eq!(State::load(data, &root).unwrap(), state);
    assert!(
        all()
            .iter()
            .any(|p| fs::read(p).unwrap().as_slice() == broken)
    );
    assert_eq!(all().len(), 3);
    fs::write(&primary, broken).unwrap();
    fs::write(&mirror, b"invalid mirror").unwrap();
    let (fallback, note) = State::recover(data, &root, &ctx).unwrap();
    assert_eq!(fallback, State::default());
    assert!(note.is_some());
    assert_eq!(all().len(), 4);
    assert_eq!(fs::read(&primary).unwrap().as_slice(), broken);
    assert_eq!(
        State::recover(data, &data.join("elsewhere"), &ctx).unwrap(),
        (State::default(), None)
    );
    assert_eq!(all().len(), 4);
}

#[cfg(unix)]
#[test]
fn unsafe_layout_path_keeps_external_record_untouched() {
    let private = tempdir().unwrap();
    let external = tempdir().unwrap();
    let data = private.path();
    let root = data.join("workspace");
    let ctx = Context::standalone();
    std::os::unix::fs::symlink(external.path(), data.join("Gallery")).unwrap();
    assert!(State::default().store(data, &root, &ctx).is_err());
    assert!(State::recover(data, &root, &ctx).is_err());
    assert_eq!(fs::read_dir(external.path()).unwrap().count(), 0);
}

#[test]
fn disk_moves_guard_open_files_revisions_and_existing_targets() {
    let (dir, bank) = synthetic(&["a.mds", "b.mds", "work/a.mds"]);
    let ctx = Context::standalone();
    let root = dir.path();
    let a = [bank.entries["a.mds"].clone()];
    let b = [bank.entries["b.mds"].clone()];
    assert!(apply(root, &a, Job::Trash, &[root.join("a.mds")], &ctx).is_err());
    assert!(
        apply(root, &a, Job::Rename("b.mds".into()), &[], &ctx)
            .unwrap()
            .error
            .is_some()
    );
    assert!(
        apply(root, &a, Job::Move("../outside".into()), &[], &ctx)
            .unwrap()
            .error
            .is_some()
    );
    assert_eq!(apply(root, &a, Job::Copy, &[], &ctx).unwrap().done.len(), 1);
    assert!(root.join("a (2).mds").is_file());
    let moved = apply(root, &a, Job::Move("work".into()), &[], &ctx).unwrap();
    assert_eq!(moved.done[0].to.as_deref(), Some("work/a (2).mds"));
    assert_eq!(fs::read(root.join("work/a.mds")).unwrap(), b"work/a.mds");
    fs::write(root.join("b.mds"), b"new generation").unwrap();
    assert!(
        apply(root, &b, Job::Trash, &[], &ctx)
            .unwrap()
            .error
            .is_some()
    );
    assert_eq!(fs::read(root.join("b.mds")).unwrap(), b"new generation");
}

#[test]
fn batch_relocation_rewrites_paths_once_and_reports_the_successful_prefix() {
    let (dir, bank) = synthetic(&[
        "first/a.mds",
        "second/a.mds",
        "third/a.mds",
        "dest/keep.png",
    ]);
    let root = dir.path();
    let ctx = Context::standalone();
    let cards: Vec<_> = ["first/a.mds", "second/a.mds", "third/a.mds"]
        .into_iter()
        .map(|name| bank.entries[name].clone())
        .collect();
    let mut state = State::default();
    state.layout.order = cards.iter().map(|c| c.key.clone()).collect();
    state.stars.extend(state.layout.order.iter().cloned());
    state.recent("first/a.mds");
    let mut progress = vec![];
    fs::write(root.join("third/a.mds"), b"replaced behind the editor").unwrap();
    let moved = apply_with_progress(root, &cards, Job::Move("dest".into()), &[], &ctx, |n| {
        progress.push(n)
    })
    .unwrap();
    assert!(moved.error.is_some());
    assert_eq!(progress, vec![1, 2]);
    state.remap_batch(&moved.done);
    assert_eq!(state.recent, ["dest/a.mds"]);
    assert!(state.stars.contains("dest/a (2).mds"));
    assert_eq!(
        state.layout.order,
        ["dest/a.mds", "dest/a (2).mds", "third/a.mds"]
    );
    state.layout.stacks.push(Stack {
        id: ":stack/1".into(),
        title: "组".into(),
        paths: vec!["third/a.mds".into()],
    });
    state.layout.order.push(":stack/1".into());
    state.remap_batch(&[
        Change {
            from: Some("dest".into()),
            to: Some("moved".into()),
        },
        Change {
            from: Some("dest/a.mds".into()),
            to: Some("override.mds".into()),
        },
        Change {
            from: Some("third".into()),
            to: None,
        },
    ]);
    assert_eq!(state.layout.order, ["override.mds", "moved/a (2).mds"]);
    assert!(state.layout.stacks.is_empty());
    assert_eq!(state.recent, ["override.mds"]);
    assert_eq!(state.stars.len(), 2);
}

#[test]
fn restore_after_restart_and_read_a_legacy_receipt_without_overwriting() {
    let (dir, bank) = synthetic(&["original.mds", "c.png"]);
    let root = dir.path();
    let ctx = Context::standalone();
    let file = [bank.entries["original.mds"].clone()];
    let result = apply(root, &file, Job::Trash, &[], &ctx).unwrap();
    assert_eq!(result.done.len(), 1);
    let old = root.join(".mousedraw-trash/123-aabbcc");
    fs::create_dir(&old).unwrap();
    fs::write(
        old.join("restore.json"),
        br#"{"path":"recovered.mds","time":7}"#,
    )
    .unwrap();
    fs::write(old.join("content"), b"recovered").unwrap();
    let again = scan(root, false, &ctx).unwrap();
    assert_eq!(again.bin.len(), 2);
    assert_eq!(
        apply(root, &again.bin, Job::Restore, &[], &ctx)
            .unwrap()
            .done
            .len(),
        2
    );
    assert_eq!(
        fs::read(root.join("original.mds")).unwrap(),
        b"original.mds"
    );
    assert_eq!(fs::read(root.join("recovered.mds")).unwrap(), b"recovered");
    assert!(
        apply(root, &again.bin, Job::Restore, &[], &ctx)
            .unwrap()
            .error
            .is_some()
    );
    assert!(scan(root, false, &ctx).unwrap().bin.is_empty());
}

#[test]
fn export_zip_uses_distinct_basenames_and_no_extension_assumptions() {
    let (dir, bank) = synthetic(&["work/a.mds", "other/a.mds"]);
    let root = dir.path();
    let out = root.join("picker-output");
    let cards: Vec<_> = bank
        .entries
        .values()
        .filter(|c| c.kind == Kind::Project)
        .cloned()
        .collect();
    export(root, &cards, &out, true, &Context::standalone()).unwrap();
    let mut archive = zip::ZipArchive::new(fs::File::open(&out).unwrap()).unwrap();
    assert_eq!(archive.len(), 2);
    let mut text = String::new();
    archive
        .by_name("a (2).mds")
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "work/a.mds");
    assert!(export(root, &cards, &out, true, &Context::standalone()).is_err());
}

#[test]
fn history_checks_revision_and_rejects_a_replaced_project() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let file = root.join("scene.mds");
    let ctx = Context::standalone();
    let mut doc = Document::new(128, 128, Depth::Sixteen).unwrap();
    let saved = mousedraw_mds::save(&file, &doc, None, 7, &ctx).unwrap();
    let bank = scan(root, false, &ctx).unwrap();
    let card = &bank.entries["scene.mds"];
    assert!(history(root, card, 64, &ctx).is_err());
    assert_eq!(history(root, card, 16 << 20, &ctx).unwrap()[0].revision, 7);
    doc.active_mut().pixels.row_mut(0, 0, 1)[0] = [123, 456, 789, 65535];
    mousedraw_mds::save(&file, &doc, Some(&saved.stamp), 13, &ctx).unwrap();
    assert!(history(root, card, 16 << 20, &ctx).is_err());
    let updated = scan(root, false, &ctx).unwrap();
    let records = history(root, &updated.entries["scene.mds"], 16 << 20, &ctx).unwrap();
    assert_eq!(
        records.iter().map(|r| r.revision).collect::<Vec<_>>(),
        vec![13, 7]
    );
}

#[test]
fn gallery_small_and_large_previews_rebuild_old_vector_paths_before_display(){
    use serde_json::json;
    let ctx=Context::standalone();
    let dir=tempdir().unwrap();
    let root=dir.path();
    let mut doc=Document::new(24,12,Depth::Sixteen).unwrap();
    doc.paper=None;
    let colour=[65535,0,0,65535];
    for x in 0..24{doc.active_mut().pixels.row_mut(x,5,24)[0]=colour;}
    let nodes=[[8,0],[23,0],[23,11],[8,11]].map(|[x,y]|{
        let point=json!({"x":x,"y":y});
        json!({"x":x,"y":y,"enter":point,"exit":point})
    });
    let path=json!({"id":"square","nodes":nodes,"closed":true,"color":"#111111",
        "fill":"#111111","width":1,"filled":true,"stroked":false,"opacity":1});
    let row=json!({"vectorMask":{"items":[path]}});
    doc.active_mut().metadata.insert("mds1.row".into(),row.to_string().into());
    // A migrated project may lack the separate native cache until opened.
    mousedraw_mds::save(&root.join("native.mds"),&doc,None,1,&ctx).unwrap();
    let original=root.join("older.mds");
    mousedraw_legacy::write(&original,&doc,&[],&ctx).unwrap();
    let mut broken=doc.clone();
    broken.active_mut().metadata.insert("mds1.row".into(),r#"{"vectorMask":true}"#.into());
    mousedraw_mds::save(&root.join("broken.mds"),&broken,None,1,&ctx).unwrap();
    let bank=scan(root,false,&ctx).unwrap();
    for name in ["native.mds","older.mds"]{
        let card=&bank.entries[name];
        let before=fs::read(root.join(name)).unwrap();
        for edge in [180,768]{
            let p=thumbnail(root,card,edge,48<<20,&ctx).unwrap();
            assert_eq!([p.width,p.height],[24,12]);
            assert_eq!(p.rgba[(5*24+2)*4+3],0,"{name} {edge}");
            let offset=(5*24+14)*4;
            assert_eq!(&p.rgba[offset..offset+4],&[255,0,0,255]);
            assert!(thumbnail(root,&bank.entries["broken.mds"],edge,48<<20,&ctx).is_err());
        }
        assert_eq!(before,fs::read(root.join(name)).unwrap());
    }
}

#[test]
fn quick_cover_then_high_resolution_and_low_image_bits() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let ctx = Context::standalone();
    let mut doc = Document::new(777, 389, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(0, 0, 777)[0] = [509, 45570, 60000, 65535];
    mousedraw_mds::save(&root.join("fresh.mds"), &doc, None, 1, &ctx).unwrap();
    let bank = scan(root, false, &ctx).unwrap();
    let entry = &bank.entries["fresh.mds"];
    let fast = thumbnail(root, entry, 256, 16 << 20, &ctx).unwrap();
    assert_eq!(fast.info.width, 777);
    assert!(fast.width <= 256);
    let detail = thumbnail(root, entry, 1024, 32 << 20, &ctx).unwrap();
    assert_eq!((detail.width, detail.height), (777, 389));
    assert_eq!(
        &detail.rgba[..4],
        &mousedraw_canvas::rgba8([509, 45570, 60000, 65535])
    );
    let file = root.join("picked");
    let channels = [157u16, 3845, 24701, 0, 87, 4725, 5013, 65535];
    let bytes: Vec<_> = channels.into_iter().flat_map(u16::to_ne_bytes).collect();
    let mut out = vec![];
    PngEncoder::new(&mut out)
        .write_image(&bytes, 2, 1, ExtendedColorType::Rgba16)
        .unwrap();
    fs::File::create(&file).unwrap().write_all(&out).unwrap();
    let image = image_document(&file, 4 << 20, &ctx).unwrap();
    assert_eq!(image.depth, Depth::Sixteen);
    assert_eq!(
        image.active_layer().pixels.pixel(0, 0),
        [157, 3845, 24701, 0]
    );
    assert!(image_document(&file, 1024, &ctx).is_err());
}

#[test]
fn png_thumbnail_streams_below_frame_size_without_transparent_color_bleed() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let ctx = Context::standalone();
    let file = root.join("mixed.png");
    {
        let samples = [255, 0, 0, 255, 0, 0, 255, 0].repeat(1024 * 1024);
        PngEncoder::new(fs::File::create(&file).unwrap())
            .write_image(&samples, 2048, 1024, ExtendedColorType::Rgba8)
            .unwrap();
    }
    let bank = scan(root, false, &ctx).unwrap();
    assert!(image_document(&file, 2 << 20, &ctx).is_err());
    let p = thumbnail(root, &bank.entries["mixed.png"], 128, 2 << 20, &ctx).unwrap();
    assert_eq!((p.width, p.height), (128, 64));
    assert_eq!((p.info.width, p.info.height), (2048, 1024));
    assert!(
        p.rgba
            .chunks_exact(4)
            .all(|pixel| pixel == [255, 0, 0, 128])
    );
}

#[test]
fn rgba16_low_alpha_keeps_fine_weight_and_no_hidden_blue_edge() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let ctx = Context::standalone();
    let lanes = [
        [65535u16, 0, 0, 1],
        [0, 65535, 0, 257],
        [65535, 0, 0, 32769],
        [0, 0, 65535, 0],
    ];
    let raw: Vec<u8> = lanes
        .into_iter()
        .cycle()
        .take(128 * 2)
        .flatten()
        .flat_map(u16::to_ne_bytes)
        .collect();
    PngEncoder::new(fs::File::create(root.join("edge.png")).unwrap())
        .write_image(&raw, 128, 2, ExtendedColorType::Rgba16)
        .unwrap();
    let bank = scan(root, false, &ctx).unwrap();
    let p = thumbnail(root, &bank.entries["edge.png"], 64, 2 << 20, &ctx).unwrap();
    assert_eq!((p.width, p.height), (64, 1));
    for px in p.rgba.chunks_exact(8) {
        assert_eq!(px, &[1, 254, 0, 1, 255, 0, 0, 64]);
    }
    let original = image_document(&root.join("edge.png"), 2 << 20, &ctx).unwrap();
    assert_eq!(original.active_layer().pixels.pixel(3, 1), lanes[3]);
}

#[test]
fn png_gray_alpha_preserves_full_precision_until_the_final_byte() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let ctx = Context::standalone();
    let samples = [257u16 * 85 + 128, 257 * 142 + 129, 257 * 10 + 129, 65535];
    let data: Vec<_> = samples.into_iter().flat_map(u16::to_ne_bytes).collect();
    PngEncoder::new(fs::File::create(root.join("gray.png")).unwrap())
        .write_image(&data, 2, 1, ExtendedColorType::La16)
        .unwrap();
    let bank = scan(root, false, &ctx).unwrap();
    let p = thumbnail(root, &bank.entries["gray.png"], 192, 2 << 20, &ctx).unwrap();
    assert_eq!(p.rgba, [85, 85, 85, 143, 11, 11, 11, 255]);
}

#[test]
fn hundred_thousand_rows_still_have_a_small_visible_window() {
    let m = Metrics::new(911., 1280., true, false, 1.);
    let n = 100_000;
    assert_eq!(m.columns, 3);
    let middle = m.visible(n, m.extent(n) * 0.5, 550.);
    assert!(middle.len() <= 36 && middle.contains(&50_000));
    assert_eq!(m.visible(n, m.extent(n) - 500., 500.).end, n);
    assert!(m.visible(0, 0., 0.).is_empty());
    assert!(Metrics::new(911., 1280., true, false, 0.62).columns > m.columns);
}

#[test]
fn generated_studies_have_editable_layers_and_distinct_covers() {
    let ctx = Context::standalone();
    let mut covers = std::collections::HashSet::new();
    for i in 0..3 {
        let item: Arc<Card> = Card::study(i);
        let result = thumbnail(std::path::Path::new(""), &item, 288, 16 << 20, &ctx).unwrap();
        assert_eq!(result.info.layers, 2);
        assert_eq!(result.rgba.len(), 288 * 192 * 4);
        covers.insert(result.rgba);
    }
    assert_eq!(covers.len(), 3);
    let doc = study_document(1, 48 << 20, &ctx).unwrap();
    assert_eq!(doc.dimensions(), [1536, 1024]);
    assert_eq!(doc.layers.len(), 2);
    assert!(doc.layers.iter().all(|l| l.pixels.len() > 0));
    assert!(study_document(1, 8 << 20, &ctx).is_err());
}

#[cfg(unix)]
#[test]
fn links_are_ignored_and_folder_actions_refuse_unlisted_data() {
    let (dir, bank) = synthetic(&["safe.mds", "mixed/item.mds", "mixed/private.txt"]);
    let root = dir.path();
    let ctx = Context::standalone();
    std::os::unix::fs::symlink(root.join("safe.mds"), root.join("ref.mds")).unwrap();
    assert!(
        !scan(root, false, &ctx)
            .unwrap()
            .entries
            .contains_key("ref.mds")
    );
    let result = apply(
        root,
        &[bank.entries["mixed"].clone()],
        Job::Trash,
        &[],
        &ctx,
    )
    .unwrap();
    assert!(result.error.is_some());
    assert!(root.join("mixed/private.txt").exists());
}
