//! Inverse projection onto sparse RGBA16 pages. At a common boundary all
//! planes use the same four subpixel positions before coverage is resolved.
use super::*;
use super::atlas::Atlas;
use crate::liquify::SourcePixels;
use mousedraw_canvas::{Layer,MAX_LAYERS};

#[derive(Default,Clone,Copy,PartialEq,Eq)]
pub enum Quality{Nearest,Linear,#[default] Cubic,Detailed}
#[derive(Clone,Copy)]
pub struct Settings{
    pub mobile:bool,pub grid:bool,pub gauges:bool,pub clip:bool,pub blend:Blend,pub quality:Quality,
}
impl Default for Settings{
    fn default()->Self{Self{mobile:false,grid:false,gauges:false,clip:false,blend:Blend::Normal,quality:Quality::Cubic}}
}
const RESERVE:usize=15<<20;
struct Sheet{
    map:Transform,atlas:Atlas,edges:[(Point,Point,f64);4],
}
impl Sheet{
    fn near_edge(&self,q:Point)->bool{
        self.edges.iter().any(|(a,n,reach)|(q-*a).dot(*n).abs()<*reach)
    }
    fn sample(&self,q:Point,quality:Quality)->Color{
        let Some(uv)=self.map.hit(q)else{return CLEAR};
        let [w,h]=self.atlas.size;
        if quality==Quality::Nearest{return self.atlas.pixels.pixel(((uv.x*w as f64)as u32).min(w-1),((uv.y*h as f64)as u32).min(h-1))}
        let tex=SourcePixels::clamped(&self.atlas.pixels,[w,h],quality!=Quality::Linear);
        tex.sample(uv.x*w as f64-0.5,uv.y*h as f64-0.5)
    }
}
fn sheets(doc:&Document,scene:&Scene,visible:bool,size:Coord,mobile:bool,preview:bool,budget:&mut usize,ctx:&Context)->Result<Vec<Sheet>,String>{
    let sx=size[0]as f64/doc.width as f64;
    let sy=size[1]as f64/doc.height as f64;
    let planes=scene.book.items.iter().filter(|p|p.visible==visible&&scene.art.iter().any(|a|a.plane==p.id)).collect::<Vec<_>>();
    let count=planes.len();
    let mut out=Vec::with_capacity(count);
    for (index,p) in planes.into_iter().enumerate(){
        ctx.checkpoint()?;
        let points=p.points.map(|q|Point::new(q.x*sx,q.y*sy));
        let map=if preview{
            let Ok(m)=Transform::new(points)else{continue};m
        }else{p.transform()?};
        if map.bounds[1].x<0.||map.bounds[1].y<0.||map.bounds[0].x>=size[0]as f64||map.bounds[0].y>=size[1]as f64{continue}
        let remaining=(count-index).max(1);
        let allowance=if preview{(*budget/remaining).max(2*tiles::BYTES).min(*budget)}else{*budget};
        let dim=atlas::size(p,preview,mobile,allowance)?;
        let atlas=Atlas::render(doc,p,&scene.art,dim,preview,ctx)?;
        if atlas.pixels.is_empty(){continue}
        let edges=std::array::from_fn(|i|{
            let d=(points[(i+1)%4]-points[i]).normalized();
            (points[i],Point::new(d.y,-d.x),0.501*(d.x.abs()+d.y.abs()))
        });
        *budget=budget.checked_sub(atlas.pixels.len()*tiles::BYTES).ok_or(MEMORY)?;
        out.push(Sheet{map,atlas,edges});
    }
    Ok(out)
}
fn sample(sheets:&[&Sheet],xy:Point,quality:Quality,x:u32,y:u32)->Color{
    let fetch=|p|{
        let mut out=CLEAR;
        for sheet in sheets{
            let v=sheet.sample(p,quality);
            if v[3]>0{out=blend_at(out,v,65535,Blend::Normal,x,y)}
        }
        out
    };
    if quality!=Quality::Detailed&&!sheets.iter().any(|s|s.near_edge(xy)){return fetch(xy)}
    let mut accum=[0u64;4];
    for dx in [-0.25,0.25]{for dy in [-0.25,0.25]{
        let v=fetch(xy+Point::new(dx,dy));
        for k in 0..3{accum[k]+=v[k]as u64*v[3]as u64}
        accum[3]+=v[3]as u64;
    }}
    let a=accum[3];
    if a<2{return CLEAR}
    let ch=|i:usize|((accum[i]+a/2)/a)as u16;
    [ch(0),ch(1),ch(2),((a+2)/4)as u16]
}
fn project(sheets:&[Sheet],size:Coord,depth:Depth,quality:Quality,budget:usize,ctx:&Context)->Result<Tiles,String>{
    let mut output=Tiles::default();
    if sheets.is_empty(){return Ok(output)}
    // At most 48 surfaces. Each destination page needs one bit per face.
    // Project only occupied UV pages, padded by the interpolation support.
    // A tiny pen mark on a large empty plane never visits a full image.
    let [cols,rows]=size.map(|n|n.div_ceil(EDGE)as usize);
    let mut touched=vec![0u64;cols*rows];
    for (index,sheet) in sheets.iter().enumerate(){
        let [w,h]=sheet.atlas.size;
        let bit=1u64<<index;
        for ([cx,cy],tile) in sheet.atlas.pixels.iter(){
            ctx.checkpoint()?;
            if tile.rows().flatten().all(|v|v[3]==0){continue}
            let range=|cell:u32,n:u32|[(cell*EDGE).saturating_sub(2)as f64/n as f64,((cell+1)*EDGE+2).min(n)as f64/n as f64];
            let (xs,ys)=(range(cx,w),range(cy,h));
            let mut low=Point::new(f64::INFINITY,f64::INFINITY);let mut high=Point::default();
            for x in xs{for y in ys{
                let q=sheet.map.map(Point::new(x,y)).ok_or(INVALID)?;
                low.x=low.x.min(q.x);low.y=low.y.min(q.y);high.x=high.x.max(q.x);high.y=high.y.max(q.y);
            }}
            let [x0,y0]=[low.x as usize/SIDE,low.y as usize/SIDE];
            let [x1,y1]=[(high.x.ceil()as usize).div_ceil(SIDE).min(cols),(high.y.ceil()as usize).div_ceil(SIDE).min(rows)];
            for y in y0..y1{for x in x0..x1{touched[y*cols+x]|=bit;}}
        }
    }
    for (i,bits) in touched.into_iter().enumerate(){
        if bits==0{continue}
        let key=[(i%cols)as u32,(i/cols)as u32];
        ctx.checkpoint()?;
        let [x0,y0]=key.map(|n|n*EDGE);
        let [w,h]=[(size[0]-x0).min(EDGE),(size[1]-y0).min(EDGE)];
        let group=sheets.iter().enumerate().filter_map(|(i,s)|((bits>>i)&1!=0).then_some(s)).collect::<Vec<_>>();
        let mut page:Option<Vec<Color>>=None;
        for j in 0..h{
            if j%8==0{ctx.checkpoint()?}
            let y=y0+j;
            for i in 0..w{
                let x=x0+i;
                let mut v=sample(&group,Point::new(x as f64+0.5,y as f64+0.5),quality,x,y);
                if depth==Depth::Eight{v=rgba16(rgba8(v))}
                if v[3]==0{continue}
                if page.is_none()&&(output.len()+1)*tiles::BYTES>budget{return Err(MEMORY.into())}
                page.get_or_insert_with(||vec![CLEAR;PIXELS])[j as usize*SIDE+i as usize]=v;
            }
        }
        if let Some(v)=page{output.set(key,Tile::from_pixels(v).map(Arc::new));}
    }
    Ok(output)
}
/// A bounded composite thumbnail. The owning dialog keeps this cache only
/// while the source document revision, layer and selection still match.
#[derive(Clone)]
pub struct Backdrop{size:Coord,pixels:Arc<Vec<Color>>}
impl Backdrop{
    fn make(doc:&Document,size:Coord,ctx:&Context)->Result<Self,String>{
        let [w,h]=size;
        let mut pixels=Vec::with_capacity(w as usize*h as usize);
        let source=Reference::from_doc(doc,doc.active,false,Range::All,false)?;
        if size==doc.dimensions(){
            pixels.resize(w as usize*h as usize,CLEAR);
            for (y,line)in pixels.chunks_exact_mut(w as usize).enumerate(){
                ctx.checkpoint()?;
                source.row(0,y as u32,line);
            }
        }else{
            let k=w as f64/doc.width as f64;
            let mut src=Sampler::new(source,Map::default(),k>0.45)?;
            if k<0.22{src=src.sparse()}
            for y in 0..h{
                ctx.checkpoint()?;
                let v=(y as f64+0.5)*doc.height as f64/h as f64;
                for x in 0..w{
                    let u=(x as f64+0.5)*doc.width as f64/w as f64;
                    pixels.push(src.get(u-0.5,v-0.5));
                }
            }
        }
        Ok(Self{size,pixels:Arc::new(pixels)})
    }
}
pub fn preview(doc:&Document,scene:&Scene,settings:Settings,side:u32,budget:usize,ctx:&Context)->Result<(Coord,Vec<Color>),String>{
    let (size,pixels,_)=preview_cached(doc,scene,settings,side,budget,None,ctx)?;
    Ok((size,pixels))
}
pub fn preview_cached(doc:&Document,scene:&Scene,settings:Settings,side:u32,budget:usize,cache:Option<Backdrop>,ctx:&Context)->Result<(Coord,Vec<Color>,Backdrop),String>{
    scene.book.validate()?;
    let k=(side.clamp(1,1536)as f64/doc.width.max(doc.height)as f64).min(1.);
    let size=doc.dimensions().map(|v|((v as f64*k).round()as u32).max(1));
    let [w,h]=size;
    let count=w as usize*h as usize;
    let mut free=budget.checked_sub(RESERVE+count*24).ok_or(MEMORY)?;
    let background=match cache{
        Some(c)if c.size==size=>c,
        _=>Backdrop::make(doc,size,ctx)?,
    };
    let layers=sheets(doc,scene,true,size,settings.mobile,true,&mut free,ctx)?;
    let image=project(&layers,size,Depth::Sixteen,Quality::Linear,free,ctx)?;
    drop(layers);
    let mut pixels=Vec::with_capacity(count);
    for y in 0..h{
        ctx.checkpoint()?;
        let v=(y as f64+0.5)*doc.height as f64/h as f64;
        for x in 0..w{
            let u=(x as f64+0.5)*doc.width as f64/w as f64;
            let base=background.pixels[(y*w+x)as usize];
            let opacity=if settings.clip{doc.selection.as_ref().map_or(65535,|s|s.value(u as u32,v as u32))}else{65535};
            let color=blend_at(base,image.pixel(x,y),opacity,settings.blend,x,y);
            pixels.push(doc.paper.map_or(color,|paper|blend_at(paper,color,65535,Blend::Normal,x,y)));
        }
    }
    Ok((size,pixels,background))
}
pub fn apply(doc:&Document,scene:&Scene,settings:Settings,budget:usize,ctx:&Context)->Result<Document,String>{
    ctx.checkpoint()?;
    let mut next=doc.clone();
    scene.book.store(&mut next)?;
    let mut free=budget.checked_sub(RESERVE).ok_or(MEMORY)?;
    let mut layers=vec![];
    for visible in [true,false]{
        let mut remaining=free;
        let sheets=sheets(doc,scene,visible,doc.dimensions(),settings.mobile,false,&mut remaining,ctx)?;
        if sheets.is_empty(){continue}
        let pixels=project(&sheets,doc.dimensions(),doc.depth,settings.quality,remaining,ctx)?;
        drop(sheets);
        if pixels.is_empty(){continue}
        free=free.checked_sub(pixels.len()*tiles::BYTES).ok_or(MEMORY)?;
        let mut layer=Layer::empty(0,if visible{"消失点 · 透视绘制"}else{"消失点 · 隐藏绘制"});
        layer.pixels=pixels;layer.visible=visible;layer.blend=settings.blend;
        if settings.clip&&let Some(mask)=&doc.selection{
            let bytes=mask.iter().count().saturating_mul(tiles::BYTES);
            free=free.checked_sub(bytes).ok_or(MEMORY)?;
            mask.install_mask(&mut layer)
        }
        layers.push(layer);
    }
    if settings.grid||settings.gauges{
        let mut guides=Layer::empty(0,match(settings.grid,settings.gauges){(true,true)=>"消失点 · 网格和测量",(true,false)=>"消失点 · 网格",_=>"消失点 · 测量"});
        let mut lines=Overlay{doc,pixels:&mut guides.pixels,free,ctx};
        for p in scene.book.items.iter().filter(|p|p.visible){
            let [r,g,b]=p.tint().map(|v|v as u16*257);
            if settings.grid{
                for i in 0..4{lines.line(p.points[i],p.points[(i+1)%4],[r,g,b,65535],1.4)?;}
                for [a,b2] in p.grid_lines(1024){lines.line(a,b2,[r,g,b,36000],1.)?;}
            }
            if settings.gauges{
                let map=p.transform()?;
                for gauge in p.gauges.iter(){
                    let (Some(a),Some(end))=(map.map(gauge.a),map.map(gauge.b))else{continue};
                    let v=(end-a).normalized();let n=Point::new(v.y,-v.x)*4.;
                    lines.line(a,end,[r,g,b,65535],1.6)?;
                    for pt in [a,end]{lines.line(pt-n,pt+n,[r,g,b,65535],2.)?}
                }
            }
        }
        if !guides.pixels.is_empty(){layers.push(guides)}
    }
    ctx.checkpoint()?;
    if next.layers.len()+layers.len()>MAX_LAYERS{return Err("图层数量已达上限".into())}
    let anchored=doc.ancestors(doc.active).all(|l|l.visible&&!l.locked);
    let parent=if anchored{doc.active_layer().parent}else{None};
    let mut position=if anchored{doc.active_index().unwrap()+1}else{doc.layers.len()};
    let mut first_visible=None;
    for mut layer in layers{
        layer.id=next.next_id();layer.parent=parent;
        if layer.visible&&first_visible.is_none(){first_visible=Some(layer.id)}
        next.layers.insert(position,layer);position+=1;
    }
    if let Some(id)=first_visible{next.active=id;next.edit_mask=false;}
    next.canonicalize()?;next.validate()?;Ok(next)
}
struct Overlay<'a>{doc:&'a Document,pixels:&'a mut Tiles,free:usize,ctx:&'a Context}
impl Overlay<'_>{
    fn line(&mut self,mut a:Point,mut b:Point,color:Color,width:f64)->Result<(),String>{
        self.ctx.checkpoint()?;
        let swap=(b.y-a.y).abs()>(b.x-a.x).abs();
        let rotate=|p:Point|if swap{Point::new(p.y,p.x)}else{p};
        a=rotate(a);b=rotate(b);if a.x>b.x{std::mem::swap(&mut a,&mut b)}
        let (w,h)=if swap{(self.doc.height,self.doc.width)}else{(self.doc.width,self.doc.height)};
        let unit=(b-a).normalized();
        let d=b-a;let norm=d.dot(d);
        if norm<1e-12{return Ok(())}
        for x in ((a.x-2.)as u32)..((b.x+3.)as u32).min(w){
            if x%4096==0{self.ctx.checkpoint()?}
            let u=x as f64+0.5;
            let center=a.y+d.y*((u-a.x)/d.x).clamp(0.,1.);
            for y in ((center-3.)as u32)..((center+4.)as u32).min(h){
                let v=Point::new(u,y as f64+0.5)-a;
                let t=d.dot(v)/norm;
                let distance=if t<0.{v.len()}else if t>1.{(v-d).len()}else{unit.cross(v).abs()};
                let amount=((width+1.)*0.5-distance).clamp(0.,1.);
                if amount<=0.{continue}
                let (i,j)=if swap{(y,x)}else{(x,y)};
                if self.pixels.tile(tiles::coord(i,j)).is_none(){self.free=self.free.checked_sub(tiles::BYTES).ok_or(MEMORY)?}
                let p=&mut self.pixels.row_mut(i,j,self.doc.width)[0];
                *p=blend_at(*p,color,word(MAX*amount),Blend::Normal,i,j);
                if self.doc.depth==Depth::Eight{*p=rgba16(rgba8(*p))}
            }
        }
        Ok(())
    }
}
