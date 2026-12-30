use super::*;
use blend::Edge;
use tone::Field;
mod resample;
const FILTERED:u32=1<<18;

#[derive(Clone)]
pub(crate) struct Matte {
    area:Area,
    values:Arc<Vec<u16>>,
}
impl Matte {
    pub fn read(data:&[u8],area:Area,legacy:bool,budget:usize,ctx:&Context)->Result<Self>{
        let image=Plane::decode(data,area,budget,ctx)?;
        let [w,h]=image.size();
        left(budget,image.bytes()+(w*h)as usize*2)?;
        let mut values=buffer((w*h)as usize,0u16)?;
        let mut opaque=legacy;
        for y in 0..h{
            tick(ctx,y)?;
            let mut x=0;
            while x<w{
                let src=image.pixels.row(x,y,w);
                for color in src{
                    opaque &= color[3]>=250*257;
                    values[(y*w+x)as usize]=color[3];
                    x+=1;
                }
            }
        }
        if opaque {
            for y in 0..h{
                tick(ctx,y)?;
                let mut x=0;
                while x<w{
                    let src=image.pixels.row(x,y,w);
                    for &[r,g,b,_] in src{
                        values[(y*w+x)as usize]=r.max(g).max(b);
                        x+=1;
                    }
                }
            }
        }
        Ok(Self{area,values:Arc::new(values)})
    }
    fn bytes(&self)->usize{self.values.len()*2}
    #[inline]
    pub fn at(&self,x:i32,y:i32)->u16{
        let dx=x-self.area[0];
        let dy=y-self.area[1];
        if dx<0||dy<0||dx>=self.area[2]||dy>=self.area[3]{return 0;}
        self.values[(dy*self.area[2]+dx)as usize]
    }
}

#[derive(Clone)]
struct Guard {
    strength:Matte,
    pixels:Plane,
}
#[derive(Clone)]
pub(crate) struct Layer {
    pub id:Arc<str>,
    frame:Area,
    src:Plane,
    positive:Option<Matte>,
    hidden:Option<Matte>,
    lock:Option<Guard>,
    tone:Option<Field>,
    edits:Option<Edits>,
    visible:bool,
    protected:bool,
    replace:bool,
    style:Blend,
    pub edge:Edge,
}

/// A compact 16-byte sample. Correction triples never reach -32768, so that
/// code is reserved for a hand-painted replacement (including an erasure).
pub(crate) type Cell=[u32;4];
pub(crate) const UNTOUCHED:Cell=[0,0,0,0];
#[inline]
pub(crate) fn pack(c:Color)->[u32;2]{
    [c[0] as u32 | ((c[1] as u32)<<16), c[2] as u32 | ((c[3] as u32)<<16)]
}
#[inline]
pub(crate) fn unpack(c:[u32;2])->Color {
    [c[0] as u16,(c[0]>>16)as u16,c[1]as u16,(c[1]>>16)as u16]
}
#[inline]
fn cell(c:Color,delta:[i16;3],mask:u16)->Cell{
    let [rg,ba]=pack(c);
    [rg,ba,delta[0]as u16 as u32|((delta[1]as u16 as u32)<<16),delta[2]as u16 as u32|((mask as u32)<<16)]
}

/// Shared fixed-point equation, also implemented in compose.wgsl.
#[inline]
pub(crate) fn shade(dst:Color,mut src:Cell,guard:Cell,paint:[u32;2],ax:u32,ay:u32,mut flags:u32)->Color {
    let opacity=flags as u16;
    if flags&FILTERED!=0&&flags&(1<<16)!=0{
        src=guard;
        flags&=!(1<<16);
    }
    if src[2]as u16==32768{
        return over(dst,unpack([src[0],src[1]]),opacity,false);
    }
    let amount=mul(mul(ax as u16,ay as u16),mul((src[3]>>16)as u16,opacity));
    if amount==0{return over(dst,unpack(paint),opacity,false);}
    let weight=(ax.max(ay)>>16)as u16;
    let color=corrected(src,guard,weight,flags);
    let replace=flags&(1<<17)!=0;
    if paint[1]>>16==0{return over(dst,color,amount,replace);}
    let ink=unpack(paint);
    let normal=mul(color[3],amount);
    let used=if replace{amount}else{normal};
    let manual=mul(ink[3],opacity).min(65535-used);
    let mixed=combine(color,ink,normal,manual);
    combine(dst,mixed,mul(dst[3],65535-used-manual),mixed[3])
}
#[inline]
fn corrected(src:Cell,guard:Cell,weight:u16,flags:u32)->Color{
    let mut color=unpack([src[0],src[1]]);
    if weight!=0 && color[3]!=0 {
        let changes=[src[2]as u16 as i16,(src[2]>>16)as u16 as i16,src[3]as u16 as i16];
        for k in 0..3{
            let d=changes[k];
            let change=mul(d.unsigned_abs(),weight);
            color[k]=if d<0{color[k].saturating_sub(change)}else{color[k].saturating_add(change)};
        }
    }
    if flags&(1<<16)!=0 {
        color=mix(color,unpack([guard[0],guard[1]]),(guard[3]>>16)as u16);
    }
    color
}

