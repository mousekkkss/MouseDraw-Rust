//! Opt-in, worker-local timings around the real editing loader. Times are
//! nested, not additive: load > layers > pages > blocks. Nothing is timed
//! during fixture generation, the saves, or exact comparison of every row.
use super::*;
use mousedraw_canvas::{Color, PIXELS, SIDE};
use mousedraw_workset::{Priority, Scheduler};
use std::{cell::RefCell, time::Instant};

#[derive(Default, serde::Serialize)]
struct Codec {
    pages: usize,
    reused: usize,
    verified: usize,
    stored_bytes: u64,
    raw_bytes: u64,
    charged_bytes: usize,
    compact_attempts: usize,
    batch_attempts: usize,
    compact_hits: usize,
    // Loader::page. read_into_ns includes all four block timings below.
    prepare_ns: u64,
    read_into_ns: u64,
    ledger_ns: u64,
    convert_ns: u64,
    // Portions of convert_ns, excluding direct raw-page construction.
    compact_hit_ns: u64,
    compact_miss_ns: u64,
    publish_ns: u64,
    // Block::read_into. seek includes header checks. input includes any
    // growth of the packed scratch vector. Raw blocks have no decode step.
    seek_ns: u64,
    input_ns: u64,
    decode_ns: u64,
    verify_ns: u64,
}

#[derive(Default, serde::Serialize)]
struct Profile {
    compact: bool,
    retained_limit: bool,
    admission_ns: u64,
    shell_preview_ns: u64,
    layers_ns: u64,
    extras_validate_ns: u64,
    // Array indices are on-disk codec tags: 0 raw, 1 Snappy, 2 constant.
    codecs: [Codec; 3],
}

thread_local! {
    static PROFILE: RefCell<Option<Profile>> = const { RefCell::new(None) };
}

pub(crate) struct Clock {
    start: Option<Instant>,
    pub(crate) batch: bool,
}

impl Clock {
    pub(crate) fn start() -> Self {
        Self {
            start: PROFILE.with_borrow(Option::is_some).then(Instant::now),
            batch: false,
        }
    }
    pub(crate) fn lap(&mut self) -> u64 {
        let Some(start) = &mut self.start else { return 0 };
        let now = Instant::now();
        now.duration_since(std::mem::replace(start, now)).as_nanos() as u64
    }
    fn finish(mut self, record: impl FnOnce(&mut Profile, u64)) {
        if self.start.is_some() {
            let elapsed = self.lap();
            PROFILE.with_borrow_mut(|slot| record(slot.as_mut().unwrap(), elapsed));
        }
    }
    pub(crate) fn verified(self, block: Block, seek: u64, read: u64, body: u64) {
        if block.kind != RGBA { return; }
        self.finish(|profile, verify| {
            let c = &mut profile.codecs[block.codec as usize];
            c.verified += 1;
            c.stored_bytes += u64::from(block.stored);
            c.raw_bytes += u64::from(block.raw);
            c.seek_ns += seek;
            if block.codec == 0 {
                c.input_ns += body;
            } else {
                c.input_ns += read;
                c.decode_ns += body;
            }
            c.verify_ns += verify;
        });
    }
    pub(crate) fn reused(self, block: Block) {
        self.finish(|p, _| p.codecs[block.codec as usize].reused += 1);
    }
    pub(crate) fn page(
        self, block: Block, stages: [u64; 4], attempted: bool, packed: bool, charge: usize,
    ) {
        let batch = self.batch;
        self.finish(|profile, publish| {
            let c = &mut profile.codecs[block.codec as usize];
            c.pages += 1;
            c.charged_bytes += charge;
            c.compact_attempts += attempted as usize;
            c.batch_attempts += batch as usize;
            c.compact_hits += packed as usize;
            c.prepare_ns += stages[0];
            c.read_into_ns += stages[1];
            c.ledger_ns += stages[2];
            c.convert_ns += stages[3];
            if packed {
                c.compact_hit_ns += stages[3];
            } else if attempted {
                c.compact_miss_ns += stages[3];
            }
            c.publish_ns += publish;
        });
    }
    pub(crate) fn loaded(
        self, admission: u64, preview: u64, layers: u64, compact: bool, retained: bool,
    ) {
        self.finish(|p, extras| {
            p.compact = compact;
            p.retained_limit = retained;
            p.admission_ns = admission;
            p.shell_preview_ns = preview;
            p.layers_ns = layers;
            p.extras_validate_ns = extras;
        });
    }
}

