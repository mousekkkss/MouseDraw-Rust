//! Losslessly re-pack a single inactive plane during idle time. On compact
//! devices, include large visible planes that would otherwise stay raw.
//! The job has no authority to edit a document. Even a successful scan is
//! discarded if it would leave a second resident copy in undo, a current
//! save, a pinned layer or another editor.
use super::{Coord, Document, Editor, Entry, LayerId, Resident, Tiles};

#[derive(Default)]
pub struct Cursor {
    include_visible: bool,
    first: Option<usize>,
    // Across revisions, skip plane roots already covered by a full scan.
    // Weak directory tokens never keep a pixel allocation alive.
    covered: Vec<Option<crate::tiles::TilesToken>>,
    position: usize,
    start: Coord,
}

pub struct Scan {
    position: usize,
    layer: LayerId,
    start: Coord,
    input: Tiles,
}

pub struct Packed {
    scan: Scan,
    resume: Option<Coord>,
    output: Option<Tiles>,
    savings: usize,
}

fn eligible(doc: &Document, position: usize, include_visible: bool) -> Option<(LayerId, &Tiles)> {
    let layer = doc.layers.get(position / 2)?;
    let mask = position % 2 != 0;
    let plane = if mask { layer.mask.as_ref()? } else { &layer.pixels };
    if plane.is_empty() { return None; }
    if layer.visible && layer.opacity != 0 && (!mask || layer.mask_enabled)
        && (!include_visible || plane.iter().nth(15).is_none())
    {
        return None;
    }
    Some((layer.id, plane))
}

impl Cursor {
    /// Start a new revision without retaining the previous document.
    pub fn restart(&mut self, include_visible: bool) {
        self.position = 0;
        self.start = [0; 2];
        self.include_visible = include_visible;
        self.first = None;
    }

    // Swap the active plane and slot zero for this sweep. Keep the directory
    // keys and the history alias checks indexed by the physical slot.
    fn slot(&self) -> usize {
        let first = self.first.unwrap_or(0);
        if self.position == 0 { first }
        else if self.position == first { 0 }
        else { self.position }
    }

    fn complete(&mut self, doc: &Document, resume: Option<Coord>) {
        let slot = self.slot();
        if resume.is_none()
            && let Some((_, plane)) = eligible(doc, slot, self.include_visible)
        {
            if self.covered.len() <= slot {
                self.covered.resize_with(slot + 1, || None);
            }
            self.covered[slot] = Some(plane.token());
        }
        self.advance(resume);
    }

    pub fn finished(&self, doc: &Document) -> bool {
        self.position / 2 >= doc.layers.len()
    }

    /// Inspect at most 64 directory slots per visit. Skip short planes
    /// already loaded in packed form without scheduling a background job.
    pub fn next(&mut self, editor: &Editor) -> Option<Scan> {
        if editor.drawing() {
            return None;
        }
        if self.include_visible && self.first.is_none() {
            self.first = Some(editor.doc.active_index().unwrap_or(0) * 2
                + usize::from(editor.doc.edit_mask));
        }
        let stop = (self.position + 64).min(editor.doc.layers.len() * 2);
        while self.position < stop {
            let slot = self.slot();
            if let Some((layer, input)) = eligible(&editor.doc, slot, self.include_visible)
                && !self.covered.get(slot).and_then(Option::as_ref)
                    .is_some_and(|prior| prior.matches(input))
            {
                // Check only presence of an expansion, no pixel reads, locks
                // or allocation. Always leave longer planes to the worker.
                if self.include_visible && self.start == [0; 2]
                    && !input.iter().enumerate().any(|(i, (_, t))| i == 32 || t.contiguous_pixels().is_some())
                {
                    self.complete(&editor.doc, None);
                    continue;
                }
                return Some(Scan {
                    position: slot,
                    layer,
                    start: self.start,
                    input: input.clone(),
                });
            }
            self.advance(None);
        }
        None
    }

    fn advance(&mut self, resume: Option<Coord>) {
        if let Some(coord) = resume {
            self.start = coord;
        } else {
            self.position += 1;
            self.start = [0, 0];
        }
    }

    /// Does not change history, selection, view, saved state or revision.
    /// Only touch the same immutable root, including its exact history
    /// aliases. Never walk hundreds of layers in each past snapshot.
    pub fn adopt(&mut self, editor: &mut Editor, result: Packed) -> usize {
        let Packed { scan, resume, output, savings } = result;
        if self.slot() != scan.position || self.start != scan.start || editor.drawing() {
            return 0;
        }
        if !eligible(&editor.doc, scan.position, self.include_visible).is_some_and(|(layer, current)| {
            layer == scan.layer && current.same(&scan.input)
        }) {
            self.advance(None);
            return 0;
        }
        let Some(next) = output else {
            self.complete(&editor.doc, resume);
            return 0;
        };
        let owners = scan.input.owners();
        if owners > 2 {
            // Current editor and the job each own one reference. References
            // to a shared plane directory are deliberately left alone.
            if editor.undo.len() + editor.redo.len() > 256 {
                self.advance(None);
                return 0;
            }
            let aliases = editor.undo.iter_mut().chain(&mut editor.redo)
                .filter_map(|entry| scan.alias(entry)).count();
            if aliases + 2 != owners {
                self.advance(None);
                return 0;
            }
            for alias in editor.undo.iter_mut().chain(&mut editor.redo)
                .filter_map(|entry| scan.alias(entry))
            {
                *alias = next.clone();
            }
        }
        *scan.target(&mut editor.doc).expect("validated target") = next;
        self.complete(&editor.doc, resume);
        savings
    }
}

