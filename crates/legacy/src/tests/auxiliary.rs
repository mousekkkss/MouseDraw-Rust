use super::*;

fn header(bytes:&[u8])->Value {
    let start=48+u32_at(bytes,20);
    serde_json::from_slice(&bytes[start..start+u32_at(bytes,16)]).unwrap()
}

fn deep_source()->Vec<u8> {
    let mut meta=header(&extended());
    meta["depth"]=json!(16);
    let child=fixture(base(),&[&[0]],&[vec![0,123,23,0,4]],&[]);
    let image=png();
    let mut blocks=(1u8..=18).map(|n|vec![0,n,2*n,3*n,0]).collect::<Vec<_>>();
    blocks.extend([image[..10].to_vec(),image[10..].to_vec(),vec![0,77,56,89,0],vec![0,99,6,7,0]]);
    meta["assets"]=json!([
        {"size":image.len(),"parts":[18,19]},
        {"size":10,"parts":[20,21]},
        {"size":child.len(),"parts":[22]}
    ]);
    meta["cropSource"]=json!({"width":1,"height":1,"data":2,"offset":{"x":0,"y":0}});
    meta["layers"][0]["smart"]["sourceMap"]=json!([1,0,0,1,0.5,0.75]);
    blocks.push(child);
    let refs=(0u32..18).map(|i|[i]).collect::<Vec<_>>();
    let streams=refs.iter().map(|v|v.as_slice()).collect::<Vec<_>>();
    fixture(meta,&streams,&blocks,&[])
}

#[test]
fn raw_legacy_bytes_bind_every_high_and_low_plane_after_smart_layer_duplication() {
    let source=open(&deep_source(),false).unwrap().doc;
    let original=source.active;
    let mut editor=mousedraw_canvas::Editor::new(source);
    editor.duplicate_layers(&[original]).unwrap();
    let ctx=Context::standalone();
    let portable=mousedraw_mds::encode(editor.doc(),8,&ctx).unwrap();
    let snapshot=mousedraw_mds::decode_with_limit(&portable,LIMIT,&ctx).unwrap();
    let temp=tempdir().unwrap();
    let path=temp.path().join("deep.mds");
    write(&path,&snapshot,&png(),&ctx).unwrap();
    let bytes=fs::read(&path).unwrap();
    assert_eq!(&bytes[..8],b"MDS\x1a0001");
    assert_eq!(bytes[34],3);
    let meta=header(&bytes);
    let logical=16;
    assert_eq!(u32_at(&bytes,28),logical*2);
    let refs=48+u32_at(&bytes,16)+u32_at(&bytes,20);
    let table=refs+logical*8;
    let mut cursor=u32_at(&bytes,8);
    assert_eq!(table+u32_at(&bytes,24)*36,cursor);
    assert_eq!(crc32fast::hash(&bytes[16..cursor]) as usize,u32_at(&bytes,12));
    let mut payloads=vec![];
    for pos in (table..cursor).step_by(36) {
        let end=cursor+u32_at(&bytes,pos);
        let part=&bytes[cursor..end];
        assert_eq!(&Sha256::digest(part)[..],&bytes[pos+4..pos+36]);
        payloads.push(part);
        cursor=end;
    }
    assert_eq!(cursor,bytes.len());
    let mut seen=std::collections::BTreeSet::new();
    let mut check=|key:&Value,tag:u8| {
        let index=key.as_u64().unwrap() as usize;
        assert!(index<logical && seen.insert(index));
        for (reference,n) in [(index,tag),(logical+index,tag+9)] {
            let raw=payloads[u32_at(&bytes,refs+4*reference)];
            assert_eq!(raw,&[0,n,2*n,3*n,0]);
        }
    };
    for layer in meta["layers"].as_array().unwrap() {
        check(&layer["image"],4);
        check(&layer["mask"],2);
        check(&layer["filterBase"],1);
        check(&layer["smart"]["source"],3);
        check(&layer["filters"][0]["mask"],5);
        check(&layer["filters"][0]["depthMap"],6);
        check(&layer["warpSelection"],9);
        let plane=layer["image"].to_string();
        assert_eq!(meta["margins"][plane.as_str()][0]["attachment"],1);
        assert_eq!(layer["smart"]["attachment"],0);
        assert_eq!(layer["perspectiveWarp"]["layout"]["locks"][0]["axis"],"h");
        assert_eq!(layer["filters"][0]["gallery"]["lens"]["depth"],"alpha");
    }
    check(&meta["groups"][0]["mask"],8);
    check(&meta["channels"][0]["mask"],7);
    assert_eq!(seen.len(),logical);
    assert_eq!(meta["cropSource"]["data"],2);
    for (id,asset) in meta["assets"].as_array().unwrap().iter().enumerate() {
        let original=snapshot.assets[&assets::key(id)].as_ref();
        let parts=asset["parts"].as_array().unwrap().iter()
            .map(|n|payloads[n.as_u64().unwrap() as usize]).collect::<Vec<_>>();
        assert_eq!(parts.concat(),original);
    }
    assert_eq!(load(&path).assets,snapshot.assets);
}

#[test]
fn orphaned_surfaces_and_invalid_geometry_stop_only_compatibility_export() {
    let base=open(&deep_source(),false).unwrap().doc;
    let ctx=Context::standalone();
    let tmp=tempdir().unwrap();
    let dest=tmp.path().join("invalid.mds");
    for (path,bad) in [
        ("/filters/0/gallery/lens/depth",json!("none")),
        ("/filters/0/gallery/mode",json!("iris")),
        ("/filters/0/values",json!({})),
        ("/perspectiveWarp/selected",json!(false)),
        ("/perspectiveWarp/region/x",json!(12)),
        ("/perspectiveWarp/layout/pins/2/from",json!({"x":1,"y":0})),
        ("/perspectiveWarp/layout/faces",json!([[0,1,2,3],[0,1,2,3]])),
        ("/perspectiveWarp/layout/locks/0/axis",json!("v")),
        ("/perspectiveWarp/resultHash",json!("invalid")),
        ("/smart/sourceMap",json!([1,0,0,1,0,1e10])),
        ("/cropSource/offset/y",json!(1e9)),
    ] {
        let mut doc=base.clone();
        let data=if path.starts_with("/cropSource") {
            doc.metadata.get_mut(manifest::ROOT).unwrap()
        } else {
            doc.active_mut().metadata.get_mut(manifest::ROW).unwrap()
        };
        let mut raw:Value=serde_json::from_str(data).unwrap();
        *raw.pointer_mut(path).unwrap()=bad;
        *data=raw.to_string().into();
        let backup=mousedraw_mds::encode(&doc,9,&ctx).unwrap();
        let err=write(&dest,&doc,&png(),&ctx).unwrap_err();
        assert!(err.contains("MDS 2"),"{path} returned {err}");
        assert!(!dest.exists());
        let recovered=mousedraw_mds::decode_with_limit(&backup,LIMIT,&ctx).unwrap();
        assert_eq!(recovered.assets,doc.assets);
        assert_eq!(recovered.metadata,doc.metadata);
        assert_eq!(recovered.active_layer().metadata,doc.active_layer().metadata);
    }
}
