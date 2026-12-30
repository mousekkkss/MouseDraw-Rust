use super::*;

#[test]
fn embedded_output_and_scratch_have_independent_limits_and_a_cancellable_exact_pass(){
    let ctx=Context::standalone();
    let mut d=Document::new(120,99,Depth::Sixteen).unwrap();
    d.metadata.insert("message".into(),format!("\"{}\"","a".repeat(1<<20)).into());
    let budget=10<<20;
    assert!(embedded_reservation(&d)>budget);
    // Exact quoting on the worker fits. A smaller scratch allowance fails
    // even though the repetitive text would compress to a tiny file.
    assert!(encode_embedded_with_limit(&d,1<<20,5<<20,&ctx).is_err());
    assert!(encode_embedded_with_limit(&d,120,budget,&ctx).is_err());
    let bytes=encode_embedded_with_limit(&d,1<<20,budget,&ctx).unwrap();
    assert!(bytes.len()<=1<<20);
    assert_same(&d,&decode_with_limit(&bytes,budget,&ctx).unwrap());
    let cancelled=Context::from_stop(Arc::new(std::sync::atomic::AtomicBool::new(true)));
    assert!(encode_embedded_with_limit(&d,1<<20,budget,&cancelled).is_err());
    assert!(document_charge(&d,budget,&cancelled).is_err());
}

#[test]
fn an_embedded_snapshot_cannot_hide_a_large_index_behind_shared_pixels(){
    let ctx=Context::standalone();
    let mut d=Document::new(16_384,128,Depth::Sixteen).unwrap();
    let mut planes=Tiles::default();
    planes.row_mut(0,0,16_384)[0]=[0,1,2,3];
    let page=planes.tile([0,0]).unwrap().clone();
    for x in 1..128{planes.set([x,0],Some(page.clone()));}
    for i in 0..128{d.planes.insert(i.to_string(),planes.clone());}
    let budget=8<<20;
    assert!(plane_charge(&planes,budget,&ctx).unwrap()<1<<20);
    assert!(document_charge(&d,budget,&ctx).unwrap()>budget);
    assert!(encode_embedded_with_limit(&d,2<<20,budget,&ctx).is_err());
    let bytes=encode_embedded_with_limit(&d,2<<20,24<<20,&ctx).unwrap();
    let opened=decode_with_limit(&bytes,24<<20,&ctx).unwrap();
    assert_eq!(opened.planes.len(),128);
    assert!(opened.planes["0"].same(&opened.planes["127"]));
}

#[test]
fn normal_and_near_limit_saves_keep_the_original_on_rejection(){
    let ctx=Context::standalone();
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("admission.mds");
    let mut doc=Document::new(8,9,Depth::Sixteen).unwrap();
    assert_eq!(save_reservation(&doc,None),16<<20);
    assert_eq!(log_reservation(&doc,None),8<<20);
    assert!(save_with_limit(&path,&doc,None,1,8<<20,&ctx).is_err());
    assert!(!path.exists());
    let first=save_with_limit(&path,&doc,None,1,16<<20,&ctx).unwrap().stamp;
    let unchanged=fs::read(&path).unwrap();
    doc.metadata.insert("note".into(),format!("\"{}\"","a".repeat(3<<20)).into());
    assert!(save_reservation(&doc,Some(&first))>24<<20);
    assert_eq!(log_reservation(&doc,None),8<<20);
    let err=save_with_limit(&path,&doc,Some(&first),2,16<<20,&ctx).err().unwrap();
    assert!(err.contains("内存额度"));
    assert_eq!(unchanged,fs::read(&path).unwrap());
    assert_eq!(first,stamp(&path).unwrap());
    // The coarse six-byte JSON bound exceeds the allocation, but an
    // exact count on the worker permits the same capture without loss.
    let large=save_with_limit(&path,&doc,Some(&first),2,24<<20,&ctx).unwrap().stamp;
    assert_same(&doc,&load_with_limit(&path,32<<20,&ctx).unwrap().0);
    let small=Document::new(8,9,Depth::Sixteen).unwrap();
    let latest=save_with_limit(&path,&small,Some(&large),3,16<<20,&ctx).unwrap().stamp;
    let original=fs::read(&path).unwrap();
    // The newest generation fits easily. An older directory does not.
    let err=compact_with_limit(&path,&latest,3,12<<20,&ctx).err().unwrap();
    assert!(err.contains("保留版本数"));
    assert_eq!(original,fs::read(&path).unwrap());
    let room=compact_reservation(&small,&latest,3);
    assert_eq!(room,48<<20);
    let packed=compact_with_limit(&path,&latest,3,room,&ctx).unwrap();
    assert_eq!(history(&path,&ctx).unwrap().len(),3);
    assert_same(&doc,&load_version_with_limit(&path,2,32<<20,&ctx).unwrap());
    assert_eq!(packed.stamp,stamp(&path).unwrap());
}

