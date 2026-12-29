use super::{
    chrome::*,
    Jump,
};
use crate::desk::Desk;
use egui::{Rect, Sense, Ui, vec2};
use lucide_icons::Icon;
use mousedraw_canvas::{Depth, Tool, rgba8, sample};

#[derive(Default)]
pub(super) struct Properties {
    document: bool,
    expanded: bool,
    folded: bool,
}

fn summary(ui: &Ui, r: Rect, c: Chrome, title: &str, value: &str, expanded: bool) -> bool {
    let hit = ui.interact(r, ui.make_persistent_id(title), Sense::click());
    ui.painter()
        .rect_filled(r, 0.0, if hit.hovered() { c.hover } else { c.mist });
    glyph(
        ui,
        cell(r.left() + 4., r.top(), 19., r.height()),
        if expanded {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        },
        13.,
        c.sub,
    );
    label(
        ui,
        cell(r.left() + 24., r.top(), 100., r.height()),
        title,
        12.,
        c.text,
    );
    end(ui, r.shrink2(vec2(10., 0.)), value, 11., c.sub);
    hit.clicked()
}

fn detail(ui: &Ui, r: Rect, c: Chrome, key: &str, value: &str) {
    let row = r.shrink2(vec2(12., 0.));
    label(ui, row, key, 11.5, c.sub);
    end(ui, row, value, 11.5, c.text);
}

