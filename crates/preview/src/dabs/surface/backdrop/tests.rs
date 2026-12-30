use super::*;
use mousedraw_canvas::{Blend,Depth,PIXELS,SIDE,Selection,vector_mask};
use std::{sync::Arc,time::Instant};

fn page(index:usize) -> Arc<Tile> {
    let pixels=(0..PIXELS).map(|offset|{
        let x=offset%SIDE;
        let y=(offset/SIDE)%4;
        let v=x+131*y+193*index;
        let alpha=match v%7 {
            0=>0, 1=>65535, 2=>1, 3=>65534, _=>(v*677) as u16
        };
        [(v*367) as u16,(v*31) as u16,(v*7231) as u16,alpha]
    }).collect();
    let tile=Tile::from_pixels(pixels).unwrap();
    Arc::new(if index%2==0 {tile.compact_rows().unwrap()}else{tile})
}

fn layers(size:Coord,depth:Depth,sparse:bool) -> Document {
    let [width,height]=size;
    let mut doc=Document::new(width,height,depth).unwrap();
    for id in 2..=4 {doc.layers.push(Layer::empty(id,"synthetic"));}
    doc.active=4;
    for (i,l) in doc.layers[..3].iter_mut().enumerate() {
        let p=page(i);
        let mask=page(4);
        l.opacity=[50123,20239,65535][i];
        l.fill_opacity=[65535,19771,41137][i];
        l.blend=[Blend::Normal,Blend::Multiply,Blend::Dissolve][i];
        if i==1 {
            l.mask=Some(Tiles::default());
            l.mask_default=31027;
            l.mask_density=41001;
        }
        let interval=if sparse {29}else{1};
        for y in (0..height.div_ceil(EDGE)).step_by(interval) {
            for x in (0..width.div_ceil(EDGE)).step_by(interval) {
                if i==0 || (x+2*y)%5!=i as u32 {
                    l.pixels.set([x,y],Some(p.clone()));
                }
                if let Some(m)=l.mask.as_mut() && (x+y)%3!=0 {
                    m.set([x,y],Some(mask.clone()));
                }
            }
        }
        if sparse {
            l.pixels.set([1,1],Some(p));
        }
    }
    let mut stencil=Selection::new(size,50037);
    for y in 0..height.min(259) {
        for x in 122..width.min(151) {
            stencil.row_mut(x,y)[0]=if x%11==0 {0}else{(x*337+y*129) as u16};
        }
    }
    vector_mask::set(&mut doc,2,Some(&stencil)).unwrap();
    doc
}

fn plane_reference(c:Samples,tiles:&Tiles) -> Vec<Color> {
    // Original point-at-a-time read, including hidden RGB and clipped cells.
    let mut pixels=Vec::with_capacity(c.len());
    for i in 0..c.y.count {
        for j in 0..c.x.count {
            pixels.push(tiles.pixel(c.x.at(j),c.y.at(i)));
        }
    }
    pixels
}

fn compare(a:&[Color],b:&[Color]) {
    assert_eq!(a.len(),b.len());
    if let Some(i)=a.iter().zip(b).position(|(x,y)|x!=y){
        panic!("backdrop pixel {i}: expected {:?}, got {:?}",a[i],b[i]);
    }
}

#[test]
fn sparse_grid_matches_each_source_word_mask_and_blend_at_clipped_edges() {
    for depth in [Depth::Eight,Depth::Sixteen] {
        let mut doc=layers([385,261],depth,false);
        let cold=doc.layers[0].pixels.tile([0,0]).unwrap().clone();
        let bytes=cold.buffer_bytes();
        for step in [1,2,4,7,8,16,64,128,256,512,1024] {
            for origin in [[0,0],[3,19],[125,122],[251,130],[384,260]] {
                let size=[(doc.width-origin[0]).div_ceil(step),(doc.height-origin[1]).div_ceil(step)];
                let c=Samples::new(origin,size,step,&doc);
                for l in &doc.layers {
                    let expected=plane_reference(c,&l.pixels);
                    compare(&expected,&super::super::read_rows(origin,size,step,&doc,&l.pixels));
                }
                compare(&c.reference(&doc),&c.lower(&doc,3));
            }
        }
        assert_eq!(bytes,cold.buffer_bytes(),"strided reads expanded a compressed tile");
        let c=Samples::new([120,8],[46,37],4,&doc);
        doc.layers[0].visible=false;
        doc.layers[1].mask_enabled=false;
        compare(&c.reference(&doc),&c.lower(&doc,3));
        doc.layers[1].mask_enabled=true;
        doc.layers[1].mask_density=0;
        doc.layers[2].clip=true;
        compare(&c.reference(&doc),&c.lower(&doc,3));
        doc.layers[2].clip=false;
        doc.layers[2].group=true;
        doc.layers[1].parent=Some(3);
        compare(&c.reference(&doc),&c.lower(&doc,3));
    }
}

#[test]
fn skipped_rows_on_a_large_sheet_leave_no_gaps_or_implicit_opaque_pixels() {
    let doc=layers([65536,65536],Depth::Sixteen,true);
    let before=doc.stored_tiles();
    for step in [32,128,256,512] {
        let c=Samples::new([0,0],[128,128],step,&doc);
        let expected=c.reference(&doc);
        assert!(expected.iter().any(|v|v[3]==0));
        compare(&expected,&c.lower(&doc,3));
        compare(&plane_reference(c,&doc.layers[0].pixels),&c.plane(&doc.layers[0].pixels));
    }
    assert_eq!(doc.stored_tiles(),before);
}

#[test]
#[ignore="paired release CPU timing of synthetic substrate reads"]
fn paired_backdrop_strides() {
    use std::hint::black_box;
    const N:usize=21;
    for step in [2,4,16,128,256] {
        let size=[191,117];
        let sheet=[step*size[0]-1,step*size[1]-1];
        let doc=layers(sheet,Depth::Sixteen,step>=EDGE);
        let c=Samples::new([0,0],size,step,&doc);
        for planes in [1,3] {
            let run=|optimized| match (planes,optimized) {
                (1,false)=>plane_reference(c,&doc.layers[0].pixels),
                (1,true)=>c.plane(&doc.layers[0].pixels),
                (_,false)=>c.reference(&doc),
                (_,true)=>c.lower(&doc,3),
            };
            let mut times=[[0_u128;N];2];
            for i in 0..N+3 {
                let mut frames=[Vec::new(),Vec::new()];
                for k in [i%2,1-i%2] {
                    let at=Instant::now();
                    let words=black_box(run(black_box(k==1)));
                    let ns=at.elapsed().as_nanos();
                    if i>=3 {times[k][i-3]=ns;}
                    frames[k]=words;
                }
                compare(&frames[0],&frames[1]);
            }
            for set in &mut times {set.sort_unstable();}
            let [old,new]=times;
            println!("backdrop layers={planes} step={step} pixels={} n={N} reference_p50_ns={} optimized_p50_ns={} reference_p95_ns={} optimized_p95_ns={}",
                c.len(),old[N/2],new[N/2],old[19],new[19]);
        }
    }
}
