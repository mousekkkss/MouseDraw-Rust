use super::*;
use edit::clear;
impl Desk{
    pub(crate) fn request_layer_clear(&mut self,count:usize){
        if count!=1{self.message="请只选择一个图层".into();return;}
        if self.selections.painting(){self.message="请先返回图层内容".into();return;}
        if self.edits.modal()||self.editor.drawing()||self.paint.busy()||self.geometry.active()||self.filters.modal()
            ||self.paths_captured()||self.gradient.captured()||self.selection_captured(){
            self.message="请先结束当前操作".into();return;
        }
        if mousedraw_smart::is_smart(self.editor.doc().active_layer())&&self.interchange.smart_descendant(self.projects.current.key).is_some(){
            self.message="请先完成智能对象编辑".into();return;
        }
        match clear::check(self.editor.doc()){
            Ok(true)=>self.edits.clear=Some(Target::new(self)),
            Ok(false)=>self.clear_layer_content(),
            Err(e)=>self.message=e
        }
        self.context.request_repaint();
    }
    fn clear_layer_content(&mut self){
        if self.editor.doc().active_layer().metadata.contains_key(mousedraw_canvas::effect::OLD_ROW)||
            clear::check(self.editor.doc())==Ok(true){
            self.edit_pixels("清除图层",clear::content);
        }else if let Err(e)=self.editor.edit("清除图层",|doc|{
            let l=doc.active_mut();l.pixels=Default::default();l.forget_exterior(false);
            doc.edit_mask=false;Ok(())
        }){self.message=e;}
    }
    pub(super) fn clear_layer_ui(&mut self,ctx:&egui::Context){
        let Some(target)=self.edits.clear.take()else{return;};
        if !target.matches(self)||self.selected_layers().len()!=1{
            self.message="图层已变化，未清除".into();return;
        }
        let mut confirm=false;
        let mut cancel=false;
        let dialog=egui::Modal::new("clear-layer-content".into()).show(ctx,|ui|{
            ui.set_width((ctx.screen_rect().width()-60.).clamp(172.,365.));
            ui.heading("清除图层");
            ui.separator();
            ui.label(format!("清空「{}」的可编辑内容并转为空白绘画层？",self.editor.doc().active_layer().name));
            ui.weak("保留图层位置和蒙版。清除后可以撤销。");
            ui.add_space(10.);
            ui.horizontal(|ui|{
                ui.add_space((ui.available_width()-170.).max(0.));
                cancel=ui.add_sized([70.,35.],egui::Button::new("取消")).clicked();
                confirm=ui.add_sized([88.,35.],egui::Button::new("确认清除").fill(ui.visuals().selection.bg_fill)).clicked();
            });
        });
        if dialog.should_close()||cancel{return;}
        if confirm{self.clear_layer_content();}else{self.edits.clear=Some(target);}
    }
}
