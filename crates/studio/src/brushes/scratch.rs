use super::*;
use crate::widgets::{color, icon};
use crate::{Phase, Pointer, Source};
use egui::{ColorImage, Pos2, Rect, TextureOptions};
use lucide_icons::Icon;
use mousedraw_canvas::rgba16;
use std::collections::HashMap;

#[derive(Clone, PartialEq)]
pub(super) struct Swatch {
    pub brush: Brush,
    pub tool: Tool,
    pub rgb: [u8; 3],
    pub bg: [u8; 3],
    pub variant: u8,
    pub small: bool,
}
fn rgba(rgb: [u8; 3]) -> [u16; 4] {
    rgba16([rgb[0], rgb[1], rgb[2], 255])
}
fn make_base(w: u32, h: u32, tool: Tool, bg: [u8; 3], ink: [u8; 3]) -> Editor {
    let mut doc = Document::new(w, h, Depth::Sixteen).unwrap();
    doc.paper = Some(rgba(bg));
    if tool != Tool::Brush {
        for y in 0..h {
            let mut x = 0;
            while x < w {
                let row = doc.active_mut().pixels.row_mut(x, y, w);
                for (offset, pixel) in row.iter_mut().enumerate() {
                    *pixel =
                        if tool == Tool::Eraser || ((x as usize + offset) / 33).is_multiple_of(2) {
                            rgba(ink)
                        } else {
                            rgba([54, 144, 195])
                        };
                }
                x += row.len() as u32;
            }
        }
    }
    let mut editor = Editor::new(doc);
    editor.set_history_limit(16 << 20, 20);
    editor
}
fn read(editor: &Editor, transparent: bool) -> ColorImage {
    let doc = editor.doc();
    let mut image = ColorImage::new(
        [doc.width as usize, doc.height as usize],
        Color32::TRANSPARENT,
    );
    for y in 0..doc.height {
        for x in 0..doc.width {
            let [r, g, b, a] = rgba8(sample(doc, x, y, !transparent));
            image[(x as usize, y as usize)] = Color32::from_rgba_unmultiplied(r, g, b, a);
        }
    }
    image
}
fn example(request: &Swatch) -> ColorImage {
    let Swatch {
        brush,
        tool,
        rgb,
        bg,
        small,
        variant,
    } = request;
    let (w, h) = if *small { (190, 42) } else { (512, 148) };
    let mut editor = make_base(w, h, *tool, *bg, *rgb);
    let mut b = brush.clone();
    b.background = (*bg).map(|v| u16::from(v) * 257);
    let shrink = (h as f32 * 0.58 / b.size).min(1.);
    b.size = (b.size * shrink).max(if *small { 1.5 } else { 1. });
    if b.taper_unit == mousedraw_ink::TaperUnit::Pixels {
        b.taper_start *= shrink;
        b.taper_end *= shrink;
    }
    b.document_per_pixel = 1.;
    let spec = StrokeSpec {
        brush: b,
        color: rgba(*rgb),
        tool: *tool,
        seed: 54,
    };
    let line = |editor: &mut Editor, start: f32, end: f32, mode: u8| {
        editor.begin(spec.clone());
        for k in 0..=96 {
            let t = k as f32 / 96.;
            let envelope = (t * std::f32::consts::PI).sin();
            let x = 0.04 + 0.92 * t;
            let y = if mode == 0 {
                0.5 + 0.225 * (t * std::f32::consts::TAU).sin()
            } else {
                0.5
            };
            let pressure = match mode {
                0 => 0.15 + 0.85 * envelope,
                1 => 0.92,
                _ => 0.06 + t * 0.94,
            };
            editor.push(InkPoint {
                x: (start + (end - start) * x) * w as f32,
                y: y * h as f32,
                pressure,
                time_us: k * 6000,
                tilt_x: 0.55 * envelope,
                tilt_y: 0.15,
                azimuth: 0.25 + t * 0.6,
            });
        }
        editor.end();
    };
    if *variant == 3 {
        for i in 0..7 {
            editor.begin(spec.clone());
            editor.push(InkPoint::new(
                (i as f32 + 0.5) * w as f32 / 7.,
                h as f32 * 0.5,
                (i + 1) as f32 / 7.,
                0,
            ));
            editor.end();
        }
    } else {
        line(&mut editor, 0., 1., *variant);
    }
    read(&editor, *small && *tool != Tool::Smudge)
}

