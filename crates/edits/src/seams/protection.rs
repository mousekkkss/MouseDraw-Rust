use super::*;
use sel::Reader;

/// Weighted chroma only. No detector, image service, or identity inference.
fn warm([r,g,b,a]:Color)->f32{
    let [r,g,b]=[r,g,b].map(|c|c as f32/65535.);
    let l=(0.2126*r+0.7152*g+0.0722*b).max(0.04);
    let red=(r-g)/l.sqrt();
    let blue=(g-b)/l.sqrt();
    let hue=((red-0.19)/0.23).powi(2)+((blue-0.09)/0.23).powi(2);
    let fade=((red-0.008)*11.).clamp(0.,1.)*((blue+0.08)*9.).clamp(0.,1.);
    ((1.75-hue)*0.85).clamp(0.,1.)*fade*(a as f32/65535.)
}
pub(super) struct Source<'a>{
    doc:&'a Document,layer:&'a Layer,guard:&'a Protection,channel:Option<Reader<'a>>,
    vector:Option<(&'a Tiles,u16)>,selection:Option<&'a Selection>,
}
impl<'a> Source<'a>{
    pub(super) fn new(d:&'a Document,q:&'a State)->Result<Self>{
        let channel=if let Guard::Channel(n)=q.guard.source{Some(Reader::new(d,sel::Source::Channel(n))?)}else{None};
        let l=d.active_layer();
        let selection=if q.scope==Scope::Selection{d.selection.as_ref()}else{None};
        Ok(Self{doc:d,layer:l,guard:&q.guard,channel,vector:vector_mask::for_layer(d,l),selection})
    }
    fn mask(&self,x:u32,y:u32)->u16{
        let extra=self.vector.map_or(FULL,|(tiles,base)|tiles.tile(tiles::coord(x,y)).map_or(base,|p|p.pixels()[tiles::offset(x,y)][3]));
        mul(self.layer.mask_weight_at(self.doc.dimensions(),x,y),extra)
    }
    pub(super) fn sample(&self,[x,y]:Coord)->(Color,f32){
        let mut pixel=if self.doc.edit_mask{
            let a=self.layer.mask.as_ref().and_then(|m|m.tile(tiles::coord(x,y))).map_or(self.layer.mask_default,|t|t.pixels()[tiles::offset(x,y)][3]);
            [a,a,a,FULL]
        }else{self.layer.pixels.pixel(x,y)};
        let mask=if self.doc.edit_mask{FULL}else{self.mask(x,y)};
        let value=match self.guard.source{
            Guard::None=>0,
            Guard::Selection=>self.doc.selection.as_ref().map_or(0,|s|s.value(x,y)),
            Guard::Opacity=>pixel[3],
            Guard::Mask=>mask,
            Guard::Channel(_)=>self.channel.map_or(0,|r|r.sample([x,y])[3]),
        };
        let value=if self.guard.source!=Guard::None&&self.guard.inverted{!value}else{value};
        pixel[3]=mul(pixel[3],mask);
        if let Some(area)=self.selection{pixel[3]=mul(pixel[3],area.value(x,y));}
        let skin=if self.guard.skin{warm(pixel)}else{0.};
        (pixel,(value as f32/65535.).max(skin))
    }
}
#[derive(Clone,Copy,Default)]
pub(super) struct Manual{signed:f32,coverage:f32}
impl Manual{
    pub(super) fn mix(self,base:f32)->f32{(self.signed+(1.-self.coverage)*base).clamp(-1.,1.)}
    fn apply(&mut self,pen:Pen,a:f32){
        self.signed*=1.-a;
        self.coverage*=1.-a;
        if pen!=Pen::Erase{
            self.signed+=if pen==Pen::Protect{a}else{-a};
            self.coverage+=a;
        }
    }
}

