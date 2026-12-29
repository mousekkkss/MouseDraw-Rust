use super::*;
mod curve;
mod markers;
mod shape;
pub(super)use shape::{geometry,show_image};
pub(super)fn combo<T:Copy+PartialEq>(ui:&mut Ui,id:&str,width:f32,value:&mut T,items:&[(T,&str)]){
    let name=items.iter().find(|p|p.0==*value).map_or("自定义",|item|item.1);
    crate::workbench::dropdown(id).selected_text(name).width(width).show_ui(ui,|ui|{
        for &(v,title) in items{ui.selectable_value(value,v,title);}
    });
}
pub(super)fn mode(ui:&mut Ui,mode:&mut Blend,width:f32){
    crate::workbench::dropdown("gradient-blend").selected_text(mode.name()).width(width).height(390.).show_ui(ui,|ui|{
        for &m in Blend::ALL{ui.selectable_value(mode,m,m.name());}
    });
}
pub(super)fn method(ui:&mut Ui,m:&mut Method){
    combo(ui,"method",86.,m,&[(Method::Classic,"经典"),(Method::Perceptual,"感知"),(Method::Smooth,"平滑"),(Method::Linear,"线性光")]);
}
pub(super)fn opacity(ui:&mut Ui,title:&str,v:&mut u16,width:f32){
    let (r,_)=ui.allocate_exact_size(vec2(width.max(118.),30.),Sense::hover());
    let mut value=*v as f32/65535.;
    if widgets::control(ui,r,title,&mut value,(0.,1.),"%",false).changed(){
        *v=(value*65535.).round() as u16;
    }
}
// In a wrapping row available_width is the entire row. Use the remainder
// to right-align controls, leaving one gap before the following widget.
fn dock_end(ui:&mut Ui,width:f32){
    let gap=ui.available_size_before_wrap().x-width-ui.spacing().item_spacing.x;
    if gap>0.{ui.add_space(gap);}
}
fn fraction(ui:&mut Ui,title:&str,f:&mut f64){
    let mut a=*f as f32;
    let (r,_)=ui.allocate_exact_size(vec2(ui.available_width().max(80.),33.),Sense::hover());
    if widgets::control(ui,r,title,&mut a,(0.,1.),"%",false).changed(){*f=a as f64;}
}
fn number(ui:&mut Ui,title:&str,f:&mut f64,range:std::ops::RangeInclusive<f64>)->bool{
    ui.weak(title);
    let mut value=(*f*100.).clamp(*range.start(),*range.end());
    let change=ui.add_sized([51.,27.],egui::DragValue::new(&mut value).range(range).min_decimals(0).max_decimals(1).speed(0.25)).changed();
    if change{*f=value/100.;}
    ui.label("%");change
}
fn noise(ui:&mut Ui,n:&mut fill::Noise){
    ui.horizontal_wrapped(|ui|{
        combo(ui,"channels",85.,&mut n.model,&[(Model::Rgb,"RGB"),(Model::Hsb,"HSB"),(Model::Lab,"Lab"),(Model::Hsl,"HSL")]);
        ui.label("种子");
        ui.add_sized([103.,30.],egui::DragValue::new(&mut n.seed).range(0..=u32::MAX as i64));
        if icon(ui,Icon::Dices,"随机化",false,30.).clicked()||ui.button("随机化").clicked(){
            n.seed=(n.seed as u32).wrapping_mul(1664525).wrapping_add(1013904223)as i64;
        }
    });
    fraction(ui,"粗糙度",&mut n.roughness);
    let titles=match n.model{Model::Rgb=>["红","绿","蓝"],Model::Hsb=>["色相","饱和","亮度"],Model::Hsl=>["色相","饱和","明度"],Model::Lab=>["明度","a","b"]};
    for (i,title)in titles.into_iter().enumerate(){
        ui.push_id(("range",i),|ui|{
            let (r,_)=ui.allocate_exact_size(vec2(ui.available_width(),34.),Sense::hover());
            let w=(r.width()-42.)/2.;
            let mut min=n.min[i]as f32;
            let mut max=n.max[i]as f32;
            label(ui,cell(r.left(),r.top(),39.,34.),title,12.5,widgets::color(ui).text);
            let min_changed=widgets::control(ui,cell(r.left()+38.,r.top()+2.,w,30.),"最小",&mut min,(0.,1.),"%",false).changed();
            let max_changed=widgets::control(ui,cell(r.right()-w,r.top()+2.,w,30.),"最大",&mut max,(0.,1.),"%",false).changed();
            if min_changed{n.min[i]=f64::from(min).min(n.max[i]);}
            if max_changed{n.max[i]=f64::from(max).max(n.min[i]);}
        });
    }
    ui.horizontal_wrapped(|ui|{crate::workbench::check(ui,&mut n.restrict,"限制颜色");crate::workbench::check(ui,&mut n.alpha,"添加透明度");});
}
#[derive(Default)]
pub(super)struct Controls{
    pub current:Node,pub graph:bool,pub selected:Option<usize>,
    marker_drag:bool,graph_drag:bool,pub moving:Option<shape::Movement>,
    pub warning:String,hex:String,hsv:[f32;3],
}
impl Controls{
    pub fn focus(&mut self,n:Node){
        if self.current!=n{self.selected=None;self.current=n;self.hex.clear();}
    }
    fn color(&mut self,ui:&mut Ui,value:&mut [u16;3],depth:bool)->bool{
        let old=*value;let mut bytes=small(old);
        let id=ui.make_persistent_id("stop-hex");
        if !ui.memory(|m|m.has_focus(id)){self.hex=fill::hex(old).to_ascii_uppercase();}
        if ui.color_edit_button_srgb(&mut bytes).changed(){*value=wide(bytes);}
        let field=ui.add(egui::TextEdit::singleline(&mut self.hex).char_limit(7).id(id).margin(egui::Margin::symmetric(7,8)).desired_width(68.));
        if field.changed(){
            let hex=format!("#{}",self.hex.trim().trim_start_matches('#'));
            if let Ok(v)=fill::words(&hex,None){*value=v;}
        }
        if depth{
            ui.menu_button("16 位",|ui|{
                for (word,letter)in value.iter_mut().zip(["R","G","B"]){
                    ui.horizontal(|ui|{ui.label(letter);ui.add(egui::DragValue::new(word).range(0..=65535).speed(32.));});
                }
            });
        }
        old!=*value
    }
    pub fn solid(&mut self,ui:&mut Ui,d:&Desk,spec:&mut Spec,height:f32){
        let Some(Material::Solid{color,rgb16})=&mut spec.fill else{return;};
        let mut v=fill::words(color,*rgb16).unwrap_or_default();
        ui.horizontal_wrapped(|ui|{
            self.color(ui,&mut v,d.editor.doc().depth==Depth::Sixteen);
            if ui.button("前景色").clicked(){v=wide(d.color);}
            if ui.available_size_before_wrap().x>62.&&ui.button("背景色").clicked(){v=wide(d.background);}
        });
        let mut bytes=small(v);
        if crate::dock::colors::fill_field(ui,&mut bytes,&mut self.hsv,height){v=wide(bytes);}
        ui.horizontal(|ui|{
            ui.spacing_mut().item_spacing.x=3.;
            let width=(ui.available_width()-27.)/10.;
            for swatch in [d.color,d.background,[30,32,49],[193,64,77],[217,150,88],[245,219,146],[55,122,126],[77,103,163],[167,131,162],[255;3]]{
                let (r,res)=ui.allocate_exact_size(vec2(width,width),Sense::click());
                ui.painter().rect(r,4.,rgb(wide(swatch)),Stroke::new(1.,widgets::color(ui).edge),StrokeKind::Inside);
                if swatch==small(v){ui.painter().rect_stroke(r.expand(1.2),4.,Stroke::new(1.3,widgets::color(ui).accent),StrokeKind::Outside);}
                if res.clicked(){v=wide(swatch);}
            }
        });
        for (i,title) in ["红","绿","蓝"].into_iter().enumerate(){
            let (r,_)=ui.allocate_exact_size(vec2(ui.available_width(),32.),Sense::hover());
            let mut n=v[i]as f32/257.;
            if widgets::control(ui,r,title,&mut n,(0.,255.),"",false).changed(){v[i]=(n*257.).round() as u16;}
        }
        if fill::words(color,*rgb16)!=Ok(v){*spec=Spec::solid(v);}
    }
    fn toolbar(&mut self,ui:&mut Ui,d:&Desk,r:&mut Ramp){
        ui.horizontal_wrapped(|ui|{
            let node=self.current;let mut track=node.track;
            let mut choices=Vec::new();
            for t in [Track::Color,Track::Alpha]{if t.enabled(r){choices.push((t,t.label()));}}
            combo(ui,"track",94.,&mut track,&choices);
            if track!=node.track{self.focus(track.node(0));}
            let n=track.len(r);
            if icon(ui,Icon::ChevronLeft,"上一个色标",false,28.).clicked(){self.focus(track.node((self.current.i+n-1)%n));}
            ui.label(format!("{} / {n}",self.current.i+1));
            if icon(ui,Icon::ChevronRight,"下一个色标",false,28.).clicked(){self.focus(track.node((self.current.i+1)%n));}
            dock_end(ui,117.);
            let x=self.current.at(r);
            let next=self.current.next(r).unwrap_or(if x>=1.{0.}else{1.});
            let new=icon(ui,Icon::Plus,"添加色标",false,31.).clicked();
            let duplicate=icon(ui,Icon::Copy,"复制色标",false,31.).clicked();
            if new||duplicate{
                let at=if duplicate{(x+if x>0.94{-0.05}else{0.05}).clamp(0.,1.)}else{(x+next)*0.5};
                match track.insert(r,at,duplicate.then_some(self.current.i),d){
                    Ok(i)=>self.focus(i),Err(e)=>self.warning=e,
                }
            }
            let allow=self.current.mid||n>1;
            ui.add_enabled_ui(allow,|ui|{
                if icon(ui,Icon::Trash2,"删除色标或还原中点",false,31.).clicked(){self.remove(r);}
            });
        });
    }
    fn remove(&mut self,r:&mut Ramp){
        self.current.remove(r);self.selected=None;
    }
    fn fields(&mut self,ui:&mut Ui,d:&Desk,r:&mut Ramp){
        let node=self.current;
        ui.horizontal_wrapped(|ui|{
            if node.track==Track::Color{
                let ink=&mut r.colors[node.i];
                let mut v=match ink.link{Some(Link::Fg)=>wide(d.color),Some(Link::Bg)=>wide(d.background),_=>ink.value()};
                if self.color(ui,&mut v,d.editor.doc().depth==Depth::Sixteen){ink.set(v);}
                let old=ink.link;
                combo(ui,"link",85.,&mut ink.link,&[(None,"自定色"),(Some(Link::Fg),"前景色"),(Some(Link::Bg),"背景色")]);
                if ink.link.is_none()&&old.is_some(){ink.set(v);}
            }else{
                let mut a=(r.opacity[node.i].opacity*65535.).round()as u16;
                let original=a;
                opacity(ui,"不透明度",&mut a,(ui.available_size_before_wrap().x-220.).clamp(171.,287.));
                if original!=a{r.opacity[node.i].opacity=a as f64/65535.;}
            }
            if ui.available_size_before_wrap().x>215.{dock_end(ui,211.);}
            ui.allocate_ui_with_layout(vec2(207.,30.),Layout::left_to_right(Align::Center),|ui|{
            ui.spacing_mut().item_spacing.x=4.;
            let mut x=node.stop(r).at;
            if number(ui,"位置",&mut x,0.0..=100.0){self.current.mid=false;self.current.move_to(r,x);}
            ui.add_enabled_ui(self.current.next(r).is_some(),|ui|{
                number(ui,"中点",&mut self.current.stop_mut(r).mid,1.0..=99.0);
            });
            });
        });
    }
    pub fn stops(&mut self,ui:&mut Ui,d:&Desk,r:&mut Ramp,strips:&mut strips::Cache,compact:bool){
        self.current.valid(r);
        self.markers(ui,d,r,strips,compact);
        ui.horizontal_wrapped(|ui|{
            combo(ui,"fill-style",86.,&mut r.style,&[(Type::Solid,"实底"),(Type::Noise,"噪声")]);
            if r.style==Type::Solid{method(ui,&mut r.method);}
            crate::workbench::check(ui,&mut r.transparency,"透明区域");
            if r.style==Type::Solid{
                dock_end(ui,30.);
                if icon(ui,Icon::ArrowLeftRight,"反转色标和曲线",false,30.).clicked(){
                    let end=self.current.track.len(r)-1;
                    self.current.i=end-self.current.i-usize::from(self.current.mid);
                    self.selected=None;stops::invert(r);
                }
            }
        });
        self.current.valid(r);
        if r.style==Type::Solid{
            // Constrain the rail to this column even after a wrapped toolbar.
            let width=ui.available_width().min(ui.clip_rect().width());
            ui.add_enabled_ui(r.method!=Method::Smooth,|ui|{ui.set_width(width);fraction(ui,"平滑度",&mut r.smoothness);});
        }else{noise(ui,&mut r.noise);}
        if !self.current.track.enabled(r){return;}
        ui.separator();
        self.toolbar(ui,d,r);
        self.fields(ui,d,r);
        let can_curve=self.current.next(r).is_some();
        ui.horizontal_wrapped(|ui|{
            ui.add_enabled_ui(can_curve,|ui|{crate::workbench::check(ui,&mut self.graph,"编辑混合率曲线");});
            if can_curve{
                let count=self.current.stop(r).curve.len();
                if count>0{ui.weak(format!("已应用 · {count} 个节点"));}
            }
            if ui.available_size_before_wrap().x>111.{
                dock_end(ui,91.);ui.weak("拖离色条可删除");
            }
        });
        if self.graph&&can_curve{self.curve(ui,self.current.stop_mut(r));}
    }
}
