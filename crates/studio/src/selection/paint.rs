use super::*;
use mousedraw_canvas::{Coord,SIDE,Tile,rgba16,rgba8};
use mousedraw_ink::{Surface,Stroke as Engine};
use std::{collections::BTreeSet,sync::Arc};

enum Destination{Quick(u16),Plane(Channel),Rgb(u8)}
pub(super) struct Recording{
    brush:Brush,target:Destination,color:Color,seed:u64,
}
impl Recording{
    pub fn diameter(&self)->f32{self.brush.size}
    pub fn increasing(&self)->bool{
        match self.target{Destination::Quick(v)=>v>32767,_=>mask::luma(self.color)>32767}
    }
}

// A stroke owns its modified tiles until the editor accepts its generation.
// The workspace, document and all other mask planes stay untouched on failure.
struct Raster<'a>{
    size:Coord,pixels:Tiles,baseline:Tiles,gate:Option<&'a Selection>,mask:bool,lock:bool,
    dirty:BTreeSet<Coord>,limit:usize,rejected:bool,sink:[Color;SIDE],
}
impl Surface for Raster<'_>{
    fn size(&self)->Coord{self.size}
    fn row(&self,x:u32,y:u32)->&[Color]{self.pixels.row(x,y,self.size[0])}
    fn row_mut(&mut self,x:u32,y:u32)->&mut [Color]{
        self.dirty.insert(tiles::coord(x,y));
        if self.dirty.len()>self.limit{
            self.rejected=true;
            return &mut self.sink[..tiles::span(x,self.size[0])];
        }
        self.pixels.row_mut(x,y,self.size[0])
    }
    fn mask(&self,x:u32,y:u32)->Option<&[u16]>{self.gate.map(|s|s.row(x,y))}
    fn mask_paint(&self)->bool{self.mask}
    fn alpha_lock(&self)->bool{self.lock}
    fn has_baseline(&self)->bool{true}
    fn baseline_row(&self,x:u32,y:u32)->Option<&[Color]>{Some(self.baseline.row(x,y,self.size[0]))}
    fn reset_to_baseline(&mut self){self.pixels=self.baseline.clone();}
}
impl<'a> Raster<'a>{
    fn new(d:&'a Document,initial:Tiles,mask:bool,clip:bool,w:Work<'_>)->Self{
        Self{size:d.dimensions(),pixels:initial.clone(),baseline:initial,mask,lock:!mask&&d.active_layer().alpha_lock,
            gate:if clip{d.selection.as_ref()}else{None},dirty:BTreeSet::new(),limit:w.budget/(tiles::BYTES*2),rejected:false,sink:[[0;4];SIDE]}
    }
    fn stroke(&mut self,brush:Brush,color:Color,seed:u64,points:&[InkPoint],w:Work<'_>)->Result<(),String>{
        let Some((&up,rest))=points.split_last()else{return Ok(());};
        let mut engine=Engine::new(brush,Tool::Brush,color,seed);
        let mut dabs=Vec::new();
        for (n,&p) in rest.iter().enumerate(){
            if n%8==0{w.check()?;}
            engine.push_into(p,self,&mut dabs);
            dabs.clear();
            if self.rejected{return Err("选区笔画超出内存预算".into());}
        }
        if rest.is_empty(){engine.push_into(up,self,&mut dabs);}
        engine.finish_at(up,self);
        if self.rejected{return Err("选区笔画超出内存预算".into());}
        Ok(())
    }
    fn changed(&self)->impl Iterator<Item=Coord>+'_{
        self.dirty.iter().copied().filter(|&k| match (self.pixels.tile(k), self.baseline.tile(k)) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a,b) && !a.same_pixels(b),
            (None, None) => false,
            _ => true,
        })
    }
    fn raster(mut self,bits:Option<u8>,depth:Depth,w:Work<'_>)->Result<Tiles,String>{
        for &key in &self.dirty{
            w.check()?;
            let Some(tile)=self.pixels.tile(key) else{continue;};
            let original=self.baseline.tile(key);
            let mut pixels=tile.read_pixels().into_owned();
            for (i,p) in pixels.iter_mut().enumerate(){
                if depth==Depth::Eight{*p=rgba16(rgba8(*p));}
                if let Some(bits)=bits{
                    *p=mask::restrict(original.map_or(tiles::CLEAR,|t|t.pixel(i)),*p,bits);
                }else{
                    *p=if p[3]==0{tiles::CLEAR}else{[65535,65535,65535,p[3]]};
                }
            }
            let next=if pixels.iter().all(|p|*p==tiles::CLEAR){None}else{Some(Arc::new(Tile::from_pixels(pixels).unwrap()))};
            self.pixels.set(key,next);
        }
        Ok(self.pixels)
    }
}

