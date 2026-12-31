//! Measure immutable sources separately from a detached edit or mask.
use super::*;
use mousedraw_canvas::{Tile, PIXELS};
use mousedraw_edits::{geometry::{Basis,Kernel,Layout},Work};
use sha2::{Digest,Sha256};
use std::time::Instant;

fn before() -> Document {
    let mut d=Document::new(2048,1152,Depth::Sixteen).unwrap();
    d.paper=None;
    let mut state=618933173u32;
    for i in 0..24u32 {
        if i>0{d.layers.push(Layer::empty(i as u64+1,"Test"));}
        let layer=d.layers.last_mut().unwrap();
        layer.visible=i%5!=4;
        layer.mask=Some(Tiles::default());
        layer.mask_enabled=true;
        layer.mask_default=43771;
        layer.mask_density=37381;
        for j in 0..if i==0 {144} else {4}{
            let spot=(i*19+j*29)%144;
            let key=[spot%16,spot/16];
            for p in 0..2 {
                let v:Vec<_>=(0..PIXELS).map(|n|{
                    state=state.wrapping_mul(1664525).wrapping_add(1013904223);
                    let a=if n%97==0{0}else{(state>>16) as u16};
                    if p==1{[0,0,0,a]}
                    else if i.is_multiple_of(3){[30922,571,8137,a]}
                    else{[0,8,16,24].map(|b|(state>>b)as u8 as u16*257)}
                }).collect();
                let plane=if p==0{&mut layer.pixels}else{layer.mask.as_mut().unwrap()};
                plane.set(key,Some(Arc::new(Tile::compact_samples(&v,true).unwrap())));
            }
        }
    }
    d.validate().unwrap();
    d
}

fn measure(d:&Document)->(usize,[u8;32]){
    let mut size=0;
    let mut hash=Sha256::new();
    hash.update(bytemuck::bytes_of(&d.dimensions()));
    for layer in &d.layers{
        hash.update(layer.id.to_le_bytes());
        for p in std::iter::once(&layer.pixels).chain(layer.mask.iter()){
            hash.update((p.len() as u64).to_le_bytes());
            for (k,t) in p.iter(){
                size+=t.buffer_bytes();
                hash.update(bytemuck::bytes_of(&k));
                hash.update(bytemuck::cast_slice(t.read_pixels().as_ref()));
            }
        }
    }
    (size,hash.finalize().into())
}

#[test]
#[ignore="dedicated cold history and live filter pass"]
fn editing_a_compressed_project() {
    let kind=std::env::var("MD_EDIT_PASS").unwrap_or_else(|_|"turn".to_string());
    let original=before();
    let (bytes,digest)=measure(&original);
    let mut d=original.clone();
    let mut output=Sha256::new();
    let ctx=Worker::standalone();
    let mut w=Work::new(&ctx,256<<20);
    let start=Instant::now();
    match kind.as_str(){
        "turn"=>Layout::turn(d.dimensions(),Basis::Clockwise).apply(&mut d,&mut w).unwrap(),
        "crop"=>Layout::crop(d.dimensions(),[31,61,1912,1109]).unwrap().apply(&mut d,&mut w).unwrap(),
        "scale"=>mousedraw_edits::geometry::resize(&mut d,[859,537],Kernel::Lanczos,&mut w).unwrap(),
        "levels"=>{
            for mask in [false,true]{
                d.edit_mask=mask;
                let stats=observe(&d,false,Some(2),true,&ctx).unwrap();
                for series in stats.chart{output.update(bytemuck::cast_slice(&series));}
            }
        }
        "overlay"=>{
            let mut style=mousedraw_style::Style::default();
            style.add(mousedraw_style::Kind::ColorOverlay).unwrap();
            mousedraw_canvas::style::set(d.active_mut(),Some(&style)).unwrap();
            for y in 0..9{
                for x in 0..16{
                    let page=mousedraw_canvas::flatten_tile(&d,[x,y],false);
                    output.update(bytemuck::cast_slice(&page));
                }
            }
        }
        "blur"=>{
            let op=fx::Op::Filter(fx::definition(18).unwrap().defaults([2,4,6],[230,220,200]));
            let job=fx::Job::single(&d,op,fx::Output::Replace,false).unwrap();
            fx::render(&d,&job,256<<20,&ctx).unwrap().apply(&mut d).unwrap();
        }
        _=>unreachable!()
    }
    let us=start.elapsed().as_micros();
    let (after,recheck)=measure(&original);
    assert_eq!(digest,recheck);
    let (cost,pixels)=measure(&d);
    output.update(pixels);
    println!("cold_edit {kind} {bytes} {after} {cost} {us} {:x}",output.finalize());
}
