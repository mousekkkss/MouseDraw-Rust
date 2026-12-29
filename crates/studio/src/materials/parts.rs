//! Explicit import of embedded images. Only checked items are registered.
use super::*;
use sha2::{Digest, Sha256};
use std::io::Read;

pub(super) struct Part {
    pub title: String,
    pub image: Texture,
    pub kind: Kind,
    pub marked: bool,
    pub handle: Option<egui::TextureHandle>,
    preview: Arc<egui::ColorImage>,
}
fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}
pub(super) fn tool_file(path: &Path) -> bool {
    matches!(extension(path).as_str(), "tool" | "sut" | "sutg" | "layer")
}
pub(super) fn read(path: &Path, budget: usize, ctx: &materials::Context) -> Result<Vec<Part>> {
    let input = std::fs::File::open(path).map_err(|_| "无法读取所选贴图文件")?;
    let max = (64 * MIB).min(budget / 4);
    let mut bytes = Vec::new();
    input
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "贴图读取失败")?;
    if bytes.is_empty() || bytes.len() > max {
        return Err("所选文件为空或超过内存上限".into());
    }
    ctx.checkpoint()?;
    if extension(path) == "layer" {
        let texture = mousedraw_brushio::layer_image(&bytes, budget)?;
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("图像素材");
        if texture.width() as usize * texture.height() as usize * 16 > budget {
            return Err("图层超出内存预算".into());
        }
        return Ok(vec![Part::new(name.into(), texture, Kind::Image)]);
    }
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("子工具名称不可读")?;
    let presets = mousedraw_brushio::tool_images(name, &bytes, budget)?;
    drop(bytes);
    inspect(presets.into_iter().map(|p| (p.name, p.brush)), budget, ctx)
}
impl Part {
    fn new(name: String, image: Texture, kind: Kind) -> Self {
        let preview = materials::Preview::render(materials::texture_image(&image), 132);
        let size = [preview.width as usize, preview.height as usize];
        let preview = Arc::new(egui::ColorImage::from_rgba_unmultiplied(
            size,
            &preview.pixels,
        ));
        Self {
            title: clean(&name),
            image,
            kind,
            marked: true,
            handle: None,
            preview,
        }
    }
    pub fn show(&mut self, ui: &mut Ui) {
        let texture = self.handle.get_or_insert_with(|| {
            ui.ctx().load_texture(
                "贴图预览",
                egui::ImageData::Color(self.preview.clone()),
                egui::TextureOptions::LINEAR,
            )
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.marked, "");
            let (rect, response) = ui.allocate_exact_size(Vec2::splat(58.), Sense::click());
            viewport::backdrop(ui, rect, Surface::Light);
            let s = texture.size_vec2();
            let fit = Rect::from_center_size(rect.center(), s * (52. / s.x.max(s.y)));
            ui.painter().image(
                texture.id(),
                fit,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                C::WHITE,
            );
            if response.clicked() {
                self.marked = !self.marked;
            }
            ui.vertical(|ui| {
                ui.add(egui::Label::new(&self.title).truncate());
                ui.small(format!(
                    "{}  ·  {} × {} px",
                    self.kind.name(),
                    self.image.width(),
                    self.image.height()
                ));
            });
        });
    }
}
pub(super) fn inspect(
    sources: impl IntoIterator<Item = (String, Brush)>,
    budget: usize,
    ctx: &materials::Context,
) -> Result<Vec<Part>> {
    let mut parts = Vec::new();
    let mut seen = BTreeSet::new();
    let mut total = 0usize;
    let mut add = |title: String, image: Texture, kind: Kind| -> Result<()> {
        ctx.checkpoint()?;
        let mut hash = Sha256::new();
        hash.update(image.width().to_le_bytes());
        hash.update(image.height().to_le_bytes());
        hash.update(bytemuck::cast_slice::<u16, u8>(image.coverage()));
        if let Some(rgb) = image.rgb() {
            hash.update(bytemuck::cast_slice::<[u16; 3], u8>(rgb));
        }
        if !seen.insert(hash.finalize()) {
            return Ok(());
        }
        let area = image.width() as usize * image.height() as usize;
        total += area * if image.rgb().is_some() { 8 } else { 2 };
        if total + area * 8 > budget || parts.len() >= 64 {
            return Err("贴图过多，请分批选择较小的子工具".into());
        }
        parts.push(Part::new(title, image, kind));
        Ok(())
    };
    for (name, brush) in sources {
        if let Some(seq) = brush.sequence {
            for (i, image) in seq.tips.into_iter().enumerate() {
                add(format!("{name} · 笔尖 {}", i + 1), image, Kind::Tip)?;
            }
        }
        if let Some(image) = brush.tip {
            add(format!("{name} · 笔尖"), image, Kind::Tip)?;
        }
        if let Some(image) = brush.texture {
            add(format!("{name} · 纸纹"), image, Kind::Texture)?;
        }
        if let Some(image) = brush.dual.and_then(|v| v.tip) {
            add(format!("{name} · 第二笔尖"), image, Kind::Tip)?;
        }
    }
    if parts.is_empty() {
        return Err("此工具没有可用的独立贴图，请在笔刷库中使用".into());
    }
    Ok(parts)
}
pub(super) fn store(
    items: Vec<(String, Texture, Kind)>,
    lib: &Library,
    budget: usize,
    ctx: &materials::Context,
) -> Result<Collection> {
    let mut output = Collection::default();
    for (name, img, kind) in items {
        ctx.checkpoint()?;
        if img.width() as usize * img.height() as usize * 16 > budget {
            return Err("贴图超出内存预算".into());
        }
        let item = Material::from_image(&name, kind, materials::texture_image(&img))?;
        output.cards.push(lib.store(item)?);
    }
    Ok(output)
}
