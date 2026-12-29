//! Synthetic tables only. No Chromium profile or browser executable needed.
use super::*;

const INDEX: &str = "IndexedDB/mousedraw_local_0.indexeddb.leveldb";
const LOCAL: &str = "Local Storage/leveldb";
const WRAP: &str = "application/vnd.blink-idb-value-wrapper";

type Row = (Vec<u8>, Option<Vec<u8>>);
type Files = Vec<(String, Vec<u8>)>;

fn var(mut n: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    while n > 127 {
        bytes.push((n as u8) | 128);
        n >>= 7;
    }
    bytes.push(n as u8);
    bytes
}

fn span(data: &[u8]) -> Vec<u8> {
    [var(data.len()), data.to_vec()].concat()
}

fn be(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

fn string(text: &str) -> Vec<u8> {
    let bytes = be(text);
    [var(bytes.len() / 2), bytes].concat()
}

fn put(key: &[u8], data: &[u8]) -> Row {
    (key.to_vec(), Some(data.to_vec()))
}

fn database(origin: &str, db: &str, id: u8) -> Row {
    put(
        &[vec![0, 0, 0, 0, 201], string(origin), string(db)].concat(),
        &[id],
    )
}

fn store(db: u8, id: u8, name: &str) -> Row {
    put(&[0, db, 0, 0, 50, id, 0], &be(name))
}

fn metadata() -> Vec<Row> {
    vec![
        database("mousedraw_local_0@1", "MouseDraw", 7),
        store(7, 14, "brushes"),
    ]
}

fn key(db: u8, store: u8, kind: u8, id: &str) -> Vec<u8> {
    [vec![0, db, store, kind, 1], string(id)].concat()
}

fn field(s: &str) -> Vec<u8> {
    if s.is_ascii() {
        [vec![b'"'], span(s.as_bytes())].concat()
    } else {
        let bytes: Vec<u8> = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
        [vec![0, b'c'], span(&bytes)].concat()
    }
}

fn body(root: &[u8]) -> Vec<u8> {
    [
        vec![255, 21, 254],
        vec![0; 12],
        vec![255, 15],
        root.to_vec(),
    ]
    .concat()
}

fn object(id: &str, name: &str) -> Vec<u8> {
    body(
        &[
            vec![b'o'],
            field("id"),
            field(id),
            field("tip"),
            field("round"),
            field("name"),
            field(name),
            field("size"),
            vec![b'I', 72, b'{', 4],
        ]
        .concat(),
    )
}

fn typed(id: &str, name: &str) -> Vec<u8> {
    [var(258), object(id, name)].concat()
}

fn checksum(data: &[u8]) -> Vec<u8> {
    crc32c::crc32c(data)
        .rotate_right(15)
        .wrapping_add(0xa282_ead8)
        .to_le_bytes()
        .to_vec()
}

fn physical(tag: u8, raw: &[u8]) -> Vec<u8> {
    let body = [vec![tag], raw.to_vec()].concat();
    [
        checksum(&body),
        (raw.len() as u16).to_le_bytes().to_vec(),
        body,
    ]
    .concat()
}

fn journal(entries: Vec<Row>) -> Vec<u8> {
    let mut body = 90_u64.to_le_bytes().to_vec();
    body.extend((entries.len() as u32).to_le_bytes());
    for (key, value) in entries {
        body.push(u8::from(value.is_some()));
        body.extend(span(&key));
        if let Some(bytes) = value {
            body.extend(span(&bytes));
        }
    }
    assert!(body.len() <= 32761);
    physical(1, &body)
}

fn profile(root: &str, entries: Vec<Row>, table: Option<Vec<u8>>) -> Files {
    let mut manifest = vec![1];
    manifest.extend(span(if root == INDEX {
        b"idb_cmp1"
    } else {
        b"leveldb.BytewiseComparator"
    }));
    manifest.extend([2, 8, 3, 21, 4, 89]);
    let mut files = vec![
        (format!("{root}/CURRENT"), b"MANIFEST-000007\n".to_vec()),
        (format!("{root}/000008.log"), journal(entries)),
    ];
    if let Some(data) = table {
        manifest.extend([7, 0, 12]);
        manifest.extend(var(data.len()));
        manifest.extend(span(b"a"));
        manifest.extend(span(b"z"));
        files.push((format!("{root}/000012.ldb"), data));
    }
    files.push((format!("{root}/MANIFEST-000007"), physical(1, &manifest)));
    files
}

fn archive(files: &Files) -> Vec<u8> {
    let items: Vec<_> = files
        .iter()
        .map(|(name, data)| (name.as_str(), data.as_slice()))
        .collect();
    zip(&items)
}

fn local(key: &str, json: &str) -> Row {
    let key = format!("_mousedraw://local\0\u{1}{key}");
    let value: Vec<u8> = json.encode_utf16().flat_map(u16::to_le_bytes).collect();
    put(key.as_bytes(), &[vec![0], value].concat())
}

fn block(entries: Vec<(Vec<u8>, Vec<u8>)>, compressed: bool) -> Vec<u8> {
    let mut data = Vec::new();
    let mut previous = Vec::new();
    for (key, value) in entries {
        let shared = key
            .iter()
            .zip(&previous)
            .take_while(|(x, y)| x == y)
            .count();
        data.extend(var(shared));
        data.extend(var(key.len() - shared));
        data.extend(var(value.len()));
        data.extend(&key[shared..]);
        data.extend(value);
        previous = key;
    }
    data.extend([0, 0, 0, 0, 1, 0, 0, 0]);
    if compressed {
        data = snap::raw::Encoder::new().compress_vec(&data).unwrap();
    }
    data.push(u8::from(compressed));
    data.extend(checksum(&data));
    data
}

fn table() -> Vec<u8> {
    let internal = |kind, id| {
        [
            key(7, 14, kind, id),
            ((70_u64 << 8) | 1).to_le_bytes().to_vec(),
        ]
        .concat()
    };
    let mut bytes = block(
        vec![
            (internal(1, "a"), typed("a", "Old")),
            (internal(1, "b"), typed("b", "Removed")),
            (internal(2, "a"), vec![2, 1]),
            (internal(2, "b"), vec![2, 1]),
        ],
        true,
    );
    let offset = bytes.len();
    let handle = [vec![0], var(offset - 5)].concat();
    let index = block(vec![(internal(2, "b"), handle)], false);
    let mut footer = [vec![0, 0], var(offset), var(index.len() - 5)].concat();
    footer.resize(40, 0);
    footer.extend(0xdb47_7524_8b80_fb57_u64.to_le_bytes());
    bytes.extend(index);
    bytes.extend(footer);
    bytes
}

#[test]
fn honors_manifest_revisions_and_tombstones_and_filters_foreign_or_private_keys() {
    let mut rows = metadata();
    rows.extend([
        put(&key(7, 14, 1, "a"), &typed("a", "合成更新")),
        (key(7, 14, 1, "b"), None),
        store(7, 9, "recovery"),
        put(&key(7, 9, 1, "ignored"), &typed("ignored", "Outside")),
        put(&key(7, 9, 2, "ignored"), &[2, 1]),
        database("other_origin_0@1", "MouseDraw", 2),
        store(2, 14, "brushes"),
        put(&key(2, 14, 1, "wrong"), &typed("wrong", "Unrelated")),
        put(&key(2, 14, 2, "wrong"), &[2, 1]),
        database("mousedraw_local_0@1", "MouseDraw-ToolTips", 11),
        store(11, 1, "slots"),
        put(&key(11, 1, 1, "unrelated"), &[0xff]),
        put(&key(11, 1, 2, "unrelated"), &[0xff]),
    ]);
    let mut files = profile(INDEX, rows, Some(table()));
    files.push((format!("{INDEX}/000004.ldb"), vec![0; 27]));
    files.push((
        format!("{INDEX}/000002.log"),
        journal(vec![put(&key(7, 14, 1, "b"), &typed("b", "Stale"))]),
    ));
    files.extend(profile(
        LOCAL,
        vec![
            local("md:favoriteBrushes", "[\"a\"]"),
            local("md:recentBrushes.brush", "[\"a\",\"a\"]"),
            local("md:favoriteBrushes.extra", "{"),
            local("md:account", "{"),
            put(b"_https://invalid.invalid\0\x01md:favoriteBrushes", &[9]),
        ],
        None,
    ));
    let out = backup(&archive(&files)).unwrap();
    assert_eq!(out.presets.len(), 1);
    assert_eq!(out.presets[0].name, "合成更新");
    assert_eq!(out.presets[0].brush.size, 36.0);
    assert_eq!(out.favorites, [0]);
    assert_eq!(out.recent[0], [0]);
    assert!(out.warnings.is_empty());
}

#[test]
fn verifies_the_wrapping_blob_type_size_and_identity_before_decoding_snappy() {
    let mut compressed = vec![255, 17, 2];
    compressed.extend(
        snap::raw::Encoder::new()
            .compress_vec(&object("a", "Wrapped"))
            .unwrap(),
    );
    let payload = [var(258), vec![255, 17, 1], var(compressed.len()), vec![0]].concat();
    let fixture = |mime: &str, length: usize, idx: usize| {
        let mut rows = metadata();
        let descriptor = [vec![0], var(idx), string(mime), var(length)].concat();
        rows.extend([
            put(&key(7, 14, 1, "a"), &payload),
            put(&key(7, 14, 2, "a"), &[2, 1]),
            put(&key(7, 14, 3, "a"), &descriptor),
        ]);
        let mut files = profile(INDEX, rows, None);
        files.push((
            "IndexedDB/mousedraw_local_0.indexeddb.blob/7/02/23b".into(),
            compressed.clone(),
        ));
        archive(&files)
    };
    let n = compressed.len();
    assert_eq!(
        backup(&fixture(WRAP, n, 0x23b)).unwrap().presets[0].name,
        "Wrapped"
    );
    assert!(backup(&fixture("image/png", n, 0x23b)).is_err());
    assert!(backup(&fixture(WRAP, n + 1, 0x23b)).is_err());
    assert!(backup(&fixture(WRAP, n, 0x23c)).is_err());
}

#[test]
fn corrupt_or_incomplete_electron_records_never_revive_a_removed_brush() {
    let mut rows = metadata();
    rows.extend([
        put(&key(7, 14, 1, "a"), &typed("a", "Example")),
        put(&key(7, 14, 2, "a"), &[2, 1]),
    ]);
    let mut data = profile(INDEX, rows.clone(), None);
    data[1].1[0] ^= 1;
    assert!(backup(&archive(&data)).is_err());
    let mut data = profile(INDEX, rows.clone(), None);
    data[0].1 = b"../MANIFEST-000007\n".to_vec();
    assert!(backup(&archive(&data)).is_err());
    let mut damaged = table();
    damaged[3] ^= 1;
    assert!(backup(&archive(&profile(INDEX, rows.clone(), Some(damaged)))).is_err());
    rows.push(put(&key(7, 14, 2, "a"), &[2, 2]));
    assert!(backup(&archive(&profile(INDEX, rows.clone(), None))).is_err());
    rows.push((key(7, 14, 1, "a"), None));
    assert!(backup(&archive(&profile(INDEX, rows, None))).is_err());
}

#[test]
fn structured_clone_accepts_shared_graphs_but_not_cycles_payloads_or_oversized_arrays() {
    let read = |input: &[u8]| v8::value(&body(input), &mut Budget::default());
    let value = read(b"o\"\x011A\x03T_U\x03$\x00\x03\"\x012^\x01{\x02").unwrap();
    assert_eq!(value["1"], json!([true, null, 3]));
    assert_eq!(value["1"], value["2"]);
    assert!(read(b"o\"\x011^\x00{\x01").is_err());
    assert!(read(b"o\"\x011A\xff\xff\x01").is_err());
    assert!(read(b"o\"\x011\\\x01{\x01").is_err());
    assert!(read(b"o\"\x011U\x01{\x01bad").is_err());
}
