use super::*;
use crate::shortcuts::{catalog::query, config::Profile};

fn groups(available: &[&'static Command]) -> Vec<&'static str> {
    let mut groups = Vec::new();
    for c in available {
        if !groups.contains(&c.group) {
            groups.push(c.group);
        }
    }
    groups
}

pub(super) fn matches(c: &'static Command, keys: &Bindings, filter: &Filter, search: &str) -> bool {
    let in_group = match filter.group.as_str() {
        "" | "全部" => true,
        "已自定义" => keys.custom(c.code),
        "未设置" => keys.keys(c).is_empty(),
        g => g == c.group,
    };
    in_group && c.matches(search, keys.keys(c))
}

pub(super) fn filter_bar(
    ui: &mut Ui,
    keys: &Bindings,
    filter: &mut Filter,
    available: &[&'static Command],
    settings: bool,
) -> Vec<&'static Command> {
    let field = row(ui, 43.);
    let wide = field.width() > 440.;
    let category = if wide {
        (field.width() * 0.22).clamp(122., 196.)
    } else {
        88.
    };
    let count_width = if wide { 85. } else { 0. };
    let selector = cell(field.left(), field.top() + 5., category, 33.);
    line(ui, "shortcut-group", selector, |ui| {
        ui.spacing_mut().interact_size.y = 32.;
        let current = if filter.group.is_empty() {
            "全部"
        } else {
            filter.group.as_str()
        };
        let mut groups = groups(available);
        groups.insert(0, "全部");
        if settings {
            groups.extend(["已自定义", "未设置"]);
        }
        egui::ComboBox::from_id_salt("group")
            .selected_text(current)
            .width((category - 2.).max(1.))
            .show_ui(ui, |ui| {
                for g in groups {
                    if ui
                        .selectable_label(
                            filter.group == g || g == "全部" && filter.group.is_empty(),
                            g,
                        )
                        .clicked()
                    {
                        filter.group = g.into();
                        filter.reset();
                    }
                }
            });
    });
    let c = color(ui);
    let search = cell(
        selector.right() + 8.,
        selector.top(),
        field.width() - category - count_width - 8.,
        33.,
    );
    c.field(ui, search);
    glyph(
        ui,
        cell(search.left() + 4., search.top(), 23., 33.),
        Icon::Search,
        16.,
        c.sub,
    );
    let typed = cell(search.left() + 29., search.top(), search.width() - 55., 33.);
    line(ui, "shortcut-query", typed, |ui| {
        let input = ui.add_sized(
            typed.size(),
            egui::TextEdit::singleline(&mut filter.text)
                .id_salt("search")
                .frame(false)
                .char_limit(120)
                .hint_text("搜索命令、工具或快捷键"),
        );
        if std::mem::take(&mut filter.focus) {
            input.request_focus();
        }
        if input.changed() {
            filter.reset();
        }
    });
    if !filter.text.is_empty()
        && c.icon(
            ui,
            cell(search.right() - 26., search.top(), 26., 33.),
            "清除搜索",
            Icon::X,
            14.,
            false,
        )
        .clicked()
    {
        filter.text.clear();
        filter.focus = true;
        filter.reset();
    }
    let q = query(&filter.text);
    let items = available
        .iter()
        .copied()
        .filter(|cmd| matches(cmd, keys, filter, &q))
        .collect::<Vec<_>>();
    if wide {
        end(
            ui,
            cell(search.right(), search.top(), count_width, 33.),
            &format!("{} / {}", items.len(), available.len()),
            12.,
            c.sub,
        );
    }
    items
}

fn shortcut_text(keys: &Bindings, c: &'static Command) -> String {
    let values = keys.keys(c);
    if values.is_empty() {
        "未设置".into()
    } else {
        values.join("   ")
    }
}

fn entry(
    ui: &mut Ui,
    r: Rect,
    c: &'static Command,
    keys: &Bindings,
    selected: bool,
    manual: bool,
) -> bool {
    let id = ui.id().with(("entry", c.code));
    let response = ui.interact(r, id, Sense::click());
    let col = color(ui);
    if selected || response.hovered() {
        ui.painter()
            .rect_filled(r, 4., if selected { col.pink } else { col.hover });
    }
    let ink = if selected { col.accent } else { col.text };
    let compact = r.width() < 430.;
    let binding = shortcut_text(keys, c);
    if !compact {
        let group_width = if r.width() > 540. { 92. } else { 74. };
        let keys_width = (r.width() * 0.34).min(250.);
        glyph(
            ui,
            cell(r.left() + 4., r.top(), 25., r.height()),
            symbol(c.code),
            15.,
            ink,
        );
        label(
            ui,
            cell(r.left() + 33., r.top(), group_width - 5., r.height()),
            c.group,
            12.,
            col.sub,
        );
        label(
            ui,
            cell(
                r.left() + 33. + group_width,
                r.top(),
                r.width() - 39. - group_width - keys_width,
                r.height(),
            ),
            c.title,
            13.5,
            ink,
        );
        end(
            ui,
            cell(
                r.right() - keys_width,
                r.top(),
                keys_width - 10.,
                r.height(),
            ),
            &binding,
            12.,
            if manual { col.accent } else { col.sub },
        );
    } else {
        label(
            ui,
            cell(r.left() + 6., r.top() + 1., r.width() - 12., 22.),
            c.title,
            13.,
            ink,
        );
        label(
            ui,
            cell(r.left() + 6., r.top() + 21., r.width() - 12., 20.),
            &format!("{}    {}", c.group, binding),
            11.5,
            col.sub,
        );
    }
    divider(ui, r);
    response
        .on_hover_text(format!(
            "{}    {}\n{}    {}  {}",
            c.id,
            c.title,
            binding,
            c.name,
            if manual { "点击修改键位" } else { "" }
        ))
        .clicked()
}

pub(super) fn search(
    ui: &mut Ui,
    keys: &Bindings,
    f: &mut Filter,
    available: &[&'static Command],
    action: &mut Action,
) {
    let items = filter_bar(ui, keys, f, available, false);
    let n = items.len();
    let delta = std::mem::take(&mut f.delta);
    let activate = std::mem::take(&mut f.activate);
    if n == 0 {
        note(ui, "这里没有匹配的命令。试试名称、键位或命令编号。", false);
        return;
    }
    f.selected = (f.selected.min(n - 1) as i64 + i64::from(delta)).rem_euclid(n as i64) as usize;
    if activate {
        *action = Action::Run(items[f.selected].code);
    }
    let h = if ui.available_width() > 450. {
        39.
    } else {
        46.
    };
    let mut scroll = ScrollArea::vertical()
        .id_salt("search-commands")
        .auto_shrink([false; 2]);
    if delta != 0 {
        scroll = scroll
            .vertical_scroll_offset((h * f.selected as f32 - ui.available_height() * 0.45).max(0.));
    } else if std::mem::take(&mut f.reset_scroll) {
        scroll = scroll.vertical_scroll_offset(0.);
    }
    scroll.show_rows(ui, h, n, |ui, rows| {
        for i in rows {
            let r = row(ui, h);
            if entry(ui, r, items[i], keys, f.selected == i, false) {
                *action = Action::Run(items[i].code);
            }
        }
    });
}

pub(super) fn manual(
    ui: &mut Ui,
    keys: &Bindings,
    f: &mut Filter,
    available: &[&'static Command],
    action: &mut Action,
) {
    let compact = ui.available_width() < 550.;
    let items = filter_bar(ui, keys, f, available, false);
    let mut scroll = ScrollArea::vertical()
        .id_salt("shortcut-reference")
        .auto_shrink([false; 2]);
    if std::mem::take(&mut f.reset_scroll) {
        scroll = scroll.vertical_scroll_offset(0.);
    }
    scroll.show(ui,|ui|{
        ui.set_width(ui.available_width());
        if f.text.is_empty() && matches!(f.group.as_str(),""|"全部"){
            ui.add_space(7.);
            ui.strong("平板操作");
            ui.add_space(6.);
            note(ui,"双指捏合、旋转或平移画布。双指轻点撤销，三指轻点重做。长按取色和四指轻点切换专注模式可在「笔与触摸」中设置。",false);
            ui.add_space(12.);
            ui.strong("键盘与鼠标");
            ui.add_space(6.);
            note(ui,"按住空格拖动或按中键平移。Alt 单击取色。数字调节不透明度或涂抹强度，Shift 配合数字调节流量。单按 0 为 100%，在 700 毫秒内连按两位可精确输入百分比。",false);
            ui.add_space(6.);
            if keys.temporary{
                note(ui,"短按工具键切换。按住 390 毫秒或按住时绘制一笔，松开恢复原工具。",false);
            }
            ui.add_space(6.);
            note(ui,&format!("滚轮{}，Alt 配合滚轮{}。在「快捷键设置」中可调整滚轮和快捷栏。",keys.extras.wheel[0].label(),keys.extras.wheel[1].label()),false);
            ui.add_space(12.);
        }
        ui.strong(format!("当前键位  ·  {}",keys.profile.title()));
        ui.add_space(4.);
        note(ui,"点击命令即可设置快捷键。列表只显示当前工作台支持的操作。",false);
        ui.add_space(6.);
        if items.is_empty(){note(ui,"没有匹配的操作。",false);}
        // Skip offscreen content but retain the full scroll range, including
        // the help text above the command table.
        let h=if compact{46.}else{40.};
        let top=ui.cursor().top();
        let clip=ui.clip_rect();
        let first=((clip.top()-top)/h).floor().max(0.) as usize;
        let last=(((clip.bottom()-top)/h).ceil().max(0.) as usize).min(items.len());
        ui.add_space(first.min(items.len()) as f32*h);
        for cmd in items.iter().take(last).skip(first){
            let r=row(ui,h);
            if entry(ui,r,cmd,keys,false,true){*action=Action::Settings(Some(cmd.code));}
        }
        ui.add_space(items.len().saturating_sub(last.max(first)) as f32*h);
        if !compact {
            ui.add_space(8.);
            note(ui,&format!("需要切换到 {} 键位时，请在设置里选择方案并点击「应用」。",
                if keys.profile==Profile::Ps{Profile::Csp.title()}else{Profile::Ps.title()}),false);
        }
    });
}

fn common(keys: &Bindings, available: &[&'static Command]) -> Vec<&'static Command> {
    let mut items = Vec::new();
    for code in keys.extras.pins.iter().copied().chain([
        1, 3, 6, 9, 7, 8, 10, 60, 61, 406, 292, 295, 379, 110, 115, 163, 235, 22, 23, 24, 25,
    ]) {
        if let Some(c) = available.iter().copied().find(|c| c.code == code)
            && !items.iter().any(|old: &&Command| old.code == code)
        {
            items.push(c);
        }
    }
    items
}

pub(super) fn quick(
    ui: &mut Ui,
    keys: &Bindings,
    f: &mut Filter,
    available: &[&'static Command],
    action: &mut Action,
) {
    let mut tabs = groups(available);
    tabs.insert(0, "常用");
    let mut scroll = ScrollArea::vertical()
        .id_salt("quick-actions")
        .auto_shrink([false; 2]);
    if std::mem::take(&mut f.reset_scroll) {
        scroll = scroll.vertical_scroll_offset(0.);
    }
    scroll.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4., 4.);
            for name in tabs {
                let text = if name == "工具与窗口" {
                    "窗口"
                } else {
                    name
                };
                if btn(ui, text, f.group == name).clicked() {
                    f.group = name.into();
                    f.reset();
                }
            }
        });
        ui.add_space(7.);
        let rule = row(ui, 1.);
        divider(ui, rule);
        let items = if f.group == "常用" {
            common(keys, available)
        } else {
            available
                .iter()
                .copied()
                .filter(|c| c.group == f.group)
                .collect()
        };
        let n = if ui.available_width() > 265. { 2 } else { 1 };
        for pair in items.chunks(n) {
            let line = row(ui, 44.);
            let width = line.width() / n as f32;
            for (i, c) in pair.iter().enumerate() {
                let r = cell(
                    line.left() + i as f32 * width,
                    line.top() + 2.,
                    width - 2.,
                    40.,
                );
                let response = ui.interact(r, ui.id().with(("run", c.code)), Sense::click());
                let col = color(ui);
                if response.hovered() || response.is_pointer_button_down_on() {
                    ui.painter().rect_filled(r, 5., col.hover);
                }
                glyph(
                    ui,
                    cell(r.left() + 3., r.top(), 23., r.height()),
                    symbol(c.code),
                    15.,
                    col.sub,
                );
                label(
                    ui,
                    cell(r.left() + 26., r.top(), r.width() - 29., r.height()),
                    c.title,
                    12.5,
                    col.text,
                );
                if response
                    .on_hover_text(format!("{}    {}", c.title, shortcut_text(keys, c)))
                    .clicked()
                {
                    *action = Action::Run(c.code);
                }
            }
        }
    });
}
