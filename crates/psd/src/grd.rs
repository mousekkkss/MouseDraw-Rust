//! Photoshop GRD v5. The outer list can contain gradient folders.
use super::*;
use descriptor::{Field,Fields,Reader};
use mousedraw_fill::Ramp;
use styles::gradient;
const INVALID:&str="GRD 文件不完整或版本不受支持，请使用 Photoshop 5 版渐变预设";
const FULL:&str="GRD 一次最多可处理 512 组渐变或 16 MiB，请分批处理";
const CAP:usize=16<<20;

fn visit(f:&Fields,out:&mut Vec<Ramp>)->Result<(),String>{
    if let Some(v)=styles::object(f,"Grad").or_else(||f.contains_key("GrdF").then_some(f)){
        if out.len()>=512{return Err(FULL.into());}
        let mut r=gradient::parse(v).map_err(|e|e.0)?;
        if f.contains_key("gradientsInterpolationMethod")||f.contains_key("gs99"){r.method=gradient::method(f);}
        out.push(r);
    }else if let Some(Field::List(items))=f.get("GrdL"){
        for item in items{visit(styles::record(item).ok_or(INVALID)?,out)?;}
    }
    Ok(())
}
pub fn decode(raw:&[u8])->Result<Vec<Ramp>,String>{
    if raw.len()>CAP{return Err(FULL.into());}
    let mut reader=Reader::presets(raw.strip_prefix(b"8BGR\0\x05").ok_or(INVALID)?);
    let (_,dict)=reader.descriptor().ok_or(INVALID)?;
    let tail=reader.remaining();
    if !(tail.starts_with(b"8BIMphry")||tail.iter().all(|v|*v==0)){return Err(INVALID.into());}
    let mut result=Vec::new();
    visit(&dict,&mut result)?;
    if result.is_empty(){return Err(INVALID.into());}
    Ok(result)
}
pub fn encode(items:&[Ramp])->Result<Vec<u8>,String>{
    if !(1..=512).contains(&items.len()){return Err(FULL.into());}
    let mut rows=Vec::with_capacity(items.len());
    let mut fields=0usize;
    for source in items{
        if !gradient::representable(source){return Err(gradient::LOSS.into());}
        let mut r=source.clone();
        r.validate()?;
        fields+=32+12*r.colors.len()+5*r.opacity.len();
        if fields>=262144{return Err(FULL.into());}
        rows.push(Field::Object("Grdn".into(),Fields::from([
            ("Grad".into(),gradient::native(&r)),
            ("gradientsInterpolationMethod".into(),gradient::interpolation(r.method)),
        ])));
    }
    let mut bytes=b"8BGR\0\x05".to_vec();
    descriptor::write(&mut bytes,"null",&Fields::from([("GrdL".into(),Field::List(rows))]));
    if bytes.len()>CAP{return Err(FULL.into());}
    Ok(bytes)
}
#[cfg(test)]
mod tests{
    use super::*;
    use mousedraw_fill::{Link,Method,Model,Point,Type};
    #[test]
    fn gradient_preserves_fine_rgb_alpha_links_and_noise(){
        let mut a=Ramp::pair([16,3747,216],[212,98,4]);
        a.name="光".into();a.colors[1].link=Some(Link::Bg);
        a.colors[0].stop.mid=0.36;a.opacity[1].opacity=0.287;
        a.method=Method::Perceptual;
        let mut b=Ramp{style:Type::Noise,..Ramp::default()};
        b.noise.seed=i64::from(u32::MAX);b.noise.model=Model::Lab;
        b.noise.alpha=true;b.noise.min=[0.17,0.15,0.22];
        let raw=encode(&[a.clone(),b.clone()]).unwrap();
        assert!(raw.starts_with(b"8BGR\0\x05\0\0\0\x10"));
        let decoded=decode(&raw).unwrap();
        assert_eq!(decoded[0].colors[0].value(),[16,3747,216]);
        assert_eq!(decoded[0].colors[1].link,Some(Link::Bg));
        assert_eq!(decoded[0].method,a.method);
        assert!((decoded[0].opacity[1].opacity-0.287).abs()<1e-12);
        assert_eq!(decoded[1].noise.seed,b.noise.seed);
        assert_eq!(decoded[1].noise.model,Model::Lab);
        assert_eq!(decoded[1].noise.min,b.noise.min);
        assert!(decoded[1].noise.alpha);
        assert!(decode(&raw[..raw.len()-1]).is_err());
        b.noise.model=Model::Hsl;
        assert!(encode(&[b]).unwrap_err().contains("JSON"));
        a.colors[0].stop.curve.push(Point{x:0.4,y:0.2});
        assert!(encode(&[a]).unwrap_err().contains("JSON"));
    }
}
