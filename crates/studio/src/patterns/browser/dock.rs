use super::*;

#[derive(Default)]
pub(in crate::patterns) struct Quick{
    folder:String,cache:Cache,
}
impl Quick{
    pub(in crate::patterns) fn reset(&mut self){self.cache.clear();}
    #[cfg(test)]
    pub(in crate::patterns) fn ready(&self)->Result<bool,String>{
        if !self.cache.error.is_empty(){return Err(self.cache.error.clone());}
        Ok(self.cache.work.is_none()&&self.cache.want.is_empty()&&!self.cache.images.is_empty())
    }
    fn rows<'a>(&self,store:&'a Store,stock:&'a [Pattern])->Vec<(u64,&'a Pattern)>{
        let mut out=Vec::with_capacity(96);
        for (i,p)in stock.iter().enumerate(){
            if self.folder.is_empty()||self.folder==stock::NAMES[i].1{out.push((i as u64+1,p));}
        }
        for (entry,p)in store.index.rows.iter().zip(&store.tiles){
            if self.folder.is_empty()||self.folder==entry.folder{out.push((entry.id,p));}
        }
        out
    }
    fn draw(&mut self,d:&Desk,ui:&mut Ui,r:Rect)->Act{
        self.cache.tick(d);
        let store=&d.patterns.store;
        let mut ui=section(ui,"quick-patterns",r.shrink2(vec2(6.,4.)));
        let c=crate::widgets::color(&ui);
        let mut action=Act::None;
        let mut folders=Vec::new();
        for (_,f,_,_)in stock::NAMES{if !folders.contains(&f){folders.push(f);}}
        for f in &store.index.folders{if !folders.contains(&f.as_str()){folders.push(f.as_str());}}
        if !folders.contains(&self.folder.as_str()){self.folder.clear();}
        let width=ui.available_width();
        ui.horizontal(|ui|{
            egui::ComboBox::from_id_salt("category").width((width-31.).max(60.)).truncate()
                .selected_text(if self.folder.is_empty(){"全部图案"}else{&self.folder})
                .show_ui(ui,|ui|{
                    ui.selectable_value(&mut self.folder,String::new(),"全部图案");
                    for f in folders{ui.selectable_value(&mut self.folder,f.to_owned(),f);}
                });
            if icon(ui,Icon::FolderOpen,"管理图案",false,26.).clicked(){action=Act::Open;}
        });
        ui.add_space(5.);
        let stock=builtins();
        let rows=self.rows(store,&stock);
        let selected=d.current_pattern().map(|p|p.pixels.token());
        let enabled=!d.patterns.modal()&&!d.patterns.blocked()&&!d.editor.drawing();
        let msg=if self.cache.error.is_empty(){&d.patterns.warning}else{&self.cache.error};
        if !msg.is_empty(){ui.colored_label(c.accent,msg);}
        egui::ScrollArea::vertical().id_salt("patterns").auto_shrink([false,false]).show(&mut ui,|ui|{
            let width=ui.available_width();
            let n=(((width+4.)/45.).floor()as usize).max(1);
            let pitch=(width+4.)/n as f32;
            for row in rows[..rows.len().min(96)].chunks(n){
                let (line,_)=ui.allocate_exact_size(vec2(width,pitch),Sense::hover());
                if !ui.is_rect_visible(line){continue;}
                for (col,&(key,p))in row.iter().enumerate(){
                    let r=cell(line.left()+pitch*col as f32,line.top(),pitch-4.,pitch-4.);
                    let active=selected.as_ref().map_or(key==store.index.selected,|t|t.matches(&p.pixels));
                    let hit=ui.interact(r,ui.make_persistent_id(key),if enabled{Sense::click()}else{Sense::hover()});
                    self.cache.draw_tile(ui,r.shrink(2.),c,key,p);
                    ui.painter().rect_stroke(r,3.,Stroke::new(1.,if active||hit.hovered(){c.accent}else{c.edge}),egui::StrokeKind::Inside);
                    if hit.on_hover_text(format!("{} · 用图案图章绘制",p.name)).clicked(){action=Act::Choose(key,p.clone(),Use::Stamp);}
                }
            }
            if rows.is_empty(){ui.weak("此分类暂无图案");}
            if rows.len()>96&&ui.link(format!("查看全部 {} 个图案",rows.len())).clicked(){action=Act::Open;}
        });
        action
    }
}
impl Desk{
    pub(crate) fn docked_patterns(&mut self,ui:&mut Ui,r:Rect){
        self.load_patterns();
        let mut quick=std::mem::take(&mut self.patterns.quick);
        let action=quick.draw(self,ui,r);
        self.patterns.quick=quick;
        match action{
            Act::Open=>{self.pattern_command(103);}
            Act::Choose(..)=>{
                let mut state=std::mem::take(&mut self.patterns);
                let immediate=state.accept(self,action);
                self.patterns=state;
                if let Some((p,mode))=immediate{self.apply_pattern(p,mode);}
            }
            _=>{}
        }
    }
}