pub(super) fn selection_ink(d:&Document,o:&Options,points:&[InkPoint],w:Work<'_>)->Result<Selection,String>{
    let brush=Brush{
        size:o.diameter,angle:o.angle,ratio:o.roundness,opacity:o.opacity,flow:1.,hardness:o.hardness,
        pressure_size:o.pressure,pressure_opacity:false,minimum_size:0.05,spacing:o.spacing,stabilization:0.,..Default::default()
    };
    let mut raster=Raster::new(d,Tiles::default(),true,false,w);
    raster.stroke(brush,[65535;4],1,points,w)?;
    let mut m=Selection::from_alpha(d.dimensions(),&raster.pixels,0);
    if !o.aa{m=mask::remap(&m,|v|if v>=32768{65535}else{0},w)?;}
    Ok(m)
}
impl Desk{
    pub(super) fn record_channel_paint(&mut self,eraser:bool)->Result<Recording,String>{
        let erasing=eraser||self.tool==Tool::Eraser||self.shell.transparent;
        if self.tool==Tool::Smudge&&!eraser{return Err("编辑选区和通道时请使用画笔或橡皮擦".into());}
        let mut brush=self.brushes[slot(if erasing{Tool::Eraser}else{Tool::Brush})].clone();
        brush.symmetry=self.shell.options.symmetry;
        self.guide_brush(&mut brush);
        brush.background=self.background.map(|v|u16::from(v)*257);
        brush.document_per_pixel=1./(self.view.zoom*self.ppp);
        let mut color=if erasing{rgba16([self.background[0],self.background[1],self.background[2],255])}else{self.color16()};
        let target=if self.selections.quick.is_some(){
            let value=mask::luma(color);
            color=[65535;4];Destination::Quick(value)
        }else if let Some(c)=self.selections.channels.edit.clone(){
            if !self.selections.channels.shown.contains(&c.plane){return Err("请先显示要编辑的通道".into());}
            if erasing{color=[0,0,0,65535];}
            Destination::Plane(c)
        }else{
            let doc=self.editor.doc();
            let layer=doc.active_layer();
            if !doc.editable(layer.id)||layer.group||layer.lock_pixels{return Err("当前图层不能编辑像素".into());}
            let bits=self.selections.channels.bits;
            if bits&self.selections.channels.visible==0{return Err("请先显示要编辑的颜色通道".into());}
            Destination::Rgb(bits)
        };
        self.seed=self.seed.wrapping_add(1);
        Ok(Recording{brush,target,color,seed:self.seed})
    }
    pub(super) fn submit_channel_paint(&mut self,record:Recording,points:Vec<InkPoint>){
        self.select_job("通道笔画",move|d,q,w|{
            let Recording{mut brush,target,color,seed}=record;
            match target{
                Destination::Quick(value)=>{
                    let source=q.ok_or("快速蒙版已退出")?;
                    let mut ink=Raster::new(d,Tiles::default(),true,false,w);
                    brush.paint_mode=PaintMode::default();
                    ink.stroke(brush,color,seed,&points,w)?;
                    let mut result=source.clone();
                    for key in ink.changed(){
                        w.check()?;
                        let Some(page)=ink.pixels.tile(key)else{continue;};
                        let old=source.page(key);
                        let dst=page.rows().flatten().enumerate().map(|(i,p)|
                            mask::paint_value(old.map_or(source.base(),|v|v[i]),value,p[3])).collect();
                        result.set_page(key,dst)?;
                    }
                    if result.same(source){return Ok(Answer::NoChange);}
                    Ok(Answer::Quick(result))
                }
                Destination::Plane(ch)=>{
                    let old=d.planes.get(&ch.key()).ok_or("通道已不存在")?;
                    let mut ink=Raster::new(d,old.clone(),true,true,w);
                    ink.stroke(brush,color,seed,&points,w)?;
                    if ink.changed().next().is_none(){return Ok(Answer::NoChange);}
                    let mut next=d.clone();
                    mask::set_pixels(&mut next,&ch.id,ink.raster(None,d.depth,w)?)?;
                    Ok(Answer::Document(Box::new(next),None))
                }
                Destination::Rgb(bits)=>{
                    let layer=d.active_layer();
                    if !d.editable(layer.id)||layer.group||layer.lock_pixels{return Err("图层不可编辑".into());}
                    let mut ink=Raster::new(d,layer.pixels.clone(),false,true,w);
                    ink.stroke(brush,color,seed,&points,w)?;
                    if ink.changed().next().is_none(){return Ok(Answer::NoChange);}
                    let mut next=d.clone();
                    next.active_mut().pixels=ink.raster(Some(bits),d.depth,w)?;
                    Ok(Answer::Document(Box::new(next),None))
                }
            }
        });
    }
}
