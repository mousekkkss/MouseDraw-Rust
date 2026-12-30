use super::*;
use crate::{widgets::icon,dock::chrome::{section,cell}};
use lucide_icons::Icon;
pub(super) fn source_bar(ctx:&Context)->Action{
    let mut a=Action::None;
    egui::Area::new("editable-source".into()).anchor(egui::Align2::CENTER_TOP,vec2(0.,78.))
        .order(egui::Order::Foreground).show(ctx,|ui|{
            Frame::popup(ui.style()).show(ui,|ui|{
                ui.horizontal(|ui|{
                    ui.strong("编辑滤镜原图");
                    if ui.button("还原原图").clicked(){a=Action::UpdateSource(true)}
                    if browser::primary(ui,"更新滤镜",true){a=Action::UpdateSource(false)}
                });
            });
        });
    a
}
enum Update{Edit(usize),Mask(usize),Move(usize,usize),Remove(usize)}
impl Session{
    fn recipe(&mut self,doc:&Document,slot:Option<usize>,op:Op){
        self.step=slot.map_or_else(||Step::new(op,doc.selection.as_ref()),|n|self.stack.steps[n].clone());
        self.step.enabled=true;
        self.gallery=gallery::Panel::for_step(&self.step);
        self.develop=develop::Panel::default();
        self.liquid=liquify::Panel::for_step(&self.step,doc.dimensions());
        self.tablet=tablet::Panel::reopen(&self.step);
        self.edit=slot;
        self.nested=true;self.page=Page::Browser;self.output=Output::Stack;
        self.pane=if slot.is_some(){Pane::Parameters}else{Pane::Catalog};
        self.visible=false;self.list=true;self.parameters=true;self.search.clear();
        self.invalidate()
    }
    pub(super) fn manage(&mut self,ui:&mut Ui,r:Rect,d:&Desk,clip:&mut Option<([u32;2],Vec<Step>)>,bottom:&mut Ui,action:&mut Action){
        let doc=d.editor.doc();
        let c=Chrome::from_visuals(ui.visuals());
        let slim=r.width()<500.;
        let mut body=section(ui,"fx-stack",r.shrink2(vec2(if slim{7.}else{18.},10.)));
        body.spacing_mut().interact_size.y=31.;
        let mut update=None;
        let mut modified=false;
        let n=self.stack.steps.len();
        ScrollArea::vertical().id_salt("filter-stack-scroll").show(&mut body,|ui|{
            ui.horizontal_wrapped(|ui|{
                let current=&doc.active_layer().name;
                ui.label(RichText::new(current.chars().take(if slim{8}else{24}).collect::<String>()).strong()).on_hover_text(current);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if ui.add_enabled(!self.locked&&n<fx::STEPS,egui::Button::new("＋ 添加滤镜")).clicked(){
                        self.recipe(doc,None,Op::Filter(fx::definition(1).unwrap().defaults(d.color,d.background)))
                    }
                    ui.add_enabled_ui(!self.locked&&n<fx::STEPS,|ui|{
                        if ui.button("液化").clicked(){
                            match fx::liquify::Grid::blank(doc.dimensions(),d.android){
                                Ok(grid)=>self.recipe(doc,None,Op::Liquify(fx::liquify::Liquify::new(grid).into())),
                                Err(e)=>self.error=e,
                            }
                        }
                        ui.menu_button(if slim{"模糊"}else{"模糊画廊"},|ui|{
                            for mode in fx::Mode::GROUP.into_iter().chain([fx::Mode::Lens]){
                                if ui.button(mode.name()).clicked(){
                                    self.recipe(doc,None,Op::Gallery(fx::Gallery::new(mode,doc.dimensions()).into()));
                                    ui.close_menu()
                                }
                            }
                        });
                    });
                });
            });
            ui.add_space(9.);
            if self.stack.steps.is_empty(){
                ui.label("添加滤镜可随时修改效果，原图将单独保留。");
            }
            ui.add_enabled_ui(!self.locked,|ui|{
                for (k,s) in self.stack.steps.iter_mut().enumerate(){
                    let width=ui.available_width();
                    let row=ui.allocate_exact_size(vec2(width,if slim{78.}else{49.}),Sense::hover()).0;
                    ui.painter().rect_filled(row,3.,c.mist);
                    let mut band=section(ui,&format!("fx-row-{k}"),row.shrink(3.));
                    let w=if slim{row.width()-96.}else{(row.width()-312.).max(92.)};
                    let h=if slim{33.}else{41.};
                    band.spacing_mut().item_spacing.x=2.;
                    band.horizontal(|ui|{
                        let symbol=if s.enabled{Icon::Eye}else{Icon::EyeOff};
                        if icon(ui,symbol,"启用或停用",false,32.).clicked(){s.enabled=!s.enabled;modified=true}
                        let label=if s.blend==Blend::Normal{s.op.name().to_owned()}else{format!("{} · {}",s.op.name(),s.blend.name())};
                        if ui.add_sized([w,h],egui::Button::new(RichText::new(label).color(if s.enabled{c.text}else{c.sub})).frame(false).truncate()).clicked(){
                            update=Some(Update::Edit(k))
                        }
                        if ui.add_sized([49.,h],egui::Button::new(format!("{}%",(s.opacity as f32/655.35).round() as i32)).frame(false)).clicked(){
                            update=Some(Update::Edit(k))
                        }
                    });
                    let x=if slim{row.left()+8.}else{row.left()+w+102.};
                    let y=if slim{row.bottom()-39.}else{row.center().y-17.};
                    let mut tail=section(ui,&format!("fx-tail-{k}"),cell(x,y,row.right()-x-3.,37.));
                    tail.spacing_mut().item_spacing.x=3.;
                    tail.horizontal(|ui|{
                        let has=s.mask.is_some();
                        if ui.selectable_label(has&&s.mask_enabled,if has{"蒙版"}else{"加蒙版"}).clicked(){update=Some(Update::Mask(k))}
                        if has&&icon(ui,Icon::Square,"启用或停用滤镜蒙版",s.mask_enabled,26.).clicked(){
                            s.mask_enabled=!s.mask_enabled;modified=true;
                        }
                        ui.add_enabled_ui(k>0,|ui|{
                            if icon(ui,Icon::ArrowUp,"上移滤镜",false,29.).clicked(){update=Some(Update::Move(k,k-1))}
                        });
                        ui.add_enabled_ui(k+1<n,|ui|{
                            if icon(ui,Icon::ArrowDown,"下移滤镜",false,29.).clicked(){update=Some(Update::Move(k,k+1))}
                        });
                        if icon(ui,Icon::Trash2,"移除滤镜",false,29.).clicked(){update=Some(Update::Remove(k))}
                    });
                }
            });
            ui.add_space(6.);
            ui.horizontal_wrapped(|ui|{
                if ui.add_enabled(n>0,egui::Button::new("复制整组")).clicked(){*clip=Some((doc.dimensions(),self.stack.steps.clone()))}
                let ok=!self.locked&&clip.as_ref().is_some_and(|(size,s)|n+s.len()<=fx::STEPS&&*size==doc.dimensions());
                if ui.add_enabled(ok,egui::Button::new("粘贴到末尾")).on_disabled_hover_text("请复制相同尺寸的滤镜组，每层最多 24 项").clicked()
                &&let Some((_,v))=clip{self.stack.steps.extend_from_slice(v);modified=true}
                ui.weak(format!("{n} / {}",fx::STEPS));
            });
            ui.add_space(6.);
            ui.label(RichText::new("从上到下依次生效。点名称调整参数，点眼睛停用效果。点击完成后一次应用所有修改。").size(12.).color(c.sub));
            if self.confirm{
                ui.horizontal_wrapped(|ui|{
                    ui.colored_label(c.accent,"栅格化将移除可编辑原图与滤镜步骤。");
                    if ui.button("确认栅格化").clicked(){*action=Action::Bake}
                    if ui.button("取消").clicked(){self.confirm=false}
                });
            }
        });
        if let Some(update)=update{
            match update{
                Update::Edit(k)=>self.recipe(doc,Some(k),self.stack.steps[k].op.clone()),
                Update::Mask(k)=>{
                    match mask::Painter::new(doc,self.stack.steps[k].mask.as_ref(),d.resources.limits.bytes()){
                        Ok(m)=>{self.painter=Some(Box::new(m));self.edit=Some(k);self.page=Page::Mask;self.error.clear()}
                        Err(e)=>self.error=e
                    }
                }
                Update::Move(a,b)=>{self.stack.steps.swap(a,b);modified=true}
                Update::Remove(k)=>{self.stack.steps.remove(k);modified=true}
            }
        }
        if modified{self.draft=true;self.invalidate()}
        bottom.horizontal_centered(|ui|{
            let ready=n>0&&!self.locked&&!self.stack.editing&&!self.draft;
            if ui.add_enabled(ready,egui::Button::new(if slim{"栅格化"}else{"栅格化滤镜"})).clicked(){self.confirm=!self.confirm}
            if ui.add_enabled(ready,egui::Button::new("编辑原图")).clicked(){*action=Action::EditSource}
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                if browser::primary(ui,"完成",true){*action=if self.draft{Action::Apply}else{Action::Cancel}}
            });
        });
    }
}
