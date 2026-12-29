//! A frame is an independently replaceable smart object behind a real mask.
//! Editing it never samples the low-resolution view.
use super::*;
use crate::geometry::{Layout,Kernel,bounds};
use mousedraw_smart as smart;
use serde::{Serialize,Deserialize};
const KEY:&str="mousedraw.frame.v1";
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
pub enum Shape{Rect,Ellipse,Original,Selection}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
pub enum Fit{Keep,Cover,Contain,Stretch,Actual}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Spec{
    pub name:String,pub area:BoxPx,pub shape:Shape,pub radius:f64,pub linked:bool,pub hide_original:bool,
    pub fit:Fit,pub scale:f64,pub angle:f64,pub offset:tx::Pt,pub align:tx::Pt,pub flip:[bool;2],
}
pub enum Content{
    Empty,Layers(Vec<u64>),Existing,File(std::path::PathBuf),
}
pub fn existing(l:&Layer)->bool{
    l.mask.is_some()&&(l.metadata.contains_key(KEY)||l.metadata.get("mds1.row")
        .and_then(|s|serde_json::from_str::<Value>(s).ok()).is_some_and(|v|v["frame"]==true))
}
impl Spec{
    pub fn new(area:BoxPx)->Self{
        Self{name:"图框".into(),area,shape:Shape::Rect,radius:0.,linked:true,hide_original:false,
            fit:Fit::Cover,scale:1.,angle:0.,offset:[0.;2],align:[0.5;2],flip:[false;2]}
    }
    pub fn read(layer:&Layer,size:Coord)->Option<Self>{
        let mut s:Self=serde_json::from_str(layer.metadata.get(KEY)?).ok()?;
        s.area=limit(s.area,size);
        s.name=layer.name.clone();s.linked=layer.mask_linked;
        s.fit=Fit::Keep;s.hide_original=false;s.reset();
        Some(s)
    }
    pub fn reset(&mut self){self.scale=1.;self.angle=0.;self.offset=[0.;2];self.align=[0.5;2];self.flip=[false;2];}
    /// Dimensions and offsets are in document pixels. Match the alignment
    /// point before applying rotation about the center of the placed content.
    pub fn matrix(&self,size:Coord,previous:Option<tx::Matrix>)->tx::Matrix{
        use tx::{Matrix,add,sub};
        let center=size.map(|v|v as f64*0.5);
        let [x,y,w,h]=self.area.map(f64::from);
        let base=if self.fit==Fit::Keep&&let Some(m)=previous{m}else{
            let [sx,sy]=[w/size[0].max(1) as f64,h/size[1].max(1)as f64];
            let scale=match self.fit{Fit::Cover=>[sx.max(sy);2],Fit::Contain=>[sx.min(sy);2],Fit::Stretch=>[sx,sy],_=>[1.;2]};
            let offset=[0,1].map(|i|[x,y][i]+([w,h][i]-size[i] as f64*scale[i])*self.align[i]);
            Matrix::scale(scale).then(Matrix::translation(offset))
        };
        let c=base.map(center);
        let k=self.flip.map(|v|if v{-self.scale}else{self.scale});
        let rotate=Matrix::scale(k).then(Matrix::rotation(self.angle.to_radians()));
        base.then(Matrix::translation(sub([0.;2],c))).then(rotate)
            .then(Matrix::translation(add(c,self.offset)))
    }
    fn mask(&self,d:&Document,template:Option<&Tiles>,w:&mut Work<'_>)->Result<Selection>{
        let size=d.dimensions();
        match self.shape{
            Shape::Selection|Shape::Original=>{
                let source=if self.shape==Shape::Selection{d.selection.clone().ok_or("请先建立选区")?}
                else if let Some(p)=template{Selection::from_alpha(size,p,0)}
                else if existing(d.active_layer()){
                    let l=d.active_layer();
                    Selection::from_alpha(size,l.mask.as_ref().ok_or("原图框缺少蒙版")?,l.mask_default)
                }else{Selection::from_alpha(size,&d.active_layer().pixels,0)};
                let bounds=source.bounds().ok_or("原始轮廓为空")?.map(f64::from);
                let rect=area(self.area);
                if bounds==rect{return Ok(source);}
                let field=tx::Field::projection(tx::rectangle(bounds),tx::rectangle(rect))?;
                field.transform_selection(&source,size,Kernel::Cubic,w)
            }
            _=>self.shape_mask(size,w),
        }
    }
    fn shape_mask(&self,size:Coord,w:&mut Work<'_>)->Result<Selection>{
        let [left,top,width,height]=self.area.map(|n|n as u32);
        let right=left+width;let bottom=top+height;
        let mut selection=Selection::new(size,0);
        let [rx,ry]=[width,height].map(|n|n as f64*0.5);
        let radius=self.radius.clamp(0.,rx.min(ry));
        let ellipse=self.shape==Shape::Ellipse;
        let inside=|x:f64,y:f64|{
            let x=(x-left as f64-rx).abs();let y=(y-top as f64-ry).abs();
            if ellipse{(x/rx).powi(2)+(y/ry).powi(2)<=1.}
            else{(x-rx+radius).max(0.).powi(2)+(y-ry+radius).max(0.).powi(2)<=radius*radius}
        };
        let coverage=|x:u32,y:u32|{
            if !ellipse&&radius==0.{return FULL;}
            let (a,b)=(f64::from(x),f64::from(y));
            if inside(a,b)&&inside(a+1.,b)&&inside(a,b+1.)&&inside(a+1.,b+1.){return FULL;}
            if !inside((left as f64+rx).clamp(a,a+1.),(top as f64+ry).clamp(b,b+1.)){return 0;}
            let mut hits=0u32;
            for j in 0..8{for i in 0..8{
                hits+=u32::from(inside(a+(i as f64+0.5)/8.,b+(j as f64+0.5)/8.));
            }}
            ((hits*u32::from(FULL)+32)/64) as u16
        };
        if !ellipse&&radius==0.&&[left,top]==[0;2]&&size==[width,height]{
            return Ok(Selection::new(size,FULL));
        }
        for ty in top/EDGE..bottom.div_ceil(EDGE){
            for tx in left/EDGE..right.div_ceil(EDGE){
                w.reserve(PIXELS*2+64)?;
                let mut values=vec![0;PIXELS];
                for y in top.max(ty*EDGE)..bottom.min((ty+1)*EDGE){
                    let x=left.max(tx*EDGE);let len=right.min((tx+1)*EDGE)-x;
                    let i=mousedraw_canvas::tiles::offset(x,y);
                    let row=&mut values[i..i+len as usize];
                    if !ellipse&&radius==0.{row.fill(FULL);}
                    else{for (i,p) in row.iter_mut().enumerate(){*p=coverage(x+i as u32,y);}}
                }
                selection.set_page([tx,ty],values)?;
            }
        }
        Ok(selection)
    }
}
fn stamp(d:&Document,ids:&[u64],w:&mut Work<'_>)->Result<Tiles>{
    let mut temp=d.clone();temp.selection=None;
    combine(&mut temp,Merge::StampSelection,ids,w)?;
    Ok(temp.active_layer().pixels.clone())
}
fn source(d:&Document,name:&str,what:Content,area:BoxPx,w:&mut Work<'_>)->Result<(smart::Source,Option<tx::Matrix>)>{
    let (source,initial)=match what{
        Content::Layers(ids)=>{
            let pixels=stamp(d,&ids,w)?;
            let [x,y,r,b]=bounds(&pixels,d.dimensions(),w)?.ok_or("所选图层没有可用内容")?;
            let mut inner=Document::new(r-x,b-y,d.depth)?;
            inner.dpi=d.dpi;inner.paper=None;
            inner.active_mut().pixels=Layout::canvas(d.dimensions(),inner.dimensions(),[-(x as i32),-(y as i32)]).tiles(&pixels,CLEAR,w)?;
            inner.active_mut().name=name.into();
            let origin=tx::Matrix::translation([x as f64,y as f64]);
            (smart::Source::from_document(inner,name,w.remaining(),w.ctx)?,Some(origin))
        }
        Content::Empty=>{
            let mut blank=Document::new(area[2] as u32,area[3] as u32,d.depth)?;
            blank.dpi=d.dpi;blank.paper=None;
            (smart::Source::from_document(blank,name,w.remaining(),w.ctx)?,None)
        }
        Content::File(path)=>(smart::Source::open(&path,w.remaining(),w.ctx)?,None),
        Content::Existing=>{
            let info=smart::info(d,d.active)?;
            (smart::source(d,d.active,w.remaining(),w.ctx)?,Some(tx::Matrix(info.matrix.0)))
        }
    };
    Ok((source,initial))
}
pub fn install(doc:&mut Document,mut spec:Spec,content:Content,shapes:&[u64],editing:bool,w:&mut Work<'_>)->Result<()>{
    let mut next=doc.clone();w.checkpoint()?;
    spec.area=limit(spec.area,doc.dimensions());spec.name=clean(&spec.name,96);
    if spec.name.is_empty(){return Err("请填写图框名称".into());}
    if editing&&(!existing(doc.active_layer())||doc.active_layer().locked){return Err("图框已锁定或无法编辑".into());}
    let base=if spec.shape==Shape::Original&&!editing&&!shapes.is_empty(){Some(stamp(doc,shapes,w)?)}else{None};
    let mask=spec.mask(doc,base.as_ref(),w)?;
    w.reserve(mask.iter().count().saturating_mul(BYTES+96))?;
    let keep=editing&&matches!(content,Content::Existing);
    let (item,mut initial)=source(doc,&spec.name,content,spec.area,w)?;
    if keep&&spec.linked&&spec.fit==Fit::Keep&&let Some(old)=Spec::read(doc.active_layer(),doc.dimensions()){
        let [x,y,a,b]=old.area.map(f64::from);let [l,t,r,h]=spec.area.map(f64::from);
        let frame=tx::Matrix::translation([-x,-y]).then(tx::Matrix::scale([r/a,h/b])).then(tx::Matrix::translation([l,t]));
        initial=initial.map(|m|m.then(frame));
    }
    let dest=spec.matrix(item.size(),initial);
    let id=if keep{doc.active}else{
        let id=smart::place(&mut next,item,smart::Fit::Actual,false,w.remaining(),w.ctx)?;
        if editing{
            let old=doc.active_layer();
            let fresh=next.active_layer().clone();
            let row=next.layers.iter_mut().find(|l|l.id==old.id).ok_or("图框已移除")?;
            row.metadata.remove(mousedraw_canvas::effect::SMART);
            row.metadata.extend(fresh.metadata);row.pixels=fresh.pixels;
            next.layers.retain(|v|v.id!=id);next.active=old.id;smart::prune(&mut next);
            old.id
        }else{id}
    };
    let now=tx::Matrix(smart::info(&next,id)?.matrix.0);
    let delta=now.inverse()?.then(dest);
    if dest.0!=now.0{
        let used=smart::transform(&mut next,id,delta.0,w.remaining(),w.ctx)?;
        w.reserve(used)?;
    }
    if !editing&&spec.hide_original{
        for l in &mut next.layers{
            if shapes.contains(&l.id)&&l.id!=id{
                if l.locked||l.group{return Err("请先解锁原图层，或取消隐藏原图层".into());}
                l.visible=false;
            }
        }
    }
    let layer=next.active_mut();
    layer.name=spec.name.clone();
    mask.install_mask(layer);
    layer.mask_linked=spec.linked;
    let mut row=match layer.metadata.get("mds1.row"){
        Some(v)=>serde_json::from_str::<Value>(v).map_err(|_|"原图层信息无法解析")?,
        None=>json!({}),
    };
    if !row.is_object(){return Err("原图层信息损坏".into());}
    row["frame"]=json!(true);
    if editing&&!keep&&let Some(raw)=row.as_object_mut(){raw.remove("smart");}
    layer.metadata.insert("mds1.row".into(),row.to_string().into());
    layer.metadata.insert(KEY.into(),serde_json::to_string(&spec).map_err(|_|"图框设置无效")?.into());
    next.edit_mask=false;
    next.canonicalize()?;next.validate()?;w.checkpoint()?;
    *doc=next;Ok(())
}
