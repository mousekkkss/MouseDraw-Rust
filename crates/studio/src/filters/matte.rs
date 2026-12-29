use super::*;
use fx::{MatteMode,Matting};
use crate::{dock::chrome::{cell,section},widgets::icon};
use lucide_icons::Icon;
#[derive(Default,PartialEq,Clone,Copy)]
enum View{#[default] Compare,Before,After}
#[derive(Default)]
pub(super) struct Panel{
    view:View,background:usize,include:bool,pick:bool,
}
const MODES:[MatteMode;4]=[MatteMode::Defringe,MatteMode::White,MatteMode::Black,MatteMode::Custom];
const BACKGROUNDS:[(&str,Option<C>);5]=[
    ("透明网格",None),("白色背景",Some(C::WHITE)),("黑色背景",Some(C::from_rgb(22,23,27))),
    ("灰色背景",Some(C::from_rgb(128,128,128))),("绿松石色背景",Some(C::from_rgb(51,184,156)))
];
impl Session{
    pub(super) fn matte(d:&Desk,code:u16)->Result<Self,String>{
        let doc=d.editor.doc();let layer=doc.active_layer();
        if layer.group||effect::adjustment(layer)||!doc.editable(layer.id){return Err("请先选中可见且未锁定的像素图层".into())}
        let mut panel=Self::new(d,Page::Browser)?;
        let mut options=Matting::new(MODES[(code-147) as usize]);
        options.density=layer.mask_density;
        if options.mode==MatteMode::Custom{options.color=d.background}
        panel.step=Step::new(Op::Matting(options),doc.selection.as_ref());
        panel.locked=doc.edit_mask||effect::protected(layer)||layer.lock_pixels;
        panel.output=if panel.locked{Output::New}else{Output::Replace};
        panel.visible=false;panel.compare.fixed=Some(0.5);
        Ok(panel)
    }
    pub(super) fn matte_ui(&mut self,ui:&mut Ui,body:Rect,d:&Desk,footer:&mut Ui,action:&mut Action){
        let compact=browser::compact_layout(body.size());
        let c=Chrome::from_visuals(ui.visuals());
        let layer=d.editor.doc().active_layer();
        let mut screen=body;let mut controls=body;
        if compact&&body.height()>320.{
            controls.min.y=body.bottom()-(body.height()*0.46).min(342.);
            screen.max.y=controls.top();
        }else{
            controls.min.x=body.right()-(body.width()*0.4).min(333.);
            screen.max.x=controls.left();
        }
        ui.painter().rect_filled(controls,0.,c.mist);
        let Op::Matting(mut settings)=self.step.op else{return};
        let mut changed=false;
        let mut strip=section(ui,"matting-strip",cell(screen.left()+6.,screen.top(),screen.width()-12.,36.));
        ScrollArea::horizontal().id_salt("matte-toolbar").show(&mut strip,|ui|{
            ui.horizontal_centered(|ui|{
                ui.selectable_value(&mut self.matte.view,View::Compare,"对比");
                ui.selectable_value(&mut self.matte.view,View::Before,"原图");
                ui.selectable_value(&mut self.matte.view,View::After,"结果");
                if icon(ui,Icon::Hand,"平移预览",self.compare.pan,30.).clicked(){self.compare.pan=!self.compare.pan}
                if icon(ui,Icon::Minus,"缩小",false,30.).clicked(){self.compare.zoom=(self.compare.zoom/1.25).max(0.05)}
                if icon(ui,Icon::Plus,"放大",false,30.).clicked(){self.compare.zoom=(self.compare.zoom*1.25).min(32.)}
                if icon(ui,Icon::Maximize,"适应预览",false,30.).clicked(){self.compare.fit()}
                if self.proof.is_some(){ui.spinner();}
            })
        });
        self.compare.before=self.matte.view==View::Before;
        self.compare.fixed=if self.matte.view==View::Compare{Some(self.compare.fixed.unwrap_or(0.5))}else{None};
        self.compare.background=BACKGROUNDS[self.matte.background].1;
        screen.min.y+=37.;
        self.compare.paint(ui,screen);
        if self.matte.pick&&settings.mode==MatteMode::Custom&&let Some([u,v])=self.compare.click{
            let doc=d.editor.doc();
            let x=((u*doc.width as f32) as u32).min(doc.width-1);
            let y=((v*doc.height as f32) as u32).min(doc.height-1);
            let [r,g,b,_]=mousedraw_canvas::rgba8(layer.pixels.pixel(x,y));
            settings.color=[r,g,b];self.matte.pick=false
        }
        let mut options=section(ui,"matte-params",controls.shrink(12.));
        ScrollArea::vertical().id_salt("matte-scroller").show(&mut options,|ui|{
            ui.strong("修边方式");
            egui::ComboBox::from_id_salt("matte-kind").width(ui.available_width()).selected_text(settings.mode.name()).show_ui(ui,|ui|{
                for m in MODES{ui.selectable_value(&mut settings.mode,m,m.name());}
            });
            ui.label("预览背景");
            egui::ComboBox::from_id_salt("matte-background").width(ui.available_width()).selected_text(BACKGROUNDS[self.matte.background].0).show_ui(ui,|ui|{
                for (i,(name,_)) in BACKGROUNDS.iter().enumerate(){ui.selectable_value(&mut self.matte.background,i,*name);}
            });
            ui.separator();
            match settings.mode{
                MatteMode::Defringe=>{
                    let mut width=settings.width as f64;
                    gallery::slider(ui,"去边宽度",&mut width,1.,128.,1.);
                    settings.width=width.round() as u16;
                    gallery::slider(ui,"内部阈值",&mut settings.threshold,1.,100.,1.);
                    ui.weak("从相连的内部颜色修复边缘。不会从其他孤立笔触取色。");
                }
                MatteMode::Custom=>{
                    ui.horizontal_wrapped(|ui|{
                        ui.label("原底色");ui.color_edit_button_srgb(&mut settings.color);
                        if ui.button("前景色").clicked(){settings.color=d.color}
                        if ui.button("背景色").clicked(){settings.color=d.background}
                        ui.toggle_value(&mut self.matte.pick,"图中取色");
                    });
                }
                _=>{ui.weak("还原边缘的前景色，保留像素本身的透明度。");}
            }
            gallery::slider(ui,"修边强度",&mut settings.amount,0.,100.,1.);
            if let Some(mask)=&layer.mask&&ui.checkbox(&mut self.matte.include,"参考图层蒙版边缘").changed(){
                self.step.depth=self.matte.include.then(||Mask::Plane(mask.clone(),layer.mask_default));
                changed=true
            }
            if self.step.mask.is_some(){ui.weak("处理范围受当前选区限制。");}
            ui.separator();
            ui.label("输出");
            let old=self.output;
            ui.add_enabled_ui(!self.locked,|ui|{ui.radio_value(&mut self.output,Output::Replace,"当前图层");});
            ui.radio_value(&mut self.output,Output::New,"复制图层并隐藏原图");
            changed|=old!=self.output;
        });
        let new=Op::Matting(settings);
        if self.step.op!=new||changed{self.step.op=new;self.invalidate()}
        footer.horizontal_centered(|ui|{
            if ui.available_width()>371.&&ui.button("还原默认").clicked(){
                let mut reset=Matting::new(settings.mode);reset.density=layer.mask_density;
                self.step.op=Op::Matting(reset);self.matte.include=false;self.step.depth=None;self.invalidate()
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                if browser::primary(ui,"应用修边",!self.changed&&self.error.is_empty()&&self.proof.is_none()){*action=Action::Apply}
                if ui.button("取消").clicked(){*action=Action::Cancel}
            });
        });
    }
}
