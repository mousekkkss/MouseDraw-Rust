use super::*;
use super::file::Field;
fn intent(ui:&mut Ui,choice:&mut u8,black:&mut bool){
    ui.horizontal_wrapped(|ui|{
        egui::ComboBox::from_id_salt("color-intent").width(114.).selected_text(icc::INTENTS[*choice as usize]).show_ui(ui,|ui|{
            for (i,text) in icc::INTENTS.iter().enumerate(){ui.selectable_value(choice,i as u8,*text);}
        });
        ui.add_enabled(*choice!=3,egui::Checkbox::new(black,"黑点补偿")).on_hover_text("按配置文件的黑点标签校正");
    });
}
impl Panel{
    fn samples_board(&mut self,ui:&Ui,dst:Rect,r:Rect,hit:&egui::Response,size:[u32;2]){
        let samples=&mut self.draft.options.samples;
        let pos=|p:&Spot|pos2(dst.left()+dst.width()*(p.x as f32+0.5)/size[0] as f32,
            dst.top()+dst.height()*(p.y as f32+0.5)/size[1] as f32);
        let at=|p:egui::Pos2|{
            let uv=[(p.x-dst.left())/dst.width(),(p.y-dst.top())/dst.height()];
            [0,1].map(|k|((uv[k]*size[k] as f32).floor() as u32).min(size[k]-1))
        };
        if !self.display.pan&&!ui.input(|i|i.key_down(egui::Key::Space))&&let Some(p)=hit.interact_pointer_pos(){
            if hit.clicked()||hit.drag_started(){
                let down=ui.input(|i|i.pointer.press_origin()).unwrap_or(p);
                self.moving=None;
                if let Some(k)=samples.iter().position(|s|pos(s).distance(down)<16.){
                    if ui.input(|i|i.modifiers.alt){samples.remove(k);self.id=self.id.min(samples.len().saturating_sub(1))}
                    else{self.id=k;self.moving=Some(k);self.size=samples[k].size}
                }else if dst.contains(down){
                    if samples.len()<10{
                        let [x,y]=at(down);self.id=samples.len();
                        samples.push(Spot{x,y,size:self.size});self.moving=Some(self.id)
                    }else{self.note="最多保存 10 个取样点".into()}
                }
            }
            if (hit.dragged()||hit.drag_stopped())&&let Some(k)=self.moving&&let Some(q)=samples.get_mut(k){
                [q.x,q.y]=at(p)
            }
        }
        if !hit.dragged(){self.moving=None}
        let painter=ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
        for (k,s) in samples.iter().enumerate(){
            let center=pos(s);let active=self.id==k;
            let ink=if active{C::from_rgb(169,24,40)}else{C::from_gray(54)};
            let side=s.size as f32*dst.width()/size[0] as f32;
            if active&&side>5.{
                let area=Rect::from_center_size(center,vec2(side,side));
                painter.rect_stroke(area,0.,Stroke::new(1.,C::WHITE),egui::StrokeKind::Outside);
            }
            for (width,color) in [(3.,C::BLACK),(1.,C::WHITE)]{
                painter.hline(center.x-8.0..=center.x+8.,center.y,Stroke::new(width,color));
                painter.vline(center.x,center.y-8.0..=center.y+8.,Stroke::new(width,color));
            }
            let marker=center+vec2(13.,-13.);
            painter.circle_filled(marker,10.,ink);
            painter.circle_stroke(marker,10.,Stroke::new(1.,C::WHITE));
            painter.text(marker,egui::Align2::CENTER_CENTER,(k+1).to_string(),egui::FontId::proportional(11.),C::WHITE);
        }
    }
    fn samples(&mut self,ui:&mut Ui,dimensions:[u32;2]){
        let samples=&mut self.draft.options.samples;
        ui.horizontal_wrapped(|ui|{
            ui.strong(format!("取样点  {}/10",samples.len()));
            let before=self.size;
            let label=|n|if n==1{"单点".to_owned()}else{format!("{n} × {n}")};
            egui::ComboBox::from_id_salt("sample-size").width(96.).selected_text(label(self.size)).show_ui(ui,|ui|{
                for n in icc::SIZES{ui.selectable_value(&mut self.size,n,label(n));}
            });
            if before!=self.size&&let Some(p)=samples.get_mut(self.id){p.size=self.size}
            if ui.add_enabled(!samples.is_empty(),egui::Button::new("清空")).clicked(){samples.clear();self.id=0}
        });
        ui.weak("点按画面添加，拖动移动。按 Alt 点按移除。");
        ui.horizontal_wrapped(|ui|{
            for (i,p) in samples.iter().enumerate(){
                if ui.selectable_value(&mut self.id,i,format!("{} ",i+1)).clicked(){self.size=p.size}
            }
        });
        if let Some(p)=samples.get_mut(self.id){
            ui.horizontal_wrapped(|ui|{
                ui.label("X");ui.add(egui::DragValue::new(&mut p.x).range(0..=dimensions[0]-1));
                ui.label("Y");ui.add(egui::DragValue::new(&mut p.y).range(0..=dimensions[1]-1));
            });
            if ui.button("删除此点").clicked(){samples.remove(self.id);self.id=self.id.saturating_sub(1);return}
            if let Some(v)=self.samples.get(self.id).filter(|_|self.preview.is_none()){
                let [r,g,b,a]=v.color;
                ui.label(format!("原稿 RGB    {r}    {g}    {b}"));
                ui.label(format!("不透明度   {:.1}%",a as f32/655.35));
                let swatch=|ui:&mut Ui,name:&str,c:[u16;3]|{
                    let [r,g,b]=c.map(|q|((q as u32+128)/257) as u8);
                    ui.horizontal(|ui|{
                        let box_rect=ui.allocate_exact_size(vec2(31.,26.),Sense::hover()).0;
                        ui.painter().rect_filled(box_rect,3.,C::from_rgb(r,g,b));
                        ui.label(format!("{name}   #{r:02X}{g:02X}{b:02X}"))
                    });
                };
                swatch(ui,"显示",v.normal);swatch(ui,"校样",v.proof);
                if let Some(amount)=v.ink{
                    let [c,m,y,k]=amount.map(|v|v as f64/655.35);
                    ui.label(format!("C {c:.1}%  M {m:.1}%  Y {y:.1}%  K {k:.1}%"));
                }
                if v.warning&&a>0{ui.weak("估计超出校样色域");}
            }
        }
        ui.separator();
    }
    fn options(&mut self,ui:&mut Ui,d:&mut Desk){
        let doc=d.editor.doc();
        let size=doc.dimensions();
        ui.spacing_mut().interact_size.y=32.;
        ui.spacing_mut().item_spacing=vec2(5.,8.);
        ui.horizontal_wrapped(|ui|{
            for mode in [Mode::Assign,Mode::Convert,Mode::Proof,Mode::Samples]{
                if ui.selectable_value(&mut self.draft.mode,mode,mode.label()).clicked(){
                    self.display.pan=false;self.display.before=false;self.display.fixed=None;self.note.clear()
                }
            }
        });
        ui.separator();
        ui.label(format!("文档 RGB    {}",self.initial.assigned.label()));
        match self.draft.mode{
            Mode::Assign=>{
                self.picker(ui,d,Field::Assigned);
                ui.add_enabled(self.draft.assigned.kind!=Kind::None,egui::Checkbox::new(&mut self.draft.options.embed,"默认嵌入工作空间"));
                ui.weak("仅更改颜色解释方式。像素数值、图层、通道和蒙版保持不变。");
            }
            Mode::Convert=>{
                self.picker(ui,d,Field::Destination);
                intent(ui,&mut self.draft.convert_intent,&mut self.draft.convert_bpc);
                ui.checkbox(&mut self.draft.options.embed,"默认嵌入工作空间");
                ui.add_enabled(!self.force,egui::Checkbox::new(&mut self.draft.copy,"新建合成副本"));
                ui.weak(if self.force{"含保留原稿或可编辑对象。只能创建合成副本。"}
                    else if self.draft.copy{"转换可见合成结果并在新标签打开。原项目保持打开。"}
                    else{"转换包括隐藏和锁定在内的全部像素层。蒙版、选区和通道不变，混合结果可能变化。"});
            }
            Mode::Proof|Mode::Samples=>{
                let picking=self.draft.mode==Mode::Samples;
                if picking{self.samples(ui,size)}
                self.picker(ui,d,Field::Proof);
                let s=&mut self.draft.options;
                intent(ui,&mut s.intent,&mut s.compensate);
                if s.target.kind==Kind::Coated{ui.weak("合成涂布纸仅供预估。精确校样请导入对应设备的 ICC。");}
                ui.separator();
                if !picking{
                    ui.checkbox(&mut self.draft.view.proof,"显示校样颜色");
                    ui.checkbox(&mut self.draft.view.gamut,"色域警告");
                }
                ui.horizontal_wrapped(|ui|{
                    ui.checkbox(&mut s.paper,"模拟纸白");
                    ui.add_enabled(!s.paper,egui::Checkbox::new(&mut s.ink,"模拟墨黑"));
                });
                if !picking{
                    ui.horizontal_wrapped(|ui|{ui.label("警告颜色");ui.color_edit_button_srgb(&mut s.warning);});
                    let mut strength=f64::from(s.strength);
                    if gallery::slider(ui,"不透明度",&mut strength,0.,100.,1.){s.strength=strength.round() as u8}
                    ui.weak("色域外比例按缩略图中非透明像素的往返色差估算。");
                }
            }
        }
        if !self.note.is_empty(){ui.label(&self.note);}
        if !self.error.is_empty(){ui.colored_label(Chrome::from_visuals(ui.visuals()).accent,&self.error);}
    }

