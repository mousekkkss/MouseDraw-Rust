//! Editable Photoshop adjustments and a small precision companion. The
//! companion is ignored when another editor changes the native adjustment.
use super::*;
use descriptor::{Field,Fields,Reader};
use extra::Block;
use mousedraw_canvas::effect;
use mousedraw_tone::{self as tone,Adjustment,Program};
use sha2::{Digest,Sha256};
use std::sync::Arc;
mod controls;
mod curves;
mod ramps;
#[cfg(test)]
mod tests;

const NATIVE:[&[u8;4];16]=[
    b"levl",b"curv",b"hue2",b"blnc",b"blwh",b"nvrt",b"brit",b"expA",b"vibA",
    b"phfl",b"mixr",b"clrL",b"post",b"thrs",b"grdm",b"selc",
];
const PRECISE:&[u8;4]=b"mDaj";
const LIMIT_EXACT:usize=1<<20;
const UNSUPPORTED:&str="有调整图层暂不能重建，已保留可用记录。请对照兼容合成图并保留原始文件";
const EDITED:&str="调整图层的附加精度记录缺失或已过时，已采用标准 PSD 参数";
const NATIVE_ONLY:&str="已将 Photoshop 调整参数转换为可编辑图层。算法或舍入可能不同，请核对兼容合成图";
const APPROX:&str="色彩匹配或替换使用三维查找表交换，其他软件可能出现细微色差。合成图保留当前外观";
const PREVIEW:&str="部分旧调整图层缺少可用参数，仅交换现有像素，请保留原始工程";
const CLUT:&str="颜色查找表过大，无法在当前内存预算内完整输出。请提高预算或改用合成图";
fn command(k:&[u8;4])->Option<u16>{
    if k==b"hue "{return Some(80);}
    NATIVE.iter().position(|key|*key==k).map(|i|78+i as u16)
}
fn key(cmd:u16)->Option<[u8;4]>{
    if matches!(cmd,94|95){return Some(*b"clrL");}
    Some(**NATIVE.get(cmd.checked_sub(78)? as usize)?)
}
fn managed(k:&[u8;4])->bool{command(k).is_some()||k==b"CgEd"||k==PRECISE}
fn check(primary:&Block,companion:Option<&Block>,payload:&[u8])->[u8;32]{
    let mut h=Sha256::new();
    for (k,d) in std::iter::once(primary).chain(companion){
        h.update(k);h.update((d.len()as u64).to_be_bytes());h.update(d);
    }
    h.update(payload);
    h.finalize().into()
}
fn complete(primary:&Block,companion:Option<&Block>,raw:&[u8],free:usize)->Option<Adjustment>{
    if !(36..=LIMIT_EXACT).contains(&raw.len())||raw.len()*5>free||&raw[..4]!=b"MDA1"
        ||raw[4..36]!=check(primary,companion,&raw[36..]){return None;}
    let a:Adjustment=serde_json::from_slice(&raw[36..]).ok()?;
    a.validate().ok()?;
    (key(a.command)?==primary.0).then_some(a)
}
pub(super) fn restore(l:&mut Layer,blocks:&mut Vec<Block>,b:&mut Budget<'_>)->Res<()>{
    let mut arr=blocks.iter().filter(|(k,_)|command(k).is_some());
    let mut modern=blocks.iter().filter(|(k,_)|k==b"CgEd");
    let cg=modern.next();
    let mut precise=blocks.iter().filter(|(k,_)|k==PRECISE);
    let exact=precise.next();
    let first=arr.next();
    if first.is_none()&&cg.is_none(){
        if exact.is_some(){b.preserve(UNSUPPORTED);}
        return Ok(());
    }
    if arr.next().is_some()||modern.next().is_some()||precise.next().is_some()
        ||l.group||effect::text(l)||effect::smart(l)||effect::vector(l){
        b.preserve(UNSUPPORTED);return Ok(());
    }
    let native=first.or(cg).ok_or(BAD)?;
    b.ctx.checkpoint()?;
    let private=exact.and_then(|(_,data)|complete(native,cg,data,b.free));
    let original=private.is_some();
    let decoded=private.or_else(||controls::read(native,cg,b.free));
    let Some(mut a)=decoded.filter(|a|a.validate().is_ok())else{b.preserve(UNSUPPORTED);return Ok(());};
    clean(&mut a);
    let data=serde_json::to_string(&a).map_err(|_|BAD)?;
    if data.len()+1024>b.free/2{b.preserve(UNSUPPORTED);return Ok(());}
    b.claim(data.len()+1024)?;
    if !original{b.preserve(if exact.is_some(){EDITED}else{NATIVE_ONLY});}
    l.metadata.insert(effect::ADJUSTMENT.into(),data.into());
    blocks.retain(|(k,d)|{
        if managed(k){b.free=b.free.saturating_add(d.len()+512);false}else{true}
    });
    Ok(())
}
fn clean(a:&mut Adjustment){
    if a.command!=89{a.cube=None;}
    if let Some(c)=a.cube.as_mut(){
        // Only a display title may survive, never a preset path.
        let name=c.name.rsplit(['\\','/',':']).next().unwrap_or("").chars().filter(|c|!c.is_control()).take(128).collect::<String>();
        if name!=c.name{Arc::make_mut(c).name=name;}
    }
}
pub(super) fn plan(l:&Layer,tags:&mut Vec<String>,b:&mut Budget<'_>)->Res<Vec<Block>>{
    if !effect::adjustment(l){return Ok(vec![]);}
    let Some(settings)=effect::compiled(l)else{b.warn(PREVIEW);return Ok(vec![]);};
    let cmd=settings.settings.command;
    let kind=key(cmd).ok_or(BAD)?;
    if matches!(cmd,94|95){b.warn(APPROX);}
    if kind==*b"clrL"&&b.free<6<<20{return Err(CLUT.into());}
    if b.free<512<<10{return Err(LIMIT.into());}
    let mut primary=controls::write(&settings,b.ctx)?;
    primary.resize(primary.len().next_multiple_of(4),0);
    let native=(kind,primary);
    let companion=(cmd==84).then(||controls::brightness(&settings.settings));
    let mut exact=(*settings.settings).clone();
    clean(&mut exact);
    let mut payload=serde_json::to_vec(&exact).map_err(|_|BAD)?;
    if payload.len()%2!=0{payload.push(b' ');}
    let seal=check(&native,companion.as_ref(),&payload);
    let mut out=vec![native];
    if let Some(block)=companion{out.push(block);}
    if payload.len()+36<=LIMIT_EXACT{
        let mut data=Vec::with_capacity(payload.len()+36);
        data.extend_from_slice(b"MDA1");data.extend_from_slice(&seal);data.extend_from_slice(&payload);
        out.push((*PRECISE,data));
    }else{b.warn("调整层的高精度参数过大，已写入标准 PSD 参数，请保留 MDS 正本");}
    b.claim(out.iter().map(|(_,data)|data.capacity()+128).sum())?;
    tags.retain(|s|extra::tag(s).is_none_or(|k|!managed(&k)));
    Ok(out)
}

