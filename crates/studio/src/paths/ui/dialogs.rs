use super::*;
use super::panel::thumbnail;

fn path_picker(ui:&mut Ui,paths:&mut Paths,id:u64){
    let Some(index)=&paths.index else{
        if let Some((_,e))=&paths.error{ui.colored_label(widgets::color(ui).accent,e);}else{ui.spinner();}return;
    };
    let mut rows=Vec::<(Target,&str)>::new();
    if index.work.is_some(){rows.push((Target::Work,"工作路径"));}
    for p in &index.named.items{rows.push((Target::Named(p.id.clone()),&p.name));}
    if index.shape.is_some(){rows.push((Target::Layer(id),"当前图层的矢量路径"));}
    if index.mask.is_some(){rows.push((Target::Mask(id),"当前图层的矢量蒙版"));}
    if rows.is_empty(){ui.label("请先用钢笔绘制，或把选区转换为工作路径。");return;}
    let mut current=paths.current.clone();
    let title=rows.iter().find(|(t,_)|*t==current).map_or("选择路径",|v|v.1);
    ui.horizontal_wrapped(|ui|{
        ui.label("路径");
        egui::ComboBox::from_id_salt("path-source").width(195.).selected_text(title).show_ui(ui,|ui|{
            for (target,name) in rows{ui.selectable_value(&mut current,target,name);}
        });
    });
    if current!=paths.current{paths.focus(current);}
    if let Some(v)=paths.source(){
        let (rect,_)=ui.allocate_exact_size(vec2(ui.available_width(),112.),Sense::hover());
        let c=widgets::color(ui);
        ui.painter().rect_filled(rect,5.,c.mist);
        thumbnail(ui,rect,v,c.accent,false,1.,egui::Vec2::ZERO);
    }
}

