use super::*;
use tone::Knot;

pub(super) fn read_levels(p:&mut Slice<'_>,a:&mut Adjustment)->Option<()>{
    p.version(2)?;
    for v in a.values.chunks_exact_mut(5){
        for i in [0,2,3,4,1]{v[i]=p.n()? as f64;}
        v[1]/=100.;
    }
    // Remaining legacy channels and the optional Lvls extension are for
    // spot/CMYK data. The document reader accepts RGB or gray only.
    Some(())
}
pub(super) fn levels(p:&mut Pack,a:&Adjustment){
    p.n(2);
    for i in 0..62{
        if i==29{p.0.extend_from_slice(b"Lvls");p.n(3);p.n(62);}
        if i<4{
            let v=&a.values[5*i..5*i+5];
            let black=v[0].round().min(254.);
            p.append(&[black,v[2].round().max(black+1.),v[3],v[4],v[1]*100.]);
        }else{p.append(&[0.,255.,0.,255.,100.]);}
    }
}
fn channel(p:&mut Slice<'_>,table:bool)->Option<Vec<Knot>>{
    if table{
        return Some(p.take(256)?.iter().enumerate().map(|(i,n)|Knot{input:word(i as u8),output:word(*n)}).collect());
    }
    let count=p.n()? as usize;
    if !(2..=256).contains(&count){return None;}
    let mut out=Vec::with_capacity(count);
    for _ in 0..count{
        let output=word(u8::try_from(p.n()?).ok()?);
        let input=word(u8::try_from(p.n()?).ok()?);
        out.push(Knot{input,output});
    }
    Some(out)
}
pub(super) fn read(p:&mut Slice<'_>,a:&mut Adjustment)->Option<()>{
    let table=p.flag()?;
    let version=p.n()?;
    let map=p.big()?;
    match version{
        1=>{
            for i in 0..32{
                if map&(1<<i)!=0{
                    let c=channel(p,table)?;
                    if i<4{a.curves[i]=c;}
                }
            }
            if p.0.starts_with(b"Crv "){
                p.take(4)?;p.version(4)?;
                let count=p.big()?;
                if count>128{return None;}
                for _ in 0..count{
                    let i=usize::from(p.n()?);
                    let c=channel(p,table)?;
                    if i<4{a.curves[i]=c;}
                }
            }
        }
        4 if map<=4=>{
            for i in 0..map as usize{a.curves[i]=channel(p,table)?;}
        }
        _=>return None,
    }
    Some(())
}
pub(super) fn write(p:&mut Pack,a:&Adjustment){
    // Closely spaced 16-bit knots cannot always be represented by two
    // different byte coordinates. Export a sampled transfer function then.
    let table=a.curves.iter().any(|c|c.len()>19||c.windows(2).any(|s|byte(s[0].input)==byte(s[1].input)));
    p.byte(table);p.n(1);p.big(15);
    for extended in [false,true]{
        if extended{p.0.extend_from_slice(b"Crv ");p.n(4);p.big(4);}
        for (i,c) in a.curves.iter().enumerate(){
            if extended{p.n(i as u16);}
            if table{
                for i in 0..=255u8{
                    let output=tone::word(tone::curve(c,word(i)as f64));
                    p.0.push(byte(output));
                }
            }else{
                p.n(c.len()as u16);
                for v in c{p.n(byte(v.output)as u16);p.n(byte(v.input)as u16);}
            }
        }
    }
}