const CAP: usize = 512 << 20;

fn measured(pool: &Scheduler, file: &Path, tier: u32, round: usize) -> (Document, Stamp) {
    let path = file.to_owned();
    let start = Instant::now();
    let (loaded, profile, queue_ns, load_ns) = pool.submit(Priority::Interactive, CAP, move |ctx| {
        let queue = start.elapsed().as_nanos() as u64;
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) { PROFILE.with(RefCell::take); }
        }
        let _reset = Reset;
        PROFILE.with(|slot| assert!(slot.replace(Some(Profile::default())).is_none()));
        let opening = Instant::now();
        let loaded = load_for_editing(path, CAP, ctx)?;
        let load = opening.elapsed().as_nanos() as u64;
        let profile = PROFILE.with(RefCell::take).unwrap();
        Ok((loaded, profile, queue, load))
    }).unwrap().join().unwrap();
    let wall_ns = start.elapsed().as_nanos() as u64;
    let (doc, stamp) = loaded;
    assert_eq!(stamp.generation, if round == 0 { 1 } else { 2 });
    assert_eq!(doc.depth, Depth::Sixteen);
    assert_eq!(doc.layers.len(), 128);
    assert_eq!(doc.stored_tiles(), if round == 0 { 3060 } else { 3444 });
    assert_eq!(profile.compact, tier != 0);
    let mut pages = 0;
    for c in &profile.codecs {
        assert_eq!(c.pages, c.verified);
        if round > 0 { assert!(c.pages > 0, "the edited fixture must exercise each codec"); }
        assert!(c.compact_hits <= c.compact_attempts && c.batch_attempts <= c.compact_attempts);
        assert!(c.seek_ns + c.input_ns + c.decode_ns + c.verify_ns <= c.read_into_ns);
        pages += c.pages + c.reused;
    }
    assert_eq!(pages, doc.stored_tiles());
    for edit in [false, true].into_iter().take(if round == 0 { 1 } else { 2 }) {
        samples(edit, |layer, mask, key, words| {
            let layer = &doc.layers[layer];
            let plane = if mask { layer.mask.as_ref().unwrap() } else { &layer.pixels };
            let page = plane.tile(key).unwrap();
            assert!(page.matches_pixels(words), "layer {} mask={mask} key={key:?}", layer.id);
        });
    }
    println!("\nmds_open_profile {}", serde_json::json!({
        "arch": std::env::consts::ARCH, "tier": tier, "round": round,
        "generation": stamp.generation, "pages": pages, "queue_ns": queue_ns,
        "wall_ns": wall_ns, "load_ns": load_ns, "profile": profile,
    }));
    (doc, stamp)
}

// The seed matches the default 8K x 128, 16-bit studio pressure fixture.
// The edit adds an independent 24 x 16 rectangle of synthetic noisy RGBA
// pages. It models extra decode work, not the timing or output of a brush.
fn samples(edit: bool, mut emit: impl FnMut(usize, bool, Coord, &[Color])) {
    let mut words = vec![[0; 4]; PIXELS];
    if edit {
        let mut rng = 1983u32;
        let mut next = || {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            (rng >> 16) as u16
        };
        for i in 0..384 {
            for (n, pixel) in words.iter_mut().enumerate() {
                *pixel = [next(), next(), next(), if n % 17 == 0 { 0 } else { next() }];
            }
            emit(127, false, [20 + i % 24, 24 + i / 24], &words);
        }
        return;
    }
    for k in 0..127u32 {
        for i in 0..20 {
            let slot = (k * 7 + i * 17) % 4096;
            let key = [slot % 64, slot / 64];
            let id = (k * 41 + i + 1) * 31;
            let mut rng = id;
            for (p, pixel) in words.iter_mut().enumerate() {
                let x = (p % SIDE) as u32;
                let y = (p / SIDE) as u32;
                *pixel = if id % 8 == 0 {
                    rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                    [(rng >> 8) as u16, (rng >> 16) as u16, (rng >> 24) as u16, 65535]
                } else {
                    let n = id + x * 3 + y / (4 + id % 13);
                    [(id / 256) as u16, id as u16, n as u16, if x < 5 { 0 } else { (n * 7) as u16 }]
                };
            }
            emit(k as usize, false, key, &words);
            if k % 5 == 0 {
                words.fill([0, 0, 0, (id * 19) as u16]);
                emit(k as usize, true, key, &words);
            }
        }
    }
}

