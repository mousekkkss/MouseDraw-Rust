//! Aggregate hit counts only. One stack record per draw or packet on the
//! current worker. No clock, global counters, image data or input identifiers.
use super::{Brush, Color};
use crate::{Contact, PaintMode, blend::Blend, head::ImageRow};
use std::cell::Cell;
use std::io::Write;
use std::sync::OnceLock;

pub(super) struct Trace {
    kind: Option<&'static str>,
    terminal: Option<bool>,
    owner: u8,
    fine: bool,
    ink: Color,
    spans: Cell<u64>,
    taps: Cell<u64>,
    groupable: Cell<u64>,
    weighted: Cell<u64>,
    weighted_nonzero: Cell<u64>,
    multiply: Cell<u64>,
    partial: Cell<u64>,
    solid: Cell<u64>,
}

impl Trace {
    pub(super) fn new(b: &Brush, ink: Color, partition: Option<(u32, bool)>, terminal: Option<bool>) -> Self {
        static ENABLED: OnceLock<bool> = OnceLock::new();
        let active = *ENABLED.get_or_init(|| std::env::var_os("MD_TEST_SHALLOW_TRACE").is_some());
        let kind = if !active || b.size < 1024. || !b.supports_coated_packets(ink) {
            None
        } else {
            match (b.tip.as_ref().map(|t| t.rgb().is_some()), b.paint_mode) {
                (Some(true), mode) if mode == PaintMode::default() => Some("color"),
                (Some(false), PaintMode::Color(Blend::Multiply)) => Some("multiply"),
                _ => None,
            }
        };
        Self {
            kind, terminal, ink, owner: partition.map_or(0, |(_, odd)| 1 + u8::from(odd)),
            fine: b.contact == Contact::Fine,
            spans: Cell::new(0), taps: Cell::new(0), groupable: Cell::new(0),
            weighted: Cell::new(0), weighted_nonzero: Cell::new(0),
            multiply: Cell::new(0), partial: Cell::new(0), solid: Cell::new(0),
        }
    }

    pub(super) fn active(&self) -> bool { self.kind.is_some() }

    // Count only complete quads fitting the proposed 32-word block,
    // including partial leading and trailing blocks at a tile edge.
    pub(super) fn direct(&self, row: &ImageRow<'_>, n: usize, inner: bool, depth: f32) {
        if !self.active() { return; }
        self.packet(n, n);
        if inner && n >= 24 && depth == 0. && row.adjacent_samples()
            && row.paper().is_none_or(|p| p.stationary())
        {
            self.groupable.set(self.groupable.get() + (n / 4 * 4) as u64);
        }
    }

    pub(super) fn packet(&self, span: usize, taps: usize) {
        self.spans.set(self.spans.get() + span as u64);
        self.taps.set(self.taps.get() + taps as u64);
    }

    // Each accepted row returns early. Do not attribute its deferred
    // Multiply readout to the generic Brush::lay_ink call site.
    pub(super) fn weight(&self, words: &[u16]) {
        if !self.active() { return; }
        self.weighted.set(self.weighted.get() + words.len() as u64);
        let positive = words.iter().filter(|&&w| w != 0).count() as u64;
        self.weighted_nonzero.set(self.weighted_nonzero.get() + positive);
    }

    #[inline]
    pub(super) fn blend(&self, base: Color, pigment: Color, weight: u16) {
        if self.kind != Some("multiply") || weight == 0 || pigment[..3] != self.ink[..3] { return; }
        self.multiply.set(self.multiply.get() + 1);
        match base[3] {
            0 => {},
            u16::MAX => self.solid.set(self.solid.get() + 1),
            _ => self.partial.set(self.partial.get() + 1),
        }
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        let Some(kind) = self.kind else { return; };
        if self.spans.get() == 0 { return; }
        let route = match self.terminal {
            None => "direct",
            Some(false) => "packet",
            Some(true) => "terminal",
        };
        let _ = writeln!(std::io::stderr().lock(),
            "lean_step bitmap_hits kind={kind} route={route} owner={} fine={} span={} taps={} groupable={} weights={} weights_nonzero={} mul_nonzero={} mul_partial={} mul_opaque={}",
            self.owner, self.fine, self.spans.get(), self.taps.get(), self.groupable.get(),
            self.weighted.get(), self.weighted_nonzero.get(), self.multiply.get(),
            self.partial.get(), self.solid.get());
    }
}
