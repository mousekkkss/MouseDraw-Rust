//! Desktop tool rail, including its secondary measurement and selection menus.
use super::*;
use crate::dock::workspace::Sizes;

pub(in crate::ui) const TOOLS: [(u16, Icon); 42] = [
    (259, Icon::Brush),
    (260, Icon::Eraser),
    (261, Icon::Pipette),
    (269, Icon::PaintBucket),
    (264, Icon::Move),
    (262, Icon::Hand),
    (271, Icon::Square),
    (272, Icon::Lasso),
    (328, Icon::CircleDashed),
    (273, Icon::Wand),
    (270, Icon::Blend),
    (267, Icon::Type),
    (339, Icon::Minus),
    (274, Icon::Square),
    (340, Icon::Circle),
    (341, Icon::Star),
    (342, Icon::ArrowUpRight),
    (343, Icon::Shapes),
    (268, Icon::Crop),
    (276, Icon::Fingerprint),
    (344, Icon::Droplets),
    (345, Icon::Triangle),
    (275, Icon::Stamp),
    (346, Icon::Grid2X2Plus),
    (277, Icon::Sun),
    (278, Icon::Moon),
    (279, Icon::Bandage),
    (280, Icon::BrushCleaning),
    (281, Icon::MousePointer2),
    (293, Icon::MousePointer2),
    (294, Icon::Pencil),
    (288, Icon::PenTool),
    (289, Icon::MousePointer2),
    (290, Icon::MousePointer2),
    (385, Icon::History),
    (386, Icon::Paintbrush),
    (283, Icon::Waves),
    (266, Icon::ZoomIn),
    (347, Icon::ScanLine),
    (263, Icon::RotateCw),
    (285, Icon::PenTool),
    (319, Icon::SlidersHorizontal),
];

const MEASURE: &[u16] = &[261,243,244,245,246];
pub(in crate::ui) const SELECT: &[u16] = &[271,328,329,330,272,331,332,273,333,334,335,336,337,338];

fn group(slot:u16)->&'static [u16]{
    match slot {
        261=>MEASURE,
        271|328|272|273=>SELECT,
        _=>&[],
    }
}

fn active_slot(tool:u16)->u16 {
    match tool {
        243..=246=>261,
        329|330=>271,
        331|332=>272,
        333|334=>273,
        _=>tool,
    }
}

pub(in crate::ui) fn symbol(tool: u16) -> Icon {
    match tool {
        243=>Icon::Crosshair,
        244=>Icon::Ruler,
        245=>Icon::StickyNote,
        246=>Icon::Hash,
        329=>Icon::Rows,
        330=>Icon::Columns3,
        331=>Icon::Spline,
        332=>Icon::Magnet,
        333=>Icon::Paintbrush,
        334=>Icon::Scan,
        335=>Icon::Brush,
        336=>Icon::Eraser,
        337=>Icon::Shapes,
        338=>Icon::Move,
        _=>TOOLS.iter().find(|(id,_)| *id==tool).map_or(Icon::Brush,|(_,icon)|*icon)
    }
}

// Keep the dashed frame, pointing cursor, baseline and brush orientation
// distinct even in icon fonts that alias these shapes to other glyphs.
pub(in crate::ui) fn draw_symbol(ui:&Ui,r:Rect,id:u16,icon:Icon,size:f32,ink:C){
    let p=ui.painter();
    let unit=size/24.;
    let at=|x:f32,y:f32|r.center()+vec2(x-12.,y-12.)*unit;
    let line=|a,b|{p.line_segment([a,b],Stroke::new(1.9*unit,ink));};
    let path=|xy:&[[f32;2]]|{
        let points=xy.iter().map(|[x,y]|at(*x,*y)).collect();
        p.add(Shape::line(points,Stroke::new(1.9*unit,ink)));
    };
    match id{
        271|281=>{
            for edge in [3.,21.]{
                for (a,b) in [(4.,7.),(10.,14.),(17.,20.)]{
                    if id==281&&edge==21.&&a>=10.{continue;}
                    line(at(a,edge),at(b,edge));
                    line(at(edge,a),at(edge,b));
                }
            }
            for (x,y) in [(3.5,3.5),(20.5,3.5),(3.5,20.5),(20.5,20.5)]{
                if id==281&&x>12.&&y>12.{continue;}
                p.circle_filled(at(x,y),unit,ink);
            }
            if id==281{
                path(&[[11.,11.],[21.,15.],[16.5,16.5],[15.,21.],[11.,11.]]);
                line(at(16.5,16.5),at(21.,21.));
            }
        }
        294=>{
            path(&[[3.,21.],[4.5,16.],[17.5,3.],[19.5,3.],[21.,4.5],[21.,6.5],[8.,19.5],[3.,21.]]);
            line(at(15.,5.5),at(18.5,9.));
            line(at(12.,21.),at(21.,21.));
        }
        329=>{
            p.rect_stroke(Rect::from_two_pos(at(3.,3.),at(21.,21.)),2.*unit,Stroke::new(1.9*unit,ink),StrokeKind::Middle);
            for y in [9.,15.]{line(at(3.,y),at(21.,y));}
        }
        386=>{
            path(&[[4.,14.],[4.,9.],[10.,9.],[10.,4.],[11.,2.],[13.,2.],[14.,4.],[14.,9.],[20.,9.],[20.,14.],[4.,14.],
                [3.,21.],[21.,21.],[20.,14.]]);
            for x in [8.,12.,16.]{line(at(x,17.),at(x,21.));}
        }
        _=>glyph(ui,r,icon,size,ink),
    }
}

