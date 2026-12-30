use crate::dock::chrome::{Chrome, cell, glyph};
use egui::{Align2, Color32 as C, FontId, Rect, Response, Sense, Shape, Stroke, Ui, pos2, vec2};
use lucide_icons::Icon;

pub fn color(ui: &Ui) -> Chrome {
    Chrome::from_visuals(ui.visuals())
}
pub fn icon(ui: &mut Ui, symbol: Icon, hint: &str, active: bool, side: f32) -> Response {
    let (r, res) = ui.allocate_exact_size(vec2(side, side), Sense::click());
    let c = color(ui);
    let ink = if active {
        ui.painter().rect_filled(r, 6., c.pink);
        c.accent
    } else if !ui.is_enabled() {
        c.sub.gamma_multiply(0.42)
    } else if res.hovered() || res.is_pointer_button_down_on() {
        ui.painter().rect_filled(r, 6., c.hover);
        c.text
    } else {
        c.sub
    };
    glyph(ui, r, symbol, (side * 0.57).clamp(13., 22.), ink);
    res.on_hover_text(hint)
}
pub fn sep(ui: &mut Ui, height: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(7., height), Sense::hover());
    ui.painter()
        .vline(r.center().x, r.y_range(), Stroke::new(1., color(ui).edge));
}
pub fn stroke_diamond(ui: &Ui, at: egui::Pos2, rad: f32, c: C, fill: C) {
    ui.painter().add(Shape::convex_polygon(
        vec![
            at - vec2(rad, 0.),
            at - vec2(0., rad),
            at + vec2(rad, 0.),
            at + vec2(0., rad),
        ],
        fill,
        Stroke::new(1.6, c),
    ));
}
pub fn brush_slider(
    ui: &mut Ui,
    title: &str,
    value: &mut f32,
    min: f32,
    max: f32,
    unit: &str,
    log: bool,
) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 39.), Sense::hover());
    control(ui, rect, title, value, (min, max), unit, log);
}
pub fn fraction(ui: &mut Ui, title: &str, value: &mut f32) {
    brush_slider(ui, title, value, 0., 1., "%", false);
}
pub fn control(
    ui: &mut Ui,
    rect: Rect,
    title: &str,
    value: &mut f32,
    (min, max): (f32, f32),
    unit: &str,
    log: bool,
) -> Response {
    let c = color(ui);
    let bar = rect.height() <= 31.;
    let narrow = bar || rect.width() < 220.;
    let size = if narrow { 11.75 } else { 12.5 };
    let title_w = if narrow {
        (title.chars().count() as f32 * 12.2 + 9.).min(rect.width() * 0.38)
    } else {
        84.
    };
    let y = rect.center().y;
    let percent = unit == "%";
    let factor = if percent {
        100.
    } else if unit == "°" {
        180. / std::f32::consts::PI
    } else {
        1.
    };
    let digits = if percent && max <= 0.5 || unit == "px" && *value < 10. {
        1
    } else if unit.is_empty() {
        2
    } else {
        0
    };
    let readout = if bar {
        if unit == "px" { 59. } else { 55. }
    } else if narrow {
        if unit == "px" { 49. } else { 42. }
    } else {
        67.
    };
    let x0 = rect.left() + title_w;
    let x1 = (rect.right() - readout - 10.).max(x0 + 2.);
    let rail = Rect::from_min_max(
        pos2(x0 - 3., rect.top() + 2.),
        pos2(x1 + 3., rect.bottom() - 2.),
    );
    let mut a = ui.interact(
        rail,
        ui.make_persistent_id(("value", title)),
        Sense::click_and_drag(),
    );
    if (a.is_pointer_button_down_on() || a.clicked() || a.dragged())
        && let Some(pt) = a.interact_pointer_pos()
    {
        let t = ((pt.x - x0) / (x1 - x0)).clamp(0., 1.);
        *value = if log {
            min * (max / min).powf(t)
        } else {
            min + t * (max - min)
        };
        if bar && percent {
            *value = (*value * 100.).round() * 0.01;
        }
        if (bar || *value > 10.) && unit == "px" {
            *value = value.round();
        }
        a.mark_changed();
    }
    let t = if log {
        (value.clamp(min, max) / min).ln() / (max / min).ln()
    } else {
        (*value - min) / (max - min)
    };
    let x = x0 + t.clamp(0., 1.) * (x1 - x0);
    let block = cell(rect.left(), rect.top(), title_w - 3., rect.height());
    ui.painter()
        .with_clip_rect(ui.clip_rect().intersect(block))
        .text(
            block.left_center(),
            Align2::LEFT_CENTER,
            title,
            FontId::proportional(size),
            if bar { c.text } else { c.sub },
        );
    ui.painter().hline(x0..=x1, y, Stroke::new(2.4, c.edge));
    ui.painter().hline(x0..=x, y, Stroke::new(2.4, c.accent));
    stroke_diamond(
        ui,
        pos2(x, y),
        if bar {
            7.
        } else if narrow {
            6.
        } else {
            8.6
        },
        c.accent,
        if a.hovered() { c.pink } else { c.mist },
    );
    let mut n = *value * factor;
    let units = if bar {
        if percent { 12. } else { 16. }
    } else {
        0.
    };
    let read = cell(
        rect.right() - readout,
        y - 13.,
        readout - units - if bar { 3. } else { 0. },
        26.,
    );
    if bar {
        crate::dock::chrome::label(
            ui,
            cell(read.right() + 3., y - 11., units + 2., 22.),
            unit,
            11.,
            c.text,
        );
        ui.painter().rect_stroke(
            read.expand(1.),
            3.,
            Stroke::new(1., c.edge),
            egui::StrokeKind::Inside,
        );
    }
    let mut input=ui.new_child(egui::UiBuilder::new().id_salt(("numeric",title)).max_rect(read));
    input.spacing_mut().button_padding.x=3.;
    let numeric_max = if bar && unit == "px" { 4096. } else { max };
    let changed = input.put(
        read,
        egui::DragValue::new(&mut n)
            .max_decimals(digits)
            .suffix(if bar { "" } else { unit })
            // The range describes this editor, not the validity of a
            // preset loaded through another, wider control.
            .range(min * factor..=numeric_max * factor)
            .clamp_existing_to_range(false)
            .speed(if digits == 2 { 0.01 } else { 0.5 }),
    );
    if changed.changed() && n.is_finite() {
        *value = (n / factor).clamp(min, numeric_max);
        a.mark_changed();
    }
    a
}
// Two fast releases on different controls are two independent actions.
// Track the target as well as the time and distance between releases.
// No scan or storage allocation is needed while dragging on the canvas.
#[derive(Default,Clone,Copy)]
struct Clicks{
    previous:Option<(egui::Id,egui::Pos2,f64)>,
    current:Option<(egui::Id,egui::Pos2,f64)>,
    paired:bool,
}
fn click_key()->egui::Id{egui::Id::new("mousedraw:click-targets")}
pub(crate) fn begin_clicks(ctx:&egui::Context){
    let (release,reset)=ctx.input(|i|(i.pointer.primary_released(),!i.focused||i.pointer.secondary_pressed()));
    if release||reset{
        ctx.data_mut(|data|{
            let old=data.get_temp::<Clicks>(click_key()).unwrap_or_default();
            let previous=if reset||old.paired{None}else{old.current};
            data.insert_temp(click_key(),Clicks{previous,..Default::default()});
        });
    }
}
pub(crate) fn double(hit:&Response)->bool{
    if !hit.clicked_by(egui::PointerButton::Primary){return false;}
    let Some(pos)=hit.interact_pointer_pos() else{return false};
    let now=hit.ctx.input(|i|i.time);
    hit.ctx.data_mut(|data|{
        let mut state=data.get_temp::<Clicks>(click_key()).unwrap_or_default();
        if state.current.is_none(){
            state.paired=state.previous.is_some_and(|(id,at,start)|id==hit.id&&pos.distance_sq(at)<=49.&&(0.0..=0.30).contains(&(now-start)));
            state.current=Some((hit.id,pos,now));
            data.insert_temp(click_key(),state);
        }
        state.paired&&state.current.is_some_and(|(id,_,_)|id==hit.id)
    })
}
