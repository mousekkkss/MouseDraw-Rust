use super::*;
use crate::retouch::ui::{range,number};
use crate::retouch::healing::{switch,pick,settings};

impl Desk{
    pub(in crate::retouch) fn patch_options(&mut self,ui:&mut Ui){
        let mut next=None;let mut open=false;let mut apply=false;
        let touch=self.android||self.shell.active_layout!=crate::shell::Mode::Desktop;
        ui.scope(|ui|{
            if touch{ui.spacing_mut().interact_size.y=38.;}
            next=switch(ui,281);
            let p=&mut self.retouch.patch;
            pick(ui,"修补方式",&mut p.style,&[(Style::Normal,"正常"),(Style::Content,"内容识别"),(Style::Pattern,"使用图案"),(Style::Move,"内容识别移动"),(Style::Extend,"内容识别扩展")]);
            pick(ui,"修补方式与选区",&mut p.mode,&[(None,"移动修补"),(Some(Mode::Replace),"新建选区"),(Some(Mode::Add),"添加到选区"),(Some(Mode::Subtract),"从选区减去"),(Some(Mode::Intersect),"与选区交叉")]);
            let h=&mut self.retouch.healing;
            match p.style{
                Style::Pattern=>{
                    open=icon(ui,Icon::Image,"选择修补图案",false,if touch{38.}else{26.}).clicked();
                    apply=ui.add_enabled(self.editor.doc().selection.is_some()&&!p.editing(),egui::Button::new("应用图案")).clicked();
                }
                Style::Move|Style::Extend=>{
                    let mut confirm=!p.immediate;
                    if ui.checkbox(&mut confirm,"释放后变换").changed(){p.immediate=!confirm;}
                }
                _=>{
                    ui.selectable_value(&mut p.destination,false,"源");ui.selectable_value(&mut p.destination,true,"目标");
                    if p.style==Style::Normal{ui.checkbox(&mut p.transparent,"透明修补");}
                }
            }
            settings(ui,h,p.style!=Style::Content,p.style==Style::Pattern);
            range(ui,&mut h.settings.range);
            number(ui,"不透明度",p.opacity.get_or_insert(100.),1.,100.,"%");
            if ui.button("内容识别填充").clicked(){next=Some(44);}
        });
        if open{self.pick_pattern();}
        if apply{
            let mut patch=std::mem::take(&mut self.retouch.patch);
            if let Err(e)=patch.submit(self,Placement::new(Stamp::new(self),[0.;2],[0.;2])){self.message=e;}
            self.retouch.patch=patch;
        }
        if let Some(code)=next{self.retouch_command(code);}
    }
    pub(in crate::retouch) fn patch_overlay(&self,ui:&Ui){
        let p=&self.retouch.patch;let view=self.view;
        let painter=ui.painter().with_clip_rect(view.rect);
        let transform=if let Some(place)=&p.place{place.transform()}else if let Some(c)=&p.capture{
            if c.mode.is_some(){
                let points:Vec<_>=c.points.iter().map(|&v|view.screen(pos2(v[0],v[1]))).collect();
                if points.len()>2{
                    painter.add(egui::Shape::closed_line(points.clone(),Stroke::new(2.5,C::from_black_alpha(187))));
                    painter.add(egui::Shape::closed_line(points,Stroke::new(1.,C::WHITE)));
                }
                return
            }
            let last=c.points.last().unwrap();
            Transform{offset:[0,1].map(|k|(last[k]-c.points[0][k]).round()),..Default::default()}
        }else{return};
        let Some(([l,t,r,b],texture))=&p.image else{return};
        let coords=[[*l,*t],[*r,*t],[*r,*b],[*l,*b]].map(|pt|{
            let q=transform.map(pt.map(|n|n as f32));view.screen(pos2(q[0],q[1]))
        });
        if p.destination||p.style.motion(){
            let mut mesh=egui::Mesh::with_texture(texture.id());
            for (pos,uv)in coords.into_iter().zip([pos2(0.,0.),pos2(1.,0.),pos2(1.,1.),pos2(0.,1.)]){
                mesh.vertices.push(egui::epaint::Vertex{pos,uv,color:C::from_white_alpha(207)});
            }
            mesh.indices.extend_from_slice(&[0,1,2,0,2,3]);
            painter.add(egui::Shape::mesh(mesh));
        }
        painter.add(egui::Shape::closed_line(coords.to_vec(),Stroke::new(3.,C::from_black_alpha(146))));
        painter.add(egui::Shape::closed_line(coords.to_vec(),Stroke::new(1.,C::WHITE)));
        let text=format!("X  {:.0}    Y  {:.0}",transform.offset[0],transform.offset[1]);
        let center=coords[0]+vec2(0.,-18.);
        painter.rect_filled(Rect::from_min_size(center-vec2(3.,2.),vec2(164.,20.)),3.,C::from_black_alpha(161));
        painter.text(center,egui::Align2::LEFT_TOP,text,egui::FontId::proportional(13.),C::WHITE);
    }
    pub(in crate::retouch) fn patch_window(&mut self,ctx:&Context){
        if self.retouch.patch.place.is_none(){return}
        let mut state=std::mem::take(&mut self.retouch.patch);
        let Some(mut place)=state.place.take()else{self.retouch.patch=state;return};
        let mut cancel=false;let mut apply=false;
        egui::Window::new(state.style.title()).id("retouch-place".into()).resizable(false).collapsible(false)
            .default_pos(pos2((ctx.screen_rect().right()-312.).max(12.),78.)).show(ctx,|ui|{
                ui.set_width((ctx.screen_rect().width()-51.).clamp(192.,281.));
                egui::ScrollArea::vertical().max_height((ctx.screen_rect().height()-150.).max(91.)).show(ui,|ui|{
                    ui.horizontal_wrapped(|ui|{
                        number(ui,"X",&mut place.offset[0],-65536.,65536.," px");
                        number(ui,"Y",&mut place.offset[1],-65536.,65536.," px");
                    });
                    ui.horizontal_wrapped(|ui|{
                        for i in 0..2{
                            let before=place.scale[i];
                            number(ui,if i==0{"宽"}else{"高"},&mut place.scale[i],1.,1600.,"%");
                            if place.linked&&place.scale[i]!=before{place.scale[1-i]=(place.scale[1-i]*place.scale[i]/before).clamp(1.,1600.);}
                        }
                    });
                    ui.checkbox(&mut place.linked,"锁定比例");
                    ui.horizontal(|ui|number(ui,"旋转",&mut place.angle,-180.,180.,"°"));
                    ui.horizontal_wrapped(|ui|{
                        ui.checkbox(&mut place.flip[0],"水平翻转");ui.checkbox(&mut place.flip[1],"垂直翻转");
                    });
                });
                ui.separator();
                ui.horizontal(|ui|{
                    if ui.button("复位").clicked(){place.scale=[100.;2];place.angle=0.;place.flip=[false;2];}
                    cancel=ui.button("取消").clicked();apply=ui.button("确定").clicked();
                });
            });
        if cancel{state.clear_image();}
        else if apply{
            if let Err(e)=state.submit(self,place){state.clear_image();self.message=e;}
        }else{state.place=Some(place)}
        self.retouch.patch=state;
    }
}