fn button_id(code:u16)->egui::Id {egui::Id::new(("desktop-strip",code))}
fn option_id(code:u16)->egui::Id {egui::Id::new(("desktop-strip-option",code))}
fn swatch_id(fg:bool)->egui::Id {egui::Id::new(("desktop-paint-color",fg))}

struct Grid {
    columns: usize,
    step: Vec2,
    size: Vec2,
    pad: f32,
    foot: f32,
}

impl Grid {
    fn new(width: f32, screen_height:f32, coarse: bool)->Self {
        let columns=Sizes::columns(width);
        let short=screen_height<=690.;
        let compact=screen_height<=800.;
        let height=if screen_height<=580.{35.}else if short{32.}else if compact{
            (0.0495*screen_height).clamp(32.,39.)
        }else if coarse {40.}else{34.};
        let gap=if compact {1.}else if coarse{2.}else{3.};
        let step=vec2((width-8.)/columns as f32,height+gap);
        let foot=if short{46.}else if compact{50.}else{56.};
        Self{columns,step,size:vec2((step.x-1.).max(1.),height),
            pad:if short{3.}else{7.},foot:foot+if columns==1{28.}else{0.}}
    }
    fn button(&self, start:egui::Pos2, at:usize)->Rect {
        let row=at/self.columns;
        let extra=if row==0{0.}else if self.columns==1&&row>=2{8.}else{4.};
        let offset=vec2(4.+(at%self.columns)as f32*self.step.x, row as f32*self.step.y+extra);
        Rect::from_min_size(start+offset,self.size)
    }
}

impl Desk {
    fn strip_menu(&mut self, ui:&mut Ui, group:&[u16]) {
        let c=color(ui);
        let tool=self.tool_id();
        let screen=ui.ctx().screen_rect();
        let max_height=(screen.height()-40.).max(65.);
        ui.set_min_width(176.);
        ui.spacing_mut().item_spacing.y=1.;
        egui::ScrollArea::vertical().id_salt("strip-tools")
            .max_height(max_height).auto_shrink([false,true]).show(ui,|ui|{
                for &code in group {
                    if !self.supports_command(code){continue;}
                    let w=ui.available_width().max(176.);
                    let (_,row)=ui.allocate_space(vec2(w,27.));
                    let hit=ui.interact(row,option_id(code),Sense::click());
                    let active=tool==code;
                    if hit.hovered()||active{
                        ui.painter().rect_filled(row,4.,if active{c.pink}else{c.hover});
                    }
                    let ink=if active{c.accent}else{c.text};
                    let x=row.left();
                    let y=row.top();
                    draw_symbol(ui,cell(x+4.,y,23.,27.),code,symbol(code),16.,ink);
                    label(ui,cell(x+32.,y,w-70.,27.),self.shortcuts.title(code),13.,ink);
                    let key=self.shortcuts.label(code);
                    if !key.is_empty(){
                        end(ui,cell(row.right()-60.,y,52.,27.),&key,12.,c.sub);
                    }else if active{
                        glyph(ui,cell(row.right()-27.,y,22.,27.),Icon::Check,14.,ink);
                    }
                    if hit.clicked(){
                        self.run_command(code);
                        ui.close_menu();
                    }
                }
            });
    }

    fn strip_action(&mut self,ui:&Ui,hit:&egui::Response,code:u16,tool:u16) {
        let items=group(code);
        if !items.is_empty(){hit.context_menu(|ui|self.strip_menu(ui,items));}
        let brush=matches!(code,259|260|276);
        if hit.clicked(){
            let alt=ui.input(|i|i.modifiers.alt);
            let requested=if code==261&&alt{247}else{code};
            if self.run_command(requested)&&brush {
                let double=crate::widgets::double(hit);
                if double||code==259&&tool==259 {self.brush_open=true;}
            }
        }else if hit.secondary_clicked()&&brush&&self.run_command(code) {
            self.run_command(313);
        }
    }

