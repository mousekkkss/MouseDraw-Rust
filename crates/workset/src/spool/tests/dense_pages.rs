//! Cold scratch throughput, measured separately from image generation.
use super::*;
use std::time::Instant;

fn digest(doc:&Document) -> blake3::Hash {
    let mut d=blake3::Hasher::new();
    for l in &doc.layers {
        d.update(&l.id.to_le_bytes());
        for (key,page) in l.pixels.iter(){
            d.update(bytemuck::bytes_of(&key));
            d.update(bytemuck::cast_slice(page.read_pixels().as_ref()));
        }
    }
    d.finalize()
}

#[test]
#[ignore="synthetic packed photography, masks and clones in scratch"]
fn dense_scratch_pages(){
    const CAP:usize=144<<20;
    let ctx=Context::standalone();
    for k in 0..11 {
        let mut doc=Document::new(2048,2048,Depth::Sixteen).unwrap();
        let mut rng=700639_u32;
        let mut next=||{
            rng^=rng<<13;
            rng^=rng>>17;
            rng^=rng<<5;
            rng as u16
        };
        for i in 0..256 {
            let pixels=(0..PIXELS).map(|p|{
                let [r,g,b,a]=[0;4].map(|_|next());
                let byte=|v:u16| (v&255)*257;
                match k{
                    0=>[r,g,b,a],
                    1|6=>[byte(r),byte(g),byte(b),65535],
                    2=>[r,g,b,a].map(byte),
                    3=>[r,g,b,65535],
                    4=>[1234,531,6743,a],
                    5=>[0,0,0,byte(a)],
                    7=>if a<14321{[0;4]}else{[8333,55092,15576,a]},
                    _=>{
                        let x=(p%128) as u16;
                        let y=(p/128) as u16;
                        let base=(i as u16).wrapping_mul(317);
                        let value=[x*3+y*9,x*95+y*221,x*11+y*12,x*207+y*217];
                        let mut rgba=value.map(|v|v.wrapping_add(base));
                        if k>=9 {
                            for (v,j) in rgba.iter_mut().zip([r,g,b,a]){
                                *v=v.wrapping_add(j&511);
                            }
                        }
                        if k==10 && (x<24 || y>=112){[0;4]}else{rgba}
                    },
                }
            }).collect();
            let raw=Tile::from_pixels(pixels).unwrap();
            doc.active_mut().pixels.set([i%16,i/16],Some(Arc::new(raw.compact_for_memory().unwrap_or(raw))));
        }
        if k==6 {
            for id in 2..=4 {
                let mut layer=Layer::empty(id,"Shared");
                layer.pixels=doc.current_plane().clone();
                doc.layers.push(layer);
            }
        }
        doc.validate().unwrap();
        let expected=digest(&doc);
        let dir=tempdir().unwrap();
        let quota=if std::env::var_os("MD_TEST_SPARE_DISK").is_some() { 4096u64 << 20 } else { CAP as u64 };
        let disk=Spool::new(dir.path(),quota).unwrap();
        let start=Instant::now();
        let snap=disk.freeze_history(&doc,None,CAP,&ctx).unwrap();
        let first=start.elapsed().as_micros();
        let start=Instant::now();
        let next=disk.freeze_history(&doc,Some(&snap),CAP,&ctx).unwrap();
        let reuse=start.elapsed().as_micros();
        let start=Instant::now();
        let live=next.history_read(&doc).thaw_with_limit(&ctx,0).unwrap();
        let verify=start.elapsed().as_micros();
        assert_eq!(digest(&live),expected);
        drop((live,doc));
        let start=Instant::now();
        let loaded=next.thaw_with_limit(&ctx,next.restore_bytes()).unwrap();
        let cold=start.elapsed().as_micros();
        assert_eq!(digest(&loaded),expected);
        assert_eq!(next.restore_bytes(),snap.restore_bytes());
        assert!(Spool::fits_history(&loaded, next.restore_bytes()));
        assert!(next.thaw_with_limit(&ctx, next.restore_bytes() - 1).is_err());
        assert_eq!(next.disk_bytes(),snap.disk_bytes());
        println!("disk_sample {k} {} {} {expected} {first} {reuse} {verify} {cold}",
            snap.disk_bytes(),snap.restore_bytes());
    }
}
