use super::*;
use image::{ExtendedColorType,ImageEncoder,codecs::png::PngEncoder};
use mousedraw_canvas::{Depth,Document};
use std::{fs,sync::{Arc,atomic::{AtomicU64,Ordering}}};
use tempfile::tempdir;

fn png(large:bool)->Vec<u8> {
    let side=if large {300}else{8};
    let mut n=11213u32;
    let data:Vec<u8>=(0..side*side*4).map(|_|{
        n^=n<<13;
        n^=n>>17;
        n^=n<<5;
        n as u8
    }).collect();
    let mut out=Vec::new();
    PngEncoder::new(&mut out).write_image(&data,side,side,ExtendedColorType::Rgba8).unwrap();
    out
}
fn request(host:&mut Share,device:u64,action:Action)->Result<Reply> {
    static NEXT:AtomicU64=AtomicU64::new(1);
    let id=NEXT.fetch_add(1,Ordering::Relaxed);
    let bytes=Request {id,action}.encode()?;
    let answer=host.handle(device,&bytes,&Context::standalone())?;
    let decoded=Response::decode(&answer)?;
    assert_eq!(decoded.id,id);
    decoded.result
}
fn list(host:&mut Share,folder:&str)->Vec<Entry> {
    let Reply::Listing {items,..}=request(host,2,Action::List {folder:folder.into(),after:None}).unwrap()
        else {panic!()};
    items
}

#[test]
fn disabled_until_explicit_authorization_and_only_allowed_types() {
    let dir=tempdir().unwrap();
    let mut host=Share::default();
    let root=||Action::List {folder:String::new(),after:None};
    assert!(!host.enabled());
    assert!(request(&mut host,1,root()).is_err());
    for name in ["arbitrary.bin","false.png","unknown.mds","settings.json","data.prbr"] {
        fs::write(dir.path().join(name),[0u8;32]).unwrap();
    }
    let picture=png(false);
    fs::write(dir.path().join("allowed.png"),&picture).unwrap();
    fs::write(dir.path().join("data.prbr.png"),&picture).unwrap();
    let mut host=Share::authorize(dir.path()).unwrap();
    assert!(Share::authorize(dir.path()).is_err());
    let items=list(&mut host,"");
    assert_eq!(items.len(),1);
    assert_eq!(items[0].name,"allowed.png");
    let path=items[0].path.clone();
    let version=items[0].version;
    let part=Action::Read {path,version,offset:0};
    let Reply::Chunk {hash:digest,data,..}=request(&mut host,8,part.clone()).unwrap() else {panic!()};
    assert_eq!(digest,hash(&picture));
    assert_eq!(data,picture);
    host.revoke();
    assert!(request(&mut host,8,part).is_err());
}

#[test]
fn reject_nonportable_paths_and_unknown_actions() {
    for name in ["..","a/../b","/root","a//b","a\\b","C:/root","CON","aux.txt","LPT1.jpg",
                 "windows. ","hello.dat:payload","foo~1","NUL.mds","./x","x/.data",
                 "brushes/ghost.png","a/.mousedraw-exchange/session"] {
        assert!(names::folder(name).is_err(),"{name}");
    }
    let request=Request {id:7,action:Action::Folder {folder:"".into(),name:"valid".into()}};
    let mut payload=request.encode().unwrap();
    payload.push(1);
    assert!(Request::decode(&payload).is_err());
    assert!(Request::decode(&vec![255;MAX_FRAME+1]).is_err());
    assert!(Response::decode(&payload).is_err());
}

#[test]
fn files_are_never_overwritten_and_recycle_is_reversible_after_restart() {
    let dir=tempdir().unwrap();
    let mut host=Share::authorize(dir.path()).unwrap();
    let bytes=png(false);
    fs::write(dir.path().join("a.png"),&bytes).unwrap();
    fs::write(dir.path().join("taken.png"),&bytes).unwrap();
    let first=list(&mut host,"").remove(0);
    let rename=|name:&str|Action::Rename {path:first.path.clone(),version:first.version,name:name.into()};
    assert!(request(&mut host,2,rename("taken.png")).is_err());
    assert!(request(&mut host,2,rename("invalid.abr")).is_err());
    let Reply::Entry(renamed)=request(&mut host,2,rename("paint.png")).unwrap() else {panic!()};
    let trash=Action::Trash {path:renamed.path.clone(),version:renamed.version};
    let Reply::Trashed(item)=request(&mut host,3,trash).unwrap() else {panic!()};
    assert!(!dir.path().join("paint.png").exists());
    drop(host);
    let mut host=Share::authorize(dir.path()).unwrap();
    let Reply::Trash {items,..}=request(&mut host,2,Action::TrashList {after:None}).unwrap() else {panic!()};
    assert_eq!(items,vec![item.clone()]);
    let restore=Action::Restore {token:item.token.clone()};
    request(&mut host,2,restore.clone()).unwrap();
    assert!(request(&mut host,2,restore).is_err());
    assert_eq!(fs::read(dir.path().join("paint.png")).unwrap(),bytes);
    let fresh=list(&mut host,"").remove(0);
    fs::write(dir.path().join("paint.png"),b"external revision").unwrap();
    assert!(request(&mut host,2,Action::Trash {path:fresh.path,version:fresh.version}).is_err());
}

