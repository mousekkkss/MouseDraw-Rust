use super::*;

const NAMES:[&str;5]=["线稿铺色","围住上色","发丝补漏","套索分色","替换指定颜色"];
fn built_in(index:usize)->Options{
    match index{
        0=>Options{gap:3,scale:2,..Default::default()},
        1=>Options{mode:Mode::Enclose,gap:2,scale:1,..Default::default()},
        2=>Options{mode:Mode::Missed,diameter:38,target:Target::Soft,scale:1,..Default::default()},
        3=>Options{mode:Mode::Lasso,..Default::default()},
        4=>Options{mode:Mode::Area,target:Target::Color,closed:false,..Default::default()},
        _=>Options::default(),
    }
}
impl Dialog{
    fn preset_name(&self,i:usize)->&str{
        if i<NAMES.len(){NAMES[i]}else{self.settings.presets.get(i-NAMES.len()).map_or("自定义设置",|p|p.name.as_str())}
    }
    pub(super) fn presets(&mut self,ui:&mut Ui){
        ui.horizontal_centered(|ui|{
            let selected=self.preset.map_or("自定义设置",|i|self.preset_name(i)).to_owned();
            let screen=ui.ctx().screen_rect().width();
            let width=if screen<=620.{116.}else if screen<=880.{139.}else{170.};
            let width=(ui.available_width()-129.).clamp(70.,width);
            ui.spacing_mut().combo_width=width;
            let mut select=None;
            egui::ComboBox::from_id_salt("fill-presets").width(width).selected_text(selected).show_ui(ui,|ui|{
                for i in 0..NAMES.len()+self.settings.presets.len(){
                    if i==NAMES.len(){ui.separator();}
                    if ui.selectable_label(self.preset==Some(i),self.preset_name(i)).clicked(){select=Some(i);}
                }
            });
            if let Some(i)=select{
                self.preset=Some(i);
                self.settings.options=if i<NAMES.len(){built_in(i)}else{self.settings.presets[i-NAMES.len()].options};
            }
            if button(ui,Icon::Save,"存储填充预设"){
                self.name=Some(format!("填充预设 {}",self.settings.presets.len()+1));
            }
            let custom=self.preset.is_some_and(|i|i>=NAMES.len());
            if ui.add_enabled_ui(custom,|ui|button(ui,Icon::Trash2,"删除填充预设")).inner{self.remove=true;}
            if button(ui,Icon::RotateCcw,"重置填充参数"){self.settings.options=Options::default();self.preset=None;}
        });
    }
    pub(super) fn preset_prompt(&mut self,ctx:&Context)->bool{
        if !self.remove&&self.name.is_none(){return false;}
        let confirm=egui::Modal::new("bucket-confirm-preset".into()).show(ctx,|ui|{
            ui.set_width((ctx.screen_rect().width()-56.).clamp(185.,330.));
            let (label,allowed)=if let Some(ref mut name)=self.name{
                ui.strong("存储填充预设");
                ui.weak("确认应用设置后在本机保存，参照层只随工程保存。");
                ui.add(egui::TextEdit::singleline(name).char_limit(64).desired_width(ui.available_width()));
                let value=name.trim();
                let exists=self.settings.presets.iter().any(|p|p.name==value);
                let full=!exists&&self.settings.presets.len()>=48;
                if full{ui.label("已保存 48 个预设，请先删除不需要的预设。");}
                if exists{ui.label("确认后会替换同名自定义预设。");}
                (if exists{"确认替换"}else{"保存"},!full&&!value.is_empty())
            }else{
                ui.strong("删除填充预设");
                if let Some(i)=self.preset{ui.label(format!("删除「{}」？",self.preset_name(i)));}
                ("删除",true)
            };
            ui.horizontal(|ui|{
                if ui.button("取消").clicked(){Some(false)}
                else if ui.add_enabled(allowed,egui::Button::new(label)).clicked(){Some(true)}
                else{None}
            }).inner
        });
        if let Some(ok)=confirm.inner.or_else(||confirm.should_close().then_some(false)){
            if ok{
                if let Some(name)=&self.name{
                    let name=name.trim().to_owned();
                    self.settings.presets.retain(|p|p.name!=name);
                    self.settings.presets.insert(0,Preset{name,options:self.settings.options});
                    self.preset=Some(NAMES.len());
                }else if let Some(i)=self.preset.and_then(|i|i.checked_sub(NAMES.len()))&&i<self.settings.presets.len(){
                    self.settings.presets.remove(i);self.preset=None;
                }
            }
            self.name=None;self.remove=false;
        }
        true
    }
}
