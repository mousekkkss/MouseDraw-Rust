use super::*;

fn frame(ui:&Ui,r:Rect,c:Chrome){
    ui.painter().rect(r,6.,c.sheet,Stroke::new(1.,c.edge),StrokeKind::Inside);
}
impl Panel{
    fn ramp_body(&mut self,ui:&mut Ui,d:&mut Desk,r:Rect,files:&mut Files,cache:&mut Cache){
        let compact=r.height()<481.;
        let c=widgets::color(ui);
        let narrow=r.width()<678.;
        let gap=if compact{10.}else{18.};
        let mut right=r;
        if !narrow{
            let width=if compact{(r.width()*0.307).clamp(210.,260.)}else{(r.width()*0.30).clamp(210.,285.)};
            let left=cell(r.left(),r.top(),width,r.height());
            self.shelf(ui,d,left,files,cache,compact);
            right.min.x=left.right()+gap;
        }else if self.bank.expanded{
            let mut header=section(ui,"dismiss-shelf",cell(r.left(),r.top(),r.width(),34.));
            if header.button("返回渐变编辑器").clicked(){self.bank.expanded=false;}
            self.shelf(ui,d,cell(r.left(),r.top()+39.,r.width(),r.height()-39.),files,cache,true);
            return;
        }
        let mut name=section(ui,"gradient-name",cell(right.left(),right.top(),right.width(),36.));
        name.horizontal_centered(|ui|{
            ui.spacing_mut().item_spacing=vec2(if compact{3.}else{9.},0.);
            if narrow&&icon(ui,Icon::Folder,"渐变预设",false,32.).clicked(){self.bank.expanded=true;}
            let width=(ui.available_width()-if compact{113.}else{141.}).max(42.);
            ui.add_sized(vec2(width,35.),egui::TextEdit::singleline(&mut self.value.recipe.spec.ramp.name).char_limit(96).margin(egui::Margin::symmetric(10,9)));
            self.undo_buttons(ui,34.);
            if icon(ui,Icon::RotateCcw,"重置渐变",false,34.).clicked(){
                self.value=self.start.clone();self.bank.current=None;self.control=Default::default();
            }
        });
        let tabs=cell(right.left(),right.top()+if compact{43.}else{47.},right.width(),39.);
        Self::tabs(ui,tabs,&[(Page::Stops,"色标与透明度"),(Page::Shape,"形状与范围")],&mut self.page);
        let body=Rect::from_min_max(pos2(right.left(),tabs.bottom()+if compact{7.}else{11.}),right.max);
        frame(ui,body,c);
        let inner=body.shrink(if compact{11.}else{16.});
        let mut section=section(ui,"gradient-body",inner);
        egui::ScrollArea::vertical().id_salt(if self.page==Page::Stops{"edit-stops"}else{"edit-shape"})
            .auto_shrink([false,false]).show(&mut section,|ui|{
                ui.spacing_mut().item_spacing=vec2(7.,if compact{7.}else{13.});
                ui.spacing_mut().interact_size.y=if compact{30.}else{32.};
                ui.spacing_mut().combo_width=86.;
                let q=&mut self.value.recipe;
                if self.page==Page::Stops{
                    self.control.stops(ui,d,&mut q.spec.ramp,cache,compact);
                }else{
                    let size=d.editor.doc().dimensions();
                    let height=(inner.height()-127.).clamp(125.,274.);
                    let (dest,res)=controls::show_image(ui,self.overlay.image.as_ref(),size,height);
                    self.control.drag_image(ui,dest,&res,&mut q.spec,size[0],false,false);
                    ui.horizontal_wrapped(|ui|{
                        ui.spacing_mut().item_spacing.x=3.;
                        cache.shapes(ui,&mut q.spec.kind,33.);
                        ui.add_space(4.);
                        combo(ui,"spread",98.,&mut q.spec.spread,&[(Spread::Clamp,"端点延伸"),(Spread::Repeat,"重复"),(Spread::Reflect,"镜像重复"),(Spread::Transparent,"透明")]);
                    });
                    ui.horizontal_wrapped(|ui|{
                        crate::workbench::check(ui,&mut q.spec.reverse,"反向");crate::workbench::check(ui,&mut q.spec.dither,"仿色");
                        if q.destination!=Destination::Pixels{crate::workbench::check(ui,&mut q.clip,"剪贴到下方图层");}
                    });
                    ui.horizontal(|ui|{
                        controls::mode(ui,&mut q.blend,if inner.width()>420.{131.}else{88.});
                        let width=ui.available_size_before_wrap().x;
                        controls::opacity(ui,"不透明度",&mut q.opacity,width);
                    });
                    controls::geometry(ui,&mut q.spec,size,false);
                    ui.weak("拖动预览调整位置，拖动端点调整范围，按住 Shift 约束角度");
                }
            });
    }
    pub(in crate::gradient) fn show(&mut self,d:&mut Desk,ctx:&Context,files:&mut Files,cache:&mut Cache)->Option<bool>{
        let mut close=false;let mut accept=false;
        let c=Chrome::from_visuals(&ctx.style().visuals);
        let material=self.value.recipe.spec.fill.is_some();
        let editing=self.value.recipe.destination==Destination::Edit;
        let (name,english)=match &self.value.recipe.spec.fill{
            None=>(if self.configure{"渐变编辑器"}else if editing{"编辑渐变填充"}else{"新建渐变填充图层"},"GRADIENT"),
            Some(Material::Solid{..})=>(if editing{"编辑纯色填充"}else{"新建纯色填充"},"SOLID COLOR"),
            Some(Material::Pattern(_))=>(if editing{"编辑图案填充"}else{"新建图案填充"},"PATTERN FILL"),
        };
        let focus=ctx.memory(|m|m.focused().is_some());
        if !focus&&ctx.input(|i|i.modifiers.command&&i.key_pressed(egui::Key::Z)){self.history(ctx.input(|i|i.modifiers.shift));}
        if !focus&&ctx.input(|i|i.modifiers.command&&i.key_pressed(egui::Key::Y)){self.history(true);}
        let result=egui::Modal::new("gradient".into())
            .frame(crate::workbench::surface(c)).show(ctx,|ui|{
            crate::workbench::skin(ui);
            let screen=ctx.screen_rect().size();
            let size=if material{(screen-vec2(30.,9.)).min(vec2(1080.,720.))}else{(screen-vec2(16.,14.)).min(vec2(980.,754.))};
            let (r,_)=ui.allocate_exact_size(size.max(vec2(241.,234.)),Sense::hover());
            let compact=r.height()<600.;
            let head_height=if r.height()<375.{38.}else if compact{49.}else{56.};
            let footer_height=if r.height()<375.{43.}else if compact{51.}else{59.};
            let header=cell(r.left(),r.top(),r.width(),head_height);
            let footer=cell(r.left(),r.bottom()-footer_height,r.width(),footer_height);
            let pad=if compact&&!material{10.}else if material{12.}else{16.};
            let body=Rect::from_min_max(pos2(r.left()+pad,header.bottom()+if compact{8.}else{16.}),pos2(r.right()-pad,footer.top()-if compact{4.}else{16.}));
            #[cfg(test)]{self.bounds=[r,header,body,footer];}
            ui.painter().hline(r.x_range(),footer.top(),Stroke::new(1.,c.edge));
            crate::workbench::title(ui,header,name,english,c);
            close=c.icon(ui,Rect::from_center_size(header.right_center()-vec2(31.,0.),Vec2::splat(34.)),"关闭",Icon::X,18.,false).clicked();
            if material{self.material_body(ui,d,body,files);}
            else{self.ramp_body(ui,d,body,files,cache);}
            let mut bar=section(ui,"gradient-commit",footer.shrink2(vec2(pad,3.)));
            let label=if self.configure{"应用渐变"}else if editing{"确定"}else if material{"创建填充图层"}else{"创建图层"};
            bar.with_layout(Layout::right_to_left(Align::Center),|ui|{
                ui.spacing_mut().item_spacing=vec2(8.,0.);
                let enabled=files.available()&&self.decode.is_none()&&self.value.recipe.spec.ramp.name.chars().count()<=96;
                let w=if r.width()<360.{99.}else if self.configure{105.}else{127.};
                let h=(footer.height()-10.).min(40.);
                ui.add_enabled_ui(enabled,|ui|{
                    accept=crate::workbench::accept(ui,label,w,h).clicked();
                });
                close|=ui.add_sized([56.,h],egui::Button::new("取消").frame(material)).clicked();
                if files.busy()||self.decode.is_some()||self.overlay.active(){ui.spinner();}
                if !self.control.warning.is_empty()||!self.overlay.error.is_empty()||!files.status.is_empty(){
                    let s=if !self.control.warning.is_empty(){&self.control.warning}else if !self.overlay.error.is_empty(){&self.overlay.error}else{&files.status};
                    ui.add(egui::Label::new(egui::RichText::new(s).color(c.accent)).truncate()).on_hover_text(s);
                }else if ui.available_width()>76.{
                    let space=ui.available_rect_before_wrap();
                    let mut left=section(ui,"gradient-note",space);
                    left.horizontal_centered(|ui|{
                        if material{self.undo_buttons(ui,30.);}
                        else if self.configure{ui.weak("应用后在画布上拖动渐变");}
                        else if editing{ui.weak("确认后更新填充图层");}
                        else if d.editor.doc().selection.is_some(){ui.weak("将选区用作图层蒙版");}
                    });
                }
            });
        });
        self.update(ctx.input(|i|i.pointer.any_down()),d);
        if close||result.should_close(){return Some(false);}
        if accept||!focus&&files.available()&&ctx.input(|i|i.key_pressed(egui::Key::Enter)){
            if let Err(e)=self.check(d){self.control.warning=e;return None;}
            if let Err(e)=self.value.recipe.spec.validate(){self.control.warning=e;return None;}
            return Some(true);
        }
        None
    }
}