/// Distance to a pressure-varying segment. Segment overlap within one stroke
/// uses the maximum coverage, so slower sampling cannot darken a stationary dab.
pub(super) fn manual(guard:&Protection,frame:Rect,size:Coord,w:&Work<'_>)->Result<Vec<Manual>>{
    if guard.marks.is_empty(){return Ok(Vec::new());}
    let [width,height]=size;
    let count=width as usize*height as usize;
    let mut output=vec![Manual::default();count];
    let mut alpha=vec![0f32;count];
    let mut touched=Vec::<usize>::new();
    let [sx,sy]=[frame.w/width as f64,frame.h/height as f64];
    let feather=(sx*sy).sqrt().max(0.5);
    let mut samples=0usize;
    for mark in &guard.marks{
        w.checkpoint()?;
        let mut prev=mark.points[0];
        for (i,&p) in mark.points.iter().enumerate(){
            if i.is_multiple_of(512){w.checkpoint()?;}
            let a=prev;prev=p;
            let [x,y]=a.point;
            let [u,v]=p.point;
            let r0=f64::from(mark.size*a.pressure.max(0.02))*0.5;
            let r1=f64::from(mark.size*p.pressure.max(0.02))*0.5;
            let radius=r0.max(r1)+feather;
            let lo_x=((x.min(u)-radius-frame.x)/sx).floor() as u32;
            let lo_y=((y.min(v)-radius-frame.y)/sy).floor() as u32;
            let hi_x=width.min(((x.max(u)+radius-frame.x)/sx).ceil() as u32);
            let hi_y=height.min(((y.max(v)+radius-frame.y)/sy).ceil() as u32);
            if lo_x>=hi_x||lo_y>=hi_y{continue;}
            samples=samples.saturating_add((hi_x-lo_x)as usize*(hi_y-lo_y)as usize);
            if samples>192_000_000{return Err("保护笔画重叠过密，请分次绘制".into());}
            let (dx,dy)=(u-x,v-y);
            let norm=(dx*dx+dy*dy).max(1e-9);
            for j in lo_y..hi_y{
                if j.is_multiple_of(32){w.checkpoint()?;}
                let py=frame.y+(j as f64+0.5)*sy-y;
                for ix in lo_x..hi_x{
                    let px=frame.x+(ix as f64+0.5)*sx-x;
                    let t=((px*dx+py*dy)/norm).clamp(0.,1.);
                    let d=(px-dx*t).hypot(py-dy*t);
                    let intensity=((r0+(r1-r0)*t-d)/feather+0.5).clamp(0.,1.) as f32;
                    if intensity<=0.{continue;}
                    let index=(j*width+ix) as usize;
                    if alpha[index]==0.{touched.push(index);}
                    alpha[index]=alpha[index].max(intensity);
                }
            }
        }
        for index in touched.drain(..){
            output[index].apply(mark.pen,alpha[index]*mark.opacity);
            alpha[index]=0.;
        }
    }
    Ok(output)
}

pub(super) fn save(d:&mut Document,q:&State,w:&mut Work<'_>)->Result<()>{
    let channels=sel::channels(d)?;
    if channels.len()>=128{return Err("通道数量已达上限".into());}
    let [x0,y0]=[q.source.x as u32,q.source.y as u32];
    let [x1,y1]=[(q.source.x+q.source.w)as u32,(q.source.y+q.source.h)as u32];
    let mut mask=Selection::new(d.dimensions(),0);
    let source=Source::new(d,q)?;
    let width=x1.div_ceil(EDGE)-x0/EDGE;
    let height=y1.div_ceil(EDGE)-y0/EDGE;
    let pages=width as usize*height as usize;
    if pages.saturating_mul(sel::PAGE_BYTES+BYTES)>w.remaining(){return Err("保存保护通道超出内存预算".into());}
    w.reserve(PIXELS*24)?;
    for cy in y0/EDGE..y1.div_ceil(EDGE){
        for cx in x0/EDGE..x1.div_ceil(EDGE){
            w.checkpoint()?;
            let (x,y)=(cx*EDGE,cy*EDGE);
            let frame=Rect{x:x as f64,y:y as f64,w:EDGE as f64,h:EDGE as f64};
            let paint=manual(&q.guard,frame,[EDGE;2],w)?;
            let mut page=vec![0;PIXELS];
            for row in y.max(y0)..(y+EDGE).min(y1){
                for col in x.max(x0)..(x+EDGE).min(x1){
                    let i=tiles::offset(col,row);
                    let (_,base)=source.sample([col,row]);
                    let value=paint.get(i).map_or(base,|p|p.mix(base));
                    page[i]=(value.max(0.)*65535.).round() as u16;
                }
            }
            if page.iter().any(|&a|a>0){
                w.reserve(sel::PAGE_BYTES+128)?;
                mask.set_page([cx,cy],page)?;
            }
        }
    }
    if mask.bytes()==0{return Err("没有可保存的正向保护区域".into());}
    let mut name="缩放保护".to_owned();
    for i in 2..=130{
        if !channels.iter().any(|c|c.name==name){break;}
        name=format!("缩放保护 {i}");
    }
    let tiles=sel::channel_tiles(&mask,sel::Work::new(w.ctx,w.remaining()))?;
    w.reserve(tiles.len().saturating_mul(BYTES+128))?;
    sel::add_channel(d,sel::Channel::new(name),tiles)?;
    Ok(())
}
