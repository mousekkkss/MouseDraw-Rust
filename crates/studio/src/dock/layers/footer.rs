use super::*;
use crate::dock::Jump;
use mousedraw_canvas::effect;

impl LayerPanel {
    pub(super) fn toggle_multi(&mut self,d:&Desk){
        self.multi=!self.multi;
        self.selected.clear();
        if self.multi{self.selected.insert(d.editor.doc().active);}
    }
    pub(super) fn adjustment_menu(ui:&mut Ui,hit:&egui::Response,pending:&mut Option<Jump>){
        popup(ui,"new-adjustment",hit,|ui|{
            egui::ScrollArea::vertical().max_height((ui.ctx().screen_rect().height()-120.).clamp(136.,540.)).show(ui,|ui|{
                for (name,code)in [("纯色…",100),("渐变…",104),("图案…",101)]{
                    if command(ui,name,true){*pending=Some(Jump::Command(code));}
                }
                ui.separator();
                for (name,code)in [
                    ("亮度 / 对比度…",84),("色阶…",78),("曲线…",79),("曝光度…",85),
                    ("自然饱和度…",86),("色相 / 饱和度…",80),("色彩平衡…",81),("黑白…",82),
                    ("照片滤镜…",87),("通道混合器…",88),("颜色查找…",89),
                    ("反相",83),("色调分离…",90),("阈值…",91),("渐变映射…",92),
                    ("可选颜色…",93),("匹配颜色…",94),("替换颜色…",95)
                ]{
                    if command(ui,name,true){*pending=Some(Jump::Tone(code));}
                }
            });
        });
    }
    pub(super) fn add_button(&mut self,ui:&Ui,desk:&mut Desk,hit:egui::Response,pending:&mut Option<Jump>){
        if !hit.secondary_clicked() && !hit.clicked(){return;}
        let mods=release_keys(ui,hit.rect);
        if hit.secondary_clicked()||hit.clicked()&&mods.alt{
            *pending=Some(Jump::Command(109));
        }else if hit.clicked(){
            if mods.command||mods.ctrl{*pending=Some(Jump::Command(111));}
            else{self.run(desk,Action::Add);}
        }
    }
    pub(super) fn footer(&mut self,ui:&mut Ui,desk:&mut Desk,r:Rect,c:Chrome,pending:&mut Option<Jump>){
        ui.painter().rect_filled(r,0.,c.sheet);
        ui.painter().rect_filled(cell(r.left(),r.top(),r.width(),1.),0.,c.edge);
        let doc=desk.editor.doc();
        let l=doc.active_layer();
        let unlocked=!l.locked;
        let linked=l.link.is_some()&&!doc.layers.iter().any(|r|self.selected.contains(&r.id)&&r.link!=l.link);
        let mask=l.mask.is_some();
        let masked=doc.edit_mask;
        let count=if self.selected.is_empty(){1}else{self.selected_layers(doc).len()};
        let clear=unlocked&&count==1&&!l.group&&!l.alpha_lock&&!l.lock_pixels&&(!l.pixels.is_empty()||effect::protected(l)||mousedraw_smart::is_smart(l));
        let cells=[
            ("图层独立编辑 · 临时淡化其他图层",Icon::Focus,true,desk.projects.current.layer_view),
            ("多选图层",Icon::CheckCheck,true,self.multi),
            (if linked{"取消链接图层"}else{"链接图层"},if linked{Icon::Unlink2}else{Icon::Link2},linked||count>1,linked),
            ("图层样式",Icon::Layers,unlocked&&count==1&&!effect::adjustment(l),false),
            (if mask{"切换蒙版编辑"}else{"添加图层蒙版 · Alt 隐藏 · Ctrl 矢量蒙版"},Icon::CircleDot,unlocked&&count==1,masked),
            ("新建调整图层",Icon::Contrast,!masked,false),
            ("新建图层组",Icon::FolderPlus,unlocked,false),
            ("清除图层",Icon::BrushCleaning,clear,false),
            ("新建图层 · Ctrl 在下方新建 · Alt 设置名称",Icon::Plus,true,false),
            ("删除图层",Icon::Trash2,unlocked&&doc.layers.len()>count,false)
        ];
        let pitch=(r.width()-8.)/cells.len()as f32;
        for (i,(title,icon,enabled,active))in cells.into_iter().enumerate(){
            let at=cell(r.left()+4.+i as f32*pitch,r.top()+2.,pitch,27.);
            let hit=ui.interact(at,ui.make_persistent_id(("foot",i)),if enabled{Sense::click()}else{Sense::hover()});
            if active||enabled&&hit.hovered(){ui.painter().rect_filled(at,3.,if active{c.pink}else{c.hover});}
            let color=if !enabled{c.sub.gamma_multiply(0.42)}else if active{c.accent}else if hit.hovered(){c.text}else{c.sub};
            if i==3{center(ui,at,"fx",15.,color);}else{glyph(ui,at,icon,15.,color);}
            let hit=hit.on_hover_text(title);
            if !enabled{continue;}
            if i==5{Self::adjustment_menu(ui,&hit,pending);continue;}
            if i==8{self.add_button(ui,desk,hit,pending);continue;}
            if !hit.clicked(){continue;}
            let mods=ui.input(|i|i.modifiers);
            match i{
                0=>desk.toggle_layer_view(),
                1=>self.toggle_multi(desk),
                2=>self.run(desk,Action::Link(!linked)),
                3=>*pending=Some(Jump::EditStyle),
                4 if mods.ctrl||mods.command=>*pending=Some(Jump::Command(134)),
                4 if mask=>self.run(desk,Action::EditMask(!masked)),
                4=>self.run(desk,Action::Reveal(!mods.alt)),
                6=>self.run(desk,Action::Group),
                7=>self.run(desk,Action::Clear),
                9=>self.run(desk,Action::Remove),
                _=>{}
            }
        }
    }
}
