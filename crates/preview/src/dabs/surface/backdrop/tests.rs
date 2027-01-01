use super::*;
mod compact;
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
fn two_clipped_layers_share_one_masked_source_alpha_across_the_last_truncated_cell() {
    let mut doc=Document::new(129,2,Depth::Sixteen).unwrap();
    for id in 2..=4 {doc.layers.push(Layer::empty(id,"synthetic"));}
    doc.active=4;
    let bottom=[4123,9111,37001,41719];
    let middle=[63811,50007,17803,52819];
    let top=[1827,10001,65111,52599];
    for (i,color) in [bottom,middle,top].into_iter().enumerate() {
        let layer=&mut doc.layers[i];
        for x in [127,128] {layer.pixels.row_mut(x,1,129)[0]=color;}
        layer.clip=i!=0;
    }
    let layer=&mut doc.layers[0];
    layer.opacity=57211;
    layer.fill_opacity=45105;
    layer.mask=Some(Tiles::default());
    layer.mask_default=41791;
    layer.mask_density=50103;
    let raster=layer.mask_strength(layer.mask_default);
    let mut vector=Selection::new(doc.dimensions(),51217);
    vector.row_mut(128,1)[0]=0;
    vector_mask::set(&mut doc,1,Some(&vector)).unwrap();
    // x=127 and clamped x=128 land on different pages. Both colour layers
    // use the very same coverage, even after compositing the first one.
    let base=mul(mul(mul(57211,45105),raster),51217);
    let alpha=mul(bottom[3],base);
    let over=|a,b,gain|blend_at(a,b,gain,Blend::Normal,127,1);
    let first=over([0;4],bottom,base);
    let second=over(first,middle,alpha);
    let correct=over(second,top,alpha);
    assert_ne!(correct,over(second,top,second[3]));
    let c=Samples::new([126,0],[2,1],2,&doc);
    assert_eq!(c.reference(&doc),vec![correct,[0;4]]);
    assert_eq!(c.lower(&doc,3),vec![correct,[0;4]]);
}

#[test]
fn clipped_sparse_stacks_reset_coverage_for_hidden_absent_or_unparented_sources() {
    for depth in [Depth::Eight,Depth::Sixteen] {
        let mut doc=layers([385,261],depth,false);
        doc.layers[1].clip=true;
        doc.layers[2].clip=true;
        let verify=|doc:&Document| {
            for step in [2,4,7,16,128,256,512] {
                let origin=[117,111];
                let size=[(doc.width-origin[0]).div_ceil(step),(doc.height-origin[1]).div_ceil(step)];
                let c=Samples::new(origin,size,step,doc);
                compare(&c.reference(doc),&c.lower(doc,doc.active_index().unwrap()));
            }
        };
        verify(&doc);
        doc.layers[0].clip=true;
        verify(&doc);
        let c=Samples::new([0,0],[12,12],16,&doc);
        assert!(c.lower(&doc,3).iter().all(|v| *v==[0;4]));
        doc.layers[0].clip=false;
        // A second source followed by another clipped layer reuses the
        // scratch plane. Hidden/blank pages must clear its entire history.
        doc.layers[2].clip=false;
        let mut last=Layer::empty(5,"synthetic");
        last.clip=true;
        last.pixels=doc.layers[0].pixels.clone();
        doc.layers.insert(3,last);
        verify(&doc);
        doc.layers[2].visible=false;
        verify(&doc);
        doc.layers[2].visible=true;
        doc.layers[2].opacity=0;
        verify(&doc);
        doc.layers[2].opacity=45313;
        doc.layers[2].pixels=Tiles::default();
        verify(&doc);
        doc.layers[2].pixels.set([1,1],Some(page(6)));
        verify(&doc);
        doc.layers[2].mask=Some(Tiles::default());
        doc.layers[2].mask_density=u16::MAX;
        doc.layers[2].mask_default=0;
        verify(&doc);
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

fn measure(name:&str,planes:u32,step:u32,n:usize,run:impl Fn(bool)->Vec<Color>) {
    use std::hint::black_box;
    const N:usize=21;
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
    println!("{name} layers={planes} step={step} pixels={n} n={N} reference_p50_ns={} optimized_p50_ns={} reference_p95_ns={} optimized_p95_ns={}",
        old[N/2],new[N/2],old[19],new[19]);
}

#[test]
#[ignore="paired release CPU timing of synthetic substrate reads"]
fn paired_backdrop_strides() {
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
            measure("backdrop",planes,step,c.len(),run);
        }
    }
}

#[test]
#[ignore="paired CPU timing of one base and two clipped layers"]
fn paired_backdrop_clip() {
    for step in [2,4,16,128,256] {
        let size=[191,117];
        let sheet=[step*size[0]-1,step*size[1]-1];
        let mut doc=layers(sheet,Depth::Sixteen,step>=EDGE);
        doc.layers[1].clip=true;
        doc.layers[2].clip=true;
        let c=Samples::new([0,0],size,step,&doc);
        measure("backdrop_clip",3,step,c.len(),|optimized|
            if optimized {c.lower(&doc,3)} else {c.reference(&doc)});
    }
}
