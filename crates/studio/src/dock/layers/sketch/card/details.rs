//! Full-page actions share the same commands, locks and document guards
//! as the ordinary layer panel. Keep the scrolling contents separate from
//! the stationary return and close buttons.
use super::super::*;
use super::Choice;
use super::super::super::swipe::EditorKind;
use mousedraw_canvas::effect;

pub(super) type Entry=(&'static str,Icon,bool,bool,Choice);

pub(super) fn cells(panel:&LayerPanel,d:&Desk) -> Vec<Entry> {
    let doc=d.editor.doc();
    let l=doc.active_layer();
    let parent=doc.ancestors(l.id).any(|p|p.locked);
    let locked=l.locked||parent;
    let adjustment=effect::adjustment(l);
    let source=EditorKind::of(l);
    let stacked=effect::has_stack(l);
    let base=l.clip || doc.layers.iter().take_while(|p|p.id!=l.id).any(|p|p.parent==l.parent && !p.clip);
    let can_clear = !locked && !l.group && !l.lock_pixels && !l.alpha_lock
        && !effect::editing(l) && paper::background(doc).is_none_or(|p|p.id!=l.id);
    let below = doc.layers.iter().take_while(|p|p.id!=l.id).filter(|p|p.parent==l.parent).last();
    let merge= !locked && !l.group && below.is_some_and(|p| !p.locked && !p.group);
    let solo=panel.solo.as_ref().is_some_and(|s|s.project==d.projects.current.key && s.target==l.id);
    let mut grid:Vec<Entry>=Vec::with_capacity(24);
    grid.push(("快速导出",Icon::Image,!adjustment,false,Choice::Export));
    grid.push(("载入选区",Icon::Scan,true,false,Choice::Selection(false)));
    grid.push(("图层样式",Icon::Blend,!locked && !adjustment,false,Choice::Style));
    grid.push(("清除图层",Icon::BrushCleaning,can_clear,false,Choice::Apply(Action::Clear)));
    grid.push(("透明锁定",Icon::Grid2X2,!locked,l.alpha_lock,Choice::Apply(Action::Alpha)));
    grid.push((if l.clip {"释放剪贴"}else{"剪贴蒙版"},Icon::CornerDownRight,!locked&&base,l.clip,Choice::Apply(Action::Clip)));
    grid.push((if l.mask.is_some(){"编辑蒙版"}else{"添加蒙版"},Icon::CircleDot,!locked,l.mask.is_some(),
        Choice::Apply(if l.mask.is_some(){Action::EditMask(true)}else{Action::Reveal(true)})));
    if l.mask.is_some() {
        grid.push(("蒙版选区",Icon::CircleDashed,true,false,Choice::Selection(true)));
        grid.push((if l.mask_linked{"取消链接"}else{"链接蒙版"},if l.mask_linked{Icon::Unlink2}else{Icon::Link2},
            !locked,l.mask_linked,Choice::LinkMask(!l.mask_linked)));
        grid.push((if l.mask_enabled{"停用蒙版"}else{"启用蒙版"},Icon::CircleDot,!locked,l.mask_enabled,
            Choice::Apply(Action::Mask)));
        grid.push(("查看蒙版",Icon::Eye,true,d.mask_is_gray(),Choice::Gray));
    }
    if mousedraw_canvas::vector_mask::get(doc,l.id).is_some() {
        grid.push(("矢量蒙版",Icon::Pencil,!locked,false,Choice::Command(151)));
    }
    if let Some(kind)=source {
        let caption=match kind {
            EditorKind::Text=>"编辑文字",
            EditorKind::Vector=>"编辑形状",
            EditorKind::Gradient=>"编辑填充",
            EditorKind::Adjustment=>"编辑调整",
            EditorKind::Smart=>"编辑内容",
        };
        grid.push((caption,Icon::Pencil,!locked,false,Choice::Edit(kind)));
        grid.push(("栅格化",Icon::Grid2X2,!locked,false,Choice::Command(137)));
    }
    grid.push((if stacked {"编辑滤镜"}else{"滤镜"},Icon::SlidersHorizontal,!locked && !adjustment,false,
        Choice::Command(if stacked{321}else{319})));
    grid.push(("复制图层",Icon::Copy,true,false,Choice::Apply(Action::Duplicate)));
    grid.push((if l.locked{"解锁图层"}else{"锁定图层"},if l.locked{Icon::Lock}else{Icon::LockOpen},
        !parent,l.locked,Choice::Apply(Action::Lock)));
    grid.push((if solo{"恢复显示"}else{"单独显示"},Icon::Eye,true,solo,Choice::Command(128)));
    grid.push(("参照图层",Icon::Scan,true,paper::reference(l),Choice::Command(138)));
    grid.push(("向下合并",Icon::Layers,merge,false,Choice::Apply(Action::Merge)));
    grid.push(("图层复合",Icon::Layers,true,false,Choice::Command(406)));
    grid.push(("删除图层",Icon::Trash2,!locked && doc.layers.len()>1,false,
        Choice::Page(Page::Delete(d.editor.revision()))));
    grid
}

pub(super) fn actions(ui:&mut Ui,grid:Vec<Entry>,row:f32) -> Option<Choice>{
    let c=Chrome::from_visuals(ui.visuals());
    let gap=4.;
    let w=(ui.available_width()-gap*2.)/3.;
    let count=grid.len().div_ceil(3);
    let (r,_)=ui.allocate_exact_size(vec2(ui.available_width(),count as f32*(row+gap)-gap),Sense::hover());
    for (n,(label,icon,enabled,active,action)) in grid.into_iter().enumerate() {
        let b=cell(r.left()+(n%3) as f32*(w+gap),r.top()+(n/3) as f32*(row+gap),w,row);
        #[cfg(test)]
        ui.data_mut(|m|m.insert_temp(egui::Id::new(("sketch-detail-cell",label)),(b,enabled)));
        if !b.intersects(ui.clip_rect()){ continue; }
        let hit=ui.interact(b,ui.make_persistent_id(("detail",label)),
            if enabled {Sense::click()} else {Sense::hover()});
        if active || enabled && (hit.hovered()||hit.is_pointer_button_down_on()) {
            ui.painter().rect_filled(b,7.,if active {c.pink} else {c.hover});
        }
        let ink=if !enabled {c.sub.gamma_multiply(0.46)}
            else if active || label=="删除图层"&& hit.hovered(){c.accent}else{c.text};
        glyph(ui,cell(b.left(),b.top()+3.,b.width(),row-26.),icon,19.,ink);
        center(ui,cell(b.left(),b.bottom()-24.,b.width(),21.),label,12.,ink);
        if enabled && hit.clicked(){ return Some(action); }
    }
    None
}
