use super::*;

fn engines()->Vec<Engine>{
    let mut candidates=vec![Engine::Portable,Engine::native()];
    #[cfg(target_arch="x86_64")]
    {
        candidates.push(Engine::Sse2);
        candidates.push(Engine::Avx2);
    }
    #[cfg(target_arch="aarch64")]
    candidates.push(Engine::Neon);
    candidates
}

// Independent 64-bit reference, equivalent to the normal blend in the
// painting engine (including its final divide, after combining channels).
fn pixel(src:Pixel,bg:[u16;3])->Pixel{
    let full=65535u64;
    let a=full*full*u64::from(src[3]);
    let b=full*full*full-a;
    let c=|i:usize| ((u64::from(src[i])*a+u64::from(bg[i])*b+(a+b)/2)/(a+b)) as u16;
    [c(0),c(1),c(2),65535]
}
fn algebra(a:u16,b:u16,op:Coverage)->u16{
    let mul=|x:u16,y:u16| ((u64::from(x)*u64::from(y)+32767)/65535) as u16;
    match op{
        Coverage::Union=>a+mul(!a,b),
        Coverage::Subtract=>mul(a,!b),
        Coverage::Intersect=>mul(a,b),
    }
}
#[test]
fn every_alpha_matches_normal_blend_and_coverage(){
    let colors:Vec<_>=(0..=u16::MAX).map(|a|[!a,a.wrapping_mul(5753),a.rotate_left(7),a]).collect();
    let a:Vec<_>=colors.iter().map(|p|p[3]).collect();
    let b:Vec<_>=colors.iter().map(|p|p[1]).collect();
    for bg in [[0,0,0],[65535,65535,65535],[1,32768,65534],[53771,1699,14163]]{
        let gold:Vec<_>=colors.iter().map(|p|pixel(*p,bg)).collect();
        for engine in engines(){
            let mut result=colors.clone();
            engine.paper(&mut result,bg);
            for (i,(x,y))in gold.iter().zip(&result).enumerate(){assert_eq!(x,y,"{engine:?} alpha={i}");}
        }
    }
    for op in [Coverage::Union,Coverage::Subtract,Coverage::Intersect]{
        let mut result=vec![321;a.len()];
        for engine in engines(){
            engine.coverage(&a,&b,&mut result,op);
            for i in 0..a.len(){assert_eq!(result[i],algebra(a[i],b[i],op),"{engine:?} {op:?} alpha={i}");}
        }
    }
}

#[test]
fn unaligned_tails_and_guards(){
    let inputs=[0u16,1,257,4567,32767,32768,40123,65534,65535];
    let a:Vec<_>=inputs.iter().copied().cycle().take(211).collect();
    let b:Vec<_>=inputs.iter().copied().flat_map(|v|[v;9]).cycle().take(211).collect();
    for engine in engines(){
        for start in 0..16{
            for n in [0,1,2,3,4,5,7,8,9,15,16,17,31,32,33,81,127,128,129]{
                let span=start..start+n;
                let mut out=[0x5a5a;190];
                for op in [Coverage::Union,Coverage::Subtract,Coverage::Intersect]{
                    engine.coverage(&a[start..][..n],&b[3..][..n],&mut out[span.clone()],op);
                    for (i,&v) in out.iter().enumerate(){
                        let expected=if span.contains(&i){algebra(a[i],b[i-start+3],op)}else{0x5a5a};
                        assert_eq!(v,expected,"{engine:?} {op:?} {span:?} at {i}");
                    }
                }
                let mut rgba=vec![[0x3ab3;4];190];
                for i in span.clone(){rgba[i]=[a[i],b[i],65535,b[i+1]];}
                let input=rgba.clone();
                let bg=[30001,4876,0];
                engine.paper(&mut rgba[span.clone()],bg);
                for (i,&p) in rgba.iter().enumerate(){
                    assert_eq!(p,if span.contains(&i){pixel(input[i],bg)}else{input[i]},"{engine:?} {span:?} at {i}");
                }
            }
        }
    }
}
#[test]
#[should_panic]
fn reject_short_source_before_writing(){
    Engine::native().coverage(&[1;15],&[1;16],&mut [1;16],Coverage::Union);
}
