use super::{Desk, tip_index};
use crate::ui::adjust::Param::{self, *};

impl Desk {
    pub(crate) fn retouch_value(&self, code: u16, param: Param) -> f32 {
        if code == 281 { return self.retouch.patch.opacity.unwrap_or(100.); }
        let tip = &self.retouch.tips[tip_index(code)];
        match param {
            Size if tip.current => tip.linked_size.unwrap_or(self.brushes[0].size),
            Size => tip.diameter,
            Power if matches!(code, 277 | 278 | 283 | 344 | 345) => tip.amount,
            Power => tip.opacity,
            Flow => tip.flow,
            Hardness if tip.current => tip.linked_hardness.unwrap_or(self.brushes[0].hardness) * 100.,
            Hardness => tip.hardness,
            Smooth => 0.,
        }
    }

    pub(crate) fn set_retouch_value(&mut self, code: u16, param: Param, value: f32) {
        if code == 281 {
            if param == Power { self.retouch.patch.opacity = Some(value); }
            return;
        }
        let tip = &mut self.retouch.tips[tip_index(code)];
        match param {
            Size if tip.current => tip.linked_size = Some(value),
            Size => tip.diameter = value,
            Power if matches!(code, 277 | 278 | 283 | 344 | 345) => tip.amount = value,
            Power => tip.opacity = value,
            Flow => tip.flow = value,
            Hardness if tip.current => tip.linked_hardness = Some(value * 0.01),
            Hardness => tip.hardness = value,
            Smooth => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clone_using_the_current_tip_keeps_the_original_preset_intact() {
        let mut d = Desk::new(Default::default(), true, None);
        let original = d.brushes[0].clone();
        assert!(d.retouch_command(275));
        d.retouch.tips[0].current = true;
        d.set_clone_value(true, 146.);
        assert_eq!(d.retouch_value(275, Size), 146.);
        assert!(d.adjust_special_tip(306));
        assert!(d.adjust_special_tip(308));
        assert!(d.adjust_special_amount(48, true));
        let painted = d.retouch.tips[0].brush(&d);
        assert_eq!(painted.size, 127.);
        assert_eq!(painted.size, d.clone_value(true));
        assert!((painted.flow - original.flow * 0.48).abs() < 0.0001);
        assert!((painted.hardness - (original.hardness - 0.25).max(0.)).abs() < 0.0001);
        assert_eq!(d.brushes[0], original);
    }
}
