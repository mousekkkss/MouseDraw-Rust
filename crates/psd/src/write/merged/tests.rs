use super::*;
use std::io::Cursor;
const CAP:usize=16<<20;

fn image(depth:Depth)->(Document,Tiles){
    let mut doc=Document::new(271,263,depth).unwrap();
    doc.paper=None;
    let mut spot=Tiles::default();
    for y in 0..128{
        for x in (0..271).step_by(128){
            for (i,p) in doc.active_mut().pixels.row_mut(x,y,271).iter_mut().enumerate(){
                let n=1+u64::from(y)*271+u64::from(x)+i as u64;
                let rgb=[n*41789,n*38771,n*19333,n*51723].map(|v|v as u16);
                *p=if depth==Depth::Eight{rgb.map(|v|word(byte(v)))}else{rgb};
            }
        }
    }
    doc.active_mut().pixels.row_mut(264,262,271)[0]=[20,30011,1733,13294];
    spot.row_mut(15,0,271)[0][3]=2441;
    spot.row_mut(269,261,271)[0][3]=61337;
    (doc,spot)
}
fn header(doc:&Document,f:Format)->Header{
    Header{width:doc.width,height:doc.height,format:f,depth:doc.depth,channels:5,grayscale:false}
}
fn stream(doc:&Document,spot:&Tiles,f:Format,cap:usize,cache:usize)->(usize,Vec<u8>){
    let mut sink=Cursor::new(Vec::new());
    let ctx=Context::standalone();
    let mut budget=Budget::new(cap,&ctx).unwrap();
    let mut out=Output::new(&mut sink).unwrap();
    let misses=run(&mut out,doc,header(doc,f),&[("Extra".into(),spot)],&mut budget,cache).unwrap();
    out.inner.flush().unwrap();
    drop(out);
    (misses,sink.into_inner())
}
fn check(doc:&Document,spot:&Tiles,f:Format,raw:&[u8]){
    let mut input=Input::new(Cursor::new(raw)).unwrap();
    let ctx=Context::standalone();
    let mut b=Budget::new(64<<20,&ctx).unwrap();
    let h=header(doc,f);
    let mut row=vec![[0;4];doc.width as usize];
    let mut count=0;
    channels::decode(&mut input,h,h.rectangle(),h.channels,&mut b,|c,y,line,_|{
        if c<4{mousedraw_canvas::sample_span(doc,0,y,true,&mut row);}
        for x in 0..doc.width{
            let expected=if c==4{spot.pixel(x,y)[3]}else{
                let p=row[x as usize];
                if c==3{p[3]}else{!mousedraw_canvas::mul(!p[c],p[3])}
            };
            let value=channels::value(line,x as usize,h.stride());
            let target=if h.stride()==1{word(byte(expected))}else{expected};
            assert_eq!(value,target,"channel {c} at {x} {y}");
        }
        count+=1;
        Ok(())
    }).unwrap();
    assert_eq!(count,h.height as usize*h.channels);
    assert_eq!(input.remaining(),0);
}

#[test]
fn full_cache_partial_cache_and_second_pass_are_byte_identical(){
    for (depth,f) in [(Depth::Eight,Format::Psd),(Depth::Sixteen,Format::Psb)]{
        let (d,spot)=image(depth);
        let (hits,reference)=stream(&d,&spot,f,CAP,CACHE_MAX);
        assert_eq!(hits,0);
        let (partial,some)=stream(&d,&spot,f,CAP,8192);
        let (misses,none)=stream(&d,&spot,f,CAP,0);
        assert!(partial>0&&partial<misses);
        assert_eq!(misses,3);
        assert!(some==reference);
        assert!(none==reference);
        check(&d,&spot,f,&reference);
    }
}
#[test]
fn unusual_paper_and_effects_cross_a_tile_boundary_once(){
    let mut d=Document::new(271,130,Depth::Sixteen).unwrap();
    d.paper=Some([11,19777,56789,33025]);
    let l=d.active_mut();
    l.pixels.row_mut(127,127,271)[0]=[65535;4];
    l.fill_opacity=0;
    let mut style=mousedraw_style::Style::default();
    style.add(mousedraw_style::Kind::Stroke).unwrap();
    style.items[0].size=7.;
    mousedraw_canvas::style::write(l,&style).unwrap();
    let spot=Tiles::default();
    let (_,cached)=stream(&d,&spot,Format::Psd,CAP,CACHE_MAX);
    let (_,replayed)=stream(&d,&spot,Format::Psd,CAP,0);
    assert!(cached==replayed);
    let tile=mousedraw_canvas::flatten_tile(&d,[1,1],true);
    assert_ne!(tile[0],d.paper.unwrap());
    let h=header(&d,Format::Psd);
    let mut input=Input::new(Cursor::new(replayed)).unwrap();
    let ctx=Context::standalone();
    let mut b=Budget::new(CAP,&ctx).unwrap();
    channels::decode(&mut input,h,h.rectangle(),h.channels,&mut b,|c,y,line,_|{
        if c<4&&y==128{
            assert_eq!(channels::value(line,128,2),matte(c,tile[0]));
            assert_eq!(channels::value(line,270,2),matte(c,d.paper.unwrap()));
        }
        Ok(())
    }).unwrap();
}
#[test]
fn sparse_sixteen_k_width_needs_no_full_row_of_tiles(){
    let mut d=Document::new(16384,33,Depth::Sixteen).unwrap();
    d.paper=None;
    d.active_mut().pixels.row_mut(16380,31,16384)[0]=[255,10019,44968,65535];
    let spot=Tiles::default();
    let (_,small)=stream(&d,&spot,Format::Psb,2<<20,0);
    let (_,roomy)=stream(&d,&spot,Format::Psb,32<<20,CACHE_MAX);
    assert!(small==roomy);
    assert!(small.len()<128<<10);
    check(&d,&spot,Format::Psb,&small);
}
