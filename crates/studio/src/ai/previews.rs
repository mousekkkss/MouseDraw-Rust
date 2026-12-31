//! On-demand previews. The cache keys include a local immutable media
//! identity. An image in another history record, model catalog or candidate
//! never reuses the texture even if its display name is the same.
use super::*;
use egui::TextureHandle;
use mousedraw_generation::history::Library;

#[derive(Clone)]
pub(super) enum Media{
    Data(Bytes),
    History(String),
    Asset(rat::Client,Arc<rat::Catalog>,String,String),
}
impl Media{
    fn matches(&self,other:&Self)->bool{
        match (self,other){
            (Self::Data(a),Self::Data(b))=>Arc::ptr_eq(a,b),
            (Self::History(a),Self::History(b))=>a==b,
            (Self::Asset(a,ca,ka,ia),Self::Asset(b,cb,kb,ib))=>
                a.same_instance(b)&&Arc::ptr_eq(ca,cb)&&ka==kb&&ia==ib,
            _=>false
        }
    }
    fn load(&self,path:&std::path::Path,limit:u32,max:usize,ctx:&Work)->Result<([u32;2],Vec<u8>)>{
        let raw=match self{
            Self::Data(v)=>v.clone(),
            Self::History(id)=>Library::new(path).picture(id,max,ctx)?,
            Self::Asset(c,cat,kind,id)=>c.preview(&cat.token,kind,id,limit>384,&||ctx.cancelled())?.ok_or("暂无预览")?,
        };
        generation::thumbnail(&raw,limit,max.saturating_sub(raw.len()),ctx)
    }
}

struct Tile{
    media:Media,side:u32,last:u64,
    image:Option<TextureHandle>,
    task:Option<Ticket<([u32;2],Vec<u8>)>>,
    bytes:usize,
    error:Option<String>,
}

#[derive(Default)]
pub(super) struct Cache{
    list:Vec<Tile>,
    io:Option<Scheduler>,
    frame:u64,
}
impl Cache{
    pub fn clear(&mut self){self.list.clear();self.io=None;}
    pub fn tick(&mut self,d:&Desk){
        self.frame=d.frame_count;
        let mut total=0usize;
        let cap=if d.limit_previews(){6}else if d.android{24}else{48}*MIB;
        for tile in &mut self.list{
            if let Some(r)=tile.task.as_mut().and_then(Ticket::try_take){
                tile.task=None;
                match r{
                    Ok(([w,h],rgba))=>{
                        let img=egui::ColorImage::from_rgba_unmultiplied([w as usize,h as usize],&rgba);
                        tile.image=Some(d.context.load_texture("candidate",img,egui::TextureOptions::LINEAR));
                        tile.bytes=rgba.len();
                    }
                    Err(e)=>tile.error=Some(e),
                }
            }
            total+=tile.bytes;
        }
        self.list.retain(|t|self.frame.saturating_sub(t.last)<if t.task.is_some(){18}else{1800});
        while total>cap||self.list.len()>144{
            let Some((i,_))=self.list.iter().enumerate().filter(|(_,v)|v.last+1<self.frame).min_by_key(|(_,v)|v.last)else{break;};
            total=total.saturating_sub(self.list.swap_remove(i).bytes);
        }
    }
    fn start(&mut self,d:&Desk,media:Media,side:u32)->Result<()>{
        let catalog=matches!(media,Media::Asset(..));
        if self.list.iter().filter(|v|v.task.is_some()&&catalog==matches!(v.media,Media::Asset(..))).count()>=if catalog{2}else{3}{return Ok(());}
        let max=work_limit(d).min(if side>384{224*MIB}else{128*MIB});
        let pool=if catalog{
            if self.io.is_none(){
                let pool=Scheduler::new(1,4,256*MIB)?;
                let wake=d.wake.clone();
                pool.on_completion(Arc::new(move||wake.notify()));
                self.io=Some(pool);
            }
            self.io.as_ref().unwrap().clone()
        }else{d.resources.queue()?};
        let m=media.clone();
        let path=d.data.clone();
        let task=pool.submit(Priority::Background,max,move|ctx|m.load(&path,side,max,ctx))?;
        self.list.push(Tile{media,side,last:self.frame,image:None,task:Some(task),bytes:0,error:None});
        Ok(())
    }
    pub fn draw(&mut self,d:&Desk,ui:&Ui,r:Rect,media:Media){
        if !ui.is_rect_visible(r)||!r.is_positive(){return;}
        let px=(r.width().max(r.height())*d.ppp).ceil()as u32;
        let side=(if px<=128{128}else if px<=384{384}else if px<=1024{1024}else{2048}).min(d.max_texture as u32);
        let mut known=false;
        let mut best=None;
        let mut msg=None;
        for tile in self.list.iter_mut().filter(|e|e.media.matches(&media)){
            if tile.side==side{
                tile.last=self.frame;known=true;
                if tile.error.is_some(){msg=tile.error.as_deref();}
            }
            if let Some(tex)=tile.image.as_ref(){
                let delta=tile.side.abs_diff(side);
                if best.is_none_or(|(v,_,_)|delta<v){best=Some((delta,tex.id(),tex.size_vec2()));}
            }
        }
        ui.painter().rect_filled(r,2,Color32::from_rgb(24,24,26));
        if let Some((_,id,size))=best{
            let scale=(r.width()/size.x).min(r.height()/size.y);
            let dst=Rect::from_center_size(r.center(),size*scale);
            ui.painter().image(id,dst,uv(),Color32::WHITE);
        }else{
            ui.painter().text(r.center(),egui::Align2::CENTER_CENTER,if msg.is_some(){"无预览"}else{"…"},egui::FontId::proportional(11.),MUTED);
        }
        if !known&&let Err(e)=self.start(d,media,side){
            if self.list.len()<145{let _=e;d.context.request_repaint_after(Duration::from_millis(150));}
        }
    }
}
pub(super) fn uv()->Rect{Rect::from_min_max(Pos2::ZERO,pos2(1.,1.))}
pub(super) fn paint(ui:&Ui,id:egui::TextureId,view:&View,area:Area){
    let [x,y,w,h]=area.map(|i|i as f32);
    let corners=view.corners(pos2(x,y),pos2(x+w,y+h));
    let mut mesh=egui::Mesh::with_texture(id);
    for (at,uv)in corners.into_iter().zip([pos2(0.,0.),pos2(1.,0.),pos2(1.,1.),pos2(0.,1.)]){
        mesh.vertices.push(egui::epaint::Vertex{pos:at,uv,color:Color32::WHITE});
    }
    mesh.indices.extend([0,1,2,0,2,3]);
    ui.painter().with_clip_rect(view.rect).add(egui::Shape::mesh(mesh));
}
