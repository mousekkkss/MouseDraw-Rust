use super::*;
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use mousedraw_canvas::{Depth, Document};
use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use tempfile::tempdir;

fn png(large: bool) -> Vec<u8> {
    let side = if large { 300 } else { 8 };
    let mut n = 11213u32;
    let data: Vec<u8> = (0..side * side * 4)
        .map(|_| {
            n ^= n << 13;
            n ^= n >> 17;
            n ^= n << 5;
            n as u8
        })
        .collect();
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(&data, side, side, ExtendedColorType::Rgba8)
        .unwrap();
    out
}
fn request(host: &mut Share, device: u64, action: Action) -> Result<Reply> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let bytes = Request { id, action }.encode()?;
    let answer = host.handle(device, &bytes, &Context::standalone())?;
    let decoded = Response::decode(&answer)?;
    assert_eq!(decoded.id, id);
    decoded.result
}
fn list(host: &mut Share, folder: &str) -> Vec<Entry> {
    let Reply::Listing { items, .. } = request(
        host,
        2,
        Action::List {
            folder: folder.into(),
            after: None,
        },
    )
    .unwrap() else {
        panic!()
    };
    items
}

#[test]
fn disabled_until_explicit_authorization_and_only_allowed_types() {
    let dir = tempdir().unwrap();
    let mut host = Share::default();
    let root = || Action::List {
        folder: String::new(),
        after: None,
    };
    assert!(!host.enabled());
    assert!(request(&mut host, 1, root()).is_err());
    for name in [
        "arbitrary.bin",
        "false.png",
        "unknown.mds",
        "settings.json",
        "data.prbr",
    ] {
        fs::write(dir.path().join(name), [0u8; 32]).unwrap();
    }
    let picture = png(false);
    fs::write(dir.path().join("allowed.png"), &picture).unwrap();
    fs::write(dir.path().join("data.prbr.png"), &picture).unwrap();
    let mut host = Share::authorize(dir.path()).unwrap();
    assert!(Share::authorize(dir.path()).is_err());
    let items = list(&mut host, "");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].name, "allowed.png");
    let path = items[0].path.clone();
    let version = items[0].version;
    let part = Action::Read {
        path,
        version,
        offset: 0,
    };
    let Reply::Chunk {
        hash: digest, data, ..
    } = request(&mut host, 8, part.clone()).unwrap()
    else {
        panic!()
    };
    assert_eq!(digest, hash(&picture));
    assert_eq!(data, picture);
    host.revoke();
    assert!(request(&mut host, 8, part).is_err());
}

#[test]
fn reject_nonportable_paths_and_unknown_actions() {
    for name in [
        "..",
        "a/../b",
        "/root",
        "a//b",
        "a\\b",
        "C:/root",
        "CON",
        "aux.txt",
        "LPT1.jpg",
        "windows. ",
        "hello.dat:payload",
        "foo~1",
        "NUL.mds",
        "./x",
        "x/.data",
        "brushes/ghost.png",
        "a/.mousedraw-exchange/session",
    ] {
        assert!(names::folder(name).is_err(), "{name}");
    }
    let request = Request {
        id: 7,
        action: Action::Folder {
            folder: "".into(),
            name: "valid".into(),
        },
    };
    let mut payload = request.encode().unwrap();
    payload.push(1);
    assert!(Request::decode(&payload).is_err());
    assert!(Request::decode(&vec![255; MAX_FRAME + 1]).is_err());
    assert!(Response::decode(&payload).is_err());
}

