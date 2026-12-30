//! Transient controls attached to the sketch layer strip. A physical press
//! can span several render frames, or both ends can arrive in one batch.
use super::*;
use crate::{Phase, Pointer, Source, shell::Mode};
use egui::{LayerId as Surface, Pos2};
use std::time::{Duration, Instant};
mod card;
mod rail;
#[cfg(test)]
mod tests;

const HOLD: Duration = Duration::from_millis(420);

#[derive(Clone, Copy)]
struct Hit {
    project: u64,
    frame: u64,
    point_scale: f32,
    surface: Surface,
    bounds: Rect,
}

#[derive(Clone, Copy)]
struct Add {
    owner: (Source, u64),
    at: Pos2,
    target: Hit,
    down: u64,
    elapsed: Instant,
    canceled: bool,
    held: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Quick,
    More,
    Delete(u64),
}

#[derive(Clone, Copy)]
struct Card {
    project: u64,
    target: LayerId,
    page: Page,
}

#[derive(Default)]
pub(super) struct Sketch {
    expanded: Option<u64>,
    hit: Option<Hit>,
    add: Option<Add>,
    card: Option<Card>,
    amount: Option<Box<crate::ui::adjust::Adjust>>,
    press: Option<(u64,Rect)>,
    scroll: Option<f32>,
}

impl Sketch {
    pub(super) fn collapse(&mut self)->bool{self.expanded.take().is_some()}

    pub(super) fn add_owner(&self) -> Option<(Source, u64)> {
        self.add.map(|t|t.owner)
    }

    #[cfg(test)]
    pub(super) fn card_for(&self, id: LayerId) -> bool {
        self.card.is_some_and(|card| card.target == id)
    }
}

fn rail_ready(d: &Desk) -> bool {
    d.shell.active_layout == Mode::Sketch && !d.creative_active()
        && !d.gallery.open && !d.focus && d.shell.options.rail && d.shell.layer_strip
        && !d.panel && !d.shell.tray.open()
}

fn visible(d:&Desk)->bool{
    rail_ready(d)&&!d.shell.palette&&!d.brush_open
}

impl Hit {
    fn current(self, d: &Desk, p: Pos2) -> bool {
        self.frame == d.frame_count && self.project == d.projects.current.key
            && self.point_scale == d.ppp && self.bounds.contains(p) && rail_ready(d)
            && d.sketch_show_strip(d.context.screen_rect())
            && d.workbench_available(p) && d.context.layer_id_at(p) == Some(self.surface)
    }
}

impl LayerPanel {
    pub(super) fn drop_card(&mut self) -> bool {
        if self.sketch.card.take().is_none() { return false; }
        self.sketch.amount=None;
        self.sketch.press=None;
        self.sketch.scroll=None;
        self.scrub = None;
        self.mask_edit = None;
        self.edit = None;
        true
    }

    pub(super) fn cancel_sketch_controls(&mut self) -> bool {
        let add = self.sketch.add.take().is_some();
        self.drop_card() || add
    }

    pub(super) fn toggle_sketch_card(&mut self, d: &mut Desk, force: bool) {
        let project = d.projects.current.key;
        let target = d.editor.doc().active;
        d.brush_open=false;
        d.shell.palette=false;
        let same = self.sketch.card.is_some_and(|c| c.project == project && c.target == target);
        self.drop_card();
        if force || !same {
            self.options_open = false;
            self.multi = false;
            self.selected.clear();
            self.sketch.card = Some(Card { project, target, page: Page::Quick });
        }
        d.context.request_repaint();
    }

