use super::{Blend, Desk, tip_index};
use crate::ui::adjust::Param::{self, *};
use mousedraw_canvas::PaintMode;
use mousedraw_filters::retouch::repair::Method;

impl Desk {
    pub(crate) fn retouch_blend_command(&mut self, command: u16, requested: Option<PaintMode>) -> bool {
        let code = self.tool_id();
        let stamp = matches!(code, 275 | 346);
        if !stamp && !matches!(code, 279..=281) { return false; }
        let repair = &mut self.retouch.healing.settings;
        if code == 279 && repair.method == Method::Eye {
            self.message = "红眼校正请使用不透明度和加深量".into();
            return true;
        }
        let next = match requested {
            Some(PaintMode::Color(mode)) => Some(mode),
            Some(PaintMode::Clear | PaintMode::Behind) => {
                self.message = "当前工具不支持此混合模式".into();
                return true;
            }
            None if stamp => {
                let modes = Blend::ALL;
                let i = modes.iter().position(|&b| b == self.retouch.blend).unwrap_or(0);
                let step = if command == 326 { 1 } else { modes.len() - 1 };
                Some(modes[(i + step) % modes.len()])
            }
            None => {
                // Replacement is a repair option, not a pixel blend mode.
                // Keep it in the original short cycle while direct shortcuts
                // and the detailed menu still accept every supported blend.
                let modes = [Some(Blend::Normal), None, Some(Blend::Multiply), Some(Blend::Screen),
                    Some(Blend::Darken), Some(Blend::Lighten), Some(Blend::Color), Some(Blend::Luminosity)];
                let current = (!repair.replace).then_some(repair.blend);
                let i = modes.iter().position(|v| *v == current);
                let step = if command == 326 { 1 } else { modes.len() - 1 };
                modes[i.map_or(0, |i| (i + step) % modes.len())]
            }
        };
        if stamp {
            if let Some(mode) = next { self.retouch.blend = mode; }
        } else {
            repair.replace = next.is_none();
            if let Some(mode) = next { repair.blend = mode; }
        }
        self.message = next.map_or("替换", |mode| mode.name()).into();
        true
    }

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
    fn blend_shortcuts_never_replace_the_tool_or_touch_the_underlying_layer() {
        let mut d = Desk::new(Default::default(), false, None);
        let brush = d.brush().clone();
        let layer = d.editor.doc().active_layer().blend;
        for tool in [275, 346, 279, 280, 281] {
            assert!(d.run_command(tool));
            assert!(d.run_command(441));
            assert!(d.run_command(326));
            if matches!(tool, 279..=281) {
                assert!(d.retouch.healing.settings.replace);
                assert!(d.run_command(327));
                assert!(!d.retouch.healing.settings.replace);
            }
            assert!(d.run_command(442));
            if matches!(tool, 275 | 346) {
                assert_eq!(d.retouch.blend, Blend::Multiply);
            } else {
                assert_eq!(d.retouch.healing.settings.blend, Blend::Multiply);
                assert!(d.run_command(326));
                assert_eq!(d.retouch.healing.settings.blend, Blend::Screen);
            }
            for unsupported in [468, 469] {
                assert!(d.run_command(unsupported));
                assert_eq!(d.tool_id(), tool);
            }
            assert_eq!(d.editor.doc().active_layer().blend, layer);
            assert_eq!(d.brush(), &brush);
            assert!(!d.editor.can_undo());
        }
    }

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
