use super::*;
use lucide_icons::Icon;
use std::{collections::BTreeSet,sync::Arc};
mod math;
mod thumbs;
use thumbs::Item;
pub(super) use math::{Calculator,input_ui};

pub(super) struct Panel{
    pub(super) previews:thumbs::Thumbs,multiple:bool,
    pub open:bool,pub rows:Vec<Channel>,pub edit:Option<Channel>,pub bits:u8,pub visible:u8,
    pub shown:BTreeSet<usize>,pub colored:bool,pub(super) previous:Option<Previous>,
    directory:Option<Arc<str>>,error:String,hist:Option<Stats>,pending:Option<Computing>,
    channel:Component,range:[u16;2],anchor:Option<u16>,hist_failed:Option<Input>,
}
impl Default for Panel{
    fn default()->Self{Self{
        previews:Default::default(),multiple:false,open:false,rows:Vec::new(),edit:None,bits:7,visible:7,shown:Default::default(),colored:false,
        previous:None,directory:None,error:String::new(),hist:None,pending:None,channel:Component::Luma,
        range:[0,65535],anchor:None,hist_failed:None,
    }}
}
struct Computing{stamp:jobs::Stamp,input:Input,task:Ticket<mask::Histogram>}
struct Stats{
    stamp:jobs::Stamp,input:Input,hist:mask::Histogram,bars:[u64;256],range:[u16;2],stats:mask::Statistics,
}
impl Panel{
    pub fn editing(&self)->bool{self.edit.is_some()||self.bits!=7}
    pub fn overlay(&self)->bool{self.visible!=7||!self.shown.is_empty()}
    pub(super) fn refresh(&mut self,doc:&Document)->bool{
        let root=doc.metadata.get("mds1.root");
        if root.is_none()&&self.directory.is_none()||root.zip(self.directory.as_ref()).is_some_and(|(a,b)|Arc::ptr_eq(a,b)){return false;}
        self.directory=root.cloned();
        self.error.clear();
        self.rows=mask::channels(doc).unwrap_or_else(|e|{self.error=e;vec![]});
        self.shown.retain(|i|self.rows.iter().any(|c|c.plane==*i));
        if self.visible==0&&self.shown.is_empty(){self.visible=7;}
        if let Some(old)=&mut self.edit&&let Some(c)=self.rows.iter().find(|c|c.id==old.id){
            *old=c.clone();
        }
        true
    }
    fn histogram_input(&self)->Input{
        if let Some(c)=&self.edit{Input::new(Source::Channel(c.plane),Component::Alpha)}
        else{Input::new(Source::Merged,self.channel)}
    }
    fn pick_layer(&self)->Option<&Channel>{
        self.edit.as_ref().filter(|c|c.selection_layer).or_else(||self.rows.iter().rev().find(|c|c.selection_layer))
    }
    pub(super) fn next_name(&self,prefix:&str)->String{
        let mut index=1;
        loop {
            let label=format!("{prefix} {index}");
            if !self.rows.iter().any(|c|c.name==label){return label;}
            index+=1;
        }
    }
    fn toggle(&mut self,choice:Choice,solo:bool){
        if solo{self.visible=0;self.shown.clear();}
        match choice{
            Choice::Rgb(bits)=>{
                if bits==7{self.visible=if self.visible==7{0}else{7};}else{self.visible^=bits;}
            }
            Choice::Extra(c)=>if !self.shown.remove(&c.plane){self.shown.insert(c.plane);},
        }
        if self.visible==0&&self.shown.is_empty(){self.visible=7;}
    }
    fn chart(&mut self,ui:&mut Ui){
        let c=widgets::color(ui);
        ui.horizontal(|ui|{
            ui.strong("直方图");
            if self.edit.is_none(){
                egui::ComboBox::from_id_salt("histogram-channel")
                    .selected_text(math::component_name(self.channel)).width(72.).show_ui(ui,|ui|{
                        for item in [Component::Luma,Component::Red,Component::Green,Component::Blue,Component::Alpha]{
                            ui.selectable_value(&mut self.channel,item,math::component_name(item));
                        }
                    });
            }
            if self.pending.is_some(){ui.spinner();}
            if self.hist_failed.is_some()&&ui.small_button("重试").clicked(){self.hist_failed=None;self.error.clear();}
        });
        let (area,hit)=ui.allocate_exact_size(vec2(ui.available_width(),81.),Sense::click_and_drag());
        ui.painter().rect_filled(area,3.,c.field);
        let Some(hist)=&mut self.hist else{return;};
        let x_at=|index:f32|area.left()+area.width()*index/256.;
        let channel_tint=match hist.input.component{
            Component::Red=>C::from_rgb(238,106,104),Component::Blue=>C::from_rgb(110,161,254),
            Component::Green=>C::from_rgb(83,201,147),_=>c.sub,
        };
        let high=hist.bars.iter().copied().max().unwrap_or(1).max(1) as f32;
        for (i,&count) in hist.bars.iter().enumerate(){
            if count==0{continue;}
            let y=area.bottom()-((count as f32/high).sqrt()*(area.height()-3.)).max(1.);
            ui.painter().rect_filled(Rect::from_min_max(pos2(x_at(i as f32),y),pos2(x_at(i as f32+1.),area.bottom())),0.,channel_tint);
        }
        if crate::widgets::double(&hit){self.range=[0,65535];self.anchor=None;}
        else if let Some(pos)=hit.interact_pointer_pos()&&(hit.dragged()||hit.clicked()){
            let bin=(((pos.x-area.left())/area.width())*256.).floor().clamp(0.,255.) as u16;
            let a=*self.anchor.get_or_insert(bin);
            self.range=[a.min(bin)*256,a.max(bin)*256+255];
        }
        if hit.drag_stopped()||hit.clicked(){self.anchor=None;}
        hit.on_hover_text("拖动查看局部色阶，双击恢复全部范围");
        if self.range!=[0,65535]{
            let left=x_at((self.range[0]/256) as f32);
            let right=x_at((self.range[1]/256+1) as f32);
            ui.painter().rect_filled(Rect::from_min_max(pos2(left,area.top()),pos2(right,area.bottom())),0.,c.accent.gamma_multiply(0.22));
        }
        if hist.range!=self.range{hist.range=self.range;hist.stats=hist.hist.range(self.range[0],self.range[1]);}
        let s=hist.stats;
        ui.small(format!("色阶 {}–{}   ·   {} 像素",self.range[0],self.range[1],s.count));
        ui.small(format!("均值 {:.1}    中值 {}    标准差 {:.1}",s.mean,s.median,s.deviation));
    }
}
enum Choice{Rgb(u8),Extra(Channel)}
enum Action{
    ToggleLayerMask,InspectLayerMask,
    Select(Choice,bool),Show(Choice,bool),Load(Input,Mode),Command(u16),Delete(Channel),Edit(Channel),Duplicate(Channel),Move(String,usize),Spot(Channel)
}
fn component(bits:u8)->Component{
    match bits{1=>Component::Red,2=>Component::Green,4=>Component::Blue,_=>Component::Luma}
}
impl Desk{
    pub(super) fn tick_channels(&mut self){
        self.selections.channels.previews.prune(self.frame_count);
        let panel=&mut self.selections.channels;
        if !panel.open&&!panel.editing()&&!panel.overlay(){
            panel.pending=None;panel.hist=None;return;
        }
        if panel.refresh(self.editor.doc()){
            self.selections.overlay.invalidate();
            if panel.edit.as_ref().is_some_and(|old|!panel.rows.iter().any(|c|c.id==old.id)){
                self.end_channel_edit();return;
            }
        }
        if !panel.open||self.gallery.open{
            panel.pending=None;panel.hist=None;return;
        }
        let input=panel.histogram_input();
        if self.selections.channels.hist.as_ref().is_some_and(|s|s.input==input&&s.stamp.current(self)){return;}
        if self.editor.drawing()||self.paint.busy()||self.selections.busy(){return;}
        if self.selections.channels.pending.as_ref().is_some_and(|s|s.input==input&&s.stamp.current(self)){
            let panel=&mut self.selections.channels;
            let Some(done)=panel.pending.as_mut().and_then(|v|v.task.try_take())else{return;};
            let stamp=panel.pending.take().unwrap().stamp;
            match done{
                Ok(hist)=>{
                    let range=panel.range;let stats=hist.range(range[0],range[1]);
                    panel.hist=Some(Stats{stamp,input,bars:hist.bars(),hist,range,stats});
                    panel.hist_failed=None;
                }
                Err(e)=>{panel.error=e;panel.hist_failed=Some(input);}
            }
            return;
        }
        if self.selections.channels.hist_failed==Some(input){return;}
        let stamp=jobs::Stamp::capture(self);
        let doc=self.editor.doc().clone();
        let panel=&mut self.selections.channels;
        panel.pending=None;panel.hist=None;
        let job=self.resources.queue().and_then(|pool|pool.submit(Priority::Background,24*MIB,move|ctx|{
            mask::histogram(&doc,input,Work::new(ctx,24*MIB))
        }));
        match job{
            Ok(task)=>panel.pending=Some(Computing{stamp,input,task}),
            Err(e)=>{panel.error=e;panel.hist_failed=Some(input);}
        }
    }
    pub(crate) fn channel_status(&self) -> Option<&str> {
        let panel = &self.selections.channels;
        if let Some(channel) = &panel.edit {
            return Some(&channel.name);
        }
        Some(match panel.bits {
            1 => "红",
            2 => "绿",
            3 => "红、绿",
            4 => "蓝",
            5 => "红、蓝",
            6 => "绿、蓝",
            _ if panel.overlay() => "通道预览",
            _ => return None,
        })
    }
    pub(super) fn end_channel_edit(&mut self){
        let c=&mut self.selections.channels;
        if !c.overlay()&&!c.editing(){return;}
        c.edit=None;c.bits=7;c.visible=7;c.shown.clear();c.channel=Component::Luma;
        if let Some(previous)=c.previous.take(){previous.restore(self);}
        self.selections.overlay.invalidate();
    }
    pub(super) fn edit_channel(&mut self,c:&Channel){
        let original=Previous::capture(self);
        self.selection_tool_reset();
        self.input.clear_tools();
        if self.selections.channels.previous.is_none(){
            self.selections.channels.previous=Some(original);
            self.color=if c.display==Display::Spot{[0;3]}else{[255;3]};
            self.background=self.color.map(|v|!v);
            self.shell.transparent=false;
        }
        if self.tool==Tool::Smudge{self.tool=Tool::Brush;}
        let panel=&mut self.selections.channels;
        panel.bits=0;panel.edit=Some(c.clone());panel.visible=if c.selection_layer{7}else{0};
        if !c.selection_layer{panel.shown.clear();}
        panel.shown.insert(c.plane);
        self.selections.overlay.invalidate();
    }
    fn edit_components(&mut self,bits:u8,extend:bool){
        let old=self.selections.channels.bits;
        if self.editor.doc().edit_mask{self.editor.edit_mask(false);}
        self.end_channel_edit();self.selection_tool_reset();self.input.clear_tools();
        let c=&mut self.selections.channels;
        let next=if extend&&bits!=7&&old!=0&&old!=bits{old^bits}else{bits};
        c.bits=next;c.visible=next;c.channel=component(next);
        self.selections.overlay.invalidate();
    }
    pub(super) fn channel_command(&mut self,code:u16){
        let panel=&mut self.selections.channels;
        panel.refresh(self.editor.doc());
        match code{
            171|172=>{
                let prefix=panel.next_name("选区图层");
                self.new_extra(Channel::selection_layer(prefix),code==172,code==172);
            }
            173|174=>{
                let Some(c)=panel.pick_layer().cloned()else{self.message="尚未建立选区图层".into();return;};
                if code==173{self.load_source(Input::new(Source::Channel(c.plane),Component::Alpha),Mode::Replace);}
                else{self.edit_channel(&c);}
            }
            175|361=>self.end_channel_edit(),
            354=>panel.open=!panel.open,
            355|356=>{
                let mut c=Channel::new(panel.next_name(if code==355{"Alpha"}else{"专色"}));
                if code==356{c.display=Display::Spot;c.color=self.color;}
                self.selections.dialog=Some(Dialog::Channel(c));
            }
            357|358|360=>self.open_selection_dialog(code),
            359=>{
                self.select_job("分离为附加通道",|d,_,w|{
                    if mask::channels(d)?.len()>124{return Err("分离通道需要四个空余通道".into());}
                    let mut next=d.clone();
                    for (name,pixels) in ["红","绿","蓝","透明度"].into_iter().zip(mask::split(d,Source::Merged,w)?){
                        mask::add_channel(&mut next,Channel::new(name),pixels)?;
                    }
                    Ok(Answer::Document(Box::new(next),None))
                });
                self.selections.channels.open=true;
            }
            362..=364=>self.edit_components(1<<(code-362),false),
            365..=372=>{
                let Some(c)=panel.rows.get(((code-365)/2) as usize).cloned()else{self.message="尚未建立此附加通道".into();return;};
                if code%2==0{self.load_source(Input::new(Source::Channel(c.plane),Component::Alpha),Mode::Replace);}
                else{self.edit_channel(&c);}
            }
            _=>{}
        }
    }
    pub(super) fn new_extra(&mut self,c:Channel,from:bool,consume:bool){
        self.select_job(if c.selection_layer{"新建选区图层"}else{"新建通道"},move|d,_,w|{
            let mut next=d.clone();
            let pixels=if from{
                let value=d.selection.as_ref().ok_or("请先建立选区")?;
                mask::channel_tiles(value,w)?
            }else if c.display==Display::Spot{
                mask::channel_tiles(&Selection::new(d.dimensions(),65535),w)?
            }else{Tiles::default()};
            let added=mask::add_channel(&mut next,c,pixels)?;
            if consume{next.selection=None;}
            Ok(Answer::Document(Box::new(next),Some(added)))
        });
    }
    fn channel_action(&mut self,action:Action)->Result<(),String>{
        if matches!(&action,Action::InspectLayerMask|Action::ToggleLayerMask)
            && !self.can_edit_layer_mask(){return Ok(());}
        if !self.selection_finish(){return Ok(());}
        match action{
            Action::InspectLayerMask=>{
                self.end_channel_edit();if !self.mask_is_gray(){self.mask_grayscale();}
            }
            Action::ToggleLayerMask=>{
                self.editor.edit("切换图层蒙版",|d|{
                    let id=d.active;
                    if d.active_layer().mask.is_none(){return Err("当前层没有蒙版".into());}
                    if d.active_layer().locked||d.ancestors(id).any(|r|r.locked){return Err("图层已锁定".into());}
                    let l=d.active_mut();l.mask_enabled=!l.mask_enabled;Ok(())
                })?;
            }
            Action::Select(Choice::Rgb(bits),shift)=>self.edit_components(bits,shift),
            Action::Select(Choice::Extra(c),_)=>self.edit_channel(&c),
            Action::Show(choice,solo)=>{
                self.selections.channels.toggle(choice,solo);
                self.selections.overlay.invalidate();
            }
            Action::Load(input,mode)=>self.load_source(input,mode),
            Action::Command(code)=>{self.selection_command(code);}
            Action::Delete(c)=>self.selections.dialog=Some(Dialog::Remove(c)),
            Action::Edit(c)=>self.selections.dialog=Some(Dialog::Channel(c)),
            Action::Duplicate(mut c)=>{
                let pixels=self.editor.doc().planes.get(&c.key()).ok_or("找不到通道")?.clone();
                c.name.push_str(" 副本");
                self.editor.edit("复制通道",|d|mask::add_channel(d,c,pixels).map(|_|()))?;
            }
            Action::Move(id,index)=>self.editor.edit("调整通道顺序",|d|mask::move_channel(d,&id,index))?,
            Action::Spot(c)=>{
                self.end_channel_edit();
                self.select_job("专色转换图层",move|d,_,w|{
                    let channel=Input{source:Source::Channel(c.plane),component:Component::Alpha,invert:true};
                    let coverage=mask::extract(d,channel,false,w)?;
                    let mut next=d.clone();
                    let mut pixels=mask::channel_tiles(&coverage,w.reserve(coverage.bytes())?)?;
                    let [r,g,b]=c.color.map(|v|u16::from(v)*257);
                    let keys:Vec<_>=pixels.iter().map(|(k,_)|k).collect();
                    for key in keys{
                        w.check()?;
                        let [width,height]=d.tile_size(key);
                        for y in 0..height{
                            let row=pixels.row_mut(key[0]*tiles::EDGE,key[1]*tiles::EDGE+y,d.width);
                            for p in &mut row[..width as usize]{if p[3]!=0{*p=[r,g,b,p[3]];}}
                        }
                    }
                    let mut layer=Layer::empty(d.next_id(),c.name);
                    layer.blend=Blend::Multiply;layer.opacity=(65535.*c.opacity).round() as u16;layer.pixels=pixels;
                    next.active=layer.id;next.layers.push(layer);
                    Ok(Answer::Document(Box::new(next),None))
                });
            }
        }
        Ok(())
    }
    pub(super) fn channels_window(&mut self,ctx:&Context){
        if !self.selections.channels.open{return;}
        let screen=ctx.screen_rect();
        let mut open=true;
        let mut action=None;
        let side=if self.android{34.}else{27.};
        let width=(screen.width()-32.).clamp(216.,327.);
        egui::Window::new("通道与直方图").id(egui::Id::new("channels-panel"))
            .open(&mut open).default_pos(pos2(screen.right()-width-30.,108.))
            .default_width(width).min_width(210.).max_width((screen.width()-24.).max(212.))
            .resizable(true).show(ctx,|ui|{
            action=self.channel_list(ui,(screen.height()-391.).clamp(108.,365.),side,true);
        });
        self.selections.channels.open=open;
        if let Some(a)=action&&let Err(e)=self.channel_action(a){self.message=e;}
    }
    pub(crate) fn docked_channels(&mut self,ui:&mut Ui,r:Rect){
        let mut sheet=crate::dock::chrome::section(ui,"channels-docked",r.shrink2(vec2(5.,4.)));
        if self.selections.channels.refresh(self.editor.doc()){self.selections.overlay.invalidate();}
        let action=egui::ScrollArea::vertical().id_salt("channel-tools").auto_shrink([false,false]).show(&mut sheet,|ui|{
            self.channel_list(ui,(r.height()-58.).max(72.),27.,false)
        }).inner;
        if let Some(a)=action&&let Err(e)=self.channel_action(a){self.message=e;}
    }
    fn channel_list(&mut self,ui:&mut Ui,height:f32,side:f32,graph:bool)->Option<Action>{
        let mut action=None;
        let mut thumbs=std::mem::take(&mut self.selections.channels.previews);
        thumbs.update(self);
        let panel=&mut self.selections.channels;
            ui.spacing_mut().item_spacing=vec2(3.,3.);
            if graph{panel.chart(ui);ui.separator();}
            if !panel.error.is_empty(){ui.colored_label(widgets::color(ui).accent,&panel.error);}
            let m=ui.input(|i|i.modifiers);
            let mode=pointer::operation(Mode::Replace,0,true,m.shift,m.alt);
            let c=widgets::color(ui);
            ui.horizontal(|ui|{
                ui.toggle_value(&mut panel.multiple,if self.android{"多选通道"}else{"多选"});
                if widgets::icon(ui,Icon::Palette,"用原色显示单通道",panel.colored,side).clicked(){
                    panel.colored=!panel.colored;
                    self.selections.overlay.invalidate();
                }
            });
            egui::ScrollArea::vertical().id_salt("channels-list").max_height(height)
                .show(ui,|ui|{
                for (i,(bits,name,tint)) in [
                    (7,"RGB",c.sub),(1,"红",C::from_rgb(211,97,99)),
                    (2,"绿",C::from_rgb(88,170,121)),(4,"蓝",C::from_rgb(90,144,212))
                ].into_iter().enumerate(){
                    let active=!self.editor.doc().edit_mask&&if bits==7{panel.bits==7}else{panel.bits!=7&&panel.bits&bits!=0};
                    let visible=panel.visible&bits==bits;
                    let input=Input::new(Source::Merged,component(bits));
                    ui.horizontal(|ui|{
                        if widgets::icon(ui,if visible{Icon::Eye}else{Icon::EyeOff},"显示通道，Alt 单显",visible,side).clicked(){
                            action=Some(Action::Show(Choice::Rgb(bits),m.alt));
                        }
                        let hit=thumbs.button(ui,Item::Bits(bits),side,side+4.,name,&format!("Ctrl+{}",i+2),active,(bits!=7&&panel.colored).then_some(tint),c);
                        if hit.on_hover_text("编辑通道，Ctrl 载入选区，Shift 多选").clicked(){
                            action=Some(if m.command{Action::Load(input,mode)}else{Action::Select(Choice::Rgb(bits),m.shift||panel.multiple)});
                        }
                        if widgets::icon(ui,Icon::CircleDashed,"载入为选区",false,side).clicked(){action=Some(Action::Load(input,mode));}
                    });
                }
                if !panel.rows.is_empty(){ui.separator();}
                for (index,row) in panel.rows.iter().enumerate(){
                    let visible=panel.shown.contains(&row.plane);
                    let active=panel.edit.as_ref().is_some_and(|a|a.id==row.id);
                    let input=Input::new(Source::Channel(row.plane),Component::Alpha);
                    let [r,g,b]=row.color;
                    ui.push_id(&row.id,|ui|ui.horizontal(|ui|{
                        if widgets::icon(ui,if visible{Icon::Eye}else{Icon::EyeOff},"显示通道，Alt 单显",visible,side).clicked(){
                            action=Some(Action::Show(Choice::Extra(row.clone()),m.alt));
                        }
                        let prefix=if row.selection_layer{"选区 · "}else if row.display==Display::Spot{"专色 · "}else{""};
                        let name=format!("{prefix}{}",row.name);
                        let hit=thumbs.button(ui,Item::Extra(row.plane),side,side+39.,&name,"",active,(row.display==Display::Spot).then_some(C::from_rgb(r,g,b)),c);
                        if crate::widgets::double(&hit)&&!m.command{action=Some(Action::Edit(row.clone()));}
                        else if hit.on_hover_text(&name).clicked(){
                            action=Some(if m.command{Action::Load(input,mode)}else{Action::Select(Choice::Extra(row.clone()),false)});
                        }
                        if widgets::icon(ui,Icon::CircleDashed,"载入选区，Shift 添加，Alt 减去",false,side).clicked(){
                            action=Some(Action::Load(input,mode));
                        }
                        ui.menu_button("•••",|ui|{
                            for (caption,op,enabled) in [
                                ("通道选项…",Action::Edit(row.clone()),true),
                                ("复制通道",Action::Duplicate(row.clone()),true),
                                ("反相载入选区",Action::Load(Input{invert:true,..input},mode),true),
                                ("上移",Action::Move(row.id.clone(),index.saturating_sub(1)),index>0),
                                ("下移",Action::Move(row.id.clone(),index+1),index+1<panel.rows.len()),
                                ("专色转为图层",Action::Spot(row.clone()),row.display==Display::Spot),
                                ("删除通道…",Action::Delete(row.clone()),true),
                            ]{
                                if enabled&&ui.button(caption).clicked(){action=Some(op);ui.close_menu();}
                            }
                        });
                    }));
                }
                let doc=self.editor.doc();
                let l=doc.active_layer();
                if l.mask.is_some(){
                    ui.separator();
                    ui.horizontal(|ui|{
                        if widgets::icon(ui,if l.mask_enabled{Icon::Eye}else{Icon::EyeOff},"切换图层蒙版",l.mask_enabled,side).clicked(){action=Some(Action::ToggleLayerMask);}
                        let input=Input::new(Source::Mask(l.id),Component::Alpha);
                        let name=format!("{} · 蒙版",l.name);
                        let hit=thumbs.button(ui,Item::Mask(l.id),side,side+4.,&name,"",doc.edit_mask,None,c);
                        if hit.on_hover_text("单独查看并编辑蒙版，Ctrl 载入选区").clicked(){
                            action=Some(if m.command{Action::Load(input,mode)}else{Action::InspectLayerMask});
                        }
                        if widgets::icon(ui,Icon::CircleDashed,"将蒙版载入选区",false,side).clicked(){action=Some(Action::Load(input,mode));}
                    });
                }
            });
            ui.separator();
            ui.horizontal_wrapped(|ui|{
                for (symbol,hint,id) in [(Icon::Plus,"新建通道",355),(Icon::Layers,"新建选区图层",171),
                    (Icon::Save,"存储选区",207),(Icon::Scan,"载入选区",206),(Icon::Settings2,"计算",358)]{
                    if widgets::icon(ui,symbol,hint,false,side).clicked(){action=Some(Action::Command(id));}
                }
                ui.menu_button("更多",|ui|{
                    if !graph&&ui.button("通道与直方图…").clicked(){action=Some(Action::Command(354));ui.close_menu();}
                    for (label,id) in [("新建专色通道…",356),("分离为附加通道",359),("合并通道…",360),("应用图像…",357)]{
                        if ui.button(label).clicked(){action=Some(Action::Command(id));ui.close_menu();}
                    }
                    if ui.checkbox(&mut panel.colored,"原色显示单通道").changed(){self.selections.overlay.invalidate();}
                });
            });
        thumbs.submit(self);
        self.selections.channels.previews=thumbs;
        action
    }
}
#[cfg(test)]
impl Desk{
    pub(crate) fn channel_example(&mut self,show_color:bool){
        self.editor.edit("通道示例",|d|{
            let mut spot=Channel::new("浅蓝".to_owned());spot.display=Display::Spot;spot.color=[98,147,201];
            let mask=d.active_layer().pixels.clone();
            mask::add_channel(d,spot,mask.clone())?;
            d.active_mut().mask=Some(mask);
            d.active_mut().mask_default=0;d.active_mut().mask_enabled=false;
            Ok(())
        }).unwrap();
        self.selections.channels.colored=show_color;
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn channel_list_can_inspect_the_current_mask_and_return_to_rgb(){
        let mut d=Desk::new(Default::default(),false,None);
        d.channel_example(false);
        let rev=d.editor.revision();
        d.channel_action(Action::InspectLayerMask).unwrap();
        assert!(d.editor.doc().edit_mask&&d.mask_is_gray());
        d.channel_action(Action::Select(Choice::Rgb(7),false)).unwrap();
        assert!(!d.editor.doc().edit_mask&&!d.inspecting_mask());
        assert_eq!(rev,d.editor.revision());
        d.channel_action(Action::ToggleLayerMask).unwrap();
        assert!(d.editor.doc().active_layer().mask_enabled);
        assert!(d.editor.undo());
        assert!(!d.editor.doc().active_layer().mask_enabled);
        d.editor.edit("锁定",|d|{d.active_mut().locked=true;Ok(())}).unwrap();
        assert!(d.channel_action(Action::ToggleLayerMask).is_err());
    }
    #[test]
    fn entering_a_layer_mask_ends_channel_painting_and_restores_the_users_colors(){
        let mut d=Desk::new(Default::default(),false,None);
        d.channel_example(false);
        let c=mask::channels(d.editor.doc()).unwrap().into_iter().next().unwrap();
        let revision=d.editor.revision();
        d.color=[120,33,221];
        let before=(d.color,d.background);
        d.channel_action(Action::Select(Choice::Extra(c),false)).unwrap();
        assert!(d.selections.painting());
        d.mask_grayscale();
        assert!(d.mask_is_gray() && d.editor.doc().edit_mask);
        assert!(!d.selections.special_view());
        assert_eq!((d.color,d.background),before);
        d.channel_action(Action::Select(Choice::Rgb(2),false)).unwrap();
        assert!(d.selections.special_view());
        d.mask_display(true);
        assert!(d.inspecting_mask() && !d.mask_is_gray());
        assert!(!d.selections.special_view());
        assert_eq!(d.editor.revision(),revision);
    }
    #[test]
    fn quick_mask_draft_survives_layer_shortcuts_thumbnail_inspection_and_channel_buttons(){
        let mut d=Desk::new(Default::default(),true,None);
        d.channel_example(false);
        let revision=d.editor.revision();
        assert!(d.selection_command(204));
        let quick=d.selections.quick.as_mut().unwrap();
        quick.mask=Selection::new(d.editor.doc().dimensions(),23213);
        quick.changed=true;
        for code in [130,131]{assert!(!d.run_command(code));}
        d.mask_grayscale();
        d.mask_display(true);
        d.channel_action(Action::InspectLayerMask).unwrap();
        d.channel_action(Action::ToggleLayerMask).unwrap();
        let quick=d.selections.quick.as_ref().unwrap();
        assert!(quick.changed);
        assert_eq!(quick.mask.value(0,0),23213);
        assert_eq!(d.editor.revision(),revision);
        assert!(!d.inspecting_mask() && !d.editor.doc().edit_mask);
        assert!(!d.editor.doc().active_layer().mask_enabled);
        assert!(d.selection_command(204));
        assert_eq!(d.editor.doc().selection.as_ref().unwrap().value(0,0),23213);
    }
    #[test]
    fn dock_previews_do_not_schedule_a_histogram_and_stop_after_close(){
        let mut d=Desk::new(Default::default(),false,None);
        d.size=[1664,940];d.choose_layout(crate::shell::Mode::Desktop);d.panel=true;
        d.channel_example(false);
        d.dock_example("dock-patterns");
        let start=std::time::Instant::now();
        for n in 1..{
            let _=d.run(Duration::from_millis(16*n));
            assert!(d.selections.channels.hist.is_none()&&d.selections.channels.pending.is_none());
            if d.selections.channel_ready().unwrap(){break;}
            assert!(start.elapsed()<Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(4));
        }
        d.dock_example("dock-info");
        for _ in 0..4{let _=d.run(Duration::from_secs_f64(d.now+0.016));}
        assert!(!d.selections.channel_ready().unwrap());
    }
}
