use super::*;
use egui::{ScrollArea,Slider};

fn align(ui:&mut Ui,p:&mut Paragraph){
    ui.horizontal_wrapped(|u|{
        for (name,value) in [("左对齐",Align::Left),("居中",Align::Center),("右对齐",Align::Right)]{
            let active=p.align==value||matches!((p.align,value),(Align::Start,Align::Left)|(Align::End,Align::Right));
            if u.selectable_label(active,name).clicked(){p.align=value;}
        }
    });
}
fn foreground(ui:&mut Ui,style:&mut String,d:&Desk){
    let mut rgb=text::rgb(style).unwrap_or([0;3]);
    let old=rgb;
    ui.horizontal_wrapped(|u|{
        u.color_edit_button_srgb(&mut rgb);
        if u.button("前景色").clicked(){rgb=d.color;}
        if u.button("背景色").clicked(){rgb=d.background;}
    });
    for (i,label) in ["R","G","B"].into_iter().enumerate(){
        ui.add(Slider::new(&mut rgb[i],0..=255).text(label));
    }
    if old!=rgb{*style=text::hex(rgb);}
}
fn sliders(ui:&mut Ui,page:Page,c:&mut Character,p:&mut Paragraph,d:&Desk){
    match page{
        Page::Fill=>{
            foreground(ui,&mut c.color,d);
            let mut alpha=c.opacity*100.;
            if ui.add(Slider::new(&mut alpha,0.0..=100.).text("不透明度").suffix("%")).changed(){c.opacity=alpha*0.01;}
        }
        Page::Stroke=>{
            ui.add(Slider::new(&mut c.stroke,0.0..=512.).logarithmic(true).max_decimals(2).text("轮廓").suffix(" px"));
            foreground(ui,&mut c.outline,d);
        }
        Page::Style=>{
            align(ui,p);
            ui.horizontal_wrapped(|u|{
                for (mode,label) in [(Caps::None,"原始大小写"),(Caps::All,"全部大写"),(Caps::Small,"小型大写")]{
                    u.selectable_value(&mut c.caps,mode,label);
                }
            });
            ui.separator();
            ui.horizontal_wrapped(|u|{
                u.checkbox(&mut c.weight,"粗体");
                u.checkbox(&mut c.italic,"斜体");
                u.checkbox(&mut c.underline,"下划线");
                u.checkbox(&mut c.strike,"删除线");
            });
        }
        Page::Spacing=>{
            ui.add(Slider::new(&mut c.tracking,-1000.0..=10000.).text("字距").integer());
            ui.add(Slider::new(&mut p.spacing,0.1..=10.).text("行距").suffix(" 倍").max_decimals(2));
            ui.add(Slider::new(&mut c.shift,-4096.0..=4096.).text("基线").suffix(" px").logarithmic(true));
            if ui.button("恢复默认间距").clicked(){c.tracking=0.;p.spacing=1.25;c.shift=0.;}
        }
        Page::Align=>{
            align(ui,p);
            ui.horizontal_wrapped(|u|{
                for (value,name) in [(Justify::None,"自然"),(Justify::ExceptLast,"末行除外"),(Justify::All,"两端对齐")]{
                    u.selectable_value(&mut p.justify,value,name);
                }
            });
            ui.weak("设置文字框宽度后可预览两端对齐。");
        }
        _=>{}
    }
}
impl Dialog{
    pub(super) fn popup(&mut self,d:&mut Desk,ui:&mut Ui,page:Page,r:Rect,library:&mut library::Library,clipboard:&mut Option<Character>)->bool{
        surface(ui.painter(),r);
        let id=ui.id().with("creative-text-overlay");
        ui.interact(r,id,Sense::click());
        let inside=r.shrink2(vec2(13.,9.));
        if !inside.is_positive(){return false}
        if page==Page::Input{
            let mut body=inside;
            if inside.height()>=84.{
                let selection=Rect::from_min_size(inside.min,vec2(inside.width(),35.));
                self.selection_bar(&mut panel::child(ui,"creative-text-selection",selection),clipboard);
                body.min.y=selection.bottom()+3.;
            }
            return self.area(&mut panel::child(ui,"creative-text-input",body),true)
        }
        let mut area=panel::child(ui,"compact-typography-settings",inside);
        area.spacing_mut().item_spacing=vec2(7.,6.);
        area.spacing_mut().interact_size.y=31.;
        area.spacing_mut().slider_width=(inside.width()-127.).clamp(62.,156.);
        ScrollArea::vertical().id_salt(("creative-text-page",page as u8)).auto_shrink([false,false])
            .show(&mut area,|u|{
                match page{
                    Page::Font=>{
                        if u.button("打开完整排版面板…").clicked(){
                            self.creative.classic=true;
                            self.creative.raster=false;
                            self.creative.popup=None;
                            self.tab=0;
                        }
                        library.fonts_ui(d,u,&mut self.spec,self.selection,&mut self.creative.query);
                    }
                    Page::Raster=>{
                        u.label("转换后可直接绘画，无法再编辑文字和字形。");
                        u.weak("点右上角的勾应用，完成后可撤销。");
                        if u.selectable_label(self.creative.raster,"应用时转换为图片").clicked(){
                            self.creative.raster=!self.creative.raster;
                            self.creative.popup=None;
                        }
                        if u.button("保留可编辑文字").clicked(){
                            self.creative.raster=false;self.creative.popup=None;
                        }
                    }
                    _=>{
                        let previous=self.spec.selected_character(self.selection);
                        let base=self.spec.selected_paragraph(self.selection);
                        let mut c=previous.clone();
                        let mut p=base.clone();
                        sliders(u,page,&mut c,&mut p,d);
                        if c!=previous{self.spec.set_character(self.selection,CharacterPatch::between(&previous,&c));}
                        if p!=base{self.spec.set_paragraph(self.selection,ParagraphPatch::between(&base,&p));}
                    }
                }
            });
        false
    }
}
