//! Replay a real running thumbnail on the same reservation-limited pool
//! as the subsequently selected document. Separate queue and MDS costs.
use super::*;
use mousedraw_canvas::Depth;
use mousedraw_mds as mds;
use mousedraw_workset::{Context as Worker, Load};

#[test]
#[ignore = "release gallery contention in a separate synthetic process"]
fn selected_document_after_thumbnail() {
    let edge: u32 = std::env::var("MD_GALLERY_EDGE").unwrap().parse().unwrap();
    let (layers, depth, target) = match edge {
        2048 => (24, Depth::Sixteen, 96),
        4096 => (48, Depth::Eight, 160),
        8192 => (128, Depth::Sixteen, 384),
        _ => panic!("unexpected test size"),
    };
    for cover in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("synthetic.mds");
        let ctx = Worker::standalone();
        let doc = crate::paint::layered_fixture(edge, layers, depth, false, 0);
        let stamp = if cover {
            mds::save(&path, &doc, None, 1, &ctx)
        } else {
            mds::checkpoint(&path, &doc, None, 1, &ctx)
        }.unwrap().stamp;
        drop(doc);
        let bank = model::scan(dir.path(), false, &ctx).unwrap();
        let card = bank.entries.values().find(|c| c.kind == Kind::Project).unwrap().clone();
        let limit = 512 << 20;
        let pool = Scheduler::new(3, 8, limit).unwrap();
        pool.set_parallel_limits(Some((target << 20, 1)));
        pool.adapt(Load { thermal: 2, ..Default::default() });
        let ui = egui::Context::default();
        for rep in 0..3 {
            for preview in [0, 256, 768] {
                let mut g = Gallery::default();
                let mut busy = false;
                if preview != 0 {
                    g.cache.begin(&ui, true, false);
                    g.cache.fetch(&card, preview, true);
                    g.cache.submit(&pool, dir.path(), &ui);
                    assert_eq!(g.cache.tasks.len(), 1);
                    let start = Instant::now();
                    while pool.stats().active_by_priority[Priority::Background as usize] == 0 {
                        assert!(start.elapsed() < Duration::from_secs(5));
                        assert!(!g.cache.tasks[0].task.is_finished());
                        std::thread::yield_now();
                    }
                    busy = true;
                }
                let start = Instant::now();
                g.open_card(card.clone());
                let launch = g.launch.take().expect("activation was lost");
                let file = dir.path().join(&launch.path);
                let queued = Instant::now();
                let (read_at, doc, next) = pool.submit(Priority::Interactive, limit, move |ctx| {
                    let read_at = Instant::now();
                    mds::load_for_editing(file, limit, ctx).map(|(doc, stamp)| (read_at, doc, stamp))
                }).unwrap().join().unwrap();
                let finish = Instant::now();
                assert_eq!(doc.dimensions(), [edge; 2]);
                assert_eq!(doc.layers.len(), layers as usize);
                assert_eq!(next.digest(), stamp.digest());
                let pending = g.cache.tasks.len();
                println!("gallery_admit {edge} {cover} {rep} {preview} {busy} {pending} {} {} {}",
                    read_at.duration_since(queued).as_micros(),
                    finish.duration_since(read_at).as_micros(),
                    finish.duration_since(start).as_micros());
            }
        }
    }
}
