use super::*;
use std::collections::BTreeMap;

pub(super) struct Look {
    pub zoom: f32,
    pub shift: Vec2,
    content: Option<Vec2>,
}
impl Default for Look {
    fn default() -> Self {
        Self {
            zoom: 1.,
            shift: Vec2::ZERO,
            content: None,
        }
    }
}
impl Look {
    pub fn fit(&mut self, bounds: Rect, content: Vec2) {
        self.content = Some(content);
        self.adjust(bounds, bounds.center(), 1., Vec2::ZERO);
    }
    pub fn adjust(&mut self, bounds: Rect, point: Pos2, scale: f32, pan: Vec2) {
        let z = (self.zoom * scale).clamp(1., 12.);
        let rel = point - bounds.center();
        let p = (self.shift - rel) * (z / self.zoom) + rel + pan;
        let limit =
            ((self.content.unwrap_or(bounds.size()) * z - bounds.size()) * 0.5).max(Vec2::ZERO);
        self.shift = vec2(p.x.clamp(-limit.x, limit.x), p.y.clamp(-limit.y, limit.y));
        self.zoom = z;
    }
}

struct Press {
    source: Source,
    id: u64,
    index: Option<usize>,
    origin: Pos2,
    pos: Pos2,
    when: Instant,
    held: bool,
    moved: bool,
    time: u64,
}
#[derive(Clone, Copy)]
pub(super) struct DropPoint {
    pub at: usize,
    pub how: Place,
    pub cursor: Pos2,
}
pub(super) struct Gestures {
    pub area: Rect,
    pub hits: Vec<(usize, Rect)>,
    pub controls: Vec<Rect>,
    pub released: Option<Pos2>,
    pub feedback: Option<DropPoint>,
    press: Option<Press>,
    fingers: BTreeMap<u64, Pos2>,
    pinching: bool,
    grid_start: Option<(f32, f32)>,
    blocked: Option<Instant>,
    pub speed: f32,
    pub last_frame: Option<Instant>,
}
impl Default for Gestures {
    fn default() -> Self {
        Self {
            area: Rect::NOTHING,
            hits: vec![],
            controls: vec![],
            released: None,
            pinching: false,
            grid_start: None,
            feedback: None,
            press: None,
            fingers: BTreeMap::new(),
            blocked: None,
            speed: 0.,
            last_frame: None,
        }
    }
}
impl Gestures {
    pub fn clear_press(&mut self) {
        self.press = None;
        self.feedback = None;
        self.speed = 0.;
        self.released = None;
    }
    pub fn abort_drag(&mut self) {
        if self.press.is_some() || self.released.is_some() {
            self.clear_press();
            self.suppress();
        }
        self.hits.clear();
        self.controls.clear();
    }
    fn suppress(&mut self) {
        self.blocked = Some(Instant::now() + Duration::from_millis(450));
    }
    pub fn allow(&self) -> bool {
        !self.pinching && self.blocked.is_none_or(|t| t <= Instant::now())
    }
    fn pair(&self) -> Option<(Pos2, f32)> {
        if self.fingers.len() != 2 {
            return None;
        }
        let mut points = self.fingers.values();
        let (&a, &b) = (points.next()?, points.next()?);
        let distance = a.distance(b);
        distance.is_finite().then(|| (a.lerp(b, 0.5), distance.max(1.)))
    }
}

