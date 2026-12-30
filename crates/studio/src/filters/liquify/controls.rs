use super::*;
use egui::Key;

pub(super) fn choice<T:Copy+PartialEq>(ui:&mut Ui,title:&str,v:&mut T,items:&[(T,&str)])->bool{
    let mut changed=false;
    let text=items.iter().find(|(k,_)|k==v).map_or(title,|(_,s)|*s);
    egui::ComboBox::from_id_salt(title).selected_text(text).width((text.chars().count()as f32*15.+35.).max(75.)).show_ui(ui,|ui|{
        for &(id,name) in items{changed|=ui.selectable_value(v,id,name).changed();}
    }).response.on_hover_text(title);
    changed
}
fn slider(ui:&mut Ui,name:&str,value:&mut f32){
    let mut percent=*value*100.;
    if ui.add(egui::Slider::new(&mut percent,0.0..=100.).text(name).suffix("%").max_decimals(0)).changed(){*value=percent*0.01;}
}
fn color(ui:&mut Ui,name:&str,value:&mut[u8;3]){
    ui.horizontal_wrapped(|ui|{
        ui.label(name);
        for rgb in [[241,65,89],[56,198,151],[50,146,238],[240,184,50],[255;3],[20,21,27]]{
            let (r,response)=ui.allocate_exact_size(vec2(17.,18.),Sense::click());
            ui.painter().circle_filled(r.center(),6.5,C::from_rgb(rgb[0],rgb[1],rgb[2]));
            if rgb==*value{ui.painter().circle_stroke(r.center(),8.,Stroke::new(1.,ui.visuals().text_color()));}
            if response.clicked(){*value=rgb}
        }
        ui.color_edit_button_srgb(value);
    });
}
const TOOLS:[(Tool,Icon,&str);13]=[
    (Tool::Warp,Icon::ArrowUpRight,"W"),(Tool::Rebuild,Icon::History,"R"),(Tool::Smooth,Icon::Waves,"E"),
    (Tool::Cw,Icon::RotateCw,"C"),(Tool::Ccw,Icon::RotateCcw,"Shift+C"),(Tool::Pucker,Icon::Minimize2,"S"),
    (Tool::Bloat,Icon::Maximize2,"B"),(Tool::Left,Icon::ArrowLeft,"O"),(Tool::Right,Icon::ArrowRight,"Shift+O"),
    (Tool::Freeze,Icon::Snowflake,"F"),(Tool::Thaw,Icon::Eraser,"D"),(Tool::Hand,Icon::Hand,"H"),(Tool::Zoom,Icon::ZoomIn,"Z"),
];
impl Panel{
    pub(super) fn select(&mut self,tool:Tool){
        if self.capture.is_some(){return}
        self.tool=tool;
        if tool.mask()&&!self.guide.freeze{self.guide.freeze=true;self.dirty=true;}
    }
    pub(super) fn tool_bar(&mut self,ui:&mut Ui,horizontal:bool,side:f32){
        let mut buttons=|ui:&mut Ui|{
            ui.spacing_mut().item_spacing=vec2(2.,2.);
            for (tool,symbol,key) in TOOLS{
                let label=format!("{}  ({key})",tool.name());
                if icon(ui,symbol,&label,tool==self.tool,side).clicked(){self.select(tool);}
            }
        };
        if horizontal{ScrollArea::horizontal().id_salt("mesh-rail").show(ui,|ui|ui.horizontal_centered(buttons));}
        else{ScrollArea::vertical().id_salt("mesh-rail").show(ui,|ui|buttons(ui));}
    }
    pub(super) fn key_bindings(&mut self,ui:&Ui,model:&mut Liquify,d:&Desk){
        if self.capture.is_some()||ui.ctx().wants_keyboard_input(){return}
        let (mods,pressed)=ui.input(|i|(i.modifiers,i.keys_down.clone()));
        if mods.ctrl||mods.command{
            if ui.input(|i|i.key_pressed(Key::Z)){self.undo(model,mods.shift);}
            if ui.input(|i|i.key_pressed(Key::Y)){self.undo(model,true);}
            return
        }
        for (key,tool)in [(Key::W,Tool::Warp),(Key::R,Tool::Rebuild),(Key::E,Tool::Smooth),(Key::C,if mods.shift{Tool::Ccw}else{Tool::Cw}),
            (Key::S,Tool::Pucker),(Key::B,Tool::Bloat),(Key::O,if mods.shift{Tool::Right}else{Tool::Left}),(Key::F,Tool::Freeze),
            (Key::D,Tool::Thaw),(Key::H,Tool::Hand),(Key::Z,Tool::Zoom)]{
            if pressed.contains(&key){self.select(tool);}
        }
        if ui.input(|i|i.key_pressed(Key::OpenBracket)){self.brush.size=(self.brush.size/1.15).max(1.);}
        if ui.input(|i|i.key_pressed(Key::CloseBracket)){
            self.brush.size=(self.brush.size*1.15).min(Self::maximum(d));
        }
    }
    pub(super) fn top_bar(&mut self,ui:&mut Ui,model:&mut Liquify,display:&mut proof::Display,d:&mut Desk){
        ScrollArea::horizontal().id_salt("warp-top").auto_shrink([false,false]).show(ui,|ui|ui.horizontal_centered(|ui|{
            ui.strong(self.tool.name());ui.separator();
            let idle=!self.busy()&&self.capture.is_none();
            for redo in [false,true]{
                ui.add_enabled_ui(idle&&self.history.can(redo),|ui|{
                    if icon(ui,if redo{Icon::Redo2}else{Icon::Undo2},if redo{"重做液化"}else{"撤销液化"},false,28.).clicked(){
                        self.undo(model,redo);
                    }
                });
            }
            if icon(ui,Icon::Maximize,"适合屏幕",false,28.).clicked(){display.fit();}
            let mut percent=display.zoom.max(0.05)*100.;
            if ui.add(egui::DragValue::new(&mut percent).suffix("%").range(5.0..=3200.)).changed(){display.zoom=percent*0.01;}
            ui.separator();
            ui.add_enabled_ui(idle,|ui|{
                if ui.button("载入网格").clicked(){self.file(d,model,false);}
                if ui.button("存储网格").clicked(){self.file(d,model,true);}
                if let Some(last)=self.last.as_ref()&&let Some(g)=last.grid()&&ui.button("上次网格").clicked(){
                    self.queue.execute(Operation::Load(g.clone()));
                    model.edge=last.edge;model.quality=last.quality;self.dirty=true;
                }
            });
        }));
    }
    pub(super) fn maximum(d:&Desk)->f32{
        let [w,h]=d.editor.doc().dimensions();
        (w.max(h)as f32*0.7).round().clamp(1200.,4096.)
    }
    fn brush_controls(&mut self,ui:&mut Ui,d:&Desk){
        let b=&mut self.brush;
        ui.weak(match self.tool{
            Tool::Warp=>"沿笔划推动像素，按住 Alt 反向推动。",
            Tool::Rebuild=>"停留在局部，逐渐恢复原有形状。",
            Tool::Smooth=>"柔化笔触之间不连续的变形。",
            Tool::Cw|Tool::Ccw=>"点按并停留或拖动，按住 Alt 反向旋转。",
            Tool::Pucker|Tool::Bloat=>"点按并停留，按住 Alt 切换收缩和膨胀。",
            Tool::Left|Tool::Right=>"沿笔迹侧向推动，按住 Alt 临时反向。",
            Tool::Freeze|Tool::Thaw=>"涂抹保护范围，按住 Alt 切换冻结和解冻。",
            Tool::Hand=>"拖动画面，双击适合屏幕。空格可临时平移。",
            Tool::Zoom=>"点击放大，按住 Alt 点击缩小。",
        });
        ui.add(egui::Slider::new(&mut b.size,1.0..=Self::maximum(d)).text("大小").suffix(" px").logarithmic(true));
        slider(ui,"密度",&mut b.density);slider(ui,"压力",&mut b.strength);slider(ui,"速率",&mut b.rate);
        ui.horizontal_wrapped(|ui|{ui.checkbox(&mut b.pressure,"压感力度");ui.checkbox(&mut b.pressure_size,"压感大小");});
        ui.horizontal_wrapped(|ui|{ui.checkbox(&mut b.pin,"固定边缘");ui.checkbox(&mut self.pen,"仅用笔绘制");});
        ui.horizontal_wrapped(|ui|{ui.checkbox(&mut b.mirror[0],"左右对称");ui.checkbox(&mut b.mirror[1],"上下对称");});
        ui.separator();
        ui.add(egui::Slider::new(&mut self.rebuild,0.0..=100.).text("重建量").suffix("%"));
        ui.add(egui::Slider::new(&mut self.relax,0.0..=100.).text("平滑量").suffix("%"));
        let scope=self.restriction();
        ui.horizontal_wrapped(|ui|{
            if ui.button("重建").clicked(){self.queue.execute(Operation::Rebuild(self.rebuild*0.01,scope.clone()));}
            if ui.button("平滑").clicked(){self.queue.execute(Operation::Smooth(self.relax*0.01,scope));}
            if ui.button("全部还原").clicked(){self.queue.execute(Operation::Clear);}
        });
    }
    fn mask_controls(&mut self,ui:&mut Ui,d:&Desk,step:&Step){
        ui.horizontal_wrapped(|ui|{
            for (label,op)in [("全部冻结",MaskOp::All),("全部解冻",MaskOp::Clear),("反相",MaskOp::Invert)]{
                if ui.button(label).clicked(){self.queue.execute(Operation::Mask(op,None));self.guide.freeze=true;}
            }
        });
        let doc=d.editor.doc();let layer=doc.active_layer();
        let mut list=vec![(Input::Alpha,"图层透明度")];
        if doc.selection.is_some(){list.push((Input::Selection,"当前选区"))}
        if layer.mask.is_some(){list.push((Input::Layer,"图层蒙版"))}
        if step.mask.is_some(){list.push((Input::Filter,"滤镜蒙版"))}
        ui.horizontal_wrapped(|ui|{
            choice(ui,"冻结来源",&mut self.mask_source,&list);
            choice(ui,"合并",&mut self.combine,&[(MaskOp::Replace,"替换"),(MaskOp::Add,"添加"),(MaskOp::Subtract,"减去"),(MaskOp::Intersect,"相交")]);
        });
        if ui.button("载入冻结蒙版").clicked(){
            let from=match self.mask_source{
                Input::Selection=>doc.selection.clone().map(Mask::Coverage),
                Input::Layer=>layer.mask.clone().map(|p|Mask::Plane(p,layer.mask_default)),
                Input::Filter=>step.mask.clone(),
                Input::Alpha=>Some(Mask::Plane(layer.pixels.clone(),0)),
            };
            if let Some(m)=from{
                self.queue.execute(Operation::Mask(self.combine,Some(m)));self.guide.freeze=true;
            }
        }
        ui.separator();
        ui.checkbox(&mut self.guide.freeze,"显示冻结区域");
        color(ui,"颜色",&mut self.guide.tint);slider(ui,"不透明度",&mut self.guide.strength);
    }
    fn view_controls(&mut self,ui:&mut Ui,d:&Desk,model:&mut Liquify){
        ui.horizontal_wrapped(|ui|{
            self.dirty|=choice(ui,"插值精度",&mut model.quality,&[(lq::Quality::Cubic,"双三次"),(lq::Quality::Linear,"双线性")]);
            self.dirty|=choice(ui,"边缘处理",&mut model.edge,&[(Edge::Transparent,"透明边缘"),(Edge::Clamp,"延伸边缘")]);
        });
        let g=&mut self.guide;
        ui.checkbox(&mut g.grid,"显示网格");
        ui.add(egui::Slider::new(&mut g.grid_step,4..=512).text("间隔").suffix(" px"));
        color(ui,"网格",&mut g.line);ui.separator();
        ui.checkbox(&mut g.backdrop,"显示参考图层");
        let mut list=vec![(None,"当前合成画面")];
        for layer in &d.editor.doc().layers{
            if !layer.group&&!effect::adjustment(layer){list.push((Some(layer.id),layer.name.as_str()));}
        }
        ui.horizontal_wrapped(|ui|{
            choice(ui,"参考图层",&mut g.reference,&list);
            choice(ui,"位置",&mut g.above,&[(false,"下方"),(true,"上方")]);
        });
        slider(ui,"不透明度",&mut g.opacity);
    }
    pub(super) fn panel(&mut self,ui:&mut Ui,d:&Desk,model:&mut Liquify,step:&mut Step){
        let old=self.guide.clone();
        ui.horizontal_wrapped(|ui|{
            ui.selectable_value(&mut self.tab,Tab::Brush,"画笔");
            ui.selectable_value(&mut self.tab,Tab::Mask,"蒙版");
            ui.selectable_value(&mut self.tab,Tab::View,"视图");
        });
        ui.separator();
        ui.spacing_mut().slider_width=(ui.available_width()-111.).clamp(35.,222.);
        let idle=self.capture.is_none()&&!self.queue.busy()&&!self.transfer.busy();
        ui.add_enabled_ui(idle,|ui|{
            ScrollArea::vertical().id_salt(("mesh-panel",self.tab as u8)).show(ui,|ui|{
                if self.scope.is_some()&&ui.checkbox(&mut self.limit,"限制到选区或滤镜蒙版").changed(){
                    step.mask_enabled=self.limit;self.dirty=true;
                }
                match self.tab{
                    Tab::Brush=>self.brush_controls(ui,d),
                    Tab::Mask=>self.mask_controls(ui,d,step),
                    Tab::View=>self.view_controls(ui,d,model),
                }
                ui.separator();self.dirty|=browser::combo(ui,step);
            });
        });
        self.dirty|=old!=self.guide;
    }
}