#[derive(Default)]
struct Renderer {
    send: Option<SyncSender<(String, Swatch)>>,
    ready: Option<Receiver<(String, Swatch, ColorImage)>>,
    pending: BTreeSet<String>,
    images: HashMap<String, (Swatch, TextureHandle, u64)>,
    tick: u64,
}
impl Renderer {
    fn start(&mut self) {
        let (tx, inbox) = mpsc::sync_channel::<(String, Swatch)>(10);
        let (out, rx) = mpsc::sync_channel(5);
        if std::thread::Builder::new()
            .name("brush-examples".into())
            .spawn(move || {
                while let Ok((key, request)) = inbox.recv() {
                    let image = example(&request);
                    if out.send((key, request, image)).is_err() {
                        break;
                    }
                }
            })
            .is_ok()
        {
            self.send = Some(tx);
            self.ready = Some(rx);
        }
    }
    fn get(&mut self, ui: &Ui, key: &str, b: &Swatch) -> Option<&TextureHandle> {
        self.tick = self.tick.saturating_add(1);
        if self.send.is_none() {
            self.start();
        }
        if let Some(rx) = &self.ready {
            while let Ok((k, req, image)) = rx.try_recv() {
                self.pending.remove(&k);
                let tex = ui
                    .ctx()
                    .load_texture("brush-preview", image, TextureOptions::LINEAR);
                self.images.insert(k, (req, tex, self.tick));
            }
        }
        if self.images.len() > 80
            && let Some(oldest) = self
                .images
                .iter()
                .min_by_key(|(_, v)| v.2)
                .map(|(k, _)| k.clone())
        {
            self.images.remove(&oldest);
        }
        let item = self.images.get_mut(key);
        if item.as_ref().is_none_or(|(stored, _, _)| stored != b)
            && !self.pending.contains(key)
            && let Some(tx) = &self.send
            && tx.try_send((key.to_owned(), b.clone())).is_ok()
        {
            self.pending.insert(key.to_owned());
        }
        if !self.pending.is_empty() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
        item.map(|t| {
            t.2 = self.tick;
            &t.1
        })
    }
}

