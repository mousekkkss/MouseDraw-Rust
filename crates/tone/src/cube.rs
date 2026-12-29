use super::{Rgb,MAX,word};
use serde::{Serialize,Deserialize};
use std::fmt::Write;
pub const MAX_CUBE_BYTES:usize=32_000_000;
const INVALID:&str="三维颜色查找表的尺寸、范围或数据无效";
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Cube {
    pub name:String,
    pub size:usize,
    pub pixels:Vec<Rgb>,
}
impl Cube{
    pub fn validate(&self)->Result<(),String>{
        if !(2..=33).contains(&self.size)||self.pixels.len()!=self.size.pow(3)||self.name.chars().count()>128{
            return Err(INVALID.into())
        }
        Ok(())
    }
    /// One output node per red-major sample. Inputs are normalized RGB.
    pub fn sample(&self,unit:[f64;3])->Rgb{
        if !(2..=100).contains(&self.size)||self.pixels.len()!=self.size.pow(3){return [0;3]}
        let n=self.size;
        let p=unit.map(|v|v.clamp(0.,1.)*(n-1) as f64);
        let base=p.map(|v|(v as usize).min(n-2));
        let [a,b,c]=std::array::from_fn(|i|p[i]-base[i] as f64);
        let j=base[0]+n*(base[1]+n*base[2]);
        let mut sum=[0.;3];
        for (z,wz) in [(0,1.-c),(n*n,c)]{
            for (y,wy) in [(0,1.-b),(n,b)]{
                for (x,wx) in [(0,1.-a),(1,a)]{
                    let source=self.pixels[j+z+y+x];
                    let w=wx*wy*wz;
                    for k in 0..3{sum[k]+=source[k] as f64*w}
                }
            }
        }
        sum.map(word)
    }
    pub fn read(text:&str,name:&str)->Result<Self,String>{
        if text.len()>MAX_CUBE_BYTES{return Err("查找表超过 32 MB".into())}
        let clean=name.chars().filter(|v|!v.is_control()).take(128).collect();
        let mut cube=Self{name:clean,size:0,pixels:Vec::new()};
        let mut lo=[0.;3];let mut hi=[1.;3];
        let triple=|s:&str|->Result<[f64;3],String>{
            let mut v=[0f64;3];
            let mut it=s.split_whitespace();
            for f in &mut v{
                *f=it.next().ok_or(INVALID)?.parse().map_err(|_|INVALID)?;
                if !f.is_finite()||f.abs()>1e9{return Err(INVALID.into())}
            }
            if it.next().is_some(){return Err(INVALID.into())}
            Ok(v)
        };
        for raw in text.trim_start_matches('\u{feff}').lines(){
            let line=raw.split('#').next().unwrap_or("").trim();
            if line.is_empty(){continue}
            let (head,rest)=line.split_once(char::is_whitespace).ok_or(INVALID)?;
            match head{
                "TITLE"=>{}
                "LUT_3D_SIZE" if cube.size==0=>{
                    let n:usize=rest.trim().parse().map_err(|_|INVALID)?;
                    if !(2..=100).contains(&n){return Err("仅支持 2 到 100 阶三维 CUBE".into())}
                    cube.size=n;cube.pixels.reserve_exact(n.pow(3));
                }
                "DOMAIN_MIN"=>lo=triple(rest)?,
                "DOMAIN_MAX"=>hi=triple(rest)?,
                _ if cube.size>=2&&cube.pixels.len()<cube.size.pow(3)=>{
                    cube.pixels.push(triple(line)?.map(|v|word(v*MAX)));
                }
                _=>return Err(INVALID.into())
            }
        }
        if cube.size<2||cube.pixels.len()!=cube.size.pow(3)||(0..3).any(|i|hi[i]<=lo[i]){return Err(INVALID.into())}
        if cube.size<=33&&lo==[0.;3]&&hi==[1.;3]{return Ok(cube)}
        let n=cube.size.min(33);
        let mut pixels=Vec::with_capacity(n.pow(3));
        for b in 0..n{for g in 0..n{for r in 0..n{
            let values=[r,g,b];
            let p=std::array::from_fn(|i|(values[i] as f64/(n-1) as f64-lo[i])/(hi[i]-lo[i]));
            pixels.push(cube.sample(p));
        }}}
        Ok(Self{name:cube.name,size:n,pixels})
    }
    pub fn write(&self)->Result<String,String>{
        self.validate()?;
        let mut dst=format!("TITLE \"MouseDraw\"\nLUT_3D_SIZE {}\n",self.size);
        for rgb in &self.pixels{
            let [r,g,b]=rgb.map(|v|v as f64/MAX);
            writeln!(dst,"{r:.8} {g:.8} {b:.8}").map_err(|_|INVALID)?;
        }
        Ok(dst)
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn cube_domain_and_16bit_reexport(){
        let mut cube=Cube{name:"素色".into(),size:2,pixels:vec![]};
        for i in 0..8{cube.pixels.push([if i&1==0{4}else{65534},if i&2==0{0}else{65535},if i&4==0{1}else{65532}])}
        let text=cube.write().unwrap();
        let read=Cube::read(&text,"素色").unwrap();
        assert_eq!(cube,read);
        assert_eq!(read.sample([0.5,0.5,0.5]),[32769,32768,32767]);
        let extended=Cube::read(&format!("DOMAIN_MAX 2 1 1\n{text}"),"测试").unwrap();
        assert_eq!(extended.pixels[1],[32769,0,1]);
        assert!(Cube::read("LUT_3D_SIZE 1000","").is_err());
        assert!(Cube::read("LUT_3D_SIZE 2\nNaN 0 0","").is_err());
    }
}
