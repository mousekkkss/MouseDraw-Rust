//! Restricted tensor import, not an ONNX graph executor. The network is
//! built here, never from instructions, paths or operators in the file.
use super::*;
use std::collections::BTreeMap;
use half::f16;

pub const MAX_MODEL_BYTES:usize=32<<20;
const INVALID:&str="仅支持内置全部权重的 Real-ESRGAN x4 插画版 ONNX（6 个 RRDB、96 层卷积）";
const CORRUPT:&str="本机模型数据不完整或含有异常数值";
const EXT:&str="不支持外部权重、分段或稀疏张量，请选择自包含的本机 ONNX";
const MAX_FIELDS:usize=16384;

#[derive(Clone,Copy)]
struct Wire<'a>{key:u32,kind:u32,num:u64,block:&'a [u8]}
fn integer(src:&mut &[u8])->Result<u64>{
    let mut x=0;
    for shift in (0..=63).step_by(7){
        let (&v,tail)=src.split_first().ok_or(CORRUPT)?;
        *src=tail;
        if shift==63&&v>1{return Err(CORRUPT.into());}
        x|=u64::from(v&127)<<shift;
        if v<128{return Ok(x);}
    }
    Err(CORRUPT.into())
}
fn fields<'a>(mut raw:&'a[u8],mut f:impl FnMut(Wire<'a>)->Result<()>)->Result<()>{
    let mut n=0;
    while !raw.is_empty(){
        n+=1;
        if n>MAX_FIELDS{return Err(CORRUPT.into());}
        let tag=u32::try_from(integer(&mut raw)?).map_err(|_|CORRUPT)?;
        let key=tag>>3;
        let kind=tag&7;
        if key==0{return Err(CORRUPT.into());}
        let num=if kind==0{integer(&mut raw)?}else{0};
        let len=match kind{
            0=>0,1=>8,2=>usize::try_from(integer(&mut raw)?).map_err(|_|CORRUPT)?,5=>4,
            _=>return Err(CORRUPT.into()),
        };
        let (block,rest)=raw.split_at_checked(len).ok_or(CORRUPT)?;
        f(Wire{key,kind,num,block})?;
        raw=rest;
    }
    Ok(())
}

struct Tensor<'a>{
    dims:Vec<u32>,raw:&'a[u8],two:bool,
}
impl<'a> Tensor<'a>{
    fn parse(src:&'a[u8])->Result<(&'a str,Self)>{
        let mut dims=Vec::new();
        let mut kind=None;
        let mut name=None;
        let mut data=None;
        let mut push=|n:u64|->Result<()>{
            if dims.len()>=4||n==0||n>1024{return Err(INVALID.into());}
            dims.push(n as u32);
            Ok(())
        };
        fields(src,|v|{
            match (v.key,v.kind){
                (1,0)=>push(v.num)?,
                (1,2)=>{
                    let mut packed=v.block;
                    while !packed.is_empty(){push(integer(&mut packed)?)?;}
                },
                (2,0) if kind.is_none()=>kind=Some(v.num),
                (8,2) if name.is_none()&&!v.block.is_empty()&&v.block.len()<=128=>{
                    name=Some(std::str::from_utf8(v.block).map_err(|_|CORRUPT)?);
                },
                (9,2) if data.is_none()=>data=Some(v.block),
                (14,0) if v.num==0=>{},
                (3|13|14,_)=>return Err(EXT.into()),
                (12,2)|(16,2)=>{},
                _=>return Err(INVALID.into()),
            }
            Ok(())
        })?;
        let two=match kind{Some(10)=>true,Some(1)=>false,_=>return Err(INVALID.into())};
        let raw=data.ok_or(CORRUPT)?;
        let bytes=dims.iter().fold(if two{2usize}else{4},|n,&d|n.saturating_mul(d as usize));
        if bytes!=raw.len(){return Err(CORRUPT.into());}
        Ok((name.ok_or(CORRUPT)?,Self{dims,raw,two}))
    }
    #[inline]
    fn value(&self,i:usize)->Result<f32>{
        let v=if self.two{
            let at=i*2;
            f16::from_bits(u16::from_le_bytes([self.raw[at],self.raw[at+1]])).to_f32()
        }else{
            let at=i*4;
            f32::from_le_bytes([self.raw[at],self.raw[at+1],self.raw[at+2],self.raw[at+3]])
        };
        if v.is_finite()&&v.abs()<=1024.{Ok(v)}else{Err(CORRUPT.into())}
    }
}