impl Layer {
    fn prepare(board:&Board,f:&Frame,c:&Candidate,base:&Plane,budget:usize,ctx:&Context)->Result<Self>{
        inside(f.area,board.size)?;
        inside(c.area,board.size)?;
        let style=Blend::read(board,f);
        style.validate()?;
        let src=Plane::decode(&c.data,c.area,budget,ctx)?;
        let mut room=left(budget,src.bytes())?;
        let mut mask=|m:&Option<Mask>,positive:bool|->Result<Option<Matte>>{
            let Some(mask)=m.as_ref().filter(|v|v.enabled) else{return Ok(None);};
            let area=if positive&&mask.extra["stretch"]==true{c.area}else{mask.area};
            inside(area,board.size)?;
            let result=Matte::read(&mask.data,area,positive,room,ctx)?;
            room=left(room,result.bytes())?;
            Ok(Some(result))
        };
        let positive=mask(&f.mask,true)?;
        let hidden=mask(&f.display_mask,false)?;
        let mut protected=false;
        let lock=if let (Some(m),Some(image))=(&f.lock_area,&f.lock_image){
            inside(m.area,board.size)?;
            protected=m.enabled;
            let strength=Matte::read(&m.data,m.area,false,room,ctx)?;
            room=left(room,strength.bytes())?;
            let pixels=Plane::decode(&image.data,m.area,room,ctx)?;
            room=left(room,pixels.bytes())?;
            Some(Guard{strength,pixels})
        }else{
            if f.lock_area.as_ref().is_some_and(|m|m.enabled){
                return Err("已启用保护，但缺少保护内容".into());
            }
            None
        };
        let tone=if f.extra["seamFix"]==true || f.extra["stackOnPreview"]==true{
            None
        }else{Field::build(base,&src,room,ctx)?};
        let replace=f.extra["removeBackground"].as_bool()
            .or_else(||board.settings["removeBackground"].as_bool()).unwrap_or(false);
        Ok(Self{id:Arc::from(f.id.as_str()),frame:f.area,src,positive,hidden,lock,tone,edits:None,
            visible:f.enabled,protected,replace,style,edge:Edge::new(style,board.size,c.area,f.area)})
    }

    fn bytes(&self)->usize{
        self.src.bytes()+self.positive.as_ref().map_or(0,Matte::bytes)
            +self.hidden.as_ref().map_or(0,Matte::bytes)
            +self.lock.as_ref().map_or(0,|l|l.strength.bytes()+l.pixels.bytes())
            +self.tone.as_ref().map_or(0,Field::bytes)
    }
    pub fn rect(&self)->Area {
        let a=self.src.area;
        let Some(edit)=&self.edits else{return a;};
        let b=edit.area();
        let x=a[0].min(b[0]);
        let y=a[1].min(b[1]);
        [x,y,(a[0]+a[2]).max(b[0]+b[2])-x,(a[1]+a[3]).max(b[1]+b[3])-y]
    }
    pub fn has_guard(&self)->bool{self.lock.is_some()}
    pub fn flags(&self)->u32 {
        let opacity=if self.visible{unit(self.style.opacity)}else{0};
        opacity as u32 | (u32::from(self.protected)<<16) | (u32::from(self.replace)<<17)
    }
    #[inline]
    fn coverage(&self,x:i32,y:i32)->u16{
        let coverage=self.positive.as_ref().map_or(65535,|m|m.at(x,y));
        self.hidden.as_ref().map_or(coverage,|m|mul(coverage,65535-m.at(x,y)))
    }
    #[inline]
    pub fn source(&self,x:i32,y:i32)->Cell{
        self.from_pixel(x,y,self.src.sample(x,y))
    }
    #[inline]
    fn from_pixel(&self,x:i32,y:i32,color:Color)->Cell{
        if let Some(c)=self.edits.as_ref().and_then(|e|e.color(x,y)){
            return cell(c,[i16::MIN,0,0],65535);
        }
        let [x0,y0,w,h]=self.src.area;
        let dx=x-x0;
        let dy=y-y0;
        if dx<0||dy<0||dx>=w||dy>=h{return UNTOUCHED;}
        let coverage=self.coverage(x,y);
        let delta=self.tone.as_ref().map_or([0;3],|t|t.sample(dx as u32,dy as u32));
        cell(color,delta,coverage)
    }
    #[inline]
    pub fn guard(&self,x:i32,y:i32)->Cell{
        if let Some(lock)=&self.lock {
            cell(lock.pixels.sample(x,y),[0;3],lock.strength.at(x,y))
        }else{UNTOUCHED}
    }
}

