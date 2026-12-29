use super::*;

impl Workspace{
    fn toolbar(&mut self,ui:&mut Ui,d:&Desk,width:f32,side:f32){
        let budget=((width-66.)/(side+3.)).floor().max(1.) as usize;
        let mut count=0;
        let mut hidden=Vec::new();
        let mut tool=|cursor:Cursor,icon:Icon,help:&str|{
            if count<budget{
                if widgets::icon(ui,icon,help,self.ui_tool==cursor,side).clicked(){self.ui_tool=cursor;}
            }else{hidden.push((cursor,help.to_owned()));}
            count+=1;
        };
        tool(Cursor::Pan,Icon::Hand,"平移");
        if self.options.kind==Kind::Range{
            tool(Cursor::Pick,Icon::Pipette,"取样颜色");
            tool(Cursor::More,Icon::Plus,"添加取样颜色");
            tool(Cursor::Less,Icon::Minus,"减去取样颜色");
        }
        if matches!(self.options.kind,Kind::Subject|Kind::Sky){
            tool(Cursor::Draw(Pen::Foreground),Icon::Plus,"标记前景");
            tool(Cursor::Draw(Pen::Background),Icon::Minus,"标记背景");
        }
        tool(Cursor::Draw(Pen::Add),Icon::Brush,"添加到选区");
        tool(Cursor::Draw(Pen::Remove),Icon::Eraser,"从选区减去");
        tool(Cursor::Draw(Pen::Edge),Icon::Scan,"调整边缘");
        tool(Cursor::Draw(Pen::Lasso),Icon::Lasso,"套索添加，按住 Alt 减去");
        tool(Cursor::Draw(Pen::Cut),Icon::CircleDashed,"套索减去");
        if count+5>budget||!hidden.is_empty(){
            ui.spacing_mut().interact_size.y=side;
            ui.menu_button("更多",|ui|{
                for (cursor,label) in hidden{
                    if ui.selectable_label(self.ui_tool==cursor,label).clicked(){self.ui_tool=cursor;ui.close_menu();}
                }
                if ui.button("撤销标记").clicked(){self.history(false,d.now);ui.close_menu();}
                if ui.button("重做标记").clicked(){self.history(true,d.now);ui.close_menu();}
                ui.separator();
                ui.label(format!("缩放 {:.0}%",self.view.zoom*100.));
                if ui.button("缩小").clicked(){self.zoom(0.8);}
                if ui.button("放大").clicked(){self.zoom(1.25);}
                if ui.button("适合窗口").clicked(){self.view.fit();ui.close_menu();}
            });
            return;
        }
        widgets::sep(ui,side-6.);
        if widgets::icon(ui,Icon::Undo2,"撤销标记",false,side).clicked(){self.history(false,d.now);}
        if widgets::icon(ui,Icon::Redo2,"重做标记",false,side).clicked(){self.history(true,d.now);}
        widgets::sep(ui,side-6.);
        if widgets::icon(ui,Icon::ZoomOut,"缩小",false,side).clicked(){self.zoom(0.8);}
        if widgets::icon(ui,Icon::ZoomIn,"放大",false,side).clicked(){self.zoom(1.25);}
        if widgets::icon(ui,Icon::Maximize,"适合窗口",self.view.fitted,side).clicked(){self.view.fit();}
        if count+8>budget{return;}
        ui.small(format!("{:.0}%",self.view.zoom*100.));
        let previous=self.visible;
        egui::ComboBox::from_id_salt("selection-lab-view").selected_text(self.visible.title()).width(66.).show_ui(ui,|ui|{
            for mode in [ViewMode::Overlay,ViewMode::Bw,ViewMode::Dark,ViewMode::Light,ViewMode::Transparent,ViewMode::Edges,ViewMode::Original]{
                ui.selectable_value(&mut self.visible,mode,mode.title());
            }
        });
        if self.visible!=previous{self.queue(d.now);}
    }
    fn zoom(&mut self,factor:f32){
        let center=self.view.rect.center();self.view.gesture(center,center,factor,0.);
    }
    pub(super) fn board(&mut self,ui:&mut Ui,rect:Rect,d:&Desk){
        let c=widgets::color(ui);
        let side=if d.android||self.compact||rect.width()<540.{40.}else{35.};
        let height=side+9.;
        ui.painter().rect_filled(rect,6.,c.mist);
        let bar=Rect::from_min_size(rect.min,vec2(rect.width(),height));
        section(ui,bar).horizontal(|ui|{
            ui.spacing_mut().item_spacing.x=3.;self.toolbar(ui,d,rect.width(),side);
        });
        let target=Rect::from_min_max(pos2(rect.left()+1.,bar.bottom()),rect.max-Vec2::splat(1.));
        if !target.is_positive(){return;}
        self.view.layout(target);
        let paint=ui.painter_at(target);
        paint.rect_filled(target,4.,d.shell.board());
        let hit=ui.interact(target,ui.id().with("matte-preview"),Sense::click_and_drag());
        let pos=hit.interact_pointer_pos().or_else(||hit.hover_pos());
        if hit.hovered(){
            let (scroll,zoom)=ui.input(|i|(i.smooth_scroll_delta.y,i.zoom_delta()));
            let scale=if zoom!=1.{zoom}else{(scroll*0.002).exp().clamp(0.75,1.35)};
            if scale!=1.{
                let focus=pos.unwrap_or(target.center());
                self.view.gesture(focus,focus,scale,0.);
            }
        }
        let image_rect=Rect::from_min_max(self.view.screen(Pos2::ZERO),self.view.screen(self.view.size.to_pos2()));
        if let Some(p)=self.preview.as_ref(){
            paint.image(p.texture.id(),image_rect,Rect::from_min_max(Pos2::ZERO,pos2(1.,1.)),C::WHITE);
        }
        if self.options.kind==Kind::Range&&self.options.tone==Tone::Sampled{
            for sample in &self.options.samples{
                let center=self.view.screen(pos2(sample.point[0],sample.point[1]));
                paint.circle_stroke(center,5.,Stroke::new(1.5,if sample.negative{C::from_rgb(251,107,120)}else{C::WHITE}));
                paint.circle_stroke(center,3.,Stroke::new(1.,C::BLACK));
            }
        }
        let modifier=ui.input(|i|i.modifiers);
        let pan=self.ui_tool==Cursor::Pan||ui.input(|i|i.key_down(egui::Key::Space));
        if let Some(screen)=pos{
            let point=self.view.document(screen);
            let p=[point.x.clamp(0.,self.view.size.x-0.001),point.y.clamp(0.,self.view.size.y-0.001)];
            if pan{
                if hit.dragged(){
                    if let Some(from)=self.pan_start.replace(screen){self.view.gesture(from,screen,1.,0.);}
                }else{self.pan_start=None;}
            }else if let Cursor::Draw(mut pen)=self.ui_tool{
                if modifier.alt{pen=match pen{Pen::Add=>Pen::Remove,Pen::Lasso=>Pen::Cut,Pen::Foreground=>Pen::Background,other=>other};}
                if image_rect.contains(screen)&&!matches!(pen,Pen::Lasso|Pen::Cut){
                    let radius=(self.diameter*self.view.zoom*0.5).max(1.);
                    paint.circle_stroke(screen,radius,Stroke::new(2.,C::BLACK));
                    paint.circle_stroke(screen,radius,Stroke::new(1.,C::WHITE));
                }
                if (hit.drag_started()||hit.clicked())&&image_rect.contains(screen){
                    let start=ui.input(|i|i.pointer.press_origin()).filter(|s|image_rect.contains(*s)).unwrap_or(screen);
                    let at=self.view.document(start);
                    self.drag=Some(Mark{pen,points:vec![[at.x,at.y]],diameter:self.diameter,hardness:self.hardness,opacity:self.flow});
                }
                if let Some(mark)=&mut self.drag{
                    if mark.points.len()<262144&&mark.points.last().is_none_or(|v|(v[0]-p[0]).hypot(v[1]-p[1])*self.view.zoom>=0.65){mark.points.push(p);}
                    let width=if matches!(mark.pen,Pen::Lasso|Pen::Cut){1.8}else{(mark.diameter*self.view.zoom).max(1.)};
                    let color=if matches!(mark.pen,Pen::Background|Pen::Remove|Pen::Cut){C::from_rgba_unmultiplied(255,76,90,160)}else{C::from_rgba_unmultiplied(81,205,154,160)};
                    if mark.points.len()>1{
                        let pts=mark.points.iter().step_by(mark.points.len().div_ceil(3072)).map(|p|self.view.screen(pos2(p[0],p[1]))).collect();
                        paint.add(egui::Shape::line(pts,Stroke::new(width,color)));
                    }
                }
            }else if hit.clicked()&&image_rect.contains(screen)&&let Some(preview)=&self.preview{
                let negative=self.ui_tool==Cursor::Less||modifier.alt;
                if self.ui_tool==Cursor::Pick&&!modifier.shift&&!negative{self.options.samples.clear();}
                if self.options.samples.len()<256{
                    self.options.samples.push(Sample{point:p,color:preview.sample(p),negative});
                    self.options.tone=Tone::Sampled;self.queue(d.now);
                }
            }
        }
        if (hit.clicked()||hit.drag_stopped())&&let Some(mark)=self.drag.take(){
            if self.options.strokes.len()<2048&&(!matches!(mark.pen,Pen::Lasso|Pen::Cut)||mark.points.len()>=3){
                self.options.strokes.push(mark);self.future.clear();self.queue(d.now);
            }
        }
        if self.job.is_some()&&self.preview.is_none(){
            paint.text(target.center(),egui::Align2::CENTER_CENTER,"正在生成预览…",FontId::proportional(14.),c.sub);
        }
    }
}
