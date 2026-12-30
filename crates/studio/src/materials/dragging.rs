//! A material drag temporarily uncovers the same canvas that will receive it.
//! Until the threshold is crossed, the scroll area still owns vertical swipes.
use super::*;
use crate::view::View;

#[derive(Default)]
pub(super) struct Dragging {
    grab: Option<Grab>,
    zones: Vec<Zone>,
}
struct Zone {
    rect: Rect,
    id: String,
    title: String,
}
struct Grab {
    id: String,
    start: Pos2,
    pressed: f64,
    finger: bool,
    live: bool,
}
impl Dragging {
    pub fn live(&self) -> bool {
        self.grab.as_ref().is_some_and(|p| p.live)
    }
    pub fn cancel(&mut self) -> bool {
        self.grab.take().is_some()
    }
    pub fn clear_zones(&mut self) {
        self.zones.clear();
    }
    pub fn zone(&mut self, rect: Rect, scope: &Scope, title: &str) {
        if rect.height() < 18. || rect.width() < 30. {
            return;
        }
        let id = match scope {
            Scope::Folder(id) => id.clone(),
            Scope::Unfiled => String::new(),
            _ => return,
        };
        self.zones.push(Zone {
            rect,
            id,
            title: title.into(),
        });
    }
    pub fn begin(&mut self, id: &str, start: Pos2, pressed: f64, finger: bool) {
        self.grab = Some(Grab {
            id: id.into(),
            start,
            pressed,
            finger,
            live: false,
        });
    }
    fn moved(&mut self, pos: Pos2, now: f64, end: bool) -> bool {
        let Some(d) = self.grab.as_mut() else {
            return false;
        };
        if d.live {
            return true;
        }
        let motion = pos - d.start;
        if motion.length() < 7. {
            if end {
                self.cancel();
            }
            return false;
        }
        if d.finger && now - d.pressed < 0.38 && motion.y.abs() > motion.x.abs() {
            self.cancel();
            return false;
        }
        d.live = true;
        true
    }
}

/// Keep clipping and snap tests in document coordinates, including when
/// zoomed out, panned, rotated or mirrored. Snap radius is six screen points.
fn destination(view: &View, pos: Pos2, snap: bool) -> Option<[f32; 2]> {
    if !view.hit(pos) {
        return None;
    }
    let delta = view.document(pos).to_vec2() - view.size * 0.5;
    let limit = 6. / view.zoom;
    Some([delta.x, delta.y].map(|v| if snap && v.abs() <= limit { 0. } else { v }))
}

impl Shelf {
    fn move_to_folder(&mut self, id: &str, folder: &str) {
        let ids = if self.many && self.checked.contains(id) {
            self.selected_ids()
        } else {
            vec![id.into()]
        };
        if !folder.is_empty() && !self.book.folders.iter().any(|f| f.id == folder) {
            self.fail("此文件夹已更改，请刷新目录");
            return;
        }
        self.mark(&ids, |m| {
            m.folder = (!folder.is_empty()).then(|| folder.into())
        });
        self.notice(format!("已移动 {} 项", ids.len()));
        self.checked.clear();
    }

    pub(super) fn handle_drag(&mut self, ctx: &Context, view: &View) -> bool {
        if self.dragging.grab.is_none() {
            return false;
        }
        let (pos, end, down, time, snap) = ctx.input(|i| {
            // Android emits PointerGone just after the up event. Read the
            // release coordinates themselves, never the last hover position.
            let up = i.events.iter().rev().find_map(|e| match e {
                egui::Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pos,
                    pressed: false,
                    ..
                } => Some(*pos),
                _ => None,
            });
            (
                up.or_else(|| i.pointer.interact_pos()),
                up.is_some(),
                i.pointer.primary_down(),
                i.time,
                !i.modifiers.alt,
            )
        });
        let Some(pos) = pos.filter(|p| p.is_finite() && ctx.screen_rect().contains(*p)) else {
            self.dragging.cancel();
            return false;
        };
        if (!down && !end) || self.task.is_some() {
            self.dragging.cancel();
            return false;
        }
        if !self.dragging.moved(pos, time, end) {
            return false;
        }
        let Some(grab) = self.dragging.grab.as_ref() else {
            return false;
        };
        let id = grab.id.clone();
        let Some(&index) = self.results.by_id.get(&id) else {
            self.dragging.cancel();
            return false;
        };
        let folder = self
            .dragging
            .zones
            .iter()
            .find(|z| z.rect.contains(pos))
            .map(|z| z.id.clone());
        let at = destination(view, pos, snap);
        let brush = self.cards[index].origin == Origin::Brush;
        if end {
            self.dragging.cancel();
            if let Some(folder) = folder {
                self.move_to_folder(&id, &folder);
            } else if let Some(offset) = at {
                self.choose(id.clone());
                if brush {
                    self.target(Action::UseBrush(id));
                } else {
                    self.target(Action::Place {
                        new: false,
                        items: vec![self.cards[index].clone()],
                        at: Some(offset),
                    });
                }
            } else {
                self.notice("请将素材拖入画布范围或左侧文件夹");
            }
            ctx.request_repaint();
            return true;
        }

