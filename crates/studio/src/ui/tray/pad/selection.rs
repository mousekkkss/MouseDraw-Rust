//! Touch command cards and the selection submenus share one live command
//! dispatcher. A parent button opens the menu without executing its first child.
use super::*;

impl Entry {
    fn branch(name:&'static str,icon:Icon,codes:&'static [u16])->Self {
        Self { children:Some(codes), ..Self::cmd(name,icon,codes[0]) }
    }
}

impl Desk {
    pub(super) fn pad_selection_actions(&mut self, ui:&mut Ui) {
        self.tray_list(ui,176..=179);
        let tools = E::branch("选区工具",Icon::Square,strip::SELECT);
        let command = |id| E::cmd(self.shortcuts.title(id),self.pad_icon(id),id);
        let layers = [tools,command(180),command(181),command(182),command(183)];
        self.action_cards(ui,&layers);
        ui.separator();
        self.tray_list(ui,184..=187);
        ui.separator();
        self.action_cards(ui,&[
            E::cmd("选择并遮住…",Icon::ScanLine,189),
            E::branch("修改",Icon::SlidersHorizontal,&[196,197,198,199,200]),
            E::cmd("扩大选取",Icon::ChevronRight,201),
            E::cmd("选取相似",Icon::ChevronRight,202),
            E::cmd("遮住所有对象…",Icon::Scan,188),
        ]);
        ui.separator();
        let command = |id| E::cmd(self.shortcuts.title(id),self.pad_icon(id),id);
        let paths = [command(203),command(415),command(416),
            E::branch("图层不透明区域",Icon::Layers,&[190,191,192,193,194,195]),
            command(204),command(205)];
        self.action_cards(ui,&paths);
        ui.separator();
        self.action_cards(ui,&[
            E::cmd("载入选区…",Icon::ChevronRight,206),
            E::cmd("存储选区…",Icon::Save,207),
            E::branch("选区图层",Icon::Layers,&[171,172,173,174,175]),
            E::cmd("通道与直方图",Icon::Layers,354),
            E::cmd("从选区建立蒙版",Icon::CircleDashed,129),
            E::cmd("选区复制到新图层",Icon::Copy,113),
            E::cmd("描边选区…",Icon::Brush,43),
            E::cmd("自定义选区启动器…",Icon::Settings2,208),
        ]);
    }

    pub(super) fn pad_icon(&self,code:u16)->Icon{
        use Icon as I;
        match code{
            1=>I::FilePlus2, 2=>I::FolderOpen, 3=>I::ImagePlus, 6=>I::Save,
            7|8=>I::Copy, 10=>I::ArrowLeftRight, 12=>I::X, 23=>I::Settings2,
            38..=42=>I::PaintBucket,43=>I::Brush,45=>I::MousePointer2,
            61|62=>I::Crop,66=>I::Grid,78=>I::SlidersHorizontal,79=>I::ChartSpline,
            81|184=>I::Palette,84=>I::Sun,
            171|172|173|180|190|354=>I::Layers,174=>I::Pencil,175=>I::Check,
            176|271=>I::Square,177=>I::X,182=>I::Search,183=>I::Focus,
            185=>I::Focus,186|188=>I::Scan,187=>I::Cloud,189=>I::ScanLine,
            191|415|416=>I::Spline,192=>I::Sun,193..=195=>I::Circle,
            196=>I::Square,197=>I::Waves,198=>I::Maximize2,199=>I::Minimize2,
            200=>I::Feather,203=>I::MousePointer2,207=>I::Save,208=>I::Settings2,
            204|205|216|218..=222|231..=234|239..=242=>{
                if Entry::cmd("",I::Check,code).active(self){I::Check}else{I::ChevronRight}
            }
            178|179|181|201|202|206=>I::ChevronRight,
            210=>I::Scan,223=>I::Trash2,224=>I::Plus,226=>I::Plus,227|228|230=>I::Grid,
            229=>I::Magnet,236=>I::PanelRight,237=>I::MonitorSmartphone,
            243..=246|259..=281|328..=347=>strip::symbol(code),
            _=>match crate::shortcuts::command_symbol(code) {
                I::SlidersHorizontal=>I::ChevronRight,
                icon=>icon,
            }
        }
    }

