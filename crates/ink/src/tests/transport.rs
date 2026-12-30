//! Actual drag masks, synthetic colours and sensor trajectories. The
//! timing comparison is opt-in and avoids data preparation and comparisons.
use super::*;
use std::time::Instant;

#[derive(Clone)]
struct Sheet {
    size:[u32;2],
    stride:usize,
    paint:Vec<Color>,
    back:Vec<Color>,
    selection:Option<Vec<u16>>,
    mask:bool,
    locked:bool,
}

impl Sheet {
    fn new([w,h]:[u32;2],opaque_under:bool)->Self {
        let plane=|under:bool| (0..w*h).map(|i| {
            let n=(i^(i>>15)).wrapping_mul(if under{30137}else{839});
            let alpha=if under&&opaque_under {65535} else {
                match i%8 {0=>0,1=>1,2=>65535,_=>n as u16}
            };
            [n.wrapping_mul(427) as u16,(i*71)as u16,(i*103)as u16,alpha]
        }).collect();
        Self {size:[w,h],stride:128,paint:plane(false),back:plane(true),
            selection:None,mask:false,locked:false}
    }
    fn segment(&self,x:u32,y:u32,chunk:usize)->std::ops::Range<usize>{
        let (x,w)=(x as usize,self.size[0]as usize);
        let start=y as usize*w+x;
        start..start+(chunk-x%chunk).min(w-x)
    }
}
impl Surface for Sheet {
    fn size(&self)->[u32;2]{self.size}
    fn row(&self,x:u32,y:u32)->&[Color]{&self.paint[self.segment(x,y,self.stride)]}
    fn row_mut(&mut self,x:u32,y:u32)->&mut[Color]{
        let r=self.segment(x,y,self.stride);
        &mut self.paint[r]
    }
    fn lower_row(&self,x:u32,y:u32)->Option<&[Color]>{
        Some(&self.back[self.segment(x,y,127)])
    }
    fn mask(&self,x:u32,y:u32)->Option<&[u16]>{
        self.selection.as_deref().map(|s|&s[self.segment(x,y,13)])
    }
    fn mask_paint(&self)->bool{self.mask}
    fn alpha_lock(&self)->bool{self.locked}
}

fn drag(sheet:&mut Sheet,b:&Brush,pts:&[InkPoint],mode:usize)->Vec<Dab>{
    let mut stroke=Stroke::new(b.clone(),Tool::Smudge,INK,373);
    if mode==0 { stroke=stroke.scalar_reference(); }
    if mode==1 { stroke=stroke.previous_pull(); }
    let mut dabs=Vec::new();
    for &p in &pts[..pts.len()-1] {
        stroke.push_into(p,sheet,&mut dabs);
    }
    stroke.finish_at_into(*pts.last().unwrap(),sheet,&mut dabs);
    dabs
}

fn brush(size:f32,lower:bool,blur:f32)->Brush{
    Brush { size,sample_lower:lower,smudge_strength:0.67,smudge_blur:blur,
        document_per_pixel:20.,..Brush::studio_default(Tool::Smudge) }
}

#[test]
fn absorbing_rows_equal_the_scalar_path_under_reversal_and_low_alpha() {
    let pts:Vec<_>=[(-3.,0.),(7.15,7.25),(39.6,16.1),(44.1,74.),(63.33,21.91),
        (59.,27.83),(2.,2.),(2.03,2.65),(13.5,19.49),(39.2,13.3)]
        .into_iter().enumerate().map(|(i,(x,y))|
            InkPoint::new(x,y,0.1+(i*11%9)as f32*0.11,i as u64*4167)).collect();
    for i in 0..14 {
        let mut original=Sheet::new([63,47],i%2!=0);
        if i%5==2 {
            original.selection=Some((0..63*47).map(|i|(i*1997)as u16).collect());
        }
        original.mask=i==3;
        original.locked=i==5;
        let mut b=brush([18.4,39.21,80.][i%3],i%4!=0,if i%3==0{0.84}else{0.});
        b.hardness=[0.,0.24,0.78,0.994][i%4];
        b.spacing=if i%3==1 {0.21}else{0.013};
        b.stabilization=0.;
        let mut expected=original.clone();
        let contacts=drag(&mut expected,&b,&pts,0);
        assert!(contacts.iter().any(|d|d.pickup.is_some()));
        for (mode,stride) in [(1,17),(2,9),(2,1),(2,54)] {
            let mut test=original.clone();
            test.stride=stride;
            let marks=drag(&mut test,&b,&pts,mode);
            assert_eq!(contacts,marks);
            let mismatch=test.paint.iter().zip(&expected.paint).position(|(a,b)|a!=b);
            assert_eq!(mismatch,None,"mask case {i}, mode {mode}, stride {stride}");
        }
    }
}

#[test]
#[ignore="manual release comparison over deterministic source rows"]
fn paired_smudge_benchmark() {
    let pts:Vec<_>=(0..50).map(|i|{
        let t=i as f32/49.;
        let a=t*std::f32::consts::TAU;
        InkPoint::new(338.+860.*t,384.+58.*a.sin()+12.6*(2.*a).cos(),
            0.12+0.76*(0.5*a).sin(),i*4167)
    }).collect();
    for (size,lower,blur,opaque) in [
        (74.,true,0.,true), (74.,true,0.,false), (74.,false,0.,true),
        (126.,true,0.75,true), (256.,true,0.,true), (512.,false,0.,false),
    ] {
        let b=brush(size,lower,blur);
        let original=Sheet::new([1536,768],opaque);
        let mut expected=original.clone();
        let marks=drag(&mut expected,&b,&pts,0);
        assert!(marks.iter().any(|d|d.pickup.is_some()));
        let mut grid=original.clone();
        let mut times:[Vec<u64>;2]=Default::default();
        for i in 0..11 {
            for j in 0..2 {
                let mode=(i+j)%2;
                grid.paint.copy_from_slice(&original.paint);
                let start=Instant::now();
                let out=drag(&mut grid,&b,&pts,mode+1);
                let ns=start.elapsed().as_nanos()as u64;
                assert_eq!(out,marks);
                assert!(grid.paint==expected.paint);
                if i!=0{times[mode].push(ns);}
            }
        }
        for (i,ns) in times.iter_mut().enumerate(){
            ns.sort_unstable();
            let path=["prior","current"][i];
            println!("smudge {size} {lower} {blur} {opaque} {path} {} {} {} {} {}",
                ns.len(),ns[4],ns[9],marks.len(),grid.paint.len());
        }
    }
}
