//! Native touch tool palettes for the standard tablet, floating and light
//! workspaces. No project state is copied into a second set of controls.
use super::*;
use super::desktop::strip;
use mousedraw_ink::Symmetry;
use mousedraw_guides::Kind;
use egui::{Area,Id,Order,Pos2};
mod sketch;
mod pad;
#[cfg(test)]
mod tests;

#[derive(Copy,Clone,Debug,PartialEq,Eq,Hash)]
pub(crate) enum Page {Tools,Selection,Actions,View,Draw,Edit,More}

impl Page{
    fn title(self)->&'static str {match self{
        Self::Tools=>"工具箱",Self::Selection=>"选区工具",Self::Actions=>"操作",
        Self::View=>"画布视图",Self::Draw=>"绘制工具",Self::Edit=>"编辑工具",Self::More=>"更多",
    }}
    fn light(self)->bool{matches!(self,Self::Draw|Self::Edit|Self::More)}
    fn split(self)->bool{matches!(self,Self::Actions|Self::Selection)}
}

#[derive(Default)]
pub(crate) struct Trays{
    page:Option<Page>,
    category:usize,
    selection_category:usize,
    editing_favorites:bool,
    pinned:bool,
    submenu:Option<(u16,&'static [u16])>,
    mode:Mode,
    key:u64,
}
impl Trays{
    pub(crate) fn is(&self,page:Page)->bool{self.page==Some(page)}
    pub(crate) fn open(&self)->bool{self.page.is_some()}
    pub(crate) fn blocks_canvas(&self)->bool{self.open() && !self.pinned}
    pub(crate) fn close(&mut self)->bool{
        self.submenu=None;
        self.pinned=false;
        self.editing_favorites=false;
        self.page.take().is_some()
    }
}

#[derive(Clone,Copy)]
enum Action{
    Command(u16),Page(Page),Rule(Kind),Symmetry(Symmetry),Transform,
    Materials,Reference,Versions,Export(&'static str),Layout,Reset,
    Manage,HistoryStrip,Shortcuts,TraySide,ToggleFooter,Creative,System(crate::edits::SystemImage),
    Turn(mousedraw_edits::geometry::Basis),
}

#[derive(Clone,Copy)]
struct Entry{
    title:&'static str,icon:Icon,action:Action,
    children:Option<&'static [u16]>,
}
impl Entry{
    const fn new(title:&'static str,icon:Icon,action:Action)->Self{Self{title,icon,action,children:None}}
    const fn cmd(title:&'static str,icon:Icon,code:u16)->Self{Self::new(title,icon,Action::Command(code))}
    fn tool(d:&Desk,code:u16)->Self{Self::cmd(d.shortcuts.title(code),strip::symbol(code),code)}
    fn enabled(&self,d:&Desk)->bool{
        match self.action{
            Action::Command(c)=>{
                if !d.supports_command(c) || (d.geometry.active() && !matches!(c,26..=28|45|47..=51|55|209..=217|235..=238)){
                    return false;
                }
                let selection=d.editor.doc().selection.is_some()||d.selections.quick_active();
                match c{
                    177|179|196..=203|207|415=>selection,
                    178=>d.shell.last_selection.as_ref().is_some_and(|m|m.size()==d.editor.doc().dimensions()),
                    43|113|129 if d.shell.tray.is(Page::Selection)=>{
                        let layer=d.editor.doc().active_layer();
                        selection && (c!=129 || (!layer.locked && layer.mask.is_none()))
                    }
                    223=>!d.aids.preferences().locked,
                    224=>selection&&!d.aids.preferences().locked,
                    _=>true,
                }
            }
            Action::Turn(_)=>d.command_available(71)&&!d.geometry.active(),
            Action::System(_)=>d.system_image_ready(),
            Action::Rule(_)=>!d.aids.busy()&&!d.geometry.active(),
            _=>true,
        }
    }
    fn active(&self,d:&Desk)->bool{
        match self.action{
            Action::Command(c)=>match c{
                204=>d.selections.quick_active(),
                205=>d.selections.edges_shown(),
                213=>d.view.mirror,
                215=>d.grid,
                216=>d.aids.preferences().snaps.grid,
                217=>d.rulers,
                218=>d.aids.preferences().show,
                219=>d.aids.preferences().locked,
                220=>d.aids.preferences().snaps.enabled,
                221=>d.aids.preferences().smart,
                222=>d.aids.preferences().pixel_grid,
                231..=234=>d.aids.snap_checked(c),
                239=>d.shell.active_layout==Mode::Tablet,
                240=>d.shell.active_layout==Mode::Float,
                241=>d.shell.active_layout==Mode::Sketch,
                242=>d.shell.active_layout==Mode::Desktop,
                315=>d.shell.palette,
                316=>d.panel,
                317=>d.history_open,
                318=>d.ai.visible(),
                322=>d.finger_paint,
                323=>d.shell.options.footer,
                324=>d.controls.pressure_enabled,
                _=>d.tool_id()==c,
            },
            Action::Symmetry(kind)=>d.shell.options.symmetry.base()==kind,
            Action::Transform=>d.geometry.active(),
            Action::HistoryStrip=>d.shell.layer_strip,
            Action::ToggleFooter=>d.shell.options.footer,
            _=>false,
        }
    }
}

fn placement(s:Rect,mode:Mode,page:Page)->(Pos2,f32,f32){
    let light=page.light();
    let margin=if light||page.split()&&s.width()<400.{8.}else{16.};
    let width=(if light{(0.49*s.width()).clamp(302.,376.)}
        else if page.split(){380.}else if page==Page::Tools{434.}else{366.})
        .min((s.width()-2.*margin).max(80.));
    let x=if mode==Mode::Sketch{s.right()-margin-width}
        else if page==Page::View{s.center().x-width/2.}
        else{s.left()+margin};
    let top=s.top()+match mode{
        Mode::Sketch=>56.,
        Mode::Float=>if s.height()<590.{60.}else{68.},
        _=>if s.height()<=680.{59.}else if s.width()<1010.{62.}else{66.},
    };
    let height=(s.bottom()-top-margin).max(60.);
    (pos2(x,top),width,if page.split(){height.min(526.)}else{height})
}

impl Desk{
    pub(crate) fn toggle_tray(&mut self,page:Page){
        let t=&mut self.shell.tray;
        if t.is(page){t.close();}else{
            t.close();
            t.page=Some(page);
            t.mode=self.shell.active_layout;
            t.key=self.projects.current.key;
            if !self.shell.options.pinned{
                self.panel=false;
                self.brush_open=false;
                if !self.dock.color_pinned(){self.shell.palette=false;}
            }
            self.shell.chooser=false;
            self.shell.tool_window=false;
        }
        self.context.request_repaint();
    }
    pub(crate) fn toggle_tablet_transform(&mut self){
        self.run_command(if self.geometry.active(){55}else{45});
    }
    fn tray_run(&mut self,action:Action){
        use Action::*;
        if self.shell.tray.pinned && matches!(action,Command(_)|Turn(_)|System(_)) {
            self.shell.tray.submenu=None;
        } else {
            self.shell.tray.close();
        }
        match action{
            Command(id)=>{self.run_command(id);}
            Page(page)=>self.toggle_tray(page),
            Rule(kind)=>self.sketch_ruler(kind),
            Symmetry(next)=>{
                let value=&mut self.shell.options.symmetry;
                *value=if value.base()==next{mousedraw_ink::Symmetry::None}else{next};
            }
            Transform=>self.toggle_tablet_transform(),
            Materials=>self.materials.open=true,
            Reference=>self.reference_from_file(),
            Versions=>self.file_history(),
            Export(id)=>self.delivery(id),
            System(action)=>self.exchange_image(action),
            Turn(basis)=>{self.turn_image(basis);}
            Layout=>self.shell.chooser=true,
            Manage=>self.projects.manage=true,
            Reset=>self.shell.options.header=None,
            HistoryStrip=>self.shell.layer_strip=!self.shell.layer_strip,
            TraySide=>self.flip_slider_side(),
            ToggleFooter=>self.shell.options.footer=!self.shell.options.footer,
            Shortcuts=>self.shortcuts.search(),
            Creative=>self.creative_toggle(),
        }
        self.context.request_repaint();
    }
    pub(super) fn tablet_tray(&mut self,ctx:&Context){
        let state=&self.shell.tray;
        let Some(page)=state.page else{return;};
        let mode=self.shell.active_layout;
        if self.focus||self.gallery.open||self.creative_active()||self.close||self.shell.settings||self.lan.open
            ||self.shell.chooser||self.projects.current.key!=state.key||state.mode!=mode
            ||self.ai.full()||self.projects.modal()||self.materials.modal()||self.shortcuts.modal(){
            self.shell.tray.close();return;
        }
        let (pos,w,h)=placement(ctx.screen_rect(),mode,page);
        let light=page.light();
        let inner=if page.split(){0}else if light{13}else{14};
        let c=Chrome::from_visuals(&ctx.style().visuals);
        let fill=if ctx.style().visuals.dark_mode&&c.mist.r()<50{
            if page.split(){C::from_rgb(38,38,41)}
            else if light{C::from_rgb(39,40,43)}else{C::from_rgb(43,44,47)}
        }else{c.sheet};
        let response=Area::new(Id::new(("touch-tray",page)))
            .fixed_pos(pos).order(Order::Foreground).movable(false).constrain(false)
            .default_size(vec2(w,h)).fade_in(!self.shell.options.reduced)
            .show(ctx,|ui|{
                ui.set_width(w);
                Frame::new().fill(fill).stroke(Stroke::new(1.,if light{C::TRANSPARENT}else{c.edge}))
                    .corner_radius(if light{11}else{13})
                    .shadow(egui::epaint::Shadow{offset:[0,7],blur:24,spread:0,color:C::from_black_alpha(54)})
                    .inner_margin(Margin::same(inner)).show(ui,|ui|{
                        ui.set_width((w-2.*(inner as f32+1.)).max(28.));
                        if page.split() {
                            ui.set_height((h-2.).max(1.));
                            self.split_pad(ui,page);
                            return;
                        }
                        ui.spacing_mut().item_spacing=vec2(5.,5.);
                        let mut remaining=h-2.*(inner as f32+1.);
                        if !light{
                            let (_,r)=ui.allocate_space(vec2(ui.available_width(),32.));
                            label(ui,r.shrink2(vec2(4.,0.)),page.title(),15.,c.text);
                            let close=cell(r.right()-32.,r.top(),32.,32.);
                            if c.icon(ui,close,"关闭面板",Icon::X,17.,false).clicked(){self.shell.tray.close();}
                            remaining-=37.;
                        }
                        egui::ScrollArea::vertical().id_salt(("tray-body",page,self.shell.tray.category))
                            .max_height(remaining.max(30.)).min_scrolled_height(24.)
                            .auto_shrink([false,true]).show(ui,|ui|{
                                if light{self.sketch_menu(ui,page);}else{self.pad_menu(ui,page);}
                            });
                    });
            });
        let pop=self.pad_submenu(ctx);
        if ctx.input(|i|!i.focused||!self.shell.tray.pinned&&i.pointer.any_pressed()&&
            i.pointer.interact_pos().is_some_and(|p|p.y>=pos.y&&!response.response.rect.contains(p)
                &&!pop.is_some_and(|r|r.contains(p)))){
            self.shell.tray.close();
            ctx.request_repaint();
        }
    }

    fn tray_grid(&mut self,ui:&mut Ui,key:&str,items:&[Entry],columns:usize,light:bool){
        let gap=if light{2.}else{5.};
        let h=if light{(ui.ctx().screen_rect().height()*0.06).clamp(54.,69.)}else{60.};
        let c=color(ui);
        let width=ui.available_width();
        let columns=columns.min(((width+gap)/62.).floor().max(1.) as usize);
        let w=(width-gap*(columns-1)as f32)/columns as f32;
        let rows=items.len().div_ceil(columns);
        if rows==0{return;}
        let (_,grid)=ui.allocate_space(vec2(width,(h+gap)*rows as f32-gap));
        for (i,item) in items.iter().enumerate(){
            let r=cell(grid.left()+(w+gap)*(i%columns)as f32,grid.top()+(h+gap)*(i/columns)as f32,w,h);
            let hit=ui.interact(r,Id::new(("touch-grid",key,i)),Sense::click());
            let active=item.active(self);
            let enabled=item.enabled(self);
            let ink=if !enabled{c.grip}
                else if active&&light&&ui.visuals().dark_mode{C::from_rgb(253,89,107)}
                else if active{c.accent}
                else if light&&!hit.hovered(){c.sub}else{c.text};
            if (hit.hovered()||active)&&enabled{
                ui.painter().rect_filled(r,7.,if active&&!light{c.pink}else{c.hover});
            }
            let icon=cell(r.left(),r.top()+h*0.12,w,25.);
            let code=if let Action::Command(id)=item.action{id}else{0};
            if light && !matches!(code,271|339) {
                glyph(ui,icon,item.icon,20.,ink);
            }else{
                strip::draw_symbol(ui,icon,code,item.icon,if light{23.}else{20.},ink);
            }
            let n=item.title.chars().count()as f32;
            let font=((w-2.)/n.max(1.)).clamp(9.,12.);
            center(ui,cell(r.left(),r.bottom()-21.,w,17.),item.title,font,if light&&active{c.text}else{ink});
            if enabled&&hit.clicked(){self.tray_run(item.action);}
            if n*font>w{hit.on_hover_text(item.title);}
        }
    }
}
