use super::*;
mod ahead;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Key(String, u32);
// Give a cancelled/replaced file one more chance while it remains visible.
// A corrupt file must not keep an otherwise idle tablet awake indefinitely.
enum Failure {
    RetryAt(f64),
    Budget(usize),
    Unavailable(String),
}
impl Failure {
    fn decoded(ctx: &Context, error: String, retried: bool) -> Self {
        if retried {
            Self::Unavailable(error)
        } else {
            Self::RetryAt(ctx.input(|i| i.time) + 0.25)
        }
    }
    fn allows(&self, ctx: Option<&Context>) -> bool {
        let (Self::RetryAt(at), Some(ctx)) = (self, ctx) else {
            return false;
        };
        let wait = at - ctx.input(|i| i.time);
        if wait <= 0. {
            return true;
        }
        ctx.request_repaint_after(Duration::from_secs_f64(wait.min(0.25)));
        false
    }
    fn message(&self) -> Option<&str> {
        match self {
            Self::RetryAt(_) => None,
            Self::Budget(_) => Some("预览超过当前内存上限"),
            Self::Unavailable(message) => Some(message),
        }
    }
}
struct Decoded {
    image: Arc<egui::ColorImage>,
    palette: Vec<[u8; 3]>,
    light_ink: bool,
}

// Decoding is asynchronous, but creating an egui texture still schedules a
// transfer during this very submission. Only spend a slot when a widget asks
// for the exact result. A second egui sizing/layout pass shares the budget.
#[derive(Default)]
struct Uploads {
    frame: Option<u64>,
    remaining: u8,
    constrained: bool,
    painting: bool,
    grid_bytes: usize,
    grid_count: u8,
    grid_limit: u8,
    // Jobs have completed, but a texture did not fit in this frame. Their
    // tickets still own their original slots so this cannot grow separately.
    staged: BTreeMap<Key, Decoded>,
}
const GRID_SLOT: usize = 300 * 300 * 4;
impl Uploads {
    fn begin(&mut self, frame: u64, constrained: bool, painting: bool) {
        if self.frame != Some(frame) {
            self.frame = Some(frame);
            self.remaining = 2;
            self.grid_bytes = 2 * GRID_SLOT;
            self.grid_count = 0;
        }
        self.grid_limit = 2;
        self.constrained = constrained;
        self.painting = painting;
    }
    fn take(
        &mut self,
        ctx: &Context,
        ticket: &mut Ticket<Decoded>,
        large: bool,
    ) -> Option<Result<Decoded>> {
        // Completion or the next pointer packet will wake the desk when the
        // current stroke yields. Do not spin a timer while a pen is held down.
        if self.painting {
            return None;
        }
        let slots = if self.constrained && large { 2 } else { 1 };
        if self.remaining < slots {
            // Workers publish their result and wake the UI before setting
            // is_finished. That wake may already have triggered this frame.
            // Retry once with a fresh quota; an unready job on that frame
            // spends no quota and relies on its ordinary completion wake.
            ctx.request_repaint();
            return None;
        }
        let result = ticket.try_take()?;
        if result.is_ok() {
            self.remaining -= slots;
            self.grid_bytes = self.grid_bytes.saturating_sub(slots as usize * GRID_SLOT);
        }
        Some(result)
    }

