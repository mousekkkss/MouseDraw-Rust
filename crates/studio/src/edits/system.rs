//! Image exchange is opt-in. Text widgets, action replay and the normal
//! copy buffer never poll or change the operating system's clipboard.
use super::*;
use mousedraw_canvas::{Depth, tiles::BYTES};
use mousedraw_interchange::clipboard as image;
use std::sync::Arc;
pub use image::Format as ImageFormat;

/// Encoded data and OS allocations are prepared on a worker. Publish only
/// after the UI has rechecked the exact document, selection and revision.
pub type Prepared = Box<dyn FnOnce() -> std::result::Result<(),String> + Send>;

pub trait ImageClipboard: Send + Sync {
    fn sequence(&self) -> u32;
    fn read(&self, sequence:u32, max:usize) -> std::result::Result<(ImageFormat,Vec<u8>),String>;
    fn prepare(&self, sequence:u32, images:Vec<(ImageFormat,Vec<u8>)>)
        -> std::result::Result<Prepared,String>;
}

impl crate::App {
    pub fn set_image_clipboard(&mut self, backend: Arc<dyn ImageClipboard>) {
        self.desk.edits.system = Some(backend);
    }
}

fn insert(mut doc:Document, input:image::Bitmap, budget:usize, ctx:&Context) -> Result<Outcome> {
    let image::Bitmap {size,depth,pixels,warnings} = input;
    let target = doc.dimensions();
    let fit = crate::interchange::placing::placement(size,target,0);
    let reserve = pixels.len().saturating_mul(BYTES+512);
    let room = budget.checked_sub(reserve).ok_or("剪贴板图像超出本次内存预算")?;
    let mut layer = Layer::empty(doc.next_id(),"剪贴板");
    layer.pixels = if size == target && (doc.depth == Depth::Sixteen || depth == doc.depth) {
        pixels
    } else {
        let mut tmp = Document::new(size[0],size[1],depth)?;
        tmp.paper = None;
        tmp.active_mut().pixels = pixels;
        mousedraw_output::place(&tmp,fit,target,doc.depth,room,ctx)?
    };
    let active = doc.active_layer();
    layer.parent = if active.group { Some(active.id) } else { active.parent };
    if layer.parent.is_some_and(|p| !doc.editable(p)) {
        return Err("目标图层组已锁定或隐藏".into());
    }
    let slot = doc.active_index().ok_or("原图层已变化")? + usize::from(!active.group);
    let id = layer.id;
    doc.layers.insert(slot,layer);
    doc.active = id;
    doc.edit_mask = false;
    doc.canonicalize()?;
    let mut out = Outcome::update(doc);
    out.message = if warnings.is_empty() {
        format!("已粘贴系统图片 · {} × {} 像素",fit[0],fit[1])
    } else { warnings.join(" · ") };
    Ok(out)
}

impl Desk {
    pub(crate) fn has_system_images(&self) -> bool { self.edits.system.is_some() }

    pub(crate) fn system_image_ready(&self) -> bool {
        self.edits.system.is_some() && !self.gallery.open && !self.edits.modal()
            && !self.geometry.active() && !self.actions.modal() && !self.repeat.active()
            && !self.paths.busy() && !self.paths.modal() && !self.paths.editing()
            && self.input.contact.is_none()
    }

    pub(crate) fn system_image_menu(&mut self, ui:&mut Ui) {
        if self.edits.system.is_none() { return; }
        let enabled = self.system_image_ready();
        if ui.add_enabled(enabled,egui::Button::new("以新图层粘贴系统图片")).clicked() {
            ui.close_menu();
            self.exchange_image(SystemImage::Paste);
        }
        ui.add_enabled_ui(enabled,|ui| {
            ui.menu_button("复制到系统剪贴板", |ui| {
                for (merged,label) in [(false,"复制当前图层或选区"),(true,"合并复制可见图层")] {
                    if ui.button(label).clicked() {
                        ui.close_menu();
                        self.exchange_image(if merged { SystemImage::Merged } else { SystemImage::Copy });
                    }
                }
            });
        });
    }

    pub(crate) fn exchange_image(&mut self, action: crate::edits::SystemImage) {
        if !self.system_image_ready() || !self.selection_finish() { return; }
        match action {
            crate::edits::SystemImage::Paste => { self.paste_system_image(); }
            crate::edits::SystemImage::Copy => self.copy_system_image(false),
            crate::edits::SystemImage::Merged => self.copy_system_image(true),
        }
    }

    pub(super) fn paste_system_image(&mut self) -> bool {
        if !self.system_image_ready() { return false; }
        let Some(backend) = self.edits.system.clone() else { return false; };
        let stamp = backend.sequence();
        let action = self.external_image_action();
        self.submit_recorded("以新图层粘贴系统图片",action,move |doc,budget,ctx| {
            let limit = image::MAX_BYTES.min(budget/2);
            let (format,data) = backend.read(stamp,limit)?;
            if data.len() > limit { return Err("系统图片超过本次内存预算".into()); }
            ctx.checkpoint()?;
            let bitmap = image::decode(format,&data,budget.saturating_sub(data.capacity()),ctx)?;
            drop(data);
            insert(doc,bitmap,budget,ctx)
        });
        true
    }

    pub(super) fn copy_system_image(&mut self, merged:bool) {
        if !self.system_image_ready() { return; }
        let Some(backend) = self.edits.system.clone() else { return; };
        let stamp = backend.sequence();
        self.submit_edit("复制到系统剪贴板",move |doc,budget,ctx| {
            let mut work = Work::new(ctx,budget);
            let clip = edit::copy(&doc,merged,&mut work)?;
            let mut packed = Vec::new();
            // Reserve a second allocation for each moveable Windows block.
            // Preserve the PNG even when memory rules out a second format.
            let mut left = work.remaining() / 2;
            for format in [ImageFormat::Png,ImageFormat::DibV5] {
                ctx.checkpoint()?;
                let result = image::encode(format,clip.size,clip.depth,&clip.pixels,left,ctx);
                match result {
                    Ok(data) if data.capacity() <= left => {
                        left -= data.capacity();
                        packed.push((format,data));
                    }
                    Err(msg) if packed.is_empty() => return Err(msg),
                    _ if packed.is_empty() => return Err("复制图片超出内存预算".into()),
                    _ => break,
                }
            }
            drop(clip);
            ctx.checkpoint()?;
            let message = if packed.len()==1 { "已复制 PNG 到系统剪贴板" } else { "已复制图片到系统剪贴板" };
            let publish = backend.prepare(stamp,packed)?;
            Ok(Outcome{publish:Some(publish),message:message.into(),..Default::default()})
        });
    }
}
