use super::*;
use crate::{Depth, Document, Layer, MAX_LAYERS, Tiles, effect, feather, style};
use std::time::Instant;

// Test-only comparison with the old linear descriptor lists. Keep the three
// former capacities and their different lookup and promotion rules.
type Row<T> = (Weak<str>, bool, T, usize);
pub(super) struct Baseline<T> {
    rows: VecDeque<Row<T>>,
    pub(super) limit: usize,
}

impl<T> Baseline<T> {
    pub(super) fn new() -> Self {
        Self { rows: VecDeque::new(), limit: 0 }
    }
}

impl<T: Clone> Baseline<T> {
    pub(super) fn resolve(
        &mut self,
        text: &Arc<str>,
        old: bool,
        build: impl FnOnce() -> (T, usize),
    ) -> T {
        let rows = &mut self.rows;
        if let Some(i) = rows.iter().position(|(key, kind, ..)| {
            old == *kind && std::ptr::eq(key.as_ptr(), Arc::as_ptr(text))
        }) {
            let result = rows[i].2.clone();
            if self.limit == 128 {
                let row = rows.remove(i).unwrap();
                rows.push_front(row);
            }
            return result;
        }
        let (value, extra) = build();
        if self.limit != 32 {
            rows.retain(|r| r.0.strong_count() > 0);
        }
        let bytes = if extra == 0 { 0 } else { text.len() + extra };
        if self.limit == 128 {
            let mut used = bytes + rows.iter().map(|r| r.3).sum::<usize>();
            while !rows.is_empty() && used > 24 << 20 {
                used -= rows.pop_back().unwrap().3;
            }
        }
        if rows.len() >= self.limit {
            rows.pop_back();
        }
        rows.push_front((Arc::downgrade(text), old, value.clone(), bytes));
        value
    }
}

#[test]
fn all_plain_rows_survive_repeated_passes_and_a_stream_of_compiled_programs() {
    let rows: Vec<Arc<str>> = (0..MAX_LAYERS).map(|i| i.to_string().into()).collect();
    let mut cache = Cache::new();
    let mut parses = 0;
    for _ in 0..4 {
        for (i, s) in rows.iter().enumerate() {
            let id = cache.resolve(s, true, || {
                parses += 1;
                (i, 0)
            });
            assert_eq!(id, i);
            assert_eq!(cache.resolve(s, false, || (i + 1, 408 << 10)), i + 1);
        }
    }
    assert_eq!(parses, MAX_LAYERS);
    assert_eq!(cache.queues[0].keys.len(), MAX_LAYERS);
    assert!(cache.queues[1].bytes <= LIMIT[1]);
    assert_eq!(cache.entries.len(), cache.queues.iter().map(|q| q.keys.len()).sum::<usize>());
}

#[test]
fn weak_keys_remain_distinct_across_edits_and_are_reclaimed_within_budget() {
    let mut cache = Cache::new();
    let mut value: Arc<str> = "a".into();
    let first = Arc::downgrade(&value);
    assert_eq!(cache.resolve(&value, true, || (1, 0)), 1);
    assert_eq!(Arc::strong_count(&value), 1);
    Arc::make_mut(&mut value).make_ascii_uppercase();
    assert!(first.upgrade().is_none());
    assert_eq!(cache.resolve(&value, true, || (2, 0)), 2);
    let rows: Vec<Arc<str>> = (0..MAX_KEYS + 23).map(|i| i.to_string().into()).collect();
    for (i, s) in rows.iter().enumerate() {
        cache.resolve(s, true, || (i, 0));
        if i == 64 {
            assert_eq!(cache.entries.len(), 66);
            assert_eq!(cache.resolve(&value, true, || unreachable!()), 2);
        }
    }
    assert_eq!(cache.queues[0].keys.len(), MAX_KEYS);
    assert_eq!(cache.resolve(&value, true, || unreachable!()), 2);
    assert_eq!(cache.resolve(&value, false, || (7, usize::MAX)), 7);
    assert_eq!(cache.entries.len(), MAX_KEYS);
}