impl Gallery {
    pub fn cancel_gesture(&mut self) {
        self.gesture = Gestures::default();
    }
    fn pinch(&mut self, p: Pointer, point: Pos2) -> bool {
        let old = self.gesture.pair();
        let count = self.gesture.fingers.len();
        if p.phase == Phase::Down && self.gesture.area.contains(point) {
            self.gesture.fingers.entry(p.id).or_insert(point);
        }
        // Commit the last genuine coordinate before dropping its id. An UP
        // with no intermediate MOVE is still a valid change in distance.
        if matches!(p.phase, Phase::Move | Phase::Up)
            && let Some(position) = self.gesture.fingers.get_mut(&p.id)
            && *position != point
        {
            *position = point;
            if let (Some((center, d0)), Some((now, d1))) = (old, self.gesture.pair()) {
                if let Some(look) = &mut self.preview {
                    look.adjust(self.gesture.area, center, d1 / d0, now - center);
                } else if self.state.view == View::Grid
                    && let Some((initial, gap)) = self.gesture.grid_start
                {
                    // Accumulating clamped per-sample ratios would make a
                    // pinch out to 300% and back alter the original 100%.
                    let zoom = (initial * (d1 / gap)).clamp(0.62, 2.);
                    if self.state.zoom != zoom {
                        self.update().zoom = zoom;
                    }
                }
            }
        }
        if matches!(p.phase, Phase::Up | Phase::Leave | Phase::Cancel) {
            self.gesture.fingers.remove(&p.id);
        }
        let remaining = self.gesture.fingers.len();
        if remaining != count {
            // Three or more fingers pause scaling. Establish a fresh baseline
            // once a pair remains, independent of Android's pointer id order.
            self.gesture.grid_start = self.gesture.pair().map(|(_, gap)| (self.state.zoom, gap));
        }
        if !self.gesture.pinching && remaining < 2 {
            return false;
        }
        // The primary pointer is also held by egui. Keep its eventual
        // release from opening or modifying a card after the pinch.
        self.gesture.pinching = remaining > 0;
        self.gesture.clear_press();
        self.gesture.suppress();
        true
    }
    pub fn pointer(&mut self, p: Pointer, ppp: f32) {
        if !self.open || !ppp.is_finite() || ppp <= 0. {
            return;
        }
        let point = pos2(p.x / ppp, p.y / ppp);
        if !point.is_finite() {
            return;
        }
        if self.dialog.is_some() || self.work.busy() {
            self.cancel_gesture();
            return;
        }
        let touch = p.source == Source::Finger;
        if touch && self.pinch(p, point) {
            return;
        }
        if p.phase == Phase::Cancel {
            self.cancel_gesture();
            return;
        }
        if p.phase == Phase::Down {
            self.gesture.clear_press();
            self.gesture.blocked = None;
            if !self.gesture.area.contains(point) || (!touch && p.buttons & 1 == 0) {
                return;
            }
            let index = if self.gesture.controls.iter().any(|r| r.contains(point)) {
                None
            } else {
                self.gesture
                    .hits
                    .iter()
                    .rev()
                    .find(|(_, r)| r.contains(point))
                    .map(|x| x.0)
            };
            self.gesture.press = Some(Press {
                source: p.source,
                id: p.id,
                index,
                origin: point,
                pos: point,
                when: Instant::now(),
                held: false,
                moved: false,
                time: p.time_us,
            });
            return;
        }
        if !matches!(p.phase, Phase::Move | Phase::Up | Phase::Leave) {
            return;
        }
        let Some(mut down) = self.gesture.press.take() else {
            return;
        };
        if down.id != p.id || down.source != p.source {
            self.gesture.press = Some(down);
            return;
        }
        if p.phase == Phase::Leave {
            self.gesture.clear_press();
            return;
        }
        let delta = point - down.pos;
        let dt = p.time_us.saturating_sub(down.time).max(1000) as f32 / 1e6;
        down.pos = point;
        down.time = p.time_us;
        let total = point - down.origin;
        down.moved |= total.length() >= 8.;
        if down.moved {
            self.gesture.suppress();
            if let Some(look) = &mut self.preview {
                if look.zoom > 1. {
                    look.adjust(self.gesture.area, point, 1., delta);
                } else if p.phase == Phase::Up && total.x.abs() > 68f32.max(total.y.abs() * 1.3) {
                    self.preview_step(if total.x < 0. { 1 } else { -1 });
                }
            } else if self.state.view == View::Gallery {
                if total.x.abs() > 62. {
                    self.step(if total.x < 0. { 1 } else { -1 });
                    down.origin = point;
                }
            } else if (!touch || down.held) && self.query.organized() && down.index.is_some() {
                self.gesture.feedback = self.target(down.index.unwrap(), point);
            } else if touch {
                self.scroll = (self.scroll - delta.y).max(0.);
                self.gesture.speed =
                    (self.gesture.speed * 0.6 - delta.y / dt * 0.4).clamp(-4100., 4100.);
            }
        }
        if p.phase == Phase::Up {
            if down.held {
                self.gesture.suppress();
            }
            if !down.held && !down.moved {
                self.gesture.released = Some(point);
            }
            if let (Some(src), Some(dest)) = (down.index, self.gesture.feedback.take()) {
                self.drop_cards(src, dest.at, dest.how);
            }
        } else {
            self.gesture.press = Some(down);
        }
    }
    fn target(&self, from: usize, p: Pos2) -> Option<DropPoint> {
        if !self.gesture.area.contains(p) {
            return None;
        }
        let (index, rect) = *self.gesture.hits.iter().find(|(_, r)| r.contains(p))?;
        let source = self.page.items.get(from)?;
        let dest = self.page.items.get(index)?;
        if index == from
            || !matches!(source.kind, Kind::Project | Kind::Stack)
            || !matches!(dest.kind, Kind::Project | Kind::Stack)
        {
            return None;
        }
        let progress = if self.state.view == View::Grid {
            (p.x - rect.left()) / rect.width()
        } else {
            (p.y - rect.top()) / rect.height()
        };
        let how = if self.query.inside.is_empty()
            && source.kind == Kind::Project
            && (0.28..0.72).contains(&progress)
        {
            Place::Stack
        } else if progress < 0.5 {
            Place::Before
        } else {
            Place::After
        };
        Some(DropPoint {
            at: index,
            how,
            cursor: p,
        })
    }
    fn dragging(&self) -> Option<(usize, Pos2)> {
        let p = self.gesture.press.as_ref()?;
        if !p.moved
            || self.preview.is_some()
            || !self.query.organized()
            || p.source == Source::Finger && !p.held
            || self.state.view == View::Gallery
        {
            return None;
        }
        let source = p.index?;
        matches!(
            self.page.items.get(source)?.kind,
            Kind::Project | Kind::Stack
        )
        .then_some((source, p.pos))
    }
    pub(super) fn drag_target(&mut self) {
        if let Some((index, pos)) = self.dragging() {
            self.gesture.feedback = self.target(index, pos);
        }
    }
    pub(super) fn gesture_frame(&mut self, ctx: &Context) {
        let now = Instant::now();
        if self.modal() {
            self.gesture.speed = 0.;
        }
        let dt = self
            .gesture
            .last_frame
            .replace(now)
            .map_or(0., |last| (now - last).as_secs_f32().min(0.05));
        if let Some(p) = &mut self.gesture.press {
            if p.source == Source::Finger
                && !p.held
                && !p.moved
                && self.state.view != View::Gallery
                && self.preview.is_none()
                && let Some(index) = p.index
            {
                let wait = Duration::from_millis(380);
                if p.when.elapsed() >= wait {
                    p.held = true;
                    self.gesture.suppress();
                    self.toggle(index, false);
                } else {
                    ctx.request_repaint_after(wait.saturating_sub(p.when.elapsed()));
                }
            }
        } else if self.gesture.speed.abs() > 18. && self.preview.is_none() {
            self.scroll = (self.scroll + dt * self.gesture.speed).max(0.);
            self.gesture.speed *= (-8.8 * dt).exp();
            ctx.request_repaint();
        }
        if let Some((_, p)) = self.dragging()
            && let Some(metrics) = self.metrics
        {
            let area = self.gesture.area;
            let dy = if p.y < area.top() + 36. {
                -1.
            } else if p.y > area.bottom() - 36. {
                1.
            } else {
                0.
            };
            let max = (metrics.extent(self.page.items.len()) - area.height()).max(0.);
            let target = (self.scroll + dy * 720. * dt).clamp(0., max);
            if target != self.scroll {
                self.scroll = target;
                ctx.request_repaint();
            }
        }
    }
    pub(super) fn toggle(&mut self, index: usize, range: bool) {
        let Some(item) = self.page.items.get(index) else {
            return;
        };
        if item.kind != Kind::Project {
            return;
        }
        self.choose.multi = true;
        if range && let Some(anchor) = self.choose.anchor {
            for n in anchor.min(index)..=anchor.max(index) {
                if let Some(c) = self.page.items.get(n)
                    && c.kind == Kind::Project
                {
                    self.choose.keys.insert(c.key.clone());
                }
            }
        } else if !self.choose.keys.remove(&item.key) {
            self.choose.keys.insert(item.key.clone());
        }
        self.choose.anchor = Some(index);
        self.select(index);
    }
    pub(super) fn select_all(&mut self) {
        if self.page.eligible == 0 {
            return;
        }
        if self.state.view == View::Gallery {
            self.view(View::Grid);
        }
        self.choose.multi = true;
        self.choose.keys = self
            .page
            .items
            .iter()
            .filter(|c| c.kind == Kind::Project)
            .map(|c| c.key.clone())
            .collect();
    }
    pub(super) fn move_cards(&mut self, paths: &[String], target: &str, how: Place, title: &str) {
        let page = self.page.clone();
        let inside = self.query.inside.clone();
        let state = self.update();
        let result = state
            .layout
            .arrange(&page.items, &inside, paths, target, how, title);
        if let Err(e) = result {
            self.notice(e);
            return;
        }
        if inside.is_empty() && state.layout.manual {
            state.sort = Sort::Manual;
            state.asc = false;
        }
        self.choose.keys.clear();
        self.choose.multi = false;
        self.filter();
    }
    fn drop_cards(&mut self, index: usize, dest: usize, how: Place) {
        let Some(from) = self.page.items.get(index).cloned() else {
            return;
        };
        let Some(to) = self.page.items.get(dest).cloned() else {
            return;
        };
        let keys = if self.choose.keys.contains(&from.key) {
            self.picked()
                .iter()
                .map(|c| c.key.clone())
                .collect::<Vec<_>>()
        } else {
            vec![from.key.clone()]
        };
        if keys.contains(&to.key) {
            return;
        }
        if how == Place::Stack && to.kind == Kind::Project {
            self.stack_dialog(keys, to.key.clone());
        } else {
            self.move_cards(&keys, &to.key, how, "");
        }
    }
    pub(super) fn preview_step(&mut self, delta: i32) {
        let n = self.page.items.len() as i32;
        for step in 1..=n {
            let i = (self.choose.focus as i32 + step * delta).rem_euclid(n) as usize;
            if self.page.items[i].previewable() {
                self.select(i);
                self.preview = Some(Look::default());
                break;
            }
        }
    }
    pub(super) fn back(&mut self) -> bool {
        if self.dialog.take().is_some() {
            self.work.tasks.history = None;
            self.work.history = None;
            return true;
        }
        if self.preview.take().is_some() {
            return true;
        }
        if self.work.busy() {
            self.cancel_job();
            return true;
        }
        if self.choose.multi {
            self.choose.keys.clear();
            self.choose.multi = false;
            return true;
        }
        if !self.query.search.is_empty() {
            self.query.search.clear();
            self.reset();
            return true;
        }
        if !self.query.inside.is_empty() {
            self.query.inside.clear();
            self.reset();
            return true;
        }
        if self.query.mode == Mode::Folder && !self.query.folder.is_empty() {
            self.folder(model::parent(&self.query.folder).into());
            return true;
        }
        false
    }
    pub(super) fn cancel_job(&mut self) {
        self.work.study = None;
        self.work.organization = None;
        self.work.tasks.organization = None;
        self.work.operation = None;
        self.work.save_as = None;
        self.work.tasks.study = None;
        if let Some(job) = &self.work.tasks.operation {
            job.cancel();
        }
        if let Some(job) = &self.work.tasks.exporting {
            job.cancel();
        }
        self.refresh();
    }
}
impl Desk {
    pub fn gallery_back(&mut self) -> bool {
        if !self.gallery.open {
            return false;
        }
        self.gallery.back()
    }
    pub fn gallery_key(&mut self, key: Key, m: Modifiers) -> bool {
        #[cfg(feature = "open-probe")]
        if key == Key::Enter && self.gallery.open {
            crate::open_probe::event(if self.gallery.probe_ready() { "enter" } else { "early_enter" });
            if self.projects.modal() || self.shell.settings || self.lan.open || self.gallery.dialog.is_some() {
                crate::open_probe::event("enter_modal");
            }
            if self.gallery.work.busy() { crate::open_probe::event("enter_busy"); }
            if self.context.wants_keyboard_input() { crate::open_probe::event("enter_focused"); }
            if self.gallery.choose.multi { crate::open_probe::event("enter_multi"); }
            if self.gallery.current().is_none() { crate::open_probe::event("enter_empty"); }
        }
        if !self.gallery.open || self.projects.modal() || self.shell.settings || self.lan.open {
            return false;
        }
        let g = &mut self.gallery;
        if key == Key::Escape {
            return g.back();
        }
        if g.dialog.is_some() || g.work.busy() {
            return false;
        }
        if (m.command || m.ctrl) && key == Key::F && g.preview.is_none() {
            g.search_focus = true;
            return true;
        }
        if self.context.wants_keyboard_input() {
            return false;
        }
        if g.preview.is_some() {
            match key {
                Key::ArrowLeft => g.preview_step(-1),
                Key::ArrowRight => g.preview_step(1),
                Key::Enter => {
                    if let Some(c) = g.current() {
                        g.open_card(c);
                    }
                }
                Key::Space => g.preview = None,
                Key::Num0 => g.preview = Some(Look::default()),
                Key::Minus | Key::Plus | Key::Equals => {
                    let area = g.gesture.area;
                    g.preview.as_mut().unwrap().adjust(
                        area,
                        area.center(),
                        if key == Key::Minus { 0.8 } else { 1.25 },
                        Vec2::ZERO,
                    );
                }
                _ => return false,
            }
            return true;
        }
        match key {
            Key::A if m.command || m.ctrl => g.select_all(),
            Key::ArrowLeft => g.step(-1),
            Key::ArrowRight => g.step(1),
            Key::ArrowUp | Key::ArrowDown => {
                let back = key == Key::ArrowUp;
                if g.state.view == View::Gallery {
                    let i = (g.query.mode as usize + if back { 5 } else { 1 }) % 6;
                    g.switch(Mode::ALL[i]);
                } else {
                    let n = g.metrics.map_or(1, |m| m.columns);
                    g.select(if back {
                        g.choose.focus.saturating_sub(n)
                    } else {
                        g.choose.focus + n
                    });
                }
            }
            Key::Home => g.select(0),
            Key::End => g.select(usize::MAX),
            Key::Enter => {
                if g.choose.multi {
                    g.toggle(g.choose.focus, m.shift)
                } else if let Some(c) = g.current() {
                    g.open_card(c);
                }
            }
            Key::Space => {
                if g.current().is_some_and(|c| c.previewable()) {
                    g.preview = Some(Look::default());
                }
            }
            Key::Delete if g.choose.multi && !g.choose.keys.is_empty() => g.ask_trash(g.picked()),
            Key::Backspace => return g.back(),
            _ => return false,
        }
        true
    }
}
