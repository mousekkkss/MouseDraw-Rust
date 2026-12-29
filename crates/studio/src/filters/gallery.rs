//! Gallery drafts remain local to the dialog. Committing an editable step,
//! its depth snapshot and an optional alpha channel is one editor operation.
use super::*;
use crate::{dock::chrome::{cell,section},widgets::icon};
use fx::{Gallery,Mode,Pin,LensSource,MotionNode,MotionPath,Fidelity,NoiseType};
use lucide_icons::Icon;
use std::sync::Arc;
mod board;
mod controls;
pub(super) use controls::slider;
#[derive(Default,Clone,Copy,PartialEq,Eq)]
enum View{#[default] Result,Source,Amount,Depth}
#[derive(Default)]
pub(super) struct Panel{
    pin:usize,node:usize,tab:u8,combined:bool,hide:bool,view:View,
    pub save_mask:bool,
    drag:Option<board::Drag>,
    gesture:bool,undo:Vec<Step>,redo:Vec<Step>,
    stored:Option<(fx::Lens,Mask)>,
}
impl Panel{
    pub fn overlay(&self)->Option<bool>{
        match self.view{View::Amount=>Some(false),View::Depth=>Some(true),_=>None}
    }
    pub fn for_step(step:&Step)->Self{
        let mut panel=Self::default();
        if let Op::Gallery(g)=&step.op{
            panel.combined=g.enabled.len()>1;
            panel.stored=step.depth.clone().map(|mask|(g.lens.clone(),mask))
        }
        panel
    }
    fn reset_selection(&mut self){self.pin=0;self.node=0;self.drag=None}
    fn enter(&mut self,g:&mut Gallery,mode:Mode){
        self.reset_selection();self.tab=0;
        g.mode=mode;
        if !self.combined{g.enabled.clear()}
        if !g.enabled.contains(&mode){g.enabled.push(mode)}
        if mode==Mode::Path&&g.path.is_empty(){self.add(g,[0.5;2])}
        else if mode!=Mode::Path&&g.pins(mode).is_empty(){self.add(g,[0.5;2])}
    }
    fn undo(&mut self,current:&mut Step,redo:bool)->bool{
        let (from,to)=if redo{(&mut self.redo,&mut self.undo)}else{(&mut self.undo,&mut self.redo)};
        if let Some(prior)=from.pop(){
            to.push(std::mem::replace(current,prior));self.reset_selection();self.gesture=false;
            if let Op::Gallery(g)=&current.op{self.combined=g.enabled.len()>1}
            if current.depth.is_none()&&self.view==View::Depth{self.view=View::Result}
            true
        }else{false}
    }
    fn changed(&mut self,previous:Step,pressed:bool){
        if !self.gesture{
            if self.undo.len()>=40{self.undo.remove(0);}
            self.undo.push(previous);
            self.redo.clear();
        }
        self.gesture=pressed;
    }
    fn modes(&mut self,g:&mut Gallery,ui:&mut Ui){
        ScrollArea::horizontal().id_salt("blur-modes").show(ui,|ui|{
            ui.horizontal_centered(|ui|{
                if g.mode==Mode::Lens{ui.strong("镜头模糊");}
                else{
                    for (mode,name) in Mode::GROUP.into_iter().zip(["场景","光圈","移轴","路径","旋转"]){
                        let label=if g.enabled.contains(&mode){format!("● {name}")}else{format!("○ {name}")};
                        if ui.selectable_label(g.mode==mode,label).clicked(){self.enter(g,mode)}
                    }
                    if ui.checkbox(&mut self.combined,"叠加").changed()&&!self.combined{
                        g.enabled.retain(|v|*v==g.mode)
                    }
                    let mut on=g.enabled.contains(&g.mode);
                    if ui.checkbox(&mut on,"启用").changed(){
                        if on{g.enabled.push(g.mode)}else{g.enabled.retain(|m|*m!=g.mode)}
                    }
                }
                ui.separator();
                ui.selectable_value(&mut g.quality,Fidelity::Normal,"标准");
                ui.selectable_value(&mut g.quality,Fidelity::High,"精细");
            })
        });
    }
    fn tools(&mut self,ui:&mut Ui,display:&mut proof::Display,g:&Gallery){
        ScrollArea::horizontal().id_salt("blur-proof-tools").show(ui,|ui|{
            ui.horizontal_centered(|ui|{
                if icon(ui,Icon::MousePointer2,"编辑控制点",!display.pan,31.).clicked(){display.pan=false}
                if icon(ui,Icon::Hand,"平移预览",display.pan,31.).clicked(){display.pan=true}
                if icon(ui,if self.hide{Icon::EyeOff}else{Icon::Eye},"显示或隐藏控制点",!self.hide,31.).clicked(){self.hide=!self.hide}
                ui.separator();
                ui.selectable_value(&mut self.view,View::Source,"原图");
                ui.selectable_value(&mut self.view,View::Result,"效果");
                ui.selectable_value(&mut self.view,View::Amount,"模糊蒙版");
                if g.needs_depth(){ui.selectable_value(&mut self.view,View::Depth,"深度图");}
            })
        });
        display.before=self.view==View::Source
    }
    fn status(&mut self,ui:&mut Ui,display:&mut proof::Display,image:Option<Rect>,g:&Gallery,pending:bool){
        ui.horizontal_centered(|ui|{
            if icon(ui,Icon::Minus,"缩小",false,29.).clicked(){display.zoom=(display.zoom/1.25).max(0.05)}
            let percent=image.map_or(0.,|a|100.*a.width()/g.width as f32);
            if ui.button(format!("{percent:.0}%")).on_hover_text("原始大小").clicked(){
                display.fit();if percent>0.{display.zoom=(100./percent).clamp(0.05,32.)}
            }
            if icon(ui,Icon::Plus,"放大",false,29.).clicked(){display.zoom=(display.zoom*1.25).min(32.)}
            if icon(ui,Icon::Maximize,"适应预览",false,29.).clicked(){display.fit()}
            if pending{ui.spinner();}
            if ui.available_width()>235.{
                let help=if display.pan{"拖动平移 · 滚轮缩放"}else{match g.mode{
                    Mode::Path=>"点按添加路径 · 双击插入节点",
                    Mode::Lens if g.needs_depth()=>"点按预览指定焦平面",
                    Mode::Lens=>"切换深度来源后可点按对焦",
                    _=>"点按添加 · 拖动外环调节强度"
                }};
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{ui.weak(help);});
            }
        });
    }
}
impl Session{
    pub(super) fn gallery_ui(&mut self,ui:&mut Ui,r:Rect,d:&Desk,footer:&mut Ui,action:&mut Action){
        let Op::Gallery(model)=&self.step.op else{return};
        let mut draft=(**model).clone();
        let before=self.step.clone();
        let old_overlay=self.gallery.overlay();
        let compact=browser::compact_layout(r.size());
        let c=Chrome::from_visuals(ui.visuals());
        let h=if compact{37.}else{48.};
        let mut modes=section(ui,"blur-modes",cell(r.left()+9.,r.top(),r.width()-18.,h));
        self.gallery.modes(&mut draft,&mut modes);
        let mut canvas=cell(r.left(),r.top()+h+1.,r.width(),r.height()-h-1.);
        let mut controls=canvas;
        if compact&&canvas.height()>295.{
            controls.min.y=canvas.bottom()-(canvas.height()*0.43).min(460.);
            canvas.max.y=controls.top()-1.;
        }else{
            controls.min.x=canvas.right()-(canvas.width()*if compact{0.39}else{0.37}).min(366.);
            canvas.max.x=controls.left()-1.;
        }
        ui.painter().rect_filled(controls,0.,c.mist);
        let mut tools=section(ui,"blur-tools",cell(canvas.left()+7.,canvas.top(),canvas.width()-14.,h));
        self.gallery.tools(&mut tools,&mut self.compare,&draft);
        let view=cell(canvas.left(),canvas.top()+h,canvas.width(),(canvas.height()-h-37.).max(20.));
        let mut image=None;
        if let Some((dst,reply))=self.compare.interactive(ui,view,true){
            image=Some(dst);
            let pan=self.compare.pan||ui.input(|i|i.key_down(egui::Key::Space));
            self.gallery.board(ui,view,dst,reply,&mut draft,&self.step,pan)
        }
        let mut status=section(ui,"blur-status",cell(canvas.left()+6.,canvas.bottom()-36.,canvas.width()-12.,36.));
        self.gallery.status(&mut status,&mut self.compare,image,&draft,self.proof.is_some());
        let mut settings=section(ui,"blur-settings",controls.shrink2(vec2(10.,5.)));
        let mut edited=self.gallery.controls(&mut settings,d,&mut draft,&mut self.step,&self.stack);
        let mut navigate=None;let mut commit=false;
        let can_apply=self.proof.is_none()&&self.error.is_empty()&&!self.changed;
        let nested=self.nested;
        let commands=|ui:&mut Ui|{
            let available=!self.gallery.undo.is_empty();
            ui.add_enabled_ui(available,|ui|if icon(ui,Icon::Undo2,"撤销调整",false,29.).clicked(){navigate=Some(false)});
            ui.add_enabled_ui(!self.gallery.redo.is_empty(),|ui|if icon(ui,Icon::Redo2,"重做调整",false,29.).clicked(){navigate=Some(true)});
            if icon(ui,Icon::RotateCcw,"重置画廊",false,29.).clicked(){
                draft=Gallery::new(draft.mode,d.editor.doc().dimensions());
                self.gallery.reset_selection();self.gallery.combined=false;self.gallery.view=View::Result;
                self.step.depth=None;edited=true;
            }
            if self.step.mask.is_some(){edited|=ui.checkbox(&mut self.step.mask_enabled,"选区范围").changed()}
            if !self.nested{ui.checkbox(&mut self.gallery.save_mask,"蒙版存到通道");}
            if !self.nested{
                let name=|out|match out{
                    Output::Stack|Output::NewStack=>"可编辑滤镜",Output::New=>"新建图层",Output::Replace=>"应用到像素"
                };
                let old=self.output;
                egui::ComboBox::from_id_salt("blur-output").width(103.).selected_text(name(self.output)).show_ui(ui,|ui|{
                    if !self.locked&&!self.visible&&!effect::protected(d.editor.doc().active_layer()){
                        ui.selectable_value(&mut self.output,Output::Replace,name(Output::Replace));
                    }
                    ui.selectable_value(&mut self.output,Output::New,name(Output::New));
                    if !d.editor.doc().edit_mask{
                        let stack=if self.visible||self.locked{Output::NewStack}else{Output::Stack};
                        ui.selectable_value(&mut self.output,stack,name(stack));
                    }
                });
                edited|=old!=self.output;
            }
        };
        footer.horizontal_centered(|ui|{
            let width=(ui.available_width()-145.).max(30.);
            ui.allocate_ui(vec2(width,35.),|ui|{
                ScrollArea::horizontal().id_salt("blur-options").show(ui,|ui|ui.horizontal_centered(commands));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                commit=browser::primary(ui,if nested{"更新"}else{"应用"},can_apply);
                if ui.button("取消").clicked(){*action=Action::Cancel}
            });
        });
        let keys=ui.input(|i|(i.modifiers.command,i.modifiers.shift,i.key_pressed(egui::Key::Z),i.key_pressed(egui::Key::Y),i.pointer.any_down()));
        if !ui.ctx().wants_keyboard_input()&&keys.0&&(keys.2||keys.3){navigate=Some(keys.1||keys.3)}
        if let Some(redo)=navigate{
            if self.gallery.undo(&mut self.step,redo){self.invalidate()}
            return
        }
        let same=matches!(&before.op,Op::Gallery(prior) if **prior==draft);
        if !same{self.step.op=Op::Gallery(Arc::new(draft));edited=true}
        if edited{
            self.gallery.changed(before,keys.4);self.invalidate()
        }else if old_overlay!=self.gallery.overlay(){self.invalidate()}
        if !keys.4{self.gallery.gesture=false}
        if commit&&!self.changed{
            if !self.nested{*action=Action::Apply}
            else{
                if let Some(slot)=self.edit{self.stack.steps[slot]=self.step.clone()}else{self.stack.steps.push(self.step.clone())}
                self.page=Page::Manage;self.nested=false;self.edit=None;self.draft=true;self.invalidate()
            }
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn a_drag_undo_is_atomic_and_copies_are_independent(){
        let mut g=Gallery::new(Mode::Iris,[650,425]);
        let mut step=Step::new(Op::Gallery(g.clone().into()),None);
        let mut panel=Panel::default();
        for x in [0.1,0.2,0.35,0.41]{
            panel.changed(step.clone(),true);
            g.iris[0].x=x;step.op=Op::Gallery(g.clone().into());
        }
        assert_eq!(panel.undo.len(),1);
        assert!(panel.undo(&mut step,false));
        assert!(matches!(&step.op,Op::Gallery(z) if z.iris[0].x==0.5));
        assert!(panel.undo(&mut step,true));
        assert!(matches!(&step.op,Op::Gallery(z) if z.iris[0].x==0.41));
        panel.duplicate(&mut g,0.04);g.iris[1].radius=42.;
        assert_eq!(g.iris[0].radius,15.);
        panel.enter(&mut g,Mode::Path);
        panel.insert(&mut g.path[0],0,None);
        assert_eq!(g.path[0].points.len(),3);
        panel.remove(&mut g,true);
        assert_eq!(g.path[0].points.len(),2)
    }
}