#[test]
fn files_are_never_overwritten_and_recycle_is_reversible_after_restart() {
    let dir = tempdir().unwrap();
    let mut host = Share::authorize(dir.path()).unwrap();
    let bytes = png(false);
    fs::write(dir.path().join("a.png"), &bytes).unwrap();
    fs::write(dir.path().join("taken.png"), &bytes).unwrap();
    let first = list(&mut host, "").remove(0);
    let rename = |name: &str| Action::Rename {
        path: first.path.clone(),
        version: first.version,
        name: name.into(),
    };
    assert!(request(&mut host, 2, rename("taken.png")).is_err());
    assert!(request(&mut host, 2, rename("invalid.abr")).is_err());
    let Reply::Entry(renamed) = request(&mut host, 2, rename("paint.png")).unwrap() else {
        panic!()
    };
    let trash = Action::Trash {
        path: renamed.path.clone(),
        version: renamed.version,
    };
    let Reply::Trashed(item) = request(&mut host, 3, trash).unwrap() else {
        panic!()
    };
    assert!(!dir.path().join("paint.png").exists());
    drop(host);
    let mut host = Share::authorize(dir.path()).unwrap();
    let Reply::Trash { items, .. } =
        request(&mut host, 2, Action::TrashList { after: None }).unwrap()
    else {
        panic!()
    };
    assert_eq!(items, vec![item.clone()]);
    let restore = Action::Restore {
        token: item.token.clone(),
    };
    request(&mut host, 2, restore.clone()).unwrap();
    assert!(request(&mut host, 2, restore).is_err());
    assert_eq!(fs::read(dir.path().join("paint.png")).unwrap(), bytes);
    let fresh = list(&mut host, "").remove(0);
    fs::write(dir.path().join("paint.png"), b"external revision").unwrap();
    assert!(
        request(
            &mut host,
            2,
            Action::Trash {
                path: fresh.path,
                version: fresh.version
            }
        )
        .is_err()
    );
}

#[test]
fn resumable_upload_binds_owner_and_rejects_bad_or_out_of_order_chunks() {
    let dir = tempdir().unwrap();
    let mut host = Share::authorize(dir.path()).unwrap();
    let bytes = png(true);
    assert!(bytes.len() > CHUNK && bytes.len() < 2 * CHUNK);
    let start = Action::Begin {
        folder: "".into(),
        name: "result.png".into(),
        hash: hash(&bytes),
        len: bytes.len() as u64,
    };
    let Reply::Progress {
        transfer,
        offset: 0,
    } = request(&mut host, 4, start.clone()).unwrap()
    else {
        panic!()
    };
    let upload = |offset: usize, slice: &[u8]| Action::Upload {
        transfer,
        offset: offset as u64,
        data: slice.to_vec(),
        hash: hash(slice),
    };
    let first = upload(0, &bytes[..CHUNK]);
    assert!(request(&mut host, 7, first.clone()).is_err());
    assert!(request(&mut host, 4, upload(CHUNK, &bytes[CHUNK..])).is_err());
    assert!(
        request(
            &mut host,
            4,
            Action::Upload {
                transfer,
                offset: 0,
                data: bytes[..8].to_vec(),
                hash: [7; 32],
            }
        )
        .is_err()
    );
    request(&mut host, 4, first.clone()).unwrap();
    request(&mut host, 4, first).unwrap();
    assert!(request(&mut host, 4, Action::Commit { transfer }).is_err());
    assert!(list(&mut host, "").is_empty());
    drop(host);
    let mut host = Share::authorize(dir.path()).unwrap();
    let state = request(&mut host, 4, start).unwrap();
    assert_eq!(
        state,
        Reply::Progress {
            transfer,
            offset: CHUNK as u64
        }
    );
    request(&mut host, 4, upload(CHUNK, &bytes[CHUNK..])).unwrap();
    let Reply::Entry(saved) = request(&mut host, 4, Action::Commit { transfer }).unwrap() else {
        panic!()
    };
    assert_eq!(fs::read(dir.path().join("result.png")).unwrap(), bytes);
    let check = Action::Check {
        path: saved.path,
        version: saved.version,
    };
    assert_eq!(
        request(&mut host, 4, check).unwrap(),
        Reply::Checked(hash(&bytes))
    );
}