    fn take_card(&mut self, ctx: &Context, key: &Key, ticket: &mut Ticket<Decoded>) -> Option<Result<Decoded>> {
        if key.1 > 300 {
            return self.take(ctx,ticket,true);
        }
        if self.painting { return None; }
        if self.grid_count >= self.grid_limit || self.grid_bytes == 0 {
            ctx.request_repaint();
            return None;
        }
        let data = match self.staged.remove(key) {
            Some(data) => data,
            None => match ticket.try_take()? {
                Ok(data) => data,
                Err(e) => return Some(Err(e)),
            },
        };
        // Use the actual tightly packed RGBA transfer, not metadata or the
        // brush's nominal 300 × 108. A stored source can instead be square.
        let cost = data.image.pixels.len().saturating_mul(4);
        if cost == 0 || cost > GRID_SLOT || data.image.size.iter().any(|&x| x > 300) {
            return Some(Err("缩略图尺寸无效".into()));
        }
        if cost > self.grid_bytes {
            self.staged.insert(key.clone(), data);
            ctx.request_repaint();
            return None;
        }
        self.remaining = self.remaining.saturating_sub(1);
        self.grid_bytes -= cost;
        self.grid_count += 1;
        Some(Ok(data))
    }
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
    failed: Option<Failure>,
    ticket: Option<Ticket<Decoded>>,
    ready: Option<Visual>,
    used: bool,
}
#[derive(Clone)]
pub(super) struct Visual {
    pub pixels: Arc<egui::ColorImage>,
    pub texture: egui::TextureHandle,
    pub palette: Vec<[u8; 3]>,
    pub light_ink: bool,
    pub thumbnail: bool,
}
impl Visual {
    pub fn pixel_size(&self) -> Vec2 {
        let [w, h] = self.pixels.size;
        vec2(w as f32, h as f32)
    }
    pub fn display_size(&self, card: &Card) -> Vec2 {
        if self.thumbnail || card.origin == Origin::Brush {
            self.pixel_size()
        } else {
            viewport::raw(card)
        }
    }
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
    uploads: Uploads,
    low: bool,
    limit: u32,
    ready: BTreeMap<Key, (u64, Visual)>,
    waiting: BTreeMap<Key, Ticket<Decoded>>,
    failed: BTreeMap<Key, Failure>,
    budget: usize,
    requests: Vec<Key>,
    ahead: ahead::Ahead,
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
            light_ink: preview.needs_dark_background(),
            thumbnail: true,
            palette: preview.palette,
        };
        for side in [300, 720, 960, 1536, 2048, 2560] {
            self.ready
                .insert(Key(card.id().to_owned(), side), (0, visual.clone()));
        }
        self.used += visual.cost();
    }
    pub fn begin_frame(&mut self, low: bool, android: bool, max_texture: usize, frame: u64, painting: bool) {
        self.uploads.begin(frame, android || low, painting);
        self.low = low;
        self.frame = self.frame.wrapping_add(1);
        self.requests.clear();
        self.ahead.indices.clear();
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
        if count >= 8 && !self.low {
            self.uploads.grid_limit = if self.uploads.constrained { 6 } else { 8 };
        }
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
    fn decode_slots(&self, ordinary: usize, budget: usize) -> usize {
        // More queued *thumbnails* only. The scheduler still limits active
        // decoders and reserves each job's full memory before starting it.
        ordinary.max((self.uploads.grid_limit as usize).min(budget / (18 * MIB)))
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
    pub fn invalidate_brushes(&mut self, changed: impl Fn(&str) -> bool) {
        let keep = |key: &Key| !key.0.starts_with("brush-") || !changed(&key.0);
        self.requests.retain(keep);
        self.waiting.retain(|key, _| keep(key));
        self.uploads.staged.retain(|key, _| keep(key));
        self.ready.retain(|key, _| keep(key));
        self.failed.retain(|key, _| keep(key));
        self.used = self.ready.values().map(|(_, v)| v.cost()).sum();
    }
    pub(super) fn invalidate(&mut self, id: &str) {
        self.requests.retain(|key| key.0 != id);
        self.waiting.retain(|key, _| key.0 != id);
        self.uploads.staged.retain(|key, _| key.0 != id);
        self.failed.retain(|key, _| key.0 != id);
        self.ready.retain(|key, _| key.0 != id);
        self.used = self.ready.values().map(|(_, v)| v.cost()).sum();
        if self.detail.wanted.as_ref().is_some_and(|w| w.id == id) {
            self.detail = Crop::default();
        }
    }
    fn restore_budget(&mut self, ctx: &Context, budget: usize) {
        let previous = std::mem::replace(&mut self.budget, budget);
        if budget <= previous {
            return;
        }
        let old = self.failed.len();
        self.failed.retain(|_, failure| {
            !matches!(failure, Failure::Budget(required) if *required <= budget)
        });
        if self.failed.len() != old {
            ctx.request_repaint();
        }
    }
    pub fn close_browser(&mut self) {
        self.detail = Crop::default();
        self.waiting.clear();
        self.uploads.staged.clear();
        self.failed.clear();
        self.ahead = Default::default();
        self.requests.clear();
        self.ready.retain(|key, _| key.1 == 960 || (!self.low && key.1 <= 300));
        self.used = self.ready.values().map(|(_, v)| v.cost()).sum();
        // Keep a small warm set across a quick jump to the canvas and back.
        self.frame = self.frame.wrapping_add(1);
        self.trim(if self.low { 6 * MIB } else { 16 * MIB });
    }
    fn key(&self, card: &Card, requested: u32) -> Key {
        let max = if self.limit == 0 { 2048 } else { self.limit };
        let desired = if requested <= 300 && self.thumbs > 0 {
            requested.min(self.thumbs)
        } else {
            requested
        };
        let target = if card.origin == Origin::Brush {
            desired.min(max).min(1024)
        } else {
            desired.min(max)
        };
        Key(card.id().to_owned(), target)
    }
    pub fn show(&mut self, ctx: &Context, card: &Card, side: u32) -> Option<Visual> {
        self.request(Some(ctx), card, side)
    }
    /// The exact requested texture only. In particular, a temporary grid
    /// thumbnail is not the resolution of a brush in the magnifier.
    pub fn ready_size(&self, card: &Card, side: u32) -> Option<[usize; 2]> {
        self.ready.get(&self.key(card, side)).map(|(_, v)| v.pixels.size)
    }
    pub fn request(&mut self, ctx: Option<&Context>, card: &Card, side: u32) -> Option<Visual> {
        let key = self.key(card, side);
        if let Some(ctx) = ctx
            && let Some(task) = self.waiting.get_mut(&key)
            && let Some(result) = self.uploads.take_card(ctx, &key, task)
        {
            self.waiting.remove(&key);
            // The same card can appear in the grid and inspector in one
            // pass. A result received by the latter satisfies both requests.
            self.requests.retain(|pending| pending != &key);
            match result {
                Ok(data) => {
                    self.failed.remove(&key);
                    let texture = ctx.load_texture(
                        "本机素材",
                        egui::ImageData::Color(data.image.clone()),
                        egui::TextureOptions::LINEAR,
                    );
                    let visual = Visual {
                        pixels: data.image,
                        palette: data.palette,
                        texture,
                        light_ink: data.light_ink,
                        thumbnail: key.1 <= 300,
                    };
                    self.used += visual.cost();
                    if let Some((_, old)) = self.ready.insert(key.clone(), (self.frame, visual)) {
                        self.used = self.used.saturating_sub(old.cost());
                    }
                }
                Err(error) => {
                    let failure = Failure::decoded(ctx, error, self.failed.contains_key(&key));
                    self.failed.insert(key.clone(), failure);
                }
            }
        }
        if let Some((frame, value)) = self.ready.get_mut(&key) {
            *frame = self.frame;
            return Some(value.clone());
        }
        let large = key.1 > 300;
        let pending = self.waiting.contains_key(&key);
        let eligible = pending || self.failed.get(&key).is_none_or(|f| f.allows(ctx));
        // A wide brush strip at a larger grid size often fits below the
        // square allocation of the current, denser grid. Keep its texture
        // and avoid another PNG decode or synthetic stroke. A full view
        // must never substitute for a purpose-made thumbnail.
        if !large && !pending && key.1 < 300 {
            let per_card = key.1 as usize * key.1 as usize * 8;
            if let Some((_, (frame, image))) = self.ready
                .range_mut(key.clone()..=Key(key.0.clone(), 300))
                .find(|(_, (_, v))| v.cost() <= per_card)
            {
                *frame = self.frame;
                self.failed.remove(&key);
                return Some(image.clone());
            }
        }
        // Only inspect the predecessor in this card's range. Scanning all
        // cached images for each new card costs most on a cold fast scroll.
        let upper = Key(key.0.clone(), if large { u32::MAX } else { 300 });
        let available = self.ready.range_mut(..=upper).next_back()
            .filter(|(k, _)| k.0 == key.0)
            .map(|(_, (frame, image))| {
                *frame = self.frame;
                image.clone()
            });
        // Load a cheap prefix first for a newly opened large local image.
        // The next pass upgrades it without reserving two jobs for one card.
        if large && available.is_none() && !pending
            && (!eligible || (card.origin == Origin::Local
                && card.meta.width.max(card.meta.height) > 300
                && self.failure(card, 300).is_none()))
        {
            let preview = self.request(ctx, card, 300);
            if !eligible || (preview.is_none() && self.failure(card, 300).is_none()) {
                return preview;
            }
            if !self.requests.contains(&key) {
                self.requests.push(key);
            }
            return preview;
        }
        if eligible && !self.requests.contains(&key) {
            self.requests.push(key);
        }
        available
    }
    pub fn failure(&self, card: &Card, side: u32) -> Option<&str> {
        self.failed.get(&self.key(card, side)).and_then(Failure::message)
    }
    pub fn detail(&mut self, ctx: &Context, card: &Card, window: [u32; 4]) -> Option<Visual> {
        let [x, y, r, b] = window;
        let area = (r.saturating_sub(x) as usize).saturating_mul(b.saturating_sub(y) as usize);
        // Each crop retains RGBA on both CPU and GPU. Preserve half of the
        // 12 MiB pressure budget for the visible grid and base preview. Until
        // a 1:1 crop fits, keep displaying the explicitly labelled preview.
        let max_area = if self.low { 6 * MIB / 8 } else { 5 * MIB };
        if area == 0 || area > max_area {
            self.detail = Crop::default();
            return None;
        }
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
        // A changed window drops the previous ticket above, including a
        // completed but no longer visible crop. Never upload it speculatively.
        if let Some(ticket) = self.detail.ticket.as_mut()
            && let Some(result) = self.uploads.take(ctx, ticket, true)
        {
            self.detail.ticket = None;
            match result {
                Ok(data) => {
                    self.detail.failed = None;
                    let texture = ctx.load_texture(
                        "原图局部",
                        egui::ImageData::Color(data.image.clone()),
                        egui::TextureOptions::NEAREST,
                    );
                    self.detail.ready = Some(Visual {
                        pixels: data.image,
                        texture,
                        palette: Vec::new(),
                        light_ink: false,
                        thumbnail: false,
                    });
                }
                Err(error) => {
                    self.detail.failed = Some(Failure::decoded(ctx, error, self.detail.failed.is_some()));
                }
            }
        }
        self.detail.ready.clone()
    }
    pub fn detail_ready(&self, card: &Card) -> bool {
        self.detail.used
            && self.detail.ready.is_some()
            && self
                .detail
                .wanted
                .as_ref()
                .is_some_and(|w| w.id == card.id())
    }
    pub fn pick(&self, card: &Card, uv: Pos2) -> Option<[u8; 3]> {
        if !self.detail.used {
            return None;
        }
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
        if crop.ready.is_some() || crop.ticket.is_some() || self.paint.busy()
            || crop.failed.as_ref().is_some_and(|f| !f.allows(Some(ctx))) {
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
                light_ink: false,
            })
        });
        match task {
            Ok(ticket) => crop.ticket = Some(ticket),
            Err(error) if Scheduler::queue_full(&error) => {
                ctx.request_repaint_after(Duration::from_millis(200));
            }
            Err(error) => crop.failed = Some(Failure::Unavailable(error)),
        }
    }

    pub(super) fn schedule_material_previews(&mut self, ctx: &Context) {
        let low = self.limit_previews();
        let busy = self.resources.adaptive.busy();
        let limit = if low {
            12 * MIB
        } else if self.android {
            48 * MIB
        } else {
            96 * MIB
        };
        let ordinary = if busy { 1 } else if self.android || low { 2 } else { 4 };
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
        let max_jobs = cache.decode_slots(ordinary,budget);
        cache.restore_budget(ctx, budget);
        if !busy && !self.paint.busy() { cache.read_ahead(ctx, &shelf.cards); }
        // Dropping a ticket cancels its work. Entries scrolled out of view
        // should not monopolize all the decode slots during a fling.
        cache.retain_pending(&shelf.cards, max_jobs);
        cache.trim(limit.saturating_sub(cache.detail.ready.as_ref().map_or(0, Visual::cost)));
        if cache.requests.is_empty() || self.paint.busy() || cache.waiting.len() >= max_jobs {
            return;
        }
        let pool = match self.resources.queue() {
            Ok(pool) => pool,
            Err(error) => {
                for key in cache.requests.drain(..) {
                    if !cache.waiting.contains_key(&key) {
                        cache.failed.insert(key, Failure::Unavailable(error.clone()));
                        ctx.request_repaint();
                    }
                }
                return;
            }
        };
        // Small visible thumbnails go first. An expensive inspector view
        // may then use one slot without stalling the entire first screen.
        cache.requests.sort_by_key(|k| k.1 > 300);
        for key in cache.requests.drain(..) {
            if cache.waiting.len() >= (if key.1 > 300 { ordinary } else { max_jobs }) {
                break;
            }
            if cache.waiting.contains_key(&key) {
                continue;
            }
            let Some(&i) = shelf.results.by_id.get(&key.0) else {
                continue;
            };
            let source = shelf.cards[i].clone();
            let brush = shelf.sources.items.get(&key.0).cloned();
            let requested = key.1;
            let big = requested > 300;
            let bytes = if brush.is_some() {
                18 * MIB
            } else if !big {
                let area = source.meta.preview_width as usize * source.meta.preview_height as usize;
                (area * 10 + 2 * MIB).max(12 * MIB)
            } else {
                (source.meta.width as usize * source.meta.height as usize * 12
                    + source.meta.bytes
                    + 8 * MIB)
                    .max(20 * MIB)
            };
            if bytes > budget {
                cache.failed.insert(key, Failure::Budget(bytes));
                // The widget requested this key before admission. There is
                // no ticket (and thus no worker wake) to reveal the fallback.
                ctx.request_repaint();
                continue;
            }
            let lib = shelf.library.clone();
            // Visible cards and a bounded margin. Idle work is disabled entirely
            // at high thermal levels. Background still yields to active ink,
            // cooling, saves and the scheduler's reduced concurrency limit.
            let result = pool.submit(
                Priority::Background,
                bytes,
                move |ctx| {
                    let preview = if let Some((id, b)) = brush {
                        lib.brush_preview(&id, b, requested, bytes, ctx)?
                    } else {
                        lib.preview(&source, requested, bytes, ctx)?
                    };
                    ctx.checkpoint()?;
                    let size = [preview.width as usize, preview.height as usize];
                    let image = egui::ColorImage::from_rgba_unmultiplied(size, &preview.pixels);
                    Ok(Decoded {
                        image: Arc::new(image),
                        light_ink: source.origin == Origin::Brush && preview.needs_dark_background(),
                        palette: preview.palette,
                    })
                },
            );
            match result {
                Ok(ticket) => {
                    cache.waiting.insert(key, ticket);
                }
                Err(error) if Scheduler::queue_full(&error) => {
                    ctx.request_repaint_after(Duration::from_millis(32));
                    break;
                }
                Err(error) => {
                    cache.failed.insert(key, Failure::Unavailable(error));
                    ctx.request_repaint();
                }
            }
        }
    }
}