fn extract<'a>(raw:&'a[u8],ctx:&Context)->Result<BTreeMap<&'a str,Tensor<'a>>>{
    let mut graph=None;
    fields(raw,|v|{
        if v.key==7{
            if v.kind!=2||graph.is_some(){return Err(CORRUPT.into());}
            graph=Some(v.block);
        }
        Ok(())
    })?;
    let mut tensors=BTreeMap::new();
    let mut conv=0usize;
    let mut nodes=0usize;
    fields(graph.ok_or(INVALID)?,|v|{
        match v.key{
            1=>{
                nodes+=1;
                if nodes>2048||v.kind!=2{return Err(INVALID.into());}
                pulse(ctx,nodes)?;
                let mut op=None;
                fields(v.block,|node|{
                    if node.key==4{
                        if node.kind!=2||op.is_some(){return Err(CORRUPT.into());}
                        op=Some(node.block);
                    }
                    Ok(())
                })?;
                conv+=usize::from(op.ok_or(INVALID)?==b"Conv");
            }
            5=>{
                ctx.checkpoint()?;
                if v.kind!=2||tensors.len()>=200{return Err(INVALID.into());}
                let (name,tensor)=Tensor::parse(v.block)?;
                if tensors.insert(name,tensor).is_some(){return Err(CORRUPT.into());}
            }
            15=>return Err(EXT.into()),
            _=>{},
        }
        Ok(())
    })?;
    if conv!=96||tensors.len()<192{return Err(INVALID.into());}
    Ok(tensors)
}

#[derive(Clone,Copy,Debug)]
pub(super) struct Conv{
    // Each offset counts four-component vectors. Channel groups also have
    // four components, with unused RGB lanes filled with zeros.
    pub inputs:u32,pub outputs:u32,pub kernel:u32,pub bias:u32,
}
pub(super) struct Weights{
    pub layers:Vec<Conv>,pub values:Vec<Rgba>,pub gain:f32,
}
pub(super) fn spec()->Vec<(String,usize,usize)>{
    let mut layers=Vec::with_capacity(96);
    layers.push(("conv_first".into(),3,64));
    for block in 0..6{
        for branch in 1..=3{
            for k in 1..=5{
                layers.push((format!("body.{block}.rdb{branch}.conv{k}"),32*(k+1),if k==5{64}else{32}));
            }
        }
    }
    for name in ["conv_body","conv_up1","conv_up2","conv_hr","conv_last"]{
        layers.push((name.into(),64,if name=="conv_last"{3}else{64}));
    }
    layers
}
pub(super) fn parse(bytes:&[u8],budget:usize,ctx:&Context)->Result<Weights>{
    ctx.checkpoint()?;
    if bytes.is_empty()||bytes.len()>MAX_MODEL_BYTES{return Err(INVALID.into());}
    let configs=spec();
    let length:usize=configs.iter().map(|(_,i,o)|(9*i.next_multiple_of(4)+1)*o.div_ceil(4)).sum();
    // CPU conversion, staging and resident device buffer can temporarily
    // coexist with the user's input. No output allocation before checks.
    left(budget,bytes.len()+length*3*size_of::<Rgba>()+(2<<20))?;
    let mut tensors=extract(bytes,ctx)?;
    let mut values=buffer(length,[0.;4])?;
    let mut layers=Vec::with_capacity(96);
    let mut cursor=0usize;
    for (name,ic,oc) in configs{
        ctx.checkpoint()?;
        let kernel=tensors.remove(format!("{name}.weight").as_str()).ok_or(INVALID)?;
        let bias=tensors.remove(format!("{name}.bias").as_str()).ok_or(INVALID)?;
        if kernel.dims!=[oc as u32,ic as u32,3,3]||bias.dims!=[oc as u32]{
            return Err(INVALID.into());
        }
        let inputs=ic.div_ceil(4);
        let outputs=oc.div_ceil(4);
        let first=cursor;
        cursor+=inputs*4*outputs*9;
        layers.push(Conv{inputs:inputs as u32,outputs:outputs as u32,kernel:first as u32,bias:cursor as u32});
        for out in 0..oc{
            values[cursor+out/4][out%4]=bias.value(out)?;
            for src in 0..ic{
                for tap in 0..9{
                    let pos=first+(tap*inputs*4+src)*outputs+out/4;
                    values[pos][out%4]=kernel.value((out*ic+src)*9+tap)?;
                }
            }
        }
        cursor+=outputs;
    }
    // Exporters may put the scalar residual gain and resize constants in
    // the initializer list. Their instructions are never interpreted.
    let mut gain=0.2;
    for (name,t) in tensors{
        if !name.starts_with("val_")||t.raw.len()>64{return Err(INVALID.into());}
        let count=t.raw.len()/if t.two{2}else{4};
        for j in 0..count{t.value(j)?;}
        if name=="val_4"&&count==1{
            gain=t.value(0)?;
            if (gain-0.2).abs()>1e-4{return Err(INVALID.into());}
        }
    }
    debug_assert_eq!(cursor,length);
    Ok(Weights{layers,values,gain})
}

#[cfg(test)]
mod tests;
