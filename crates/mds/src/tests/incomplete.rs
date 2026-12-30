use super::*;

#[test]
fn only_a_checksummed_higher_slot_beyond_eof_reports_a_missing_generation(){
    let ctx=Context::standalone();
    let temp=tempdir().unwrap();
    let path=temp.path().join("transfer.mds");
    let mut doc=Document::new(16,9,Depth::Sixteen).unwrap();
    let mut prior=checkpoint(&path,&doc,None,910,&ctx).unwrap().stamp;
    for generation in 2..=3u64{
        // The opaque editor revision can decrease after undo. Generation
        // alone determines the chronological order of durable commits.
        doc.active_mut().pixels.row_mut(11,2,16)[0]=[1023,1,32888,generation as u16];
        let latest=checkpoint(&path,&doc,Some(&prior),100-generation,&ctx).unwrap().stamp;
        assert_eq!(latest.head.slot,(generation-1)as u8%2);
        let bytes=fs::read(&path).unwrap();
        for cut in [prior.len()as usize,bytes.len()-1]{
            let prefix=&bytes[..cut];
            fs::write(&path,prefix).unwrap();
            let (_,active)=load(&path,&ctx).unwrap();
            assert_eq!(active.generation,prior.generation);
            assert_eq!(active.incomplete_newer(),Some(latest.head.version));
            assert_eq!(stamp(&path).unwrap(),active);
            let mut reader=Reader::new(Cursor::new(prefix)).unwrap();
            assert_eq!(reader.incomplete_newer(),Some(latest.head.version));
            if generation==3{
                assert!(reader.previous().unwrap());
                assert_eq!(reader.incomplete_newer(),Some(latest.head.version));
            }
            let rescued=recover(&path,&ctx).unwrap();
            assert!(rescued.warnings.iter().any(|message|
                message.contains(&format!("第 {generation} 次提交"))&&
                message.contains(&format!("恢复到第 {} 次提交",prior.generation))));
            assert_eq!(fs::read(&path).unwrap().as_slice(),prefix);
            let mut torn=prefix.to_vec();
            torn[latest.head.slot as usize*STRIDE as usize+224]^=0x80;
            fs::write(&path,&torn).unwrap();
            let (_,active)=load(&path,&ctx).unwrap();
            assert_eq!(active.generation,prior.generation);
            assert_eq!(active.incomplete_newer(),None);
            assert_eq!(stamp(&path).unwrap(),active);
        }
        fs::write(&path,&bytes).unwrap();
        prior=stamp(&path).unwrap();
        assert_eq!(prior.incomplete_newer(),None);
        assert_eq!(prior.generation,generation);
    }
}

#[test]
fn a_stray_tail_and_older_missing_pointer_are_not_newer_commits(){
    let ctx=Context::standalone();
    let temp=tempdir().unwrap();
    let file=temp.path().join("interrupted.mds");
    let doc=Document::new(3,3,Depth::Eight).unwrap();
    let a=checkpoint(&file,&doc,None,1,&ctx).unwrap().stamp;
    let b=checkpoint(&file,&doc,Some(&a),2,&ctx).unwrap().stamp;
    let mut bytes=fs::read(&file).unwrap();
    bytes.extend_from_slice(&[0xA5;120]);
    fs::write(&file,&bytes).unwrap();
    assert_eq!(load(&file,&ctx).unwrap().1.incomplete_newer(),None);
    let mut old=a.head;
    old.root.at=bytes.len()as u64+1;
    bytes[..block::SLOT].copy_from_slice(&old.wire());
    fs::write(&file,&bytes).unwrap();
    let (before,current)=load(&file,&ctx).unwrap();
    assert_same(&doc,&before);
    assert_eq!(current.generation,b.generation);
    assert_eq!(current.incomplete_newer(),None);
    let saved=checkpoint(&file,&doc,Some(&current),4,&ctx).unwrap();
    assert_eq!(saved.stamp.generation,3);
    assert_eq!(saved.stamp.incomplete_newer(),None);
    assert_eq!(stamp(&file).unwrap(),saved.stamp);
}
