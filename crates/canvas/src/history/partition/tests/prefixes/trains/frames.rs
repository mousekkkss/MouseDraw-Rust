//! Three retained frames and the actual release. Read each image both
//! immediately and again after every write. Timings exclude validation.
use super::*;

// Exercise the same row API as compositing. No retained expanded buffers.
fn scan_region(plane: &Tiles, width: u32, height: u32) -> u64 {
    let mut row = [[0; 4]; 128];
    let mut h = DefaultHasher::new();
    for y in 0..height {
        for x in (0..width).step_by(128) {
            let colors = plane.scan_row(x, y, width, &mut row);
            assert_eq!(colors.len(), 128);
            colors.hash(&mut h);
        }
    }
    h.finish()
}

// Simulate the actual GPU upload rectangle and repeated small dirty
// windows. No adapter, command submission, fence or scanout is involved.
fn gather(frame: &Tiles, phase: &str, staging: &mut Vec<[u16; 4]>) -> u64 {
    let mut h = DefaultHasher::new();
    let mut times = Vec::with_capacity(frame.len());
    let mut total = 0;
    for (key, tile) in frame.iter() {
        let start = Instant::now();
        let rectangle = tile.rectangle(0..128, 0..128, staging);
        std::hint::black_box(rectangle);
        let ns = start.elapsed().as_nanos();
        total += ns;
        times.push(ns);
        key.hash(&mut h);
        rectangle.hash(&mut h);
    }
    let strips = Instant::now();
    for (_, tile) in frame.iter() {
        for y in [0, 53, 117] {
            let patch = tile.rectangle(17..113, y..y + 11, staging);
            patch.hash(&mut h);
        }
    }
    let strip_us = strips.elapsed().as_micros();
    let picks = Instant::now();
    for (_, tile) in frame.iter() {
        for i in 0..31 {
            tile.pixel(i * 449 % (128 * 128)).hash(&mut h);
        }
    }
    let pick_us = picks.elapsed().as_micros();
    times.sort_unstable();
    let n = times.len();
    let percentile = |pct: usize| times[(n * pct).div_ceil(100) - 1];
    println!("opening_read {phase} {n} {total} {} {} {} {strip_us} {pick_us}",
        percentile(50), percentile(95), percentile(99));
    h.finish()
}