impl Scan {
    pub fn run(self, checkpoint: impl FnMut() -> Result<(), String>) -> Result<Packed, String> {
        let (resume, output, savings) = self.input.compact_portion(self.start, checkpoint)?;
        Ok(Packed { scan: self, resume, output, savings })
    }

    fn target<'a>(&self, doc: &'a mut Document) -> Option<&'a mut Tiles> {
        let layer = doc.layers.get_mut(self.position / 2)?;
        if layer.id != self.layer {
            return None;
        }
        if self.position % 2 == 0 { Some(&mut layer.pixels) } else { layer.mask.as_mut() }
    }

    fn alias<'a>(&self, entry: &'a mut Entry) -> Option<&'a mut Tiles> {
        let plane = match entry.doc.as_mut()? {
            // An active spill holds a reader on the whole document.
            // The owner count below includes this directory only once.
            // Exclude a pinned alias from the ready-to-rewrite set.
            Resident::Full(doc) => self.target(std::sync::Arc::get_mut(doc)?)?,
            Resident::Plane(p) => &mut p.pixels,
        };
        plane.same(&self.input).then_some(plane)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[test]
fn visible_sweep_is_bounded_and_does_not_revisit_unchanged_directories() {
    use crate::{Depth, EDGE, PIXELS, Tile, tiles::BYTES};
    use std::sync::Arc;

    let mut d = Document::new(72 * EDGE, EDGE, Depth::Sixteen).unwrap();
    for x in 0..72 {
        let tile = (0..PIXELS).map(|i| [1791, 3331, x as u16, i as u16]).collect();
        d.active_mut().pixels.set([x, 0], Some(Arc::new(Tile::from_pixels(tile).unwrap())));
    }
    let mut e = Editor::new(d);
    let mut scan = Cursor::default();
    assert!(scan.next(&e).is_none());
    scan.restart(true);
    let original = e.doc().active_layer().pixels.token();
    let mut saved = 0;
    let mut batches = 0;
    while let Some(piece) = scan.next(&e) {
        let ready = piece.run(|| Ok(())).unwrap();
        saved += scan.adopt(&mut e, ready);
        batches += 1;
    }
    assert_eq!(batches, 2);
    assert!(saved > 72 * BYTES / 2);
    assert!(!original.matches(&e.doc().active_layer().pixels));
    assert!(!e.unsaved());
    assert_eq!(e.revision(), 0);
    for x in [0, 47, 48, 71] {
        assert_eq!(e.doc().active_layer().pixels.pixel(x * EDGE + 29, 1),
                   [1791, 3331, x as u16, 157]);
    }
    scan.restart(true);
    assert!(scan.next(&e).is_none());
    e.edit("edit", |doc| {
        doc.active_mut().pixels.row_mut(2, 0, 72 * EDGE)[0] = [173, 51, 24, 0];
        Ok(())
    }).unwrap();
    scan.restart(true);
    let stale = scan.next(&e).unwrap().run(|| Ok(())).unwrap();
    assert!(e.undo());
    assert_eq!(scan.adopt(&mut e, stale), 0);
    assert_eq!(e.doc().active_layer().pixels.pixel(2, 0), [1791, 3331, 0, 2]);
    assert!(e.redo());
    assert_eq!(e.doc().active_layer().pixels.pixel(2, 0), [173, 51, 24, 0]);
}

#[cfg(test)]
#[test]
fn compact_sweep_reclaims_the_active_mask_first_and_visits_slot_zero_once() {
    use crate::{Depth, EDGE, Layer, PIXELS, Tile};
    use std::sync::Arc;
    let mut d = Document::new(20 * EDGE, EDGE, Depth::Sixteen).unwrap();
    let mut raw = Tiles::default();
    for x in 0..20 {
        let src = (0..PIXELS).map(|n| [9, 63, x as u16, n as u16]).collect();
        raw.set([x, 0], Some(Arc::new(Tile::from_pixels(src).unwrap())));
    }
    d.active_mut().pixels = raw;
    let cold = Tile::from_pixels(vec![[2, 9, 73, 227]; PIXELS]).unwrap().compact_for_memory().unwrap();
    let cold = Arc::new(cold);
    for n in 2..128 {
        let mut l = Layer::empty(n, "Background");
        for x in 0..20 {
            l.pixels.set([x, 0], Some(Arc::clone(&cold)));
        }
        d.layers.push(l);
    }
    let mut last = Layer::empty(128, "Active");
    let mut mask = Tiles::default();
    for x in 0..20 {
        let tile = Tile::from_pixels(vec![[0, 0, 0, x as u16]; PIXELS]).unwrap();
        // Include a packed page expanded by a legacy contiguous reader.
        let tile = tile.compact_for_memory().unwrap();
        let _ = tile.pixels();
        mask.set([x, 0], Some(Arc::new(tile)));
    }
    last.mask = Some(mask);
    last.mask_enabled = true;
    d.layers.push(last);
    d.active = 128;
    d.edit_mask = true;
    let mut editor = Editor::new(d);
    let mut sweep = Cursor::default();
    sweep.restart(true);
    let mut slots = vec![];
    while !sweep.finished(editor.doc()) {
        if let Some(scan) = sweep.next(&editor) {
            slots.push(scan.position);
            let result = scan.run(|| Ok(())).unwrap();
            assert!(sweep.adopt(&mut editor, result) > 0);
        }
    }
    assert_eq!(slots, [255, 0]);
    assert_eq!(editor.doc().current_plane().pixel(17 * EDGE, 2), [0, 0, 0, 17]);
    assert_eq!(editor.revision(), 0);
}
