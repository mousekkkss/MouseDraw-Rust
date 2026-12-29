//! Synthetic, release-only PSD/PSB exercise. One 256 MiB capped temporary file,
//! 128 MiB per codec operation, 512 MiB process high-water guard on Linux.
//! Time the actual codec and filesystem separately. No cache eviction or
//! sampling of user data. Repetitions are sequential in the same process.
#![forbid(unsafe_code)]

use mousedraw_canvas::{self as canvas,Blend,Color,Depth,Document,EDGE,Layer,Tiles};
use mousedraw_psd::{self as psd,Format,Mode,CHANNELS_KEY};
use mousedraw_style::{Kind,Style};
use mousedraw_workset::Context;
use serde_json::{Value,json};
use std::{
    collections::BTreeMap,
    fs::{self,File,OpenOptions},
    io::{self,Seek,SeekFrom,Write},
    path::PathBuf,
    time::{Instant,SystemTime,UNIX_EPOCH},
};

type Result<T>=std::result::Result<T,Box<dyn std::error::Error>>;
const CODEC:usize=128<<20;
const MAX_FILE:u64=256<<20;
const RSS_MAX:u64=512<<20;
const MAX_SECONDS:u64=110;
const RUNS:usize=3;
const ONE:u16=u16::MAX;
const CASES:[(&str,[u32;2],Format,bool);3]=[
    ("4K",[3840,2160],Format::Psd,true),
    ("8K",[7680,4320],Format::Psd,false),
    ("16K",[16384,9216],Format::Psb,false),
];

fn peak()->Option<u64>{
    #[cfg(target_os="linux")]
    {
        let s=fs::read_to_string("/proc/self/status").ok()?;
        let line=s.lines().find(|line|line.starts_with("VmHWM:"))?;
        Some(line.split_whitespace().nth(1)?.parse::<u64>().ok()?*1024)
    }
    #[cfg(not(target_os="linux"))]
    {None}
}
fn guard(start:Instant)->Result<()>{
    if peak().is_some_and(|n|n>RSS_MAX){return Err("PSD benchmark exceeded peak memory budget".into());}
    if start.elapsed().as_secs()>=MAX_SECONDS{return Err("PSD benchmark exceeded time budget".into());}
    Ok(())
}
struct Cleanup(PathBuf);
impl Drop for Cleanup{
    fn drop(&mut self){let _=fs::remove_file(&self.0);}
}
// Drop the file handle before attempting removal, including on early errors.
struct Scratch{file:File,_cleanup:Cleanup,pos:u64}
impl Scratch{
    fn new()->Result<Self>{
        let stamp=SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let name=format!("md-psd-{}-{stamp}.tmp",std::process::id());
        let path=std::env::temp_dir().join(name);
        let file=OpenOptions::new().create_new(true).read(true).write(true).open(&path)?;
        Ok(Self{file,_cleanup:Cleanup(path),pos:0})
    }
}
impl Write for Scratch{
    fn write(&mut self,buf:&[u8])->io::Result<usize>{
        if buf.len()as u64>MAX_FILE-self.pos{return Err(io::Error::other("PSD file budget exceeded"));}
        let n=self.file.write(buf)?;
        self.pos+=n as u64;
        Ok(n)
    }
    fn flush(&mut self)->io::Result<()>{self.file.flush()}
}
impl Seek for Scratch{
    fn seek(&mut self,to:SeekFrom)->io::Result<u64>{
        let pos=self.file.seek(to)?;
        if pos>MAX_FILE{return Err(io::Error::other("PSD offset exceeds file budget"));}
        self.pos=pos;
        Ok(pos)
    }
}