#[cfg(test)]
mod recovery;
#[cfg(test)]
mod scroll;

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn decoded(pool: &Scheduler, red: u8) -> Ticket<Decoded> {
        let task = pool.submit(Priority::Interactive, 64, move |_| {
            let image = egui::ColorImage::from_rgba_unmultiplied([1, 1], &[red, 24, 42, 255]);
            Ok(Decoded { image: Arc::new(image), palette: vec![], light_ink: false })
        }).unwrap();
        // One worker, same FIFO priority. No sleeps or timing assumptions.
        pool.submit(Priority::Interactive, 1, |_| Ok(())).unwrap().join().unwrap();
        assert!(task.is_finished());
        task
    }

    #[test]
    fn brush_thumbs_obey_visible_budget_and_reimport_invalidates_every_resolution() {
        let ctx = Context::default();
        let mut cache = Cache::default();
        let card = Card::new(
            Meta::brush("brush-synthetic".into(), "内置测试".into()),
            Origin::Brush, 0, &Book::default(),
        );
        cache.begin_frame(true, true, 4096, 1, false);
        cache.visible_grid(72);
        let side = cache.key(&card, 300).1 as usize;
        assert!(side * side * 8 * 72 <= 6 * MIB);
        assert_eq!(cache.key(&card, 960).1, 720);
        cache.fixture(&ctx, &card, materials::Preview {
            width: 1, height: 2,
            pixels: vec![255,255,255,255, 255,255,255,0],
            palette: vec![],
        });
        let v = cache.show(&ctx, &card, 960).unwrap();
        assert!(v.light_ink);
        assert_eq!(cache.ready_size(&card, 960), Some([1, 2]));
        assert_eq!(v.display_size(&card), vec2(1., 2.));
        assert_eq!(viewport::raw(&card), vec2(300., 108.));
        cache.invalidate_brushes(|_| true);
        assert!(cache.ready_size(&card, 960).is_none());
        assert!(cache.show(&ctx, &card, 960).is_none());
        assert_eq!(cache.used, 0);
    }

    #[test]
    fn moving_loupe_drops_a_completed_old_crop_before_any_gpu_upload() {
        let ctx = Context::default();
        let pool = Scheduler::new(1, 4, 4096).unwrap();
        let mut cache = Cache::default();
        let cards = Library::samples(&Book::default());
        let card = &cards[0];
        cache.begin_frame(false, true, 4096, 1, false);
        assert!(cache.detail(&ctx, card, [0, 0, 1, 1]).is_none());
        cache.detail.ticket = Some(decoded(&pool, 20));
        cache.begin_frame(false, true, 4096, 2, false);
        let wanted = [1, 0, 2, 1];
        assert!(cache.detail(&ctx, card, wanted).is_none());
        assert_eq!(cache.uploads.remaining, 2);
        assert!(cache.detail.ticket.is_none());
        cache.detail.ticket = Some(decoded(&pool, 219));
        let shown = cache.detail(&ctx, card, wanted).unwrap();
        assert_eq!(shown.color(pos2(0., 0.)), Some([219, 24, 42]));
        assert!(cache.detail_ready(card));
        assert_eq!(cache.uploads.remaining, 0);
        cache.begin_frame(false, true, 4096, 3, false);
        assert!(!cache.detail_ready(card));
        assert!(cache.pick(card, pos2(0., 0.)).is_none());
    }

    #[test]
    fn large_previews_share_one_mobile_transfer_even_across_layout_passes() {
        let ctx = Context::default();
        let pool = Scheduler::new(1, 4, 4096).unwrap();
        let mut cache = Cache::default();
        let cards = Library::samples(&Book::default());
        cache.begin_frame(false, true, 4096, 17, true);
        for (i, card) in cards[..3].iter().enumerate() {
            let key = cache.key(card, 960);
            cache.waiting.insert(key, decoded(&pool, (i + 1) as u8));
        }
        assert!(cache.show(&ctx, &cards[0], 960).is_none());
        assert_eq!(cache.waiting.len(), 3);
        cache.begin_frame(false, true, 4096, 18, false);
        assert!(cache.request(None, &cards[1], 960).is_none());
        assert!(cache.show(&ctx, &cards[1], 960).is_some());
        cache.begin_frame(false, true, 4096, 18, false);
        assert!(cache.show(&ctx, &cards[2], 960).is_none());
        assert_eq!(cache.ready.len(), 1);
        cache.begin_frame(false, true, 4096, 19, false);
        assert!(cache.show(&ctx, &cards[2], 960).is_some());
        assert_eq!(cache.waiting.len(), 1);
        assert_eq!(cache.used, 2 * 8);
    }

    #[test]
    fn low_memory_defers_a_large_original_region_until_zoom_makes_it_fit() {
        let ctx = Context::default();
        let mut cache = Cache::default();
        let cards = Library::samples(&Book::default());
        let card = &cards[0];
        cache.begin_frame(false, true, 4096, 1, false);
        let wide = [0, 0, 2048, 1536];
        assert!(cache.detail(&ctx, card, wide).is_none());
        assert!(cache.detail.used);
        cache.begin_frame(true, true, 4096, 2, false);
        assert!(cache.detail(&ctx, card, wide).is_none());
        assert!(!cache.detail.used && cache.detail.wanted.is_none());
        let tight = [256, 128, 1280, 896];
        assert!(cache.detail(&ctx, card, tight).is_none());
        assert_eq!(cache.detail.wanted.as_ref().unwrap().window, tight);
    }

    #[test]
    fn low_memory_limits_visible_textures_without_degrading_stored_pixels() {
        let mut cache = Cache::default();
        let cards = Library::samples(&Book::default());
        let card = &cards[0];
        let size = (card.meta.width, card.meta.height);
        for (low, android, limit) in [(true, true, 12), (false, true, 48), (false, false, 96)] {
            cache.begin_frame(low, android, 4096, 1, false);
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
