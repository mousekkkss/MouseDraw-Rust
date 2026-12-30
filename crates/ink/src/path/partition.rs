use super::*;

/// Opt in before the first sample. Never partition pickups, a second head,
/// implicit contours or other tools which read outside their destination.
/// The caller must use the same base, seed and sample sequence on both halves.
impl Stroke {
    pub fn partition_image(&mut self, edge: u32, odd: bool) -> bool {
        let b = &self.brush;
        if !edge.is_power_of_two() || !(32..=1024).contains(&edge)
            || self.cursor.point.is_some() || self.motion.latest.is_some()
            || self.raster.partition.is_some() || self.tool != Tool::Brush
            || (b.tip.is_none() && !self.can_batch()) || b.dual.is_some() || b.sequence.is_some()
            || b.uses_liquid() || b.sample_lower || b.needs_length()
            || b.controls != Default::default() || b.paint_mode != Default::default()
            || b.symmetry != crate::Symmetry::None || b.continuous(self.tool)
            || self.closed.is_some() || self.ribbon.is_some() || self.pull.is_some()
        {
            return false;
        }
        self.raster.partition = Some((edge, odd));
        true
    }
}
