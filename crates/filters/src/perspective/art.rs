//! Immutable sources. Capturing a surface stores its homography and an
//! immutable reference to document pages rather than another full bitmap.
use super::*;
use mousedraw_canvas::Selection;

#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Area{pub min:Point,pub max:Point}
impl Area{
    pub fn new(a:Point,b:Point)->Result<Self,String>{
        let min=Point::new(a.x.min(b.x),a.y.min(b.y)).clamp();
        let max=Point::new(a.x.max(b.x),a.y.max(b.y)).clamp();
        if !a.finite()||!b.finite()||max.x-min.x<1e-6||max.y-min.y<1e-6{return Err("请在平面上拖出一个选框".into())}
        Ok(Self{min,max})
    }
    pub fn full()->Self{Self{min:CORNERS[0],max:CORNERS[2]}}
    pub fn point(self,q:Point)->Point{let d=self.max-self.min;self.min+Point::new(d.x*q.x,d.y*q.y)}
    pub fn inside(self,q:Point)->bool{q.x>=self.min.x&&q.x<=self.max.x&&q.y>=self.min.y&&q.y<=self.max.y}
}
#[derive(Clone)]
enum Mask{
    Selection(Selection),
    Layer{raster:Option<(Tiles,u16,u16)>,vector:Option<(Tiles,u16)>},
}
impl Mask{
    fn alpha(&self,x:u32,y:u32)->u16{
        match self{
            Self::Selection(s)=>s.value(x,y),
            Self::Layer{raster,vector}=>{
                let at=|t:&Tiles,base:u16|t.tile(tiles::coord(x,y)).map_or(base,|v|v.pixels()[tiles::offset(x,y)][3]);
                let a=raster.as_ref().map_or(u16::MAX,|(m,base,density)|u16::MAX-mul(u16::MAX-at(m,*base),*density));
                vector.as_ref().map_or(a,|(m,base)|mul(a,at(m,*base)))
            }
        }
    }
}
#[derive(Clone)]
pub enum Input{
    Pixels(String,Tiles,Coord),Layer(u64),Merged,Selection,Surface(Box<Plane>,Area),
}
#[derive(Clone)]
pub struct Texture{
    pub name:String,
    pub size:Point,
    sample:Arc<Reference>,
    mask:Option<Mask>,
    crop:[u32;4],
    surface:Option<(Transform,Area)>,
}
impl Texture{
    pub fn same_source(&self,other:&Self)->bool{Arc::ptr_eq(&self.sample,&other.sample)}
    pub fn capture(doc:&Document,input:Input,trim:bool,ctx:&Context)->Result<Self,String>{
        ctx.checkpoint()?;
        let mut mask=None;
        let mut surface=None;
        let mut crop=None;
        let mut candidates=BTreeSet::new();
        if trim{
            let mut collect=|pixels:&Tiles|{
                for (key,_) in pixels.iter(){candidates.insert(key);}
            };
            match &input{
                Input::Layer(id)=>if let Some(l)=doc.layer(*id){collect(&l.pixels)},
                Input::Pixels(_,pixels,_)=>collect(pixels),
                Input::Merged=>for layer in doc.layers.iter().filter(|l|l.visible&&!l.group){
                    ctx.checkpoint()?;collect(&layer.pixels);
                },
                _=>{}
            }
        }
        let merged=||Reference::from_doc(doc,doc.active,false,Range::All,false);
        let (sample,name)=match input{
            Input::Pixels(name,t,size)=>(Reference::pattern(t,size)?,name),
            Input::Merged=>(merged()?,"合并图像".into()),
            Input::Selection=>{
                let s=doc.selection.clone().ok_or("请先建立画布选区")?;
                crop=Some(s.bounds().ok_or("选区内没有可用像素")?);
                mask=Some(Mask::Selection(s));(merged()?,"画布选区".into())
            }
            Input::Layer(id)=>{
                let layer=doc.layer(id).ok_or("找不到原图层")?;
                let raster=layer.mask.as_ref().filter(|_|layer.mask_enabled&&layer.mask_density>0)
                    .map(|m|(m.clone(),layer.mask_default,layer.mask_density));
                let vector=mousedraw_canvas::vector_mask::for_layer(doc,layer).map(|(t,b)|(t.clone(),b));
                if raster.is_some()||vector.is_some(){mask=Some(Mask::Layer{raster,vector})}
                (Reference::from_doc(doc,id,false,Range::Current,false)?,layer.name.clone())
            }
            Input::Surface(p,a)=>{
                let map=p.transform()?;
                let rect=Area::new(a.min,a.max)?;
                let inside=CORNERS.map(|q|map.map(rect.point(q)).unwrap_or_default());
                if inside.iter().all(|q|q.x<0.)||inside.iter().all(|q|q.y<0.)||inside.iter().all(|q|q.x>=doc.width as f64)||inside.iter().all(|q|q.y>=doc.height as f64){
                    return Err("取样区域在画布之外".into())
                }
                let [width,height]=doc.dimensions();
                surface=Some((map,rect));
                return Ok(Self{name:format!("{} · 平面取样",p.name),size:p.metric(rect.max-rect.min),
                    sample:Arc::new(merged()?),mask:None,crop:[0,0,width,height],surface})
            }
        };
        let [w,h]=sample.size;
        let [l,t,r,b]=match crop{Some(q)=>q,None if trim=>trim_bounds(&sample,mask.as_ref(),candidates,ctx)?,_=>[0,0,w,h]};
        Ok(Self{name,size:Point::new((r-l)as f64,(b-t)as f64),crop:[l,t,r,b],sample:Arc::new(sample),mask,surface})
    }
    pub(super) fn reader(&self,fast:bool)->Result<Reader<'_>,String>{
        let s=Sampler::new((*self.sample).clone(),Map::default(),false)?;
        Ok(Reader{texture:self,sampler:if fast{s.sparse()}else{s}})
    }
}
fn trim_bounds(sample:&Reference,mask:Option<&Mask>,pages:BTreeSet<Coord>,ctx:&Context)->Result<[u32;4],String>{
    // No visible contribution exists outside an allocated colour page. The
    // mask and adjustment layer stack can remove coverage but never add it.
    let [w,h]=sample.size;let mut row=[CLEAR;SIDE];
    let (mut x0,mut y0,mut x1,mut y1)=(w,h,0,0);
    for key in pages{
        ctx.checkpoint()?;
        let [left,top]=key.map(|v|v.saturating_mul(EDGE));
        if left>=w||top>=h{continue}
        let right=(left+EDGE).min(w);let bottom=(top+EDGE).min(h);
        let width=(right-left)as usize;
        if x0<=left&&x1>=right&&y0<=top&&y1>=bottom{continue}
        for y in top..bottom{
            let row=&mut row[..width];sample.row(left,y,row);
            let present=|(i,c):(usize,&Color)|c[3]!=0&&mask.is_none_or(|m|m.alpha(left+i as u32,y)>0);
            if let Some((x,_))=row.iter().enumerate().find(|&v|present(v)){
                let end=row.iter().enumerate().rfind(|&v|present(v)).map(|(x,_)|x+1).unwrap_or(x+1);
                x0=x0.min(left+x as u32);y0=y0.min(y);x1=x1.max(left+end as u32);y1=y1.max(y+1);
            }
        }
    }
    if x0>=x1{return Err("来源中没有可见像素".into())}Ok([x0,y0,x1,y1])
}
pub(super) struct Reader<'a>{texture:&'a Texture,sampler:Sampler}
impl Reader<'_>{
    pub fn read(&mut self,q:Point,repeat:bool)->Color{
        let t=self.texture;
        let [l,top,r,b]=t.crop.map(f64::from);
        let world=t.surface.is_some();
        let xy=if let Some((m,area))=&t.surface{
            let Some(xy)=m.map(area.point(q))else{return CLEAR};xy
        }else{Point::new(l+q.x*(r-l),top+q.y*(b-top))};
        let (x,y)=(xy.x-0.5,xy.y-0.5);
        let (ix,iy)=(x.floor(),y.floor());let (dx,dy)=(x-ix,y-iy);
        let wrap=|v:f64,low:f64,high:f64|{
            if world{v}else if repeat{(v-low).rem_euclid(high-low)+low}else{v.clamp(low,high-1.)}
        };
        let mut p=[0.;4];
        for (u,v,w) in [(ix,iy,(1.-dx)*(1.-dy)),(ix+1.,iy,dx*(1.-dy)),(ix,iy+1.,(1.-dx)*dy),(ix+1.,iy+1.,dx*dy)]{
            if w<=0.{continue}
            let x=wrap(u,l,r);let y=wrap(v,top,b);
            let c=self.sampler.get(x,y);
            let alpha=t.mask.as_ref().map_or(c[3],|m|mul(c[3],m.alpha(x as u32,y as u32)))as f64*w;
            for k in 0..3{p[k]+=alpha*c[k]as f64}
            p[3]+=alpha;
        }
        if p[3]<0.5{return CLEAR}
        [word(p[0]/p[3]),word(p[1]/p[3]),word(p[2]/p[3]),word(p[3])]
    }
}
#[derive(Clone,Copy,PartialEq,Eq,Debug,Default)]
pub enum Fit{#[default] Contain,Cover,Stretch,Actual}
#[derive(Clone)]
pub struct Paste{
    pub texture:Texture,pub center:Point,pub extent:Point,pub angle:f64,
    pub flip:[bool;2],pub repeat:bool,pub opacity:f64,
}
impl Paste{
    pub fn new(p:&Plane,texture:Texture,fit:Fit)->Self{
        let mut item=Self{texture,center:Point::new(0.5,0.5),extent:CORNERS[2],angle:0.,flip:[false;2],repeat:false,opacity:1.};
        item.fit(p,fit);item
    }
    pub fn fit(&mut self,p:&Plane,fit:Fit){
        let t=self.texture.size;
        let a=p.width/t.x;let b=p.height/t.y;
        let scale=match fit{Fit::Actual=>1.,Fit::Contain=>a.min(b),Fit::Cover=>a.max(b),Fit::Stretch=>1.};
        self.extent=if fit==Fit::Stretch{CORNERS[2]}else{p.uv(t*scale)};
        self.center=Point::new(0.5,0.5);self.angle=0.;
    }
    pub fn location(&self,p:&Plane,q:Point)->Point{
        let d=q-Point::new(0.5,0.5);
        self.center+p.uv(p.metric(Point::new(d.x*self.extent.x,d.y*self.extent.y)).rotate(self.angle))
    }
    pub fn local(&self,p:&Plane,uv:Point)->Point{
        let d=p.uv(p.metric(uv-self.center).rotate(-self.angle));
        let adjust=|v:f64,f:bool|0.5+if f{-v}else{v};
        Point::new(adjust(d.x/self.extent.x,self.flip[0]),adjust(d.y/self.extent.y,self.flip[1]))
    }
    pub fn contains(&self,p:&Plane,uv:Point)->bool{self.repeat||self.local(p,uv).inside()}
}
#[derive(Clone,Copy,PartialEq,Eq,Default)]
pub enum Healing{#[default] Off,Luminosity,Full}
#[derive(Clone)]
pub enum Ink{Color,Erase,Clone{texture:Texture,offset:Point}}
#[derive(Clone)]
pub struct Trace{
    pub ink:Ink,pub color:Color,pub brush:Brush,pub seed:u64,pub healing:Healing,
    /// UV positions. Preserve the separate, possibly zero-pressure up packet.
    pub samples:Arc<Vec<InkPoint>>,pub up:InkPoint,pub clip:Option<Area>,
}
#[derive(Clone)]
pub enum Item{Paste(Box<Paste>),Paint(Box<Trace>)}
#[derive(Clone)]
pub struct Art{pub plane:String,pub item:Item}
#[derive(Clone,Default)]
pub struct Scene{
    pub book:Book,pub art:Vec<Arc<Art>>,
}
impl Scene{
    pub fn push(&mut self,id:String,item:Item)->Result<usize,String>{
        if self.art.len()>=512{return Err("一次操作最多保留 512 个绘制或贴图项目".into())}
        self.book.items.iter().find(|p|p.id==id).ok_or("平面不存在")?.editable()?;
        if let Item::Paint(t)=&item{
            let count=self.art.iter().fold(t.samples.len(),|n,a|match &a.item{Item::Paint(p)=>n.saturating_add(p.samples.len()),_=>n});
            if count>300_000{return Err("绘制样本过多，请先应用当前平面".into())}
        }
        let i=self.art.len();self.art.push(Arc::new(Art{plane:id,item}));Ok(i)
    }
    pub fn paste(&self,i:usize)->Option<&Paste>{if let Item::Paste(p)=&self.art.get(i)?.item{Some(p)}else{None}}
    pub fn paste_mut(&mut self,i:usize)->Option<&mut Paste>{
        if let Item::Paste(p)=&mut Arc::make_mut(self.art.get_mut(i)?).item{Some(p)}else{None}
    }
    pub fn remove_plane(&mut self){
        self.art.retain(|a|a.plane!=self.book.active);
        self.book.remove();
    }
}
