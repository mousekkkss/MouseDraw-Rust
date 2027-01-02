//! Tablet favorites store command identities, never indices into a translated menu.
use super::*;
use Icon as I;

// The high half of the key space is local to this list. These keys are
// never passed to the command dispatcher or interpreted as shortcuts.
const REFERENCE: u16 = 0x8000;
const DEFAULTS: &[u16] = &[1, 6, 3, REFERENCE, 61, 62, 110, 9];
const fn cmd(id: u16, title: &'static str, icon: Icon) -> (u16, Entry) {
    (id, Entry::cmd(title, icon, id))
}
const CATALOG: &[(u16, Entry)] = &[
    cmd(1, "新建工程", I::FilePlus2),
    cmd(6, "保存工程", I::Save),
    cmd(3, "置入图像", I::ImagePlus),
    (REFERENCE, E::new("参考图", I::Images, Action::Reference)),
    cmd(61, "画布大小", I::Crop),
    cmd(62, "裁剪与拉直", I::Crop),
    cmd(110, "新建图层", I::Layers),
    cmd(9, "导出作品", I::Download),
    cmd(7, "工程另存为", I::Copy),
    cmd(8, "保存副本到设备", I::Copy),
    (0x8001, E::new("批量导出", I::Images, Action::Export("batchExport"))),
    (0x8002, E::new("导出首选项", I::Settings2, Action::Export("exportSettings"))),
    (0x8003, E::new("另存内嵌原件", I::Download, Action::Export("sourceOriginal"))),
    cmd(66, "切片与导出", I::Grid),
    (0x8004, E::new("历史版本", I::History, Action::Versions)),
    cmd(10, "PSD 往返编辑", I::ArrowLeftRight),
    cmd(406, "图层复合", I::Layers),
    cmd(292, "新建矢量图层", I::PenTool),
    cmd(295, "矢量线设置…", I::PenTool),
    cmd(288, "钢笔", I::PenTool),
    cmd(379, "混色…", I::Palette),
    cmd(296, "仿制源…", I::Copy),
    cmd(317, "历史与快照", I::History),
    cmd(401, "动作面板", I::Images),
    cmd(397, "色彩管理与校样…", I::Palette),
    cmd(405, "批处理…", I::Layers),
    cmd(169, "管理画板", I::Crop),
    cmd(354, "通道与直方图", I::Layers),
    cmd(413, "路径…", I::PenTool),
    cmd(230, "尺规与透视…", I::Grid),
    cmd(225, "标尺与参考线", I::Ruler),
    cmd(170, "来自图层的图框", I::Layers),
    cmd(285, "矢量钢笔", I::PenTool),
    (0x8005, E::new("素材库", I::LibraryBig, Action::Materials)),
    cmd(22, "局域网同步", I::FolderSync),
    cmd(116, "清除图层", I::BrushCleaning),
    cmd(23, "工作台设置", I::Settings2),
    cmd(12, "关闭工程", I::X),
    (0x8006, E::new("搜索命令", I::Search, Action::Shortcuts)),
    (0x8007, E::new("工具箱", I::LayoutGrid, Action::Page(Page::Tools))),
    (0x8008, E::new("选区工具", I::Lasso, Action::Page(Page::Selection))),
    (0x8009, E::new("自由变换", I::MousePointer2, Action::Transform)),
    cmd(319, "滤镜", I::SlidersHorizontal),
    (0x800a, E::new("画布视图", I::Maximize, Action::Page(Page::View))),
    cmd(318, "NovelAI", I::Sparkles),
    cmd(347, "精修框", I::ScanLine),
    (0x800b, E::new("界面布局", I::Tablet, Action::Layout)),
    cmd(313, "笔刷设置", I::Settings2),
    (0x800c, E::new("创作浮条", I::DraftingCompass, Action::Creative)),
    (0x800d, E::new("工具条移到右侧", I::ArrowLeftRight, Action::TraySide)),
    (0x800e, E::new("显示底栏", I::PanelRight, Action::ToggleFooter)),
];

