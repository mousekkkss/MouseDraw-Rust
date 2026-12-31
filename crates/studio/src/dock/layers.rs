mod classify;
mod mask;
mod properties;
use classify::{Filter,KINDS};
mod touch;
mod footer;
mod swipe;
mod sketch;
use super::chrome::*;
use mousedraw_edits::paper;
use crate::desk::Desk;
use egui::{
    Color32 as C, Context, Key, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, pos2, vec2,
};
use lucide_icons::Icon;
use mousedraw_canvas::{Blend, Document, Layer, LayerId, Tiles, rgba8};
use std::collections::{HashMap, HashSet};

const ROW: f32 = 33.0;
const PAPER: LayerId = 0;

impl Desk {
    #[cfg(feature = "device-trial")]
    pub(crate) fn trial_layer_target(&self, id: LayerId) -> Option<egui::Pos2> {
        self.dock.layers.touch.rows.iter().find(|r| r.id == id).map(|r| r.thumb.center())
    }

    /// Only explicit UI selection, never layers created or replaced by an
    /// edit. Preserve each caller's existing rule about finishing ink.
    #[inline]
    pub(crate) fn activate_panel_layer(&mut self,id:LayerId,finish:bool)->(LayerId,bool) {
        #[cfg(feature="diagnostics")]
        let started=self.paint.diagnostics.active().then(std::time::Instant::now);
        if finish {self.finish_ink();}
        let old=(self.editor.doc().active,self.editor.doc().edit_mask);
        let _changed=self.editor.activate(id);
        #[cfg(feature="diagnostics")]
        if let Some(start)=started&&old.0!=id{
            self.paint.diagnostics.activation(self.projects.current.key,id,start,_changed);
        }
        old
    }
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Add,
    Group,
    Ungroup,
    Flatten,
    Reveal(bool),
    DeleteMask(bool),
    InvertMask,
    EditMask(bool),
    Link(bool),
    Pass,
    LoadMask,
    Duplicate,
    Move(i32),
    Merge,
    Clear,
    Remove,
    Alpha,
    Pixels,
    Position,
    Tag(u8),
    Lock,
    Clip,
    Mask,
    Mode(Blend),
    Amount(bool, u16),
    Options,
    Rename,
}

struct Rename {
    id: LayerId,
    text: String,
    focus: bool,
}

struct Sweep {
    show: bool,
    previous: usize,
    ids: HashSet<LayerId>,
}

impl Sweep {
    fn visit(&mut self, index: usize, rows: &[LayerId]) {
        let start = index.min(self.previous);
        let end = index.max(self.previous);
        if let Some(ids) = rows.get(start..=end) {
            self.ids.extend(ids.iter().copied());
        }
        self.previous = index;
    }
}

struct Thumbnail {
    // Keep a weak revision marker only. A thumbnail must not keep
    // deleted pixel pages alive or force the next dab to copy them.
    source: mousedraw_canvas::tiles::TilesToken,
    default_alpha:u16,
    canvas: [u32; 2],
    handle: TextureHandle,
    refreshed: f64,
    used: u64,
}

struct Scrub {
    project:u64,
    revision:u64,
    selected:HashSet<LayerId>,
    id: LayerId,
    fill: bool,
    value: f32,
    start: f32,
}

#[derive(Default)]
pub(super) struct LayerPanel {
    touch:swipe::Gestures,
    sketch:sketch::Sketch,
    thumbs: HashMap<(LayerId, bool), Thumbnail>,
    edit: Option<Rename>,
    sweep: Option<Sweep>,
    drag: Option<LayerId>,
    search: bool,
    query: String,
    filter: Filter,
    categories:classify::Categories,
    tag:Option<u8>,
    focus_query:bool,
    jump_first:bool,
    scrub: Option<Scrub>,
    mask_edit: Option<mask::Draft>,
    options_open: bool,
    isolated:Option<HashSet<LayerId>>,
    selected: HashSet<LayerId>,
    multi: bool,
    solo: Option<Solo>,
}

struct Solo {
    project:u64,
    target:LayerId,
    // (visibility before the first solo, visibility after the last solo).
    layers:HashMap<LayerId,(bool,bool)>,
}

fn release_keys(ui:&Ui,r:Rect)->egui::Modifiers{
    // Physical keys can be up by the time egui draws this frame.
    ui.input(|i|i.events.iter().rev().find_map(|e|match e{
        egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,
            pressed:false,modifiers} if r.contains(*pos)=>Some(*modifiers),
        _=>None,
    }).unwrap_or(i.modifiers))
}

impl LayerPanel{
    fn click_mask(&mut self,d:&mut Desk,id:LayerId,keys:egui::Modifiers){
        if !d.can_edit_layer_mask(){return;}
        self.touch.quick=None;
        self.touch.range=None;
        if keys.command || keys.ctrl {
            d.load_layer_alpha(id,true,keys);
            return;
        }
        if !d.prepare_mask_target(){return;}
        self.selected.clear();
        let showing=d.editor.doc().active==id && d.mask_is_gray();
        d.activate_panel_layer(id,true);
        if keys.alt && !keys.shift && !showing{
            d.mask_grayscale();
        }else{
            d.editor.edit_mask(true);
            if keys.shift{self.run(d,Action::Mask);}else{d.close_mask_view();}
        }
    }
    fn solo_layer(&mut self,desk:&mut Desk,id:LayerId){
        desk.finish_ink();
        let d=desk.editor.doc();
        let Some(target)=d.layer(id) else{return;};
        let project=desk.projects.current.key;
        let prior=self.solo.as_ref().filter(|saved|saved.project==project
            && d.layer(saved.target).is_some() && d.layers.iter().all(|l|
                saved.layers.get(&l.id).is_none_or(|&(_,shown)|l.visible==shown)));
        let restore=prior.is_some_and(|saved|saved.target==id);
        let mut path=HashSet::from([id]);
        path.extend(d.ancestors(id).map(|l|l.id));
        let mut inside=HashSet::new();
        if target.group && !restore{
            inside.insert(id);
            for index in d.tree_order(true){
                let l=&d.layers[index];
                if l.parent.is_some_and(|p|inside.contains(&p)){inside.insert(l.id);}
            }
        }
        // A different eye switches the target without overwriting the
        // original visible set. Hidden children stay hidden inside a group.
        let layers=d.layers.iter().map(|l|{
            let before=prior.and_then(|s|s.layers.get(&l.id)).map_or(l.visible,|&(v,_)|v);
            let after=if restore{before}else{
                path.contains(&l.id) || before && (l.group || inside.contains(&l.id))
            };
            (l.id,(before,after))
        }).collect::<HashMap<_,_>>();
        let label=if restore{"恢复图层可见性"}else{"单独显示图层"};
        match desk.editor.edit(label,|doc|{
            for l in &mut doc.layers{
                if let Some(&(_,shown))=layers.get(&l.id){l.visible=shown;}
            }
            Ok(())
        }){
            Ok(())=>self.solo=(!restore).then_some(Solo{project,target:id,layers}),
            Err(message)=>desk.message=message,
        }
    }
}

fn edit(desk: &mut Desk, title: &str, apply: impl FnOnce(&mut Document)) {
    desk.finish_ink();
    if let Err(message) = desk.editor.edit(title, |doc| {
        apply(doc);
        Ok(())
    }) {
        desk.message = message;
    }
}

