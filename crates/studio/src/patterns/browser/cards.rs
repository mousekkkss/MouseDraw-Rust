use super::*;
use crate::dock::chrome::glyph;

fn title(ui:&Ui,r:Rect,text:&str,size:f32,color:C){
    let p=ui.painter_at(r);
    let one=p.layout_no_wrap(text.into(),FontId::proportional(size),color);
    if one.size().x>r.width(){
        let mut s=String::new();
        let width=(r.width()-size).max(0.);
        for c in text.chars().take(84){
            s.push(c);
            if p.layout_no_wrap(s.clone(),FontId::proportional(size),color).size().x>width{s.pop();break}
        }
        s.push('…');
        p.text(r.left_center(),Align2::LEFT_CENTER,s,FontId::proportional(size),color);
    }else{p.galley(r.left_center()-vec2(0.,one.size().y*0.5),one,color);}
}
impl Browser{
    pub(super) fn grid(&mut self,ui:&mut Ui,r:Rect,rows:&[Entry],store:&Store,c:Chrome,mode:Use,can_edit:bool)->Act{
        let tall=r.height()>406.;
        let mut pane=section(ui,"pattern-cards",r.shrink(if tall{12.}else{8.}));
        if rows.is_empty(){
            pane.painter().text(pane.max_rect().center(),Align2::CENTER_CENTER,if self.query.is_empty(){"此分组暂无图案"}else{"没有匹配的图案"},FontId::proportional(13.),c.sub);
            return Act::None
        }
        let manual=can_edit&&!self.pending()&&self.order==Order::Manual&&!self.multiple;
        let mut action=Act::None;
        let gap=if tall{9.}else{6.};let available=(pane.available_width()-6.).max(64.);
        let cols=if self.list{1}else{((available+gap)/if tall{103.}else{84.}).floor().max(1.)as usize};
        let w=(available+gap)/cols as f32-gap;let h=if self.list{58.}else{w.clamp(62.,116.)+26.};
        pane.spacing_mut().item_spacing=vec2(0.,gap);
        let mut place=None;
        egui::ScrollArea::vertical().id_salt(("pattern-cards-scroll",self.view,self.list)).auto_shrink([false,false])
            .show_rows(&mut pane,h,rows.len().div_ceil(cols),|ui,visible|{
                for y in visible{
                    let (line,_)=ui.allocate_exact_size(vec2(available,h),Sense::hover());
                    for x in 0..cols{
                        let Some(item)=rows.get(y*cols+x)else{break};
                        let area=cell(line.left()+(w+gap)*x as f32,line.top(),w,h);
                        if !ui.is_rect_visible(area){continue}
                        let drag=manual&&item.own;
                        let response=ui.interact(area,ui.id().with(("pattern-card",item.key)),if drag{Sense::click_and_drag()}else{Sense::click()})
                            .on_hover_text(format!("{}\n{} × {} px   {}",item.p.name,item.p.width,item.p.height,item.folder));
                        let selected=self.chosen.contains(&item.key);
                        let focus=item.key==self.current;
                        let color=if selected{c.pink}else if response.hovered(){c.hover}else{c.sheet};
                        ui.painter().rect(area,6.,color,Stroke::new(if selected&&focus{2.}else{1.},if selected{c.accent}else{c.edge}),egui::StrokeKind::Inside);
                        let side=if self.list{46.}else{w.min(h-26.)-12.};
                        let thumb=cell(area.left()+if self.list{6.}else{(area.width()-side)*0.5},area.top()+6.,side,side);
                        self.cache.draw(ui,thumb,c,item);
                        if self.list{
                            let x=thumb.right()+10.;let width=(area.right()-x-22.).max(4.);
                            title(ui,cell(x,area.top()+5.,width,25.),&item.p.name,14.,c.text);
                            title(ui,cell(x,area.top()+30.,width,21.),&format!("{} × {} px   {}",item.p.width,item.p.height,item.folder),12.,c.sub);
                        }else{title(ui,cell(area.left()+8.,area.bottom()-27.,area.width()-14.,23.),&item.p.name,12.,c.text);}
                        if selected{
                            let at=area.right_top()+vec2(-16.,16.);
                            ui.painter().circle_filled(at,8.,if ui.visuals().dark_mode{C::from_rgb(217,89,106)}else{c.accent});
                            glyph(ui,Rect::from_center_size(at,vec2(14.,14.)),Icon::Check,12.,C::WHITE);
                        }else if !self.pending()&&store.index.favorites.contains(&item.key){
                            let at=area.right_top()+vec2(-15.,15.);
                            ui.painter().circle_filled(at,8.,c.pink);
                            glyph(ui,Rect::from_center_size(at,vec2(14.,14.)),Icon::Star,12.,c.accent);
                        }
                        if crate::widgets::double(&response)&&!self.pending()&&!self.multiple{
                            self.single(item.key);action=Act::Choose(item.key,item.p.clone(),mode);
                        }else if response.clicked(){
                            let mods=ui.input(|i|i.modifiers);
                            self.click(rows,item.key,mods.command||mods.ctrl,mods.shift);
                        }
                        if drag&&response.drag_started(){self.single(item.key);self.drag=Some(item.key);}
                        if drag&&let Some(moving)=self.drag&&moving!=item.key
                            &&let Some(p)=ui.input(|i|i.pointer.interact_pos())&&area.contains(p)&&ui.clip_rect().contains(p){
                            let after=if self.list{p.y>area.center().y}else{p.x>area.center().x};
                            let stroke=Stroke::new(3.,c.accent);
                            if self.list{ui.painter().hline(area.x_range(),if after{area.bottom()}else{area.top()},stroke);}
                            else{ui.painter().vline(if after{area.right()}else{area.left()},area.y_range(),stroke);}
                            place=Some((moving,item.key,after));
                        }
                    }
                }
            });
        if self.drag.is_some()&&ui.input(|i|!i.pointer.primary_down()){
            if let Some((moving,anchor,after))=place&&ui.input(|i|i.pointer.primary_released()){
                let mut next=store.clone();
                match next.order(moving,anchor,after){
                    Ok(())=>action=self.persist(next,After::Update,false),
                    Err(e)=>self.warning=e,
                }
            }
            self.drag=None;
        }
        action
    }
}
