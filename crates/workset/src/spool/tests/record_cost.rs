//! One count per fresh process. Keep one A16 source and the lookup oracle
//! alive across every memory sample. No full restored plane is allocated.
#![cfg(target_os = "linux")]

use super::*;
use std::{hint::black_box, io::Read, mem::size_of, time::Instant};

// Read the kernel's KiB counters without allocating while sampling.
fn memory() -> [usize; 4] {
    let mut file = File::open("/proc/self/status").unwrap();
    let mut buf = [0; 8192];
    let mut n = 0;
    while n < buf.len() {
        let count = file.read(&mut buf[n..]).unwrap();
        if count == 0 { break; }
        n += count;
    }
    let status = std::str::from_utf8(&buf[..n]).unwrap();
    ["VmSize:", "VmRSS:", "VmPeak:", "VmHWM:"].map(|field| {
        status.lines().find_map(|s| s.strip_prefix(field)).unwrap()
            .split_ascii_whitespace().next().unwrap().parse().unwrap()
    })
}

fn coord(i: usize) -> Coord { [(i % 128) as u32, (i / 128) as u32] }

#[test]
#[ignore = "run once per MD_RECORD_COUNT in an isolated Linux process"]
fn segment_records() {
    const QUERIES: usize = 65_536;
    let n = std::env::var("MD_RECORD_COUNT").unwrap().parse::<usize>().unwrap();
    assert!(matches!(n, 1 | 4 | 32 | 160 | 3060 | 12000));
    let raw = n * PIXELS * 2;
    let disk = (n * (HEADER + 2)) as u64;
    let root = tempdir().unwrap();
    let ctx = Context::standalone();
    let spool = Spool::new(root.path(), disk).unwrap();
    let mut source = vec![1u16; PIXELS];
    let mut reader = Codec::new();
    // Prime the verifier's fixed input, payload and decoded buffers before
    // the baseline. This does not create a segment or warm the writer.
    let first = reader.mask(&source).unwrap();
    let header = reader.compress(first, true).unwrap();
    let mut wire = [0; HEADER + 2];
    wire[..HEADER].copy_from_slice(&header.wire());
    wire[HEADER..].copy_from_slice(reader.payload(header));
    reader.read(&mut &wire[..], header).unwrap();
    reader.decode(header).unwrap();
    assert!(reader.same());
    let mut expected = vec![(first, usize::MAX); n];
    let _ = black_box(&mut expected);
    assert_eq!(spool.used_bytes(), 0);
    let [base_vm, base_rss, ..] = memory();

    let start = Instant::now();
    let mut writer = Writer::new(&spool.disk, &ctx, Weak::new(), &[]);
    writer.directory.selection.reserve_exact(n);
    for (i, entry) in expected.iter_mut().enumerate() {
        writer.step().unwrap();
        source.fill((i + 1) as u16);
        let key = writer.codec.mask(&source).unwrap();
        // An expired source costs nothing per entry. Run the real staging,
        // quota and directory paths, including checks for duplicate IDs.
        let block = writer.stage(key, Resident::Selection(Weak::new())).unwrap();
        writer.page(coord(i), &block, &[]).unwrap();
        *entry = (key, block.id());
        writer.directory.selection.push((coord(i), block));
    }
    let create = start.elapsed().as_nanos();
    let [staged_vm, staged_rss, ..] = memory();

    let start = Instant::now();
    let archive = writer.finish().unwrap();
    let finish = start.elapsed().as_nanos();
    let [held_vm, held_rss, ..] = memory();
    assert_eq!(archive.plane_count(), 0);
    assert_eq!(archive.page_count(), n);
    assert_eq!(archive.raw_bytes(), raw);
    assert_eq!(archive.disk_bytes(), disk);
    assert_eq!(spool.used_bytes(), disk);
    assert_eq!(archive.0.selection.len(), n);

    // 137 is coprime to each supported count. Vary the traversal order
    // without storing another permutation or emitting process addresses.
    let start = Instant::now();
    for step in 0..QUERIES {
        let (key, id) = expected[(step * 137) % n];
        let found = spool.disk.find(black_box(key)).unwrap();
        assert!(black_box(found.id()) == id, "lookup changed a block identity");
    }
    let lookup = start.elapsed().as_nanos();

    let mut check = crc32fast::Hasher::new();
    let start = Instant::now();
    for (i, (pos, block)) in archive.0.selection.iter().enumerate() {
        assert_eq!(*pos, coord(i));
        let (key, id) = expected[i];
        assert!(block.id() == id, "archive changed a block identity");
        let value = (i + 1) as u16;
        source.fill(value);
        assert_eq!(reader.mask(&source).unwrap(), key);
        block.load(&mut reader).unwrap();
        assert!(reader.same(), "different decoded selection at index {i}");
        // Each decoded page has just one distinct word. Include it only
        // after the complete 32 KiB comparison has succeeded.
        check.update(&value.to_le_bytes());
    }
    let verify = start.elapsed().as_nanos();
    let digest = check.finalize();
    expected.sort_unstable_by_key(|entry| entry.1);
    assert!(expected.windows(2).all(|a| a[0].1 != a[1].1), "aliased distinct inputs");

    // All entries fit in one physical file. The directory may disappear
    // before the last reader. The index must not keep the file alive.
    let keeper = spool.disk.find(expected[n / 2].0).unwrap();
    let start = Instant::now();
    drop(archive);
    let release = start.elapsed().as_nanos();
    assert_eq!(spool.used_bytes(), disk);
    for &(key, id) in &expected {
        assert!(spool.disk.find(key).unwrap().id() == id, "lost a live sibling");
    }
    let start = Instant::now();
    drop(keeper);
    let retire = start.elapsed().as_nanos();
    assert_eq!(spool.used_bytes(), 0);
    let [retired_vm, retired_rss, ..] = memory();
    assert!(expected.iter().all(|(key, _)| spool.disk.find(*key).is_none()));
    let start = Instant::now();
    spool.collect();
    let collect = start.elapsed().as_nanos();
    assert_eq!(spool.used_bytes(), 0);
    let [final_vm, final_rss, peak_vm, peak_rss] = memory();
    let _ = black_box((&source, &reader, &expected));
    println!(
        "spool_record_cost n={n} raw_bytes={raw} disk_bytes={disk} stored_bytes={} entry_bytes={} \
         queries={QUERIES} identities={n} check={digest} create_ns={create} finish_ns={finish} \
         lookup_ns={lookup} verify_ns={verify} release_ns={release} retire_ns={retire} collect_ns={collect} \
         base_vm_kib={base_vm} base_rss_kib={base_rss} staged_vm_kib={staged_vm} staged_rss_kib={staged_rss} \
         held_vm_kib={held_vm} held_rss_kib={held_rss} retired_vm_kib={retired_vm} retired_rss_kib={retired_rss} \
         final_vm_kib={final_vm} final_rss_kib={final_rss} peak_vm_kib={peak_vm} peak_rss_kib={peak_rss}",
        size_of::<Stored>(), size_of::<(Coord, Stored)>(),
    );
}
