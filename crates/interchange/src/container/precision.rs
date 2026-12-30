//! Integer and floating-point TIFF samples. Decode strips / tiles in
//! source order, restore prediction first and transform orientation only
//! once. Work storage is bounded by a line or a small transposition band.
use super::*;
use mousedraw_canvas::Color;
use std::{cell::RefCell,sync::Arc};
mod directory;
mod stream;
#[cfg(test)]
mod tests;

const UNSUPPORTED:&str="TIFF 需要无符号 1、2、4、8、10、12、14、16 位或 32 位浮点灰度、RGB 图像。请先用原软件转换。";
const GRAY:&str="灰度 TIFF 已按内嵌灰度配置转换为 sRGB，原配置另存为附件。";
const WRONG:&str="TIFF 灰度与内嵌颜色配置不匹配。已保留通道值和原配置，请核对颜色。";
const MIB:usize=1<<20;
type Transform=Arc<moxcms::Transform16BitExecutor>;

/// A collection of small IFDs can point back to the same large strip or
/// describe large padded tiles. Charge work for the entire import, not just
/// for the current page or for the visible samples that survive clipping.
pub(super) struct Scope{
    len:u64,
    packed:u64,
    expanded:u64,
    chunks:usize,
}
impl Scope{
    pub(super) fn new(len:u64)->Self{
        Self{len,packed:len.saturating_mul(4).min(8u64<<30),expanded:8u64<<30,chunks:1<<20}
    }
    fn debit(&mut self,packed:u64,expanded:u64,chunks:usize)->Result<()>{
        let packed=self.packed.checked_sub(packed).ok_or(LIMIT)?;
        let expanded=self.expanded.checked_sub(expanded).ok_or(LIMIT)?;
        let chunks=self.chunks.checked_sub(chunks).ok_or(LIMIT)?;
        self.packed=packed;
        self.expanded=expanded;
        self.chunks=chunks;
        Ok(())
    }
}

struct Plan{
    size:[u32;2],photo:u32,bits:usize,samples:usize,planes:usize,little:bool,orientation:u32,
    predictor:u32,compression:u32,alpha:Option<usize>,associated:bool,floating:bool,
    ignored:bool,reverse:bool,palette:Vec<u32>,block:[u32;2],tiled:bool,across:u32,
    pieces:usize,pitch:usize,offsets:Vec<u32>,lengths:Vec<u32>,
}
#[derive(Default)]
struct Report{clipped:u64,invalid:u64}
fn claim(value:usize)->Result<Vec<u8>>{
    let mut data=Vec::new();
    data.try_reserve_exact(value).map_err(|_|LIMIT)?;
    data.resize(value,0);
    Ok(data)
}
fn charge(free:&mut usize,n:usize)->Result<()>{
    *free=free.checked_sub(n).ok_or(LIMIT)?;
    Ok(())
}

fn gray_transform(bytes:&[u8])->Option<Transform>{
    use moxcms::{ColorProfile,DataColorSpace,RenderingIntent,Layout,TransformOptions};
    if bytes.len()<132||&bytes[16..20]!=b"GRAY"||&bytes[36..40]!=b"acsp"
        ||!matches!(bytes[8],2|4)||!matches!(&bytes[20..24],b"XYZ "|b"Lab ")
        ||!matches!(&bytes[12..16],b"scnr"|b"mntr"|b"prtr"|b"spac"){return None;}
    let n=|i:usize|u32::from_be_bytes([bytes[i],bytes[i+1],bytes[i+2],bytes[i+3]])as usize;
    let size=n(0);
    let tags=n(128);
    if !(1..=1024).contains(&tags)||size>bytes.len()||bytes.len()-size>3||132+tags*12>size{return None;}
    let mut total=0usize;
    for k in 0..tags{
        let at=132+k*12;
        let offset=n(at+4);
        let len=n(at+8);
        if offset<132+tags*12||!offset.is_multiple_of(4)||offset>size||len<8||len>size-offset{return None;}
        total+=len;
        if total>PROFILE*8{return None;}
    }
    let p=ColorProfile::new_from_slice(bytes).ok()?;
    if p.color_space!=DataColorSpace::Gray{return None;}
    let options=TransformOptions{rendering_intent:RenderingIntent::RelativeColorimetric,
        prefer_fixed_point:false,allow_use_cicp_transfer:false,..Default::default()};
    p.create_transform_16bit(Layout::Gray,&ColorProfile::new_srgb(),Layout::Rgb,options).ok()
}
fn encode_srgb(value:f64)->f64{
    if value<=0.0031308{12.92*value}else{1.055*value.powf(1./2.4)-0.055}
}
fn word(value:f64)->u16{(value*65535.).round() as u16}
impl Report{
    fn finite(&mut self,v:u32)->f64{
        let f=f32::from_bits(v);
        if f.is_finite(){return f64::from(f);}
        self.invalid+=1;
        0.
    }
    fn display(&mut self,value:f64)->f64{
        if !(0.0..=1.0).contains(&value){self.clipped+=1;}
        value.clamp(0.,1.)
    }
}