fn item(key: u16) -> Option<Entry> {
    CATALOG.iter().find(|row| row.0 == key).map(|row| row.1)
}

fn ordered(stored: &[u16]) -> Vec<u16> {
    let mut order = Vec::with_capacity(stored.len().max(DEFAULTS.len()).min(CATALOG.len()));
    for &key in stored {
        if item(key).is_some() && !order.contains(&key) {
            order.push(key);
        }
    }
    if order.is_empty() { order.extend_from_slice(DEFAULTS); }
    order
}

fn title_icon(ui: &Ui, area: Rect, title: &str, icon: Icon, ink: C) {
    let wide = area.width() >= 181.;
    let icon_x = if wide { 33. } else { 22. };
    let text_x = if wide { 64. } else { 43. };
    let left = area.left() + text_x;
    let slot = cell(area.left()+icon_x-10., area.top(), 20., area.height());
    glyph(ui, slot, icon, if wide { 20. } else { 18. }, ink);
    let size = ((area.right()-left-4.) / title.chars().count().max(1) as f32)
        .clamp(10., if wide { 15. } else { 13. });
    label(ui, cell(left, area.top(), area.right()-left-3., area.height()), title, size, ink);
}

fn grip(ui: &Ui, r: Rect, ink: C) {
    for x in [-3., 3.] {
        for y in [-5., 0., 5.] {
            ui.painter().circle_filled(r.center()+vec2(x,y), 1.45, ink);
        }
    }
}