fn install(doc: &mut Document, edit: bool) {
    samples(edit, |layer, mask, key, words| {
        let layer = &mut doc.layers[layer];
        let plane = if mask { layer.mask.as_mut().unwrap() } else { &mut layer.pixels };
        let page = Tile::from_pixels(words.to_vec()).unwrap();
        plane.set(key, Some(Arc::new(page.compact_rows().unwrap_or(page))));
    });
}

#[test]
#[ignore = "synthetic 8K x 128 release measurements on one isolated worker"]
fn synthetic_open_stages() {
    let tier = std::env::var("MD_TEST_TIER").map_or(512, |v| v.parse::<u32>().unwrap());
    let rounds = std::env::var("MD_TEST_REOPEN").map_or(3, |v| v.parse::<usize>().unwrap());
    assert!((1..=32).contains(&rounds));
    let pool = Scheduler::new(1, 4, CAP).unwrap();
    pool.set_parallel_limits(match tier {
        0 => None,
        512 => Some((48 << 20, 1)),
        4096 => Some((384 << 20, 2)),
        _ => panic!("MD_TEST_TIER must be 512, 4096, or 0 (unrestricted control)"),
    });
    let root = tempdir().unwrap();
    let path = root.path().join("profile.mds");
    let peer = std::env::var("MD_TEST_MDS_PEER").ok();
    if let Some(mode) = peer.as_deref() {
        assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
        match mode {
            "read" => {
                for round in 1..=rounds {
                    let _ = measured(&pool, Path::new("synthetic-peer.mds"), tier, round);
                }
                return;
            }
            "write" => (),
            _ => panic!("unknown synthetic peer task"),
        }
    }
    let ctx = Context::standalone();
    let mut seed = Document::new(8192, 8192, Depth::Sixteen).unwrap();
    let active = seed.layers.pop().unwrap();
    for k in 0..127 {
        let mut layer = Layer::empty(k + 2, "背景");
        layer.visible = k % 9 != 0;
        if k % 5 == 0 {
            layer.mask = Some(Tiles::default());
            layer.mask_enabled = true;
            layer.mask_default = u16::MAX;
        }
        seed.layers.push(layer);
    }
    seed.layers.push(active);
    install(&mut seed, false);
    let begin = Instant::now();
    checkpoint(&path, &seed, None, 1, &ctx).unwrap();
    let initial = begin.elapsed().as_micros();
    drop(seed);
    let (mut doc, base) = measured(&pool, &path, tier, 0);
    install(&mut doc, true);
    let begin = Instant::now();
    let saved = save_with_limit(&path, &doc, Some(&base), 2, CAP, &ctx).unwrap();
    println!("mds_save_us {initial} {}", begin.elapsed().as_micros());
    if peer.as_deref() == Some("write") {
        let mut dest = std::fs::File::create_new("synthetic-peer.mds").unwrap();
        let mut input = std::fs::File::open(&path).unwrap();
        assert_eq!(std::io::copy(&mut input, &mut dest).unwrap(), input.metadata().unwrap().len());
    }
    drop(doc);
    for round in 1..=rounds {
        let (next, stamp) = measured(&pool, &path, tier, round);
        assert_eq!(saved.stamp.generation, stamp.generation);
        drop((next, stamp));
    }
}
