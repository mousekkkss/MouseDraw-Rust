use super::*;

impl Edit{
    fn label(self)->&'static str{match self{
        Self::NewGroup=>"新建图案分组",Self::GroupName=>"重命名分组",Self::Ungroup=>"解散分组",
        Self::Copy=>"复制图案",Self::Rename=>"重命名图案",Self::Move=>"移动到分组",Self::Delete=>"删除图案",
    }}
}
impl Browser{
    pub(super) fn prompt(&mut self,edit:Edit,store:&Store,entry:Option<&Entry>){
        self.name=match edit{
            Edit::Rename=>entry.map_or(String::new(),|e|e.p.name.clone()),
            Edit::Copy if self.chosen.len()==1=>entry.map_or(String::new(),|e|format!("{} 副本",store::clean(&e.p.name,146))),
            Edit::GroupName|Edit::Ungroup=>self.scope.label().into(),
            _=>String::new(),
        };
        self.folder=entry.filter(|e|e.own).map_or_else(||HOME.to_string(),|e|e.folder.clone());
        if !store.index.folders.contains(&self.folder){self.folder=HOME.into();}
        self.form=Some(edit);self.warning.clear();
    }
    fn commit(&self,edit:Edit,rows:&[Entry],store:&Store)->Result<Act,String>{
        let mut next=store.clone();
        let all_local=self.chosen.iter().all(|id|rows.iter().any(|e|e.own&&*id==e.key));
        if matches!(edit,Edit::Move|Edit::Rename|Edit::Delete)&&(!all_local||self.chosen.is_empty()){
            return Err("请选择本机图案".into())
        }
        let after=match edit{
            Edit::NewGroup=>{
                let group=next.group(&self.name)?;
                After::Focus(0,Some(group))
            }
            Edit::GroupName|Edit::Ungroup=>{
                let Scope::Group(group)=&self.scope else{return Err("请选择本机分组".into())};
                let folder=next.change_group(group,if edit==Edit::GroupName{Some(&self.name)}else{None})?;
                After::Focus(self.current,Some(folder))
            }
            Edit::Copy=>{
                let mut copies=self.rows_selected(rows);
                if copies.len()==1{copies[0].name=self.name.clone();}
                let id=next.add(copies,&self.folder)?;
                After::Focus(id,Some(store::clean(&self.folder,48)))
            }
            Edit::Move=>{
                let folder=next.group(&self.folder)?;
                for row in &mut next.index.rows{
                    if self.chosen.contains(&row.id){row.folder=folder.clone();}
                }
                After::Focus(self.current,Some(folder))
            }
            Edit::Rename=>{
                if self.chosen.len()!=1{return Err("请选择一个图案".into())}
                next.rename(self.current,&self.name)?;After::Update
            }
            Edit::Delete=>{next.delete(&self.chosen);After::Update}
        };
        Ok(self.persist(next,after,edit==Edit::Delete))
    }
    pub(super) fn form(&mut self,ui:&mut Ui,r:Rect,edit:Edit,store:&Store,rows:&[Entry],c:Chrome)->Act{
        let size=vec2(r.width().min(390.),r.height().min(255.));
        let panel=Rect::from_center_size(r.center(),size);
        let mut body=section(ui,"pattern-editor",panel);
        dialog::spacing(&mut body,false);
        let mut submit=false;let mut back=false;
        egui::ScrollArea::vertical().id_salt("pattern-editor-scroll").auto_shrink([false,false]).show(&mut body,|ui|{
            ui.heading(edit.label());
            ui.add_space(7.);
            match edit{
                Edit::Delete=>{
                    ui.label(format!("将从本机图案库删除所选的 {} 个图案。已应用的图案填充不受影响。",self.chosen.len()));
                    ui.weak("删除后无法撤销。");
                }
                Edit::Ungroup=>{ui.label(format!("「{}」中的全部图案会移至「{HOME}」。",self.scope.label()));}
                Edit::NewGroup|Edit::GroupName|Edit::Rename|Edit::Copy if edit!=Edit::Copy||self.chosen.len()==1=>{
                    let group=matches!(edit,Edit::NewGroup|Edit::GroupName);
                    ui.label(if group{"分组名称"}else{"图案名称"});
                    let response=ui.add_sized([ui.available_width(),34.],egui::TextEdit::singleline(&mut self.name).char_limit(if group{48}else{150}));
                    submit=response.lost_focus()&&ui.input(|i|i.key_pressed(egui::Key::Enter));
                }
                _=>{ui.label(format!("已选 {} 个图案",self.chosen.len()));}
            }
            if matches!(edit,Edit::Move|Edit::Copy){
                ui.label("存储分组");
                ui.horizontal(|ui|{
                    let w=(ui.available_width()-64.).max(72.);
                    ui.add_sized([w,34.],egui::TextEdit::singleline(&mut self.folder).char_limit(48));
                    egui::ComboBox::from_id_salt("pattern-group-target").selected_text("").width(43.).show_ui(ui,|ui|{
                        for folder in &store.index.folders{ui.selectable_value(&mut self.folder,folder.clone(),folder);}
                    });
                });
            }
            ui.add_space(8.);
            ui.horizontal(|ui|{
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    submit|=dialog::primary(ui,if edit==Edit::Delete{"确认删除"}else{"确定"},true,c);
                    back=ui.button("取消").clicked();
                });
            });
        });
        if back{Act::Close}else if submit{
            let result=self.commit(edit,rows,store);self.check(result)
        }else{Act::None}
    }
}