// A full frame of detailed pigment at 4K, and a bounded detail study at
// 8K/16K. Vary low bits independently to catch accidental 8-bit conversion.
fn pigment(x:u32,y:u32)->Color{
    let mut v=x.wrapping_mul(1_103_515_245)^y.wrapping_mul(2_654_435_761);
    v=(v^(v>>16)).wrapping_mul(0x85eb_ca6b);
    let noise=v^(v>>13);
    let stripe=if (x/39+y/23)%2==0{9000}else{0};
    [
        (13260+stripe+(noise&4095)+(x*5+y*21)%29583)as u16,
        (7200+((noise>>9)&4095)+(x*9+y*3)%46517)as u16,
        (16400+stripe+((noise>>18)&4095)+(x*7+y*13)%26179)as u16,
        (37000+(noise%27000))as u16,
    ]
}
fn scene([w,h]:[u32;2],dense:bool)->Result<Document>{
    let mut d=Document::new(w,h,Depth::Sixteen)?;
    d.paper=dense.then_some([ONE;4]);
    let ink=d.active_mut();
    ink.name="Ink".into();
    // Two distant non-empty pages force a full-frame layer rectangle.
    ink.pixels.row_mut(0,0,w)[0]=[ONE;4];
    ink.pixels.row_mut(w-1,h-1,w)[0]=[791,1019,63001,0];
    for i in 1..=20u32{
        let x=i*w/21;
        let y=h/2+((i*553)%1350)-675;
        let r=12+i%16;
        for yy in y-r..=y+r{
            for xx in x-r..=x+r{
                let distance=xx.abs_diff(x).pow(2)+yy.abs_diff(y).pow(2);
                if distance<r*r{
                    let a=(r*r-distance)*63431/(r*r);
                    ink.pixels.row_mut(xx,yy,w)[0]=[61234,2451,21189,a as u16];
                }
            }
        }
    }
    let mut detail=Layer::empty(2,"Pigment");
    detail.blend=Blend::Multiply;
    detail.opacity=209*257;
    let (x0,y0,x1,y1)=if dense{(0,0,w,h)}else{(w/2-320,h/2-240,w/2+320,h/2+240)};
    for y in y0..y1{
        let mut x=x0;
        while x<x1{
            let row=detail.pixels.row_mut(x,y,x1);
            for (i,p) in row.iter_mut().enumerate(){*p=pigment(x+i as u32,y);}
            x+=row.len()as u32;
        }
    }
    let mut mask=Tiles::default();
    for y in h/2-32..h/2+32{
        for x in w/2-32..w/2+32{
            mask.row_mut_with(x,y,w,[0,0,0,ONE])[0][3]=((x%64)*947+y%37)as u16;
        }
    }
    detail.mask_default=ONE;
    detail.mask=Some(mask);
    let mut styled=Layer::empty(3,"Edge");
    styled.pixels.row_mut(EDGE-1,EDGE-1,w)[0]=[ONE;4];
    styled.fill_opacity=0;
    let mut style=Style::default();
    style.add(Kind::Stroke)?;
    style.items[0].size=7.;
    canvas::style::write(&mut styled,&style)?;
    let mut hidden=Layer::empty(4,"Reference");
    hidden.visible=false;
    hidden.pixels.row_mut(w-3,1,w)[0]=[123,61501,32192,ONE];
    d.layers.extend([detail,styled,hidden]);
    d.active=2;
    let mut spot=Tiles::default();
    spot.row_mut(1,0,w)[0][3]=31477;
    spot.row_mut(w-1,h-1,w)[0][3]=17777;
    d.planes.insert("spot".into(),spot);
    d.metadata.insert(CHANNELS_KEY.into(),r#"[{"name":"Coverage","plane":"spot"}]"#.into());
    d.validate()?;
    assert!(d.stored_tiles()*canvas::tiles::BYTES<96<<20);
    Ok(d)
}

fn same(a:&Tiles,b:&Tiles){
    assert_eq!(a.len(),b.len());
    for (key,tile) in a.iter(){
        assert!(b.tile(key).is_some_and(|t|t.pixels()==tile.pixels()),"page differs at {key:?}");
    }
}
fn check(doc:&Document,got:&Document,mode:Mode)->Result<()>{
    let [w,h]=doc.dimensions();
    assert_eq!(got.dimensions(),[w,h]);
    assert_eq!(got.depth,Depth::Sixteen);
    let names:Value=serde_json::from_str(&got.metadata[CHANNELS_KEY])?;
    assert_eq!(names[0]["name"],"Coverage");
    same(&doc.planes["spot"],&got.planes[names[0]["plane"].as_str().unwrap()]);
    if mode==Mode::Layers{
        assert_eq!(doc.paper,got.paper);
        assert_eq!(doc.active,got.active);
        assert_eq!(doc.layers.len(),got.layers.len());
        for (a,b) in doc.layers.iter().zip(&got.layers){
            assert_eq!((a.id,&a.name,a.blend,a.opacity,a.fill_opacity,a.visible),
                (b.id,&b.name,b.blend,b.opacity,b.fill_opacity,b.visible));
            same(&a.pixels,&b.pixels);
            assert_eq!(a.mask.is_some(),b.mask.is_some());
            if let Some(p)=&a.mask{
                assert_eq!(a.mask_default,b.mask_default);
                same(p,b.mask.as_ref().unwrap());
            }
        }
        let style=canvas::style::read(&got.layers[2])?.unwrap();
        assert_eq!(style.items[0].kind,Kind::Stroke);
        assert_eq!(style.items[0].size,7.);
    }else{
        assert_eq!(got.layers.len(),1);
        assert_eq!(got.paper,None);
        let p=&got.active_layer().pixels;
        if doc.paper.is_none(){
            assert!(p.len()<=doc.content_coords().len());
        }
        let mut points=vec![(0,0),(w-1,h-1),(EDGE,EDGE),(w-3,1),(w/2,h/2),(w/2-1,h/2+5)];
        for i in 1..=20u32{points.push((i*w/21,h/2+(i*553%1350)-675));}
        for (x,y) in points{
            let mut expected=canvas::sample(doc,x,y,true);
            let a=u32::from(expected[3]);
            if a==0{expected=[0;4];}
            else{
                for v in &mut expected[..3]{
                    let stored=!canvas::mul(!*v,a as u16);
                    *v=((u32::from(stored).saturating_sub(ONE as u32-a)*65535+a/2)/a)as u16;
                }
            }
            assert_eq!(p.pixel(x,y),expected,"merged pixel at {x}, {y}");
        }
    }
    Ok(())
}

#[derive(Default)]
struct Timings(BTreeMap<&'static str,Vec<f64>>);
impl Timings{
    fn record(&mut self,key:&'static str,at:Instant){
        self.0.entry(key).or_default().push(at.elapsed().as_secs_f64()*1e3);
    }
    fn report(self)->Value{
        Value::Object(self.0.into_iter().map(|(key,mut values)|{
            values.sort_by(f64::total_cmp);
            let n=values.len();
            let at=|p:usize|values[(p*n).div_ceil(100)-1];
            (key.into(),json!({"samples":n,"p50":at(50),"p95":at(95),"p99":at(99),
                "max":at(100),"sorted_ms":values}))
        }).collect())
    }
}
fn run(start:Instant,label:&str,size:[u32;2],f:Format,dense:bool)->Result<Value>{
    let doc=scene(size,dense)?;
    let mut timings=Timings::default();
    let ctx=Context::standalone();
    let mut file_bytes=None;
    let mut merged_pages=0;
    for _ in 0..RUNS{
        guard(start)?;
        let mut out=Scratch::new()?;
        let at=Instant::now();
        let warnings=psd::write(&mut out,&doc,f,CODEC,&ctx)?;
        timings.record("write",at);
        assert!(warnings.is_empty(),"{warnings:?}");
        let at=Instant::now();
        out.file.sync_data()?;
        timings.record("sync_data",at);
        let n=out.file.metadata()?.len();
        assert!(n>0&&n<=MAX_FILE);
        if let Some(last)=file_bytes.replace(n){assert_eq!(last,n);}
        let at=Instant::now();
        let head=psd::probe(&mut out.file)?;
        timings.record("probe",at);
        assert_eq!((head.format,[head.width,head.height],head.channels,head.depth),(f,size,5,Depth::Sixteen));
        for (mode,key) in [(Mode::Layers,"read_layers"),(Mode::Merged,"read_merged")]{
            guard(start)?;
            let at=Instant::now();
            let loaded=psd::read(&mut out.file,mode,CODEC,&ctx)?;
            timings.record(key,at);
            assert!(loaded.warnings.is_empty(),"{mode:?} {:?}",loaded.warnings);
            check(&doc,&loaded.doc,mode)?;
            if mode==Mode::Merged{merged_pages=loaded.doc.active_layer().pixels.len();}
        }
        guard(start)?;
    }
    Ok(json!({
        "label":label,"size":size,"format":format!("{f:?}"),"bits_per_channel":16,
        "layers":doc.layers.len(),"masks":1,"extra_alpha":1,"stroke_style":true,
        "sparse":!dense,"paper":doc.paper.is_some(),"stored_source_pages":doc.stored_tiles(),
        "merged_pages":merged_pages,"file_bytes":file_bytes,"checked":true,
        "process_peak_rss_bytes_to_date":peak(),"timings_ms":timings.report()
    }))
}
fn main()->Result<()>{
    let start=Instant::now();
    let mut cases=vec![];
    for (name,size,f,dense) in CASES{
        cases.push(run(start,name,size,f,dense)?);
    }
    let report=json!({
        "synthetic":true,"cache":"ordinary filesystem cache, no eviction",
        "limits":{"codec_bytes":CODEC,"single_temp_file_bytes":MAX_FILE,
            "linux_peak_rss_guard_bytes":RSS_MAX,"elapsed_guard_seconds":MAX_SECONDS},
        "samples_per_case":RUNS,"runs":cases,"elapsed_seconds":start.elapsed().as_secs_f64(),
        "process_peak_rss_bytes":peak()
    });
    fs::write("psd-report.json",serde_json::to_vec_pretty(&report)?)?;
    println!("{report}");
    Ok(())
}