#[test]
fn read_valid_project_but_never_release_embedded_brush_or_uncommitted_tail() {
    let dir = tempdir().unwrap();
    let mut host = Share::authorize(dir.path()).unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(10, 10, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(1, 1, 10)[0] = [40001, 513, 177, 65488];
    let mut bytes = mousedraw_mds::encode(&doc, 1, &ctx).unwrap();
    fs::write(dir.path().join("a.mds"), &bytes).unwrap();
    bytes.extend_from_slice(b"abandoned data");
    fs::write(dir.path().join("b.mds"), bytes).unwrap();
    doc.assets
        .insert("embedded.prbr".into(), Arc::from(png(false)));
    fs::write(
        dir.path().join("c.mds"),
        mousedraw_mds::encode(&doc, 2, &ctx).unwrap(),
    )
    .unwrap();
    let mut ok = Vec::new();
    for entry in list(&mut host, "") {
        let read = Action::Read {
            path: entry.path,
            version: entry.version,
            offset: 0,
        };
        if request(&mut host, 3, read).is_ok() {
            ok.push(entry.name);
        }
    }
    assert_eq!(ok, ["a.mds"]);
}

#[cfg(unix)]
#[test]
fn reject_symlinks_hardlinks_and_directory_moves_containing_disallowed_files() {
    use std::os::unix::fs::symlink;
    let dir = tempdir().unwrap();
    let outside = tempdir().unwrap();
    let foreign = outside.path().join("image.png");
    fs::write(&foreign, png(false)).unwrap();
    symlink(&foreign, dir.path().join("symlink.png")).unwrap();
    symlink(outside.path(), dir.path().join("folder")).unwrap();
    fs::hard_link(&foreign, dir.path().join("hard.png")).unwrap();
    let mut host = Share::authorize(dir.path()).unwrap();
    assert!(list(&mut host, "").is_empty());
    assert!(
        request(
            &mut host,
            1,
            Action::List {
                folder: "folder".into(),
                after: None
            }
        )
        .is_err()
    );
    fs::create_dir(dir.path().join("mixed")).unwrap();
    fs::write(dir.path().join("mixed/unrecognized.txt"), b"unrelated").unwrap();
    let item = list(&mut host, "").remove(0);
    assert!(
        request(
            &mut host,
            1,
            Action::Trash {
                path: item.path,
                version: item.version
            }
        )
        .is_err()
    );
    assert!(dir.path().join("mixed/unrecognized.txt").is_file());
}

use crate::client::Client;

fn flight(host: &mut Share, client: &mut Client) -> (Request, Response) {
    static NEXT: AtomicU64 = AtomicU64::new(10000);
    let ctx = Context::standalone();
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let req = client.next(id, &ctx).unwrap().unwrap();
    assert_eq!(client.waiting(), Some(req.id));
    assert_eq!(client.next(id + 1, &ctx).unwrap().unwrap(), req);
    let encoded = req.encode().unwrap();
    let reply = host.handle(8, &encoded, &ctx).unwrap();
    (req, Response::decode(&reply).unwrap())
}
fn advance(host: &mut Share, client: &mut Client) -> Action {
    let (req, reply) = flight(host, client);
    let ctx = Context::standalone();
    client.accept(reply.clone(), &ctx).unwrap();
    client.accept(reply, &ctx).unwrap();
    req.action
}

#[test]
fn upload_download_queue_resumes_after_restart_and_reconciles_lost_commit_ack() {
    let shared = tempdir().unwrap();
    let local = tempdir().unwrap();
    let mut host = Share::authorize(shared.path()).unwrap();
    let downloads = local.path().join("inbox");
    let mut client = Client::new(downloads.clone());
    let paths = vec![
        local.path().join("large.png"),
        local.path().join("small.png"),
    ];
    let large = png(true);
    let small = png(false);
    fs::write(&paths[0], &large).unwrap();
    fs::write(&paths[1], &small).unwrap();
    request(
        &mut host,
        1,
        Action::Folder {
            folder: String::new(),
            name: "art".into(),
        },
    )
    .unwrap();
    client.start_upload(paths.clone(), "art".into()).unwrap();
    advance(&mut host, &mut client);
    advance(&mut host, &mut client);
    assert_eq!(client.progress().offset, CHUNK as u64);
    client.cancel();
    assert!(!client.busy());
    client.start_upload(paths, "art".into()).unwrap();
    advance(&mut host, &mut client);
    assert_eq!(client.progress().offset, CHUNK as u64);
    advance(&mut host, &mut client);
    let (commit, response) = flight(&mut host, &mut client);
    assert!(matches!(commit.action, Action::Commit { .. }));
    assert!(response.result.is_ok());
    drop(host);
    let mut host = Share::authorize(shared.path()).unwrap();
    client.reconnect();
    assert!(matches!(
        advance(&mut host, &mut client),
        Action::List { .. }
    ));
    assert!(matches!(
        advance(&mut host, &mut client),
        Action::Check { .. }
    ));
    assert_eq!(client.progress().completed, 1);
    for _ in 0..3 {
        advance(&mut host, &mut client);
    }
    assert!(!client.busy());
    let entries = client.take_uploaded();
    assert_eq!(entries, list(&mut host, "art"));
    client.start_download(entries.clone()).unwrap();
    advance(&mut host, &mut client);
    assert_eq!(client.progress().offset, CHUNK as u64);
    assert!(!downloads.join("large.png").exists());
    drop(client);
    let mut client = Client::new(downloads.clone());
    client.start_download(entries.clone()).unwrap();
    let action = advance(&mut host, &mut client);
    assert!(matches!(action,Action::Read{offset,..} if offset==CHUNK as u64));
    for _ in 0..3 {
        advance(&mut host, &mut client);
    }
    assert_eq!(client.progress().completed, 2);
    assert!(!client.busy());
    assert_eq!(
        client.take_completed(),
        vec![downloads.join("large.png"), downloads.join("small.png")]
    );
    client.start_download(entries).unwrap();
    assert!(client.next(1, &Context::standalone()).is_err());
    assert_eq!(fs::read(downloads.join("large.png")).unwrap(), large);
    assert_eq!(fs::read(downloads.join("small.png")).unwrap(), small);
}

#[test]
fn client_rejects_path_injection_modified_source_and_corrupt_data_before_publish() {
    let shared = tempdir().unwrap();
    let local = tempdir().unwrap();
    let mut host = Share::authorize(shared.path()).unwrap();
    let ctx = Context::standalone();
    let mut client = Client::new(local.path().join("inbox"));
    let src = local.path().join("source.png");
    let bytes = png(false);
    fs::write(&src, &bytes).unwrap();
    client
        .start_upload(vec![src.clone()], String::new())
        .unwrap();
    advance(&mut host, &mut client);
    fs::write(&src, b"changed content").unwrap();
    assert!(client.next(2, &ctx).is_err());
    assert!(!client.busy());
    assert!(list(&mut host, "").is_empty());
    fs::write(shared.path().join("ok.png"), &bytes).unwrap();
    let entry = list(&mut host, "").remove(0);
    let mut forged = entry.clone();
    forged.name = "../leak.png".into();
    assert!(client.start_download(vec![forged]).is_err());
    for bad_chunk in [true, false] {
        client.start_download(vec![entry.clone()]).unwrap();
        if !bad_chunk {
            advance(&mut host, &mut client);
        }
        let (_, mut response) = flight(&mut host, &mut client);
        match response.result.as_mut().unwrap() {
            Reply::Chunk { data, .. } if bad_chunk => data[0] ^= 1,
            Reply::Checked(digest) if !bad_chunk => digest[0] ^= 1,
            _ => panic!(),
        }
        assert!(client.accept(response, &ctx).is_err());
        assert!(!client.busy());
        assert!(client.take_completed().is_empty());
        assert!(!local.path().join("inbox/ok.png").exists());
    }
    client.start_download(vec![entry]).unwrap();
    advance(&mut host, &mut client);
    let target = local.path().join("inbox/ok.png");
    fs::write(&target, b"someone else").unwrap();
    let (_, reply) = flight(&mut host, &mut client);
    assert!(client.accept(reply, &ctx).is_err());
    assert_eq!(fs::read(target).unwrap(), b"someone else");
}

#[test]
fn read_caps_cover_image_and_current_or_historical_project_without_rewriting_old_files() {
    let shared = tempdir().unwrap();
    let ctx = Context::standalone();
    let mut host = Share::authorize(shared.path()).unwrap();
    let legacy = shared.path().join("legacy.mds");
    let current = shared.path().join("current.mds");
    let mut doc = Document::new(32, 32, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(2, 2, 32)[0] = [13, 255, 65001, 65535];
    mousedraw_legacy::write(&legacy, &doc, &[], &ctx).unwrap();
    let one = mousedraw_mds::save(&current, &doc, None, 1, &ctx).unwrap();
    doc.active_mut().pixels.row_mut(2, 2, 32)[0] = [0, 13, 255, 65001];
    mousedraw_mds::checkpoint(&current, &doc, Some(&one.stamp), 2, &ctx).unwrap();
    let picture = shared.path().join("image.png");
    fs::write(&picture, png(true)).unwrap();
    let items = list(&mut host, "");
    assert_eq!(items.len(), 3);
    for entry in &items {
        let check = Action::Check {
            path: entry.path.clone(),
            version: entry.version,
        };
        let expected = Reply::Checked(hash(&fs::read(shared.path().join(&entry.name)).unwrap()));
        assert_eq!(request(&mut host, 8, check.clone()).unwrap(), expected);
        host.set_budget(1024);
        assert!(request(&mut host, 8, check.clone()).is_err());
        host.set_budget(32 << 20);
        assert_eq!(request(&mut host, 8, check).unwrap(), expected);
    }
    let local = tempdir().unwrap();
    let mut client = Client::new(local.path().to_owned());
    client.set_budget(1024);
    client.start_upload(vec![picture], String::new()).unwrap();
    assert!(client.next(52, &ctx).is_err());
    assert!(!client.busy());
    client.start_download(vec![items[0].clone()]).unwrap();
    for _ in 0..8 {
        let (_, response) = flight(&mut host, &mut client);
        if client.accept(response, &ctx).is_err() {
            break;
        }
    }
    assert!(!client.busy());
    assert!(!local.path().join(&items[0].name).exists());
    assert!(client.take_completed().is_empty());
    let mut padded = fs::read(current).unwrap();
    padded[4096 + 512] = 1;
    fs::write(shared.path().join("padding.mds"), padded).unwrap();
    let bad = list(&mut host, "")
        .into_iter()
        .find(|e| e.name == "padding.mds")
        .unwrap();
    assert!(
        request(
            &mut host,
            8,
            Action::Read {
                path: bad.path,
                version: bad.version,
                offset: 0
            }
        )
        .is_err()
    );
}

#[test]
fn no_transfer_of_a_previous_revision_that_contains_escaped_credentials(){
    let root=tempdir().unwrap();
    let path=root.path().join("versions.mds");
    let ctx=Context::standalone();
    let mut d=Document::new(25,19,Depth::Sixteen).unwrap();
    d.metadata.insert("history".into(),r#"{"service":{"api\u004bey":"example"}}"#.into());
    let saved=mousedraw_mds::save(&path,&d,None,1,&ctx).unwrap();
    d.metadata.clear();
    mousedraw_mds::checkpoint(&path,&d,Some(&saved.stamp),2,&ctx).unwrap();
    let original=fs::read(&path).unwrap();
    let mut share=Share::authorize(root.path()).unwrap();
    let row=list(&mut share,"").into_iter().find(|f|f.name=="versions.mds").unwrap();
    let check=Action::Check{path:row.path.clone(),version:row.version};
    let read=Action::Read{path:row.path,version:row.version,offset:0};
    for cmd in [check,read]{
        let reason=request(&mut share,2,cmd).err().expect("old private fields must block the transfer");
        assert!(reason.contains("凭据"),"{reason}");
        assert!(!reason.contains("example"));
    }
    assert_eq!(fs::read(path).unwrap(),original);
}

#[test]
fn busy_project_prevents_cached_reads_and_parent_recycling() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("work");
    fs::create_dir(&path).unwrap();
    let file = path.join("active.mds");
    let ctx = Context::standalone();
    let doc = Document::new(4, 4, Depth::Sixteen).unwrap();
    let saved = mousedraw_mds::checkpoint(&file, &doc, None, 1, &ctx).unwrap();
    let mut host = Share::authorize(dir.path()).unwrap();
    let folder = list(&mut host, "").remove(0);
    let entry = list(&mut host, "work").remove(0);
    let check = Action::Check {
        path: entry.path.clone(),
        version: entry.version,
    };
    let move_file = Action::Rename {
        path: entry.path.clone(),
        version: entry.version,
        name: "renamed.mds".into(),
    };
    let recycle = Action::Trash {
        path: folder.path,
        version: folder.version,
    };
    request(&mut host, 1, check.clone()).unwrap();
    let writer = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&file)
        .unwrap();
    mousedraw_workset::try_lock_exclusive(&writer).unwrap();
    assert!(request(&mut host, 1, check.clone()).is_err());
    assert!(request(&mut host, 1, move_file.clone()).is_err());
    assert!(request(&mut host, 1, recycle).is_err());
    assert!(file.is_file());
    drop(writer);
    mousedraw_mds::checkpoint(&file, &doc, Some(&saved.stamp), 2, &ctx).unwrap();
    assert!(request(&mut host, 1, check).is_err());
    assert!(request(&mut host, 1, move_file).is_err());
    let new = list(&mut host, "work").remove(0);
    assert_ne!(entry.version, new.version);
    request(
        &mut host,
        1,
        Action::Check {
            path: new.path,
            version: new.version,
        },
    )
    .unwrap();
}
