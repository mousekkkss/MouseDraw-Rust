//! Standalone cloud benchmark. Inputs and outputs are entirely synthetic.
//! Rust and the foreign functions receive the same batches and pixel layout.
#![deny(unsafe_op_in_unsafe_fn)]
#[path="../src/kernels/mod.rs"]
mod kernels;
mod filter;
use kernels::{Engine,Pixel,Coverage};
use std::{hint::black_box,time::Instant};

type MaskFn=unsafe extern "C" fn(*const u16,*const u16,*mut u16,i32);
type PaperFn=unsafe extern "C" fn(*mut u16,*const u16,i32);
type FilterFn=unsafe extern "C" fn(*const u16,*mut u16,*mut u32,i32,i32,i32);
unsafe extern "C" {
    fn cpp_mask(a:*const u16,b:*const u16,out:*mut u16,n:i32);
    fn cpp_over(dst:*mut u16,src:*const u16,n:i32);
    fn cpp_paper(rgba:*mut u16,rgb:*const u16,pixels:i32);
    fn cpp_filter(src:*const u16,dst:*mut u16,tmp:*mut u32,w:i32,h:i32,sharp:i32);
    #[cfg(lab_spmd)]
    fn spmd_mask(a:*const u16,b:*const u16,out:*mut u16,n:i32);
    #[cfg(lab_spmd)]
    fn spmd_over(dst:*mut u16,src:*const u16,n:i32);
    #[cfg(lab_spmd)]
    fn spmd_paper(rgba:*mut u16,rgb:*const u16,pixels:i32);
    #[cfg(lab_spmd)]
    fn spmd_filter(src:*const u16,dst:*mut u16,tmp:*mut u32,w:i32,h:i32,sharp:i32);
    #[cfg(lab_full)]
    fn run_halide(src:*const u16,dst:*mut u16,w:i32,h:i32,sharp:i32)->i32;
}