    pub(super) fn sketch_add_button(&mut self, ui: &mut Ui, d: &mut Desk, r: Rect, c: Chrome) {
        self.sketch.hit = rail_ready(d).then_some(Hit {
            project: d.projects.current.key,
            frame: d.frame_count,
            point_scale: d.ppp,
            surface: ui.layer_id(),
            bounds: r.intersect(ui.clip_rect()),
        });
        let pressed = self.sketch.add.as_ref().is_some_and(|t| !t.canceled);
        if c.icon(ui, r, "新建图层", Icon::Plus, 20., pressed).clicked() && !pressed {
            self.drop_card();
            self.run(d, Action::Add);
        }
        let Some(t) = self.sketch.add.as_mut() else { return; };
        if t.canceled || t.target.project != d.projects.current.key
            || t.target.point_scale != d.ppp || !r.contains(t.at)
        {
            t.canceled = true;
            return;
        }
        let wait = HOLD.saturating_sub(t.elapsed.elapsed());
        if !wait.is_zero() && !t.held {
            ui.ctx().request_repaint_after(wait);
        } else {
            t.held = true;
            let hint = cell(r.center().x - 22., r.bottom() - 1., 44., 30.);
            let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.id().with("add-hint")));
            p.rect_filled(hint, 6., c.text);
            p.text(hint.center(), egui::Align2::CENTER_CENTER, "添加", egui::FontId::proportional(12.), c.sheet);
        }
    }
}

impl Desk {
    #[cfg(test)]
    pub(crate) fn sketch_layer_example(&mut self, full: bool) {
        self.choose_layout(Mode::Sketch);
        self.shell.options.rail = true;
        self.shell.layer_strip = true;
        self.shell.options.creative = false;
        self.panel = false;
        self.shell.palette = false;
        self.brush_open = false;
        self.dock.layers.sketch.card = Some(Card {
            project: self.projects.current.key, target: self.editor.doc().active,
            page: if full { Page::More } else { Page::Quick },
        });
    }

    pub(super) fn sketch_layer_pointer(&mut self, p: Pointer, pos: Pos2) -> bool {
        if p.phase == Phase::Down && self.dock.layers.sketch.add_owner().is_some_and(|owner|
            owner == (p.source,p.id)
                || owner.0 == Source::Finger && matches!(p.source,Source::Pen|Source::Eraser))
        {
            self.dock.layers.sketch.add = None;
        }
        if let Some(mut add) = self.dock.layers.sketch.add.take() {
            if add.owner != (p.source, p.id) {
                if p.phase == Phase::Down { add.canceled = true; }
                self.dock.layers.sketch.add = Some(add);
                return true;
            }
            let hit = self.dock.layers.sketch.hit;
            add.canceled |= (add.at - pos).length_sq() > 144. || hit.is_none_or(|h|
                h.surface != add.target.surface || h.bounds != add.target.bounds
                || h.project != add.target.project || h.point_scale != add.target.point_scale
                || !h.current(self, add.at));
            let elapsed = p.time_us.saturating_sub(add.down);
            add.held |= elapsed >= HOLD.as_micros() as u64;
            if p.phase == Phase::Move {
                self.dock.layers.sketch.add = Some(add);
            } else if p.phase == Phase::Up && !add.canceled && !add.held
                && hit.is_some_and(|h| h.current(self, pos))
            {
                let mut layers = std::mem::take(&mut self.dock.layers);
                layers.run(self, Action::Add);
                self.dock.layers = layers;
            }
            self.context.request_repaint();
            return true;
        }
        if p.phase != Phase::Down || self.input.ui.is_some() || self.input.contact.is_some()
            || self.input.sampling.is_some() || self.input.pan.is_some()
            || self.input.gesture.active() || self.input.swatch.is_some() || self.shell.adjust.dragging()
        { return false; }
        if self.dock.layers.sketch.card.is_some() && self.in_canvas(pos) {
            self.dock.layers.drop_card();
            self.context.request_repaint();
            return matches!(p.source, Source::Finger | Source::Mouse);
        }
        if p.source == Source::Mouse || p.buttons & 14 != 0 { return false; }
        let Some(hit) = self.dock.layers.sketch.hit.filter(|hit| hit.current(self, pos))
            else { return false; };
        self.dock.layers.drop_card();
        self.dock.layers.sketch.add = Some(Add {
            owner: (p.source,p.id), at: pos, target: hit, down: p.time_us,
            elapsed: Instant::now(), held: false, canceled: false,
        });
        self.input.hover = None;
        self.raw.events.push(egui::Event::PointerGone);
        self.timing.control();
        self.context.request_repaint();
        true
    }
}