fn set_visible(doc: &mut Document, stroke: &Sweep) {
    for layer in &mut doc.layers {
        if stroke.ids.contains(&layer.id) {
            layer.visible = stroke.show;
        }
    }
    if stroke.ids.contains(&PAPER){paper::visibility(doc,stroke.show);}
}

fn amount(percent: f32) -> u16 {
    (percent.clamp(0.0, 100.0) * 65535.0 / 100.0).round() as u16
}

fn percent(value: u16) -> f32 {
    (f32::from(value) * 100.0 / 65535.0).round()
}

fn checker(ui: &Ui, area: Rect) {
    let p = ui.painter().with_clip_rect(area);
    p.rect_filled(area, 0.0, C::from_gray(240));
    let mut y = 0;
    while (y as f32) * 4.5 < area.height() {
        let mut x = y % 2;
        while (x as f32) * 4.5 < area.width() {
            p.rect_filled(
                cell(
                    area.left() + x as f32 * 4.5,
                    area.top() + y as f32 * 4.5,
                    4.5,
                    4.5,
                ),
                0.0,
                C::from_gray(198),
            );
            x += 2;
        }
        y += 1;
    }
}

// Bounded preview work even on a 64K sparse layer. All accesses are
// read-only. Transparent cells are never materialized by the thumbnail.
fn small_image(
    source: &Tiles,
    [w, h]: [u32; 2],
    mask: bool,
    default_alpha: u16,
) -> egui::ColorImage {
    let fit = (68.0 / w as f32).min(46.0 / h as f32).min(1.0);
    let width = (w as f32 * fit).round().max(1.0) as usize;
    let height = (h as f32 * fit).round().max(1.0) as usize;
    let mut image = egui::ColorImage::new([width, height], C::TRANSPARENT);
    for y in 0..height {
        let sy = ((2 * y + 1) as u64 * u64::from(h) / (2 * height) as u64) as u32;
        for x in 0..width {
            let sx = ((2 * x + 1) as u64 * u64::from(w) / (2 * width) as u64) as u32;
            let [r, g, b, a] = rgba8(source.pixel(sx, sy));
            image.pixels[y * width + x] = if mask {
                C::from_gray(
                    if source
                        .tile(mousedraw_canvas::tiles::coord(sx, sy))
                        .is_some()
                    {
                        a
                    } else {
                        rgba8([default_alpha; 4])[0]
                    },
                )
            } else {
                C::from_rgba_unmultiplied(r, g, b, a)
            };
        }
    }
    image
}

impl LayerPanel {
    pub(super) fn invoke(&mut self, desk: &mut Desk, code: u16) -> bool {
        let d = desk.editor.doc();
        let id = d.active;
        let a = d.active_layer();
        let action = match code {
            96..=99=>{
                let multiple=self.selected_layers(d).len()>1;
                desk.paper_dialog(code,multiple);
                return true;
            }
            131=>{desk.mask_display(false);return true;}
            138=>{
                let ids=self.selected_layers(d);
                desk.finish_ink();
                if let Err(e)=desk.editor.edit("设为参照图层",|doc|paper::toggle_reference(doc,&ids)){desk.message=e;}
                return true;
            }
            183=>{
                desk.panel=true;
                if desk.pad_strip_available(){desk.shell.options.pad_layer_strip=false;}
                self.toggle_isolation(d);
                return true;
            }
            110 => Action::Add,
            115 => Action::Duplicate,
            116 => Action::Clear,
            117 => Action::Remove,
            121 => Action::Group,
            122 => Action::Ungroup,
            123 => Action::Clip,
            124 => Action::Link(a.link.is_none()||d.layers.iter().any(|r|self.selected.contains(&r.id)&&r.link!=a.link)),
            125 => {
                self.selected.clear();
                if let Some(link) = a.link {
                    self.selected.extend(
                        d.layers
                            .iter()
                            .filter(|l| l.link == Some(link))
                            .map(|l| l.id),
                    );
                }
                return true;
            }
            126 => Action::Alpha,
            128 => {
                self.solo_layer(desk,id);
                return true;
            }
            129 => Action::Reveal(true),
            130 => Action::EditMask(!d.edit_mask),
            133 => Action::Reveal(false),
            135 => Action::Options,
            153 => Action::Move(i32::MAX),
            154 => Action::Move(1),
            155 => Action::Move(-1),
            156 => Action::Move(i32::MIN),
            157..=162 => {
                let rows=self.row_ids(d,false).into_iter().filter(|&i|i!=PAPER).collect::<Vec<_>>();
                if !rows.is_empty(){
                    let j=if let Some(i)=rows.iter().position(|&row|row==id){
                        match code{
                            157|159=>i.saturating_sub(1),
                            158|160=>(i+1).min(rows.len()-1),
                            161=>0,_=>rows.len()-1,
                        }
                    }else if matches!(code,158|160|161){0}else{rows.len()-1};
                    let next=rows[j];
                    if code == 159 || code == 160 {
                        self.selected.extend([id, next]);
                    } else {
                        self.selected.clear();
                    }
                    desk.activate_panel_layer(next,false);
                }
                return true;
            }
            163 => Action::Merge,
            180 => {
                let rows=self.row_ids(d,false);
                self.selected=rows.iter().copied().filter(|&r|r!=PAPER).collect();
                if !self.selected.contains(&id)&&let Some(&next)=rows.iter().find(|&&r|r!=PAPER){
                    desk.activate_panel_layer(next,true);
                }
                return true;
            }
            181 => {
                self.selected.clear();
                return true;
            }
            182 => {
                desk.panel = true;
                self.search = true;
                self.focus_query=true;
                self.query.clear();
                return true;
            }
            190 => Action::LoadMask,
            _ => return false,
        };
        self.run(desk, action);
        true
    }
    fn toggle_isolation(&mut self,doc:&Document){
        if self.isolated.take().is_some(){return;}
        self.reset_filter();
        let selected=self.selected_layers(doc).into_iter().collect::<HashSet<_>>();
        let members=doc.layers.iter().filter(|l|selected.contains(&l.id)||doc.ancestors(l.id).any(|p|selected.contains(&p.id))).map(|l|l.id).collect();
        self.isolated=Some(members);
    }
    fn list_ids(&mut self,d:&Document)->Vec<LayerId>{
        if let Some(ids)=&self.isolated&&d.layers.iter().any(|l|ids.contains(&l.id)){
            return d.layers.iter().rev().filter(|l|ids.contains(&l.id)).map(|l|l.id).collect();
        }
        self.isolated=None;
        d.display_order().into_iter().map(|i|d.layers[i].id).collect()
    }
    pub fn clear_thumbnails(&mut self) {
        self.thumbs.clear();
    }
    pub(super) fn selected_ids(&self)->&HashSet<LayerId>{&self.selected}
    // The active layer participates in every batch operation. A row cannot
    // look unchecked while still being affected by Delete or Duplicate.
    fn toggle_member(&mut self,desk:&mut Desk,id:LayerId){
        let d=desk.editor.doc();
        if id==PAPER||d.layer(id).is_none(){return;}
        self.selected.insert(d.active);
        let owner=if self.selected.contains(&id){
            if self.selected.len()==1{return;}
            self.selected.remove(&id);
            if d.active!=id{return;}
            d.layers.iter().rev().find(|l|self.selected.contains(&l.id)).map(|l|l.id)
        }else{
            self.selected.insert(id);Some(id)
        };
        if let Some(next)=owner{
            desk.activate_panel_layer(next,true);
        }
    }
    pub(super) fn replace_selection(&mut self,doc:&Document,ids:&[LayerId]){
        self.selected.clear();
        self.selected.extend(ids.iter().copied().filter(|&id|id!=doc.active&&doc.layer(id).is_some()));
        if !self.selected.is_empty(){self.selected.insert(doc.active);}
    }
    pub(super) fn selected_layers(&self,doc:&Document)->Vec<LayerId>{
        doc.layers.iter().filter(|l|l.id==doc.active||self.selected.contains(&l.id)).map(|l|l.id).collect()
    }