const BG:[u16;3]=[54781,1245,41630];
#[derive(Clone,Copy)]
enum Method{
    Rust(Engine),
    Extern(&'static str,MaskFn,PaperFn,PaperFn,FilterFn),
    #[cfg(lab_full)]
    Halide,
}
impl Method{
    fn all(filter:bool)->Vec<Self>{
        let mut list=vec![Self::Rust(Engine::Portable)];
        if !filter{
            #[cfg(target_arch="x86_64")]
            list.push(Self::Rust(Engine::Sse2));
            if !list.iter().any(|item|matches!(item,Self::Rust(engine) if *engine==Engine::native())){
                list.push(Self::Rust(Engine::native()));
            }
        }
        list.push(Self::Extern("Clang-SIMD",cpp_mask,cpp_paper,cpp_over,cpp_filter));
        #[cfg(lab_spmd)]
        list.push(Self::Extern("ISPC",spmd_mask,spmd_paper,spmd_over,spmd_filter));
        #[cfg(lab_full)]
        if filter{list.push(Self::Halide);}
        list
    }
    fn title(self)->String{
        match self{
            Self::Rust(e)=>format!("Rust-{e:?}"),
            Self::Extern(name,..)=>name.to_string(),
            #[cfg(lab_full)]
            Self::Halide=>"Halide-AOT".into(),
        }
    }
    fn mask(self,a:&[u16],b:&[u16],out:&mut[u16]){
        assert_eq!(a.len(),b.len());assert_eq!(a.len(),out.len());
        let n=i32::try_from(a.len()).unwrap();
        match self{
            Self::Rust(e)=>e.coverage(a,b,out,Coverage::Intersect),
            // SAFETY: n elements per span, disjoint output, C functions do not retain pointers.
            Self::Extern(_,f,..)=>unsafe{f(a.as_ptr(),b.as_ptr(),out.as_mut_ptr(),n)},
            #[cfg(lab_full)]
            Self::Halide=>unreachable!(),
        }
    }
    fn paper(self,out:&mut[Pixel]){
        let n=i32::try_from(out.len()).unwrap();
        assert!(n<=i32::MAX/4);
        match self{
            Self::Rust(e)=>e.paper(out,BG),
            // SAFETY: n complete interleaved pixels, plus three read-only background channels.
            Self::Extern(_,_,f,_,_)=>unsafe{f(out.as_mut_ptr().cast(),BG.as_ptr(),n)},
            #[cfg(lab_full)]
            Self::Halide=>unreachable!(),
        }
    }
    fn over(self,out:&mut[Pixel],src:&[Pixel]){
        let n=i32::try_from(out.len()).unwrap();
        assert_eq!(src.len(),out.len()); assert!(n<=i32::MAX/4);
        match self{
            Self::Rust(e)=>e.over(out,src),
            // SAFETY: each span contains n complete pixels, independent buffers.
            Self::Extern(_,_,_,f,_)=>unsafe{f(out.as_mut_ptr().cast(),src.as_ptr().cast(),n)},
            #[cfg(lab_full)]
            Self::Halide=>unreachable!(),
        }
    }
    fn filter(self,src:&[u16],out:&mut[u16],tmp:&mut[u32],w:usize,h:usize,sharp:bool){
        assert!(w>0&&h>0&&w<=16384&&h<=16384);
        assert_eq!(src.len(),w*h);assert_eq!(out.len(),w*h);assert!(tmp.len()>=5*w);
        match self{
            Self::Rust(_)=>filter::apply(src,out,tmp,w,h,sharp),
            // SAFETY: nonempty dense spans of w*h values and five scratch rows.
            Self::Extern(_,_,_,_,f)=>unsafe{f(src.as_ptr(),out.as_mut_ptr(),tmp.as_mut_ptr(),w as i32,h as i32,i32::from(sharp))},
            #[cfg(lab_full)]
            Self::Halide=>{
                // SAFETY: the AOT wrapper borrows these dense buffers for this call only.
                let status=unsafe{run_halide(src.as_ptr(),out.as_mut_ptr(),w as i32,h as i32,i32::from(sharp))};
                assert_eq!(status,0);
            }
        }
    }
}

fn data(n:usize)->Vec<u16>{
    let mut seed=0x5fa9_b29du32;
    (0..n).map(|i|{
        seed^=seed<<13;seed^=seed>>17;seed^=seed<<5;
        match i%31{0=>0,1=>65535,2=>32767,3=>32768,4=>1,5=>65534,_=>seed as u16}
    }).collect()
}
fn verify<T:Eq+std::fmt::Debug>(test:&str,m:Method,actual:&[T],expected:&[T]){
    assert_eq!(actual.len(),expected.len());
    if let Some((i,(a,b)))=actual.iter().zip(expected).enumerate().find(|(_,p)|p.0!=p.1){
        panic!("{} {test} mismatch at {i}: {a:?}, expected {b:?}",m.title());
    }
}

fn check_corners(){
    for (w,h) in [(1,1),(1,31),(2,2),(3,5),(4,3),(5,7),(6,8),(7,2),(9,17),(17,15),(127,129),(513,19)]{
        let n=w*h;
        let input=data(4*n+2);
        let a=&input[1..1+n];let b=&input[n+2..2*n+2];
        let gold:Vec<_>=a.iter().zip(b).map(|(&x,&y)|((u32::from(x)*u32::from(y)+32767)/65535) as u16).collect();
        let fg:Vec<_>=input[1..].chunks_exact(4).map(|v|[v[0],v[1],v[2],v[3]]).collect();
        let mut paper=fg.clone();Engine::Portable.paper(&mut paper,BG);
        for m in Method::all(false){
            let mut dst=vec![1317;n+2];m.mask(a,b,&mut dst[1..n+1]);
            verify("A16",m,&dst[1..n+1],&gold);assert_eq!((dst[0],dst[n+1]),(1317,1317));
            let mut pixels=vec![[431;4];n+2];pixels[1..n+1].copy_from_slice(&fg);
            m.paper(&mut pixels[1..n+1]);verify("paper",m,&pixels[1..n+1],&paper);
            assert_eq!((pixels[0],pixels[n+1]),([431;4],[431;4]));
        }
        for sharp in [false,true]{
            let gold=filter::reference(a,w,h,sharp);
            for m in Method::all(true){
                let mut dst=vec![8191;n+2];let mut scratch=vec![0xced1;w*5+2];
                m.filter(a,&mut dst[1..n+1],&mut scratch[1..1+w*5],w,h,sharp);
                verify("filter",m,&dst[1..n+1],&gold);
                assert_eq!((dst[0],dst[n+1]),(8191,8191));
                assert_eq!((scratch[0],scratch[5*w+1]),(0xced1,0xced1));
            }
        }
    }
    eprintln!("Borders, unaligned spans, independent full-convolution references and guards passed");
}

fn measure<T:Eq+std::fmt::Debug+Copy>(label:&str,w:usize,h:usize,initial:&[T],filter:bool,mut call:impl FnMut(Method,&mut[T])){
    #[allow(unused_mut)]
    let mut methods=Method::all(filter);
    #[cfg(target_arch="aarch64")]
    if label.starts_with("paper"){methods.push(Method::Rust(Engine::NeonWide));}
    let mut reference=initial.to_vec();
    call(methods[0],&mut reference);
    let mut out=initial.to_vec();
    let mut all=vec![vec![];methods.len()];
    // Same warm-up count. Rotate order within each round. Pre-touch and
    // reset the destination before timing. Each result remains observable.
    let rounds=if w*h>4_000_000{21}else{41};
    for r in 0..rounds+3{
        for step in 0..methods.len(){
            let i=(r+step)%methods.len();
            let method=methods[i];out.copy_from_slice(initial);
            let start=Instant::now();
            call(method,black_box(&mut out));
            black_box(&out);
            let ns=start.elapsed().as_nanos();
            if r==0||r==rounds+2{verify(label,method,&out,&reference);}
            if r>=3{all[i].push(ns);}
        }
    }
    for (method,mut times) in methods.iter().zip(all){
        times.sort_unstable();
        let p=|percent:usize|times[(times.len()*percent).div_ceil(100)-1] as f64/1000.;
        println!("{label}\t{w}\t{h}\t{}\t{rounds}\t{:.3}\t{:.3}\t{:.3}\t{:.1}",method.title(),p(50),p(95),p(100),w as f64*h as f64/p(50));
    }
}

fn main(){
    check_corners();
    if std::env::args().any(|v|v=="--verify-only"){return;}
    eprintln!("Features {:?}, single core, synthetic RGBA16 and coverage planes",Engine::native());
    println!("operation\twidth\theight\tengine\trounds\tp50_us\tp95_us\tmax_us\tMpix_s");
    for (w,h) in [(128,128),(569,273),(1920,1080),(3840,2160)]{
        let n=w*h;
        let input=data(n*4);
        let (a,b)=(&input[..n],&input[n..n*2]);
        let blank=vec![0u16;n];
        measure("intersection",w,h,&blank,false,|m,dst|m.mask(a,b,dst));
        let mut rgba:Vec<_>=input.chunks_exact(4).map(|p|[p[0],p[1],p[2],p[3]]).collect();
        let opaque=rgba.iter().map(|&[r,g,b,_]|[g,b,r,65535]).collect::<Vec<_>>();
        measure("over",w,h,&opaque,false,|m,dst|m.over(dst,&rgba));
        measure("paper",w,h,&rgba,false,|m,dst|m.paper(dst));
        for (i,p) in rgba.iter_mut().enumerate(){if i%128>7{*p=[0;4];}}
        measure("over-sparse",w,h,&opaque,false,|m,dst|m.over(dst,&rgba));
        measure("paper-sparse",w,h,&rgba,false,|m,dst|m.paper(dst));
        let mut rows=vec![0u32;w*5];
        for (sharp,name) in [(false,"binomial5"),(true,"sharpen5")]{
            measure(name,w,h,&blank,true,|m,dst|m.filter(a,dst,&mut rows,w,h,sharp));
        }
    }
}