    fn canvas(&mut self,ui:&mut Ui,r:Rect,size:[u32;2]){
        let mode=self.draft.mode;
        let picking=mode==Mode::Samples;
        let mut tools=section(ui,"icc-preview-tools",cell(r.left()+5.,r.top(),r.width()-10.,41.));
        tools.horizontal_centered(|ui|{
            if picking&&icon(ui,Icon::Pipette,"添加取样点",!self.display.pan,30.).clicked(){self.display.pan=false;}
            if icon(ui,Icon::Hand,"平移",self.display.pan,30.).clicked(){self.display.pan=!self.display.pan;}
            if icon(ui,Icon::Maximize,"适合屏幕",false,30.).clicked(){self.display.fit()}
            ui.selectable_value(&mut self.display.before,true,"原稿");
            ui.selectable_value(&mut self.display.before,false,match mode{
                Mode::Assign=>"指定后",Mode::Convert=>"转换后",Mode::Proof|Mode::Samples=>"校样预览",
            });
            if self.preview.is_some(){ui.spinner();}
        });
        let body=cell(r.left(),r.top()+41.,r.width(),(r.height()-81.).max(30.));
        if let Some((dst,hit))=self.display.interactive(ui,body,picking)&&picking{
            self.samples_board(ui,dst,body,&hit,size)
        }
        let mut status=section(ui,"icc-preview-status",cell(r.left()+8.,r.bottom()-39.,r.width()-16.,39.));
        status.horizontal_centered(|ui|{
            if mode==Mode::Proof&&self.draft.view.gamut{ui.label(format!("预览色域外  {:.1}%",self.outside));}
            else{ui.weak(format!("{} × {}",size[0],size[1]));}
            if ui.available_width()>157.{
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    ui.weak(if picking{"空格平移"}else{"拖动对比 · 滚轮缩放"});
                });
            }
        });
    }
    pub(super) fn window(&mut self,d:&mut Desk,ctx:&Context)->Decision{
        let c=Chrome::from_visuals(&ctx.style().visuals);
        let mut decision=Decision::Wait;
        let compact=browser::compact_layout(ctx.screen_rect().size());
        let size=(ctx.screen_rect().size()-vec2(12.,12.)).min(if compact{vec2(1012.,1110.)}else{vec2(1050.,726.)});
        let prior=self.draft.clone();
        let waiting=self.reading.is_some()||self.transfer.busy()||self.conversion.is_some();
        let can_apply=!self.busy()&&self.error.is_empty()&&self.image.is_some()&&!self.dirty;
        egui::Modal::new("profile-window".into()).frame(Frame::new().fill(c.sheet).corner_radius(6.)).show(ctx,|ui|{
            let rect=ui.allocate_exact_size(size.max(vec2(230.,190.)),Sense::hover()).0;
            let head=cell(rect.left(),rect.top(),rect.width(),48.);
            browser::title(ui,head,"色彩管理","ICC",c);
            ui.painter().hline(head.left()..=head.left()+rect.width()*0.24,head.top()+1.5,Stroke::new(3.,C::from_rgb(165,28,48)));
            ui.painter().hline(head.x_range(),head.bottom(),Stroke::new(1.,c.edge));
            if !self.transfer.busy()&&c.icon(ui,cell(head.right()-43.,head.top()+7.,34.,34.),"icc-close",Icon::X,16.,false).clicked(){
                decision=Decision::Cancel
            }
            let footer=cell(rect.left(),rect.bottom()-52.,rect.width(),52.);
            let mut canvas=Rect::from_min_max(pos2(rect.left(),head.bottom()+1.),pos2(rect.right(),footer.top()));
            let mut opts=canvas;
            if compact&&canvas.height()>300.{
                opts.min.y=canvas.bottom()-(canvas.height()*0.46).min(465.);canvas.max.y=opts.top()-1.;
            }else{
                opts.min.x=canvas.right()-(canvas.width()*0.4).min(379.);canvas.max.x=opts.left()-1.;
            }
            ui.painter().rect_filled(opts,0.,c.mist);
            let mut control=section(ui,"profile-settings",opts.shrink2(vec2(10.,8.)));
            ui.add_enabled_ui(!waiting,|ui|self.canvas(ui,canvas,d.editor.doc().dimensions()));
            control.add_enabled_ui(!waiting,|ui|{
                ScrollArea::vertical().id_salt("profile-scroll").auto_shrink([false,false]).show(ui,|ui|{
                    self.options(ui,d)
                });
            });
            ui.painter().hline(footer.x_range(),footer.top(),Stroke::new(1.,c.edge));
            let mut bottom=section(ui,"profile-footer",footer.shrink2(vec2(12.,6.)));
            bottom.horizontal_centered(|ui|{
                if self.busy(){ui.spinner();}
                if ui.available_width()>374.{
                    let status=if self.conversion.is_some(){"正在转换颜色"}else if waiting{"正在读取配置文件"}
                        else if self.preview.is_some(){"正在计算预览"}else if d.editor.doc().depth==mousedraw_canvas::Depth::Sixteen{"16 位 RGB"}else{"8 位 RGB"};
                    ui.weak(status);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    let label=match self.draft.mode{
                        Mode::Assign=>"应用指定",Mode::Convert if self.draft.copy=>"创建转换副本",Mode::Convert=>"转换图层",
                        Mode::Proof=>"应用校样",Mode::Samples=>"保存取样点"
                    };
                    if browser::primary(ui,label,can_apply&&prior==self.draft){decision=Decision::Apply}
                    if ui.add_enabled(!self.transfer.busy(),egui::Button::new("取消")).clicked(){decision=Decision::Cancel}
                });
            });
        });
        if self.draft!=prior{self.invalidate()}
        decision
    }
}