struct Slice<'a>(&'a [u8]);
pub(super) fn sample_color(raw:&[u8])->Option<[u16;3]>{ramps::rgb(&mut Slice(raw))}
impl<'a> Slice<'a>{
    fn take(&mut self,n:usize)->Option<&'a [u8]>{
        let (a,b)=self.0.split_at_checked(n)?;self.0=b;Some(a)
    }
    fn n(&mut self)->Option<u16>{Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))}
    fn big(&mut self)->Option<u32>{Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))}
    fn signed(&mut self)->Option<f64>{Some(self.n()? as i16 as f64)}
    fn fill(&mut self,out:&mut [f64])->Option<()>{
        for n in out{*n=self.signed()?;}Some(())
    }
    fn flag(&mut self)->Option<bool>{Some(self.take(1)?[0]!=0)}
    fn version(&mut self,n:u16)->Option<()>{(self.n()?==n).then_some(())}
    fn fields(&self)->Option<Fields>{Some(Reader::new(self.0).descriptor()?.1)}
}
#[derive(Default)]
struct Pack(Vec<u8>);
impl Pack{
    fn n(&mut self,n:u16){self.0.extend_from_slice(&n.to_be_bytes());}
    fn big(&mut self,n:u32){self.0.extend_from_slice(&n.to_be_bytes());}
    fn signed(&mut self,n:f64){self.n(n.round()as i16 as u16);}
    fn append(&mut self,v:&[f64]){for &n in v{self.signed(n);}}
    fn byte(&mut self,v:bool){self.0.push(u8::from(v));}
    fn fields(&mut self,f:&Fields){descriptor::write(&mut self.0,"null",f);}
}
