//! Independent cold-storage check. The two 20 MiB limits cover decoded
//! tile payloads and the temporary spool, not the total process footprint.
use super::*;
use mousedraw_canvas::{Layer,EDGE};
use mousedraw_workset::{Context,Spool};

const CAP:usize=20<<20;

pub(super) fn run(depth:Depth,edits:usize)->Value{
    let temp=tempfile::tempdir().unwrap();
    let spool=Spool::new(temp.path().join("scratch"),CAP as u64).unwrap();
    let path=temp.path().join("pressure.mds");
    let ctx=Context::standalone();
    let mut d=Document::new(8192,6144,depth).unwrap();
    d.layers.extend((2..=8).map(|id|Layer::empty(id,format!("Layer {id}"))));
    // Touch a stable working set of 96 distinct tiles. Surface dimensions
    // cannot be used to infer the cost of a fully painted document.
    let mut times=Timers::default();
    let mut base=None;
    let mut max_raw=0;
    let mut max_disk=0;
    let mut restored=0;
    let mut opened=0;
    let mut rejected=0;
    assert!(edits.is_multiple_of(12));
    for i in 0..edits{
        let row=i%8;
        let page=i/8%12;
        let x=(page as u32*4+1)*EDGE;
        let y=(row as u32*5+1)*EDGE+(i as u32/96%EDGE);
        let width=d.width;
        let data=d.layers[row].pixels.row_mut(x,y,width);
        for (offset,p) in data.iter_mut().take(EDGE as usize).enumerate(){
            let v=i as u32+offset as u32*13;
            *p=[v*67+901,v*139+73,v*409+401,46021].map(|q|fixture::word(depth,q));
        }
        if (i+1)%(edits/12)!=0{continue;}
        let root=mousedraw_delta::digest(&d).unwrap();
        let begin=Instant::now();
        let cold=spool.freeze(&d,&ctx).unwrap();
        times.since("freeze",begin);
        max_raw=max_raw.max(cold.raw_bytes());
        max_disk=max_disk.max(spool.used_bytes());
        assert!(cold.raw_bytes()<=CAP&&spool.used_bytes()<=CAP as u64);
        drop(d);
        // Reject even one byte too little. Do not keep a second hot clone
        // alive that could short-circuit physical block restoration.
        assert!(cold.thaw_with_limit(&ctx,cold.raw_bytes()-1).is_err());
        let begin=Instant::now();
        d=cold.thaw_with_limit(&ctx,CAP).unwrap();
        times.since("thaw",begin);
        restored+=1;
        drop(cold);
        spool.collect();
        assert_eq!(mousedraw_delta::digest(&d).unwrap(),root);
        let begin=Instant::now();
        let saved=mds::save(&path,&d,base.as_ref(),(i+1) as u64,&ctx).unwrap();
        times.since("save",begin);
        assert!(saved.stamp.len()<=DISK_CAP);
        if base.is_none(){
            // Only the first generation has no earlier valid root to
            // recover. An incomplete later append may legitimately roll back.
            let original=std::fs::read(&path).unwrap();
            for end in [0,8,32,64,128,256,512,1024,2048]{
                assert!(end<original.len());
                assert!(mds::decode_with_limit(&original[..end],REOPEN,&ctx).is_err());
                rejected+=1;
            }
        }
        if restored%4==0{
            let begin=Instant::now();
            let (opened_doc,stamp)=mds::load_with_limit(&path,REOPEN,&ctx).unwrap();
            times.since("reopen",begin);
            assert_eq!(stamp,saved.stamp);
            assert_eq!(mousedraw_delta::digest(&opened_doc).unwrap(),root);
            opened+=1;
        }
        base=Some(saved.stamp);
    }
    assert_eq!((restored,opened,rejected),(12,3,9));
    json!({"depth":depth,"size":[8192,6144],"sparse":true,"layers":8,"row_edits":edits,
        "spool_limit_bytes":CAP,"restore_payload_limit_bytes":CAP,
        "max_spool_bytes":max_disk,"max_raw_tile_bytes":max_raw,"verified_restores":restored,
        "rejected_small_budgets":restored,"rejected_truncations":rejected,"reopens":opened,
        "verified_saves":base.unwrap().generation,"time_ns":times.report()})
}
