//! A paired device can offer a drawing location. Only an explicit local
//! action can move the camera or change the edit target. This is not a
//! document operation and never travels in history or a reconnect log.
use super::*;
use crate::View;

const WAIT: &str = "请先完成同步并确认两端没有待处理的修改";
const STALE: &str = "工程或连接已变化，请重新发送接画位置";
const INVALID: &str = "接画位置不可用";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Capability {
    #[default]
    Unknown,
    Advertised,
    Ready,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Place {
    pub revision: u64,
    size: [u32; 2],
    layer: u64,
    mask: bool,
    center: [f32; 2],
    // Document pixels across the shorter viewport edge. No screen DPI,
    // absolute window coordinates or device identifiers cross the link.
    span: f32,
    radians: f32,
    mirror: bool,
    fitted: bool,
}

impl Place {
    fn capture(view: View, doc: &Document, revision: u64) -> Result<Self> {
        let place = Self {
            revision,
            size: doc.dimensions(),
            layer: doc.active,
            mask: doc.edit_mask,
            center: view.document(view.rect.center()).into(),
            span: view.rect.size().min_elem() / view.zoom,
            radians: view.radians,
            mirror: view.mirror,
            fitted: view.fitted,
        };
        if !place.matches(doc) {
            return Err(INVALID.into());
        }
        Ok(place)
    }

    pub fn matches(self, doc: &Document) -> bool {
        self.size == doc.dimensions()
            && doc
                .layer(self.layer)
                .is_some_and(|l| !self.mask || l.mask.is_some())
            && self
                .center
                .into_iter()
                .all(|v| v.is_finite() && v.abs() <= 16_777_216.)
            && (0.001..=16_777_216.).contains(&self.span)
            && self.radians.abs() <= std::f32::consts::TAU
    }

    fn restore(self, mut view: View) -> Result<View> {
        if view.locked {
            return Err("请先解锁画布视角".into());
        }
        if !view.rect.is_positive() || !view.rect.is_finite() {
            return Err(INVALID.into());
        }
        view.mirror = self.mirror;
        if self.fitted {
            view.fit();
        } else {
            view.fitted = false;
            view.radians = self.radians;
            view.zoom = (view.rect.size().min_elem() / self.span).clamp(0.005, 64.);
            view.pan = egui::Vec2::ZERO;
            view.pan = view.rect.center() - view.screen(self.center.into());
            view.constrain_touch();
        }
        Ok(view)
    }
}

#[derive(Clone, Default, PartialEq)]
pub(super) struct Snapshot {
    pub version: u64,
    pub eligible: Vec<Peer>,
    pub offers: Vec<(Peer, Place)>,
}

pub(super) struct SendPlace {
    pub peer: Peer,
    pub epoch: u64,
    pub version: u64,
    pub place: Place,
}

impl Desk {
    fn ready_for_place(&self) -> Result<&Session> {
        let s = self.lan.session.as_ref().ok_or(OFFLINE)?;
        if s.key != Some(self.projects.current.key) {
            return Err("请先返回共享工程".into());
        }
        if let Some(reason) = self.pending_canvas_draft() {
            return Err(reason.into());
        }
        if self.paint.busy()
            || self.input.contact.is_some()
            || self.editor.drawing()
            || self.input.gesture.active()
            || self.input.pan.is_some()
            || self.input.turn.is_some()
            || self.close
            || self.projects.modal()
            || self.selections.special_view()
        {
            return Err("请先结束当前操作并回到图层画布".into());
        }
        if s.uncaptured || s.waiting.is_some()
            || s.received.is_some()
            || s.status.serial != s.epoch
            || s.status.handoff.version != s.seen
            || s.status.stats.pending != 0
            || s.status.conflict.is_some()
            || s.status.local_conflict
            || s.baseline
                .as_ref()
                .is_none_or(|(rev, _)| *rev != self.editor.revision())
        {
            return Err(WAIT.into());
        }
        Ok(s)
    }

    pub(super) fn send_place(&self, peer: Peer) -> Result<()> {
        let s = self.ready_for_place()?;
        if !s.status.handoff.eligible.contains(&peer) {
            return Err(STALE.into());
        }
        s.action(Cmd::SendPlace(SendPlace {
            peer,
            epoch: s.epoch,
            version: s.seen,
            place: Place::capture(self.view, self.editor.doc(), s.status.stats.revision)?,
        }))
    }

    pub(super) fn accept_place(&mut self, peer: Peer, place: Place) -> Result<()> {
        let s = self.ready_for_place()?;
        if !s.status.handoff.offers.contains(&(peer, place))
            || place.revision != s.status.stats.revision
            || !place.matches(self.editor.doc())
        {
            return Err(STALE.into());
        }
        let view = place.restore(self.view)?;
        if !self.prepare_mask_target() {
            return Err(self.message.clone());
        }
        // All fallible checks precede any change to the editor or view.
        self.close_mask_view();
        self.dock.clear_layer_state();
        self.activate_panel_layer(place.layer, false);
        self.editor.edit_mask(place.mask);
        self.view = view;
        self.context.request_repaint();
        Ok(())
    }

    pub(super) fn handoff_panel(&mut self, ui: &mut egui::Ui, status: &Status, host: bool) {
        let offers = &status.handoff;
        if offers.eligible.is_empty() {
            return;
        }
        let ready = self.ready_for_place().map(|_| ());
        ui.strong("跨设备接画");
        if let Err(reason) = &ready {
            ui.weak(reason);
        } else if self.view.locked && !offers.offers.is_empty() {
            ui.weak("画布视角已锁定。解锁后可以接画，仍可发送本机位置。");
        } else {
            ui.weak("发送当前图层、蒙版编辑状态和视角。对方点击「接着画」后才会切换。");
        }
        for &peer in &offers.eligible {
            ui.push_id(("handoff", peer), |ui| {
                ui.spacing_mut().interact_size.y = if self.android { 40. } else { 32. };
                ui.horizontal_wrapped(|ui| {
                    if host {
                        ui.label(format!("设备 {peer}"));
                    } else {
                        ui.label("电脑");
                    }
                    if ui
                        .add_enabled(ready.is_ok(), egui::Button::new("发送接画位置"))
                        .clicked()
                        && let Err(reason) = self.send_place(peer)
                    {
                        self.lan.hint = reason;
                    }
                    if let Some(&(_, place)) = offers.offers.iter().find(|(p, _)| *p == peer) {
                        if let Some(layer) = self.editor.doc().layer(place.layer) {
                            let name: String = layer.name.chars().take(24).collect();
                            let target = if place.mask { "蒙版" } else { "图层" };
                            ui.label(format!("{target}「{name}」"));
                        }
                        if ui
                            .add_enabled(
                                ready.is_ok() && !self.view.locked,
                                egui::Button::new("接着画"),
                            )
                            .clicked()
                        {
                            match self.accept_place(peer, place) {
                                Ok(()) => {
                                    self.lan.command(Cmd::DismissPlace(peer, place));
                                    self.lan.hide();
                                    self.message = "已切换到接画位置，继续使用本机画笔".into();
                                }
                                Err(reason) => self.lan.hint = reason,
                            }
                        }
                        if ui.button("忽略").clicked() {
                            self.lan.command(Cmd::DismissPlace(peer, place));
                        }
                    }
                });
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lan::packet::Note;
    use egui::{Rect, pos2, vec2};
    use mousedraw_canvas::Depth;

    #[test]
    fn accept_only_a_finite_matching_location_and_clamp_to_local_zoom() {
        let doc = Document::new(1920, 960, Depth::Eight).unwrap();
        let mut view = View::new(doc.dimensions());
        assert!(Place::capture(view, &doc, 1).is_err());
        view.layout(Rect::from_min_size(pos2(40., 25.), vec2(580., 900.)));
        let valid = Place {
            fitted: false,
            ..Place::capture(view, &doc, 1).unwrap()
        };
        let data = serde_json::to_vec(&Note::Place(valid)).unwrap();
        assert!(matches!(Note::decode(&data), Ok(Note::Place(p)) if p == valid));
        for bad in [
            Place {
                layer: u64::MAX,
                ..valid
            },
            Place {
                mask: true,
                ..valid
            },
            Place {
                size: [400, 200],
                ..valid
            },
            Place {
                center: [f32::INFINITY, 0.],
                ..valid
            },
            Place {
                center: [0., -1e20],
                ..valid
            },
            Place {
                radians: 7.,
                ..valid
            },
            Place { span: 0., ..valid },
            Place {
                span: f32::NAN,
                ..valid
            },
        ] {
            assert!(!bad.matches(&doc));
        }
        for (span, expected) in [(0.01, 64.), (9_000_000., 0.005)] {
            let place = Place { span, ..valid };
            assert!(place.matches(&doc));
            let restored = place.restore(view).unwrap();
            assert_eq!(restored.zoom, expected);
            assert!(restored.pan.is_finite());
        }
    }
}