impl Desk {
    pub(super) fn favorites_body(&mut self, ui: &mut Ui) {
        let bounds = ui.available_rect_before_wrap();
        let c = color(ui);
        let editing = self.shell.tray.editing_favorites;
        let foot_h = (bounds.height()*0.12).clamp(42., 55.).min(bounds.height());
        let foot = cell(bounds.left(), bounds.bottom()-foot_h, bounds.width(), foot_h);
        let view = Rect::from_min_max(bounds.min, foot.right_top());
        let mut body = section(ui, "favorites-list", view);
        let mut order = ordered(&self.shell.options.pad_favorites);
        let mut changed = false;
        let mut run = None;
        let height = ((view.height()-8.)/8.).clamp(44., 52.);
        egui::ScrollArea::vertical().id_salt(("pad-favorites",editing))
            .max_height(view.height()).min_scrolled_height(0.).auto_shrink([false,false])
            .animated(false).show(&mut body, |ui| {
                let custom;
                let rows = if editing { CATALOG }
                    else if order == DEFAULTS { &CATALOG[..DEFAULTS.len()] }
                    else {
                        custom = order.iter().filter_map(|&k| item(k).map(|e| (k,e))).collect::<Vec<_>>();
                        custom.as_slice()
                    };
                let n = rows.len();
                let (_,list) = ui.allocate_space(vec2(ui.available_width(), height*n as f32+8.));
                let row = |i:usize| cell(list.left(), list.top()+4.+i as f32*height, list.width(), height);
                let mut moving = None;
                for (i, &(key, mut entry)) in rows.iter().enumerate() {
                    if matches!(entry.action, Action::TraySide) && self.slider_right() {
                        entry.title = "工具条移到左侧";
                    } else if matches!(entry.action, Action::ToggleFooter) && self.shell.options.footer {
                        entry.title = "隐藏底栏";
                    }
                    let r = row(i);
                    let handle = cell(r.right()-44., r.top(), 42., height);
                    let main = Rect::from_min_max(r.min, handle.left_bottom());
                    let hit = if editing {
                        ui.interact(r, Id::new(("pad-favorite-toggle",key)), Sense::click())
                    } else {
                        ui.interact(main, Id::new(("pad-action",key)), Sense::click())
                    };
                    let selected = order.contains(&key);
                    let enabled = editing || (entry.enabled(self) && match entry.action {
                        Action::Export("sourceOriginal") => self.has_embedded_source(),
                        Action::TraySide | Action::ToggleFooter => self.shell.active_layout != Mode::Sketch,
                        Action::Creative => matches!(self.shell.active_layout, Mode::Tablet | Mode::Sketch),
                        _ => true,
                    });
                    let active = if editing { selected } else { enabled && entry.active(self) };
                    let ink = if !enabled { c.grip } else if active { c.accent } else { c.text };
                    let visible = ui.is_rect_visible(r);
                    if visible {
                        let bg = r.shrink2(vec2(6.,2.));
                        if enabled && (active || hit.hovered() || hit.is_pointer_button_down_on()) {
                            ui.painter().rect_filled(bg, 6., if active { c.pink } else { c.hover });
                        }
                        title_icon(ui, main, entry.title, entry.icon, ink);
                    }
                    if editing {
                        if visible { glyph(ui, handle, if selected { I::Minus } else { I::Plus }, 17., ink); }
                        if hit.clicked() {
                            if !selected { order.push(key); changed = true; }
                            else if order.len() > 1 { order.retain(|&k| k != key); changed = true; }
                            else { self.message = "请至少保留一项常用操作".into(); }
                        }
                    } else {
                        let drag = ui.interact(handle, Id::new(("pad-grip",key)), Sense::drag());
                        if visible { grip(ui, handle, if drag.dragged() { c.accent } else { c.sub }); }
                        if (drag.dragged() || drag.drag_stopped())
                            && let Some(p) = drag.interact_pointer_pos()
                            && view.contains(p) && ui.input(|input| input.focused)
                        {
                            let to = (((p.y-row(0).top())/height).floor() as usize).min(n-1);
                            moving = Some((i, to, p, drag.drag_stopped(), entry));
                        }
                        if enabled && hit.clicked() { run = Some(entry.action); }
                    }
                }
                if let Some((from, to, p, release, entry)) = moving {
                    // Never persist a partial drag. A cancelled contact moves
                    // outside the viewport and leaves the original order intact.
                    if release {
                        if from != to {
                            let key = order.remove(from);
                            order.insert(to, key);
                            changed = true;
                        }
                    } else {
                        let dest = row(to).shrink2(vec2(6.,2.));
                        let y = if to > from { dest.bottom() } else { dest.top() };
                        let ghost = row(from).translate(vec2(0.,p.y-row(from).center().y)).shrink2(vec2(6.,2.));
                        ui.painter().rect_filled(ghost, 6., c.pink);
                        title_icon(ui, ghost, entry.title, entry.icon, c.accent);
                        ui.painter().hline(dest.x_range(),y,Stroke::new(2.,c.accent));
                        let step = if p.y < view.top()+24. && list.top() < view.top() { 1. }
                            else if p.y > view.bottom()-24. && list.bottom() > view.bottom() { -1. }
                            else { 0. };
                        if step != 0. {
                            ui.scroll_with_delta(vec2(0.,step * 380. * ui.input(|i| i.stable_dt.min(0.05))));
                            ui.ctx().request_repaint();
                        }
                    }
                }
            });
        if changed {
            self.shell.options.pad_favorites = order;
            ui.ctx().request_repaint();
        }
        ui.painter().hline(foot.shrink(10.).x_range(), foot.top(), Stroke::new(1., c.edge));
        let mut edit = foot;
        if editing {
            let reset = cell(foot.left(),foot.top(),foot.width()*0.56,foot.height());
            edit.min.x = reset.right();
            center(ui, reset, "恢复默认", 13., c.text);
            if ui.interact(reset,Id::new("pad-reset-favorites"),Sense::click()).clicked() {
                self.shell.options.pad_favorites.clear();
                ui.ctx().request_repaint();
            }
            center(ui, edit, "完成", 14., c.accent);
        } else {
            title_icon(ui, edit, "编辑常用", I::Pencil, c.text);
        }
        if ui.interact(edit,Id::new("pad-edit-favorites"),Sense::click()).clicked() {
            self.shell.tray.editing_favorites = !editing;
            ui.ctx().request_repaint();
        }
        if let Some(action) = run { self.tray_run(action); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, Phase, Pointer, Source};
    use std::time::Duration;

    #[test]
    fn old_preferences_use_the_eight_defaults_and_custom_order_survives_reload() {
        let mut options: crate::shell::Options = serde_json::from_str("{}").unwrap();
        assert_eq!(ordered(&options.pad_favorites), DEFAULTS);
        let keys: Vec<_> = CATALOG.iter().map(|row| row.0).collect();
        assert_eq!(&keys[..8], DEFAULTS);
        assert_eq!(ordered(&keys), keys);
        assert!(keys.len() <= 64);
        assert_eq!(ordered(&[0, u16::MAX]), DEFAULTS);
        options.pad_favorites = ordered(&[110, 6, 110, REFERENCE, 0, 22]);
        let saved = serde_json::to_vec(&options).unwrap();
        let restored: crate::shell::Options = serde_json::from_slice(&saved).unwrap();
        assert_eq!(restored.validated().pad_favorites, [110, 6, REFERENCE, 22]);
    }

    fn frame(d: &mut Desk) {
        let _ = d.run(Duration::from_secs_f64(d.now + 1. / 60.));
    }

    fn point(d: &mut Desk, pos: Pos2, phase: Phase) {
        d.event(Event::Pointer(Pointer {
            source: Source::Finger, phase, id: 7, x: pos.x*d.ppp, y: pos.y*d.ppp,
            time_us: (d.now*1e6) as u64, buttons: u32::from(phase != Phase::Up),
            tilt_x: 0., tilt_y: 0., azimuth: 0., pressure: 1.,
        }));
        frame(d);
    }

    fn tap(d: &mut Desk, id: Id) {
        let area = d.context.read_response(id).unwrap().interact_rect;
        assert!(area.is_positive());
        point(d, area.center(), Phase::Down);
        point(d, area.center(), Phase::Up);
        for _ in 0..3 { frame(d); }
    }

    #[test]
    fn tablet_drag_only_commits_on_release_and_editing_never_runs_a_command() {
        let mut d = Desk::new(Default::default(), true, None);
        d.size = [1280,800];
        d.choose_layout(Mode::Tablet);
        for _ in 0..4 { frame(&mut d); }
        d.toggle_tray(Page::Actions);
        for _ in 0..4 { frame(&mut d); }
        let before = d.editor.revision();
        let handle = |code: u16| d.context.read_response(Id::new(("pad-grip",code))).unwrap().interact_rect.center();
        let (a, b) = (handle(1), handle(3));
        point(&mut d, a, Phase::Down);
        point(&mut d, b, Phase::Move);
        assert!(d.shell.options.pad_favorites.is_empty());
        point(&mut d, b, Phase::Up);
        for _ in 0..3 { frame(&mut d); }
        assert_eq!(&d.shell.options.pad_favorites[..3], &[6,3,1]);
        tap(&mut d, Id::new("pad-edit-favorites"));
        tap(&mut d, Id::new(("pad-favorite-toggle", 1u16)));
        assert!(!d.shell.options.pad_favorites.contains(&1));
        tap(&mut d, Id::new("pad-reset-favorites"));
        tap(&mut d, Id::new("pad-edit-favorites"));
        assert_eq!(ordered(&d.shell.options.pad_favorites), DEFAULTS);
        assert!(d.shell.tray.is(Page::Actions));
        assert!(!d.shell.tray.editing_favorites);
        assert!(d.projects.new_dialog.is_none());
        assert_eq!(d.editor.revision(), before);
    }
}
