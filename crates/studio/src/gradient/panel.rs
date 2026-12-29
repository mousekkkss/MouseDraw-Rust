use super::*;
use crate::dock::chrome::{section,center};
use preview::{Overlay,Mode};
use controls::{Controls,combo};
use files::{Files,Save};
use strips::Cache;
mod bank;
mod material;
mod layout;
mod touch;

#[derive(Clone,Copy,PartialEq,Eq)]
pub(super)enum Page{Stops,Shape,Layer}
#[derive(Clone)]
pub(super)struct Value{
    pub recipe:Recipe,
    pub source:Option<Pattern>,
}
impl PartialEq for Value{
    fn eq(&self,other:&Self)->bool{
        self.recipe==other.recipe&&match (&self.source,&other.source){
            (None,None)=>true,
            (Some(a),Some(b))=>a.width==b.width&&a.height==b.height&&a.pixels.same(&b.pixels),
            _=>false
        }
    }
}
pub(super)struct Panel{
    pub target:Target,pub value:Value,pub configure:bool,
    page:Page,control:Controls,
    start:Value,last:Value,before:Vec<Value>,after:Vec<Value>,
    tracking:bool,mode:Mode,overlay:Overlay,dirty:bool,
    touch:Option<touch::Touch>,pattern_rect:Option<(Rect,u32)>,
    decode:Option<Ticket<Pattern>>,choosing:Option<u64>,
    bank:bank::Choice,material:material::State,
    #[cfg(test)]pub bounds:[Rect;4],
}
impl Panel{
    pub fn new(d:&Desk,recipe:Recipe,source:Option<Pattern>,page:Page,configure:bool)->Self{
        let value=Value{recipe,source};
        let mut control=Controls::default();
        if let Some(node)=d.gradient.focus{control.focus(node);}
        Self{target:Target::new(d),last:value.clone(),start:value.clone(),value,configure,
            page,control,before:vec![],after:vec![],tracking:false,
            mode:Mode::Composite,overlay:Default::default(),dirty:true,touch:None,pattern_rect:None,
            decode:None,choosing:None,bank:Default::default(),material:Default::default(),
            #[cfg(test)]bounds:[Rect::NOTHING;4]}
    }
    pub fn activate(&mut self,node:Node){self.control.focus(node);}
    fn check(&self,d:&Desk)->Result<()>{
        if !self.target.matches(d){return Err("文档或选区已更改".into());}
        if !self.configure{self.value.recipe.check(d.editor.doc())?;}
        if matches!(self.value.recipe.spec.fill,Some(Material::Pattern(_)))&&self.value.source.is_none(){return Err("请先选用图案".into());}
        self.value.recipe.spec.clone().validate()
    }
    pub fn reset_graphics(&mut self){
        self.cancel_pattern_gesture();self.pattern_rect=None;
        self.overlay.clear();self.material.clear();self.dirty=true;self.tracking=false;
    }
    pub fn read_pattern(&mut self,d:&Desk)->Result<()>{
        let spec=self.value.recipe.spec.clone();
        let Some(Material::Pattern(p))=&spec.fill else{return Ok(());};
        if self.value.source.is_some(){return Ok(());}
        let (name,width,height)=(p.tile.name.clone(),p.tile.width,p.tile.height);
        let doc=d.editor.doc().clone();
        let max=(d.resources.limits.bytes()/3).min(264*MIB);
        self.decode=Some(d.resources.queue()?.submit(Priority::Interactive,max,move|ctx|{
            let pixels=fill::pattern_tile(&doc,&spec,&mut fill::Work::new(ctx,max))?.ok_or("图案源不可用")?;
            Ok(Pattern{width,height,name,pixels})
        })?);
        Ok(())
    }
    pub fn use_pattern(&mut self,p:Pattern){
        let spec=&mut self.value.recipe.spec;
        let Some(Material::Pattern(old))=&mut spec.fill else{return;};
        let h=f64::from(p.height)/old.tile.height.max(1)as f64;
        let w=f64::from(p.width)/old.tile.width.max(1)as f64;
        old.tile=Swatch::new(p.name.clone(),[p.width,p.height]);
        spec.end=spec.start.translated((spec.end.x-spec.start.x)*w,(spec.end.y-spec.start.y)*w);
        spec.axis=spec.start.translated((spec.axis.x-spec.start.x)*h,(spec.axis.y-spec.start.y)*h);
        self.value.source=Some(p);self.dirty=true;self.control.warning.clear();self.decode=None;
    }
    pub fn use_preset(&mut self,p:Ramp,custom:Option<usize>){
        if self.value.recipe.spec.fill.is_some(){return;}
        self.control=Default::default();
        self.value.recipe.spec.ramp=p;
        self.bank.current=custom;
        self.dirty=true;
    }
    pub fn tick(&mut self,d:&Desk){
        if let Some(result)=self.decode.as_mut().and_then(Ticket::try_take){
            self.decode=None;
            match result{
                Ok(p)=>{
                    self.last.source=Some(p.clone());
                    self.start.source=Some(p.clone());
                    self.value.source=Some(p);self.dirty=true;
                }
                Err(e)=>self.control.warning=e,
            }
        }
        if !d.patterns.modal()&&!d.materials.modal()&&let Some(n)=self.choosing.take()&&d.pattern_serial()!=n
            &&let Some(pattern)=d.current_pattern(){self.use_pattern(pattern);}
        if self.page==Page::Shape||self.value.recipe.spec.fill.is_some(){
            if self.dirty&&self.decode.is_none(){
                self.overlay.request_mode(d,self.value.recipe.clone(),self.value.source.clone(),self.mode);
                self.dirty=false;
            }
            self.overlay.update(d,!self.tracking&&self.touch.is_none());
        }
    }
    fn update(&mut self,down:bool,d:&Desk){
        if self.touch.is_some(){return;}
        if self.value!=self.last{
            if !self.tracking{
                if self.before.len()>=64{self.before.remove(0);}
                self.before.push(self.last.clone());
            }
            self.after.clear();
            self.last=self.value.clone();
            self.dirty=true;self.tracking=down;
            d.context.request_repaint();
        }
        if !down&&self.tracking{
            self.tracking=false;self.dirty=true;
            d.context.request_repaint();
        }
    }
    pub fn history(&mut self,redo:bool){
        if self.touch.is_some(){self.cancel_pattern_gesture();return;}
        let (from,to)=if redo{(&mut self.after,&mut self.before)}else{(&mut self.before,&mut self.after)};
        if let Some(v)=from.pop(){
            to.push(std::mem::replace(&mut self.value,v));self.restored();
        }
    }
    fn restored(&mut self){
        self.last=self.value.clone();self.dirty=true;self.tracking=false;
        self.control=Default::default();self.bank.current=None;
    }
    fn undo_buttons(&mut self,ui:&mut Ui,side:f32){
        for (redo,symbol,name)in [(false,Icon::Undo2,"撤销"),(true,Icon::Redo2,"重做")]{
            ui.add_enabled_ui(if redo{!self.after.is_empty()}else{!self.before.is_empty()},|ui|{
                if icon(ui,symbol,name,false,side).clicked(){self.history(redo);ui.ctx().request_repaint();}
            });
        }
    }
    fn tabs(ui:&mut Ui,r:Rect,names:&[(Page,&str)],which:&mut Page){
        let c=widgets::color(ui);
        ui.painter().rect_filled(r,5.,c.field);
        let w=(r.width()-6.)/names.len()as f32;
        for (i,&(key,name))in names.iter().enumerate(){
            let a=cell(r.left()+3.+i as f32*w,r.top()+3.,w,r.height()-6.);
            let click=ui.interact(a,ui.make_persistent_id(name),Sense::click());
            if click.clicked(){*which=key;}
            let on=*which==key;
            if on||click.hovered(){ui.painter().rect_filled(a,3.,if on{c.sheet}else{c.hover});}
            center(ui,a,name,12.5,if on{c.accent}else{c.text});
        }
    }
}
pub(super)fn initial_pattern()->Pattern{crate::patterns::builtins()[2].clone()}
#[cfg(test)]impl Panel{
    pub(super)fn demo(&mut self,name:&str){
        if name=="gradient-noise"{self.value.recipe.spec.ramp.style=Type::Noise;self.control.current=Track::Alpha.node(0);}
        if name=="gradient-curve"{
            let mut ramp=fill::preset::builtins().into_iter().find(|r|r.name=="晚霞").unwrap();
            self.control.current=Track::Color.node(3);
            self.control.graph=true;self.control.selected=Some(0);
            ramp.colors[3].stop.curve.push(Point{x:0.46,y:0.79});ramp.colors[3].stop.mid=0.63;
            self.value.recipe.spec.ramp=ramp;
        }
        if name=="gradient-range"{self.page=Page::Shape;}
        self.last=self.value.clone();
    }
    pub(super)fn proof_rect(&self)->Rect{self.pattern_rect.unwrap().0}
    pub(super)fn undo_len(&self)->usize{self.before.len()}
    pub(super)fn ready(&self)->Result<bool>{
        if self.page==Page::Stops{return Ok(true);}
        if !self.overlay.error.is_empty(){return Err(self.overlay.error.clone());}
        Ok(!self.dirty&&self.decode.is_none()&&!self.overlay.active()&&self.overlay.image.is_some())
    }
    pub(super) fn change(&mut self,d:&Desk,x:f64,drag:bool){self.value.recipe.spec.ramp.colors[0].stop.at=x;self.update(drag,d);}
}