fn paint(ui:&mut Ui,v:&mut Paint,d:&Desk){
    if v.code==420{ui.label("使用当前橡皮沿路径擦除");}
    else{ui.horizontal_wrapped(|ui|{
        color(ui,"颜色",&mut v.color);
        if ui.button("前景色").clicked(){v.color=d.color;}
        if ui.button("背景色").clicked(){v.color=d.background;}
    });}
    ui.add(egui::Slider::new(&mut v.opacity,0.0..=1.).text("不透明度"));
    match v.code{
        417=>{
            ui.checkbox(&mut v.aa,"消除锯齿");
            ui.add(egui::Slider::new(&mut v.feather,0.0..=512.).text("羽化").suffix(" px"));
        }
        418=>{ui.horizontal_wrapped(|ui|{
            number(ui,"宽度",&mut v.width,0.1,2400.," px");
            choice(ui,"位置",&mut v.align,&[(Align::Inside,"内部"),(Align::Center,"居中"),(Align::Outside,"外部")]);
        });}
        _=>{
            let diameter=d.brushes[usize::from(v.code==420)].size;
            ui.label(format!("当前笔径   {diameter:.1} px"));
            ui.checkbox(&mut v.pressure,"模拟压力");
        }
    }
    if d.editor.doc().selection.is_some(){ui.small("仅修改当前选区覆盖的像素。");}
}
#[derive(PartialEq,Clone,Copy)]
enum Decision{Cancel,Apply,DeleteMask,ConvertMask,RemoveClip}
impl Desk{
    pub(super) fn path_dialog(&mut self,ctx:&Context,mut dialog:Dialog){
        let mut answer=None;
        let title=dialog.title();
        let doc_id=self.editor.doc().active;
        let max=match dialog{Dialog::Library|Dialog::Panel=>982.,Dialog::Settings=>632.,_=>464.};
        let mut can=true;
        let response=egui::Modal::new("path-dialog".into()).show(ctx,|ui|{
            ui.set_width((ctx.screen_rect().width()-48.).clamp(195.,max));
            let mobile=self.android||self.shell.active_layout!=crate::shell::Mode::Desktop;
            if mobile{ui.spacing_mut().interact_size.y=34.;}
            ui.horizontal(|ui|{
                ui.heading(title);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if widgets::icon(ui,Icon::X,"关闭",false,32.).clicked(){answer=Some(Decision::Cancel);}
                });
            });
            ui.separator();
            egui::ScrollArea::vertical().id_salt(title).max_height((ctx.screen_rect().height()-161.).max(96.)).show(ui,|ui|{
                ui.add_space(4.);
                let source=matches!(dialog,Dialog::Select(..)|Dialog::Paint(..)|Dialog::AddMask(0|3)|Dialog::Define{selection:false,..});
                if source{
                    path_picker(ui,&mut self.paths,doc_id);
                    can=self.paths.source().is_some();
                }
                match &mut dialog{
                    Dialog::Settings=>options::settings(ui,&mut self.paths.prefs),
                    Dialog::Panel=>self.workspace_body(ui),
                    Dialog::Library=>{
                        if self.library_ui(ui){answer=Some(Decision::Apply);}
                        can=self.paths.shelf.current(&self.paths.prefs.current_preset).is_some();
                    }
                    Dialog::Define{title,folder,selection,keep}=>{
                        ui.horizontal_wrapped(|ui|{
                            ui.selectable_value(selection,false,"路径");ui.selectable_value(selection,true,"当前选区");
                        });
                        if *selection{
                            can=self.editor.doc().selection.is_some();
                            if !can{ui.label("当前画布没有选区");}
                            ui.horizontal(|ui|number(ui,"轮廓容差",&mut self.paths.prefs.tolerance,0.01,64.," px"));
                        }
                        ui.horizontal(|ui|{ui.label("名称");ui.add(egui::TextEdit::singleline(title).char_limit(78));});
                        ui.horizontal(|ui|{ui.label("分组");ui.add(egui::TextEdit::singleline(folder).char_limit(78));});
                        ui.checkbox(keep,"包含形状的原始颜色与描边");
                        can&=self.paths.shelf.ready;
                        if !self.paths.shelf.ready{ui.label(&self.paths.shelf.error);}
                    }
                    Dialog::AddMask(mode)=>{
                        for (id,name) in [(0,"从路径建立"),(3,"从反向路径建立"),(1,"显示全部"),(2,"隐藏全部")]{
                            ui.radio_value(mode,id,name);
                        }
                        ui.small("保留原像素蒙版，两个蒙版的覆盖率相乘。");
                    }
                    Dialog::Mask{id,draft}=>{
                        if draft.is_none(){*draft=self.paths.index.as_ref().and_then(|idx|idx.mask.clone());}
                        if let Some(m)=draft{
                            let c=widgets::color(ui);
                            let (rect,_)=ui.allocate_exact_size(vec2(ui.available_width(),122.),Sense::hover());
                            ui.painter().rect_filled(rect,5.,c.mist);
                            thumbnail(ui,rect,&m.vector,c.accent,false,1.,egui::Vec2::ZERO);
                            ui.horizontal_wrapped(|ui|{
                                ui.checkbox(&mut m.enabled,"启用矢量蒙版");ui.checkbox(&mut m.linked,"与图层链接");
                            });
                            ui.add(egui::Slider::new(&mut m.density,0.0..=1.).text("浓度"));
                            ui.add(egui::Slider::new(&mut m.feather,0.0..=512.).text("羽化").suffix(" px"));
                            ui.horizontal_wrapped(|ui|{
                                let has_mask=self.editor.doc().layer(*id).is_some_and(|l|l.mask.is_some());
                                if ui.add_enabled(!has_mask,egui::Button::new("转换为像素蒙版")).clicked(){answer=Some(Decision::ConvertMask);}
                                ui.menu_button("删除矢量蒙版",|ui|{
                                    if ui.button("确认删除").clicked(){answer=Some(Decision::DeleteMask);ui.close_menu();}
                                });
                            });
                        }else{
                            can=false;
                            if self.paths.reading.is_some(){ui.spinner();}else{ui.label("当前图层没有矢量蒙版。");}
                        }
                    }
                    Dialog::Raster(id)=>{
                        let name=self.editor.doc().layer(*id).map_or("",|l|l.name.as_str());
                        ui.label(format!("将“{name}”栅格化为普通像素图层？"));
                        ui.label("保留当前像素、蒙版和图层属性，移除可编辑矢量线与形状控制点。此操作可以撤销。");
                    }
                    Dialog::Merge(op,tolerance,hide)=>{
                        let n=self.selected_layers().len();
                        ui.horizontal_wrapped(|ui|{
                            choice(ui,"运算",op,&[(Op::Add,"联合"),(Op::Subtract,"减去上层"),(Op::Intersect,"交集"),(Op::Xor,"排除重叠")]);
                            number(ui,"轮廓容差",tolerance,0.005,20.," px");
                        });
                        if n>1{ui.checkbox(hide,"将结果存入新形状图层并隐藏原图层");}
                        else{path_picker(ui,&mut self.paths,doc_id);can=self.paths.source().is_some_and(|p|p.items.len()>=2);}
                        ui.small("组合闭合轮廓，保留底部形状的填充与描边。曲线按指定容差转换为可编辑多边形。");
                    }
                    Dialog::Trace(tolerance,threshold)=>{
                        ui.horizontal(|ui|number(ui,"拟合容差",tolerance,0.,64.," px"));
                        ui.add(egui::Slider::new(threshold,1..=65535).text("覆盖阈值"));
                        can=self.editor.doc().selection.is_some();
                        if !can{ui.label("请先建立选区。");}
                        else if self.paths.index.as_ref().is_some_and(|v|v.work.is_some()){ui.label("确认后将更新工作路径。");}
                    }
                    Dialog::Select(mode,feather,aa)=>{
                        ui.horizontal_wrapped(|ui|{
                            for (kind,text) in [(Mode::Replace,"新建"),(Mode::Add,"添加"),(Mode::Subtract,"减去"),(Mode::Intersect,"交叉")]{
                                ui.selectable_value(mode,kind,text);
                            }
                        });
                        ui.add(egui::Slider::new(feather,0.0..=512.).text("羽化半径").suffix(" px"));
                        ui.checkbox(aa,"消除锯齿");
                    }
                    Dialog::Paint(p)=>paint(ui,p,self),
                    Dialog::Save(name)|Dialog::Rename(name)=>{
                        ui.label("路径名称");ui.add(egui::TextEdit::singleline(name).char_limit(120));can=!name.trim().is_empty();
                    }
                    Dialog::Remove=>{
                        ui.label(if matches!(self.paths.current,Target::Layer(_)){
                            "保留图层像素并移除矢量控制点？可以撤销此操作。"
                        }else{"确认删除当前路径？可以撤销此操作。"});
                    }
                    Dialog::Clip(flatness)=>{
                        ui.horizontal_wrapped(|ui|number(ui,"平滑度",flatness,0.,100.,""));
                        ui.small("0 表示自动。自定义平滑度使用 0.2 至 100。");
                        if ui.button("取消剪贴路径").clicked(){answer=Some(Decision::RemoveClip);}
                    }
                    Dialog::Transform{move_by,scale,angle,copy}=>{
                        ui.horizontal_wrapped(|ui|{
                            number(ui,"水平",&mut move_by[0],-65536.,65536.," px");
                            number(ui,"垂直",&mut move_by[1],-65536.,65536.," px");
                        });
                        ui.horizontal_wrapped(|ui|{
                            number(ui,"宽度",&mut scale[0],-6400.,6400.,"%");
                            number(ui,"高度",&mut scale[1],-6400.,6400.,"%");
                        });
                        ui.horizontal_wrapped(|ui|{
                            number(ui,"角度",angle,-360.,360.,"°");
                            ui.checkbox(copy,"保留副本");
                        });
                        if self.paths.chosen.is_empty(){ui.label("请使用对象工具选中路径。");can=false;}
                        if scale.contains(&0.){can=false;}
                    }
                    Dialog::Geometry(_,g)=>options::geometry(ui,g,&mut self.paths.prefs.link),
                }
                ui.add_space(6.);
            });
            ui.separator();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                let apply=match dialog{Dialog::Library=>"使用形状",Dialog::Panel=>"完成",Dialog::Raster(_)=>"栅格化",_=>"确定"};
                if ui.add_enabled(can,egui::Button::new(apply).min_size(vec2(80.,35.))).clicked(){answer=Some(Decision::Apply);}
                if !matches!(dialog,Dialog::Panel)&&ui.button("取消").clicked(){answer=Some(Decision::Cancel);}
            });
        });
        if self.paths.dialog.is_some()||self.paths.busy(){return;}
        if response.should_close(){answer=Some(Decision::Cancel);}
        match answer{
            Some(Decision::Cancel)=>self.paths.rollback_dialog(),
            Some(value)=>{
                self.paths.previous=None;
                if let Err(e)=self.apply_path_dialog(dialog,value){self.message=e.clone();self.paths.failed=Some(e);}
            }
            None=>self.paths.dialog=Some(dialog),
        }
    }
    fn apply_path_dialog(&mut self,dialog:Dialog,decision:Decision)->Result<(),String>{
        let target=self.paths.current.clone();
        match dialog{
            Dialog::Library=>self.switch_path_tool(343),
            Dialog::Settings|Dialog::Panel=>{}
            Dialog::Raster(id)=>self.flatten_path(id),
            Dialog::Define{title,folder,selection,keep}=>self.define_preset(title,folder,selection,keep)?,
            Dialog::Merge(op,tol,hide)=>self.merge_shapes(op,tol,hide),
            Dialog::AddMask(mode)=>self.mask_from_path(mode),
            Dialog::Mask{id,draft}=>match decision{
                Decision::ConvertMask=>self.mask_to_pixels(id,draft.ok_or("未找到矢量蒙版")?),
                Decision::DeleteMask=>self.commit_vector_mask(id,None),
                _=>self.commit_vector_mask(id,draft),
            }
            Dialog::Trace(t,cut)=>self.trace_path(t,cut),
            Dialog::Select(mode,feather,aa)=>self.path_selection(target,mode,feather,aa),
            Dialog::Paint(p)=>self.paint_path(p),
            Dialog::Save(name)=>self.store_named(target,name),
            Dialog::Rename(name)=>if let Target::Named(ref id)=target{
                let mut book=self.paths.index.as_ref().ok_or("路径未就绪")?.named.clone();
                if book.items.iter().any(|v|v.name==name && &v.id!=id){return Err("已有同名路径".into());}
                let row=book.items.iter_mut().find(|v|&v.id==id).ok_or("没有该路径")?;
                row.name=name.trim().to_owned();self.replace_book(book,target);
            }
            Dialog::Remove=>match target{
                Target::Layer(id)=>self.flatten_path(id),Target::Mask(id)=>self.commit_vector_mask(id,None),
                _=>self.path_job("删除路径",move|d,w|operations::install(d,target,Vector::default(),w)),
            }
            Dialog::Clip(flatness)=>if let Target::Named(id)=&target{
                let mut book=self.paths.index.as_ref().ok_or("路径未就绪")?.named.clone();
                book.clip=if decision==Decision::RemoveClip{None}else{
                    Some(path::Clip{id:id.clone(),flatness:if flatness==0.{0.}else{flatness.max(0.2)},rest:Default::default()})
                };
                self.replace_book(book,target);
            }
            Dialog::Transform{move_by,scale,angle,copy}=>{
                let data=self.paths.source().ok_or("原路径已变化")?;
                let bounds=self.paths.chosen.iter().filter_map(|&i|data.items.get(i)?.bounds())
                    .reduce(|mut a,b|{a.include(b.min);a.include(b.max);a}).ok_or("请先选中路径对象")?;
                let m=Affine::scale(scale[0]/100.,scale[1]/100.).then(Affine::rotate(angle.to_radians()))
                    .around(bounds.center()).then(Affine::translate(move_by.into()));
                self.transform_chosen(m,copy)?;
            }
            Dialog::Geometry(i,g)=>{
                self.path_job("实时形状属性",move|d,w|{
                    let mut v=operations::source(d,&target)?;
                    let c=v.items.get_mut(i).ok_or("原形状已变化")?;
                    g.rebuild(c)?;
                    operations::install(d,target,v,w)
                });
            }
        }
        Ok(())
    }
}
