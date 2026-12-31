use super::*;

impl Brush {
    /// Preflight immutable, independent stamps before either worker takes a
    /// document snapshot. Per-contact streams run identically on both workers.
    /// Tile ownership only affects the scanline writes, never input filtering,
    /// spacing, tip selection, paper coordinates or random draws.
    pub fn supports_tile_workers(&self, ink: Color) -> bool {
        // An immutable non-linear coat still reads only its own pixel.
        // Coordinates for dissolve remain absolute in each partition.
        if self.supports_coated_packets(ink) { return true; }
        let c = &self.controls;
        if self.independent_dual() || self.uses_liquid() || self.sample_lower
            || self.needs_length() || self.paint_mode != Default::default()
            || self.symmetry != crate::Symmetry::None || self.continuous(Tool::Brush)
            || c.closed_fill || c.ribbon.is_some() || c.pigment.is_some()
            || c.contact_wash || c.deposition.is_some() || c.wet_edges.is_some()
        {
            return false;
        }
        // A synchronous tip only modifies coverage at the current pixel.
        // Neither owner needs a second mask or access to the other tiles.
        if let Some(tip) = &self.dual {
            return (224.0..=4096.).contains(&self.size) && tip.independent.is_none()
                && self.sequence.is_none() && !self.has_procedural() && !self.has_head_profile()
                && c.paper_surface.is_none() && c.paper_recipe.is_none();
        }
        // Preserve the existing single-tip and batched round cases.
        if self.sequence.is_none() && *c == crate::Controls::default()
            && (self.tip.is_some() || self.supports_round_packets(ink))
        {
            return true;
        }
        // Do not construct large derived texture planes on two workers.
        // A plain warped/rotated paper is only a per-dab coordinate map.
        (224.0..=2048.).contains(&self.size)
            && !self.has_procedural() && !self.has_head_profile()
            && c.paper_surface.is_none() && c.paper_recipe.is_none()
            && (self.tip.is_some()
                || self.sequence.as_ref().is_some_and(|s| !s.tips.is_empty())
                || (self.texture.is_some() && self.texture_strength > 0.))
    }
}

/// Opt in before the first sample. Never partition pickups, independent masks,
/// implicit contours or other tools which read outside their destination.
/// The caller must use the same base, seed and sample sequence on both halves.
impl Stroke {
    pub fn partition_image(&mut self, edge: u32, odd: bool) -> bool {
        let b = &self.brush;
        if !edge.is_power_of_two() || !(32..=1024).contains(&edge)
            || self.cursor.point.is_some() || self.motion.latest.is_some()
            || self.raster.partition.is_some() || self.tool != Tool::Brush
            || self.raster.scalar || !b.supports_tile_workers(self.color)
            || self.closed.is_some() || self.ribbon.is_some() || self.pull.is_some()
        {
            return false;
        }
        self.raster.partition = Some((edge, odd));
        true
    }
}