    pub fn run(&mut self, desk: &mut Desk, action: Action) {
        desk.finish_ink();
        let active = desk.editor.doc().active_layer();
        let mut ids: Vec<_> = self.selected.iter().copied().collect();
        if !ids.contains(&active.id) {
            ids.push(active.id);
        }
        let result = match action {
            Action::Group => desk.editor.group_layers(&ids).map(|()|{self.selected.clear();self.multi=false;}),
            Action::Ungroup => desk.editor.ungroup().map(|()|{self.selected.clear();self.multi=false;}),
            Action::Flatten => desk.editor.flatten_group(),
            Action::Reveal(reveal) => desk.editor.add_mask(reveal),
            Action::DeleteMask(apply) => desk.editor.remove_mask(apply),
            Action::Pass => desk.editor.edit("切换穿透", |d| {
                let l = d.active_mut();
                l.passthrough = !l.passthrough;
                if l.passthrough {
                    l.blend = Blend::Normal;
                }
                Ok(())
            }),
            Action::InvertMask => desk.editor.edit("反相蒙版", |d| {
                if let Some(m) = d.active_layer().mask.as_ref() {
                    let mut s = mousedraw_canvas::Selection::from_alpha(
                        d.dimensions(),
                        m,
                        d.active_layer().mask_default,
                    );
                    let density = d.active_layer().mask_density;
                    let enabled = d.active_layer().mask_enabled;
                    s.invert();
                    s.install_mask(d.active_mut());
                    d.active_mut().mask_density = density;
                    d.active_mut().mask_enabled = enabled;
                }
                Ok(())
            }),
            Action::LoadMask if active.group&&!desk.editor.doc().edit_mask=>{desk.group_selection();return;}
            Action::LoadMask => desk.editor.edit("载入选区", |d| {
                let active = d.active_layer();
                d.selection = Some(mousedraw_canvas::Selection::from_alpha(
                    d.dimensions(),
                    active.plane(d.edit_mask),
                    if d.edit_mask { active.mask_default } else { 0 },
                ));
                Ok(())
            }),
            Action::EditMask(mask) => {
                if active.mask.is_some() && desk.prepare_mask_target(){
                    desk.editor.edit_mask(mask);
                    if !mask{desk.close_mask_view();}
                }
                return;
            }
            Action::Link(link) => desk.editor.link_layers(&ids, link),
            Action::Add => desk.editor.add_layer().map(|()|{self.selected.clear();self.multi=false;}),
            Action::Duplicate => desk.editor.duplicate_layers(&ids).map(|new|self.replace_selection(desk.editor.doc(),&new)),
            Action::Clear => {
                desk.request_layer_clear(ids.len());
                return;
            }
            Action::Merge => desk.editor.merge_down(),
            Action::Remove => desk.editor.remove_layers(&ids).map(|()|{self.selected.clear();self.multi=false;}),
            Action::Move(delta) => desk.editor.move_layers(&ids,delta),
            Action::Options => {
                self.options_open = true;
                return;
            }
            Action::Rename => {
                self.edit = Some(Rename {
                    id: active.id,
                    text: active.name.clone(),
                    focus: true,
                });
                return;
            }
            Action::Alpha|Action::Pixels|Action::Position|Action::Tag(_)|Action::Lock
            |Action::Clip|Action::Mask|Action::Mode(_)|Action::Amount(_,_)=>self.patch(desk,action),
        };
        if let Err(message) = result {
            desk.message = message;
        }
    }

    pub fn menu(&mut self, ui: &mut Ui, desk: &mut Desk) {
        let doc = desk.editor.doc();
        let index = doc.active_index().unwrap_or(0);
        let n = doc.layers.len();
        let l = doc.active_layer();
        let unlocked = !l.locked;
        let mask = l.mask.is_some();
        let group = l.group;
        let selected = self.selected.len();
        let targeted = doc.edit_mask;
        let sub = [
            ("建立图层组", Action::Group, unlocked),
            ("取消编组", Action::Ungroup, unlocked && group),
            ("合并组", Action::Flatten, unlocked && group),
            (
                if l.passthrough {
                    "隔离组混合"
                } else {
                    "穿透组混合"
                },
                Action::Pass,
                unlocked && group,
            ),
            ("链接所选图层", Action::Link(true), selected >= 2),
            ("取消链接", Action::Link(false), l.link.is_some()),
        ];
        let masks = [
            ("显示选区或全部", Action::Reveal(true), unlocked && !mask),
            ("隐藏选区或全部", Action::Reveal(false), unlocked && !mask),
            (
                if targeted {
                    "编辑图层内容"
                } else {
                    "编辑蒙版"
                },
                Action::EditMask(!targeted),
                mask,
            ),
            (
                if l.mask_enabled {
                    "停用蒙版"
                } else {
                    "启用蒙版"
                },
                Action::Mask,
                unlocked && mask,
            ),
            ("反相蒙版", Action::InvertMask, unlocked && mask),
            (
                "应用蒙版",
                Action::DeleteMask(true),
                unlocked && mask && !group,
            ),
            ("删除蒙版", Action::DeleteMask(false), unlocked && mask),
        ];
        let items = [
            ("新建图层", Action::Add, true),
            ("复制图层", Action::Duplicate, true),
            ("重命名", Action::Rename, true),
            ("载入选区", Action::LoadMask, true),
            ("混合选项", Action::Options, unlocked),
            (
                if l.clip {
                    "释放剪贴蒙版"
                } else {
                    "创建剪贴蒙版"
                },
                Action::Clip,
                unlocked && (index > 0 || l.clip),
            ),
            (
                if l.alpha_lock {
                    "解除透明像素锁定"
                } else {
                    "锁定透明像素"
                },
                Action::Alpha,
                unlocked,
            ),
            (
                if unlocked {
                    "锁定图层"
                } else {
                    "解除锁定"
                },
                Action::Lock,
                true,
            ),
            (if l.lock_pixels{"解除图像像素锁定"}else{"锁定图像像素"},Action::Pixels,unlocked),
            (if l.lock_position{"解除位置锁定"}else{"锁定位置"},Action::Position,unlocked),
            ("上移一层", Action::Move(1), unlocked && index + 1 < n),
            ("下移一层", Action::Move(-1), unlocked && index > 0),
            ("向下合并", Action::Merge, unlocked && index > 0),
            ("清除图层", Action::Clear, unlocked && !l.group && !l.lock_pixels && !l.alpha_lock),
            ("删除图层", Action::Remove, unlocked && n > 1),

        ];
        self.tag_menu(ui,desk);
        for (title, actions) in [
            ("图层组与链接", sub.as_slice()),
            ("图层蒙版", masks.as_slice()),
        ] {
            ui.menu_button(title, |ui| {
                for &(name, action, enabled) in actions {
                    if command(ui, name, enabled) {
                        self.run(desk, action);
                    }
                }
            });
        }
        for (name, action, enabled) in items {
            if command(ui, name, enabled) {
                self.run(desk, action);
            }
        }
        let doc=desk.editor.doc();
        let exists=paper::has_paper(doc);
        let multiple=self.selected_layers(doc).len()>1;
        let reference=paper::reference(doc.active_layer());
        let isolating=self.isolated.is_some();
        ui.menu_button("用纸与背景",|ui|{
            for (code,name,enabled) in [(96,"新建用纸…",!exists),(97,"用纸颜色…",exists),
                (98,"从背景建立图层…",exists),(99,"从图层建立背景…",!exists&&!multiple&&!group&&unlocked)]{
                if command(ui,name,enabled){desk.paper_dialog(code,multiple);}
            }
        });
        if command(ui,"图层样式…",!multiple&&unlocked){desk.layer_style();}
        if command(ui,if reference{"取消参照图层"}else{"设为参照图层"},true){self.invoke(desk,138);}
        if command(ui,if desk.projects.current.layer_view{"退出图层独立编辑"}else{"图层独立编辑"},true){desk.toggle_layer_view();}
        if command(ui,if isolating{"解除隔离"}else{"隔离图层"},true){self.invoke(desk,183);}
        let gray=desk.mask_is_gray();
        if command(ui,if gray{"返回合成图"}else{"单独查看蒙版"},mask){desk.mask_grayscale();}
        if command(ui,if desk.inspecting_mask()&&!gray{"关闭红色蒙版叠加"}else{"红色蒙版叠加"},mask){desk.mask_display(true);}
        desk.command_menu(ui,[112]);
        if crate::typography::is_text(desk.editor.doc().active_layer()){
            if command(ui,"编辑文字…",true){desk.edit_text(desk.editor.doc().active);}
            desk.command_menu(ui,[137]);
        }
        if mousedraw_canvas::effect::gradient(desk.editor.doc().active_layer()) && command(ui,"编辑填充图层…",!multiple){
            desk.gradient_command(0);
        }
        if mousedraw_canvas::effect::adjustment(desk.editor.doc().active_layer()) && command(ui,"编辑调整图层…",true){
            desk.edit_adjustment();
        }
        ui.menu_button("导出图层",|ui|{
            for (title,id) in [("快速导出为 PNG","layerPng"),("整画布 PNG","layerPngCanvas"),("导出当前图层…","exportLayer"),("批量导出图层…","exportLayers")]{
                if command(ui,title,true){
                    // The dock is temporarily borrowed out of Desk during layout.
                    std::mem::swap(&mut self.selected,&mut desk.dock.layers.selected);
                    desk.delivery(id);
                    std::mem::swap(&mut self.selected,&mut desk.dock.layers.selected);
                }
            }
        });
        if mousedraw_canvas::effect::has_stack(desk.editor.doc().active_layer()){
            desk.command_menu(ui,[321]);
        }
        ui.menu_button("拷贝、合并与盖印",|ui|{
            for code in [113,114,119,164,165,166,167]{
                if command(ui,desk.shortcuts.title(code),true){
                    desk.edit_command(code,self.selected_layers(desk.editor.doc()));
                }
            }
        });
    }

