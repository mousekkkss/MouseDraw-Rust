use super::*;
use egui::{Align,Layout,UiBuilder};
use mousedraw_selection::lab::{Analysis,Kind,Pen,Sample,Tone,Detect,Stroke as Mark};
use lucide_icons::Icon;
mod output;
mod preview;
mod board;
mod inspector;
#[cfg(test)]
mod tests;
use output::{Output,Scope};
use preview::{Picture,Displayed,ViewMode};

fn title(kind:Kind)->&'static str{
    match kind{Kind::Range=>"色彩范围",Kind::Focus=>"焦点区域",Kind::Subject=>"主体",Kind::Sky=>"天空",
        Kind::Objects=>"遮住所有对象",Kind::Refine=>"选择并遮住"}
}
fn section(parent:&mut Ui,rect:Rect)->Ui{
    let mut child=parent.new_child(UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)));
    child.set_clip_rect(rect.intersect(parent.clip_rect()));child
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Cursor{Pan,Pick,More,Less,Draw(Pen)}
pub(super) struct Workspace{
    stamp:jobs::Stamp,options:Analysis,scope:Scope,output:Output,visible:ViewMode,opacity:f32,
    ui_tool:Cursor,diameter:f32,hardness:f32,flow:f32,view:View,drag:Option<Mark>,future:Vec<Mark>,
    error:String,dirty:bool,at:f64,job:Option<Ticket<Picture>>,preview:Option<Displayed>,
    settings_tab:usize,pan_start:Option<Pos2>,compact:bool,
}
impl Workspace{
    #[cfg(test)]
    pub(super) fn ready(&self)->Result<bool,String>{
        if !self.error.is_empty(){return Err(self.error.clone());}
        Ok(self.job.is_none()&&!self.dirty&&self.preview.is_some())
    }
    fn new(d:&Desk,kind:Kind)->Self{
        let doc=d.editor.doc();
        let mut options=Analysis::new(kind);
        options.minimum=((doc.width as f64*doc.height as f64*0.00045).round() as u64).max(1);
        options.origin=Some(if doc.edit_mask&&doc.active_layer().mask.is_some(){
            Input::new(Source::Mask(doc.active),Component::Alpha)
        }else if doc.selection.is_some(){Input::new(Source::Selection,Component::Alpha)}
        else{Input::new(if doc.active_layer().group{Source::Merged}else{Source::Layer(doc.active)},Component::Alpha)});
        if kind==Kind::Range{
            let p=[doc.width/2,doc.height/2];
            let color=mousedraw_canvas::sample(doc,p[0],p[1],false);
            options.samples.push(Sample{point:p.map(|v|v as f32+0.5),color,negative:false});
        }
        let ui_tool=match kind{Kind::Range=>Cursor::Pick,Kind::Subject|Kind::Sky=>Cursor::Draw(Pen::Foreground),_=>Cursor::Draw(Pen::Add)};
        let output=if kind==Kind::Objects{Output::Groups}else{Output::Selection};
        Self{stamp:jobs::Stamp::capture(d),options,scope:Scope::Visible,output,visible:ViewMode::Overlay,opacity:0.5,
            ui_tool,diameter:32.,hardness:0.8,flow:1.,view:View::new(doc.dimensions()),drag:None,future:vec![],
            error:String::new(),dirty:true,at:0.,job:None,preview:None,settings_tab:0,pan_start:None,compact:false}
    }
    fn queue(&mut self,now:f64){
        self.at=now+0.085;self.dirty=true;self.job=None;self.error.clear();
    }
    pub(super) fn release(&mut self){self.preview=None;self.queue(0.);}
    pub(super) fn history(&mut self,redo:bool,now:f64){
        if redo{if let Some(op)=self.future.pop(){self.options.strokes.push(op);}}
        else if let Some(op)=self.options.strokes.pop(){self.future.push(op);}
        self.queue(now);
    }
    fn update(&mut self,desk:&Desk,ctx:&Context){
        if !self.stamp.current(desk){
            self.error="原工程已变化，请关闭后重新打开".into();self.job=None;self.dirty=false;return;
        }
        if let Some(done)=self.job.as_mut().and_then(|job|job.try_take()){
            self.job=None;
            match done{
                Ok(p)=>{
                    self.preview=Some(Displayed{
                        texture:ctx.load_texture("selection-lab",p.image,egui::TextureOptions::LINEAR),
                        colors:p.colors,area:p.area,count:p.count,scale:p.scale,
                    });
                    self.error.clear();
                }
                Err(e)=>self.error=e,
            }
        }
        if !self.dirty{return;}
        if self.at>desk.now{
            ctx.request_repaint_after(Duration::from_secs_f64(self.at-desk.now));return;
        }
        let mut options=self.options.clone();
        let scope=self.scope;
        let doc=desk.editor.doc().clone();
        let selected=desk.selected_layers();
        let (view,opacity)=(self.visible,self.opacity);
        let side=if desk.limit_previews(){448}else if desk.android{704}else{896};
        let budget=(desk.resources.limits.bytes()/3).min(128*MIB);
        self.dirty=false;
        match desk.resources.queue().and_then(|pool|pool.submit(Priority::Background,budget,move|ctx|{
            let src=output::source(&doc,scope,&selected,&mut options);
            preview::render(&src,options,view,opacity,side,Work::new(ctx,budget))
        })){
            Ok(job)=>self.job=Some(job),
            Err(e)=>self.error=e,
        }
    }
    fn show(&mut self,d:&Desk,ctx:&Context)->Option<bool>{
        self.update(d,ctx);
        let size=ctx.screen_rect().size();
        let width=(size.x-48.).clamp(245.,1380.);
        let height=(size.y-42.).clamp(236.,965.);
        self.compact=width<710.||height<415.;
        let mut decision=None;
        let result=egui::Modal::new("select-and-mask".into()).show(ctx,|ui|{
            let (r,_)=ui.allocate_exact_size(vec2(width,height),Sense::hover());
            let c=widgets::color(ui);
            let mut header=section(ui,Rect::from_min_size(r.min,vec2(width,38.)));
            header.horizontal(|ui|{
                ui.add_space(7.);ui.heading(title(self.options.kind));
                if self.job.is_some()||self.dirty{ui.spinner();}
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    if widgets::icon(ui,Icon::X,"取消",false,30.).clicked(){decision=Some(false);}
                    if !self.compact{ui.small("选区");}
                });
            });
            ui.painter().hline(r.x_range(),r.top()+39.,Stroke::new(1.,c.edge));
            let body=Rect::from_min_max(r.min+vec2(3.,43.),r.max-vec2(3.,if self.compact{66.}else{85.}));
            let (board,inspector)=if self.compact{
                if width>height*1.35{
                    let x=body.right()-width.min(240.).min(width*0.46);
                    (Rect::from_min_max(body.min,pos2(x-4.,body.bottom())),Rect::from_min_max(pos2(x,body.top()),body.max))
                }else{
                    let split=body.top()+body.height()*0.59;
                    (Rect::from_min_max(body.min,pos2(body.right(),split-4.)),Rect::from_min_max(pos2(body.left(),split),body.max))
                }
            }else{
                let x=body.right()-(width*0.26).clamp(282.,334.);
                (Rect::from_min_max(body.min,pos2(x-14.,body.bottom())),Rect::from_min_max(pos2(x,body.top()),body.max))
            };
            self.board(&mut section(ui,board),board,d);
            self.inspector(&mut section(ui,inspector),d);
            let mut status=section(ui,Rect::from_min_max(pos2(r.left()+4.,body.bottom()+2.),pos2(r.right()-4.,r.bottom()-39.)));
            status.horizontal(|ui|{
                if !self.error.is_empty(){ui.colored_label(c.accent,&self.error);}
                else if let Some(v)=self.preview.as_ref(){
                    if let Some(n)=v.count{ui.label(format!("{n} 个对象"));}
                    ui.small(format!("选中 {:.2}%",v.area*100.));
                    if !self.compact{
                        ui.small(format!("{} × {} px",d.editor.doc().width,d.editor.doc().height));
                        if self.visible==ViewMode::Overlay&&ui.add(egui::Slider::new(&mut self.opacity,0.0..=1.0).show_value(false).text("叠加强度")).changed(){
                            self.queue(d.now);
                        }
                    }
                }
            });
            let mut footer=section(ui,Rect::from_min_max(pos2(r.left()+4.,r.bottom()-36.),r.max));
            footer.horizontal(|ui|{
                let old=self.output;
                if width>435.{ui.label("输出至");}
                egui::ComboBox::from_id_salt("lab-output").selected_text(self.output.title())
                    .width((width-182.).clamp(82.,212.)).show_ui(ui,|ui|{
                        for kind in [Output::Selection,Output::Mask,Output::GroupMask,Output::Masked,Output::Isolated,Output::Channel,
                            Output::Project,Output::MaskedProject,Output::Groups,Output::Copies,Output::Channels]{
                            if kind.splits()&&self.options.kind!=Kind::Objects{continue;}
                            if kind==Output::GroupMask&&!d.editor.doc().active_layer().group&&d.editor.doc().active_layer().parent.is_none(){continue;}
                            ui.selectable_value(&mut self.output,kind,kind.title());
                        }
                    });
                if old!=self.output&&!self.output.image()&&self.options.cleanup!=0.{
                    self.options.cleanup=0.;self.queue(d.now);
                }
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    let active=self.error.is_empty()&&self.job.is_none()&&!self.dirty&&self.preview.as_ref().is_some_and(|p|p.area>0.);
                    ui.add_enabled_ui(active,|ui|{
                        if ui.add_sized([65.,32.],egui::Button::new("确定").fill(c.pink)).clicked(){decision=Some(true);}
                    });
                    if ui.add_sized([60.,32.],egui::Button::new("取消")).clicked(){decision=Some(false);}
                });
            });
        });
        if result.should_close(){Some(false)}else{decision}
    }
}

impl Desk{
    pub(super) fn open_lab(&mut self,id:u16){
        self.end_channel_edit();
        self.selections.channels.refresh(self.editor.doc());
        let kind=match id{184=>Kind::Range,185=>Kind::Focus,186=>Kind::Subject,187=>Kind::Sky,188=>Kind::Objects,_=>Kind::Refine};
        self.selections.lab=Some(Box::new(Workspace::new(self,kind)));
    }
    pub(super) fn lab_window(&mut self,ctx:&Context){
        let Some(mut state)=self.selections.lab.take()else{return;};
        match state.show(self,ctx){
            Some(true)=>{
                let Workspace{options,output,scope,..}=*state;
                let selected=self.selected_layers();
                self.select_job(title(options.kind),move|d,_,w|output::apply(d,options,scope,&selected,output,w));
            }
            Some(false)=>{}
            None=>self.selections.lab=Some(state),
        }
    }
}