impl Plan{
    fn target(&self)->[u32;2]{if self.orientation>=5{[self.size[1],self.size[0]]}else{self.size}}
    fn unpack(&self,raw:&mut [u8],plane:usize,values:&mut [u32]){
        let stride=self.samples/self.planes;
        let count=values.len()/self.planes;
        if self.reverse{for b in raw.iter_mut(){*b=b.reverse_bits();}}
        if self.predictor==3{
            // Floating-point prediction differences span consecutive byte
            // planes. The reconstructed planes are most-significant first.
            for i in stride..raw.len(){raw[i]=raw[i].wrapping_add(raw[i-stride]);}
        }
        let mut accumulator=0u32;
        let mut available=0;
        let mut at=0;
        let mut former=[0u32;16];
        for i in 0..count{
            let mut sample=match self.bits{
                32 if self.predictor==3=>{
                    u32::from_be_bytes([raw[i],raw[i+count],raw[i+count*2],raw[i+count*3]])
                }
                32=>{
                    let pos=i*4;
                    let bytes=[raw[pos],raw[pos+1],raw[pos+2],raw[pos+3]];
                    if self.little{u32::from_le_bytes(bytes)}else{u32::from_be_bytes(bytes)}
                }
                16=>{
                    let bytes=[raw[i*2],raw[i*2+1]];
                    u32::from(if self.little{u16::from_le_bytes(bytes)}else{u16::from_be_bytes(bytes)})
                }
                8=>u32::from(raw[i]),
                bits=>{
                    while available<bits{
                        accumulator=(accumulator<<8)|u32::from(raw[at]);
                        at+=1;
                        available+=8;
                    }
                    available-=bits;
                    (accumulator>>available)&((1u32<<bits)-1)
                }
            };
            if self.predictor==2{
                let previous=&mut former[i%stride];
                sample=(*previous+sample)&((1u32<<self.bits)-1);
                *previous=sample;
            }
            values[i*self.planes+plane]=sample;
        }
    }
    fn pixel(&self,values:&[u32],linear:bool,report:&mut Report)->Color{
        if self.floating{
            let a=if let Some(i)=self.alpha{
                let v=report.finite(values[i]);
                report.display(v)
            }else{1.};
            let mut channel=|i:usize|{
                let mut v=report.finite(values[i]);
                if self.associated{v=if a==0.{0.}else{v/a};}
                if self.photo==0{v=1.-v;}
                v=report.display(v);
                word(if linear{encode_srgb(v)}else{v})
            };
            if self.photo<2{
                let l=channel(0);
                return [l,l,l,word(a)];
            }
            return [channel(0),channel(1),channel(2),word(a)];
        }
        let max=(1u32<<self.bits)-1;
        let a=self.alpha.map_or(max,|i|values[i]);
        let alpha=((a*65535+max/2)/max) as u16;
        let channel=|k:usize|{
            let mut v=if self.photo==3{
                self.palette[values[0]as usize+(k<<self.bits)]
            }else{(values[k]*65535+max/2)/max};
            if self.associated{
                if a==0{v=0;}
                else if self.photo==3{
                    v=((u64::from(v)*u64::from(max)+u64::from(a/2))/u64::from(a)).min(65535) as u32;
                }else{
                    v=((values[k]*65535+a/2)/a).min(65535);
                }
            }
            if self.photo==0{65535-v as u16}else{v as u16}
        };
        if self.photo<2{let v=channel(0);[v,v,v,alpha]}else{[channel(0),channel(1),channel(2),alpha]}
    }
    fn place(&self,layer:&mut Layer,free:&mut usize,[x,y]:[u32;2],width:u32,band:&[Color])->Result<()>{
        let height=(band.len()/width as usize)as u32;
        let flip_x=matches!(self.orientation,2|3|6|7);
        let flip_y=matches!(self.orientation,3|4|7|8);
        let transpose=self.orientation>=5;
        let size=self.target();
        let [left,top,w,h]=if transpose{[y,x,height,width]}else{[x,y,width,height]};
        let start=if flip_x{size[0]-left-w}else{left};
        for j in 0..h{
            let dy=if flip_y{size[1]-1-top-j}else{top+j};
            bitmap::row(layer,w,[start as i32,dy as i32],size,free,|i|{
                let col=if flip_x{w as usize-1-i}else{i};
                let index=if transpose{col*width as usize+j as usize}else{j as usize*width as usize+col};
                band[index]
            })?;
        }
        Ok(())
    }
}

