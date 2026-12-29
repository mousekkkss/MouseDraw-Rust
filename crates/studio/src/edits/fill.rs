use super::*;
use mousedraw_selection::{self as select,Corner,Modify,Mode};

#[derive(Clone,Copy,PartialEq,Eq,Default)]
enum Side{Inside,#[default]Center,Outside}
#[derive(Clone)]
pub(super) struct Options{
    side:Side,
    width:u16,
    mode:Blend,
    opacity:u8,
    keep:bool,
    pub(super) new_layer:bool,
    rounded:bool,
}
impl Default for Options{
    fn default()->Self{Self{side:Side::Center,width:3,mode:Blend::Normal,opacity:100,keep:false,new_layer:false,rounded:true}}
}
pub(super) struct Dialog{
    pub opts:Options,
    stroke:bool,
    fg:[u8;3],
    bg:[u8;3],
    color:[u8;3],
}
impl Dialog{
    pub fn new(d:&Desk,code:u16)->Self{
        Self{opts:d.edits.recipe.clone(),stroke:code==43,fg:d.color,bg:d.background,color:d.color}
    }
    pub fn show(&mut self,ctx:&egui::Context)->Option<bool>{
        let mut decision=None;
        let result=egui::Modal::new("fill-or-stroke".into()).show(ctx,|ui|{
            ui.set_width((ctx.screen_rect().width()-48.).clamp(170.,345.));
            ui.heading(if self.stroke{"描边选区"}else{"填充"});
            ui.separator();
            egui::ScrollArea::vertical().max_height((ctx.screen_rect().height()-150.).max(72.)).show(ui,|ui|{
                ui.add_space(6.);
                self.controls(ui);
                ui.add_space(6.);
            });
            ui.separator();
            ui.horizontal(|ui|{
                ui.add_space((ui.available_width()-169.).max(0.));
                if ui.add_sized([76.,30.],egui::Button::new("取消")).clicked(){decision=Some(false);}
                if ui.add_sized([76.,30.],egui::Button::new("确定").fill(ui.visuals().selection.bg_fill)).clicked(){
                    decision=Some(true);
                }
            });
        });
        if result.should_close(){Some(false)}
        else if !ctx.wants_keyboard_input()&&ctx.input(|i|i.key_pressed(egui::Key::Enter)){Some(true)}
        else{decision}
    }
    fn controls(&mut self,ui:&mut Ui){
        let o=&mut self.opts;
        ui.horizontal_wrapped(|ui|{
            ui.label("颜色");
            ui.color_edit_button_srgb(&mut self.color);
            for (name,value) in [("前景",self.fg),("背景",self.bg),("白色",[255;3]),("黑色",[0;3]),("灰色",[128;3])]{
                ui.selectable_value(&mut self.color,value,name);
            }
        });
        if self.stroke{
            ui.horizontal_wrapped(|ui|{
                ui.label("位置");
                ui.selectable_value(&mut o.side,Side::Inside,"内部");
                ui.selectable_value(&mut o.side,Side::Center,"居中");
                ui.selectable_value(&mut o.side,Side::Outside,"外部");
                ui.checkbox(&mut o.rounded,"圆角");
            });
            ui.add(egui::Slider::new(&mut o.width,1..=512).logarithmic(true).suffix(" px").text("宽度"));
        }
        ui.horizontal_wrapped(|ui|{
            ui.label("混合模式");
            egui::ComboBox::from_id_salt("paint-mode").selected_text(o.mode.name()).show_ui(ui,|ui|{
                for &mode in Blend::ALL{ui.selectable_value(&mut o.mode,mode,mode.name());}
            });
        });
        ui.add(egui::Slider::new(&mut o.opacity,1..=100).suffix("%").text("不透明度"));
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut o.new_layer,"新建图层");
            ui.add_enabled(!o.new_layer,egui::Checkbox::new(&mut o.keep,"保留透明区域"));
        });
    }
    pub fn apply(self,d:&mut Desk){
        let o=self.opts;
        let [r,g,b]=self.color;
        let pass=Pass{preserve_alpha:!o.new_layer&&o.keep,opacity:((u32::from(o.opacity)*65535+50)/100) as u16,
            blend:o.mode,..Pass::solid(rgba16([r,g,b,255]))};
        let title=if self.stroke{"选区描边"}else{"填充"};
        let action=d.action_parameter(title,||{
            let side=match o.side{Side::Inside=>"inside",Side::Outside=>"outside",Side::Center=>"center"};
            serde_json::json!({
                "kind":if self.stroke{"stroke"}else{"fill"},
                "color":format!("#{r:02x}{g:02x}{b:02x}"),"opacity":f64::from(o.opacity)/100.,
                "blend":o.mode.code(),"preserve":!o.new_layer&&o.keep,"layer":o.new_layer,
                "side":side,"width":o.width,"rounded":o.rounded
            })
        });
        d.submit_recorded(title,action,move|mut doc,budget,ctx|{
            let selection=doc.selection.clone();
            let mut work=Work::new(ctx,budget);
            if self.stroke{
                let current=selection.as_ref().ok_or("请先建立选区")?;
                let corner=if o.rounded{Corner::Round}else{Corner::Sharp};
                let part=select::Work::new(ctx,budget/2);
                let op=match o.side{Side::Inside=>Modify::Contract,Side::Outside=>Modify::Expand,Side::Center=>Modify::Border};
                let mut edge=select::modify(current,op,f32::from(o.width),false,corner,part)?;
                if o.side!=Side::Center{
                    let sub=part.reserve(edge.bytes())?;
                    edge=if o.side==Side::Inside{select::combine(Some(current),&edge,Mode::Subtract,sub)?}
                        else{select::combine(Some(&edge),current,Mode::Subtract,sub)?};
                }
                work.reserve(edge.bytes())?;
                doc.selection=Some(edge);
            }
            if o.new_layer{edit::insert_layer(&mut doc,Layer::empty(0,title))?;}
            edit::fill(&mut doc,pass,&mut work)?;
            doc.selection=selection;
            Ok(Outcome::update(doc))
        });
    }
}
