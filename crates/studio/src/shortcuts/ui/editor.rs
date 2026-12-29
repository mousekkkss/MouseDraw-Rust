use super::*;
use crate::shortcuts::{
    catalog::{self, SEARCH},
    config::{Extras, MAX_KEYS, MAX_PINS, Profile, Wheel},
};
use std::sync::LazyLock;

pub(super) fn settings(
    ui: &mut Ui,
    edit: &mut Draft,
    f: &mut Filter,
    available: &[&'static Command],
    touch: bool,
    status: &mut String,
) {
    if edit.reset || edit.restoring.is_some() {
        confirmation(ui, edit, status);
        return;
    }
    if edit.record.is_some() {
        recording(ui, edit, status);
        return;
    }
    let compact = ui.available_width() < 555.;
    let header = row(ui, 39.);
    line(ui, "preference-tabs", header, |ui| {
        for (tab, title) in [
            (Tab::Keys, "键位"),
            (Tab::Toolbar, "快捷栏"),
            (Tab::Wheel, "滚轮"),
        ] {
            if btn(ui, title, edit.tab == tab).clicked() && tab != edit.tab {
                edit.tab = tab;
                *f = Filter::default();
                status.clear();
            }
        }
        if !compact && edit.tab == Tab::Keys {
            right(ui, |ui| {
                ui.checkbox(&mut edit.keys.temporary, "长按临时切换工具");
            });
        }
    });
    match edit.tab {
        Tab::Keys => {
            let profile = row(ui, 40.);
            line(ui, "shortcut-profiles", profile, |ui| {
                for (p, short) in [(Profile::Ps, "PS"), (Profile::Csp, "CSP")] {
                    let name = if compact { short } else { p.title() };
                    if btn(ui, name, edit.keys.profile == p)
                        .on_hover_text(p.title())
                        .clicked()
                    {
                        edit.keys.profile = p;
                        f.reset();
                        status.clear();
                    }
                }
                if compact {
                    right(ui, |ui| {
                        ui.checkbox(&mut edit.keys.temporary, "长按临时切换");
                    });
                } else {
                    right(ui, |ui| {
                        if btn(ui, "重置当前方案", false).clicked() {
                            edit.reset = true;
                        }
                    });
                }
            });
            let items = list::filter_bar(ui, &edit.keys, f, available, true);
            let note_height = if compact || ui.available_height() < 160. {
                0.
            } else {
                32.
            };
            let rows_height = (ui.available_height() - note_height).max(20.);
            let area = row(ui, rows_height);
            let mut rows = section(ui, "bindings", area);
            bindings(&mut rows, edit, f, &items, touch, status);
            if note_height > 0. {
                let hint = row(ui, note_height);
                label(
                    ui,
                    hint,
                    "点击键位可以移除。数字调节不透明度，Shift 加数字调节流量或填充。空格平移，Esc 取消。",
                    12.,
                    color(ui).sub,
                );
            }
        }
        Tab::Toolbar => pins(ui, edit, f, available, status),
        Tab::Wheel => wheel(ui, &mut edit.keys.extras),
    }
}

fn confirmation(ui: &mut Ui, edit: &mut Draft, status: &mut String) {
    let command = edit.restoring.and_then(get);
    ScrollArea::vertical().id_salt("restore-prompt").show(ui,|ui|{
        ui.spacing_mut().item_spacing=vec2(6.,12.);
        ui.add_space(14.);
        if let Some(c)=command{
            ui.strong(format!("恢复「{}」的默认快捷键？",c.title));
            note(ui,"以下键位会从其他命令移回。其余键位不受影响。",false);
            for key in c.defaults(edit.keys.profile){
                if let Some(owner)=edit.keys.owner(key).filter(|old|old.code!=c.code){
                    note(ui,&format!("{}    「{}」",key,owner.title),true);
                }
            }
        } else {
            ui.strong(format!("重置 {} 方案？",edit.keys.profile.title()));
            note(ui,"将移除这个方案中的全部改键。其他方案、快捷栏和滚轮设置会保留。点击「应用」后才会写入本机。",false);
        }
        ui.horizontal(|ui|{
            if btn(ui,"保留现状",false).clicked(){
                edit.restoring=None;
                edit.reset=false;
            }
            if btn(ui,if command.is_some(){"恢复并重新分配"}else{"重置当前方案"},true).clicked(){
                if let Some(c)=command {edit.keys.restore(c);} else {edit.keys.reset();}
                edit.reset=false;
                edit.restoring=None;
                status.clear();
            }
        });
    });
}

fn bindings(
    ui: &mut Ui,
    edit: &mut Draft,
    f: &mut Filter,
    items: &[&'static Command],
    touch: bool,
    status: &mut String,
) {
    if items.is_empty() {
        note(ui, "没有匹配的命令。", false);
        return;
    }
    let compact = ui.available_width() < 510.;
    let h = if compact {
        59.
    } else if touch {
        49.
    } else {
        42.
    };
    let mut scroll = ScrollArea::vertical()
        .id_salt("key-bindings")
        .auto_shrink([false; 2]);
    if std::mem::take(&mut f.reset_scroll) {
        scroll = scroll.vertical_scroll_offset(0.);
    }
    scroll.show_rows(ui, h, items.len(), |ui, range| {
        for i in range {
            let cmd = items[i];
            let r = row(ui, h);
            let c = color(ui);
            if ui.rect_contains_pointer(r) {
                ui.painter().rect_filled(r, 0., c.mist);
            }
            let group = if compact { 0. } else { 85. };
            if !compact && (i == 0 || cmd.group != items[i - 1].group) {
                label(
                    ui,
                    cell(r.left() + 4., r.top(), group - 6., r.height()),
                    cmd.group,
                    12.,
                    c.accent,
                );
            }
            let tools = if compact { 68. } else { 76. };
            let name_w = if compact {
                r.width() - tools
            } else {
                ((r.width() - group - tools) * 0.35).max(108.)
            };
            let title = cell(
                r.left() + group + 3.,
                r.top(),
                name_w - 4.,
                if compact { 27. } else { r.height() },
            );
            let start = if compact {
                r.left() + 3.
            } else {
                title.right() + 6.
            };
            let keys = cell(
                start,
                if compact { r.top() + 26. } else { r.top() + 4. },
                r.right() - tools - start - 4.,
                if compact { 27. } else { r.height() - 8. },
            );
            let add = cell(r.right() - tools, r.center().y - 17., tools / 2. - 2., 34.);
            let reset = add.translate(vec2(tools / 2., 0.));
            let custom = edit.keys.custom(cmd.code);
            let name = ui.interact(title, ui.id().with(("set", cmd.code)), Sense::click());
            label(
                ui,
                title,
                cmd.title,
                13.,
                if name.hovered() { c.accent } else { c.text },
            );
            if custom {
                ui.painter().circle_filled(
                    pos2(title.left() - 2., title.center().y),
                    1.9,
                    c.accent,
                );
            }
            let tooltip = format!("{}    {}\n{}", cmd.id, cmd.title, cmd.name);
            let mut record = name.on_hover_text(tooltip).clicked();
            let old = edit.keys.keys(cmd);
            let mut removed = None;
            if old.is_empty() {
                label(ui, keys, "—", 12., c.sub);
            }
            let mut x = keys.left();
            for (j, key) in old.iter().enumerate() {
                let natural = key.chars().count() as f32 * 7.4 + 29.;
                let room = keys.right() - x;
                if natural > room && j > 0 {
                    let more = cell(x, keys.top(), room, keys.height());
                    center(ui, more, &format!("+{}", old.len() - j), 12., c.accent);
                    record |= ui
                        .interact(more, ui.id().with(("all", cmd.code)), Sense::click())
                        .on_hover_text(old.join("    "))
                        .clicked();
                    break;
                }
                let spare = if old.len() > j + 1 { 30. } else { 0. };
                let chip = cell(
                    x,
                    keys.top(),
                    natural.min((room - spare).max(0.)),
                    keys.height(),
                );
                let res = ui.interact(chip, ui.id().with(("remove", cmd.code, j)), Sense::click());
                ui.painter().rect(
                    chip,
                    3.,
                    if res.hovered() { c.pink } else { c.field },
                    Stroke::new(1., c.edge),
                    StrokeKind::Inside,
                );
                label(
                    ui,
                    cell(
                        chip.left() + 6.,
                        chip.top(),
                        chip.width() - 24.,
                        chip.height(),
                    ),
                    key,
                    12.,
                    c.text,
                );
                glyph(
                    ui,
                    cell(chip.right() - 18., chip.top(), 16., chip.height()),
                    Icon::X,
                    10.,
                    c.sub,
                );
                if res.on_hover_text(format!("移除 {key}")).clicked() {
                    removed = Some(key.clone());
                }
                x = chip.right() + 5.;
            }
            if let Some(k) = removed {
                edit.keys.remove(cmd, &k);
                status.clear();
            }
            record |= c
                .icon(
                    ui,
                    add,
                    &format!("为「{}」添加快捷键", cmd.title),
                    Icon::Plus,
                    17.,
                    false,
                )
                .clicked();
            if record {
                edit.record = Some(Recording::new(cmd.code, touch));
                status.clear();
            }
            if custom {
                if c.icon(
                    ui,
                    reset,
                    &format!("恢复「{}」的默认键位", cmd.title),
                    Icon::RotateCcw,
                    15.,
                    false,
                )
                .clicked()
                {
                    if cmd
                        .defaults(edit.keys.profile)
                        .iter()
                        .any(|k| edit.keys.owner(k).is_some_and(|v| v.code != cmd.code))
                    {
                        edit.restoring = Some(cmd.code);
                    } else {
                        edit.keys.restore(cmd);
                    }
                    status.clear();
                }
            } else {
                glyph(ui, reset, Icon::RotateCcw, 15., c.edge);
            }
            divider(ui, r);
        }
    });
}

static KEY_NAMES: LazyLock<Vec<String>> = LazyLock::new(|| {
    let mut names = (b'A'..=b'Z')
        .chain(b'0'..=b'9')
        .map(|k| (k as char).to_string())
        .collect::<Vec<_>>();
    names.extend((1..=24).map(|i| format!("F{i}")));
    names.extend("=-~;,./'\\[]".chars().map(|c| c.to_string()));
    names.extend(
        [
            "Tab",
            "Enter",
            "Backspace",
            "Delete",
            "CapsLock",
            "Insert",
            "Home",
            "End",
            "PageUp",
            "PageDown",
            "ArrowLeft",
            "ArrowRight",
            "ArrowUp",
            "ArrowDown",
            "NumpadAdd",
            "NumpadSubtract",
            "NumpadMultiply",
            "NumpadDivide",
            "NumpadDecimal",
            "NumpadEnter",
        ]
        .map(str::to_owned),
    );
    names.extend((0..=9).map(|i| format!("Numpad{i}")));
    names
});

fn recording(ui: &mut Ui, edit: &mut Draft, status: &mut String) {
    let Some(mut rec) = edit.record.take() else {
        return;
    };
    let Some(cmd) = get(rec.code) else {
        return;
    };
    let mut close = false;
    ScrollArea::vertical()
        .id_salt(("shortcut-recording", rec.code))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8., 10.);
            ui.add_space(7.);
            let col = color(ui);
            ui.horizontal_wrapped(|ui| {
                icon(ui, Icon::Keyboard, "录入快捷键", true, 31.);
                ui.strong(cmd.title);
                ui.weak(format!("{}    {}", cmd.id, cmd.group));
            });
            let assigned = edit.keys.keys(cmd);
            let mut drop_key = None;
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("已有  {} / {MAX_KEYS}", assigned.len()));
                for k in assigned {
                    if btn(ui, &format!("{k}  ×"), false)
                        .on_hover_text("移除这个键位")
                        .clicked()
                    {
                        drop_key = Some(k.clone());
                    }
                }
            });
            if let Some(key) = drop_key {
                edit.keys.remove(cmd, &key);
                status.clear();
            }
            let head = row(ui, 49.);
            ui.painter().rect(
                head,
                4.,
                col.pink,
                Stroke::new(1., col.accent),
                StrokeKind::Inside,
            );
            center(
                ui,
                head,
                if rec.captured.is_empty() {
                    "请按下快捷键"
                } else {
                    &rec.captured
                },
                15.,
                col.accent,
            );
            ui.checkbox(&mut rec.touch, "在屏幕上选择按键");
            if rec.touch {
                let mut changed = false;
                ui.horizontal_wrapped(|ui| {
                    let m = &mut rec.modifiers;
                    if btn(ui, "Ctrl", m.ctrl || m.command || m.mac_cmd).clicked() {
                        m.ctrl = !(m.ctrl || m.command || m.mac_cmd);
                        m.command = false;
                        m.mac_cmd = false;
                        changed = true;
                    }
                    if btn(ui, "Alt", m.alt).clicked() {
                        m.alt = !m.alt;
                        changed = true;
                    }
                    if btn(ui, "Shift", m.shift).clicked() {
                        m.shift = !m.shift;
                        changed = true;
                    }
                    egui::ComboBox::from_id_salt("virtual-key")
                        .selected_text(if rec.key.is_empty() {
                            "选择按键"
                        } else {
                            rec.key.as_str()
                        })
                        .width(137.)
                        .show_ui(ui, |ui| {
                            for key in KEY_NAMES.iter() {
                                if ui.selectable_label(rec.key == *key, key).clicked() {
                                    rec.key.clone_from(key);
                                    changed = true;
                                }
                            }
                        });
                });
                if changed && !rec.key.is_empty() {
                    rec.captured = catalog::chord(&rec.key, rec.modifiers);
                    status.clear();
                }
            }
            let owner = edit
                .keys
                .owner(&rec.captured)
                .filter(|c| c.code != cmd.code);
            if let Some(old) = owner {
                note(
                    ui,
                    &format!(
                        "「{}」正在使用 {}。重新分配后，这个键位将从原命令中移除。",
                        old.title, rec.captured
                    ),
                    true,
                );
            } else if rec.captured == SEARCH {
                note(
                    ui,
                    "这个组合键会覆盖命令搜索入口，仍可从快捷操作面板打开搜索。",
                    true,
                );
            } else if rec
                .captured
                .rsplit('+')
                .next()
                .is_some_and(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_digit())
                && !rec.captured.contains("Ctrl+")
                && !rec.captured.contains("Alt+")
            {
                note(ui, "此键会优先执行命令，覆盖相应的数字调节功能。", true);
            }
            ui.horizontal_wrapped(|ui| {
                if btn(ui, "取消录入", false).clicked() {
                    close = true;
                }
                ui.add_enabled_ui(!rec.captured.is_empty(), |ui| {
                    if btn(
                        ui,
                        if owner.is_some() {
                            "重新分配"
                        } else {
                            "使用此键"
                        },
                        true,
                    )
                    .clicked()
                    {
                        match edit.keys.assign(cmd, &rec.captured) {
                            Ok(()) => {
                                close = true;
                                status.clear();
                            }
                            Err(why) => *status = why,
                        }
                    }
                });
            });
            note(
                ui,
                "Esc 退出录入。空格保留给平移画布。修改在点击「应用」后生效。",
                false,
            );
        });
    if !close {
        edit.record = Some(rec);
    }
}

