//! History pressure can leave space for only the retained pixels. Reserve
//! the directory and UTF-8 names fallibly before publishing a copy. The
//! document stays borrowed throughout. Extension maps still use std's
//! normal BTreeMap clone and pixel roots stay shared.
use super::*;

impl Document {
    /// Make a history directory, reporting failed layer and name reserves.
    /// No selection, metadata, or layer properties are removed to fit.
    pub fn try_history_copy(&self) -> Option<Self> {
        copy_directory(self, |len| len)
    }
}

impl Editor {
    /// Like snapshot(), but allow the save scheduler to decline a failed
    /// layer or name reserve before a worker ever sees the document.
    /// During a contact the saved revision still owns the pre-stroke plane.
    pub fn try_snapshot(&self) -> Option<(u64, Document)> {
        self.snapshot_with(|n| n)
    }

    fn snapshot_with(&self, request: impl FnMut(usize) -> usize) -> Option<(u64, Document)> {
        let before = self.live.as_ref().map(|live| &live.before);
        let source = before.map_or(&self.doc, |p| p.base.as_ref());
        let mut saved = copy_directory(source, request)?;
        if let Some(plane) = before { *target(&mut saved) = plane.pixels.clone(); }
        Some((self.state, saved))
    }
}

fn copy_directory(doc: &Document, mut request: impl FnMut(usize) -> usize) -> Option<Document> {
    let mut layers = Vec::new();
    layers.try_reserve_exact(request(doc.layers.len())).ok()?;
    for layer in &doc.layers {
        let mut name = String::new();
        name.try_reserve_exact(request(layer.name.len())).ok()?;
        name.push_str(&layer.name);
        layers.push(Layer {
            name,
            metadata: layer.metadata.clone(),
            pixels: layer.pixels.clone(),
            mask: layer.mask.clone(),
            ..*layer
        });
    }
    Some(Document {
        metadata: doc.metadata.clone(),
        assets: doc.assets.clone(),
        planes: doc.planes.clone(),
        selection: doc.selection.clone(),
        layers,
        ..*doc
    })
}

fn detach(handle: Arc<Document>) -> Option<Document> {
    Arc::try_unwrap(handle).map_or_else(|shared| shared.try_history_copy(), Some)
}

impl ColdSnapshot {
    /// Borrow the immutable plane-less editing base and the one plane
    /// belonging to this revision. Directory reuse requires identical Arc
    /// ownership, not the same layer id, dimensions, name or revision.
    pub fn plane_parts(&self) -> Option<(&Arc<Document>, &Tiles)> {
        let Resident::Plane(p) = &self.0 else { return None; };
        Some((&p.base, &p.pixels))
    }

