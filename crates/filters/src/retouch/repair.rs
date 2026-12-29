//! Local healing and content-aware inpainting. The donor field and matching
//! buffers exist only for a bounded window around the target. All pixel
//! arithmetic stays in 16-bit document space until a write to an 8-bit page.
use super::*;
use mousedraw_canvas::Selection;
mod synthesis;
mod balance;
mod eye;
mod stroke;
pub(super) use stroke::RepairStroke;
#[cfg(test)] mod tests;

#[derive(Clone,Copy,Debug,PartialEq,Eq,Default)]
pub enum Method{#[default] Content,Nearby,Texture,Manual,Guided,Eye}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Default)]
pub enum Output{#[default] Current,New,Duplicate}
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Repair{
    pub method:Method,
    pub range:Range,pub ignore_adjust:bool,
    pub quality:u8,pub structure:u8,pub color:u8,pub diffusion:u8,
    pub rotation:u8,pub scale:bool,pub mirror:bool,pub seed:u64,
    pub texture_only:bool,pub replace:bool,pub map:Map,pub smooth:bool,
    pub white_eye:bool,pub pupil:u8,pub darken:u8,
    pub opacity:u16,pub blend:Blend,pub output:Output,
}
impl Default for Repair{
    fn default()->Self{
        Self{method:Method::Content,range:Range::All,ignore_adjust:false,
            quality:1,structure:5,color:5,diffusion:4,rotation:0,scale:false,mirror:false,seed:1,
            texture_only:false,replace:false,map:Map::default(),smooth:true,white_eye:false,pupil:50,darken:50,
            opacity:u16::MAX,blend:Blend::Normal,output:Output::Current}
    }
}
#[derive(Default)]
pub struct Repaired{
    pub pixels:Tiles,pub dirty:BTreeSet<Coord>,
    pub donors:usize,pub filled:usize,pub patches:usize,
}
const LARGE:&str="修复区域超出内存预算，请缩小取样或修复范围";
const EMPTY:&str="请用画笔或选区指定修复范围";
const MISSING:&str="附近没有可用的取样像素，请调整取样范围";
const UNSET:u32=u32::MAX;
struct Window{
    x:u32,y:u32,w:usize,h:usize,
    image:Vec<Color>,coverage:Vec<u16>,valid:Vec<u8>,
}
impl Window{
    fn index(&self,x:i32,y:i32)->Option<usize>{
        if x<0||y<0||x as usize>=self.w||y as usize>=self.h{return None}
        Some(y as usize*self.w+x as usize)
    }
    fn xy(&self,i:usize)->[i32;2]{[(i%self.w) as i32,(i/self.w) as i32]}
    fn neighbors(&self,i:usize)->impl Iterator<Item=usize>+'_{
        let [x,y]=self.xy(i);
        [(x-1,y),(x+1,y),(x,y-1),(x,y+1)].into_iter().filter_map(move|(u,v)|self.index(u,v))
    }
}
fn extent(doc:&Document,settings:Repair,rect:[u32;4],allowed:Option<&Selection>)->[u32;4]{
    let [mut x,mut y,mut end_x,mut end_y]=rect;
    let span=(end_x-x).max(end_y-y);
    let pad=match settings.method{
        Method::Manual=>5+(settings.diffusion.min(7)as u32*17).div_ceil(10),
        Method::Eye=>0,
        Method::Guided=>{
            for corner in [[x,y],[x,end_y],[end_x,y],[end_x,end_y]]{
                if let Some([u,v])=settings.map.at(corner.map(f64::from)){
                    x=x.min(u.floor()as u32);y=y.min(v.floor()as u32);
                    end_x=end_x.max(u.ceil()as u32);end_y=end_y.max(v.ceil()as u32);
                }
            }
            48
        }
        _=>(span*7/5).clamp(84,620),
    };
    let mut area=[x.saturating_sub(pad),y.saturating_sub(pad),end_x.saturating_add(pad).min(doc.width),end_y.saturating_add(pad).min(doc.height)];
    if let Some(s)=allowed&&s.base()==0&&let Some([l,t,r,b])=s.bounds(){
        area[0]=area[0].min(l);area[1]=area[1].min(t);area[2]=area[2].max(r);area[3]=area[3].max(b);
    }
    area
}
fn load(doc:&Document,settings:Repair,rect:[u32;4],mask:&Selection,allowed:Option<&Selection>,ctx:&Context)->Result<Window,String>{
    let [left,top,right,bottom]=rect;
    let w=(right-left)as usize;let h=(bottom-top)as usize;
    let r=Reference::from_doc(doc,doc.active,doc.edit_mask,settings.range,settings.ignore_adjust)?;
    let read=r;
    let mut out=Window{x:left,y:top,w,h,image:vec![CLEAR;w*h],coverage:vec![0;w*h],valid:vec![0;w*h]};
    for y in top..bottom{
        ctx.checkpoint()?;
        let mut x=left;
        while x<right{
            let n=tiles::span(x,right);
            let i=(y-top)as usize*w+(x-left)as usize;
            let samples=&mut out.image[i..i+n];
            read.row(x,y,samples);
            let selected=&mask.row(x,y)[..n];
            out.coverage[i..i+n].copy_from_slice(selected);
            let permitted=allowed.map(|a|a.row(x,y));
            for j in 0..n{
                out.valid[i+j]=u8::from(selected[j]==0&&samples[j][3]!=0&&permitted.is_none_or(|a|a[j]>=32768));
            }
            x+=n as u32;
        }
    }
    Ok(out)
}
fn duplicate(doc:&Document,settings:Repair,ctx:&Context)->Result<Tiles,String>{
    if settings.range==Range::Current&&!doc.edit_mask{return Ok(doc.active_layer().pixels.clone())}
    let source=Reference::from_doc(doc,doc.active,doc.edit_mask,settings.range,settings.ignore_adjust)?;
    let mut out=Tiles::default();
    for cy in 0..doc.height.div_ceil(EDGE){for cx in 0..doc.width.div_ceil(EDGE){
        ctx.checkpoint()?;
        let [w,h]=doc.tile_size([cx,cy]);
        let mut page=vec![CLEAR;PIXELS];
        for y in 0..h{
            let i=y as usize*SIDE;
            source.row(cx*EDGE,cy*EDGE+y,&mut page[i..i+w as usize]);
        }
        if doc.depth==Depth::Eight{for pixel in &mut page{*pixel=rgba16(rgba8(*pixel));}}
        if page.iter().any(|v|v[3]!=0){out.set([cx,cy],Tile::from_pixels(page).map(Arc::new));}
    }}
    Ok(out)
}
fn apply(doc:&Document,o:Repair,window:&Window,result:&[Color],out:&mut Repaired,ctx:&Context)->Result<(),String>{
    let mask=doc.edit_mask&&o.output==Output::Current;
    let layer=doc.active_layer();
    let lock=!mask&&o.output==Output::Current&&layer.alpha_lock;
    let empty=if mask{[0,0,0,layer.mask_default]}else{CLEAR};
    for y in 0..window.h{
        ctx.checkpoint()?;
        let gy=y as u32+window.y;
        let mut x=0;
        while x<window.w{
            let gx=window.x+x as u32;
            let n=(window.w-x).min((EDGE-gx%EDGE)as usize);
            let start=y*window.w+x;
            let key=tiles::coord(gx,gy);
            let row=&window.coverage[start..start+n];
            if row.iter().any(|&v|v>0){
                let old=out.pixels.tile(key);
                let off=tiles::offset(gx,gy);
                let mut temp=[CLEAR;SIDE];
                let mut changed=false;
                for i in 0..n{
                    let original=old.map_or(empty,|p|p.pixels()[off+i]);
                    let src=result[start+i];
                    let a=mul(row[i],o.opacity);
                    let mut value=if a==0||src[3]==0{original}
                        else if mask{
                            let v=0.30*src[0]as f64+0.59*src[1]as f64+0.11*src[2]as f64;
                            let k=mul(a,src[3])as f64/MAX;
                            [0,0,0,word(original[3]as f64*(1.-k)+v*k)]
                        }else if lock{
                            if original[3]==0{original}else{
                                let mut p=blend_at([original[0],original[1],original[2],65535],src,a,o.blend,gx+i as u32,gy);
                                p[3]=original[3];p
                            }
                        }else if o.method==Method::Eye&&o.output==Output::Current{
                            interpolate(original,[src[0],src[1],src[2],original[3]],mul(a,src[3]))
                        }else{blend_at(original,src,a,o.blend,gx+i as u32,gy)};
                    if value!=original&&doc.depth==Depth::Eight{value=rgba16(rgba8(value))}
                    if value!=original{changed=true;out.filled+=1;}
                    temp[i]=value;
                }
                if changed{
                    out.pixels.row_mut_with(gx,gy,doc.width,empty)[..n].copy_from_slice(&temp[..n]);
                    out.dirty.insert(key);
                }
            }
            x+=n;
        }
    }
    if out.filled==0{return Err("修复结果未改变任何像素，请调整取样与目标范围".into())}
    Ok(())
}
pub fn solve(doc:&Document,o:Repair,target:&Selection,allowed:Option<&Selection>,manual:Option<Reference>,budget:usize,ctx:&Context)->Result<Repaired,String>{
    ctx.checkpoint()?;
    if o.output==Output::Current{editable(doc)?;}
    if target.size()!=doc.dimensions()||allowed.is_some_and(|v|v.size()!=target.size()){return Err("修复范围与画布尺寸不符".into())}
    let bounds=target.bounds().ok_or(EMPTY)?;
    if o.method==Method::Guided&&o.map.at([0.;2]).is_none(){return Err("修补映射无效".into())}
    if o.method==Method::Eye&&doc.edit_mask{return Err("红眼校正需要 RGB 图层".into())}
    let region=extent(doc,o,bounds,allowed);
    let [l,t,r,b]=region;
    let n=((r-l)as usize).saturating_mul((b-t)as usize);
    let [x,y,u,v]=bounds;
    let mut pages=(u.div_ceil(EDGE)-x/EDGE)as usize*(v.div_ceil(EDGE)-y/EDGE)as usize;
    if o.output==Output::Duplicate&&(doc.edit_mask||o.range!=Range::Current){
        pages=doc.width.div_ceil(EDGE)as usize*doc.height.div_ceil(EDGE)as usize;
    }
    let bytes=pages.saturating_mul(tiles::BYTES).saturating_add(6<<20).saturating_add(n.saturating_mul(if o.method==Method::Eye{31}else{74}));
    if bytes>budget||n>u32::MAX as usize{return Err(LARGE.into())}
    let window=load(doc,o,region,target,allowed,ctx)?;
    let mut out=Repaired{donors:window.valid.iter().map(|&v|v as usize).sum(),..Default::default()};
    let result=match o.method{
        Method::Eye=>eye::correct(&window,o,ctx)?,
        Method::Manual=>{
            let mut sample=Sampler::new(manual.ok_or(NO_SOURCE)?,o.map,o.smooth)?;
            let mut reference=vec![CLEAR;n];
            out.donors=0;out.patches=1;
            for y in 0..window.h{
                ctx.checkpoint()?;
                for x in 0..window.w{
                    let p=sample.get((l+x as u32)as f64,(t+y as u32)as f64);
                    if p[3]>0{out.donors+=1}
                    reference[y*window.w+x]=p;
                }
            }
            if out.donors==0{return Err("取样源超出画布或全部透明".into())}
            if o.texture_only{balance::transfer(&window,o,&mut reference,ctx)?;}
            else if !o.replace&&o.color>0{balance::adapt(&window,o,&mut reference,None,ctx)?;}
            reference
        }
        _=>{
            if out.donors==0{return Err(MISSING.into())}
            let field=synthesis::search(&window,o,&mut out.patches,ctx)?;
            let mut colors=field.iter().map(|&idx|window.image.get(idx as usize).copied().unwrap_or(CLEAR)).collect::<Vec<_>>();
            if o.color>0&&!o.replace{balance::adapt(&window,o,&mut colors,Some(&field),ctx)?;}
            colors
        }
    };
    out.pixels=match o.output{
        Output::Current=>if doc.edit_mask{doc.active_layer().mask.clone().ok_or("未找到目标蒙版")?}else{doc.active_layer().pixels.clone()},
        Output::New=>Tiles::default(),
        Output::Duplicate=>duplicate(doc,o,ctx)?,
    };
    apply(doc,o,&window,&result,&mut out,ctx)?;
    Ok(out)
}
