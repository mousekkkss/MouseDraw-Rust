//! Compact serial writers can show a huge RGB tip without keeping a
//! second, equally large pigment image for its first few impressions.
//! Keep just the resolved dabs. They contain the original coordinates,
//! color, material and sensor-derived alpha. Never run the walker twice.
use super::*;

// A live opening can be resolved again at most twice. A long stroke
// then uses ordinary pigment pages. Do not keep growing a replay log.
const MARKS: usize = 4;
const PACKETS: usize = 2;

#[derive(Default)]
pub(super) struct Opening {
    marks: Vec<Dab>,
    packets: usize,
}

impl Raster {
    pub(crate) fn defer_color_opening(&mut self) {
        if self.partition.is_none() && self.pages.is_empty() && self.opening.is_none() {
            self.opening = Some(Opening::default());
        }
    }

    pub(crate) fn has_opening(&self) -> bool { self.opening.is_some() }

    // Switching to the general point path needs the original pigment,
    // not an inverse of the already composed pixels. The immutable
    // baseline remains unchanged for the whole editor transaction.
    pub(crate) fn materialize_opening(&mut self, surface: &mut impl Surface, b: &Brush,
                                       ink: Color, seed: u64) {
        if let Some(saved) = self.opening.take() && !saved.marks.is_empty() {
            self.coat(surface, b, ink, seed, &saved.marks, false, false);
        }
    }

    pub(crate) fn coated_packet(&mut self, surface: &mut impl Surface, b: &Brush, ink: Color,
                                seed: u64, dabs: &[Dab], terminal: bool) {
        if dabs.is_empty() { return; }
        let Some(mut saved) = self.opening.take() else {
            return self.coat(surface, b, ink, seed, dabs, terminal, false);
        };
        // Do not move a packet boundary across a second full raster
        // group or require a large temporary vector for an unbounded tail.
        if dabs.len() > coated::CHUNK - saved.marks.len()
            || saved.marks.try_reserve_exact(dabs.len()).is_err()
        {
            if !saved.marks.is_empty() {
                self.coat(surface, b, ink, seed, &saved.marks, false, false);
            }
            return self.coat(surface, b, ink, seed, dabs, terminal, false);
        }
        saved.marks.extend_from_slice(dabs);
        saved.packets += 1;
        let brief = !terminal && saved.marks.len() <= MARKS && saved.packets <= PACKETS;
        self.coat(surface, b, ink, seed, &saved.marks, terminal, brief);
        // An unsupported span or a refused scratch allocation may have
        // used the scalar writer. It already owns the pigment in that case.
        if brief && self.pages.is_empty() && !self.memory.refused() {
            self.opening = Some(saved);
        }
    }
}