/// Clones keep all image planes, tone fields and coverage maps shared.
/// The identity changes only when pixels must be staged again.
#[derive(Clone)]
pub struct Scene {
    pub(crate) id:Arc<()>,
    pub(crate) layers:Vec<Layer>,
    pub(crate) size:[u32;2],
    base:Plane,
    depth:Depth,
}
impl Scene {
    pub fn prepare(board:&Board,base:Option<Plane>,depth:Depth,budget:usize,ctx:&Context)->Result<Self>{
        ctx.checkpoint()?;
        let size=board.size;
        checked_size(size)?;
        if board.boxes.len()>mousedraw_refine::MAX_BOXES{return Err(BOUNDS.into());}
        let mut room=left(budget,board.boxes.len()*1024)?;
        let base=if let Some(p)=base {
            if p.area!=full(size){return Err("精修底图与目标画布尺寸不符".into());}
            p.check()?;
            p
        }else{
            let p=base_plane(board,room,ctx)?;
            room=left(room,p.bytes())?;
            p
        };
        let mut layers:Vec<Layer>=Vec::new();
        let normal=board.boxes.iter().rev().filter(|f|f.extra["seamFix"]!=true);
        let seams=board.boxes.iter().filter(|f|f.extra["seamFix"]==true);
        for frame in normal.chain(seams) {
            if !frame.enabled||!frame.result{continue;}
            if frame.id.is_empty() || frame.id.len()>96 || layers.iter().any(|l|&*l.id==frame.id.as_str()){
                return Err("精修框编号重复或无效".into());
            }
            let layer=Layer::prepare(board,frame,frame.current().ok_or(MISSING)?,&base,room,ctx)?;
            room=left(room,layer.bytes())?;
            layers.push(layer);
        }
        ctx.checkpoint()?;
        Ok(Self{id:Arc::new(()),base,layers,size,depth})
    }

    pub fn base(&self)->&Plane{&self.base}
    pub fn size(&self)->[u32;2]{self.size}
    pub fn bytes(&self)->usize{self.layers.iter().fold(self.base.bytes(),|n,l|n.saturating_add(l.bytes()))}
    fn find(&self,id:&str)->Result<usize>{
        self.layers.iter().position(|l|&*l.id==id).ok_or_else(||MISSING.to_string())
    }
    pub fn set_blend(&mut self,id:&str,b:Blend)->Result<()>{
        b.validate()?;
        let i=self.find(id)?;
        let l=&mut self.layers[i];
        l.style=b;
        l.edge=Edge::new(b,self.size,l.src.area,l.frame);
        Ok(())
    }
    pub fn set_protected(&mut self,id:&str,enabled:bool)->Result<()>{
        let i=self.find(id)?;
        let l=&mut self.layers[i];
        if enabled&&l.lock.is_none(){return Err("当前精修框没有保护区域".into());}
        l.protected=enabled;
        Ok(())
    }
    pub fn set_visible(&mut self,id:&str,visible:bool)->Result<()>{
        let i=self.find(id)?;
        self.layers[i].visible=visible;
        Ok(())
    }
    /// Call before staging. Painting outside the candidate is kept as well.
    pub fn set_edits(&mut self,id:&str,edits:Option<Edits>)->Result<()>{
        let i=self.find(id)?;
        if let Some(e)=&edits {
            if e.size()!=self.size{return Err(BOUNDS.into());}
            inside(e.area(),self.size)?;
        }
        self.layers[i].edits=edits;
        self.id=Arc::new(());
        Ok(())
    }