fn scene(count: usize, special: bool) -> Document {
    let mut d = Document::new(5760, 3240, Depth::Sixteen).unwrap();
    d.layers.clear();
    for idx in 1..=count {
        let mut l = Layer::empty(idx as u64, format!("层 {idx}"));
        let mut data = serde_json::json!({
            "visible": true, "unknown": {"id":idx,"notes":"x".repeat(320)},
            "opacity":1.0, "maskFeather": if idx % 5 == 0 { 1.25 } else { 0.0 },
            "vector":null,"gradient":null,"smart":false,"filterBase":null
        });
        if special {
            l.mask = Some(Tiles::default());
            if idx % 17 == 0 {
                data["adjustment"] = serde_json::json!({"id":"invert","values":[]});
            }
        }
        l.metadata.insert(effect::OLD_ROW.into(), data.to_string().into());
        if special && idx % 23 == 0 {
            let mut style = mousedraw_style::Style::default();
            style.add(mousedraw_style::Kind::ColorOverlay).unwrap();
            style::write(&mut l, &style).unwrap();
        }
        d.layers.push(l);
    }
    d.validate().unwrap();
    d
}

fn queries(d: &Document) -> (u32, bool, usize, usize, usize) {
    let (reach, full) = d.style_reach();
    let styled = d.layers.iter().filter(|l| style::active(l)).count();
    let adjusted = d.layers.iter().filter(|l| effect::compiled(l).is_some()).count();
    let soft = d.layers.iter().filter(|l| l.mask_halo() > 0).count();
    (reach, full, styled, adjusted, soft)
}

fn baseline(enabled: bool) {
    effect::reference_cache(enabled);
    feather::reference_cache(enabled);
    style::reference_cache(enabled);
}

#[test]
fn metadata_swaps_and_undo_restore_mask_style_and_adjustment_independently() {
    let mut d = scene(MAX_LAYERS, true);
    let original = queries(&d);
    assert_eq!((original.2, original.3, original.4), (22, 30, 102));
    let edit = &mut d.layers[16];
    let saved = edit.metadata.clone();
    assert!(effect::compiled(edit).is_some());
    edit.metadata.insert(effect::OLD_ROW.into(), r#"{"maskFeather":2}"#.into());
    assert!(effect::compiled(edit).is_none());
    assert_eq!(edit.mask_halo(), 8);
    edit.metadata = saved;
    assert_eq!(queries(&d), original);
    for reference in [true, false] {
        baseline(reference);
        assert_eq!(queries(&d), original);
        assert_eq!(queries(&d), original);
    }
}

#[test]
#[ignore = "release-only hosted CPU comparison"]
fn synthetic_descriptors() {
    for n in [24, 120, MAX_LAYERS] {
        for special in [false, true] {
            let d = scene(n, special);
            let expected = queries(&d);
            let mut samples = [Vec::new(), Vec::new()];
            for block in 0..10 {
                for reference in [block % 2 == 0, block % 2 != 0] {
                    baseline(reference);
                    assert_eq!(queries(&d), expected);
                    for _ in 0..12 {
                        let start = Instant::now();
                        let value = std::hint::black_box(queries(std::hint::black_box(&d)));
                        let elapsed = start.elapsed().as_nanos();
                        assert_eq!(value, expected);
                        samples[usize::from(!reference)].push(elapsed);
                    }
                }
            }
            baseline(false);
            for v in &mut samples { v.sort_unstable(); }
            let [before, after] = samples;
            println!(
                "measurement descriptors layers={n} special={special} pairs=120 old_p50_ns={} old_p95_ns={} new_p50_ns={} new_p95_ns={}",
                before[59], before[113], after[59], after[113]
            );
        }
    }
}
