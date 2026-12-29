use super::*;
use picture::{Fit,Shape};
impl Panel{
    pub(super) fn frame_ui(&mut self,d:&mut Desk,ui:&mut Ui){
        if self.tab==0{
            title(ui,"图框名称");self.dimensions(ui);
            let Some(style)=self.draft.spec.as_mut()else{return;};
            ui.separator();title(ui,"图框形状");
            ui.horizontal_wrapped(|ui|{
                for (name,shape,ok) in [
                    ("矩形",Shape::Rect,true),("椭圆",Shape::Ellipse,true),
                    ("原始轮廓",Shape::Original,self.setup.extent.is_some()||self.setup.old.is_some()),
                    ("选区",Shape::Selection,self.setup.selection.is_some())]{
                    ui.add_enabled_ui(ok,|ui|{ui.selectable_value(&mut style.shape,shape,name);});
                }
            });
            if style.shape==Shape::Rect{
                let max=self.draft.current().map_or(512.,|v|v.area[2].min(v.area[3])as f64*0.5);
                if let Some(s)=&mut self.draft.spec{
                    ui.add(egui::Slider::new(&mut s.radius,0.0..=max).text("圆角").suffix(" px"));
                }
            }
            if let Some(style)=&mut self.draft.spec{
                ui.checkbox(&mut style.linked,"链接图框与内容");
                if self.setup.old.is_none(){ui.checkbox(&mut style.hide_original,"隐藏原图层");}
                else{ui.small("保留手绘边缘时，请选择原始轮廓。");}
            }
            ui.separator();
            ui.horizontal_wrapped(|ui|{
                if ui.button("还原图框").clicked(){
                    let b=self.setup.selection.or(self.setup.extent).unwrap_or_else(||self.full());
                    let spec=self.setup.old.clone().unwrap_or_else(||picture::Spec::new(b));
                    if let Some(item)=self.draft.current_mut(){item.area=spec.area;item.name=spec.name.clone();}
                    self.draft.spec=Some(spec);self.zoom_fit=true;
                }
                if ui.button("置入图像").clicked(){self.awaiting=true;d.requests.push(Request::Open);}
            });
            return;
        }
        title(ui,"图框内容");
        let old=self.draft.source.clone();
        ui.horizontal_wrapped(|ui|{
            if ui.button("从文件选择").clicked(){self.awaiting=true;d.requests.push(Request::Open);}
            ui.selectable_value(&mut self.draft.source,Contents::Empty,"空图框");
            if self.setup.old.is_some(){ui.selectable_value(&mut self.draft.source,Contents::Existing,"原始内容");}
            else if self.setup.extent.is_some(){ui.selectable_value(&mut self.draft.source,Contents::Group,"所选图层");}
        });
        if let Contents::File(path)=&self.draft.source{
            ui.add(egui::Label::new(path.file_name().unwrap_or_default().to_string_lossy().to_string()).truncate());
        }
        let name=match self.draft.source{
            Contents::Layer(id)=>self.setup.layers.iter().find(|v|v.id==id).map(|v|v.name.as_str()).unwrap_or("未找到图层"),
            _=>"使用工程中的图层",
        };
        ComboBox::from_id_salt("content-source").width(ui.available_width()).selected_text(name).show_ui(ui,|ui|{
            for l in self.setup.layers.iter().rev(){
                if l.area.is_none()||self.setup.old.is_some()&&l.id==d.editor.doc().active{continue;}
                ui.selectable_value(&mut self.draft.source,Contents::Layer(l.id),&l.name);
            }
        });
        ui.separator();
        let Some(style)=&mut self.draft.spec else{return;};
        if self.draft.source!=old{
            style.reset();
            style.fit=if self.draft.source==Contents::Existing{Fit::Keep}else{Fit::Cover};
        }
        if self.draft.source==Contents::Empty{
            ui.small("空图框可作为图像占位符。也可把本地图片拖入图框窗口。");
            return;
        }
        title(ui,"适配");
        ui.horizontal_wrapped(|ui|{
            for (name,k) in [("原位",Fit::Keep),("填满",Fit::Cover),("完整",Fit::Contain),("拉伸",Fit::Stretch),("实际大小",Fit::Actual)]{
                if k==Fit::Keep&&matches!(self.draft.source,Contents::File(_)){continue;}
                ui.selectable_value(&mut style.fit,k,name);
            }
        });
        let mut percent=style.scale*100.;
        ui.spacing_mut().slider_width=ui.available_width().mul_add(0.48,0.).clamp(78.,192.);
        if ui.add(egui::Slider::new(&mut percent,1.0..=3200.).logarithmic(true).suffix("%").text("缩放")).changed(){style.scale=percent*0.01;}
        ui.add(egui::Slider::new(&mut style.angle,-180.0..=180.).text("旋转").suffix("°"));
        ui.horizontal_wrapped(|ui|{
            ui.label("偏移");
            for i in 0..2{ui.add(DragValue::new(&mut style.offset[i]).range(-131072.0..=131072.).prefix(["X ","Y "][i]).suffix(" px"));}
        });
        ui.horizontal_wrapped(|ui|{
            for (i,symbol) in [Icon::FlipHorizontal2,Icon::FlipVertical2].into_iter().enumerate(){
                if icon(ui,symbol,["水平翻转内容","垂直翻转内容"][i],style.flip[i],34.).clicked(){style.flip[i]=!style.flip[i];}
            }
            if ui.button("复位内容").clicked(){style.reset();}
        });
        title(ui,"内容对齐");
        let names=["左上","上方","右上","左侧","居中","右侧","左下","下方","右下"];
        egui::Grid::new("frame-align").spacing(vec2(4.,4.)).show(ui,|ui|{
            for (i,name) in names.iter().enumerate(){
                let a=[(i%3)as f64*0.5,(i/3)as f64*0.5];
                let enabled=style.fit!=Fit::Keep&&style.align==a;
                if ui.add_sized([56.,30.],egui::SelectableLabel::new(enabled,*name)).clicked(){
                    if style.fit==Fit::Keep{style.fit=Fit::Actual;}
                    style.align=a;style.offset=[0.;2];
                }
                if i%3==2{ui.end_row();}
            }
        });
    }
}
