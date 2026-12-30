//! Thumbnails share one small, premultiplied reduction of the current
//! layer. Only the visible rows are requested. Expensive effects never run
//! in the interaction or render callback.
use super::*;
use crate::dock::chrome::section;
use std::collections::{BTreeMap,VecDeque};
use mousedraw_workset::Context as Task;
use mousedraw_canvas::Depth;

const LIMIT:u32=144;
const BUDGET:usize=32<<20;
const MAX:usize=96;
const PHOTO:&[u16]=&[10,114,6,11,15,9,50,24,7,58,14];
const SURFACE:&[u16]=&[18,23,38,25,28,29,35,31,27,32,30];

#[derive(Clone)]
struct Base{proof:fx::Preview,job:Job,doc:Arc<Document>,demo:bool}
struct Batch{
    base:Base,
    result:Vec<(u16,Result<fx::Proof,String>)>,
}
#[derive(Default)]
pub(super) struct Shelf{
    base:Option<Base>,
    job:Option<Ticket<Batch>>,
    tiles:BTreeMap<u16,TextureHandle>,
    order:VecDeque<u16>,
    before:Option<TextureHandle>,
    missing:BTreeSet<u16>,
    waiting:bool,
    error:String,
    compare:bool,
}
pub(super) fn sample()->Result<Document,String>{
    let (w,h)=(144,108);
    let mut doc=Document::new(w,h,Depth::Sixteen)?;
    let tex=&mut doc.active_mut().pixels;
    for y in 0..h{
        let v=y as f32/h as f32;
        let mut x=0;
        while x<w{
            for pixel in tex.row_mut(x,y,w){
                let u=x as f32/w as f32;
                let sun=(u-0.68).hypot((v-0.34)*0.75);
                let glow=(1.-sun*2.9).max(0.).powi(3);
                let mut rgb=[0.29+v+glow,0.42+0.73*v+glow*0.6,0.68+0.26*v];
                if sun<0.065{rgb=[1.,0.97,0.74];}
                if v>0.57-0.16*(u*9.).sin().abs()+0.03*(u*37.).cos(){rgb=[0.48,0.47,0.63];}
                if v>0.67+0.12*(u*5.+0.8).cos()+0.02*(u*45.).cos(){rgb=[0.24,0.32,0.48];}
                if v>0.72{
                    let k=(1.-(u-0.68).abs()*5.).max(0.)*(u*55.+v*364.).sin().abs();
                    rgb=[0.49+k*0.57,0.69+0.21*k,0.75];
                }
                for t in [0.11,0.23,0.36,0.89,0.96]{
                    let a=(t*16f32).sin();
                    let height=0.49+a*0.22;
                    let dx=(u-t).abs();
                    let z=(v-0.91+height)/height;
                    if z>0.&&z<1.&&(dx<0.01||dx<(z*0.135+(z*24.).sin()*0.012)*height&&z<0.92){
                        rgb=[0.09,0.21,0.29];
                    }
                }
                if v>0.94+0.08*(u*7.-1.5).sin(){rgb=[0.19,0.23,0.3];}
                let [r,g,b]=rgb.map(|n|(n.clamp(0.,1.)*65535.).round()as u16);
                *pixel=[r,g,b,65535];x+=1;
            }
        }
    }
    Ok(doc)
}
fn prepare(drawing:&Document,visible:bool,ctx:&Task)->Result<Base,String>{
    let demo=if visible{drawing.layers.iter().all(|l|l.pixels.is_empty())}
        else{drawing.active_layer().pixels.is_empty()&&!drawing.edit_mask};
    let temp;
    let doc=if demo{temp=sample()?;&temp}else{drawing};
    let mut job=Job::single(doc,Op::Grade(fx::Grade::default()),Output::New,visible&&!demo)?;
    job.steps[0].mask=None;
    let proof=fx::Preview::build(doc,&job,LIMIT,BUDGET,ctx)?;
    Ok(Base{proof,job,demo,doc:Arc::new(doc.clone())})
}
fn operation(code:u16,colors:[[u8;3];2])->Op{
    let mut r=fx::definition(code).unwrap().defaults(colors[0],colors[1]);
    if code==18{r.values[0]=8.;}
    Op::Filter(r)
}
fn preview(ctx:&Context,size:[u32;2],data:Vec<[u8;4]>)->TextureHandle{
    let image=egui::ColorImage::from_rgba_unmultiplied(size.map(|x|x as usize),bytemuck::cast_slice(&data));
    ctx.load_texture("effect-example",image,egui::TextureOptions::LINEAR)
}
impl Shelf{
    #[cfg(test)]
    pub(super) fn ready(&self)->Result<bool,String>{
        if !self.error.is_empty(){return Err(self.error.clone());}
        Ok(!self.waiting&&self.job.is_none()&&!self.tiles.is_empty())
    }
    fn poll(&mut self,ctx:&Context){
        let Some(res)=self.job.as_mut().and_then(Ticket::try_take)else{return;};
        self.job=None;
        let batch=match res{Ok(v)=>v,Err(e)=>{self.error=e;return;}};
        self.base=Some(batch.base);
        for (code,result) in batch.result{
            let Ok(v)=result else{self.missing.insert(code);continue;};
            if self.before.is_none(){self.before=Some(preview(ctx,v.size,v.before));}
            self.tiles.insert(code,preview(ctx,v.size,v.after));
            self.order.push_back(code);
        }
        ctx.request_repaint();
    }
    fn keep_visible(&mut self, visible: BTreeSet<u16>) {
        // Retain all visible thumbnails, even on a tall, high-density
        // monitor. The catalogue bounds the maximum working set. Evict
        // oldest offscreen entries first to avoid a redraw/eviction loop.
        let excess = self.tiles.len().saturating_sub(MAX.max(visible.len()));
        if excess > 0 {
            let mut left = excess;
            self.order.retain(|code| {
                if left > 0 && !visible.contains(code) {
                    self.tiles.remove(code);
                    left -= 1;
                    false
                } else { true }
            });
        }
    }
    fn request(&mut self,d:&Desk,visible:bool,items:Vec<u16>)->Result<(),String>{
        self.waiting=!items.is_empty();
        if self.job.is_some()||items.is_empty()||!self.error.is_empty(){return Ok(());}
        let cached=self.base.clone();
        let doc=cached.is_none().then(||d.editor.doc().clone());
        let colors=[d.color,d.background];
        self.job=Some(d.resources.queue()?.submit(Priority::Background,BUDGET,move|ctx|{
            let mut base=match cached{Some(a)=>a,None=>prepare(&doc.ok_or("未选择效果来源")?,visible,ctx)?};
            let mut result=Vec::new();
            for code in items.into_iter().take(4){
                ctx.checkpoint()?;
                base.job.steps[0].op=operation(code,colors);
                let rendered=match base.job.working_bytes(&base.doc,Quality::Preview(LIMIT)){
                    Ok(n) if n<=BUDGET=>base.proof.render(&base.job,0,ctx),
                    _=>Err("缩略图需要更多工作内存".into()),
                };
                result.push((code,rendered));
            }
            Ok(Batch{base,result})
        })?);
        Ok(())
    }
}
fn groups()->Vec<(&'static str,Vec<u16>)>{
    let mut list=vec![("摄影",PHOTO.to_vec()),("结构",SURFACE.to_vec())];
    for def in fx::catalog(){
        if PHOTO.contains(&def.code)||SURFACE.contains(&def.code){continue;}
        if let Some((_,rows))=list.iter_mut().find(|(name,_)|*name==def.group){rows.push(def.code);}
        else{list.push((def.group,vec![def.code]));}
    }
    list
}
fn fit(r:Rect,t:&TextureHandle)->Rect{
    let extent=t.size_vec2();
    Rect::from_center_size(r.center(),extent*(r.width()/extent.x).min(r.height()/extent.y))
}
impl Panel{
    pub(super) fn gallery(&mut self,s:&mut Session,d:&Desk,ui:&mut Ui,screen:Rect,action:&mut Action){
        let scale=(screen.width()/1024.).clamp(0.9,1.36);
        let h=48.*scale;
        let top=Rect::from_min_size(screen.min,vec2(screen.width(),h));
        let bg=ui.painter().clone();
        bg.rect_filled(screen,0.,C::from_rgb(31,32,35));
        let back=Rect::from_min_size(top.min,Vec2::splat(h));
        if icon(ui,back,"fx-previous",Icon::ArrowLeft,"返回画布",false,true).clicked(){*action=Action::Cancel;}
        bg.text(pos2(back.right(),top.center().y),Align2::LEFT_CENTER,"滤镜",FontId::proportional(17.*scale),TEXT);
        let shelf=&mut self.shelf;
        shelf.poll(ui.ctx());
        let compare=Rect::from_min_size(top.right_top()-vec2(h*1.6,0.),vec2(h*1.5,h));
        let hit=ui.interact(compare,ui.id().with("fx-compare"),Sense::click_and_drag());
        shelf.compare=hit.is_pointer_button_down_on();
        bg.text(compare.center(),Align2::CENTER_CENTER,"比较",FontId::proportional(13.*scale),if shelf.compare{LIGHT}else{TEXT});
        let extra=Rect::from_min_size(compare.left_top()-vec2(h*1.5,0.),vec2(h*1.45,h));
        if ui.interact(extra,ui.id().with("more-fx"),Sense::click()).clicked(){self.detach=true;}
        bg.text(extra.center(),Align2::CENTER_CENTER,"完整面板",FontId::proportional(12.*scale),DIM);
        let msg=if !shelf.error.is_empty(){shelf.error.as_str()}
            else if shelf.base.as_ref().is_some_and(|b|b.demo){"空图层 · 示例图"}
            else if s.visible{"可见图层"}else{"当前图层"};
        if screen.width()>410.{bg.text(top.center(),Align2::CENTER_CENTER,msg,FontId::proportional(12.*scale),DIM);}
        let margin=16.*scale;
        let body=Rect::from_min_max(screen.min+vec2(margin,h),screen.max-vec2(margin,0.));
        let mut scroll=section(ui,"quick-effect-list",body);
        let mut needed=Vec::new();
        let mut visible=BTreeSet::new();
        let mut pick=None;
        ScrollArea::vertical().id_salt("quick-effect-scroll").auto_shrink([false,false]).show(&mut scroll,|ui|{
            ui.spacing_mut().item_spacing.y=0.;
            let cols=((ui.available_width()/(125.*scale)).round()as usize).clamp(2,10);
            let w=ui.available_width()/cols as f32;
            for (title,codes)in groups(){
                let (name,_)=ui.allocate_exact_size(vec2(ui.available_width(),45.*scale),Sense::hover());
                if ui.is_rect_visible(name){ui.painter().text(name.left_center()+vec2(8.,5.),Align2::LEFT_CENTER,title,FontId::proportional(14.*scale),DIM);}
                for row in codes.chunks(cols){
                    let (area,_)=ui.allocate_exact_size(vec2(ui.available_width(),w*0.74+27.*scale),Sense::hover());
                    if !ui.is_rect_visible(area){continue;}
                    for (j,&code) in row.iter().enumerate(){
                        let mut rect=Rect::from_min_size(area.min+vec2(w*j as f32,0.),vec2(w,area.height()));
                        rect=rect.shrink2(vec2(0.8,0.));
                        let tile=Rect::from_min_max(rect.min,rect.max-vec2(0.,26.*scale));
                        let hit=ui.interact(rect,ui.id().with(("filter-thumbnail",code)),Sense::click());
                        let p=ui.painter_at(rect);
                        p.rect_filled(tile,1.,if hit.hovered(){C::from_gray(86)}else{PANEL});
                        visible.insert(code);
                        if !shelf.tiles.contains_key(&code)&&!shelf.missing.contains(&code){needed.push(code);}
                        if let Some(t)=if shelf.compare{shelf.before.as_ref()}else{shelf.tiles.get(&code)}{
                            p.image(t.id(),fit(tile,t),Rect::from_min_max(Pos2::ZERO,pos2(1.,1.)),C::WHITE);
                        }else if shelf.missing.contains(&code){
                            glyph(ui,tile,Icon::SlidersHorizontal,20.*scale,DIM);
                        }
                        let label=fx::definition(code).unwrap().name;
                        let font=(w/(label.chars().count().max(1)as f32+0.5)).min(11.4*scale).max(8.);
                        p.text(rect.center_bottom()-vec2(0.,14.*scale),Align2::CENTER_CENTER,label,FontId::proportional(font),
                            if hit.hovered(){LIGHT}else{TEXT});
                        if hit.clicked(){pick=Some(code);}
                    }
                }
            }
        });
        shelf.keep_visible(visible);
        if let Some(code)=pick{
            let op=operation(code,[d.color,d.background]);
            self.shelf.job=None;
            self.select(op,&mut s.step);
        }else if let Err(e)=self.shelf.request(d,s.visible,needed){self.shelf.error=e;}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn all_effects_are_present_once_with_the_real_recipe(){
        let mut keys=BTreeSet::new();
        for (_,row)in groups(){
            for code in row{
                assert!(keys.insert(code));
                operation(code,[[0;3];2]).validate().unwrap();
            }
        }
        assert_eq!(keys.len(),fx::catalog().len());
    }
}
