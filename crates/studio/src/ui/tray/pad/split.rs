//! The two tablet palettes share a fixed header and independently scrolling
//! navigation and content. No scroll area surrounds the action footer.
use super::*;

const SECTIONS: [&str; 6] = ["工具", "选区", "图层", "智能", "调整", "路径"];
const ACTION_ICONS: [Icon; 8] = [
    Icon::Star, Icon::File, Icon::Pencil, Icon::Image, Icon::Layers, Icon::Blend,
    Icon::Eye, Icon::PanelTop,
];
const SELECTION_ICONS: [Icon; 6] = [
    Icon::Lasso, Icon::Scan, Icon::Layers, Icon::Sparkles, Icon::SlidersHorizontal, Icon::Spline,
];

fn header(ui: &mut Ui, page: Page, tray: &mut Trays, r: Rect) {
    let c = color(ui);
    let side = r.height().min(42.).min(r.width() / 3.);
    let x = r.right() - side - 6.;
    label(ui, cell(r.left()+16., r.top(), x-side-r.left()-19., r.height()), page.title(), 17., c.text);
    for (pin, left, icon) in [(true, x-side, Icon::Pin), (false, x, Icon::X)] {
        let rect = cell(left, r.center().y-side*0.5, side, side);
        let hit = ui.interact(rect, Id::new(("pad-header",page,pin)), Sense::click());
        let active = pin && tray.pinned;
        if active || hit.hovered() {
            ui.painter().rect_filled(rect.shrink(3.), 6., if active {c.pink} else {c.hover});
        }
        glyph(ui, rect, icon, 17., if active {c.accent} else {c.text});
        if hit.clicked() {
            if pin { tray.pinned = !tray.pinned; } else { tray.close(); }
            ui.ctx().request_repaint();
        }
        hit.on_hover_text(if !pin {"关闭面板"} else if active {"取消固定"} else {"固定面板，允许在旁边绘画"});
    }
    ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1., c.edge));
}

fn navigation(ui: &mut Ui, page: Page, current: usize) -> usize {
    let c = color(ui);
    let selection = page == Page::Selection;
    let (names, icons): (&[&str], &[Icon]) = if selection {
        (&SECTIONS, &SELECTION_ICONS)
    } else {
        (&GROUPS, &ACTION_ICONS)
    };
    let stacked = selection || ui.available_width() < 82.;
    let fit = (ui.available_height()-10.) / names.len() as f32;
    let row = if stacked {fit.clamp(55., 65.)} else {fit.clamp(42., 47.)};
    let mut chosen = current;
    egui::ScrollArea::vertical()
        .id_salt(("pad-categories",page)).auto_shrink([false,false])
        .min_scrolled_height(1.).show(ui, |ui| {
            ui.add_space(5.);
            for (i, (&title, &icon)) in names.iter().zip(icons).enumerate() {
                let (_, r) = ui.allocate_space(vec2(ui.available_width(), row));
                let key = if selection {"pad-selection-group"} else {"pad-group"};
                let response = ui.interact(r, Id::new((key,i)), Sense::click());
                let active = i == current;
                if active || response.hovered() {
                    ui.painter().rect_filled(r.shrink2(vec2(6.,2.)), 6., if active {c.pink} else {c.hover});
                }
                let ink = if active {c.accent} else {c.text};
                if stacked {
                    glyph(ui, r.translate(vec2(0.,-11.)), icon, 19., ink);
                    center(ui, r.translate(vec2(0.,12.)), title, 13., c.text);
                } else {
                    glyph(ui, r.translate(vec2(-18.,0.)), icon, 18., ink);
                    center(ui, r.translate(vec2(14.,0.)), title, 14., c.text);
                }
                if response.clicked() { chosen = i; }
            }
            ui.add_space(5.);
        });
    chosen
}

impl Desk {
    pub(in crate::ui::tray) fn split_pad(&mut self, ui: &mut Ui, page: Page) {
        let c = color(ui);
        let frame = ui.available_rect_before_wrap();
        let height = if frame.height() < 360. {42.} else {50.};
        let title = cell(frame.left(), frame.top(), frame.width(), height);
        header(ui, page, &mut self.shell.tray, title);
        if !self.shell.tray.is(page) { return; }
        let selection = page == Page::Selection;
        let rail = if selection {84.} else {107.};
        let rail = (frame.width() - 226.).clamp(62., rail).min(frame.width()*0.34);
        let body = Rect::from_min_max(pos2(frame.left(),title.bottom()+1.),frame.max);
        let sidebar = cell(body.left(),body.top(),rail,body.height());
        let tint = if ui.visuals().dark_mode && c.mist.r()<50 {C::from_rgb(32,32,35)} else {c.mist};
        ui.painter().rect_filled(sidebar,egui::CornerRadius {sw:12,..Default::default()},tint);
        ui.painter().vline(sidebar.right(),sidebar.y_range(),Stroke::new(1.,c.edge));
        let mut nav = section(ui,"categories",sidebar);
        let tray = &mut self.shell.tray;
        let index = if selection {&mut tray.selection_category} else {&mut tray.category};
        let chosen = navigation(&mut nav, page, *index);
        if *index != chosen {
            *index = chosen;
            tray.submenu = None;
            tray.editing_favorites = false;
            ui.ctx().request_repaint();
        }
        let main = Rect::from_min_max(pos2(sidebar.right()+1.,body.top()),body.max);
        let mut right = section(ui,"commands",main);
        if selection {
            self.selection_body(&mut right, chosen);
        } else if chosen == 0 {
            self.favorites_body(&mut right);
        } else {
            let mut list = section(&mut right, "commands-scroll", main.shrink(6.));
            egui::ScrollArea::vertical()
                .id_salt(("pad-list",chosen)).auto_shrink([false,false])
                .min_scrolled_height(1.).show(&mut list,|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.,4.);
                    self.pad_actions(ui);
                });
        }
    }
}
