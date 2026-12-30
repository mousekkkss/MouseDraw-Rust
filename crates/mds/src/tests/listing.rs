use super::*;

fn fill(d:&mut Document,c:char){
    let payload:String=std::iter::repeat_n(c,512<<10).collect();
    d.metadata.insert("body".to_owned(),format!("\"{payload}\"").into());
}

#[test]
fn walking_history_releases_a_root_before_opening_the_previous_one(){
    let dir=tempdir().unwrap();
    let path=dir.path().join("listing.mds");
    let ctx=Context::standalone();
    let mut d=Document::new(65536,2,Depth::Sixteen).unwrap();
    fill(&mut d,'a');
    let first=checkpoint(&path,&d,None,3,&ctx).unwrap().stamp;
    fill(&mut d,'b');
    let second=checkpoint(&path,&d,Some(&first),2,&ctx).unwrap().stamp;
    let cap=first.directory_reservation().max(second.directory_reservation())+(32<<10);
    assert!(cap<first.directory_reservation()+second.directory_reservation());
    let list=history_with_limit(&path,cap,&ctx).unwrap();
    assert_eq!(list.iter().map(|v|(v.generation,v.revision)).collect::<Vec<_>>(),vec![(2,2),(1,3)]);
    let earlier=load_version_with_limit(&path,1,cap,&ctx).unwrap();
    assert!(earlier.metadata["body"].starts_with("\"aaa"));
    let mut r=Reader::new_with_limit(fs::File::open(&path).unwrap(),cap).unwrap();
    // The cursor, unlike the one-way list, must preserve its current state.
    assert_eq!(r.previous_with_limit(cap).err().as_deref(),Some(BUDGET));
    assert_eq!(r.summary().version.generation,2);
    assert_eq!(r.document(cap,&ctx).unwrap().metadata,d.metadata);
    assert!(r.previous_with_limit(first.directory_reservation()+second.directory_reservation()).unwrap());
    assert_eq!(r.summary().version.generation,1);
}

#[test]
fn a_large_old_revision_cannot_escape_an_inspection_limit_or_hide_the_latest_one(){
    let dir=tempdir().unwrap();
    let path=dir.path().join("large-first.mds");
    let ctx=Context::standalone();
    let mut d=Document::new(2,2,Depth::Sixteen).unwrap();
    fill(&mut d,'x');
    let a=checkpoint(&path,&d,None,1,&ctx).unwrap().stamp;
    d.metadata.clear();
    let b=checkpoint(&path,&d,Some(&a),2,&ctx).unwrap().stamp;
    let bytes=fs::read(&path).unwrap();
    let limit=b.directory_reservation()+(16<<10);
    assert!(limit<a.directory_reservation());
    assert_eq!(stamp_with_limit(&path,limit).unwrap(),b);
    assert_eq!(stamp_with_limit(&path,b.directory_reservation()-1).err().as_deref(),Some(BUDGET));
    // An exact directory allowance alone leaves no room for even the list.
    assert_eq!(history_with_limit(&path,b.directory_reservation(),&ctx).err().as_deref(),Some(BUDGET));
    assert_eq!(history_from(Cursor::new(&bytes),limit,&ctx).err().as_deref(),Some(BUDGET));
    assert_eq!(load_version_with_limit(&path,1,limit,&ctx).err().as_deref(),Some(BUDGET));
    assert!(load_version_with_limit(&path,2,limit,&ctx).unwrap().metadata.is_empty());
    assert_eq!(history_with_limit(&path,HISTORY_RESERVATION,&ctx).unwrap().len(),2);
    assert_eq!(fs::read(&path).unwrap(),bytes);
}
