//! Adjacent strokes change one already populated tile per revision.
//! Include both wholly shared directories and a large detached paint plane.
use super::*;
use std::time::Instant;

#[test]
#[ignore = "manual consecutive cold history throughput"]
fn adjacent_history_cost() {
    let ctx = Context::standalone();
    const CAP:usize = 128 << 20;
    for mode in 0..4 {
        let dir = tempdir().unwrap();
        let spool = Spool::new(dir.path(), 256 << 20).unwrap();
        let mut doc = Document::new(8192,8192,Depth::Sixteen).unwrap();
        let mut rng = 528941_u32;
        for k in 0..640_u32 {
            let layer = if mode%2 == 0 { 0 } else { k / 8 };
            if layer as usize >= doc.layers.len() {
                doc.layers.push(Layer::empty(layer as u64 + 1, "Plane"));
            }
            let words = (0..PIXELS).map(|i| {
                if mode >= 2 {
                    return [0; 4].map(|_| {
                        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                        (rng >> 16) as u16
                    });
                }
                let seed = k as u16 * 31;
                if k%5 == 4 { return [0,0,0,seed]; }
                let x = i as u16%128;
                let v = seed + x * 3 + i as u16 / 1024;
                [seed, x, v, if x < 5 { 0 } else { v.wrapping_mul(7) }]
            }).collect();
            let page = Tile::from_pixels(words).unwrap();
            let page = page.compact_for_memory().unwrap_or(page);
            doc.layers[layer as usize].pixels.set([k%64,k/64],Some(Arc::new(page)));
        }
        let now=Instant::now();
        let mut a = spool.freeze_history(&doc,None,CAP,&ctx).unwrap();
        let first=now.elapsed().as_micros();
        let mut write = vec![];
        let mut live = vec![];
        let mut undo = vec![];
        let mut check = crc32fast::Hasher::new();
        for i in 1..=10u32 {
            let x = 1+i;
            let before = doc.active_layer().pixels.pixel(x,3);
            let new = [31,i as u16,65521,0];
            doc.active_mut().pixels.row_mut(x,3,x+1)[0]=new;
            let now = Instant::now();
            let b = spool.freeze_history(&doc,Some(&a),CAP,&ctx).unwrap();
            write.push(now.elapsed().as_micros());
            let now = Instant::now();
            let back = a.history_read(&doc).thaw_with_limit(&ctx,CAP).unwrap();
            undo.push(now.elapsed().as_micros());
            assert_eq!(back.active_layer().pixels.pixel(x,3),before);
            let now = Instant::now();
            let again = b.history_read(&doc).thaw_with_limit(&ctx,CAP).unwrap();
            live.push(now.elapsed().as_micros());
            assert_eq!(again.active_layer().pixels.pixel(x,3),new);
            assert_eq!(again.active_layer().pixels.pixel(0,0),doc.active_layer().pixels.pixel(0,0));
            check.update(bytemuck::bytes_of(&before));
            a=b;
        }
        drop(doc);
        let now=Instant::now();
        let loaded = a.thaw_with_limit(&ctx,a.restore_bytes()).unwrap();
        let cold=now.elapsed().as_micros();
        assert!(Spool::restore_charge(&loaded) <= a.restore_bytes());
        assert!(a.thaw_with_limit(&ctx, a.restore_bytes() - 1).is_err());
        for layer in &loaded.layers {
            for (_,page) in layer.pixels.iter(){
                check.update(bytemuck::cast_slice(page.read_pixels().as_ref()));
            }
        }
        write.sort_unstable();
        undo.sort_unstable();
        live.sort_unstable();
        println!("adjacent_case {mode} {} {} {} {first} {} {} {} {cold} {} {} {}",a.disk_bytes(),
                 a.restore_bytes(),check.finalize(),write[5],undo[5],live[5],write[9],undo[9],live[9]);
    }
}