    /// Keep the live history entry if a layer directory cannot be built.
    pub fn try_into_document(self) -> Option<Document> {
        match self.0 {
            Resident::Full(doc) => detach(doc),
            Resident::Plane(p) => {
                let mut doc = detach(p.base)?;
                *target(&mut doc) = p.pixels;
                Some(doc)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_snapshot_refusal_leaves_both_sides_of_a_live_edit_intact() {
        for mask in [false, true] {
            let mut d = Document::new(128, 128, Depth::Sixteen).unwrap();
            d.layers.push(Layer::empty(2, "第二层"));
            d.active = 2;
            d.active_mut().mask = Some(Tiles::default());
            d.edit_mask = mask;
            target(&mut d).row_mut(22, 21, 128)[0] = if mask {
                [0, 0, 0, 219]
            } else {
                [321, 479, 577, 0]
            };
            let mut editor = Editor::new(d);
            let (revision, original) = editor.snapshot();
            for live in [false, true] {
                if live {
                    assert!(editor.begin(StrokeSpec {
                        brush: Brush::default(), tool: Tool::Brush,
                        color: [61000, 61000, 61000, 65535], seed: 23,
                    }));
                    editor.push(InkPoint::new(22.5, 21.5, 1., 1000));
                    assert!(!editor.doc().current_plane().same(original.current_plane()));
                }
                let current = editor.doc().current_plane().token();
                for failed in 0..=original.layers.len() {
                    let mut step = 0;
                    assert!(editor.snapshot_with(|size| {
                        step += 1;
                        if step == failed + 1 { usize::MAX } else { size }
                    }).is_none());
                    assert_eq!(editor.revision(), revision);
                    assert_eq!(editor.drawing(), live);
                    assert!(current.matches(editor.doc().current_plane()));
                }
                let (saved_revision, saved) = editor.try_snapshot().unwrap();
                assert_eq!(saved_revision, revision);
                assert_eq!((saved.active, saved.edit_mask), (original.active, mask));
                assert!(saved.current_plane().same(original.current_plane()));
                assert!(saved.active_layer().pixels.same(&original.active_layer().pixels));
                assert!(saved.active_layer().mask.as_ref().unwrap()
                    .same(original.active_layer().mask.as_ref().unwrap()));
            }
            assert!(editor.end());
            let (next, saved) = editor.try_snapshot().unwrap();
            assert_ne!(next, revision);
            assert!(saved.current_plane().same(editor.doc().current_plane()));
            assert!(editor.undo());
            assert!(editor.doc().current_plane().same(original.current_plane()));
            assert!(editor.redo());
            assert!(editor.doc().current_plane().same(saved.current_plane()));
        }
    }

    #[test]
    fn refuse_the_directory_or_each_name_before_committing_the_copy() {
        let mut d = Document::new(512, 512, Depth::Sixteen).unwrap();
        d.dpi = 271.8;
        d.paper = Some([4471, 333, 999, 65535]);
        d.metadata.insert("test".to_owned(), "true".into());
        d.assets.insert("asset".into(), vec![9, 7, 34].into());
        d.selection = Some(crate::Selection::new(d.dimensions(), 22844));
        for id in 2..=128 {
            let mut l = Layer::empty(id, format!("layer {id} 🖋"));
            l.metadata.insert("n".into(), format!("{id}").into());
            l.mask = (id % 3 == 0).then(Tiles::default);
            l.clip = id % 2 == 0;
            l.visible = !l.clip;
            l.fill_opacity = id as u16 * 37;
            l.alpha_lock = id % 4 == 0;
            l.pixels.row_mut(0, 1, 1)[0] = [id as u16, 1, 2, u16::MAX];
            d.layers.push(l);
        }
        d.active = 126;
        d.edit_mask = true;
        d.planes.insert("source".into(), d.current_plane().clone());
        d.validate().unwrap();
        let before = d.layers[29].pixels.token();
        for fail in 0..=d.layers.len() {
            let mut index = 0;
            assert!(copy_directory(&d, |n| {
                index += 1;
                if index == fail + 1 { usize::MAX } else { n }
            }).is_none());
            assert!(before.matches(&d.layers[29].pixels));
        }
        let c = d.try_history_copy().unwrap();
        c.validate().unwrap();
        assert_eq!((c.dpi, c.paper, c.active, c.edit_mask), (d.dpi, d.paper, 126, true));
        assert_eq!(c.selection.as_ref().unwrap().base(), 22844);
        assert_eq!(c.metadata, d.metadata);
        assert!(Arc::ptr_eq(&c.assets["asset"], &d.assets["asset"]));
        assert!(c.planes["source"].same(&d.planes["source"]));
        assert_eq!(c.layers.len(), d.layers.len());
        for (a, b) in c.layers.iter().zip(&d.layers) {
            assert_eq!(a.name, b.name);
            assert_eq!(a.metadata, b.metadata);
            assert_eq!((a.clip, a.visible, a.fill_opacity, a.alpha_lock),
                (b.clip, b.visible, b.fill_opacity, b.alpha_lock));
            assert!(a.pixels.same(&b.pixels));
            assert_eq!(a.mask.is_some(), b.mask.is_some());
            if let Some(mask) = &a.mask { assert!(mask.same(b.mask.as_ref().unwrap())); }
        }
    }
}
