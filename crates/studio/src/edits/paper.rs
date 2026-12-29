use super::*;
use mousedraw_edits::paper;
pub(super) struct Dialog{
    target:Target,code:u16,color:[u8;3],name:String,hex:String,visible:bool,
}
fn hex([r,g,b]:[u8;3])->String{format!("#{r:02X}{g:02X}{b:02X}")}
fn parse(s:&str)->Option<[u8;3]>{
    let value=s.trim().trim_start_matches('#');
    if value.len()!=6||!value.bytes().all(|byte|byte.is_ascii_hexdigit()){return None;}
    let n=u32::from_str_radix(value,16).ok()?;
    Some([(n>>16)as u8,(n>>8)as u8,n as u8])
}
fn label(code:u16)->&'static str{
    match code{96=>"新建用纸",97=>"用纸颜色",98=>"从背景建立图层",_=>"从图层建立背景"}
}
impl Desk{
    pub(crate) fn paper_dialog(&mut self,code:u16,multiple:bool){
        if self.edits.modal(){return;}
        self.finish_ink();
        let d=self.editor.doc();
        let exists=paper::has_paper(d);
        if (code==96||code==99)&&exists{
            self.message="当前工程已有用纸或背景，可先从背景建立图层".into();return;
        }
        if matches!(code,97|98)&&!exists{self.message="当前没有用纸或背景".into();return;}
        if code==99&&(multiple||d.active_layer().group){self.message="请选择一个图像图层".into();return;}
        let bg=paper::background(d);
        let name=match code{96=>"纸张",98=>"图层 0",99=>"背景",_=>bg.map_or(paper::title(d),|l|l.name.as_str())};
        let mut color=if code==99{self.background}else{[255;3]};
        if code==97&&let Some(pixel)=d.paper.or_else(||paper::hidden(d)).or_else(||bg.map(|l|l.pixels.pixel(0,0))){
            color.copy_from_slice(&mousedraw_canvas::rgba8(pixel)[..3]);
        }
        self.message.clear();
        self.edits.paper=Some(Dialog{target:Target::new(self),code,color,name:name.into(),hex:hex(color),
            visible:bg.map_or(code!=97||d.paper.is_some(),|l|l.visible)});
        self.context.request_repaint();
    }
    pub(super) fn paper_ui(&mut self,ctx:&egui::Context){
        let Some(mut p)=self.edits.paper.take()else{return;};
        if !p.target.matches(self){self.message="图层已变化，请重新打开".into();return;}
        let mut apply=false;let mut cancel=false;let code=p.code;
        let r=egui::Modal::new("paper-change".into()).show(ctx,|ui|{
            ui.set_width((ctx.screen_rect().width()-46.).clamp(181.,365.));
            ui.spacing_mut().interact_size.y=if self.android{36.}else{30.};
            ui.heading(label(code));
            ui.separator();
            egui::ScrollArea::vertical().max_height((ctx.screen_rect().height()-155.).max(72.)).show(ui,|ui|{
                ui.add_space(6.);
                if code!=99{
                    ui.label("名称");
                    ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(f32::INFINITY).char_limit(120));
                }
                if code!=98{
                    ui.horizontal_wrapped(|ui|{
                        ui.label(if code==99{"填充透明区域"}else{"用纸颜色"});
                        if ui.color_edit_button_srgb(&mut p.color).changed(){p.hex=hex(p.color);}
                        if ui.add(egui::TextEdit::singleline(&mut p.hex).desired_width(88.).char_limit(7)).changed()
                            &&let Some(color)=parse(&p.hex){p.color=color;}
                    });
                    ui.horizontal_wrapped(|ui|{
                        for (title,c) in [("前景色",self.color),("背景色",self.background),("白色",[255;3]),("黑色",[0;3])]{
                            if ui.button(title).clicked(){p.color=c;p.hex=hex(c);}
                        }
                    });
                    if parse(&p.hex).is_none(){ui.colored_label(crate::widgets::color(ui).accent,"请输入 6 位十六进制颜色");}
                }
                if code==97{ui.checkbox(&mut p.visible,"显示用纸");}
                if code==99{ui.small("将保留当前图层的显示效果，合并蒙版并填满透明区域。背景会锁定并移到底部。");}
                if code==98{ui.small("保留原有像素并解除背景锁定。");}
                ui.add_space(6.);
            });
            ui.separator();
            ui.horizontal(|ui|{
                ui.add_space((ui.available_width()-169.).max(0.));
                cancel=ui.add_sized([77.,33.],egui::Button::new("取消")).clicked();
                ui.add_enabled_ui(code==98||parse(&p.hex).is_some(),|ui|{
                    apply=ui.add_sized([77.,33.],egui::Button::new("确定").fill(ui.visuals().selection.bg_fill)).clicked();
                });
            });
        });
        if r.should_close()||cancel{return;}
        if !apply{self.edits.paper=Some(p);return;}
        let [r,g,b]=p.color;let color=rgba16([r,g,b,255]);
        self.edit_pixels(label(code),move|doc,work|{
            match code{
                98=>paper::release(doc,&p.name,work),
                99=>paper::as_background(doc,color,work),
                _=>{
                    paper::color(doc,code==96,color,&p.name,work)?;
                    if paper::background(doc).is_some(){doc.layers[0].visible=p.visible;}else{paper::visibility(doc,p.visible);}
                    Ok(())
                }
            }
        });
    }
}
