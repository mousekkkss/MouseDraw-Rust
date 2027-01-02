//! One active plane and a real worker-to-owner handoff. Use a fresh,
//! unrestricted process for each mode. The independent word oracle runs
//! only after the last high-water reading and requires a second canvas.
use super::*;

fn openings(plane: &Tiles) -> [usize; 2] {
    let mut leases = Vec::with_capacity(16);
    let mut live = 0;
    let mut expired = 0;
    for (_, tile) in plane.iter() {
        tile.lease_opening(&mut leases, 16);
        live += leases.len();
        leases.clear();
        expired += usize::from(tile.expired_opening());
    }
    [live, expired]
}

fn footprint() -> [Option<u64>; 4] {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    ["VmSize:", "VmRSS:", "VmPeak:", "VmHWM:"].map(|key| {
        status.lines().find_map(|s| s.strip_prefix(key)?.split_whitespace().next()?.parse().ok())
    })
}

#[test]
#[ignore = "one isolated 8-bit Standard worker and a delayed display per process"]
fn rgb8_standard_profile() {
    let mode = std::env::var("MD_STANDARD8").unwrap_or_else(|_| "shared".into());
    let doc = base([8192; 2]);
    let points = samples(doc.dimensions());
    let spec = specimen8();
    let mut owner = Editor::new(doc.clone());
    owner.take_change();
    assert!(owner.begin(spec.clone()));
    let mut worker = Editor::new(owner.raster_source());
    worker.take_change();
    begin(&mut worker, spec.clone(), &mode);
    worker.publish_raster_only();

    let mut dabs = Vec::new();
    let mut scratch = Vec::with_capacity(PIXELS);
    let mut held = Vec::with_capacity(3);
    let mut writes = [0; 3];
    let mut reads = [0; 3];
    let mut delayed = [0; 3];
    let mut at_display = [[0; 2]; 3];
    let mut after_lift = [[0; 2]; 3];
    let mut cost = [0; 3];
    let mut digest = [0; 3];
    let mut counts = [0; 3];
    let mut usage = vec![footprint()];
    #[cfg(feature = "heap-trace")]
    let mut blocks = Vec::with_capacity(2);
    #[cfg(not(feature = "heap-trace"))]
    let blocks = Vec::<[usize; 5]>::new();
    for (i, packet) in [&points[..1], &points[1..2], &points[2..32]].into_iter().enumerate() {
        dabs.clear();
        let start = Instant::now();
        let done = if i == 2 {
            let result = worker.try_end_batch_at(packet, points[32], &mut dabs);
            assert_eq!(result, Some(true));
            result
        } else {
            push(&mut worker, packet, &mut dabs);
            None
        };
        writes[i] = start.elapsed().as_nanos() as u64;
        counts[i] = dabs.len();
        assert!(!worker.stroke_refused());
        #[cfg(feature = "heap-trace")]
        if i < 2 { blocks.push(worker.live_blocks()); }
        let frame = worker.doc().current_plane().clone();
        owner.raster_update(frame.clone(), worker.take_change(), done);
        if i == 1 { assert!(frame.same(&held[0])); }
        at_display[i] = openings(&frame);
        (digest[i], reads[i]) = read(&frame, &mut scratch);
        held.push(frame);
        cost[i] = bytes(&held);
        usage.push(footprint());
    }
    assert_eq!(counts, [1, 0, 5]);
    assert_eq!(digest[0], digest[1]);
    assert_ne!(digest[1], digest[2]);
    drop(worker);
    for (i, frame) in held.iter().enumerate() {
        after_lift[i] = openings(frame);
        let (check, ns) = read(frame, &mut scratch);
        assert_eq!(check, digest[i]);
        delayed[i] = ns;
    }
    usage.push(footprint());
    history(&mut owner, doc.current_plane(), &held[2]);
    let old = retired(&held[..2], doc.current_plane(), &held[2]);
    assert!(!old.is_empty());
    let mut plain = oracle(&doc, spec);
    for (i, &point) in points[..32].iter().enumerate() {
        plain.push(point);
        if i < 2 { same(&held[i], plain.doc().current_plane()); }
    }
    assert!(plain.end_at(points[32]) && !plain.stroke_refused());
    rounded(plain.doc(), owner.doc().current_plane());
    let raw_hash = hash(plain.doc().current_plane());
    drop(held);
    assert!(old.iter().all(|w| w.upgrade().is_none()));
    println!("\nstandard8_frames {}", serde_json::json!({
        "mode": mode, "arch": std::env::consts::ARCH, "edge": 8192, "brush": 4096,
        "dabs": counts, "digest": digest.map(|v| format!("{v:016x}")),
        "raw_rgba16": format!("{raw_hash:016x}"),
        "write_ns": writes, "read_ns": reads, "held_ns": delayed,
        "retained_bytes": cost, "live_blocks": blocks,
        "opening_units": ["leased_blocks_32", "expired_tiles_128"],
        "at_display": at_display, "after_lift": after_lift,
        "memory_keys": ["VmSize", "VmRSS", "VmPeak", "VmHWM"],
        "memory_kib": usage,
    }));
}