    pub fn options(&mut self, ctx: &Context, desk: &mut Desk) {
        self.sketch_panel(ctx, desk);
        if self.options_open {
            let mut open = true;
            let creative=desk.creative_active();
            let mut dialog=egui::Window::new("混合选项");
            if creative{
                let screen=ctx.screen_rect();
                let width=(screen.width()-100.).clamp(204.,275.);
                let x=if desk.controls.left_handed{screen.left()+79.}else{screen.right()-width-95.};
                dialog=dialog.id(egui::Id::new("creative-layer-options"))
                    .default_pos(pos2(x,screen.top()+113.))
                    .default_size(vec2(width,304.))
                    .max_width(width)
                    .max_height((screen.height()-167.).clamp(120.,382.))
                    .vscroll(true);
            }else if desk.editor.doc().active_layer().mask.is_some(){
                dialog=dialog.max_height((ctx.screen_rect().height()-76.).max(96.)).vscroll(true);
            }
            dialog
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(ctx, |ui| {
                    if creative{
                        ui.spacing_mut().interact_size.y=36.;
                        ui.spacing_mut().item_spacing=vec2(7.,6.);
                        ui.spacing_mut().slider_width=(ui.available_width()-125.).clamp(78.,150.);
                        ui.spacing_mut().combo_width=(ui.available_width()-88.).clamp(109.,176.);
                    }
                    let layer = desk.editor.doc().active_layer().clone();
                    if creative{
                        ui.horizontal(|row|{
                            let symbol=if layer.visible{Icon::Eye}else{Icon::EyeOff};
                            let r=row.allocate_exact_size(vec2(38.,37.),Sense::click());
                            glyph(row,r.0,symbol,19.,row.visuals().text_color());
                            if r.1.on_hover_text("切换图层显示").clicked(){
                                edit(desk,"切换图层显示",|d|d.active_mut().visible=!layer.visible);
                            }
                            row.add(egui::Label::new(&layer.name).truncate());
                        });
                        ui.separator();
                    }else{ui.label(&layer.name);}
                    ui.add_enabled_ui(!layer.locked, |ui| {
                        egui::ComboBox::from_label("混合模式")
                            .selected_text(layer.blend.name())
                            .show_ui(ui, |ui| {
                                for &mode in Blend::ALL {
                                    if ui
                                        .selectable_label(mode == layer.blend, mode.name())
                                        .clicked()
                                        && mode != layer.blend
                                    {
                                        self.run(desk, Action::Mode(mode));
                                    }
                                }
                            });
                        for (fill, stored, label) in [
                            (false, layer.opacity, "不透明度"),
                            (true, layer.fill_opacity, "填充"),
                        ] {
                            self.slider(ui, desk, layer.id, fill, stored, label);
                        }
                        let mut alpha = layer.alpha_lock;
                        if layer.group {
                            let mut pass = layer.passthrough;
                            if ui.checkbox(&mut pass, "穿透组混合").changed() {
                                self.run(desk, Action::Pass);
                            }
                        }
                        let mut pos = layer.lock_position;
                        if ui.checkbox(&mut pos, "锁定位置").changed() {
                            edit(desk, "锁定位置", |d| d.active_mut().lock_position = pos);
                        }
                        let mut pixels = layer.lock_pixels;
                        if ui.checkbox(&mut pixels, "锁定图像像素").changed() {
                            edit(desk, "锁定图像像素", |d| {
                                d.active_mut().lock_pixels = pixels
                            });
                        }
                        if layer.mask.is_some() {
                            ui.horizontal_wrapped(|ui|{
                                ui.spacing_mut().interact_size.y=if desk.shell.active_layout==crate::shell::Mode::Desktop{23.}else{36.};
                                let gray=desk.mask_is_gray();
                                if ui.selectable_label(gray,"单独查看蒙版").clicked(){desk.mask_grayscale();}
                                if ui.selectable_label(!gray&&desk.inspecting_mask(),"红色叠加").clicked(){desk.mask_display(true);}
                            });
                            let mut link = layer.mask_linked;
                            if ui.checkbox(&mut link, "蒙版随图层移动").changed() {
                                edit(desk, "链接蒙版", |d| d.active_mut().mask_linked = link);
                            }
                            self.mask_controls(ui, desk, &layer);
                        }
                        if ui.checkbox(&mut alpha, "锁定透明像素").changed() {
                            self.run(desk, Action::Alpha);
                        }
                        if desk.editor.doc().active_index() != Some(0) {
                            let mut clip = layer.clip;
                            if ui.checkbox(&mut clip, "剪贴到下方图层").changed() {
                                self.run(desk, Action::Clip);
                            }
                        }
                    });
                });
            self.options_open = open;
            let cancel=!open||ctx.input(|i|!i.focused||i.key_pressed(Key::Escape));
            if cancel||!ctx.input(|i|i.pointer.any_down()){
                self.finish_scrub(desk,cancel);
                self.finish_mask(desk,cancel);
            }
        }
    }

