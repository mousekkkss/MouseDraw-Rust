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