fn pins(
    ui: &mut Ui,
    edit: &mut Draft,
    f: &mut Filter,
    available: &[&'static Command],
    status: &mut String,
) {
    let toggle = row(ui, 36.);
    line(ui, "enable-pins", toggle, |ui| {
        ui.checkbox(&mut edit.keys.extras.show_pins, "在工具栏显示固定操作");
        if toggle.width() > 320. {
            right(ui, |ui| {
                ui.weak(format!("{} / {MAX_PINS}", edit.keys.extras.pins.len()));
            });
        }
    });
    let mut items = list::filter_bar(ui, &edit.keys, f, available, false);
    let positions = &edit.keys.extras.pins;
    items.sort_by_key(|c| {
        positions
            .iter()
            .position(|v| *v == c.code)
            .unwrap_or(usize::MAX)
    });
    let mut scroll = ScrollArea::vertical()
        .id_salt("pin-list")
        .auto_shrink([false; 2]);
    if std::mem::take(&mut f.reset_scroll) {
        scroll = scroll.vertical_scroll_offset(0.);
    }
    if items.is_empty() {
        note(ui, "没有匹配的命令。", false);
        return;
    }
    scroll.show_rows(ui, 43., items.len(), |ui, range| {
        let c = color(ui);
        for i in range {
            let item = items[i];
            let r = row(ui, 43.);
            let pins = &mut edit.keys.extras.pins;
            let pinned = pins.iter().position(|v| *v == item.code);
            glyph(
                ui,
                cell(r.left(), r.top(), 28., 43.),
                symbol(item.code),
                16.,
                if pinned.is_some() { c.accent } else { c.sub },
            );
            label(
                ui,
                cell(r.left() + 33., r.top(), r.width() - 149., 43.),
                item.title,
                13.,
                c.text,
            );
            let ctrl = |i: f32| cell(r.right() - 36. * i, r.top() + 4., 34., 35.);
            if let Some(ix) = pinned {
                if ix > 0
                    && c.icon(
                        ui,
                        ctrl(3.),
                        &format!("上移 {}", item.title),
                        Icon::ArrowUp,
                        15.,
                        false,
                    )
                    .clicked()
                {
                    pins.swap(ix - 1, ix);
                }
                if ix + 1 < pins.len()
                    && c.icon(
                        ui,
                        ctrl(2.),
                        &format!("下移 {}", item.title),
                        Icon::ArrowDown,
                        15.,
                        false,
                    )
                    .clicked()
                {
                    pins.swap(ix, ix + 1);
                }
            }
            let tip = if pinned.is_some() {
                "取消固定"
            } else {
                "固定"
            };
            if c.icon(
                ui,
                ctrl(1.),
                &format!("{tip} {}", item.title),
                Icon::Pin,
                16.,
                pinned.is_some(),
            )
            .clicked()
            {
                *status = edit.keys.pin(item.code).err().unwrap_or_default();
            }
            divider(ui, r);
        }
    });
}

fn wheel(ui: &mut Ui, extras: &mut Extras) {
    ScrollArea::vertical().id_salt("wheel-settings").show(ui,|ui|{
        ui.spacing_mut().item_spacing=vec2(7.,9.);
        ui.add_space(9.);
        ui.strong("画布滚轮");
        note(ui,"滚轮在画布上以光标所在位置为中心，在列表上仍用于滚动。画笔按下或手势进行中不会改变视图。",false);
        for (i,name) in ["滚轮","Alt + 滚轮","Ctrl + 滚轮","Shift + 滚轮"].iter().enumerate(){
            ui.horizontal_wrapped(|ui|{
                ui.add_sized(vec2(108.,31.),egui::Label::new(*name));
                egui::ComboBox::from_id_salt(("wheel",i))
                    .selected_text(extras.wheel[i].label()).width(136.)
                    .show_ui(ui,|ui|{
                        for action in Wheel::ALL {
                            ui.selectable_value(&mut extras.wheel[i],action,action.label());
                        }
                    });
            });
        }
        if btn(ui,"恢复默认滚轮",false).clicked(){extras.wheel=Extras::default().wheel;}
    });
}

pub(super) fn footer(
    ui: &mut Ui,
    edit: &mut Draft,
    action: &mut Action,
    _f: &mut Filter,
    _status: &mut String,
) {
    if edit.record.is_some() || edit.restoring.is_some() || edit.reset {
        right(ui, |ui| {
            if btn(ui, "返回", false).clicked() {
                *action = Action::Cancel;
            }
        });
        return;
    }
    let width = ui.available_width();
    if icon(ui, Icon::Upload, "导入键位", false, 30.).clicked() {
        *action = Action::Import;
    }
    if icon(ui, Icon::Download, "导出键位", false, 30.).clicked() {
        *action = Action::Export;
    }
    if width < 555.
        && edit.tab == Tab::Keys
        && icon(ui, Icon::RotateCcw, "重置当前方案", false, 30.).clicked()
    {
        edit.reset = true;
    }
    if edit.tab == Tab::Toolbar && width > 315. && btn(ui, "恢复快捷栏", false).clicked() {
        edit.keys.extras.pins = Extras::default().pins;
        edit.keys.extras.show_pins = false;
    }
    right(ui, |ui| {
        if btn(ui, "应用", true).clicked() {
            *action = Action::Apply;
        }
        if btn(ui, "取消", false).clicked() {
            *action = Action::Cancel;
        }
    });
}