impl Properties {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        desk: &mut Desk,
        r: Rect,
        c: Chrome,
        info: bool,
        pending: &mut Option<Jump>,
    ) {
        let mut body = section(ui, "inspector", r);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .id_salt(("property-scroll", info))
            .show(&mut body, |ui| {
                let origin = ui.max_rect().min;
                let width = ui.available_width();
                let x = origin.x;
                let mut y = origin.y;
                let row = |top, h| cell(x, top, width, h);
                let doc = desk.editor.doc();
                let size = format!("{} × {} px", doc.width, doc.height);
                let bits = if doc.depth == Depth::Eight { 8 } else { 16 };
                let density = format!("{:.0} dpi · RGB / {bits} 位", doc.dpi);
                if info {
                    let point = desk
                        .input
                        .hover
                        .filter(|p| desk.view.hit(*p))
                        .map(|p| desk.view.document(p))
                        .filter(|p| {
                            p.x >= 0.
                                && p.x < doc.width as f32
                                && p.y >= 0.
                                && p.y < doc.height as f32
                        });
                    let pixel = point.map(|p| rgba8(sample(doc, p.x as u32, p.y as u32, true)));
                    let values = [
                        pixel.map(|p| p[0] as u32),
                        pixel.map(|p| p[1] as u32),
                        pixel.map(|p| p[2] as u32),
                        pixel.map(|p| p[3] as u32),
                        point.map(|p| p.x as u32),
                        point.map(|p| p.y as u32),
                    ];
                    let unit = (width - 22.) / 3.;
                    y += 6.;
                    for (i, key) in ["R", "G", "B", "A", "X", "Y"].iter().enumerate() {
                        let field = cell(
                            x + 8. + (i % 3) as f32 * (unit + 3.),
                            y + (i / 3) as f32 * 27.,
                            unit,
                            24.,
                        );
                        c.field(ui, field);
                        let inside = field.shrink2(vec2(6., 0.));
                        label(ui, inside, key, 11., c.sub);
                        end(
                            ui,
                            inside,
                            &values[i].map_or_else(|| "—".to_owned(), |v| v.to_string()),
                            11.,
                            c.text,
                        );
                    }
                    y += 58.;
                    let view = format!(
                        "{:.1}%   {:.1}°",
                        desk.view.zoom * 100.,
                        desk.view.radians.to_degrees()
                    );
                    let tool = match desk.tool {
                        Tool::Brush => "画笔",
                        Tool::Eraser => "橡皮擦",
                        _ => "涂抹",
                    };
                    let count = format!("{tool}   {} 个图层", doc.layers.len());
                    for (key, value) in [("画布", size), ("视图", view), ("工具", count)] {
                        detail(ui, row(y, 23.), c, key, &value);
                        y += 23.;
                    }
                    ui.set_min_height(y - origin.y + 4.);
                    return;
                }
                let layer = doc.active_layer().clone();
                let editable=doc.editable(layer.id);
                let has_mask=layer.mask.is_some();
                let paint=!layer.group&&!mousedraw_canvas::effect::adjustment(&layer);
                let h = if r.height() < 215. { 28. } else { 32. };
                let switch = cell(x + width - 59., y, 53., h);
                glyph(ui, cell(x + 7., y, 20., h), Icon::Image, 14., c.sub);
                label(
                    ui,
                    cell(x + 30., y, width - 92., h),
                    if self.document { "文档" } else { &layer.name },
                    12.,
                    c.text,
                );
                let hit = ui.interact(
                    switch,
                    ui.make_persistent_id("document-switch"),
                    Sense::click(),
                );
                if hit.hovered() {
                    ui.painter().rect_filled(switch, 3., c.hover);
                }
                center(
                    ui,
                    cell(switch.left(), y, 36., h),
                    if self.document { "图层" } else { "文档" },
                    11.5,
                    c.sub,
                );
                glyph(
                    ui,
                    cell(switch.right() - 18., y, 17., h),
                    Icon::ChevronRight,
                    13.,
                    c.sub,
                );
                if hit.clicked() {
                    self.document = !self.document;
                }
                y += h + 4.;
                if self.document {
                    for (i,(key,icon,code))in [("图像大小",Icon::Image,60),("画布大小",Icon::Scan,61),("裁剪",Icon::Crop,62),("显示全部像素",Icon::Square,67)].into_iter().enumerate(){
                        let w=(width-22.)/2.;
                        if c.action(ui,cell(x+9.+(i%2)as f32*(w+4.),y+(i/2)as f32*29.,w,25.),key,icon,true){*pending=Some(Jump::Command(code));}
                    }
                } else {
                    let w = (width - 22.) / 2.;
                    for (i,(key,icon,action,allowed)) in [
                        ("自由变换",Icon::Scan,45,editable&&!layer.lock_position),
                        ("混合选项",Icon::Layers,135,editable),
                        if has_mask{("编辑蒙版",Icon::Square,130,editable)}
                        else if mousedraw_canvas::effect::gradient(&layer){("编辑填充",Icon::PaintBucket,0,editable)}
                        else{("智能滤镜",Icon::SlidersHorizontal,321,paint&&editable)},
                        if layer.group{("新建调整图层",Icon::Sun,112,true)}
                        else{("载入选区",Icon::CircleDashed,190,paint)},
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let button = cell(
                            x + 9. + (i % 2) as f32 * (w + 4.),
                            y + (i / 2) as f32 * 29.,
                            w,
                            25.,
                        );
                        if c.action(ui, button, key, icon, allowed) {
                            *pending=Some(if action==0{Jump::EditFill}else{Jump::Command(action)});
                        }
                    }
                }
                y += 60.;
                if summary(ui, row(y, 26.), c, "画布", &size, self.expanded) {
                    self.expanded = !self.expanded;
                }
                y += 26.;
                if self.expanded {
                    detail(ui, row(y, 23.), c, "分辨率", &density);
                    let paper = desk
                        .editor
                        .doc()
                        .paper
                        .map(|p| {
                            let [r, g, b, _] = rgba8(p);
                            format!("纸张   #{r:02X}{g:02X}{b:02X}")
                        })
                        .unwrap_or_else(|| "纸张   透明".into());
                    if c.action(
                        ui,
                        cell(x + 9., y + 23., width - 18., 24.),
                        &paper,
                        Icon::Image,
                        true,
                    ) {
                        desk.paper_dialog(if mousedraw_edits::paper::has_paper(desk.editor.doc()){97}else{96},false);
                    }
                    y += 53.;
                }
                if summary(ui, row(y, 26.), c, "标尺和网格", "", !self.folded) {
                    self.folded = !self.folded;
                }
                y += 26.;
                if !self.folded {
                    let guides=desk.aids.preferences();
                    for (i,(tip,symbol,code,on))in [
                        ("显示标尺",Icon::Ruler,217,desk.rulers),
                        ("显示网格",Icon::Grid2X2,215,desk.grid),
                        ("显示参考线",Icon::Grid2X2,218,guides.show),
                        ("智能参考线",Icon::Scan,221,guides.smart),
                        ("锁定参考线",Icon::Lock,219,guides.locked),
                    ].into_iter().enumerate(){
                        if c.icon(ui,cell(x+9.+30.*i as f32,y+4.,26.,25.),tip,symbol,15.,on).clicked(){*pending=Some(Jump::Command(code));}
                    }
                    y+=34.;
                }
                ui.set_min_height(y - origin.y);
            });
    }
}