#[test]
fn resumable_upload_binds_owner_and_rejects_bad_or_out_of_order_chunks() {
    let dir=tempdir().unwrap();
    let mut host=Share::authorize(dir.path()).unwrap();
    let bytes=png(true);
    assert!(bytes.len()>CHUNK && bytes.len()<2*CHUNK);
    let start=Action::Begin {folder:"".into(),name:"result.png".into(),hash:hash(&bytes),len:bytes.len() as u64};
    let Reply::Progress {transfer,offset:0}=request(&mut host,4,start.clone()).unwrap() else {panic!()};
    let upload=|offset:usize,slice:&[u8]|Action::Upload {
        transfer,offset:offset as u64,data:slice.to_vec(),hash:hash(slice),
    };
    let first=upload(0,&bytes[..CHUNK]);
    assert!(request(&mut host,7,first.clone()).is_err());
    assert!(request(&mut host,4,upload(CHUNK,&bytes[CHUNK..])).is_err());
    assert!(request(&mut host,4,Action::Upload {
        transfer,offset:0,data:bytes[..8].to_vec(),hash:[7;32],
    }).is_err());
    request(&mut host,4,first.clone()).unwrap();
    request(&mut host,4,first).unwrap();
    assert!(request(&mut host,4,Action::Commit {transfer}).is_err());
    assert!(list(&mut host,"").is_empty());
    drop(host);
    let mut host=Share::authorize(dir.path()).unwrap();
    let state=request(&mut host,4,start).unwrap();
    assert_eq!(state,Reply::Progress {transfer,offset:CHUNK as u64});
    request(&mut host,4,upload(CHUNK,&bytes[CHUNK..])).unwrap();
    let Reply::Entry(saved)=request(&mut host,4,Action::Commit {transfer}).unwrap() else {panic!()};
    assert_eq!(fs::read(dir.path().join("result.png")).unwrap(),bytes);
    let check=Action::Check {path:saved.path,version:saved.version};
    assert_eq!(request(&mut host,4,check).unwrap(),Reply::Checked(hash(&bytes)));
}

#[test]
fn read_valid_project_but_never_release_embedded_brush_or_uncommitted_tail() {
    let dir=tempdir().unwrap();
    let mut host=Share::authorize(dir.path()).unwrap();
    let ctx=Context::standalone();
    let mut doc=Document::new(10,10,Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(1,1,10)[0]=[40001,513,177,65488];
    let mut bytes=mousedraw_mds::encode(&doc,1,&ctx).unwrap();
    fs::write(dir.path().join("a.mds"),&bytes).unwrap();
    bytes.extend_from_slice(b"abandoned data");
    fs::write(dir.path().join("b.mds"),bytes).unwrap();
    doc.assets.insert("embedded.prbr".into(),Arc::from(png(false)));
    fs::write(dir.path().join("c.mds"),mousedraw_mds::encode(&doc,2,&ctx).unwrap()).unwrap();
    let mut ok=Vec::new();
    for entry in list(&mut host,"") {
        let read=Action::Read {path:entry.path,version:entry.version,offset:0};
        if request(&mut host,3,read).is_ok() {ok.push(entry.name);}
    }
    assert_eq!(ok,["a.mds"]);
}

#[cfg(unix)]
#[test]
fn reject_symlinks_hardlinks_and_directory_moves_containing_disallowed_files() {
    use std::os::unix::fs::symlink;
    let dir=tempdir().unwrap();
    let outside=tempdir().unwrap();
    let foreign=outside.path().join("image.png");
    fs::write(&foreign,png(false)).unwrap();
    symlink(&foreign,dir.path().join("symlink.png")).unwrap();
    symlink(outside.path(),dir.path().join("folder")).unwrap();
    fs::hard_link(&foreign,dir.path().join("hard.png")).unwrap();
    let mut host=Share::authorize(dir.path()).unwrap();
    assert!(list(&mut host,"").is_empty());
    assert!(request(&mut host,1,Action::List {folder:"folder".into(),after:None}).is_err());
    fs::create_dir(dir.path().join("mixed")).unwrap();
    fs::write(dir.path().join("mixed/unrecognized.txt"),b"unrelated").unwrap();
    let item=list(&mut host,"").remove(0);
    assert!(request(&mut host,1,Action::Trash {path:item.path,version:item.version}).is_err());
    assert!(dir.path().join("mixed/unrecognized.txt").is_file());
}
