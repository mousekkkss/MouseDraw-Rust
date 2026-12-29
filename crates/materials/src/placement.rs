//! Build a detached document. A caller must compare the project and revision
//! before installing the result as one editor transaction.
use super::{Card, Context, Library, MIB, Material, Origin, Result, guard};
use image::{ImageBuffer, Rgba};
use mousedraw_canvas::{
    Blend, Color, Depth, Document, EDGE, Layer, MAX_LAYERS, PIXELS, Tile, rgba8, rgba16, tiles,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Arrange {
    #[default]
    Stack,
    Grid,
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fit {
    #[default]
    Auto,
    Actual,
    Contain,
    Cover,
    Stretch,
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Repeat {
    #[default]
    None,
    Tile,
    Mirror,
    Rotate,
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tint {
    #[default]
    Original,
    Solid,
    Multiply,
    Luma,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Placement {
    pub fit: Fit,
    pub arrange: Arrange,
    pub columns: u32,
    pub margin: f32,
    pub angle: f32,
    pub scale: f32,
    pub mirror: [bool; 2],
    pub repeat: Repeat,
    pub axes: [bool; 2],
    pub opacity: f32,
    pub blend: Blend,
    pub tint: Tint,
    pub color: [u8; 3],
    pub selection: bool,
    pub clip: bool,
    pub embed: bool,
    pub smooth: bool,
    pub offset: [f32; 2],
    pub origin: bool,
}
impl Default for Placement {
    fn default() -> Self {
        Self {
            fit: Fit::Auto,
            arrange: Arrange::Stack,
            columns: 0,
            margin: 0.,
            angle: 0.,
            scale: 1.,
            mirror: [false; 2],
            repeat: Repeat::None,
            axes: [true; 2],
            opacity: 1.,
            blend: Blend::Normal,
            tint: Tint::Original,
            color: [0; 3],
            selection: false,
            clip: false,
            embed: false,
            smooth: true,
            offset: [0.; 2],
            origin: false,
        }
    }
}
const DATA: &str = "mousedraw.material.v1";
const EMPTY: &str = "没有可置入的可见范围";
type Plane = ImageBuffer<Rgba<u16>, Vec<u16>>;
type Bounds = [u32; 4];

fn cell(bounds: Bounds, index: u32, count: u32, options: &Placement) -> Result<Bounds> {
    let [x, y, r, b] = bounds;
    let [w, h] = [r - x, b - y];
    let grid = options.arrange == Arrange::Grid && count > 1;
    let cols = if !grid {
        1
    } else if options.columns == 0 {
        (count as f32 * w as f32 / h as f32)
            .sqrt()
            .round()
            .clamp(1., count as f32) as u32
    } else {
        options.columns.clamp(1, count)
    };
    let rows = if grid { count.div_ceil(cols) } else { 1 };
    let col = index % cols;
    let row = if grid { index / cols } else { 0 };
    let mut rect = [
        x + w * col / cols,
        y + h * row / rows,
        x + w * (col + 1) / cols,
        y + h * (row + 1) / rows,
    ];
    if rect[0] >= rect[2] || rect[1] >= rect[3] {
        return Err("选区无法容纳这些素材".into());
    }
    for i in 0..2 {
        let pad = ((rect[i + 2] - rect[i]) as f32 * options.margin.clamp(0., 0.42)) as u32;
        rect[i] += pad;
        rect[i + 2] -= pad;
    }
    Ok(rect)
}
struct Transform<'a> {
    opts: &'a Placement,
    center: [f64; 2],
    size: [f64; 2],
    cos: f64,
    sin: f64,
    bounds: Bounds,
    repeat: [bool; 2],
}
impl<'a> Transform<'a> {
    fn new(area: Bounds, source: [u32; 2], opts: &'a Placement) -> Result<Self> {
        if ![
            opts.angle,
            opts.scale,
            opts.offset[0],
            opts.offset[1],
            opts.opacity,
            opts.margin,
        ]
        .into_iter()
        .all(f32::is_finite)
        {
            return Err("置入参数不是有效数值".into());
        }
        let [w, h] = source.map(f64::from);
        let [x, y, r, b] = area.map(f64::from);
        let [a, d] = [r - x, b - y];
        let (sin, cos) = (-f64::from(opts.angle).to_radians()).sin_cos();
        let (sc, ss) = (cos.abs(), sin.abs());
        let fit = (a / (w * sc + h * ss)).min(d / (w * ss + h * sc));
        let scale = match opts.fit {
            Fit::Auto if opts.repeat == Repeat::None => fit.min(1.),
            Fit::Contain => fit,
            Fit::Cover => ((a * sc + d * ss) / w).max((a * ss + d * sc) / h),
            _ => 1.,
        };
        let [mut width, mut height] = if opts.fit == Fit::Stretch {
            [a, d]
        } else {
            [w * scale, h * scale]
        };
        width = (width * f64::from(opts.scale.clamp(0.01, 32.))).max(1.);
        height = (height * f64::from(opts.scale.clamp(0.01, 32.))).max(1.);
        let center = |start: f64, len: f64, placed: f64, delta: f32| {
            let coordinate = if opts.origin {
                0.
            } else {
                (len - placed) * 0.5
            };
            let rounded = if sin.abs() < 1e-7 && placed.fract().abs() < 1e-7 {
                coordinate.floor()
            } else {
                coordinate
            };
            start + rounded + placed * 0.5 + f64::from(delta)
        };
        let center = [
            center(x, a, width, opts.offset[0]),
            center(y, d, height, opts.offset[1]),
        ];
        let repeat = opts.axes.map(|v| v && opts.repeat != Repeat::None);
        let mut bounds = area;
        if !repeat[0] && !repeat[1] {
            let extent = [
                (width * sc + height * ss) / 2.,
                (width * ss + height * sc) / 2.,
            ];
            for k in 0..2 {
                bounds[k] = bounds[k].max((center[k] - extent[k]).floor() as u32);
                bounds[k + 2] = bounds[k + 2].min((center[k] + extent[k]).ceil() as u32);
                if bounds[k + 2] <= bounds[k] {
                    return Err(EMPTY.into());
                }
            }
        }
        Ok(Self {
            opts,
            center,
            size: [width, height],
            cos,
            sin,
            bounds,
            repeat,
        })
    }
    fn sample(&self, frame: &Plane, x: u32, y: u32) -> Color {
        let dx = x as f64 + 0.5 - self.center[0];
        let dy = y as f64 + 0.5 - self.center[1];
        let u = (dx * self.cos + dy * self.sin) / self.size[0] + 0.5;
        let v = (dy * self.cos - dx * self.sin) / self.size[1] + 0.5;
        if (!self.repeat[0] && !(0.0..1.).contains(&u))
            || (!self.repeat[1] && !(0.0..1.).contains(&v))
        {
            return [0; 4];
        }
        let uv = [u * frame.width() as f64, v * frame.height() as f64];
        let pixel = |x: i64, y: i64| {
            let w = i64::from(frame.width());
            let h = i64::from(frame.height());
            let mut a = if self.repeat[0] {
                x.rem_euclid(w)
            } else {
                x.clamp(0, w - 1)
            };
            let mut b = if self.repeat[1] {
                y.rem_euclid(h)
            } else {
                y.clamp(0, h - 1)
            };
            let odd_x = self.repeat[0] && x.div_euclid(w) % 2 != 0;
            let odd_y = self.repeat[1] && y.div_euclid(h) % 2 != 0;
            let twist = self.opts.repeat == Repeat::Rotate && odd_x != odd_y;
            if self.opts.mirror[0] ^ (twist || self.opts.repeat == Repeat::Mirror && odd_x) {
                a = w - 1 - a;
            }
            if self.opts.mirror[1] ^ (twist || self.opts.repeat == Repeat::Mirror && odd_y) {
                b = h - 1 - b;
            }
            frame.get_pixel(a as u32, b as u32).0
        };
        let mut result = if !self.opts.smooth {
            pixel(uv[0].floor() as i64, uv[1].floor() as i64)
        } else {
            let [px, py] = uv.map(|q| q - 0.5);
            let (ix, iy) = (px.floor() as i64, py.floor() as i64);
            let (tx, ty) = (px - ix as f64, py - iy as f64);
            if tx.abs() < 1e-7 && ty.abs() < 1e-7 {
                pixel(ix, iy)
            } else {
                let mut sum = [0.; 4];
                for (i, j, w) in [
                    (ix, iy, (1. - tx) * (1. - ty)),
                    (ix + 1, iy, tx * (1. - ty)),
                    (ix, iy + 1, (1. - tx) * ty),
                    (ix + 1, iy + 1, tx * ty),
                ] {
                    let c = pixel(i, j);
                    let alpha = f64::from(c[3]) * w;
                    for k in 0..3 {
                        sum[k] += alpha * f64::from(c[k]);
                    }
                    sum[3] += alpha;
                }
                let mut color = [0; 4];
                if sum[3] > 0. {
                    for k in 0..3 {
                        color[k] = (sum[k] / sum[3]).round() as u16;
                    }
                    color[3] = sum[3].round() as u16;
                }
                color
            }
        };
        if self.opts.tint != Tint::Original {
            let gray = (u32::from(result[0]) * 2126
                + u32::from(result[1]) * 7152
                + u32::from(result[2]) * 722)
                / 10_000;
            for (channel, color) in result.iter_mut().zip(self.opts.color) {
                let value = u16::from(color) * 257;
                *channel = match self.opts.tint {
                    Tint::Original => *channel,
                    Tint::Solid => value,
                    Tint::Multiply => mousedraw_canvas::mul(*channel, value),
                    Tint::Luma => mousedraw_canvas::mul(gray as u16, value),
                }
            }
        }
        result
    }
    fn bytes(&self) -> usize {
        let [x, y, r, b] = self.bounds;
        ((r.div_ceil(EDGE) - x / EDGE) as usize)
            * ((b.div_ceil(EDGE) - y / EDGE) as usize)
            * tiles::BYTES
    }
    fn render(&self, layer: &mut Layer, depth: Depth, frame: &Plane, ctx: &Context) -> Result<()> {
        let [x, y, r, b] = self.bounds;
        for cy in y / EDGE..b.div_ceil(EDGE) {
            for cx in x / EDGE..r.div_ceil(EDGE) {
                ctx.checkpoint()?;
                let mut pixels = vec![[0; 4]; PIXELS];
                for row in y.max(cy * EDGE)..b.min((cy + 1) * EDGE) {
                    for col in x.max(cx * EDGE)..r.min((cx + 1) * EDGE) {
                        let value = self.sample(frame, col, row);
                        pixels[tiles::offset(col, row)] = if depth == Depth::Eight {
                            rgba16(rgba8(value))
                        } else {
                            value
                        };
                    }
                }
                if pixels.iter().any(|v| v[3] != 0) {
                    layer
                        .pixels
                        .set([cx, cy], Tile::from_pixels(pixels).map(Arc::new));
                }
            }
        }
        if layer.pixels.is_empty() {
            return Err(EMPTY.into());
        }
        Ok(())
    }
}

pub fn insert(
    mut doc: Document,
    library: &Library,
    items: &[Card],
    options: &Placement,
    budget: usize,
    ctx: &Context,
) -> Result<Document> {
    doc.validate()?;
    if items.is_empty() || items.len() > 64 || items.iter().any(|c| c.origin == Origin::Brush) {
        return Err("请选择 1 至 64 个图像素材".into());
    }
    let grouped = items.len() > 1;
    if doc.layers.len() + items.len() + usize::from(grouped) > MAX_LAYERS {
        return Err("图层数量会超过上限".into());
    }
    let parent = doc.active_layer().parent;
    if doc.ancestors(doc.active).any(|l| l.locked || !l.visible) {
        return Err("请先显示并解锁上级图层组".into());
    }
    let selection = if options.selection {
        Some(doc.selection.as_ref().ok_or("请先建立选区")?)
    } else {
        None
    };
    let area = match selection {
        Some(s) => s.bounds().ok_or("选区为空")?,
        None => [0, 0, doc.width, doc.height],
    };
    let mut used = selection.map_or(0, |s| s.bytes() * 4);
    guard(used, budget)?;
    let mut pieces = Vec::with_capacity(items.len() + 1);
    let mut group = Layer::empty(doc.next_id(), "分层贴图");
    if grouped {
        group.group = true;
        group.passthrough = true;
        group.parent = parent;
        if let Some(s) = selection {
            s.install_mask(&mut group);
        }
    }
    let mut options = options.clone();
    if grouped && options.fit == Fit::Auto {
        options.fit = Fit::Contain;
    }
    let mut total_embedded = doc.assets.values().map(|b| b.len()).sum::<usize>();
    for (i, card) in items.iter().enumerate() {
        ctx.checkpoint()?;
        let rect = cell(area, i as u32, items.len() as u32, &options)?;
        let transform = Transform::new(rect, [card.meta.width, card.meta.height], &options)?;
        let needed = transform.bytes();
        guard(needed, budget.saturating_sub(used))?;
        let available = budget - used - needed;
        guard(
            (card.meta.width as usize) * (card.meta.height as usize) * 16 + card.meta.bytes,
            available,
        )?;
        let data = library.load(card, available)?;
        let frame = data.image(available)?.into_rgba16();
        let id = group
            .id
            .checked_add(i as u64 + u64::from(grouped))
            .ok_or("图层编号已耗尽")?;
        let mut layer = Layer::empty(id, &card.title);
        layer.parent = if grouped { Some(group.id) } else { parent };
        layer.opacity = (options.opacity.clamp(0., 1.) * 65535.).round() as u16;
        layer.blend = options.blend;
        layer.clip = options.clip && !grouped;
        if !grouped && let Some(s) = selection {
            s.install_mask(&mut layer);
        }
        transform.render(&mut layer, doc.depth, &frame, ctx)?;
        used += layer.pixels.len() * tiles::BYTES;
        drop(frame);
        if options.embed {
            let name = format!("material-{}.png", data.meta.sha256);
            if !doc.assets.contains_key(&name) {
                total_embedded += data.original.len();
                if total_embedded > 512 * MIB {
                    return Err("工程内嵌原图超过 512 MiB".into());
                }
                guard(data.original.len() * 2, budget.saturating_sub(used))?;
                used += data.original.len();
                doc.assets.insert(name.clone(), Arc::from(data.original));
            }
            layer.metadata.insert(
                DATA.into(),
                serde_json::json!({
                    "asset":name,"source":data.meta,"bounds":rect,"options":options
                })
                .to_string()
                .into(),
            );
        }
        pieces.push(layer);
    }
    let mut at = doc.active_index().ok_or("活动图层已移除")? + 1;
    if !options.clip {
        while let Some(next) = doc.layers.get(at) {
            if next.parent != parent || !next.clip {
                break;
            }
            at += 1;
        }
    }
    doc.active = pieces[0].id;
    pieces.reverse();
    if grouped {
        pieces.push(group);
    }
    doc.layers.splice(at..at, pieces);
    doc.edit_mask = false;
    doc.canonicalize()?;
    doc.validate()?;
    Ok(doc)
}
pub fn new_document(
    library: &Library,
    items: &[Card],
    options: &Placement,
    budget: usize,
    ctx: &Context,
) -> Result<Document> {
    let first = items.first().ok_or("请选择素材")?;
    let (w, h) = if items.len() == 1 {
        (first.meta.width, first.meta.height)
    } else {
        (1440, 936)
    };
    let mut doc = Document::new(w, h, Depth::Sixteen)?;
    doc.paper = None;
    let opts = if items.len() == 1 {
        Placement::default()
    } else {
        Placement {
            selection: false,
            clip: false,
            ..options.clone()
        }
    };
    let mut doc = insert(doc, library, items, &opts, budget, ctx)?;
    doc.layers.remove(0);
    doc.validate()?;
    Ok(doc)
}
impl Material {
    pub fn embedded(doc: &Document, budget: usize) -> Result<Self> {
        let layer = doc.active_layer();
        let source = layer.metadata.get(DATA).ok_or("当前层没有内嵌素材原图")?;
        let value: serde_json::Value =
            serde_json::from_str(source).map_err(|_| "内嵌素材信息损坏")?;
        let key = value
            .get("asset")
            .and_then(|v| v.as_str())
            .ok_or("找不到素材原图编号")?;
        let bytes = doc.assets.get(key).ok_or("找不到素材原图")?;
        guard(bytes.len() * 2, budget)?;
        let material = Self::from_bytes(&layer.name, super::Kind::Image, bytes.to_vec(), budget)?;
        if key != format!("material-{}.png", material.meta.sha256) {
            return Err("内嵌原图已发生变化".into());
        }
        Ok(material)
    }
    pub fn has_embedded(doc: &Document) -> bool {
        doc.active_layer().metadata.contains_key(DATA)
    }
}
