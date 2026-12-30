//! A second raster lane for heavy, independent bitmap contacts. Only
//! background workers enter here. No editor state lives on the helper
//! between packets, so cancel, close and an idle app release every page.
use mousedraw_canvas::{Change, Coord, Document, Editor, InkPoint, StrokeSpec, Tiles};
use mousedraw_ink::Dab;
use std::{
    collections::BTreeSet,
    sync::{
        Arc, Weak,
        mpsc::{Receiver, SyncSender, sync_channel},
    },
};

#[derive(Clone)]
pub(crate) struct Input {
    pub samples: Arc<Vec<InkPoint>>,
    pub start: usize,
    pub count: usize,
    pub offset: usize,
    pub gaps: Vec<usize>,
    // None for movement, Some(None) for a device without a separate up.
    pub end: Option<Option<InkPoint>>,
    pub ticket: Option<Weak<()>>,
}

struct Half {
    editor: Editor,
    out: Vec<Dab>,
    touched: BTreeSet<Coord>,
}

impl Half {
    fn new(editor: Editor) -> Box<Self> {
        Box::new(Self {
            editor,
            out: Vec::new(),
            touched: BTreeSet::new(),
        })
    }

    fn apply(&mut self, input: &Input) -> Option<bool> {
        let mut gaps = input.gaps.iter().copied().peekable();
        let samples = &input.samples[input.start..input.start + input.count];
        let cancelled = || input.ticket.as_ref().is_some_and(|t| t.strong_count() == 0);
        for (chunk, points) in samples.chunks(64).enumerate() {
            if cancelled() { return None; }
            if gaps.peek().is_none() {
                self.out.clear();
                if (chunk + 1) * 64 >= samples.len() && let Some(Some(up)) = input.end {
                    if let Some(done) = self.editor.try_end_batch_at(points, up, &mut self.out) {
                        return Some(done);
                    }
                } else if self.editor.try_push_batch_into(points, &mut self.out) {
                    continue;
                }
            }
            for (i, &point) in points.iter().enumerate() {
                if cancelled() { return None; }
                if gaps.peek() == Some(&(input.offset + chunk * 64 + i)) {
                    gaps.next();
                    self.editor.start_segment();
                }
                self.out.clear();
                self.editor.push_into(point, &mut self.out);
            }
        }
        input.end.map(|up| match up {
            Some(point) => self.editor.end_at(point),
            None => self.editor.end(),
        })
    }

    fn transfer(
        &mut self,
        pages: &mut Tiles,
        odd: bool,
        end: bool,
        joined: &mut Change,
    ) -> Option<()> {
        let mut dirty = self.editor.take_change();
        if let Change::Tiles(current) = &dirty {
            self.touched.extend(current);
        }
        if end {
            // Final quantization, pruning or an empty commit may replace
            // a page last published in an earlier movement packet.
            dirty = Change::Tiles(std::mem::take(&mut self.touched));
        }
        match &dirty {
            Change::None => return Some(()),
            Change::All => return None,
            Change::Tiles(keys) => {
                let tiles = self.editor.doc().current_plane();
                for &key @ [cx, cy] in keys {
                    if (((cx ^ cy) & 1) != 0) != odd {
                        return None;
                    }
                    pages.set(key, tiles.tile(key).cloned());
                }
            }
        }
        joined.merge(dirty);
        Some(())
    }
}

struct Peer {
    tx: SyncSender<(Box<Half>, Input)>,
    rx: Receiver<(Box<Half>, Option<bool>)>,
}

impl Peer {
    fn start() -> Option<Self> {
        let (tx, requests) = sync_channel::<(Box<Half>, Input)>(1);
        let (answers, rx) = sync_channel(1);
        std::thread::Builder::new()
            .name("image-stamp".into())
            .spawn(move || {
                while let Ok((mut peer, packet)) = requests.recv() {
                    let result = peer.apply(&packet);
                    drop(packet);
                    if answers.send((peer, result)).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self { tx, rx })
    }
}

struct Active {
    left: Box<Half>,
    right: Box<Half>,
    image: Tiles,
}

pub(crate) struct Frame {
    pub image: Tiles,
    pub change: Change,
    pub sealed: Option<bool>,
}

#[derive(Default)]
pub(crate) struct Pair {
    active: Option<Active>,
    peer: Option<Peer>,
    enabled: Option<bool>,
    #[cfg(test)]
    forced: bool,
}

impl Pair {
    pub fn begin(&mut self, doc: &Document, spec: &StrokeSpec) -> bool {
        self.reset();
        if spec.brush.size < 224. || (spec.brush.tip.is_none() && !self.test_rounds()) {
            return false;
        }
        // Leave capacity for input, presentation and the system on mobile.
        if !*self
            .enabled
            .get_or_insert_with(|| std::thread::available_parallelism().is_ok_and(|n| n.get() >= 4))
        {
            return false;
        }
        let Some((left, right)) = Editor::bitmap_workers(doc, spec) else {
            return false;
        };
        if self.peer.is_none() {
            self.peer = Peer::start();
        }
        if self.peer.is_none() {
            self.enabled = Some(false);
            return false;
        }
        self.active = Some(Active {
            left: Half::new(left),
            right: Half::new(right),
            image: doc.current_plane().clone(),
        });
        true
    }

    pub fn active(&self) -> bool {
        self.active.is_some()
    }
    pub fn reset(&mut self) {
        self.active = None;
    }

    fn test_rounds(&self) -> bool {
        #[cfg(test)]
        if self.forced { return true; }
        false
    }

    #[cfg(test)]
    pub(crate) fn switch(&mut self, on: bool) {
        assert!(!self.active());
        self.enabled = Some(on);
        self.forced = true;
    }

    /// Both halves must acknowledge the same prefix before a frame escapes.
    /// A missing peer, stale replay or bad ownership discards both outputs.
    pub fn render(&mut self, input: Input) -> Option<Frame> {
        let Active {
            mut left,
            right,
            mut image,
        } = self.active.take()?;
        let peer = self.peer.as_ref()?;
        peer.tx.send((right, input.clone())).ok()?;
        let a = left.apply(&input);
        let (mut right, b) = peer.rx.recv().ok()?;
        if input.ticket.as_ref().is_some_and(|t| t.strong_count() == 0) {
            return None;
        }
        let sealed = match (a, b) {
            (Some(x), Some(y)) if input.end.is_some() => Some(x || y),
            (None, None) if input.end.is_none() => None,
            _ => return None,
        };
        let mut change = Change::None;
        left.transfer(&mut image, false, sealed.is_some(), &mut change)?;
        right.transfer(&mut image, true, sealed.is_some(), &mut change)?;
        if sealed.is_none() {
            self.active = Some(Active {
                left,
                right,
                image: image.clone(),
            });
        }
        Some(Frame {
            image,
            change,
            sealed,
        })
    }
}

#[cfg(test)]
mod tests;
