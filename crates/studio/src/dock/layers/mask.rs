//! Layer options keep one pending numeric edit. A drag should not create
//! hundreds of revisions or queue hundreds of large feather projections.
use super::*;
use serde_json::json;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Field {
    Density,
    Feather,
}

pub(super) struct Draft {
    project: u64,
    revision: u64,
    id: LayerId,
    field: Field,
    value: f64,
}

impl Draft {
    fn new(desk: &Desk, field: Field, value: f64) -> Self {
        Self {
            project: desk.projects.current.key,
            revision: desk.editor.revision(),
            id: desk.editor.doc().active,
            field,
            value,
        }
    }

    fn valid(&self, desk: &Desk) -> bool {
        let doc = desk.editor.doc();
        self.project == desk.projects.current.key && self.revision == desk.editor.revision()
            && doc.active == self.id && doc.active_layer().mask.is_some()
            && !doc.active_layer().locked && !doc.ancestors(self.id).any(|l| l.locked)
    }
}

impl LayerPanel {
    pub(super) fn mask_controls(&mut self, ui: &mut Ui, desk: &Desk, layer: &Layer) {
        if self.mask_edit.as_ref().is_some_and(|s| !s.valid(desk)) {
            self.mask_edit = None;
        }
        for (field, stored) in [
            (Field::Density, f64::from(layer.mask_density) * 100. / 65535.),
            (Field::Feather, layer.mask_feather()),
        ] {
            let mut value = self.mask_edit.as_ref().filter(|s| s.field == field)
                .map_or(stored, |s| s.value);
            let hit = ui.push_id((desk.projects.current.key, layer.id, field), |ui| {
                ui.add(match field {
                    Field::Density => egui::Slider::new(&mut value, 0.0..=100.0)
                        .text("蒙版浓度").suffix("%").max_decimals(2),
                    Field::Feather => egui::Slider::new(&mut value, 0.0..=512.0)
                        .logarithmic(true).smallest_positive(0.1)
                        .text("蒙版羽化").suffix(" px").max_decimals(2),
                })
            }).inner;
            if hit.changed() && value.is_finite() {
                self.mask_edit = Some(Draft::new(desk, field, value));
            }
        }
    }

    pub(super) fn finish_mask(&mut self, desk: &mut Desk, cancel: bool) {
        let Some(s) = self.mask_edit.take() else { return };
        if cancel || !s.valid(desk) || !s.value.is_finite() { return; }
        desk.finish_ink();
        if !s.valid(desk) { return; }
        let layer = desk.editor.doc().active_layer();
        let density = amount(s.value as f32);
        let (title, patch) = match s.field {
            Field::Density if density != layer.mask_density =>
                ("蒙版浓度", json!({"maskDensity": f64::from(density) / 65535.})),
            Field::Feather if s.value != layer.mask_feather() =>
                ("蒙版羽化", json!({"maskFeather": s.value})),
            _ => return,
        };
        let action = desk.action_parameter(title, || json!({"kind":"layer","patch":patch}));
        match desk.editor.edit(title, |d| {
            match s.field {
                Field::Density => d.active_mut().mask_density = density,
                Field::Feather => d.active_mut().set_mask_feather(s.value)?,
            }
            Ok(())
        }) {
            Ok(()) => desk.action_committed(action),
            Err(error) => desk.message = error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_controls_commit_once_keep_raw_data_and_discard_stale_releases() {
        let mut d = Desk::new(Default::default(), true, None);
        d.editor.add_mask(true).unwrap();
        let mut p = LayerPanel::default();
        let rev = d.editor.revision();
        let draft = |d: &Desk| Draft::new(d, Field::Feather, 2.25);
        p.mask_edit = Some(draft(&d));
        p.finish_mask(&mut d, true);
        p.mask_edit = Some(Draft { project: d.projects.current.key.wrapping_add(1), ..draft(&d) });
        p.finish_mask(&mut d, false);
        p.mask_edit = Some(Draft { revision: rev.wrapping_add(1), ..draft(&d) });
        p.finish_mask(&mut d, false);
        assert_eq!(rev, d.editor.revision());
        p.mask_edit = Some(draft(&d));
        p.finish_mask(&mut d, false);
        let after = d.editor.revision();
        p.finish_mask(&mut d, false);
        assert_ne!(rev, after);
        assert_eq!(after, d.editor.revision());
        assert_eq!(d.editor.doc().active_layer().mask_feather(), 2.25);
        assert!(d.editor.undo());
        assert_eq!(d.editor.doc().active_layer().mask_feather(), 0.);
        assert!(d.editor.redo());
        p.mask_edit = Some(Draft::new(&d, Field::Density, 38.));
        p.finish_mask(&mut d, false);
        d.editor.edit("停用", |doc| {
            doc.active_mut().mask_enabled = false;
            Ok(())
        }).unwrap();
        p.run(&mut d, Action::InvertMask);
        let layer = d.editor.doc().active_layer();
        assert!(!layer.mask_enabled);
        assert_eq!(layer.mask_density, amount(38.));
        assert_eq!(layer.mask_feather(), 2.25);
        assert_eq!(layer.mask_default, 0);
    }
}
