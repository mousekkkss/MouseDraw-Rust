//! Explicit replacements for symbolic Painter resources. A binding is
//! temporary and local to the selected brush. Its saved copy contains only
//! the chosen plane(s), never a path, catalogue ID, or another preset.
use super::*;
use mousedraw_ink::Texture;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Plane {
    Tip,
    Paper,
}
impl Plane {
    fn label(self) -> &'static str {
        match self {
            Self::Tip => "笔尖",
            Self::Paper => "纸纹",
        }
    }
    fn image(self, b: &Brush) -> Option<&Texture> {
        // Do not silently take the first image of an animated brush or
        // turn an already approximated procedural mask into a fixed tip.
        match self {
            Self::Tip if b.sequence.is_none() => b.tip.as_ref(),
            Self::Tip => None,
            Self::Paper => b.texture.as_ref(),
        }.filter(|t| !t.is_generated())
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Choice {
    key: String,
    plane: Plane,
}

#[derive(Default)]
pub(crate) struct Binding {
    source: String,
    name: String,
    head: Option<Choice>,
    paper: Option<Choice>,
    choosing: Option<Plane>,
    search: String,
    page: usize,
}

impl Binding {
    fn selected(&self, p: Plane) -> &Option<Choice> {
        match p {
            Plane::Tip => &self.head,
            Plane::Paper => &self.paper,
        }
    }
    fn set(&mut self, p: Plane, value: Option<Choice>) {
        match p {
            Plane::Tip => self.head = value,
            Plane::Paper => self.paper = value,
        }
        self.choosing = None;
    }
}

fn resource(item: &Item, from: Plane, target: Plane) -> Option<&Texture> {
    if from == Plane::Paper && target == Plane::Tip {
        return None;
    }
    // Paper uses coverage. Do not attach hidden RGB channels to a sheet
    // whose colours would be ignored during painting.
    from.image(&item.preset.brush)
        .filter(|t| target != Plane::Paper || t.rgb().is_none())
}

fn bindable(p: &Preset) -> bool {
    p.prbr_tools.is_some() || p.warnings.iter().any(|m| matches!(m.as_str(),
        "来源内置笔尖由本机形状参数近似" | "缺少来源内置笔尖，按圆头参数近似"
        | "未找到内嵌纸纹，已停用该纹理" | "副本使用手选笔尖，未核对来源应用中的内置图像"
        | "副本使用手选纸纹，未核对来源应用中的内置图像"))
}

fn display_id(key: &str) -> String {
    if let Some((digest, slot)) = key.split_once('-')
        && digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
    {
        format!("{} · {slot}", &digest[..8])
    } else {
        key.chars().take(18).collect()
    }
}

impl Catalogue {
    fn resource_label(&self, item: &Item, part: Plane, texture: &Texture) -> String {
        let name = self.choices.names.get(&item.key).unwrap_or(&item.preset.name);
        format!("{}  ·  {} × {}  ·  {}  ·  {}", name, texture.width(),
            texture.height(), part.label(), display_id(&item.key))
    }

    fn chosen_plane(&self, choice: &Choice, target: Plane) -> Result<(&Item, &Texture)> {
        let item = self.items.iter().find(|v| v.key == choice.key)
            .filter(|v| v.key != self.binding.source && !self.choices.hidden.contains(&v.key))
            .ok_or("所选取样已不可用，请重新选择")?;
        let image = resource(item, choice.plane, target).ok_or("取样类型已变化，请重新选择")?;
        Ok((item, image))
    }

    fn bound_copy(&self, live: &Brush) -> Result<Preset> {
        let i = slot(Tool::Brush);
        let b = &self.binding;
        if b.source != self.choices.active[i] || self.temporary[i].is_some()
            || (b.head.is_none() && b.paper.is_none())
        {
            return Err("请重新确认原画笔及取样".into());
        }
        let original = &self.items.iter()
            .find(|p| p.key == b.source && bindable(&p.preset) && !self.choices.hidden.contains(&p.key))
            .ok_or("原画笔已变化")?.preset;
        let mut copy = self.copy_as(b.name.trim(), live.clone(), &b.source, Tool::Brush);
        copy.group = Some("我的笔刷".into());
        copy.eraser = original.eraser;
        copy.smudge = original.smudge;
        copy.inactive_pressure = original.inactive_pressure.clone();
        copy.warnings = original.warnings.clone();
        if let Some(choice) = &b.head {
            if copy.brush.sequence.is_some() {
                return Err("当前是多笔尖序列，请先在笔刷设置中确认使用单笔尖".into());
            }
            let (_, tip) = self.chosen_plane(choice, Plane::Tip)?;
            copy.brush.tip = Some(tip.clone());
            copy.brush.shape = TipShape::Round;
            // Ratio, orientation, profiles, density, dynamics and the wet
            // reservoir remain the stroke author's or the user's settings.
            for message in &mut copy.warnings {
                if matches!(message.as_str(),
                    "来源内置笔尖由本机形状参数近似" | "缺少来源内置笔尖，按圆头参数近似")
                {
                    *message = "副本使用手选笔尖，未核对来源应用中的内置图像".into();
                }
            }
        }
        if let Some(choice) = &b.paper {
            let (_, sheet) = self.chosen_plane(choice, Plane::Paper)?;
            if !copy.brush.has_paper_source() && copy.brush.texture_strength == 0. {
                copy.brush.texture_strength = 0.65;
            }
            copy.brush.texture = Some(sheet.clone());
            if let Some(recipe) = &mut copy.brush.controls.paper_recipe {
                recipe.source = None;
            }
            for message in &mut copy.warnings {
                if message.as_str() == "未找到内嵌纸纹，已停用该纹理" {
                    *message = "副本使用手选纸纹，未核对来源应用中的内置图像".into();
                }
            }
        }
        copy.brush = copy.brush.normalized();
        Ok(copy)
    }

    fn choose_resource(&mut self, ui: &mut Ui, target: Plane) {
        ui.horizontal(|ui| {
            if ui.button("‹ 返回").clicked() {
                self.binding.choosing = None;
            }
            ui.strong(format!("选择本机{}", target.label()));
        });
        let width = ui.available_width().max(64.);
        if ui.add(egui::TextEdit::singleline(&mut self.binding.search)
            .hint_text("搜索已导入的取样名称").char_limit(80).desired_width(width)).changed() {
            self.binding.page = 0;
        }
        let query = self.binding.search.trim().to_lowercase();
        const PAGE: usize = 6;
        let mut count = 0;
        let mut selected = None;
        for item in &self.items {
            if item.key == self.binding.source || self.choices.hidden.contains(&item.key) {
                continue;
            }
            let name = self.choices.names.get(&item.key).unwrap_or(&item.preset.name);
            if !query.is_empty() && !name.to_lowercase().contains(&query) {
                continue;
            }
            for from in [Plane::Tip, Plane::Paper] {
                let Some(image) = resource(item, from, target) else { continue };
                let page = count / PAGE;
                count += 1;
                if page != self.binding.page { continue; }
                let label = self.resource_label(item, from, image);
                let response = ui.push_id((&item.key, from.label()), |ui| {
                    ui.add_sized([width, 38.], egui::Button::new(&label).wrap())
                }).inner;
                if response.clicked() {
                    selected = Some(Choice { key: item.key.clone(), plane: from });
                }
            }
        }
        if count == 0 {
            ui.label("没有可用的单张取样。可先在笔刷库用“导入笔刷或笔尖”导入自己的图像，再选回原画笔。");
        } else {
            let pages = count.div_ceil(PAGE);
            self.binding.page = self.binding.page.min(pages - 1);
            if pages > 1 {
                ui.horizontal(|ui| {
                    if ui.add_enabled(self.binding.page > 0, egui::Button::new("上一页")).clicked() {
                        self.binding.page -= 1;
                    }
                    ui.label(format!("{} / {pages}", self.binding.page + 1));
                    if ui.add_enabled(self.binding.page + 1 < pages, egui::Button::new("下一页")).clicked() {
                        self.binding.page += 1;
                    }
                });
            }
        }
        if selected.is_some() {
            self.binding.set(target, selected);
        }
    }

    pub(super) fn bind_resources(&mut self, ui: &mut Ui, i: usize, live: &Brush) {
        let id = &self.choices.active[i];
        if !self.items.iter().any(|v| v.key == *id && bindable(&v.preset)) {
            return;
        }
        ui.separator();
        ui.strong("手选本机取样");
        if i != slot(Tool::Brush) || self.temporary[i].is_some() {
            ui.small("请切换到画笔并选中原笔刷，再绑定笔尖或纸纹。");
            return;
        }
        if self.binding.source != *id {
            self.binding = Binding {
                source: id.clone(),
                name: format!("{} · 取样", self.title[i].chars().take(86).collect::<String>()),
                ..Default::default()
            };
        }
        if let Some(target) = self.binding.choosing {
            self.choose_resource(ui, target);
            return;
        }
        ui.small("仅替换手选的图像。副本保留当前画笔设置，湿混算法不变。");
        for target in [Plane::Tip, Plane::Paper] {
            let chosen = self.binding.selected(target).clone();
            ui.horizontal(|ui| {
                if ui.add_sized([99., 30.], egui::Button::new(format!("选择{}…", target.label()))).clicked() {
                    self.binding.choosing = Some(target);
                    self.binding.search.clear();
                    self.binding.page = 0;
                }
                if chosen.is_some() && ui.button("撤回选择").clicked() {
                    self.binding.set(target, None);
                }
            });
            if let Some(choice) = chosen {
                match self.chosen_plane(&choice, target) {
                    Ok((item, image)) => { ui.small(self.resource_label(item, choice.plane, image)); }
                    Err(problem) => { ui.colored_label(color(ui).accent, problem); }
                }
            }
        }
        if self.binding.head.is_none() && self.binding.paper.is_none() { return; }
        ui.separator();
        let width = ui.available_width().max(60.);
        ui.add(egui::TextEdit::singleline(&mut self.binding.name)
            .hint_text("副本名称").char_limit(96).desired_width(width));
        let copy = match self.bound_copy(live) {
            Ok(copy) => copy,
            Err(problem) => {
                ui.colored_label(color(ui).accent, problem);
                return;
            }
        };
        ui.small("当前笔迹");
        let (before, _) = ui.allocate_exact_size(vec2(width, 42.), Sense::hover());
        self.preview.strip(ui, "binding-original", live, before);
        ui.small("取样副本预览");
        let (after, _) = ui.allocate_exact_size(vec2(width, 42.), Sense::hover());
        self.preview.strip(ui, "binding-copy", &copy.brush, after);
        ui.small("副本包含所选图像，保存到“我的笔刷”。原笔刷和原文件保留。");
        let enabled = !self.busy() && !copy.name.is_empty() && !copy.name.chars().any(char::is_control);
        if ui.add_enabled(enabled, egui::Button::new("另存取样副本").min_size(vec2(width, 34.))).clicked() {
            self.queue_binding(copy);
        }
    }

    fn queue_binding(&mut self, copy: Preset) {
        // Never reuse an editor session token. finish_copy registers this
        // result without switching a brush that the user has since changed.
        self.session = self.session.wrapping_add(1);
        self.post(Job::Save(self.session, Box::new(copy)));
    }
}

#[cfg(test)]
mod tests;