    fn finish_scrub(&mut self,desk:&mut Desk,cancel:bool){
        if let Some(s)=self.scrub.take()&&!cancel&&s.value!=s.start
            &&s.project==desk.projects.current.key&&s.revision==desk.editor.revision()
            &&self.selected==s.selected
            &&desk.editor.doc().active==s.id{
            self.run(desk,Action::Amount(s.fill,amount(s.value)));
        }
    }

    fn displayed(&self, id: LayerId, fill: bool, stored: u16) -> f32 {
        self.scrub
            .as_ref()
            .filter(|s| s.id == id && s.fill == fill)
            .map_or_else(|| percent(stored), |s| s.value)
    }

    fn slider(
        &mut self,
        ui: &mut Ui,
        desk: &mut Desk,
        id: LayerId,
        fill: bool,
        stored: u16,
        label: &str,
    ) {
        let mut value = self.displayed(id, fill, stored);
        let hit = ui.push_id((desk.projects.current.key,id,fill),|ui|ui.add(
            egui::Slider::new(&mut value, 0.0..=100.0)
                .text(label)
                .suffix("%")
                .integer(),
        )).inner;
        if hit.changed() {
            if let Some(s)=&mut self.scrub&&s.id==id&&s.fill==fill{
                s.value=value;
                return;
            }
            self.scrub = Some(Scrub {
                project:desk.projects.current.key,
                revision:desk.editor.revision(),
                selected:self.selected.clone(),
                id,
                fill,
                value,
                start: percent(stored),
            });
        }
    }