fn warning(notes:&mut Vec<String>,message:&str){
    if !notes.iter().any(|n|n==message){notes.push(message.into());}
}
pub(super) fn decode<R:std::io::BufRead+Seek>(
    mut src:R,layer:&mut Layer,page:Page,scope:&mut Scope,free:&mut usize,
    ctx:&Context,notes:&mut Vec<String>,
)->Result<bitmap::Stats>{
    let tag=signature(&mut src)?;
    let dpi=bitmap::density(&mut src,tag);
    let original=*free;
    let plan=directory::layout(&mut src,tag,scope,free,ctx)?;
    let raw=if let Some((at,n))=page.inks.profile&&n*2<=*free{
        src.seek(SeekFrom::Start(at)).map_err(err)?;
        let mut raw=claim(n)?;
        for piece in raw.chunks_mut(65536){ctx.checkpoint()?;src.read_exact(piece).map_err(err)?;}
        Some(raw)
    }else{None};
    let (icc,mut profile_note)=bitmap::profile(raw.as_deref(),free,page.skip_icc);
    if page.inks.profile.is_some()&&raw.is_none(){
        profile_note=Some("TIFF 颜色配置超出本次预算，未设为工作空间。请保留原件。");
    }
    drop(raw);
    let mut gray=None;
    if plan.photo<=1&&let Some(bytes)=icc.as_ref(){
        if profile_note.is_none(){profile_note=Some(WRONG);}
        let reserve=bytes.len()*16+4*MIB;
        if reserve<=*free/2&&let Some(transform)=gray_transform(bytes){
            charge(free,reserve)?;
            gray=Some(transform);
            profile_note=Some(GRAY);
        }
    }
    let linear=plan.floating&&icc.is_none()&&profile_note.is_none();
    let wide=plan.bits>8||plan.associated||!plan.palette.is_empty()||gray.is_some();
    let depth=if wide{Depth::Sixteen}else{Depth::Eight};
    let [tw,th]=plan.block;
    let line=tw as usize;
    let overhead=plan.planes*(160<<10)+plan.pitch+line*plan.samples*4+line*8;
    charge(free,overhead)?;
    let stripe=if plan.orientation<5{1}else{(*free/4/line/8).clamp(1,64)};
    charge(free,stripe*line*8)?;
    let retained=icc.as_ref().map_or(0,|v|v.len());
    let temporary=original-retained-*free;
    let mut bytes=claim(plan.pitch)?;
    let mut values=vec![0u32;line*plan.samples];
    let mut band=Vec::with_capacity(stripe*line);
    let mut report=Report::default();
    let mut gray_in=vec![0u16;if gray.is_some(){line}else{0}];
    let mut gray_out=vec![0u16;gray_in.len()*3];
    let source=RefCell::new(src);
    for piece in 0..plan.pieces{
        ctx.checkpoint()?;
        let x=piece as u32%plan.across*tw;
        let y=piece as u32/plan.across*th;
        let width=tw.min(plan.size[0]-x);
        let height=th.min(plan.size[1]-y);
        let rows=if plan.tiled{th}else{height};
        let mut planes=Vec::with_capacity(plan.planes);
        for p in 0..plan.planes{
            planes.push(stream::Reader::new(&source,&plan,p*plan.pieces+piece,ctx)?);
        }
        let mut top=0;
        for row in 0..rows{
            if row%8==0{ctx.checkpoint()?;}
            for (plane,reader) in planes.iter_mut().enumerate(){
                reader.row(&mut bytes)?;
                if row<height{plan.unpack(&mut bytes,plane,&mut values);}
            }
            if row>=height{continue;}
            let offset=band.len();
            for px in values.chunks_exact(plan.samples).take(width as usize){
                band.push(plan.pixel(px,linear,&mut report));
            }
            if let Some(transform)=&gray{
                let count=width as usize;
                for (v,p) in gray_in.iter_mut().zip(&band[offset..]){*v=p[0];}
                transform.transform(&gray_in[..count],&mut gray_out[..count*3]).map_err(err)?;
                for (p,rgb) in band[offset..].iter_mut().zip(gray_out.chunks_exact(3)){p[..3].copy_from_slice(rgb);}
            }
            if row+1==height||(row+1-top)as usize==stripe{
                plan.place(layer,free,[x,y+top],width,&band)?;
                band.clear();
                top=row+1;
            }
        }
        for reader in planes{reader.finish()?;}
    }
    *free+=temporary;
    if plan.floating{
        warning(notes,if linear{"浮点 TIFF 未标注颜色配置，按线性 sRGB 转为 16 位。请保留浮点原件。"}
            else{"浮点 TIFF 按来源通道及可用的颜色配置转换到 16 位。请保留浮点原件。"});
        if report.invalid!=0||report.clipped!=0{
            warning(notes,"TIFF 包含超出显示范围或非有限的样本，16 位图层已限幅，非有限值按零处理。");
        }
    }
    if plan.ignored{warning(notes,"TIFF 含附加采样通道。图层仅使用颜色和标记明确的透明通道，请保留原件。");}
    layer.metadata.insert("interchange.tiff.samples.v1".into(),serde_json::json!({
        "size":plan.size,"depth":plan.bits,"floating":plan.floating,"orientation":plan.orientation,
        "model":plan.photo,"planar":plan.planes>1,"associated":plan.associated,
        "alpha":plan.alpha,"clipped":report.clipped,"invalid":report.invalid,"linearSrgb":linear,
    }).to_string().into());
    Ok(bitmap::Stats{size:plan.target(),depth,dpi,icc,profile_note,native:wide||plan.ignored,animated:false})
}