    pub(super) fn desktop_tools(&mut self, ui: &mut Ui) {
        let c = color(ui);
        let r = ui.max_rect();
        let grid=Grid::new(r.width(),ui.ctx().screen_rect().height(),self.android);
        let small=grid.columns==1;
        let colors=grid.foot;
        let area=cell(r.left(),r.top()+grid.pad,r.width(),(r.height()-colors-grid.pad).max(1.));
        let mut tools = section(ui, "toolbar", area);
        let tool = self.tool_id();
        let selected = C::from_rgb(166, 29, 48);
        egui::ScrollArea::vertical()
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .id_salt("left-tools")
            .auto_shrink([false, false])
            .show(&mut tools, |ui| {
                let len = TOOLS
                    .iter()
                    .filter(|(id, _)| self.supports_command(*id))
                    .count();
                let start=ui.min_rect().min;
                ui.set_min_height(grid.button(start,len.saturating_sub(1)).bottom()-start.y+6.);
                let mut at = 0;
                for (code, icon) in TOOLS {
                    if !self.supports_command(code) {
                        continue;
                    }
                    let b=grid.button(start,at);
                    at+=1;
                    let response=ui.interact(b,button_id(code),Sense::click());
                    let active=code==active_slot(tool);
                    let icon=if active&&code==261 {symbol(tool)}else{icon};
                    if active || response.hovered() {
                        ui.painter()
                            .rect_filled(b, 4., if active { selected } else { c.hover });
                        if active {
                            let fill = cell(
                                b.left() + 1.,
                                b.center().y,
                                b.width() - 2.,
                                b.height() / 2. - 1.,
                            );
                            ui.painter().rect_filled(fill, 3., C::from_white_alpha(12));
                        }
                    }
                    let ink=if active { C::WHITE } else { c.text };
                    match code{
                        270=>{
                            let a=Rect::from_center_size(b.center(),vec2(16.,14.));
                            let mut mesh=egui::Mesh::default();
                            for p in [a.left_top(),a.left_bottom(),a.right_top(),a.right_bottom()]{
                                mesh.colored_vertex(p,if p.x==a.left(){C::WHITE}else{C::from_gray(28)});
                            }
                            mesh.add_triangle(0,1,2);mesh.add_triangle(1,2,3);
                            ui.painter().add(egui::Shape::mesh(mesh));
                            ui.painter().rect_stroke(a,1.,Stroke::new(1.,ink),egui::StrokeKind::Inside);
                        }
                        339=>{let v=vec2(6.3,-6.3);ui.painter().line_segment([b.center()-v,b.center()+v],Stroke::new(1.7,ink));}
                        _=>draw_symbol(ui,b,code,icon,if self.android{21.}else if matches!(code,285|319){18.}else{19.},ink),
                    }
                    self.strip_action(ui,&response,code,tool);
                    if response.hovered() {
                        response.on_hover_text(format!(
                            "{}    {}",
                            self.shortcuts.title(code),
                            self.shortcuts.label(code)
                        ));
                    }
                }
            });
        let y = r.bottom() - colors;
        ui.painter()
            .hline((r.left()+4.)..=r.right() - 5., y, Stroke::new(1., c.edge));
        for foreground in [false, true] {
            let pad=(colors-38.-if small{28.}else{0.})*0.5;
            let base=cell(r.center().x-if small{18.}else{30.},y+pad+1.,26.,26.);
            let square = if foreground {
                base
            } else {
                base.translate(vec2(10., 9.))
            };
            let [red, g, b] = if foreground {
                self.color
            } else {
                self.background
            };
            let hit = ui.interact(
                square,
                swatch_id(foreground),
                Sense::click(),
            );
            ui.painter().rect(
                square,
                3.,
                C::from_rgb(red, g, b),
                Stroke::new(1., if hit.hovered() { c.accent } else { c.edge }),
                StrokeKind::Outside,
            );
            if foreground && self.shell.transparent {
                ui.painter().line_segment(
                    [square.left_bottom(), square.right_top()],
                    Stroke::new(2., C::WHITE),
                );
            }
            if hit
                .on_hover_text(if foreground { "前景色" } else { "背景色" })
                .clicked()
            {
                self.dock.open_color_editor(!foreground);
            }
        }
        if c.icon(
            ui,
            if small{cell(r.center().x-12.,r.bottom()-29.,24.,27.)}else{cell(r.center().x+8.,y+(colors-25.)*0.5,23.,25.)},
            "交换前后景色  X",
            Icon::ArrowLeftRight,
            14.,
            false,
        )
        .clicked()
        {
            self.run_command(303);
        }
        let edge = if self.controls.left_handed {
            r.left()
        } else {
            r.right() - 1.
        };
        ui.painter()
            .vline(edge, r.y_range(), Stroke::new(1., c.edge));
        self.dock.layout.sizes.divider(ui,Edge::Strip,r,r.width(),self.controls.left_handed,c);
    }
}

#[cfg(test)]
mod tests;
