use super::*;
use crate::{widgets::{stroke_diamond,icon},dock::chrome::{cell,section,label}};
use lucide_icons::Icon;
pub(super) fn compact_layout(size:egui::Vec2)->bool{
    size.x<848.||size.x<1280.&&size.y>size.x
}
fn split(body:Rect,compact:bool,list:bool,parameters:bool)->(Rect,Rect){
    let mut view=body;let mut panel=body;
    if compact&&body.height()>=275.{
        let target=(body.height()*0.48).min(484.);
        panel.min.y=body.bottom()-target;view.max.y=panel.top();
    }else{
        let target:f32=if parameters&&list{465.}else if list{205.}else{288.};
        let cap=body.width()*if compact{0.39}else{0.59};
        panel.min.x=body.right()-target.min(cap);view.max.x=panel.left();
    }
    (view,panel)
}
pub(super) fn title(ui:&Ui,r:Rect,name:&str,en:&str,c:Chrome){
    let y=r.center().y;
    stroke_diamond(ui,pos2(r.left()+23.,y),8.,c.accent,c.pink);
    let width=16.*name.chars().count() as f32+12.;
    label(ui,cell(r.left()+42.,r.top(),width,r.height()),name,16.,c.text);
    if r.width()>width+244.{
        label(ui,cell(r.left()+42.+width,r.top()+2.,138.,r.height()),en,10.,c.sub)
    }
}
pub(super) fn primary(ui:&mut Ui,name:&str,enabled:bool)->bool{
    ui.add_enabled(enabled,egui::Button::new(RichText::new(name).color(C::WHITE).strong())
        .min_size(vec2(81.,34.)).fill(C::from_rgb(165,28,48))).clicked()
}
pub(super) fn combo(ui:&mut Ui,step:&mut Step)->bool{
    let old=(step.opacity,step.blend);
    let mut percent=step.opacity as f64*(100./65535.);
    ui.horizontal_wrapped(|ui|{
        egui::ComboBox::from_id_salt("fx-blend").selected_text(step.blend.name()).width(103.).show_ui(ui,|ui|{
            for &b in Blend::ALL{ui.selectable_value(&mut step.blend,b,b.name());}
        });
        if ui.add(egui::DragValue::new(&mut percent).range(0.0..=100.).speed(0.3).max_decimals(1).suffix(" %")).on_hover_text("滤镜不透明度").changed(){
            step.opacity=mousedraw_tone::word(percent*655.35);
        }
    });
    old!=(step.opacity,step.blend)
}
impl Session{
    pub(super) fn window(&mut self,d:&mut Desk,ctx:&Context,favorites:&mut BTreeSet<u16>,clip:&mut Option<([u32;2],Vec<Step>)>)->Action{
        let c=Chrome::from_visuals(&ctx.style().visuals);
        let screen=ctx.screen_rect();
        let compact=screen.width()<650.;
        let mut size=screen.size()-vec2(10.,10.);
        if self.page==Page::Manage{
            size=size.min(vec2(640.,(315.+self.stack.steps.len() as f32*50.).min(720.)))
        }else if self.page==Page::Mask{size=size.min(vec2(998.,704.))}
        else if matches!(self.step.op,Op::Matting(_))&&size.x>size.y{size=size.min(vec2(1010.,681.))}
        let mut action=Action::None;
        egui::Modal::new("filter-edit".into()).frame(Frame::new().fill(c.sheet).corner_radius(6.))
            .show(ctx,|ui|{
                let r=ui.allocate_exact_size(size.max(vec2(200.,180.)),Sense::hover()).0;
                let head=cell(r.left(),r.top(),r.width(),if compact{43.}else{52.});
                ui.painter().hline(head.left()..=head.left()+head.width()*0.24,head.top()+1.5,Stroke::new(3.,C::from_rgb(170,28,48)));
                ui.painter().hline(head.x_range(),head.bottom(),Stroke::new(1.,c.edge));
                let (name,en)=match self.page{
                    Page::Browser if matches!(self.step.op,Op::Liquify(_))=>("液化","LIQUIFY"),
                    Page::Browser if matches!(self.step.op,Op::Develop(_))=>("原稿显影","DEVELOP"),
                    Page::Browser if matches!(self.step.op,Op::Matting(_))=>("图层修边","MATTING"),
                    Page::Browser if matches!(&self.step.op,Op::Gallery(g) if g.mode==fx::Mode::Lens)=>("镜头模糊","LENS BLUR"),
                    Page::Browser if matches!(self.step.op,Op::Gallery(_))=>("模糊画廊","BLUR GALLERY"),
                    Page::Browser=>("滤镜与调整","190 EFFECTS"),Page::Manage=>("可编辑滤镜","FILTER STACK"),Page::Mask=>("滤镜蒙版","FILTER MASK")};
                title(ui,head,name,en,c);
                let x=cell(head.right()-44.,head.center().y-17.,34.,34.);
                if c.icon(ui,x,"fx-close",Icon::X,16.,false).on_hover_text("取消").clicked(){action=Action::Cancel}
                let footer=cell(r.left(),r.bottom()-51.,r.width(),51.);
                ui.painter().hline(footer.x_range(),footer.top(),Stroke::new(1.,c.edge));
                let body=Rect::from_min_max(pos2(r.left(),head.bottom()+1.),pos2(r.right(),footer.top()));
                let mut bottom=section(ui,"filter-footer",footer.shrink2(vec2(12.,7.)));
                match self.page{
                    Page::Browser if matches!(self.step.op,Op::Liquify(_))=>self.liquid_ui(ui,body,d,&mut bottom,&mut action),
                    Page::Browser if matches!(self.step.op,Op::Develop(_))=>self.develop_ui(ui,body,d,&mut bottom,&mut action),
                    Page::Browser if matches!(self.step.op,Op::Matting(_))=>self.matte_ui(ui,body,d,&mut bottom,&mut action),
                    Page::Browser if matches!(self.step.op,Op::Gallery(_))=>self.gallery_ui(ui,body,d,&mut bottom,&mut action),
                    Page::Browser=>self.browser(ui,body,d,favorites,&mut bottom,&mut action),
                    Page::Manage=>self.manage(ui,body,d,clip,&mut bottom,&mut action),
                    Page::Mask=>self.mask_controls(ui,body,d,&mut bottom,&mut action),
                }
                if !self.error.is_empty(){
                    let msg=cell(body.left()+6.,body.bottom()-28.,body.width()-12.,26.);
                    ui.painter().rect_filled(msg,3.,c.pink);
                    label(ui,msg.shrink2(vec2(6.,0.)),&self.error,12.,c.accent);
                }
            });
        action
    }
    fn browser(&mut self,ui:&mut Ui,r:Rect,d:&Desk,favorites:&mut BTreeSet<u16>,footer:&mut Ui,action:&mut Action){
        let c=Chrome::from_visuals(ui.visuals());
        let compact=compact_layout(r.size());
        let h=if r.height()<360.{35.}else{42.};
        let mut tools=section(ui,"fx-toolbar",cell(r.left()+6.,r.top()+2.,r.width()-12.,h-3.));
        ScrollArea::horizontal().id_salt("fx-tools").show(&mut tools,|ui|{
            ui.horizontal_centered(|ui|{
                if compact{
                    for (name,pane) in [("列表",Pane::Catalog),("参数",Pane::Parameters)]{
                        let active=self.pane==pane;
                        if ui.selectable_label(active,name).clicked(){
                            self.pane=if active{Pane::Hidden}else{pane}
                        }
                    }
                }else{
                    if ui.selectable_label(self.list,"列表").clicked(){self.list=!self.list}
                    if ui.selectable_label(self.parameters,"参数").clicked(){self.parameters=!self.parameters}
                }
                ui.separator();
                if icon(ui,Icon::Hand,"平移预览",self.compare.pan,31.).clicked(){self.compare.pan=!self.compare.pan}
                if icon(ui,Icon::Maximize,"适应预览",false,31.).clicked(){self.compare.fit()}
                if icon(ui,Icon::Eye,"对比原图",self.compare.before,31.).clicked(){self.compare.before=!self.compare.before}
                ui.separator();
                let old=(self.output,self.visible);
                if self.nested{ui.label("可编辑滤镜");}
                else{
                    if !self.locked&&!self.visible&&self.stack.steps.is_empty(){ui.selectable_value(&mut self.output,Output::Replace,"当前图层");}
                    ui.selectable_value(&mut self.output,Output::New,"输出到新图层");
                    if !d.editor.doc().edit_mask{
                        let output=if self.locked||self.visible{Output::NewStack}else{Output::Stack};
                        ui.selectable_value(&mut self.output,output,"可编辑滤镜");
                        if self.stack.steps.is_empty()&&!d.editor.doc().active_layer().group&&!effect::adjustment(d.editor.doc().active_layer()){
                            if ui.checkbox(&mut self.visible,"取样可见图层").changed(){
                                if self.visible&&self.output!=Output::New{self.output=Output::NewStack}
                                else if !self.visible&&!self.locked&&self.output==Output::NewStack{self.output=Output::Stack}
                            }
                        }
                    }
                }
                if old!=(self.output,self.visible){self.invalidate()}
            });
        });
        let body=cell(r.left(),r.top()+h,r.width(),r.height()-h);
        let (show_list,show_parameters)=if compact{
            (self.pane==Pane::Catalog,self.pane==Pane::Parameters)
        }else{(self.list,self.parameters)};
        let mut view=body;
        if show_list||show_parameters{
            let (preview,mut panel)=split(body,compact,show_list,show_parameters);
            view=preview;
            ui.painter().rect_filled(panel,0.,c.mist);
            panel=panel.shrink(9.);
            let mut params=panel;
            if show_list{
                let mut list=panel;
                if show_parameters{
                    list.max.x=panel.left()+(panel.width()*0.39).min(184.);
                    params.min.x=list.right()+10.;
                }
                self.options(&mut section(ui,"filter-list",list),d,favorites,compact);
            }
            if show_parameters{
                let mut controls=section(ui,"filter-control",params);
                ScrollArea::vertical().id_salt(("fx-params",self.step.op.name())).show(&mut controls,|ui|self.parameters(ui,d,favorites));
            }
        }
        self.compare.paint(ui,view);
        footer.horizontal_centered(|ui|{
            if self.proof.is_some(){ui.spinner();}
            if ui.available_width()>280.{ui.add(egui::Label::new(RichText::new(self.step.op.name()).strong()).truncate());}
            if !compact{
                ui.label(RichText::new(if self.compare.pan{"拖动平移，双击适应画面"}else{"拖动画面比较调整前后"}).size(12.).color(c.sub));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                if primary(ui,if self.nested{"更新滤镜"}else{"应用滤镜"},self.error.is_empty()&&self.proof.is_none()&&!self.changed){
                    if self.nested{
                        if let Some(k)=self.edit{self.stack.steps[k]=self.step.clone()}else{self.stack.steps.push(self.step.clone())}
                        self.page=Page::Manage;self.nested=false;self.edit=None;self.draft=true;self.invalidate();
                    }else{*action=Action::Apply}
                }
                if ui.button("取消").clicked(){*action=Action::Cancel}
            });
        });
    }
    fn options(&mut self,ui:&mut Ui,d:&Desk,favorites:&BTreeSet<u16>,compact:bool){
        ui.add(egui::TextEdit::singleline(&mut self.search).desired_width(ui.available_width()).hint_text("搜索滤镜"));
        let mut groups=BTreeSet::new();
        egui::ComboBox::from_id_salt("fx-type").width(ui.available_width()).selected_text(&self.group).show_ui(ui,|ui|{
            for group in ["全部","收藏"].into_iter().chain(fx::catalog().iter().map(|p|p.family)){
                if groups.insert(group){ui.selectable_value(&mut self.group,group.to_string(),group);}
            }
        });
        let q=self.search.trim().to_lowercase();
        let current=match &self.step.op{Op::Filter(r)=>r.code,_=>0};
        let c=Chrome::from_visuals(ui.visuals());
        let mut last_group="";
        ScrollArea::vertical().id_salt("filter-list-scroll").show(ui,|ui|{
            for def in fx::catalog(){
                if self.group!="全部"&&self.group!=def.family&&!(self.group=="收藏"&&favorites.contains(&def.code)){continue}
                if !q.is_empty()&&!format!("{} {} {} F{:03}",def.name,def.group,def.key,def.code).to_lowercase().contains(&q){continue}
                if last_group!=def.group{
                    last_group=def.group;ui.add_space(5.);
                    ui.label(RichText::new(last_group).size(12.).color(c.sub));
                }
                let selected=current==def.code;
                let name=if favorites.contains(&def.code){format!("{}  ★",def.name)}else{def.name.into()};
                let w=ui.available_width();
                let label=egui::Button::new(RichText::new(name).color(if selected{c.accent}else{c.text}))
                    .fill(if selected{c.pink}else{C::TRANSPARENT}).stroke(Stroke::NONE).wrap();
                let button=ui.add_sized([w,29.],label);
                if selected{ui.painter().vline(button.rect.left()+1.,button.rect.y_range(),Stroke::new(2.,c.accent));}
                if button.clicked(){
                    if compact{self.pane=Pane::Parameters}
                    if !selected{
                        self.step.op=Op::Filter(def.defaults(d.color,d.background));self.compare.before=false;self.invalidate()
                    }
                }
            }
            if last_group.is_empty(){ui.weak("没有匹配的滤镜");}
        });
    }
    fn parameters(&mut self,ui:&mut Ui,d:&Desk,favorites:&mut BTreeSet<u16>){
        let mut changed=false;
        let code=match self.step.op{Op::Filter(ref r)=>r.code,_=>return};
        let Some(def)=fx::definition(code)else{return};
        ui.horizontal_wrapped(|ui|{
            ui.strong(def.name);
            let fav=favorites.contains(&code);
            if ui.selectable_label(fav,if fav{"★"}else{"☆"}).on_hover_text("收藏滤镜").clicked(){
                if fav{favorites.remove(&code);}else{favorites.insert(code);}
            }
            if icon(ui,Icon::RotateCcw,"还原参数",false,28.).clicked(){
                self.step.op=Op::Filter(def.defaults(d.color,d.background));changed=true
            }
        });
        if d.editor.doc().depth==mousedraw_canvas::Depth::Sixteen{ui.weak("16 位计算 · CPU");}else{ui.weak("CPU 计算");}
        if self.output.editable(){changed|=combo(ui,&mut self.step);ui.separator();}
        if let Op::Filter(r)=&mut self.step.op{
            if code==89{
                ui.label("自定义卷积核");
                let width=((ui.available_width()-12.)/3.).max(28.);
                for row in r.values.chunks_exact_mut(3){
                    ui.horizontal(|ui|{
                        ui.spacing_mut().item_spacing.x=4.;
                        for n in row{
                            changed|=ui.add_sized([width,32.],egui::DragValue::new(n).speed(0.05).range(-8.0..=10.).max_decimals(2)).changed()
                        }
                    });
                }
                ui.horizontal_wrapped(|ui|{
                    if ui.button("单位矩阵").clicked(){r.values.fill(0.);r.values[4]=1.;changed=true}
                    let sum=r.values.iter().sum::<f64>();
                    if ui.add_enabled(sum.abs()>1e-9&&r.values.iter().all(|n|(-8.0..=10.).contains(&(n/sum))),egui::Button::new("归一化")).clicked(){
                        for n in &mut r.values{*n/=sum}
                        changed=true
                    }
                });
            }
            for (i,(p,n)) in def.params.iter().zip(&mut r.values).enumerate(){
                if code==89{break}
                if let Some(names)=fx::options(code,i){
                    let k=((*n-p.low).round() as usize).min(names.len().saturating_sub(1));
                    if names.is_empty(){
                        let mut flag=*n>0.;
                        if ui.checkbox(&mut flag,p.label).changed(){*n=if flag{1.}else{0.};changed=true}
                    }else{
                        ui.label(p.label);
                        egui::ComboBox::from_id_salt(("fx-mode",i)).selected_text(names[k]).show_ui(ui,|ui|{
                            for (v,&name) in names.iter().enumerate(){changed|=ui.selectable_value(n,p.low+v as f64,name).changed()}
                        });
                    }
                }else{
                    changed|=gallery::slider(ui,p.label,n,p.low,p.high,p.quantum);
                }
            }
            if def.uses_color(){
                ui.horizontal_wrapped(|ui|{
                    ui.label("前景色");changed|=ui.color_edit_button_srgb(&mut r.fg).changed();
                    ui.label("背景色");changed|=ui.color_edit_button_srgb(&mut r.bg).changed();
                    if ui.button("交换").clicked(){std::mem::swap(&mut r.fg,&mut r.bg);changed=true}
                });
            }
        }
        if changed{self.invalidate()}
    }
}
#[cfg(test)]
mod layout_tests{
    use super::*;
    #[test]
    fn portrait_prioritizes_live_image_and_desktop_keeps_both_panels(){
        for (width,height) in [(380.,602.),(758.,956.),(1014.,1220.)]{
            let r=Rect::from_min_size(pos2(5.,82.),vec2(width,height));
            assert!(compact_layout(r.size()));
            for list in [true,false]{
                let (image,controls)=split(r,true,list,!list);
                assert_eq!(image.width(),width);
                assert!(image.height()>=0.5*height);
                assert_eq!(image.bottom(),controls.top());
            }
        }
        let r=Rect::from_min_size(pos2(2.,42.),vec2(1360.,660.));
        assert!(!compact_layout(r.size()));
        let (image,controls)=split(r,false,true,true);
        assert_eq!(controls.width(),465.);
        assert!(image.right()<=controls.left());
    }
}
