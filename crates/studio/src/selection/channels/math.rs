use super::*;
use mask::{Calculation,Arithmetic};

#[derive(Clone,Copy,PartialEq,Eq)]
pub(in crate::selection) enum Output{Selection,Mask,Layer,Channel,Current,Extra(usize)}
#[derive(Clone)]
pub(in crate::selection) struct Calculator{
    pub calc:Calculation,pub output:Output,pub rgb:[Input;3],pub alpha:Option<Input>,pub name:String,
}
impl Default for Calculator{
    fn default()->Self{
        Self{calc:Calculation::default(),output:Output::Selection,
            rgb:[Component::Red,Component::Green,Component::Blue].map(|c|Input::new(Source::Merged,c)),alpha:None,
            name:"计算结果".into()}
    }
}
pub(in crate::selection) fn component_name(v:Component)->&'static str{
    match v{Component::Luma=>"明度",Component::Rgb=>"RGB",Component::Red=>"红",Component::Green=>"绿",Component::Blue=>"蓝",Component::Alpha=>"透明度"}
}
fn sources(doc:&Document,channels:&[Channel])->Vec<(Source,String)> {
    let mut rows=vec![(Source::Merged,"合并图层".into()),(Source::Visible,"可见画面（含纸张）".into())];
    if doc.selection.is_some(){rows.push((Source::Selection,"当前选区".into()));}
    for layer in doc.layers.iter().rev(){
        if !layer.group{rows.push((Source::Layer(layer.id),format!("图层 · {}",layer.name)));}
        if layer.mask.is_some(){rows.push((Source::Mask(layer.id),format!("蒙版 · {}",layer.name)));}
    }
    for c in channels{rows.push((Source::Channel(c.plane),format!("通道 · {}",c.name)));}
    rows
}
pub(in crate::selection) fn input_ui(ui:&mut Ui,id:&str,v:&mut Input,d:&Document,channels:&[Channel],color:bool){
    let rows=sources(d,channels);
    let selected=rows.iter().find(|(key,_)|*key==v.source).map_or("请选择",|(_,name)|name.as_str());
    ui.push_id(id,|ui|ui.horizontal_wrapped(|ui|{
        ui.label(id);
        egui::ComboBox::from_id_salt("source").selected_text(selected).width(148.).show_ui(ui,|ui|{
            for (key,label) in &rows{ui.selectable_value(&mut v.source,*key,label);}
        });
        if matches!(v.source,Source::Layer(_)|Source::Merged|Source::Visible){
            if !color&&v.component==Component::Rgb{v.component=Component::Luma;}
            egui::ComboBox::from_id_salt("component").selected_text(component_name(v.component)).width(69.).show_ui(ui,|ui|{
                for pick in [Component::Rgb,Component::Luma,Component::Red,Component::Green,Component::Blue,Component::Alpha]{
                    if color||pick!=Component::Rgb{ui.selectable_value(&mut v.component,pick,component_name(pick));}
                }
            });
        }
        ui.checkbox(&mut v.invert,"反相");
    }));
}
impl Calculator{
    pub(in crate::selection) fn new(code:u16,d:&Document,rows:&[Channel],edit:Option<&Channel>)->Self{
        let mut s=Self::default();
        if code==357{
            s.calc.base=if let Some(c)=edit{Input::new(Source::Channel(c.plane),Component::Alpha)}
                else if d.edit_mask{Input::new(Source::Mask(d.active),Component::Alpha)}
                else{Input::new(Source::Layer(d.active),Component::Rgb)};
            s.calc.front.component=Component::Rgb;
            s.calc.preserve_alpha=d.active_layer().alpha_lock;
            s.calc.gate=d.selection.as_ref().map(|_|Input::new(Source::Selection,Component::Alpha));
            s.output=if let Some(c)=edit{Output::Extra(c.plane)}else if d.edit_mask{Output::Mask}else{Output::Current};
        }else if code==360{
            if rows.len()>=3{
                for (slot,c) in s.rgb.iter_mut().zip(rows.iter().rev().take(4).collect::<Vec<_>>().into_iter().rev().take(3)){
                    *slot=Input::new(Source::Channel(c.plane),Component::Alpha);
                }
                if rows.len()>=4{s.alpha=Some(Input::new(Source::Channel(rows.last().unwrap().plane),Component::Alpha));}
            }
            s.output=Output::Layer;s.name="合并通道".into();
        }
        s
    }
    pub(in crate::selection) fn show(&mut self,ui:&mut Ui,code:u16,d:&Document,rows:&[Channel]){
        if code==360{
            for (label,input) in ["红","绿","蓝"].into_iter().zip(&mut self.rgb){input_ui(ui,label,input,d,rows,false);}
            let mut alpha=self.alpha.is_some();
            if ui.checkbox(&mut alpha,"指定透明度").changed(){
                self.alpha=alpha.then(||Input::new(Source::Merged,Component::Alpha));
            }
            if let Some(v)=&mut self.alpha{input_ui(ui,"透明度",v,d,rows,false);}
            ui.horizontal(|ui|{ui.label("图层名称");ui.text_edit_singleline(&mut self.name);});
            return;
        }
        let calc=&mut self.calc;
        if code==358{input_ui(ui,"源 1",&mut calc.base,d,rows,true);}
        input_ui(ui,if code==358{"源 2"}else{"图像来源"},&mut calc.front,d,rows,true);
        ui.separator();
        ui.horizontal_wrapped(|ui|{
            ui.label("混合");
            let name=match calc.mode{Arithmetic::Blend(b)=>b.name(),Arithmetic::Plus{..}=>"相加",Arithmetic::Minus{..}=>"相减"};
            egui::ComboBox::from_id_salt("operation").selected_text(name).show_ui(ui,|ui|{
                for &b in Blend::ALL{ui.selectable_value(&mut calc.mode,Arithmetic::Blend(b),b.name());}
                ui.separator();
                ui.selectable_value(&mut calc.mode,Arithmetic::Plus{scale:1.,offset:0.},"相加");
                ui.selectable_value(&mut calc.mode,Arithmetic::Minus{scale:1.,offset:0.},"相减");
            });
            ui.checkbox(&mut calc.preserve_alpha,"保留透明度");
        });
        if let Arithmetic::Plus{scale,offset}|Arithmetic::Minus{scale,offset}=&mut calc.mode{
            ui.horizontal_wrapped(|ui|{
                ui.label("缩放");ui.add(egui::DragValue::new(scale).range(1.0..=2.0).speed(0.01));
                ui.label("补偿值");ui.add(egui::DragValue::new(offset).range(-255.0..=255.0));
            });
        }
        let mut opacity=calc.opacity as f32/65535.;
        widgets::fraction(ui,"不透明度",&mut opacity);
        calc.opacity=(65535.*opacity).round() as u16;
        let mut gate=calc.gate.is_some();
        if ui.checkbox(&mut gate,"使用蒙版").changed(){
            calc.gate=gate.then(||if d.selection.is_some(){Input::new(Source::Selection,Component::Alpha)}else{Input::default()});
        }
        if let Some(input)=&mut calc.gate{input_ui(ui,"蒙版",input,d,rows,false);}
        ui.separator();
        if code==358{
            ui.horizontal_wrapped(|ui|{
                ui.label("结果");
                for (value,label) in [(Output::Selection,"选区"),(Output::Mask,"图层蒙版"),(Output::Layer,"新图层"),(Output::Channel,"新通道")]{
                    ui.selectable_value(&mut self.output,value,label);
                }
            });
        }else{
            ui.label(match self.output{
                Output::Mask=>"应用到活动图层蒙版",Output::Extra(_)=>"应用到活动通道",_=>"应用到活动图层",
            });
        }
        if matches!(self.output,Output::Layer|Output::Channel){
            ui.horizontal(|ui|{ui.label("名称");ui.text_edit_singleline(&mut self.name);});
        }
    }
    fn process(&self,code:u16,d:&Document,w:Work<'_>)->Result<Answer,String>{
        let pixels=if code==360{mask::merge(d,self.rgb,self.alpha,w)?}else{mask::calculate(d,self.calc,w)?};
        let mut next=d.clone();
        let name=self.name.trim();
        if matches!(self.output,Output::Layer|Output::Channel)&&name.is_empty(){return Err("请填写名称".into());}
        match self.output{
            Output::Current=>{
                if !d.editable(d.active)||d.active_layer().group||d.active_layer().lock_pixels{return Err("当前图层不可编辑".into());}
                next.active_mut().pixels=pixels;
            }
            Output::Layer=>{
                let mut layer=Layer::empty(next.next_id(),name);
                layer.pixels=pixels;next.active=layer.id;next.layers.push(layer);
            }
            output=>{
                let w=w.reserve(pixels.len()*tiles::BYTES)?;
                let mut value=Selection::new(d.dimensions(),0);
                for (key,page) in pixels.iter(){
                    w.check()?;w.reserve(value.bytes()+mask::PAGE_BYTES)?;
                    value.set_page(key,page.rows().flatten().copied().map(|p|Component::Luma.covered(p)).collect())?;
                }
                match output{
                    Output::Selection=>return Ok(Answer::Selection(Some(value))),
                    Output::Mask=>{
                        if !d.editable(d.active){return Err("图层已锁定".into());}
                        w.reserve(value.bytes()*5)?;
                        value.install_mask(next.active_mut());
                    }
                    Output::Channel=>{
                        let tiles=mask::channel_tiles(&value,w.reserve(value.bytes())?)?;
                        mask::add_channel(&mut next,Channel::new(name),tiles)?;
                    }
                    Output::Extra(index)=>{
                        let c=mask::channels(d)?.into_iter().find(|c|c.plane==index).ok_or("没有活动通道")?;
                        mask::set_pixels(&mut next,&c.id,mask::channel_tiles(&value,w.reserve(value.bytes())?)?)?;
                    }
                    _=>unreachable!(),
                }
            }
        }
        Ok(Answer::Document(Box::new(next),None))
    }
}
impl Desk{
    pub(in crate::selection) fn calculate_channels(&mut self,code:u16,c:Calculator){
        if code!=357{self.end_channel_edit();}
        self.select_job(match code{357=>"应用图像",358=>"计算",_=>"合并通道"},move|d,_,w|c.process(code,d,w));
    }
}
