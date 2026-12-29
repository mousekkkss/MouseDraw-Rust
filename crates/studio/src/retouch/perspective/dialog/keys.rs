use super::*;
fn translate_range(a:Point,b:Point,delta:Point)->Point{
    let shift=|x:f64,y:f64,d:f64|d.clamp(-x.min(y),1.-x.max(y));
    Point::new(shift(a.x,b.x,delta.x),shift(a.y,b.y,delta.y))
}
impl Panel{
    fn nudge(&mut self,d:&Desk,delta:Point)->Result<(),String>{
        let mut edit=self.history.edit.clone();
        let mut face=edit.editable()?.clone();
        let map=face.transform()?;
        let shift=|v:Point|->Option<Point>{map.inverse(map.map(v)?+delta)};
        match self.tool{
            Tool::Edit=>{
                face.link=None;face.points=face.points.map(|q|q+delta);
                edit.scene.book.update(face,self.size)?;
            }
            Tool::Paste=>{
                let i=edit.selected.ok_or("请选择贴图")?;
                let t=edit.scene.paste_mut(i).ok_or("请选择贴图")?;
                t.center=shift(t.center).ok_or("贴图位置已超出透视范围")?;
            }
            Tool::Measure=>{
                let i=edit.gauge.ok_or("请选择测量线")?;
                let g=Arc::make_mut(&mut face.gauges).get_mut(i).ok_or("找不到测量线")?;
                let mid=(g.a+g.b)*0.5;
                let offset=translate_range(g.a,g.b,shift(mid).ok_or("测量线位置无效")?-mid);
                g.a=g.a+offset;g.b=g.b+offset;
                edit.scene.book.update(face,self.size)?;
            }
            Tool::Select=>{
                let a=edit.show_area().ok_or("请先使用平面选框")?;
                let offset=translate_range(a.min,a.max,shift(a.min).ok_or("选框位置无效")?-a.min);
                edit.area=Some((face.id,Area::new(a.min+offset,a.max+offset)?));
            }
            _=>return Ok(())
        }
        self.change(edit,Some(4+self.tool as u8),d);Ok(())
    }
    pub(super) fn keys(&mut self,d:&Desk,ctx:&Context)->Result<bool,String>{
        if self.blocked()||ctx.wants_keyboard_input()||ctx.memory(|m|m.any_popup_open()){return Ok(false)}
        let press=|k|ctx.input(|i|i.key_pressed(k));
        let m=ctx.input(|i|i.modifiers);
        if press(Key::Enter){return Ok(true)}
        if m.command||m.ctrl{
            if press(Key::Z){self.step(d,m.shift)}
            else if press(Key::Y){self.step(d,true)}
            else if press(Key::H){self.hidden=!self.hidden}
            else if press(Key::D){self.edit(d,|v|{v.area=None;Ok(())});}
            else if press(Key::C)||ctx.input(|i|i.events.iter().any(|e|matches!(e,egui::Event::Copy))){self.copy(d)?;}
            else if press(Key::V)||ctx.input(|i|i.events.iter().any(|e|matches!(e,egui::Event::Paste(_)))){
                self.acquire(d,if self.copied.is_some(){SourceChoice::Copied}else{SourceChoice::Clipboard},false)?;
            }
            else if press(Key::T)&&m.alt{self.float_area(d)?;}
            else if press(Key::T)&&m.shift{self.duplicate_paste(d);}
            else if press(Key::Num0){self.fit_view();}
            else if press(Key::Plus)||press(Key::Equals){self.zoom=(self.zoom*1.25).min(32.);}
            else if press(Key::Minus){self.zoom=(self.zoom/1.25).max(0.15);}
            return Ok(false)
        }
        if m.alt{return Ok(false)}
        if press(Key::Delete)||press(Key::Backspace){self.delete(d);return Ok(false)}
        if self.tool.ink()&&(press(Key::OpenBracket)||press(Key::CloseBracket)){
            let s=if press(Key::CloseBracket){1.}else{-1.};
            let b=&mut self.pen;
            if m.shift{b.hardness=(b.hardness+5.*s).clamp(0.,100.)}
            else{b.size=(b.size+s*if b.size>50.{10.}else if b.size>20.{5.}else{1.}).clamp(0.2,1600.)}
        }
        let x=press(Key::ArrowRight)as i32-press(Key::ArrowLeft)as i32;
        let y=press(Key::ArrowDown)as i32-press(Key::ArrowUp)as i32;
        if x!=0||y!=0{self.nudge(d,Point::new(x as f64,y as f64)*if m.shift{10.}else{1.})?;}
        for (key,tool,_,_)in tools(){if press(key){self.select(tool)}}
        Ok(false)
    }
}