#[derive(Default)]
pub(super) struct Preview {
    gallery: Renderer,
    studio: Renderer,
    variant: u8,
    sheet: Option<Editor>,
    tex: Option<TextureHandle>,
    dark: bool,
    restore: Option<Tool>,
    surface: Option<(Rect, Rect, egui::LayerId)>,
    contact: Option<(Source, u64)>,
    pressure: f32,
    repaint: bool,
}
fn show_image(ui: &Ui, tex: &TextureHandle, rect: Rect) {
    ui.painter().image(
        tex.id(),
        rect,
        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        Color32::WHITE,
    );
}
impl Preview {
    pub(super) fn reset(&mut self) {
        self.surface = None;
        self.contact = None;
        if let Some(e) = &mut self.sheet
            && e.drawing()
        {
            e.end();
        }
        self.tex = None;
        self.studio.images.clear();
        self.gallery.images.clear();
    }
    pub(super) fn strip(&mut self, ui: &Ui, key: &str, brush: &Brush, rect: Rect) {
        let rgb = if ui.visuals().dark_mode {
            [248; 3]
        } else {
            [38; 3]
        };
        let req = Swatch {
            brush: brush.clone(),
            rgb,
            bg: [0; 3],
            small: true,
            variant: 0,
            tool: Tool::Brush,
        };
        if let Some(tex) = self.gallery.get(ui, key, &req) {
            show_image(ui, tex, rect);
        }
    }
    pub(super) fn panel(
        &mut self,
        ui: &mut Ui,
        brush: &Brush,
        tool: Tool,
        rgb: &mut [u8; 3],
        bg: &mut [u8; 3],
    ) {
        ui.horizontal(|ui| {
            ui.strong("笔迹预览");
            ui.colored_label(color(ui).sub, format!("{:.1} px", brush.size));
        });
        let width = ui.available_width().max(42.);
        let (rect, _) =
            ui.allocate_exact_size(vec2(width, (width / 3.47).clamp(78., 180.)), Sense::hover());
        let req = Swatch {
            brush: brush.clone(),
            tool,
            rgb: *rgb,
            bg: *bg,
            variant: self.variant,
            small: false,
        };
        if let Some(tex) = self.studio.get(ui, "studio", &req) {
            show_image(ui, tex, rect);
        }
        ui.horizontal_wrapped(|ui| {
            for (i, t) in ["波形", "直线", "渐压", "点按"].iter().enumerate() {
                ui.selectable_value(&mut self.variant, i as u8, *t);
            }
            ui.color_edit_button_srgb(rgb);
            if icon(ui, Icon::ArrowLeftRight, "交换前后景色", false, 23.).clicked() {
                std::mem::swap(rgb, bg);
            }
            ui.color_edit_button_srgb(bg);
        });
        ui.separator();
        let mut dirty = false;
        ui.horizontal(|ui| {
            ui.strong("试笔");
            if icon(ui, Icon::Undo2, "撤销", false, 28.).clicked()
                && let Some(s) = &mut self.sheet
            {
                dirty = s.undo();
            }
            if icon(ui, Icon::Redo2, "重做", false, 28.).clicked()
                && let Some(s) = &mut self.sheet
            {
                dirty = s.redo();
            }
            if icon(ui, Icon::Moon, "深色背景", self.dark, 28.).clicked() {
                self.dark = !self.dark;
                self.sheet = None;
            }
            if icon(ui, Icon::Trash2, "清空试笔", false, 28.).clicked() {
                self.sheet = None;
            }
        });
        if self.sheet.is_none() || self.restore != Some(tool) {
            let bg = if self.dark { [40, 40, 45] } else { [254; 3] };
            self.sheet = Some(make_base(512, 234, tool, bg, *rgb));
            self.restore = Some(tool);
            dirty = true;
        }
        let Some(editor) = self.sheet.as_mut() else {
            return;
        };
        let (r, _) = ui.allocate_exact_size(vec2(width, width * 234. / 512.), Sense::hover());
        self.surface = Some((r, r.intersect(ui.clip_rect()), ui.layer_id()));
        dirty |= std::mem::take(&mut self.repaint);
        if dirty || self.tex.is_none() {
            let img = read(editor, false);
            if let Some(handle) = &mut self.tex {
                handle.set(img, TextureOptions::LINEAR);
            } else {
                self.tex = Some(
                    ui.ctx()
                        .load_texture("test-ink", img, TextureOptions::LINEAR),
                );
            }
        }
        if let Some(image) = &self.tex {
            show_image(ui, image, r);
        }
    }
}
impl Desk {
    pub(crate) fn end_tryout(&mut self) {
        let pad = &mut self.catalogue.preview;
        if pad.contact.take().is_some()
            && let Some(editor) = &mut pad.sheet
        {
            editor.end();
            pad.repaint = true;
        }
        pad.surface = None;
    }
    pub(crate) fn tryout(&mut self, p: Pointer, pos: Pos2) -> bool {
        if !self.catalogue.studio || self.close {
            return false;
        }
        let pad = &mut self.catalogue.preview;
        let Some((r, visible, layer)) = pad.surface else {
            return false;
        };
        let Some(editor) = &mut pad.sheet else {
            return false;
        };
        if let Some(active) = pad.contact {
            if active != (p.source, p.id) {
                return true;
            }
        } else {
            if p.phase != Phase::Down
                || !visible.contains(pos)
                || self.context.layer_id_at(pos) != Some(layer)
            {
                return false;
            }
            if p.source == Source::Finger && !self.finger_paint {
                return false;
            }
            let tool = if p.source == Source::Eraser {
                Tool::Eraser
            } else {
                self.tool
            };
            let mut b = self.brushes[slot(tool)].clone();
            b.background = self.background.map(|v| u16::from(v) * 257);
            b.document_per_pixel = 512. / r.width() / self.ppp;
            let spec = StrokeSpec {
                brush: b,
                color: rgba(self.color),
                seed: editor.revision() + 17,
                tool,
            };
            if !editor.begin(spec) {
                return false;
            }
            pad.contact = Some((p.source, p.id));
            pad.pressure = 0.005;
        }
        if matches!(p.phase, Phase::Down | Phase::Move | Phase::Up) {
            if p.source == Source::Mouse || p.source == Source::Finger {
                pad.pressure = 1.;
            } else if p.pressure.is_finite() && p.pressure > 0. {
                pad.pressure = self.controls.pressure(p.pressure);
            }
            let xy = (pos - r.min) * 512. / r.width();
            editor.push(InkPoint {
                x: xy.x,
                y: xy.y,
                pressure: pad.pressure,
                time_us: p.time_us,
                tilt_x: p.tilt_x,
                tilt_y: p.tilt_y,
                azimuth: p.azimuth,
            });
        }
        if p.phase == Phase::Cancel {
            editor.cancel();
            pad.contact = None;
        }
        if p.phase == Phase::Up {
            editor.end();
            pad.contact = None;
        }
        pad.repaint = true;
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thumbnail_has_authentic_pressure_and_no_background() {
        let p = Swatch {
            brush: Brush::studio_default(Tool::Brush),
            tool: Tool::Brush,
            rgb: [200; 3],
            bg: [255; 3],
            variant: 0,
            small: true,
        };
        let image = example(&p);
        assert!(image.pixels.iter().any(|p| p.a() == 255));
        assert_eq!(image[(0, 0)].a(), 0);
        let erased = example(&Swatch {
            tool: Tool::Eraser,
            small: false,
            ..p
        });
        assert!(erased.pixels.iter().any(|p| p.r() > 220));
    }
}
