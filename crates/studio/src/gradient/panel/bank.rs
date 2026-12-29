use super::*;

#[derive(Default)]
pub(super)struct Choice{
    pub current:Option<usize>,pub expanded:bool,
    filter:usize,adobe:bool,remove:Option<usize>,
}
const CATEGORIES:[&str;6]=["所有渐变","基础","天空","材质","噪声","自定义"];
fn category(i:usize,r:&Ramp)->usize{
    if r.style==Type::Noise{4}else if i<6{1}else if i<12{2}else{3}
}
fn card(d:&Desk,ui:&Ui,r:Rect,cache:&mut Cache,preset:&Ramp,active:bool,key:(usize,usize))->bool{
    let c=widgets::color(ui);
    let click=ui.interact(r,ui.make_persistent_id(("card",key)),Sense::click());
    if ui.is_rect_visible(r){
        let bg=if active{c.pink}else if click.hovered(){c.hover}else{c.field};
        let edge=if active{c.accent}else{c.edge};
        ui.painter().rect(r,4.,bg,Stroke::new(1.,edge),StrokeKind::Inside);
        cache.paint(d,ui,cell(r.left()+5.,r.top()+5.,r.width()-10.,29.),preset);
        let a=cell(r.left()+3.,r.top()+34.,r.width()-6.,r.height()-35.);
        ui.painter_at(a).text(a.center(),Align2::CENTER_CENTER,&preset.name,FontId::proportional(11.4),if active{c.accent}else{c.text});
    }
    click.on_hover_text(&preset.name).clicked()
}
impl Panel{
    fn list(&mut self,d:&Desk,ui:&mut Ui,files:&Files,cache:&mut Cache){
        let custom=&files.library;
        let chosen=self.bank.filter;
        let mut selection=None;
        for (group,&title)in CATEGORIES.iter().enumerate().skip(1){
            if chosen!=0&&chosen!=group{continue;}
            let entries;
            let ramps=if group==5{custom.as_slice()}else{
                entries=files.builtins.iter().enumerate().filter_map(|(i,r)|(category(i,r)==group).then_some(i)).collect::<Vec<_>>();
                let (Some(&start),Some(&last))=(entries.first(),entries.last())else{continue;};
                &files.builtins[start..=last]
            };
            if ramps.is_empty(){
                if chosen==5{ui.weak("点击保存，将当前渐变加入自定义库");}
                continue;
            }
            let (tag,_)=ui.allocate_exact_size(vec2(ui.available_width(),24.),Sense::hover());
            label(ui,tag,title,12.6,widgets::color(ui).text);
            let length=ramps.len();
            let h=60.;
            let total=length.div_ceil(2);
            let (block,_)=ui.allocate_exact_size(vec2(ui.available_width(),total as f32*h),Sense::hover());
            let first=((ui.clip_rect().top()-block.top())/h).floor().max(0.)as usize;
            let last=(((ui.clip_rect().bottom()-block.top())/h).ceil().max(0.)as usize).min(total);
            let w=(block.width()-6.)/2.;
            for row in first..last{
                for col in 0..2{
                    let i=row*2+col;let Some(entry)=ramps.get(i)else{break;};
                    let rect=cell(block.left()+col as f32*(w+6.),block.top()+row as f32*h,w,h-5.);
                    let chosen=if group==5{self.bank.current==Some(i)}else{self.bank.current.is_none()&&*entry==self.value.recipe.spec.ramp};
                    if card(d,ui,rect,cache,entry,chosen,(group,i)){selection=Some((entry.clone(),(group==5).then_some(i)));}
                }
            }
            ui.add_space(11.);
        }
        if let Some((v,i))=selection{self.use_preset(v,i);self.bank.expanded=false;self.bank.remove=None;}
    }
    pub(super) fn shelf(&mut self,ui:&mut Ui,d:&mut Desk,area:Rect,files:&mut Files,cache:&mut Cache,compact:bool){
        let c=widgets::color(ui);
        let top=cell(area.left(),area.top(),area.width(),36.);
        let bottom=cell(area.left(),area.bottom()-79.,area.width(),79.);
        let book=Rect::from_min_max(pos2(area.left(),top.bottom()+if compact{7.}else{11.}),pos2(area.right(),bottom.top()-9.));
        let mut row=section(ui,"bank-filter",top);
        row.horizontal_centered(|ui|{
            ui.spacing_mut().item_spacing.x=7.;
            ui.spacing_mut().interact_size.y=34.;
            egui::ComboBox::from_id_salt("select-bank").selected_text(CATEGORIES[self.bank.filter]).width(area.width()-88.).show_ui(ui,|ui|{
                for (i,&name)in CATEGORIES.iter().enumerate(){ui.selectable_value(&mut self.bank.filter,i,name);}
            });
            ui.add_enabled_ui(files.available(),|ui|{
                if icon(ui,Icon::Save,"保存为自定义渐变",false,32.).clicked(){
                    self.bank.current=files.add(d,vec![self.value.recipe.spec.ramp.clone()]);self.bank.filter=5;self.bank.remove=None;
                }
            });
            ui.add_enabled_ui(files.available()&&self.bank.current.is_some(),|ui|{
                if icon(ui,Icon::Trash2,"删除自定义预设",false,32.).clicked(){self.bank.remove=self.bank.current;}
            });
        });
        ui.painter().rect(book,6.,c.sheet,Stroke::new(1.,c.edge),StrokeKind::Inside);
        let mut body=section(ui,"ramp-bank",book.shrink(if compact{8.}else{12.}));
        if let Some(i)=self.bank.remove{
            body.horizontal_wrapped(|ui|{
                ui.label("删除此预设？");
                if ui.button("删除").clicked(){files.delete(d,i);self.bank.remove=None;self.bank.current=None;}
                if ui.button("取消").clicked(){self.bank.remove=None;}
            });
        }
        egui::ScrollArea::vertical().auto_shrink([false,false]).id_salt(("gradient-presets",self.bank.filter)).show(&mut body,|ui|{
            self.list(d,ui,files,cache);
        });
        let mut footer=section(ui,"ramp-port",bottom);
        footer.spacing_mut().item_spacing=vec2(6.,6.);
        footer.add_enabled_ui(files.available(),|ui|{
            ui.spacing_mut().interact_size.y=34.;
            ui.horizontal(|ui|{
                if icon(ui,Icon::FolderInput,"导入渐变",false,31.).clicked()||ui.button("导入").clicked(){
                    files.pick(d,Save::Open{pattern:false});
                }
                combo(ui,"format",area.width()-136.,&mut self.bank.adobe,&[(false,"JSON"),(true,"GRD")]);
                if icon(ui,Icon::Download,"导出当前渐变",false,31.).clicked(){
                    files.pick(d,Save::Ramps{items:Arc::new(vec![self.value.recipe.spec.ramp.clone()]),adobe:self.bank.adobe});
                }
            });
            ui.add_enabled_ui(!files.library.is_empty(),|ui|{
                let caption=format!("导出自定义渐变库 · {}",files.library.len());
                if ui.add_sized([area.width(),30.],egui::Button::new(caption)).clicked(){
                    files.pick(d,Save::Ramps{items:files.library.clone(),adobe:self.bank.adobe});
                }
            });
        });
    }
}
