use super::*;
use mousedraw_canvas::{Editor,Tile,StrokeSpec,rgba8,rgba16,blend,mul};

#[derive(Clone)]
pub(crate) struct Paint{
    pub code:u16,pub color:[u8;3],pub width:f64,pub opacity:f64,
    pub pressure:bool,pub align:Align,pub aa:bool,pub feather:f32,
}
impl Paint{
    pub fn new(code:u16,d:&Desk)->Self{
        Self{code,color:d.color,width:d.paths.prefs.width,opacity:1.,pressure:false,
            align:Align::Center,aa:true,feather:0.}
    }
    pub fn title(&self)->&'static str{
        match self.code{417=>"填充路径",418=>"描边路径",419=>"用画笔描边路径",_=>"沿路径擦除"}
    }
}
pub(super) fn quantize(data:&mut Tiles,w:Work<'_>)->Result<(),String>{
    let keys:Vec<_>=data.iter().map(|(k,_)|k).collect();
    for key in keys{
        w.check()?;
        let block=data.tile(key).ok_or("画面图块不存在")?;
        let values=block.rows().flatten().map(|&px|rgba16(rgba8(px))).collect();
        let tile=Tile::from_pixels(values).ok_or("画面图块损坏")?;
        data.set(key,(!tile.is_empty()).then(||Arc::new(tile)));
    }
    Ok(())
}
pub(super) fn write_pixels(doc:&mut Document,source:&Tiles,w:Work<'_>)->Result<(),String>{
    let id=doc.active;
    let mask=doc.edit_mask;
    let row=editable(doc,id)?;
    if !mask&&(effect::protected(row)||row.group){return Err("请选择可绘制的像素图层或蒙版".into());}
    if mask&&row.mask.is_none(){return Err("当前图层没有像素蒙版".into());}
    w.reserve(source.len()*tiles::BYTES*2)?;
    let mut pixels=row.plane(mask).clone();
    let mut changed=false;
    for (key,tile) in source.iter(){
        w.check()?;
        let ox=key[0]*tiles::EDGE;let oy=key[1]*tiles::EDGE;
        let default=if mask{[0,0,0,row.mask_default]}else{tiles::CLEAR};
        let mut buffer=pixels.tile(key).map_or_else(||vec![default;tiles::PIXELS],|t|t.read_pixels().into_owned());
        let mut dirty=false;
        for (i,&src) in tile.rows().flatten().enumerate(){
            if src[3]==0{continue;}
            let x=ox+(i%tiles::SIDE)as u32;let y=oy+(i/tiles::SIDE)as u32;
            if x>=doc.width||y>=doc.height{continue;}
            let strength=doc.selection.as_ref().map_or(65535,|s|s.value(x,y));
            let old=buffer[i];
            let mut next=if mask{
                let v=mask::luma(src);let a=mul(src[3],strength);
                [0,0,0,mul(old[3],!a).saturating_add(mul(v,a))]
            }else if row.alpha_lock{
                if old[3]==0{continue;}
                let mut x=blend([old[0],old[1],old[2],65535],src,strength,Blend::Normal);
                x[3]=old[3];x
            }else{blend(old,src,strength,Blend::Normal)};
            if doc.depth==Depth::Eight{next=rgba16(rgba8(next));}
            if old!=next{dirty=true;buffer[i]=next;}
        }
        if dirty{
            let value=if buffer.iter().all(|v|*v==default){None}else{Tile::from_pixels(buffer).map(Arc::new)};
            pixels.set(key,value);changed=true;
        }
    }
    if !changed{return Err("路径未覆盖可编辑的像素".into());}
    *doc.active_mut().plane_mut(mask)=pixels;
    Ok(())
}
fn samples(c:&Curve,pressure:bool)->Result<Vec<InkPoint>,String>{
    let mut pts=c.flatten(0.12,131072)?;
    if c.closed&&let Some(&p)=pts.first(){pts.push(p);}
    let distance=pts.windows(2).map(|p|(p[1]-p[0]).norm()).sum::<f64>();
    if distance>500_000.{return Err("路径过长，请分段描边".into());}
    let mut result=Vec::new();let mut current=0.;
    for (i,pt) in pts.iter().copied().enumerate(){
        if i==0{
            result.push(InkPoint::new(pt.x as f32,pt.y as f32,if pressure{0.05}else{1.},1));
            continue;
        }
        let p0=pts[i-1];let ds=(pt-p0).norm();
        let steps=(ds/if pressure{3.}else{24.}).ceil().max(1.)as usize;
        if result.len()+steps>131072{return Err("路径采样点过多，请拆分路径".into());}
        for k in 1..=steps{
            let f=k as f64/steps as f64;
            let pos=p0.lerp(pt,f);
            let at=current+ds*f;
            let force=if pressure{(0.05+0.95*(at/distance.max(0.01)*std::f64::consts::PI).sin())as f32}else{1.};
            result.push(InkPoint::new(pos.x as f32,pos.y as f32,force,1+(at*1400.) as u64));
        }
        current+=ds;
    }
    Ok(result)
}
fn ink(doc:&mut Document,paths:&Vector,spec:StrokeSpec,pressure:bool,w:Work<'_>)->Result<(),String>{
    let mut editor=Editor::new(doc.clone());
    editor.set_history_limit(tiles::BYTES,1);
    let start=doc.stored_tiles();
    let reserve=(w.budget/tiles::BYTES/2).max(1);
    let mut changed=false;
    let mut total=0;
    let mut dabs=Vec::new();
    for (index,c) in paths.items.iter().enumerate(){
        let points=samples(c,pressure)?;
        total+=points.len();if total>500_000{return Err("路径过于复杂，请拆分描边".into());}
        let Some((last,rest))=points.split_last()else{continue;};
        let mut paint=spec.clone();
        paint.seed=paint.seed.wrapping_add(index as u64);
        let side=(paint.brush.size*2./tiles::EDGE as f32).ceil()as usize+2;
        if side*side>reserve{return Err("笔刷直径超出当前描边内存预算".into());}
        if !editor.begin(paint){return Err("请先选择可描边的图层或蒙版".into());}
        for (n,&p) in rest.iter().enumerate(){
            if n%8==0{
                w.check()?;
                if editor.doc().stored_tiles()>start+reserve{return Err("路径描边超过当前内存预算".into());}
            }
            dabs.clear();editor.push_into(p,&mut dabs);
        }
        if rest.is_empty(){editor.push_into(*last,&mut dabs);}
        changed|=editor.end_at(*last);
        if editor.doc().stored_tiles()>start+reserve{return Err("路径描边超过当前内存预算".into());}
    }
    if !changed{return Err("路径没有覆盖可编辑的像素".into());}
    *doc=editor.doc().clone();Ok(())
}
impl Desk{
    pub(crate) fn paint_path(&mut self,opts:Paint){
        let target=self.paths.current.clone();
        let eraser=opts.code==420;
        let mut brush=self.brushes[usize::from(eraser)].clone();
        brush.stabilization=0.;
        brush.opacity*=opts.opacity as f32;
        if opts.pressure{brush.pressure_size=true;}
        let [r,g,b]=if opts.color==self.color{self.path_rgb()}else{opts.color.map(|n|n as u16*257)};
        let spec=StrokeSpec{brush,tool:if eraser{Tool::Eraser}else{Tool::Brush},seed:self.seed,color:[r,g,b,65535]};
        self.path_job(opts.title(),move|d,w|{
            let mut v=source(d,&target)?;
            if opts.code>=419{ink(d,&v,spec,opts.pressure,w)?;}
            else{
                for c in &mut v.items{
                    c.fill=path::hex([r,g,b]);c.color=c.fill.clone();c.width=opts.width;c.opacity=opts.opacity;
                    c.filled=opts.code==417;c.stroked=!c.filled;
                    if c.filled{c.closed=true;}
                    c.style=path::Style{align:opts.align,fill16:Some([r,g,b]),stroke16:Some([r,g,b]),op:c.style.op,..Default::default()};
                }
                let output=if opts.code==417{
                    let mut area=path::coverage(&v,d.dimensions(),opts.aa,w)?;
                    if opts.feather>0.{
                        area=mask::modify(&area,mask::Modify::Feather,opts.feather,false,mask::Corner::Sharp,w.reserve(area.bytes())?)?;
                    }
                    let mut pixels=Tiles::default();
                    let wide=d.width.div_ceil(tiles::EDGE);let high=d.height.div_ceil(tiles::EDGE);
                    let keys:Vec<_>=if area.base()==0{area.iter().map(|(k,_)|k).collect()}else{
                        w.reserve(wide as usize*high as usize*tiles::BYTES*2)?;
                        (0..wide).flat_map(|x|(0..high).map(move|y|[x,y])).collect()
                    };
                    w.reserve(area.bytes()+keys.len()*tiles::BYTES*2)?;
                    for key in keys{
                        w.check()?;
                        let p=area.page(key);
                        let block=(0..tiles::PIXELS).map(|i|[r,g,b,p.map_or(area.base(),|v|v[i])]).collect();
                        pixels.set(key,Tile::from_pixels(block).map(Arc::new));
                    }
                    pixels
                }else{path::project(&v,d.dimensions(),w)?};
                write_pixels(d,&output,w)?;
            }
            Ok(None)
        });
    }
}
