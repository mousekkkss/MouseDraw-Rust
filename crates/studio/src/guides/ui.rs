use super::*;
use egui::{DragValue,Slider,ComboBox,ScrollArea};
mod lines;
mod rulers;
mod preview;
mod history;

#[derive(Clone,Copy,PartialEq,Eq)]
enum Tab{Edit,Camera,Symmetry,Options}
#[derive(Clone,Copy)]
enum Handle{Pan(Vec2),Line(usize),Point(usize),Center,Trial}
pub(super) struct Dialog{
    code:u16,
    pub state:State,pub selected:usize,pub prefs:Preferences,pub symmetry:Symmetry,
    size:[u32;2],dpi:f64,layer:String,area:Bounds,selection:Option<Bounds>,
    base:Book,layout:Layout,selected_area:bool,invalid:Option<String>,error:Option<String>,
    pub(super) grid:bool,pub(super) scales:bool,tab:Tab,kind:Kind,node:usize,cam:Camera,arms:u8,
    handle:Option<Handle>,pan:Vec2,zoom:f32,fit_nodes:bool,fixed_view:Option<View>,
    history:history::Changes,
    canvas:crate::display::Projection,trial:bool,place:bool,practice:Vec<Vec<Point>>,constraint:Option<Constraint>,
    view_revision:Option<u64>,
}
fn choose<T:Copy+PartialEq>(ui:&mut Ui,id:&str,value:&mut T,entries:&[(T,&str)])->bool{
    let label=entries.iter().find(|(v,_)|*v==*value).map_or("",|v|v.1);
    let old=*value;
    ComboBox::from_id_salt(id).selected_text(label).show_ui(ui,|ui|{
        for &(v,text) in entries{ui.selectable_value(value,v,text);}
    });
    *value!=old
}
fn color_button(ui:&mut Ui,c:&mut String){
    let mut rgb=core::rgb(c).unwrap_or([18,201,228]);
    if ui.color_edit_button_srgb(&mut rgb).changed(){*c=core::hex(rgb);}
}
fn axis_name(axis:Axis)->&'static str{if axis==Axis::X{"垂直"}else{"水平"}}
fn position(ui:&mut Ui,current:Point)->Option<Point>{
    let mut p=current;
    ui.horizontal_wrapped(|ui|{
        ui.add(DragValue::new(&mut p.x).prefix("X  ").speed(0.5).range(-1e7..=1e7));
        ui.add(DragValue::new(&mut p.y).prefix("Y  ").speed(0.5).range(-1e7..=1e7));
    });
    (p!=current).then_some(p)
}
impl Dialog{
    pub(super) fn new(code:u16,a:&Guides,doc:&Document,symmetry:Symmetry)->Self{
        let base=a.state.guides.clone();
        let state=a.state.clone();
        let selection=doc.selection.as_ref().and_then(|s|s.bounds()).map(|[x,y,z,w]|Bounds::new(Point::new(x as f64,y as f64),Point::new(z as f64,w as f64)));
        let layer=if code==230{core::layer_name(doc,doc.active)}else{String::new()};
        let mut out=Self{
            code,state,selected:0,prefs:a.prefs.clone(),symmetry,size:doc.dimensions(),dpi:doc.dpi as f64,layer,area:full(doc),selection,
            base,layout:Layout{color:a.prefs.guide,..Default::default()},selected_area:false,invalid:None,error:None,
            grid:false,scales:false,tab:Tab::Edit,kind:Kind::Perspective2,node:0,cam:Camera::default(),
            arms:if let Symmetry::Radial(n)=symmetry.base(){n}else{6},
            handle:None,pan:Vec2::ZERO,zoom:1.,fit_nodes:true,fixed_view:None,
            history:history::Changes::limit_for(a.root.as_ref().map_or(0,|v|v.len()).saturating_mul(4).saturating_add(256*1024)),
            canvas:Default::default(),trial:false,place:false,practice:Vec::new(),constraint:None,view_revision:None,
        };
        match code{
            226=>out.add_guide(Axis::X),
            227=>out.rebuild_layout(),
            230=>out.current_ruler(),
            _=>{}
        }
        out
    }
    pub(super) fn begin_kind(&mut self,kind:Kind){
        self.kind=kind;
        match self.state.rulers.add(Ruler::new(kind,self.size)){
            Ok(())=>self.current_ruler(),
            Err(error)=>self.error=Some(error),
        }
    }
    fn title(&self)->&'static str{
        match self.code{225=>"管理参考线",226=>"新建参考线",227=>"新建参考线布局",228=>"标尺与网格",229=>"吸附设置",_=>"尺规与透视"}
    }
    pub(super) fn release_preview(&mut self){self.canvas=Default::default();}
    #[cfg(test)]
    pub(super) fn example(&mut self){
        let mut r=Ruler::new(Kind::Perspective2,self.size);
        r.planes=[false,false,true];r.rays=8;
        self.state.rulers.add(r).unwrap();
        self.current_ruler();
    }
    fn controls(&mut self,ui:&mut Ui){
        ui.spacing_mut().interact_size.y=29.;
        ui.spacing_mut().slider_width=(ui.available_width()-130.).clamp(76.,174.);
        match self.code{
            225|226=>self.lines(ui),
            227=>self.layout_options(ui),
            228=>self.grid_options(ui),
            229=>self.snap_options(ui),
            _=>self.rulers(ui)
        }
    }
    fn show(&mut self,ctx:&Context,doc:&Document,revision:u64)->Option<bool>{
        if self.view_revision!=Some(revision){self.release_preview();self.view_revision=Some(revision);}
        self.begin_history();
        let avail=ctx.screen_rect().size()-vec2(44.,48.);
        let wide=avail.x>=665.&&self.code!=229;
        let width=avail.x.min(if self.code==229{424.}else if wide{956.}else{522.}).max(200.);
        let mut decision=None;
        let result=egui::Modal::new("layout-guides".into()).show(ctx,|ui|{
            ui.set_width(width);
            ui.spacing_mut().item_spacing=vec2(7.,6.);
            let c=widgets::color(ui);
            ui.horizontal(|ui|{
                ui.heading(self.title());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if widgets::icon(ui,Icon::X,"取消修改",false,30.).clicked(){decision=Some(false);}
                    self.history_controls(ui,width);
                });
            });
            ui.separator();
            let err=self.error.clone().or_else(||self.invalid.clone());
            let height=(avail.y-if err.is_some(){142.}else{106.}).clamp(96.,634.);
            if wide{
                ui.horizontal_top(|ui|{
                    let side=width.min(812.)*0.42;
                    ui.vertical(|ui|{
                        ui.set_width(width-side-12.);
                        self.preview(ui,height,doc);
                    });
                    ui.vertical(|ui|{
                        ui.set_width(side);
                        ScrollArea::vertical().id_salt(("layout-controls",self.code)).max_height(height).auto_shrink([false,false])
                            .show(ui,|ui|self.controls(ui));
                    });
                });
            }else{
                ScrollArea::vertical().id_salt(("layout-phone",self.code)).max_height(height).auto_shrink([false,true])
                    .show(ui,|ui|{
                        if self.code!=229{self.preview(ui,(height*0.46).clamp(158.,308.),doc);ui.add_space(6.);}
                        self.controls(ui);
                    });
            }
            ui.separator();
            if let Some(text)=err{ui.colored_label(c.accent,text);}
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                let ready=self.invalid.is_none()&&!(self.prefs.locked&&matches!(self.code,226|227));
                let ok=egui::Button::new(egui::RichText::new("确定").color(C::WHITE)).fill(c.accent).min_size(vec2(78.,34.));
                if ui.add_enabled(ready,ok).clicked(){decision=Some(true);}
                if ui.add_sized([72.,34.],egui::Button::new("取消")).clicked(){decision=Some(false);}
                if width>394.&&self.code!=229{ui.weak("拖动预览调整位置");}
            });
        });
        if !ctx.input(|i|i.pointer.any_down()){self.finish_change();}
        if result.should_close(){Some(false)}else{decision}
    }
}
impl Desk{
    pub fn guides_ui(&mut self,ctx:&Context){
        let Some(mut dialog)=self.aids.dialog.take()else{return;};
        match dialog.show(ctx,self.editor.doc(),self.editor.revision()){
            Some(true)=>{
                if let Err(e)=self.save_guides(dialog.state.clone(),"设置参考线与尺规"){
                    dialog.error=Some(e);self.aids.dialog=Some(dialog);return;
                }
                if dialog.code==228{self.grid=dialog.grid;self.rulers=dialog.scales;}
                if matches!(dialog.code,226|227){dialog.prefs.show=true;}
                self.aids.restore_preferences(dialog.prefs);
                self.shell.options.symmetry=dialog.symmetry;
                ctx.request_repaint();
            }
            Some(false)=>{ctx.request_repaint();}
            None=>self.aids.dialog=Some(dialog),
        }
    }
}
