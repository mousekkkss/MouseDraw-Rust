use super::*;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Key(String, u32);
struct Decoded {
    image: Arc<egui::ColorImage>,
    palette: Vec<[u8; 3]>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
struct Detail {
    id: String,
    window: [u32; 4],
}
#[derive(Default)]
struct Crop {
    wanted: Option<Detail>,
    since: f64,
    failed: bool,
    ticket: Option<Ticket<Decoded>>,
    ready: Option<Visual>,
    used: bool,
}
#[derive(Clone)]
pub(super) struct Visual {
    pub pixels: Arc<egui::ColorImage>,
    pub texture: egui::TextureHandle,
    pub palette: Vec<[u8; 3]>,
}
impl Visual {
    fn cost(&self) -> usize {
        self.pixels.pixels.len() * 8
    }
    pub fn color(&self, uv: Pos2) -> Option<[u8; 3]> {
        if !(0.0..1.).contains(&uv.x) || !(0.0..1.).contains(&uv.y) {
            return None;
        }
        let [w, h] = self.pixels.size;
        let offset = (uv.y * h as f32) as usize * w + (uv.x * w as f32) as usize;
        let [r, g, b, a] = self.pixels.pixels.get(offset)?.to_srgba_unmultiplied();
        (a > 0).then_some([r, g, b])
    }
}
#[derive(Default)]
pub(super) struct Cache {
    frame: u64,
    limit: u32,
    ready: BTreeMap<Key, (u64, Visual)>,
    waiting: BTreeMap<Key, Ticket<Decoded>>,
    failed: BTreeMap<Key, String>,
    requests: Vec<Key>,
    used: usize,
    detail: Crop,
    thumbs: u32,
}
impl Cache {
    #[cfg(test)]
    pub(super) fn fixture(&mut self, ctx: &Context, card: &Card, preview: materials::Preview) {
        let size = [preview.width as usize, preview.height as usize];
        let image = Arc::new(egui::ColorImage::from_rgba_unmultiplied(
            size,
            &preview.pixels,
        ));
        let texture = ctx.load_texture(
            "合成素材",
            egui::ImageData::Color(image.clone()),
            egui::TextureOptions::LINEAR,
        );
        let visual = Visual {
            pixels: image,
            texture,
            palette: preview.palette,
        };
        for side in [300, 720, 960, 1536, 2048, 2560] {
            self.ready
                .insert(Key(card.id().to_owned(), side), (0, visual.clone()));
        }
        self.used += visual.cost();
    }
    pub fn begin_frame(&mut self, low: bool, android: bool, max_texture: usize) {
        self.frame = self.frame.wrapping_add(1);
        self.requests.clear();
        self.detail.used = false;
        self.limit = (max_texture as u32).min(if low {
            720
        } else if android {
            1536
        } else {
            2560
        });
        self.thumbs = 300;
    }
    pub fn visible_grid(&mut self, count: usize) {
        // Each RGBA preview lives on the CPU for color picking and on the GPU
        // for display. Reserve the other half for detail and reference views.
        let mib = if self.limit <= 720 {
            6
        } else if self.limit <= 1536 {
            24
        } else {
            48
        };
        let area = mib * MIB / count.max(1) / 8;
        self.thumbs = [300, 240, 192, 144, 112, 88]
            .into_iter()
            .find(|&n| (n * n) as usize <= area)
            .unwrap_or(72);
    }
    pub fn reference_size(&self, active: bool, count: usize) -> u32 {
        if self.limit <= 720 {
            if active || count == 1 { 600 } else { 300 }
        } else if active || count <= 4 {
            960
        } else if self.limit <= 1536 {
            512
        } else {
            768
        }
    }
    pub fn invalidate_brushes(&mut self) {
        self.waiting.retain(|key, _| !key.0.starts_with("brush-"));
        self.ready.retain(|key, _| !key.0.starts_with("brush-"));
        self.failed.retain(|key, _| !key.0.starts_with("brush-"));
        self.used = self.ready.values().map(|(_, v)| v.cost()).sum();
    }
    pub fn close_browser(&mut self) {
        self.detail = Crop::default();
        self.waiting.clear();
        self.failed.clear();
        self.ready.retain(|key, _| key.1 == 960);
        self.used = self.ready.values().map(|(_, v)| v.cost()).sum();
    }
    fn key(&self, card: &Card, requested: u32) -> Key {
        let max = if self.limit == 0 { 2048 } else { self.limit };
        let desired = if requested <= 300 && self.thumbs > 0 {
            requested.min(self.thumbs)
        } else {
            requested
        };
        let target = if card.origin == Origin::Brush {
            300
        } else {
            desired.min(max)
        };
        Key(card.id().to_owned(), target)
    }
    pub fn request(&mut self, card: &Card, side: u32) -> Option<Visual> {
        let key = self.key(card, side);
        if let Some((frame, value)) = self.ready.get_mut(&key) {
            *frame = self.frame;
            return Some(value.clone());
        }
        if !self.failed.contains_key(&key) && !self.requests.contains(&key) {
            self.requests.push(key.clone());
        }
        if side <= 300 {
            return None;
        }
        if self.failed.contains_key(&key) {
            return self.request(card, 300);
        }
        let available = self.ready.iter_mut().rev().find(|(k, _)| k.0 == key.0)?;
        available.1.0 = self.frame;
        Some(available.1.1.clone())
    }
    pub fn failure(&self, card: &Card, side: u32) -> Option<&str> {
        self.failed.get(&self.key(card, side)).map(String::as_str)
    }
    pub fn poll(&mut self, ctx: &Context) {
        if let Some(result) = self.detail.ticket.as_mut().and_then(Ticket::try_take) {
            self.detail.ticket = None;
            if let Ok(data) = result {
                let texture = ctx.load_texture(
                    "原图局部",
                    egui::ImageData::Color(data.image.clone()),
                    egui::TextureOptions::NEAREST,
                );
                self.detail.ready = Some(Visual {
                    pixels: data.image,
                    texture,
                    palette: Vec::new(),
                });
            } else {
                self.detail.failed = true;
            }
        }
        let mut count = 0;
        let mut completed = Vec::new();
        for (key, task) in &mut self.waiting {
            if count >= 2 {
                ctx.request_repaint();
                break;
            }
            if let Some(reply) = task.try_take() {
                match reply {
                    Ok(data) => {
                        let texture = ctx.load_texture(
                            "本机素材",
                            egui::ImageData::Color(data.image.clone()),
                            egui::TextureOptions::LINEAR,
                        );
                        let visual = Visual {
                            pixels: data.image,
                            palette: data.palette,
                            texture,
                        };
                        self.used += visual.cost();
                        if let Some((_, old)) = self.ready.insert(key.clone(), (self.frame, visual))
                        {
                            self.used = self.used.saturating_sub(old.cost());
                        }
                        count += 1;
                    }
                    Err(error) => {
                        self.failed.insert(key.clone(), error);
                    }
                }
                completed.push(key.clone());
            }
        }
        for key in completed {
            self.waiting.remove(&key);
        }
    }
    pub fn detail(&mut self, ctx: &Context, card: &Card, window: [u32; 4]) -> Option<Visual> {
        let key = Detail {
            id: card.id().into(),
            window,
        };
        if self.detail.wanted.as_ref() != Some(&key) {
            self.detail = Crop {
                wanted: Some(key),
                since: ctx.input(|i| i.time),
                ..Default::default()
            };
        }
        self.detail.used = true;
        self.detail.ready.clone()
    }
    pub fn detail_ready(&self, card: &Card) -> bool {
        self.detail.ready.is_some()
            && self
                .detail
                .wanted
                .as_ref()
                .is_some_and(|w| w.id == card.id())
    }
    pub fn pick(&self, card: &Card, uv: Pos2) -> Option<[u8; 3]> {
        let d = self.detail.wanted.as_ref()?;
        if d.id != card.id() {
            return None;
        }
        let [x, y, r, b] = d.window.map(|n| n as f32);
        let local = pos2(
            (uv.x * card.meta.width as f32 - x) / (r - x),
            (uv.y * card.meta.height as f32 - y) / (b - y),
        );
        self.detail.ready.as_ref()?.color(local)
    }
    fn trim(&mut self, limit: usize) {
        while self.used > limit || self.ready.len() > 240 {
            let Some(key) = self
                .ready
                .iter()
                .filter(|(_, v)| v.0 != self.frame)
                .min_by_key(|(_, v)| v.0)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some((_, image)) = self.ready.remove(&key) {
                self.used = self.used.saturating_sub(image.cost());
            }
        }
    }
}

impl Desk {
    fn request_material_region(&mut self, ctx: &Context, budget: usize, max_side: usize) {
        let shelf = &mut self.materials;
        let crop = &mut shelf.cache.detail;
        if !crop.used {
            *crop = Crop::default();
            return;
        }
        if crop.failed || crop.ready.is_some() || crop.ticket.is_some() {
            return;
        }
        let Some(key) = &crop.wanted else {
            return;
        };
        let Some(&index) = shelf.results.by_id.get(&key.id) else {
            return;
        };
        let card = &shelf.cards[index];
        let [x, y, r, b] = key.window;
        let (w, h) = (r - x, b - y);
        let area = w as usize * h as usize;
        if area > 5 * MIB || w.max(h) as usize > max_side {
            return;
        }
        let bytes = card.meta.bytes
            + card.meta.width as usize * card.meta.height as usize * 11
            + area * 9
            + 4 * MIB;
        if bytes > budget {
            return;
        }
        if ctx.input(|i| i.time) - crop.since < 0.12 {
            ctx.request_repaint_after(Duration::from_millis(125));
            return;
        }
        let Ok(pool) = self.resources.queue() else {
            return;
        };
        let source = card.clone();
        let lib = shelf.library.clone();
        let task = pool.submit(Priority::Background, bytes, move |cx| {
            cx.checkpoint()?;
            let img = lib.load(&source, bytes)?.image(bytes)?;
            cx.checkpoint()?;
            if r > img.width() || b > img.height() {
                return Err("原图范围已变化".into());
            }
            let detail = img.crop_imm(x, y, w, h).into_rgba8();
            drop(img);
            let image =
                egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], detail.as_raw());
            Ok(Decoded {
                image: Arc::new(image),
                palette: Vec::new(),
            })
        });
        match task {
            Ok(ticket) => crop.ticket = Some(ticket),
            Err(_) => ctx.request_repaint_after(Duration::from_millis(200)),
        }
    }

    pub(super) fn schedule_material_previews(&mut self, ctx: &Context) {
        let low = self.low_memory();
        let limit = if low {
            12 * MIB
        } else if self.android {
            48 * MIB
        } else {
            96 * MIB
        };
        let max_jobs = if self.android || low { 2 } else { 4 };
        let budget = (self.resources.limits.bytes() * 2 / 3).min(if low {
            80 * MIB
        } else if self.android {
            272 * MIB
        } else {
            640 * MIB
        });
        self.request_material_region(ctx, budget, self.max_texture);
        let shelf = &mut self.materials;
        if shelf.dirty && shelf.saving.is_none() && shelf.loaded {
            ctx.request_repaint();
        }
        let cache = &mut shelf.cache;
        // Dropping a ticket cancels its work. Entries scrolled out of view
        // should not monopolize all the decode slots during a fling.
        cache.waiting.retain(|key, _| cache.requests.contains(key));
        cache.trim(limit.saturating_sub(cache.detail.ready.as_ref().map_or(0, Visual::cost)));
        if cache.requests.is_empty() || self.paint.busy() || cache.waiting.len() >= max_jobs {
            return;
        }
        let Ok(pool) = self.resources.queue() else {
            return;
        };
        cache.requests.sort_by_key(|k| std::cmp::Reverse(k.1));
        for key in cache.requests.drain(..) {
            if cache.waiting.len() >= max_jobs {
                break;
            }
            if cache.waiting.contains_key(&key) {
                continue;
            }
            let Some(&i) = shelf.results.by_id.get(&key.0) else {
                continue;
            };
            let source = shelf.cards[i].clone();
            let brush = shelf.sources.items.get(&key.0).map(|q| q.1.clone());
            let requested = key.1;
            let big = requested > 300;
            let bytes = if !big {
                let area = source.meta.preview_width as usize * source.meta.preview_height as usize;
                if brush.is_some() {
                    18 * MIB
                } else {
                    (area * 10 + 2 * MIB).max(12 * MIB)
                }
            } else {
                (source.meta.width as usize * source.meta.height as usize * 12
                    + source.meta.bytes
                    + 8 * MIB)
                    .max(20 * MIB)
            };
            if bytes > budget {
                cache
                    .failed
                    .insert(key, "原图超过预览内存上限，仍可使用缩略图".into());
                continue;
            }
            let lib = shelf.library.clone();
            let result = pool.submit(
                if big {
                    Priority::Background
                } else {
                    Priority::Idle
                },
                bytes,
                move |ctx| {
                    let preview = if let Some(b) = brush {
                        materials::brush_preview(b, ctx)?
                    } else {
                        lib.preview(&source, requested, bytes, ctx)?
                    };
                    ctx.checkpoint()?;
                    let size = [preview.width as usize, preview.height as usize];
                    let image = egui::ColorImage::from_rgba_unmultiplied(size, &preview.pixels);
                    Ok(Decoded {
                        image: Arc::new(image),
                        palette: preview.palette,
                    })
                },
            );
            match result {
                Ok(ticket) => {
                    cache.waiting.insert(key, ticket);
                }
                Err(_) => {
                    ctx.request_repaint_after(Duration::from_millis(200));
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn low_memory_limits_visible_textures_without_degrading_stored_pixels() {
        let mut cache = Cache::default();
        let cards = Library::samples(&Book::default());
        let card = &cards[0];
        let size = (card.meta.width, card.meta.height);
        for (low, android, limit) in [(true, true, 12), (false, true, 48), (false, false, 96)] {
            cache.begin_frame(low, android, 4096);
            cache.visible_grid(72);
            let side = cache.key(card, 300).1 as usize;
            assert!(side * side * 8 * 72 <= limit * MIB / 2);
            let active = cache.reference_size(true, 12) as usize;
            let other = cache.reference_size(false, 12) as usize;
            let full = active * active + 11 * other * other + 12 * 128 * 128;
            assert!(full * 8 <= limit * MIB);
            assert_eq!((card.meta.width, card.meta.height), size);
        }
    }
}