        let c = crate::dock::chrome::Chrome::new(ctx.style().visuals.dark_mode);
        let layer = egui::LayerId::new(egui::Order::Tooltip, Id::new("drag-material"));
        let painter = ctx.layer_painter(layer);
        for target in &self.dragging.zones {
            let selected = target.rect.contains(pos);
            let edge = if selected { c.accent } else { c.edge };
            painter.rect(
                target.rect,
                6.,
                if selected { c.pink } else { c.sheet },
                Stroke::new(1., edge),
                StrokeKind::Inside,
            );
            let origin = target.rect.left_center() + vec2(10., 0.);
            painter.with_clip_rect(target.rect.shrink(2.)).text(
                origin,
                Align2::LEFT_CENTER,
                &target.title,
                FontId::proportional(13.),
                c.text,
            );
        }
        let label = if folder.is_some() {
            "移至文件夹"
        } else if at.is_none() {
            "移入画布"
        } else if brush {
            "使用笔刷"
        } else {
            "置入图层"
        };
        if let Some([x, y]) = at
            && folder.is_none()
            && !brush
        {
            let p = painter.with_clip_rect(view.rect);
            let center = view.size * 0.5;
            let stroke = Stroke::new(1., c.accent);
            if x == 0. {
                p.line_segment(
                    [
                        view.screen(pos2(center.x, 0.)),
                        view.screen(pos2(center.x, view.size.y)),
                    ],
                    stroke,
                );
            }
            if y == 0. {
                p.line_segment(
                    [
                        view.screen(pos2(0., center.y)),
                        view.screen(pos2(view.size.x, center.y)),
                    ],
                    stroke,
                );
            }
            let anchor = view.screen((center + vec2(x, y)).to_pos2());
            p.circle_stroke(anchor, 6., Stroke::new(2., c.accent));
            p.circle_filled(anchor, 2., C::WHITE);
        }
        let bounds = ctx.screen_rect();
        let size = vec2(110., 112.).min(bounds.size());
        let corner = (pos + Vec2::splat(17.))
            .min(bounds.max - size)
            .max(bounds.min);
        let rect = Rect::from_min_size(corner, size);
        painter.rect(
            rect,
            8.,
            c.sheet,
            Stroke::new(1., c.edge),
            StrokeKind::Inside,
        );
        let preview = Rect::from_min_max(rect.min + Vec2::splat(6.), rect.max - vec2(6., 28.));
        let card = &self.cards[index];
        if let Some(image) = self.cache.show(ctx, card, 300) {
            Zoom::default().paint(&painter, preview, image.display_size(card), &image);
        }
        painter.text(
            rect.center_bottom() - vec2(0., 15.),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(13.),
            c.text,
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn touch_swipe_scrolls_but_hold_and_lateral_drags_place() {
        let mut gesture = Dragging::default();
        gesture.begin("demo", Pos2::ZERO, 5., true);
        assert!(!gesture.moved(pos2(2., 19.), 5.1, false));
        assert!(gesture.grab.is_none());
        gesture.begin("demo", Pos2::ZERO, 5., true);
        assert!(gesture.moved(pos2(1., 23.), 5.4, false));
        gesture.begin("demo", Pos2::ZERO, 5., true);
        assert!(gesture.moved(pos2(24., 4.), 5.1, false));
        gesture.begin("demo", Pos2::ZERO, 5., false);
        assert!(!gesture.moved(pos2(3., 3.), 5.6, true));
        assert!(gesture.grab.is_none());
    }
    #[test]
    fn drag_placement_respects_mirrored_rotated_paper_and_snap() {
        let mut view = View::new([400, 200]);
        view.layout(Rect::from_min_size(Pos2::ZERO, vec2(1000., 700.)));
        view.radians = 0.183;
        view.pan = vec2(31., -16.);
        view.mirror = true;
        view.zoom = 2.;
        let p = view.screen(pos2(201., 140.));
        let [x, y] = destination(&view, p, true).unwrap();
        assert_eq!(x, 0.);
        assert!((y - 40.).abs() < 0.001);
        assert!((destination(&view, p, false).unwrap()[0] - 1.).abs() < 0.001);
        assert!(destination(&view, view.screen(pos2(-8., 50.)), true).is_none());
        assert!(destination(&view, pos2(-2000., -2000.), false).is_none());
    }
}