    fn percent_field(
        &mut self,
        ui: &mut Ui,
        desk: &mut Desk,
        c: Chrome,
        r: Rect,
        fill: bool,
        layer: &Layer,
    ) {
        let name = if fill { "填充" } else { "不透明度" };
        let stored = if fill {
            layer.fill_opacity
        } else {
            layer.opacity
        };
        let id = layer.id;
        let box_r = cell(r.right() - 59.0, r.center().y - 11.5, 59.0, 23.0);
        let caption = Rect::from_min_max(r.min, pos2(box_r.left() - 3.0, r.bottom()));
        end(ui, caption, name, 11.5, c.sub);
        c.field(ui, box_r);
        let value = self.displayed(id, fill, stored);
        let arrow = cell(box_r.right() - 17.0, box_r.top(), 17.0, 23.0);
        let n = cell(box_r.left() + 1.0, box_r.top(), 41.0, 23.0);
        center(ui, n, &format!("{value:.0}%"), 11.5, c.text);
        glyph(ui, arrow, Icon::ChevronDown, 12.0, c.sub);
        if layer.locked {
            return;
        }
        let drag = Rect::from_min_max(r.min, n.max);
        let hit = ui
            .interact(
                drag,
                ui.make_persistent_id(("scrub", fill)),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if hit.drag_started() {
            self.scrub = Some(Scrub {
                project:desk.projects.current.key,
                revision:desk.editor.revision(),
                selected:self.selected.clone(),
                id,
                fill,
                start: value,
                value,
            });
        }
        if hit.dragged()
            && let Some(p) = hit.interact_pointer_pos()
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
            && let Some(s) = &mut self.scrub
            && s.id == id
            && s.fill == fill
        {
            s.value = (s.start + p.x - origin.x).round().clamp(0.0, 100.0);
        }
        let click = ui.interact(
            arrow,
            ui.make_persistent_id(("arrow", fill)),
            Sense::click(),
        );
        let response = hit.union(click);
        popup(
            ui,
            if fill { "fill-menu" } else { "opacity-menu" },
            &response,
            |ui| {
                self.slider(ui, desk, id, fill, stored, "");
            },
        );
    }

    fn controls(&mut self, ui: &mut Ui, desk: &mut Desk, r: Rect, c: Chrome) {
        let x = r.left() + 7.0;
        let y = r.top() + 6.0;
        let right = r.right() - 7.0;
        let layer = desk.editor.doc().active_layer().clone();
        let find = cell(x, y, 82.0, 23.0);
        c.field(ui, find);
        glyph(ui, cell(x + 2.0, y, 20.0, 23.0), Icon::Search, 13.0, c.sub);
        center(ui,find,if self.search{"名称"}else{"类型"},12.,if self.search||self.filtering(){c.accent}else{c.text});
        glyph(
            ui,
            cell(find.right() - 18.0, y, 15.0, 23.0),
            Icon::ChevronDown,
            11.0,
            c.sub,
        );
        let field=cell(x,y,find.width()-19.,find.height());
        if ui.interact(field,ui.id().with("find-layers"),Sense::click()).on_hover_text("按名称、类型或标记颜色筛选").clicked(){
            self.toggle_search();
        }
        let arrow=ui.interact(cell(field.right(),y,19.,find.height()),ui.id().with("by-kind"),Sense::click()).on_hover_text("更多筛选条件");
        popup(ui,"filter-by-attribute",&arrow,|ui|self.options_filter(ui));
        let step=(right-find.right()-4.)/KINDS.len()as f32;
        for (i,(filter,symbol,name))in KINDS.into_iter().enumerate(){
            let at=cell(find.right()+4.+step*i as f32,y,step,22.);
            let active=self.filter==filter;
            if c.icon(ui,at,name,symbol,13.0,active).clicked(){
                self.filter=if active{Filter::All}else{filter};
            }
        }
        let y=if r.height()>100.{
            self.filter_line(ui,cell(x,y+27.,right-x,24.),c);
            y+28.
        }else{y};
        let mode = cell(x, y + 27.0, right - x - 113.0, 32.0);
        c.field(ui, mode);
        label(
            ui,
            mode.shrink2(vec2(4.0, 0.0)),
            layer.blend.name(),
            12.0,
            c.text,
        );
        glyph(
            ui,
            cell(mode.right() - 21.0, mode.top(), 20.0, mode.height()),
            Icon::ChevronDown,
            12.0,
            c.sub,
        );
        let blend = ui.interact(mode, ui.make_persistent_id("blend-mode"), Sense::click());
        popup(ui, "mode-menu", &blend, |ui| {
            for &mode in Blend::ALL {
                let name = format!(
                    "{} {}",
                    if mode == layer.blend { "✓" } else { "  " },
                    mode.name()
                );
                if command(ui, &name, !layer.locked) && mode != layer.blend {
                    self.run(desk, Action::Mode(mode));
                }
            }
        });
        self.percent_field(
            ui,
            desk,
            c,
            cell(right - 111.0, mode.top(), 111.0, 32.0),
            false,
            &layer,
        );
        let ly = y + 63.0;
        label(ui, cell(x, ly, 28.0, 23.0), "锁定", 11.0, c.sub);
        self.locks(ui,desk,cell(x+26.,ly,right-x-115.,23.),c,&layer);
        self.percent_field(
            ui,
            desk,
            c,
            cell(right - 88.0, ly, 88.0, 23.0),
            true,
            &layer,
        );
    }

    fn thumbs(
        &mut self,
        ui: &Ui,
        desk: &Desk,
        r: Rect,
        layer: &Layer,
        (is_mask, selected): (bool, bool),
        c: Chrome,
    ) {
        checker(ui, r);
        let Some(tiles) = (if is_mask {
            layer.mask.as_ref()
        } else {
            Some(&layer.pixels)
        }) else {
            return;
        };
        let key = (layer.id, is_mask);
        let dimensions = desk.editor.doc().dimensions();
        if !tiles.is_empty() || is_mask {
            let refresh = self.thumbs.get(&key).is_none_or(|t| {
                t.canvas != dimensions
                    || is_mask&&t.default_alpha!=layer.mask_default
                    || (!t.source.matches(tiles)
                        && (!desk.editor.drawing()
                            || !desk.resources.adaptive.busy() && desk.now - t.refreshed > 0.18))
            });
            if refresh {
                let image = small_image(tiles, dimensions, is_mask, layer.mask_default);
                if let Some(old) = self.thumbs.get_mut(&key) {
                    old.handle.set(image, egui::TextureOptions::LINEAR);
                    old.source = tiles.token();
                    old.default_alpha=layer.mask_default;
                    old.canvas = dimensions;
                    old.refreshed = desk.now;
                } else {
                    let handle = ui.ctx().load_texture(
                        "layer-thumbnail",
                        image,
                        egui::TextureOptions::LINEAR,
                    );
                    self.thumbs.insert(
                        key,
                        Thumbnail {
                            source: tiles.token(),
                            default_alpha:layer.mask_default,
                            canvas: dimensions,
                            handle,
                            refreshed: desk.now,
                            used: desk.frame_count,
                        },
                    );
                }
            }
            if let Some(thumb) = self.thumbs.get_mut(&key) {
                thumb.used = desk.frame_count;
                let dims = thumb.handle.size_vec2();
                let size = dims * (r.width() / dims.x).min(r.height() / dims.y);
                ui.painter().image(
                    thumb.handle.id(),
                    Rect::from_center_size(r.center(), size),
                    Rect::from_min_max(egui::Pos2::ZERO, pos2(1.0, 1.0)),
                    C::WHITE,
                );
            }
        }
        ui.painter().rect_stroke(
            r,
            1.0,
            Stroke::new(1.0, C::from_gray(130)),
            StrokeKind::Inside,
        );
        if selected {
            ui.painter().rect_stroke(
                r.expand(2.0),
                1.0,
                Stroke::new(1.0, c.text),
                StrokeKind::Inside,
            );
        }
    }

    fn row(
        &mut self,
        ui: &mut Ui,
        desk: &mut Desk,
        r: Rect,
        c: Chrome,
        index: usize,
        all: &[LayerId],
    ) {
        let id = all[index];
        let paper = id == PAPER;
        let layer = desk
            .editor
            .doc()
            .layers
            .iter()
            .find(|l| l.id == id)
            .cloned();
        if !paper && layer.is_none() {
            return;
        }
        let selected = desk.editor.doc().active == id;
        let locked = layer.as_ref().is_none_or(|l| l.locked);
        let layer_name=paper::title(desk.editor.doc()).to_owned();
        let name = layer.as_ref().map_or(layer_name.as_str(), |l| l.name.as_str());
        let visible = layer
            .as_ref()
            .map_or(desk.editor.doc().paper.is_some(), |l| l.visible);
        let eye = cell(r.left() + 2.0, r.top(), 28.0, r.height());
        let content = Rect::from_min_max(pos2(eye.right(), r.top()), r.max);
        let is_editing = self.edit.as_ref().is_some_and(|e| e.id == id);
        let body = ui.interact(
            content,
            ui.make_persistent_id(("layer-row", id)),
            if is_editing {
                Sense::hover()
            } else {
                Sense::click_and_drag()
            },
        );
        let eye_hit = ui.interact(
            eye,
            ui.make_persistent_id(("eye", id)),
            Sense::click_and_drag(),
        );
        let fill = if selected || self.selected.contains(&id) {
            c.selected
        } else if body.hovered() {
            c.hover
        } else {
            c.sheet
        };
        ui.painter().rect_filled(r, 0.0, fill);
        if let Some(color)=layer.as_ref().and_then(|l|classify::swatch(l.tag)){
            ui.painter().rect_filled(cell(r.left(),r.top(),3.,r.height()),0.,color);
        }
        ui.painter().rect_filled(
            cell(r.left(), r.bottom() - 1.0, r.width(), 1.0),
            0.0,
            c.edge,
        );
        ui.painter().rect_filled(
            cell(eye.right() - 1.0, r.top(), 1.0, r.height()),
            0.0,
            c.edge,
        );
        if selected {
            ui.painter()
                .rect_filled(cell(r.right() - 2.0, r.top(), 2.0, r.height()), 0.0, c.sub);
        }
        if eye_hit.clicked() && release_keys(ui,eye).alt && !paper {
            self.solo_layer(desk,id);
        } else if eye_hit.clicked() || eye_hit.drag_started() {
            self.sweep = Some(Sweep {
                show: !visible,
                previous: index,
                ids: HashSet::from([id]),
            });
        }
        if let Some(sweep) = &mut self.sweep
            && eye_hit.contains_pointer()
        {
            sweep.visit(index, all);
        }
        let display = self
            .sweep
            .as_ref()
            .filter(|s| s.ids.contains(&id))
            .map_or(visible, |s| s.show);
        if display || eye_hit.hovered() {
            glyph(
                ui,
                eye,
                if display { Icon::Eye } else { Icon::EyeOff },
                14.0,
                c.text,
            );
        }
        let indent = if paper {
            0.
        } else {
            desk.editor.doc().ancestors(id).count().min(5) as f32 * 13.
        };
        let thumb = cell(r.left() + 36.0 + indent, r.center().y - 11.5, 34.0, 23.0);
        let mut hit_mask = false;
        let mut hit_folder = false;
        let mut text_start = thumb.right() + 6.0;
        if let Some(l) = &layer {
            if l.group {
                glyph(
                    ui,
                    cell(thumb.left() - 3., thumb.top(), 13., thumb.height()),
                    if l.expanded {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    },
                    13.,
                    c.sub,
                );
                glyph(
                    ui,
                    cell(thumb.left() + 11., thumb.top(), 23., thumb.height()),
                    if l.expanded {
                        Icon::FolderOpen
                    } else {
                        Icon::Folder
                    },
                    18.,
                    c.text,
                );
                hit_folder = body.clicked()
                    && body
                        .interact_pointer_pos()
                        .is_some_and(|p| thumb.contains(p));
            } else {
                self.thumbs(
                    ui,
                    desk,
                    thumb,
                    l,
                    (false, selected && !desk.editor.doc().edit_mask),
                    c,
                );
            }
            if l.mask.is_some() {
                let mask = thumb.translate(vec2(40.0, 0.0));
                hit_mask = body
                    .interact_pointer_pos()
                    .is_some_and(|p| mask.contains(p));
                self.thumbs(
                    ui,
                    desk,
                    mask,
                    l,
                    (true, selected && desk.editor.doc().edit_mask),
                    c,
                );
                if !l.mask_enabled {
                    ui.painter().line_segment(
                        [mask.left_top(), mask.right_bottom()],
                        Stroke::new(1.5, c.accent),
                    );
                }
                text_start += 40.0;
            }
            if paper::reference(l){
                glyph(ui,cell(text_start,r.top(),13.,r.height()),Icon::Scan,13.,c.accent);
                text_start+=15.;
            }
            if l.clip {
                glyph(
                    ui,
                    cell(text_start, r.top(), 13.0, r.height()),
                    Icon::CornerDownRight,
                    13.0,
                    c.sub,
                );
                text_start += 15.0;
            }
        } else {
            checker(ui, thumb);
            if let Some(p) = desk.editor.doc().paper.or_else(||paper::hidden(desk.editor.doc())) {
                let [a, b, d, alpha] = rgba8(p);
                let ratio = desk.editor.doc().width as f32 / desk.editor.doc().height as f32;
                let width = thumb.width().min(thumb.height() * ratio);
                ui.painter().rect_filled(
                    Rect::from_center_size(thumb.center(), vec2(width, width / ratio)),
                    0.0,
                    C::from_rgba_unmultiplied(a, b, d, alpha),
                );
            }
            ui.painter()
                .rect_stroke(thumb, 1.0, Stroke::new(1.0, c.sub), StrokeKind::Inside);
        }
        let title = cell(
            text_start,
            r.center().y - 11.5,
            r.right() - text_start - 29.0,
            23.0,
        );
        if is_editing {
            self.rename(ui, desk, title);
        } else {
            label(
                ui,
                title,
                name,
                12.0,
                if layer.as_ref().is_some_and(|l| l.clip) {
                    c.accent
                } else {
                    c.text
                },
            );
        }
        let lock = cell(r.right() - 28.0, r.top(), 23.0, r.height());
        if locked {
            glyph(ui, lock, Icon::Lock, 13.0, c.sub);
        } else if let Some(l)=layer.as_ref(){
            let icon=if l.alpha_lock{Some(Icon::Grid2X2)}else if l.lock_pixels{Some(Icon::Paintbrush)}
                else if l.lock_position{Some(Icon::Move)}else{None};
            if let Some(icon)=icon{glyph(ui,lock,icon,13.,c.sub);}
        }
        if body.clicked() || body.secondary_clicked() || body.drag_started() {
            if paper {
                if body.clicked() {
                    desk.paper_dialog(if paper::has_paper(desk.editor.doc()){97}else{96},false);
                }
            } else {
                let modifiers = release_keys(ui,content);
                if hit_mask && body.clicked(){
                    self.click_mask(desk,id,modifiers);
                    return;
                }
                if body.clicked() && modifiers.shift {
                    if let Some(old) = all.iter().position(|id| *id == desk.editor.doc().active) {
                        self.selected.extend(
                            all[index.min(old)..=index.max(old)]
                                .iter()
                                .copied()
                                .filter(|&k| k != PAPER),
                        );
                    }
                } else if body.clicked() && (self.multi||modifiers.ctrl||modifiers.command) {
                    self.toggle_member(desk,id);
                    return;
                } else if body.clicked() || !self.selected.contains(&id) {
                    self.selected.clear();
                }
                if !selected {
                    desk.activate_panel_layer(id,true);
                }
                if hit_folder {
                    edit(desk, "折叠图层组", |d| {
                        let l = d.active_mut();
                        l.expanded = !l.expanded;
                    });
                }
                if body.clicked() && desk.editor.doc().edit_mask != hit_mask {
                    desk.editor.edit_mask(hit_mask);
                }
                if crate::widgets::double(&body) && !hit_mask && !hit_folder {
                    if body.interact_pointer_pos().is_some_and(|p|thumb.contains(p))
                        &&mousedraw_smart::is_smart(desk.editor.doc().active_layer()){
                        desk.delivery("smartEdit");
                    }else if crate::typography::is_text(desk.editor.doc().active_layer()){
                        desk.edit_text(id);
                    }else if mousedraw_canvas::effect::gradient(desk.editor.doc().active_layer()){
                        desk.gradient_command(0);
                    }else if mousedraw_canvas::effect::adjustment(desk.editor.doc().active_layer()){
                        desk.edit_adjustment();
                    }else{
                        self.run(desk, Action::Rename);
                    }
                }
                if body.drag_started() && !locked {
                    self.drag = Some(id);
                }
            }
        }
        body.context_menu(|ui| {
            if paper {
                if command(ui, "纸张颜色", true) {
                    desk.paper_dialog(if paper::has_paper(desk.editor.doc()){97}else{96},false);
                }
            } else {
                self.menu(ui, desk);
            }
        });
        if let Some(from) = self.drag
            && !paper
            && id != from
            && let Some(cursor) = ui.input(|i| i.pointer.interact_pos())
            && r.contains(cursor)
            && ui.clip_rect().contains(cursor)
        {
            let into = layer.as_ref().is_some_and(|l| l.group)
                && (cursor.y - r.center().y).abs() < r.height() * 0.32;
            if into {
                ui.painter()
                    .rect_stroke(r, 3., Stroke::new(1.5, c.accent), StrokeKind::Inside);
                if ui.input(|i| i.pointer.any_released())
                    && let Err(msg) = desk.editor.place_layer(from, id, mousedraw_canvas::Placement::Inside)
                {
                    desk.message = msg;
                }
                return;
            }
            let above = cursor.y < r.center().y;
            let y = if above { r.top() } else { r.bottom() - 1.0 };
            ui.painter().line_segment(
                [pos2(r.left(), y), pos2(r.right(), y)],
                Stroke::new(2.0, C::from_rgb(53, 140, 241)),
            );
            if ui.input(|i| i.pointer.any_released()) {
                use mousedraw_canvas::Placement;
                let side=if above {Placement::Above}else{Placement::Below};
                if let Err(msg)=desk.editor.place_layer(from,id,side){desk.message=msg;}
            }
        }
    }

    fn rename(&mut self, ui: &mut Ui, desk: &mut Desk, title: Rect) {
        let Some(editing) = &mut self.edit else {
            return;
        };
        let hit = ui.put(
            title,
            egui::TextEdit::singleline(&mut editing.text)
                .id_salt(("layer-name", editing.id))
                .char_limit(150),
        );
        if editing.focus {
            hit.request_focus();
            editing.focus = false;
            return;
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.edit = None;
        } else if hit.lost_focus() || ui.input(|i| i.key_pressed(Key::Enter)) {
            let id = editing.id;
            let name = editing.text.trim().to_owned();
            if !name.is_empty()
                && desk
                    .editor
                    .doc()
                    .layers
                    .iter()
                    .any(|l| l.id == id && l.name != name)
            {
                edit(desk, "重命名图层", |d| {
                    if let Some(l) = d.layers.iter_mut().find(|l| l.id == id) {
                        l.name = name;
                    }
                });
            }
            self.edit = None;
        }
    }

    pub fn show(&mut self, ui: &mut Ui, desk: &mut Desk, r: Rect, c: Chrome,pending:&mut Option<super::Jump>) {
        let mut child = section(ui, "layer-body", r);
        let ui = &mut child;
        let controls = if r.height() >= 170.0 {
            98.0 + if self.search||self.filtering(){28.}else{0.}
        } else {
            0.0
        };
        let footer = if r.height() > 68.0 { 32.0 } else { 0.0 };
        let ribbon=if self.isolated.is_some()&&r.height()-controls-footer>64.{27.}else{0.};
        if controls > 0.0 {
            let panel = cell(r.left(), r.top(), r.width(), controls);
            ui.painter().rect_filled(panel, 0.0, c.sheet);
            self.controls(ui, desk, panel, c);
        }
        let list = cell(
            r.left(),
            r.top() + controls + ribbon,
            r.width(),
            r.height() - controls - footer - ribbon,
        );
        if ribbon>0.&&ui.put(cell(r.left()+4.,r.top()+controls,r.width()-8.,ribbon-2.),egui::Button::new("隔离图层　×　解除隔离").fill(c.pink)).clicked(){self.isolated=None;}
        let mut body = section(ui, "layer-list", list);
        let rows=self.row_ids(desk.editor.doc(),false);
        if controls>100.{
            let n=desk.editor.doc().layers.len()+usize::from(rows.last()==Some(&PAPER));
            let count=format!("{} / {n}",rows.len());
            end(ui,cell(r.right()-96.,r.top()+33.,63.,24.),&count,11.,c.sub);
        }
        self.select_result(desk,&rows);
        if rows.is_empty() {
            center(
                ui,
                cell(list.left(), list.top(), list.width(), 32.0),
                "没有匹配的图层",
                12.0,
                c.sub,
            );
        } else {
            egui::ScrollArea::vertical()
                .id_salt("visible-rows")
                .auto_shrink([false, false])
                .show_rows(&mut body, ROW, rows.len(), |ui, range| {
                    for i in range {
                        let (r, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                        self.row(ui, desk, r, c, i, &rows);
                    }
                });
        }
        if footer > 0.0 {
            self.footer(
                ui,
                desk,
                cell(r.left(), r.bottom() - footer, r.width(), footer),
                c,pending,
            );
        }
        let cancel = ui.input(|i| !i.focused || i.key_pressed(Key::Escape));
        if cancel || !ui.input(|i| i.pointer.any_down()) {
            self.drag = None;
            if let Some(sweep) = self.sweep.take()
                && !cancel
            {
                self.solo=None;
                edit(desk, "显示或隐藏图层", |d| {
                    set_visible(d, &sweep)
                });
            }
            self.finish_scrub(desk,cancel);
        }
        self.thumbs
            .retain(|_, thumb| thumb.used == desk.frame_count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mousedraw_canvas::{Depth, Editor};

    #[test]
    fn a_layer_popup_scrub_is_applied_once_only_to_the_original_target(){
        let mut d=Desk::new(Default::default(),true,None);
        let mut p=LayerPanel::default();
        let id=d.editor.doc().active;
        let make=|d:&Desk|Scrub{project:d.projects.current.key,revision:d.editor.revision(),
            selected:HashSet::new(),id,fill:false,value:39.,start:100.};
        let rev=d.editor.revision();
        p.scrub=Some(make(&d));
        p.finish_scrub(&mut d,true);
        p.scrub=Some(Scrub{project:d.projects.current.key.wrapping_add(1),..make(&d)});
        p.finish_scrub(&mut d,false);
        p.scrub=Some(make(&d));
        p.selected.insert(id);
        p.finish_scrub(&mut d,false);
        p.selected.clear();
        assert_eq!(d.editor.revision(),rev);
        p.scrub=Some(make(&d));
        p.finish_scrub(&mut d,false);
        assert_eq!(d.editor.doc().active_layer().opacity,amount(39.));
        let committed=d.editor.revision();
        assert_ne!(rev,committed);
        p.finish_scrub(&mut d,false);
        assert_eq!(d.editor.revision(),committed);
    }

    #[test]
    fn group_solo_restores_a_hidden_parent_and_never_enables_its_hidden_children(){
        let mut d=Desk::new(Default::default(),true,None);
        let mut panel=LayerPanel::default();
        d.editor.add_layer().unwrap();
        d.editor.add_layer().unwrap();
        d.editor.group_layers(&[2,3]).unwrap();
        let group=d.editor.doc().active;
        d.editor.edit("合成图层组",|doc|{
            doc.active_mut().visible=false;
            doc.layer_mut(2).unwrap().visible=false;
            Ok(())
        }).unwrap();
        let visible=|d:&Desk|[1,group,2,3].map(|id|d.editor.doc().layer(id).unwrap().visible);
        let original=visible(&d);
        assert!(panel.invoke(&mut d,128));
        assert_eq!(visible(&d),[false,true,false,true]);
        panel.solo_layer(&mut d,2);
        assert_eq!(visible(&d),[false,true,true,false]);
        panel.solo_layer(&mut d,group);
        assert_eq!(visible(&d),[false,true,false,true]);
        panel.solo_layer(&mut d,group);
        assert_eq!(visible(&d),original);
    }

    #[test]
    fn unchecking_the_active_layer_makes_another_selected_layer_active(){
        let mut desk=Desk::new(Default::default(),true,None);
        desk.editor.add_layer().unwrap();desk.editor.add_layer().unwrap();
        let mut panel=LayerPanel::default();panel.toggle_multi(&desk);
        panel.toggle_member(&mut desk,2);
        assert_eq!(desk.editor.doc().active,2);
        panel.toggle_member(&mut desk,2);
        assert_eq!(desk.editor.doc().active,3);
        assert_eq!(panel.selected_layers(desk.editor.doc()),[3]);
        panel.toggle_member(&mut desk,3);
        assert_eq!(panel.selected_layers(desk.editor.doc()),[3]);
        panel.toggle_member(&mut desk,1);
        panel.run(&mut desk,Action::Remove);
        assert_eq!(desk.editor.doc().layers.len(),1);
        assert_eq!(desk.editor.doc().active,2);
        assert!(desk.editor.undo());
        assert_eq!(desk.editor.doc().layers.len(),3);
    }
    #[test]
    fn isolation_changes_only_the_list_and_uses_document_order(){
        let mut d=Document::new(12,4,Depth::Eight).unwrap();
        d.layers.push(Layer::empty(2,"底色"));
        d.layers.push(Layer::empty(3,"线稿"));
        let mut panel=LayerPanel::default();
        panel.replace_selection(&d,&[1,3]);
        panel.toggle_isolation(&d);
        assert_eq!(panel.list_ids(&d),vec![3,1]);
        assert!(d.layers.iter().all(|l|l.visible));
        panel.toggle_isolation(&d);
        assert_eq!(panel.list_ids(&d),vec![3,2,1]);
    }
    #[test]
    fn eye_drag_spans_skipped_rows_in_one_undo() {
        let mut doc = Document::new(12, 8, Depth::Eight).unwrap();
        for i in 2..=5 {
            doc.layers.push(Layer::empty(i, "layer"));
        }
        let mut editor = Editor::new(doc);
        let mut stroke = Sweep {
            show: false,
            previous: 0,
            ids: HashSet::from([5]),
        };
        stroke.visit(5, &[5, 4, 3, 2, 1, PAPER]);
        editor
            .edit("显示或隐藏图层", |d| {
                set_visible(d, &stroke);
                Ok(())
            })
            .unwrap();
        assert!(editor.doc().layers.iter().all(|l| !l.visible));
        assert!(editor.doc().paper.is_none());
        assert!(editor.undo());
        assert!(editor.doc().layers.iter().all(|l| l.visible));
        assert_eq!(editor.doc().paper, Some([u16::MAX; 4]));
    }

    #[test]
    fn sparse_thumbnail_has_a_fixed_pixel_budget() {
        let plane = Tiles::default();
        let thumb = small_image(&plane, [65536, 65536], false, 0);
        assert_eq!(thumb.size, [46, 46]);
        assert!(plane.is_empty());
        assert!(thumb.pixels.iter().all(|p| *p == C::TRANSPARENT));
    }
}