    pub(super) fn pad_glyph(&self,ui:&Ui,r:Rect,code:u16,icon:Icon,ink:C)->f32{
        let size=if matches!(icon,Icon::ChevronRight){14.}else{17.};
        let slot=cell(r.left()+8.,r.top(),size,r.height());
        match code{
            176|271=>strip::draw_symbol(ui,slot,271,icon,size,ink),
            328..=338=>strip::draw_symbol(ui,slot,code,icon,size,ink),
            _=>glyph(ui,slot,icon,size,ink),
        }
        slot.right()+10.
    }

    pub(in crate::ui::tray) fn pad_submenu(&mut self,ctx:&Context)->Option<Rect>{
        let (key,commands)=self.shell.tray.submenu?;
        // The parent is already laid out this pass. Its interaction area
        // follows scrolling, scale changes, rotation and the floating tray.
        let anchor=ctx.read_response(Id::new(("pad-action",key)))?.interact_rect;
        if !anchor.is_positive(){
            self.shell.tray.submenu=None;
            return None;
        }
        let screen=ctx.screen_rect().shrink(8.);
        let w=218f32.min(screen.width().max(56.));
        let h=(commands.len() as f32*42.+14.).min(screen.height().max(50.));
        let right=anchor.right()+3.;
        let left=anchor.left()-3.-w;
        let x=if right+w<=screen.right(){right}
            else if left>=screen.left(){left}else{screen.right()-w};
        let y=anchor.top().min(screen.bottom()-h).max(screen.top());
        let pos=pos2(x.max(screen.left()),y);
        let area=Area::new(Id::new(("pad-cascade",key))).fixed_pos(pos)
            .order(Order::Foreground).movable(false).constrain(false)
            .default_size(vec2(w,h)).fade_in(!self.shell.options.reduced);
        let mut selected=None;
        let shown=area.show(ctx,|ui|{
            let c=color(ui);
            Frame::new().fill(c.sheet).stroke(Stroke::new(1.,c.edge)).corner_radius(10)
                .shadow(egui::epaint::Shadow{offset:[0,5],blur:16,spread:0,color:C::from_black_alpha(68)})
                .inner_margin(Margin::same(6)).show(ui,|ui|{
                    ui.set_width((w-14.).max(40.));
                    ui.spacing_mut().item_spacing.y=0.;
                    egui::ScrollArea::vertical().id_salt(("pad-sub-scroll",key))
                        .max_height((h-14.).max(36.)).min_scrolled_height(24.)
                        .auto_shrink([false,true]).show(ui,|ui|{
                            for &id in commands{
                                let item=Entry::cmd(self.shortcuts.title(id),self.pad_icon(id),id);
                                let (_,r)=ui.allocate_space(vec2(ui.available_width(),42.));
                                let hit=ui.interact(r,Id::new(("pad-sub",id)),Sense::click());
                                let on=item.enabled(self);
                                let active=item.active(self);
                                if on&&(active||hit.hovered()){
                                    ui.painter().rect_filled(r,5.,if active{c.pink}else{c.hover});
                                }
                                let ink=if !on{c.grip}else if active{c.accent}else{c.text};
                                let start=self.pad_glyph(ui,r,id,item.icon,ink);
                                let font=( (r.right()-start-7.) / item.title.chars().count().max(1) as f32 ).clamp(10.,13.);
                                label(ui,Rect::from_min_max(pos2(start,r.top()),r.max),item.title,font,ink);
                                if on&&hit.clicked(){selected=Some(item.action);}
                            }
                        });
                });
        });
        if let Some(action)=selected {self.tray_run(action);}
        let r=shown.response.rect;
        if ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p|!r.contains(p)&&!anchor.contains(p))){
            self.shell.tray.submenu=None;
            ctx.request_repaint();
        }
        Some(r)
    }
}
