use super::*;
use mousedraw_canvas::tiles::TilesToken;
struct Thumb{source:TilesToken,texture:egui::TextureHandle}
#[derive(Default)]
pub(super)struct State{
    thumbs:std::collections::VecDeque<Thumb>,filter:String,group:usize,
    show_grid:bool,picker:bool,adobe:bool,
}
impl State{
    pub fn clear(&mut self){self.thumbs.clear();}
    fn thumbnail(&mut self,ui:&Ui,t:&Pattern,r:Rect){
        if !ui.is_rect_visible(r){return;}
        let hit=self.thumbs.iter().position(|v|v.source.matches(&t.pixels));
        let thumb=if let Some(old)=hit.and_then(|i|self.thumbs.remove(i)){old}else{
            let mut img=egui::ColorImage::new([50,50],C::TRANSPARENT);
            for y in 0..50u32{
                for x in 0..50u32{
                    let a=(x*t.width)/50;let b=(y*t.height)/50;
                    let pixel=t.pixels.pixel(a,b);
                    let matte=if (x/7+y/7)&1==0{212}else{165};
                    let [r,g,b,opacity]=rgba8(pixel);
                    let v=|x:u8|((x as u32*opacity as u32+matte*(255-opacity as u32)+127)/255)as u8;
                    img.pixels[(y*50+x)as usize]=C::from_rgb(v(r),v(g),v(b));
                }
            }
            Thumb{source:t.pixels.token(),texture:ui.ctx().load_texture("pattern-card",img,egui::TextureOptions::LINEAR)}
        };
        ui.painter().image(thumb.texture.id(),r,Rect::from_min_max(Pos2::ZERO,pos2(1.,1.)),C::WHITE);
        self.thumbs.push_front(thumb);self.thumbs.truncate(60);
    }
}
fn tint(ui:&mut Ui,p:&mut fill::Pattern){
    ui.horizontal_wrapped(|ui|{
        combo(ui,"wrap",104.,&mut p.mode,&[(Repeat::Repeat,"重复"),(Repeat::Reverse,"反向"),(Repeat::Flip,"交替镜像"),(Repeat::Single,"单次")]);
        combo(ui,"direction",108.,&mut p.direction,&[(Direction::Both,"双向"),(Direction::Horizontal,"水平"),(Direction::Vertical,"垂直")]);
    });
    ui.horizontal_wrapped(|ui|{
        combo(ui,"mapping",111.,&mut p.colors,&[(Tint::Original,"原色"),(Tint::Gray,"灰度"),(Tint::Ink,"着色"),(Tint::Stencil,"模板"),(Tint::Impression,"印象")]);
        if !matches!(p.colors,Tint::Original|Tint::Gray){
            let mut v=small(fill::words(&p.tint,None).unwrap_or_default());
            if ui.color_edit_button_srgb(&mut v).changed(){p.tint=fill::hex(wide(v));}
        }
    });
    ui.horizontal_wrapped(|ui|{
        crate::workbench::check(ui,&mut p.linked,"与图层链接");crate::workbench::check(ui,&mut p.smooth,"平滑缩放");
    });
}
impl Panel{
    fn pattern_list(&mut self,ui:&mut Ui,d:&mut Desk,files:&mut Files,height:f32){
        let Some(Material::Pattern(ref p))=self.value.recipe.spec.fill else{return;};
        ui.horizontal(|ui|{
            ui.vertical(|ui|{
                ui.set_width((ui.available_width()-97.).max(84.));
                ui.add(egui::Label::new(egui::RichText::new(&p.tile.name).strong()).truncate());
                ui.weak(format!("{} × {} px",p.tile.width,p.tile.height));
            });
            if ui.button("图案库").clicked(){self.choosing=Some(d.pattern_serial());d.pattern_command(103);}
        });
        let state=&mut self.material;
        ui.horizontal(|ui|{
            combo(ui,"source",109.,&mut state.group,&[(0,"全部图案"),(1,"内置"),(2,"导入"),(3,"当前素材"),(4,"我的图案")]);
            ui.add(egui::TextEdit::singleline(&mut state.filter).hint_text("搜索图案").margin(egui::Margin::symmetric(10,8)).desired_width((ui.available_width()-21.).max(30.)).char_limit(80));
        });
        let mut action=None;
        let base=crate::patterns::builtins();
        let active=d.current_pattern();
        let find=state.filter.trim().to_lowercase();
        let mut list=vec![];
        if state.group<=1{list.extend(base.iter());}
        if state.group==0||state.group==4{list.extend(d.patterns.list().iter());}
        if state.group==0||state.group==2{list.extend(files.patterns.iter());}
        if (state.group==0||state.group==3)&&let Some(p)=&active{list.push(p);}
        if let Some(source)=self.value.source.as_ref()&&state.group==0&&!list.iter().any(|p|p.pixels.same(&source.pixels)){list.push(source);}
        if !find.is_empty(){list.retain(|p|p.name.to_lowercase().contains(&find));}
        let count=(ui.available_width()/44.).floor().clamp(3.,10.)as usize;
        let edge=((ui.available_width()+4.)/count as f32-4.).min(56.);
        egui::ScrollArea::vertical().id_salt("pattern-list").max_height(height.clamp(60.,200.)).auto_shrink([false,true])
            .show_rows(ui,edge,list.len().div_ceil(count),|ui,rows|{
                ui.spacing_mut().item_spacing.x=4.;
                for row in rows{
                    ui.horizontal(|ui|{
                        for &p in list.iter().skip(row*count).take(count){
                            let (r,res)=ui.allocate_exact_size(Vec2::splat(edge),Sense::click());
                            let c=widgets::color(ui);
                            let selected=self.value.source.as_ref().is_some_and(|s|s.pixels.same(&p.pixels));
                            state.thumbnail(ui,p,r.shrink(3.));
                            ui.painter().rect_stroke(r,4.,Stroke::new(1.3,if selected{c.accent}else{c.edge}),StrokeKind::Inside);
                            if res.on_hover_text(&p.name).clicked(){action=Some(p.clone());}
                        }
                    });
                }
            });
        if let Some(pattern)=action{self.use_pattern(pattern);}
        let q=&mut self.value.recipe.spec;
        controls::geometry(ui,q,d.editor.doc().dimensions(),true);
        if let Some(Material::Pattern(pattern))=&mut q.fill{tint(ui,pattern);}
        ui.add_enabled_ui(files.available(),|ui|{
            ui.horizontal_wrapped(|ui|{
                if ui.button("素材库").clicked(){self.choosing=Some(d.pattern_serial());d.pick_pattern();}
                if ui.button("导入…").clicked(){files.pick(d,Save::Open{pattern:true});}
                combo(ui,"pattern-port",82.,&mut self.material.adobe,&[(true,"PAT"),(false,"JSON")]);
                if let Some(source)=self.value.source.as_ref()&&ui.button("导出…").clicked(){
                    files.pick(d,Save::Pattern{source:source.clone(),adobe:self.material.adobe});
                }
            });
        });
    }
    fn layer_options(&mut self,ui:&mut Ui,d:&Desk){
        let q=&mut self.value.recipe;
        ui.label("混合模式");
        controls::mode(ui,&mut q.blend,ui.available_width());
        controls::opacity(ui,"不透明度",&mut q.opacity,ui.available_width());
        crate::workbench::check(ui,&mut q.clip,"剪贴到下方图层");
        if q.destination==Destination::Layer&&d.editor.doc().selection.is_some(){ui.weak("当前选区将保留为图层蒙版");}
        if q.destination==Destination::Edit{
            ui.weak("保留当前图层的蒙版、图层样式和滤镜");
        }
    }
    fn material_preview(&mut self,ui:&mut Ui,d:&Desk,side:Rect,pattern:bool){
        let mut mode=section(ui,"fill-mode",cell(side.left(),side.top(),side.width(),38.));
        mode.horizontal_centered(|ui|{
            let w=((side.width()-82.)/3.).clamp(45.,96.);
            let c=widgets::color(ui);
            for (name,m) in [("合成",Mode::Composite),("填充",Mode::Fill),("原图",Mode::Original)]{
                let (dst,res)=ui.allocate_exact_size(vec2(w,34.),Sense::click());
                if res.clicked()&&self.mode!=m{self.mode=m;self.dirty=true;d.context.request_repaint();}
                if m==self.mode||res.hovered(){ui.painter().rect_filled(dst,3.,c.sheet);}
                center(ui,dst,name,12.6,if m==self.mode{c.accent}else{c.text});
            }
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                if pattern{
                    if icon(ui,Icon::RotateCcw,"恢复位置",false,34.).clicked(){
                        let q=&mut self.value.recipe.spec;
                        q.translate(-q.start.x,-q.start.y);
                    }
                    if icon(ui,Icon::Grid2X2,"图案单元边界",self.material.show_grid,34.).clicked(){self.material.show_grid^=true;}
                }else if icon(ui,Icon::Pipette,"在原图上吸色",self.material.picker,32.).clicked(){
                    self.material.picker^=true;
                    self.mode=if self.material.picker{Mode::Original}else{Mode::Composite};
                    self.dirty=true;d.context.request_repaint();
                }
            });
        });
        let frame=cell(side.left(),side.top()+43.,side.width(),side.height()-69.);
        let mut board=section(ui,"fill-preview",frame);
        let size=d.editor.doc().dimensions();
        let (dst,res)=controls::show_image(&mut board,self.overlay.image.as_ref(),size,frame.height());
        if pattern&&self.mode!=Mode::Original{
            self.frame_for_pattern(dst,size[0]);
            self.control.drag_image(&mut board,dst,&res,&mut self.value.recipe.spec,size[0],true,self.material.show_grid);
        }else if !pattern&&(self.material.picker||ui.input(|i|i.modifiers.alt)||self.mode==Mode::Original){
            if res.hovered(){ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);}
            if (res.clicked()||res.dragged())&&let Some(p)=res.interact_pointer_pos()&&dst.contains(p){
                let [x,y]=[(p.x-dst.left())/dst.width(),(p.y-dst.top())/dst.height()];
                let [r,g,b,a]=mousedraw_canvas::sample(d.editor.doc(),((x*size[0]as f32)as u32).min(size[0]-1),
                    ((y*size[1]as f32)as u32).min(size[1]-1),true);
                if a>0{self.value.recipe.spec=Spec::solid([r,g,b]);}
                if res.clicked()&&self.material.picker{self.material.picker=false;self.mode=Mode::Composite;self.dirty=true;}
            }
        }
        let note=cell(side.left(),side.bottom()-23.,side.width()-90.,22.);
        label(ui,note,if pattern{"拖动定位，双指缩放和旋转"}else{"按住 Alt 点画面取色"},11.8,widgets::color(ui).sub);
        crate::dock::chrome::end(ui,cell(side.right()-96.,note.top(),96.,22.),&format!("{} × {} px",size[0],size[1]),11.6,widgets::color(ui).sub);
    }
    pub(super) fn material_body(&mut self,ui:&mut Ui,d:&mut Desk,r:Rect,files:&mut Files){
        let pattern=matches!(self.value.recipe.spec.fill,Some(Material::Pattern(_)));
        let (board,options)=if r.width()>=610.{
            let w=(r.width()*0.40).clamp(268.,333.);
            (cell(r.left(),r.top(),r.width()-w-14.,r.height()),cell(r.right()-w,r.top(),w,r.height()))
        }else{
            let h=(r.height()*0.45).max(95.);
            (cell(r.left(),r.top(),r.width(),h),cell(r.left(),r.top()+h+4.,r.width(),r.height()-h-4.))
        };
        self.material_preview(ui,d,board,pattern);
        let selector=cell(options.left(),options.top(),options.width(),38.);
        Self::tabs(ui,selector,&[(Page::Shape,if pattern{"图案填充"}else{"纯色填充"}),(Page::Layer,"图层选项")],&mut self.page);
        let caption=cell(options.left(),options.bottom()-31.,options.width(),31.);
        let r=Rect::from_min_max(pos2(options.left()+2.,selector.bottom()+7.),pos2(options.right()-5.,caption.top()-5.));
        let mut fields=section(ui,"fill-controls",r);
        egui::ScrollArea::vertical().id_salt(if self.page==Page::Layer{"fill-layer"}else{"fill-parameters"}).auto_shrink([false,false]).show(&mut fields,|ui|{
            ui.spacing_mut().item_spacing=vec2(7.,9.);
            ui.spacing_mut().interact_size.y=30.;
            ui.spacing_mut().combo_width=91.;
            if self.page==Page::Layer{self.layer_options(ui,d);}
            else if pattern{self.pattern_list(ui,d,files,r.height()-179.);}
            else{self.control.solid(ui,d,&mut self.value.recipe.spec,(r.height()-143.).clamp(128.,243.));}
        });
        let c=widgets::color(ui);
        let q=&self.value.recipe;
        let toggle=ui.interact(caption,ui.make_persistent_id("fill-layer-switch"),Sense::click());
        ui.painter().rect(caption,5.,c.sheet,Stroke::new(1.,c.edge),StrokeKind::Inside);
        label(ui,caption.shrink2(vec2(10.,0.)),&format!("{} · {:.0}%",q.blend.name(),q.opacity as f64/655.35),12.4,c.sub);
        glyph(ui,cell(caption.right()-31.,caption.top(),31.,31.),Icon::ChevronDown,14.,c.sub);
        if toggle.clicked(){self.page=if self.page==Page::Layer{Page::Shape}else{Page::Layer};}
    }
}