    /// The layer's opacity is left to the document layer property. Edges,
    /// masks, toning and the protected region are already represented here.
    pub fn layer(&self,id:&str,budget:usize,ctx:&Context)->Result<Plane>{
        let l=&self.layers[self.find(id)?];
        let r=l.rect();
        let v=View{area:r,size:size_of_area(r)?,compare:None};
        self.paint(v,Some(l),budget,ctx)
    }
    pub fn render(&self,view:View,budget:usize,ctx:&Context)->Result<Plane>{
        self.paint(view,None,budget,ctx)
    }
    fn paint(&self,view:View,single:Option<&Layer>,budget:usize,ctx:&Context)->Result<Plane>{
        ctx.checkpoint()?;
        view.validate()?;
        inside(view.area,self.size)?;
        let [w,h]=view.size;
        let mut room=left(budget,cap(view.size).saturating_add(w as usize*8))?;
        let layers=single.map(std::slice::from_ref).unwrap_or(&self.layers);
        let mut spans=Vec::new();
        for layer in layers{
            let mut flags=layer.draw_flags(view);
            if single.is_some(){flags|=65535;}
            let Some([x,y,width,height])=view.projected(layer.rect())else{continue;};
            if flags as u16==0 {continue;}
            room=left(room,width as usize*4+128)?;
            let axis:Vec<_>=(x..x+width).map(|col|view.axis(0,col).edge(layer.edge,0)).collect();
            spans.push((layer,flags,x,y,y+height,axis));
        }
        let mut pixels=Tiles::default();
        let mut row=buffer(w as usize,CLEAR)?;
        let split=view.split();
        for y in 0..h {
            tick(ctx,y)?;
            if single.is_some(){row.fill(CLEAR);}else{
                self.base.read_row(view,y,ctx,|i,p|row[i]=p)?;
            }
            for (l,flags,x0,start,end,axis) in &spans{
                let cut=split.saturating_sub(*x0)as usize;
                if y<*start||y>=*end||cut>=axis.len(){continue;}
                let ay=view.axis(1,y).edge(l.edge,1);
                let x=*x0+cut as u32;
                l.read_row(view,y,x,(axis.len()-cut)as u32,ctx,|i,raw,lock,paint|{
                    let dst=&mut row[x as usize+i];
                    *dst=shade(*dst,raw,lock,paint,axis[cut+i],ay,*flags);
                })?;
            }
            if self.depth==Depth::Eight{for c in &mut row{*c=quantize(*c,self.depth);}}
            pixels.blit([0,y],[w,1],&row,w);
        }
        ctx.checkpoint()?;
        Ok(Plane{area:[view.area[0],view.area[1],w as i32,h as i32],pixels})
    }
}

/// Decode the embedded working background. For an independently prepared
/// or hand-painted background, pass the existing Plane to Scene::prepare.
pub fn base_plane(board:&Board,budget:usize,ctx:&Context)->Result<Plane>{
    ctx.checkpoint()?;
    let size=board.size;
    checked_size(size)?;
    let data=board.source.as_deref().ok_or("当前工程没有可供融合的底图")?;
    let mut plane=Plane::decode(data,full(size),budget,ctx)?;
    let room=left(budget,plane.bytes())?;
    if let Some(m)=&board.matte && board.settings["removeBackground"]==true && opaque(&plane,ctx)?{
        let matte=Matte::read(m,plane.area,true,room,ctx)?;
        for y in 0..size[1]{
            tick(ctx,y)?;
            let mut x=0;
            while x<size[0]{
                for pixel in plane.pixels.row_mut(x,y,size[0]){
                    pixel[3]=matte.at(x as i32,y as i32);
                    x+=1;
                }
            }
        }
    }
    ctx.checkpoint()?;
    Ok(plane)
}

/// An unflattened colour layer and a separate coverage mask for layered
/// export, both local to the candidate crop. The mask never includes the
/// candidate's intrinsic alpha or the layer's own opacity.
pub fn candidate_planes(board:&Board,base:&Plane,frame:&Frame,candidate:&Candidate,depth:Depth,
    budget:usize,ctx:&Context)->Result<(Plane,Plane)>{
    ctx.checkpoint()?;
    let size=board.size;
    checked_size(size)?;
    base.check()?;
    if base.area!=full(size){return Err(BOUNDS.into());}
    let l=Layer::prepare(board,frame,candidate,base,budget,ctx)?;
    let [x0,_,w,_]=candidate.area;
    let room=left(left(budget,l.bytes())?,w as usize*4)?;
    let xs:Vec<_>=(x0..x0+w).map(|x|l.edge.word(0,x)).collect();
    let mut row=i32::MIN;
    let mut ay=0;
    let colors=plane::generate(candidate.area,room,ctx,|x,y|{
        if y!=row{row=y;ay=l.edge.word(1,y);}
        let amount=(xs[(x-x0)as usize].max(ay)>>16) as u16;
        quantize(corrected(l.source(x,y),l.guard(x,y),amount,l.flags()),depth)
    })?;
    let mask=plane::generate(candidate.area,left(room,colors.bytes())?,ctx,|x,y|{
        if y!=row{row=y;ay=l.edge.word(1,y);}
        let amount=mul(xs[(x-x0)as usize]as u16,ay as u16);
        quantize([0,0,0,mul(amount,l.coverage(x,y))],depth)
    })?;
    Ok((colors,mask))
}

fn opaque(plane:&Plane,ctx:&Context)->Result<bool>{
    let [w,h]=plane.size();
    for y in 0..h{
        tick(ctx,y)?;
        let mut x=0;
        while x<w{
            let row=plane.pixels.row(x,y,w);
            if row.iter().any(|p|p[3]!=65535){return Ok(false);}
            x+=row.len()as u32;
        }
    }
    Ok(true)
}