#[test]
#[ignore = "measure shared live pigment and its actual projection"]
fn live_footprint() {
    let args = std::env::var("MD_TWO_TIPS").unwrap();
    let mut items = args.split_whitespace();
    let depth = match items.next().unwrap() {
        "8" => Depth::Eight,
        "16" => Depth::Sixteen,
        _ => unreachable!(),
    };
    let size = items.next().unwrap().parse::<u32>().unwrap();
    let mode = items.next().unwrap();
    let opening = std::env::var_os("MD_OPENING_READ").is_some();
    let wide = std::env::var_os("MD_TEST_WIDE_BUDGET").is_some();
    let (width, height) = if wide { (4096, 4096) } else { (1792, 1391) };
    let scan = |plane: &Tiles| scan_region(plane, width, height);
    let mut doc = Document::new(width, height, depth).unwrap();
    for y in (8..height).step_by(69) {
        for x in (0..width).step_by(128) {
            let v = ((x + 39 * y) % 256) as u16 * 257;
            doc.active_mut().pixels.row_mut(x, y, width).fill([v, !v, 257, v]);
        }
    }
    let before = scan(doc.current_plane());
    let mut ed = Editor::new(doc);
    let mut spec = specimen(size, "rgb");
    let b = &mut spec.brush;
    b.stabilization = 0.;
    b.angle = 0.43;
    b.ratio = 0.82;
    b.spacing = 0.085;
    b.minimum_size = 0.41;
    if mode != "plain" {
        b.texture = Texture::new(67, 59, (0..67 * 59)
            .map(|i| (i as u16).wrapping_mul(35023)).collect());
        b.texture_strength = 0.81;
        b.texture_angle = 0.39;
        b.texture_scale = 1.31;
        b.paper = Some(mousedraw_ink::Paper { depth: 0.71, stretch: 1.25 });
        assert!(b.dynamic_ceiling());
    }
    assert!(ed.begin(spec));
    ed.pack_large_on_release();
    if opening { ed.enable_opening_replay(); }
    if wide { ed.enable_budgeted_opening(); }
    let window = wide && std::env::var_os("MD_TEST_OPENING_WINDOW").is_some();
    if window { ed.enable_opening_window(); }
    let point = |i: usize| {
        let press = match mode {
            "plain" | "fixed" | "tap" | "gap" => 0.74,
            "rise" => 0.6 + i as f32 * 0.028,
            "return" => 0.94 - i as f32 * 0.025,
            _ => unreachable!(),
        };
        let x = if i < 7 { i } else { 12 - i };
        let (cx, cy) = if wide { (1466.8, 1836.6) } else { (466.8, 536.6) };
        InkPoint::new(cx + x as f32 * 134., cy + i as f32 * 21.7,
            press, i as u64 * 4167)
    };
    let mut path: [InkPoint; 13] = std::array::from_fn(point);
    if mode == "gap" {
        path[0].x = 8.;
        path[0].y = 16.;
        for p in &mut path[1..] { p.x += 310.; p.y += 290.; }
    }
    let mut up = point(12);
    up.x -= 54.;
    up.time_us += 4167;
    up.pressure = 0.;
    let mut dabs = Vec::new();
    let mut staging = Vec::with_capacity(128 * 128);
    let mut original = None;
    if mode == "tap" {
        let down = Instant::now();
        assert!(ed.try_push_batch_into(&path[..1], &mut dabs));
        let prefix = down.elapsed().as_micros();
        let first = ed.doc().current_plane().clone();
        let cold = gather(&first, "live", &mut staging);
        let mut lift = path[0];
        lift.pressure = 0.;
        lift.time_us = 4167;
        dabs.clear();
        let start = Instant::now();
        let changed = ed.try_end_batch_at(&[], lift, &mut dabs).unwrap_or_else(|| ed.end_at(lift));
        let end = start.elapsed().as_micros();
        assert!(changed);
        let result = ed.doc().current_plane().clone();
        let after = scan(&result);
        assert_eq!(cold, gather(&first, "held", &mut staging));
        assert_ne!(before, after);
        assert!(ed.undo());
        assert_eq!(scan(ed.doc().current_plane()), before);
        assert!(ed.redo());
        assert_eq!(scan(ed.doc().current_plane()), after);
        let mut h = DefaultHasher::new();
        (cold, after).hash(&mut h);
        println!("double_train {} {prefix} 0 0 {end} {}", h.finish(), bytes(&[first, result]));
        return;
    }
    let series = std::env::var_os("MD_TEST_ROW_READ").is_some();
    let mut moving = [0; 2];
    let mut frames = Vec::with_capacity(4);
    let mut hashes = [0u64; 4];
    let mut times = [0u128; 4];
    let mut reads = [0u128; 4];
    for (i, packet) in [&path[..1], &path[1..6], &path[6..11], &path[11..]].into_iter().enumerate() {
        dabs.clear();
        let start = Instant::now();
        if i < 3 {
            assert!(ed.try_push_batch_into(packet, &mut dabs));
        } else {
            assert_eq!(ed.try_end_batch_at(packet, up, &mut dabs), Some(true));
        }
        times[i] = start.elapsed().as_micros();
        let frame = ed.doc().current_plane().clone();
        let read = Instant::now();
        hashes[i] = scan(&frame);
        reads[i] = read.elapsed().as_micros();
        assert_ne!(hashes[i], if i == 0 { before } else { hashes[i-1] });
        if opening && i == 0 { original = Some(gather(&frame, "live", &mut staging)); }
        if series && (1..=2).contains(&i) {
            moving[i - 1] = gather(&frame, ["live1", "live2"][i - 1], &mut staging);
        }
        frames.push(frame);
    }
    let mut h = DefaultHasher::new();
    for (i, frame) in frames.iter().enumerate() {
        let start = Instant::now();
        let current = scan(frame);
        let delayed = start.elapsed().as_micros();
        assert_eq!(hashes[i], current);
        if series && (1..=2).contains(&i) {
            let old = gather(frame, ["held1", "held2"][i - 1], &mut staging);
            assert_eq!(moving[i - 1], old);
            old.hash(&mut h);
        }
        current.hash(&mut h);
        println!("projection {i} {} {delayed}", reads[i]);
    }
    if let Some(cold) = original {
        assert_eq!(cold, gather(&frames[0], "held", &mut staging));
        cold.hash(&mut h);
    }
    assert!(ed.undo());
    assert_eq!(scan(ed.doc().current_plane()), before);
    assert!(ed.redo());
    assert_eq!(scan(ed.doc().current_plane()), hashes[3]);
    let [a,b,c,d] = times;
    println!("double_train {} {a} {b} {c} {d} {}", h.finish(), bytes(&frames));
}