#[test]
fn accounting_follows_logical_sparse_indexes_not_canvas_area(){
    let mut doc=Document::new(65536,65536,Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(0,0,65536)[0]=[123,43,112,1];
    assert_eq!(save_reservation(&doc,None),16<<20);
    let page=doc.active_layer().pixels.tile([0,0]).unwrap().clone();
    let mut many=Tiles::default();
    for n in 0..4096 {many.set([n%64,n/64],Some(page.clone()));}
    for n in 0..8 {doc.planes.insert(format!("copy.{n}"),many.clone());}
    let normal=save_reservation(&doc,None);
    let journal=log_reservation(&doc,None);
    assert!(normal>16<<20 && journal>8<<20);
    let mut selection=Selection::new(doc.dimensions(),65535);
    selection.row_mut(0,0)[0]=345;
    doc.selection=Some(selection);
    assert!(save_reservation(&doc,None)>normal);
    assert!(log_reservation(&doc,None)>journal);
}

#[test]
fn shrinking_an_edit_session_releases_excess_dedup_buckets_without_losing_page_identity(){
    let ctx=Context::standalone();
    let dir=tempdir().unwrap();
    let path=dir.path().join("shrink.mds");
    let mut doc=scene();
    let first=checkpoint(&path,&doc,None,14,&ctx).unwrap().stamp;
    // Stand in for the allocated buckets after a formerly large history.
    let ledger=&first.cache.as_ref().unwrap().ledger;
    ledger.lock().unwrap().reserve(40000);
    assert!(ledger.lock().unwrap().capacity()>24000);
    doc.active_mut().name="After resize".into();
    let next=checkpoint(&path,&doc,Some(&first),15,&ctx).unwrap();
    assert!(ledger.lock().unwrap().capacity()<=8192*3);
    assert_eq!(next.stats.encoded_tiles,0);
    assert!(next.stats.shared_tiles>0);
    assert_same(&doc,&load(&path,&ctx).unwrap().0);
    assert_same(&scene(),&load_version(&path,1,&ctx).unwrap());
}

#[test]
fn streaming_snapshot_rejects_a_failed_second_slot_or_final_flush(){
    struct Fault{stream:Cursor<Vec<u8>>,slot:bool}
    impl Seek for Fault {
        fn seek(&mut self,at:SeekFrom)->std::io::Result<u64>{self.stream.seek(at)}
    }
    impl Write for Fault{
        fn write(&mut self,bytes:&[u8])->std::io::Result<usize>{
            if self.slot && self.stream.position()==STRIDE{
                return Err(std::io::Error::other("synthetic second slot failure"));
            }
            self.stream.write(bytes)
        }
        fn flush(&mut self)->std::io::Result<()>{
            if !self.slot && self.stream.position()==STRIDE+block::SLOT as u64{
                return Err(std::io::Error::other("synthetic final flush failure"));
            }
            Ok(())
        }
    }
    let d=scene();
    for slot in [true,false]{
        let mut output=Fault{stream:Cursor::new(Vec::new()),slot};
        let err=write_snapshot(&mut output,&d,4,snapshot_reservation(&d),&Context::standalone()).unwrap_err();
        assert!(err.contains(if slot{"second slot"}else{"final flush"}));
        // Even a readable first slot cannot turn a failed write into
        // successful publication. The caller discards this temporary sink.
        assert_eq!(&output.stream.get_ref()[..8],MAGIC);
    }
}
