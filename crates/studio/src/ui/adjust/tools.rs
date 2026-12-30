//! A pen rail, a number pad and a shortcut must address the same setting.
//! Bind to the document and tool on press. Never redirect an old release to
//! the next tool or to the ink brush that remains selected in the background.
use super::{Desk, Param, Param::*, Tool, to_word};
use crate::shell::Mode;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Binding {
    pub(super) kind: Param,
    pub(super) code: u16,
    project: u64,
    brush: Tool,
    layout: Mode,
    pub(super) shape: bool,
    shape_max: f32,
    pub(super) gradient_layer: Option<(u64, u64)>,
}

impl Binding {
    #[cfg(test)]
    pub(super) fn ordinary(kind: Param) -> Self {
        Self { kind, code: 259, project: 0, brush: Tool::Brush, layout: Mode::Tablet,
               shape: false, shape_max: 0., gradient_layer: None }
    }

    pub(super) fn current(self, d: &Desk) -> bool {
        self.project == d.projects.current.key && self.code == d.tool_id() && self.brush == d.tool
            && self.layout == d.shell.options.layout
            && (self.code != 270 || self.gradient_layer == d.gradient_rail_target())
            && (self.code != 288 || self.shape == d.paths.shape_parameters(self.code))
    }

    fn custom(d: &Desk) -> bool {
        let code = d.tool_id();
        Desk::retouch_tool(code) || matches!(code, 269 | 270 | 332 | 333 | 335 | 336) || d.paths.shape_parameters(code)
    }

    pub(super) fn special(self) -> bool {
        Desk::retouch_tool(self.code) || matches!(self.code, 269 | 270 | 332 | 333 | 335 | 336) || self.shape
    }

    pub(super) fn numeric(self) -> bool { self.kind == Smooth || self.special() }
    pub(super) fn is_size(self) -> bool { self.kind == Size }

    pub(super) fn whole_step(self) -> bool {
        if self.layout == Mode::Sketch {
            return self.kind == Size && !self.shape;
        }
        match self.kind {
            Size => self.special() && !self.shape,
            Power => matches!(self.code, 269 | 279..=281 | 333 | 335 | 336),
            _ => false,
        }
    }

    pub(super) fn quantize(self, value: f32, fine: bool) -> f32 {
        let (min, max) = self.bounds();
        // Retain tenths for thin outlines even without holding Shift.
        let thin = self.shape && self.kind == Size && value < 20.;
        let n = if thin || (fine && !self.whole_step()) { 10. } else { 1. };
        ((value * n).round() / n).clamp(min, max)
    }

    pub(super) fn rail_text(self, value: f32) -> String {
        if !self.is_size() {
            return format!("{value:.0}%");
        }
        let width = (value * 10.).round() * 0.1;
        if (width - width.round()).abs() > 0.01 {
            format!("{width:.1}")
        } else {
            format!("{width:.0}")
        }
    }

    pub(super) fn for_desk(d: &Desk, kind: Param) -> Option<Self> {
        let code = d.tool_id();
        let shape = d.paths.shape_parameters(code);
        let enabled = match code {
            270 | 281 => kind == Power,
            c if c == 269 || shape => matches!(kind, Size | Power),
            332 => kind == Size,
            333 | 335 | 336 => matches!(kind, Size | Power | Hardness),
            275 | 346 => matches!(kind, Size | Power | Flow | Hardness),
            c if Desk::retouch_tool(c) => matches!(kind, Size | Power | Hardness),
            _ => true,
        };
        let gradient_layer = if code == 270 { d.gradient_rail_target() } else { None };
        let shape_max = if shape { d.paths.shape_rail(true).ceil().clamp(360., 2400.) } else { 0. };
        enabled.then_some(Self { kind, code, project: d.projects.current.key, brush: d.tool,
                                 layout: d.shell.options.layout, shape, shape_max, gradient_layer })
    }

    pub(super) fn bounds(self) -> (f32, f32) {
        match self.kind {
            Size if self.shape => (0.1, 2400.),
            Size if self.code == 332 => (1., 256.),
            Size if matches!(self.code, 333 | 335 | 336) => (1., 800.),
            Size if matches!(self.code, 275 | 277 | 278 | 283 | 344 | 345) => (1., 500.),
            Size => (1., 1200.),
            Flow if !self.special() => (0.1, 100.),
            Flow => (1., 100.),
            Power if matches!(self.code, 275 | 279 | 280 | 346) => (1., 100.),
            _ => (0., 100.),
        }
    }

    pub(super) fn title(self, d: &Desk) -> &str {
        match self.code {
            269 => "填充",
            270 => "渐变",
            281 => "修补",
            332 => "磁性套索",
            333 => "快速选择",
            335 => "选择笔",
            336 => "擦除选区",
            code if self.shape => d.paths.shape_rail_title(code),
            code => mousedraw_filters::retouch::Kind::command(code)
                .map_or(d.catalogue.title[crate::desk::slot(d.tool)].as_str(), |kind| kind.label()),
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self.kind {
            Size if self.shape => "描边宽度",
            Size if self.code == 269 => "补漏笔直径",
            Size if self.code == 332 => "吸附宽度",
            Size => "笔尖大小",
            Power if self.shape => "形状不透明度",
            Power => match self.code {
                269 => "填充不透明度",
                270 => "渐变不透明度",
                276 => "涂抹强度",
                277 | 278 => "曝光度",
                279 | 280 => "修复不透明度",
                281 => "修补不透明度",
                283 | 344 | 345 => "强度",
                333 | 335 | 336 => "选区不透明度",
                _ => "不透明度",
            },
            Flow => "流量",
            Hardness => "硬度",
            Smooth => "防抖",
        }
    }
    pub(super) fn unit(self) -> &'static str { if self.kind == Size { "px" } else { "%" } }

    pub(super) fn dial_range(self) -> (f32, f32) {
        if self.shape && self.kind == Size { (0.1, self.shape_max) } else { self.bounds() }
    }
    pub(super) fn ratio(self, value: f32, rail: bool) -> f32 {
        // A percent track is always linear from zero. A nonzero minimum
        // limits the endpoint without shifting the rest of the scale.
        if self.kind != Size { return (value * 0.01).clamp(0., 1.); }
        let (a, b) = self.dial_range();
        let u = ((value - a) / (b - a)).clamp(0., 1.);
        if rail { u.powf(1. / 2.6) } else { u.cbrt() }
    }
    pub(super) fn value(self, fraction: f32, rail: bool) -> f32 {
        let (a, b) = self.dial_range();
        let v = fraction.clamp(0., 1.);
        if self.kind != Size { return (v * 100.).clamp(a, b); }
        a + (b - a) * if rail { v.powf(2.6) } else { v * v * v }
    }

    pub(super) fn get(self, d: &Desk) -> f32 {
        if let Some(drag) = d.shell.adjust.active
            && !drag.retired && drag.target.kind == self && let Some(value) = drag.preview
        {
            return value;
        }
        if self.shape {
            return d.paths.shape_rail(self.kind == Size);
        }
        if self.code == 332 { return d.selections.magnetic_width(); }
        if self.code == 269 {
            let options = &d.bucket.settings.options;
            return if self.kind == Size { f32::from(options.diameter) }
                   else { f32::from(options.opacity) * 100. / 65535. };
        }
        if self.code == 270 {
            let alpha = if self.gradient_layer.is_some() { d.editor.doc().active_layer().opacity }
                        else { d.gradient.settings.opacity };
            return f32::from(alpha) * 100. / 65535.;
        }
        if Desk::retouch_tool(self.code) {
            return d.retouch_value(self.code, self.kind);
        }
        if matches!(self.code, 333 | 335 | 336) {
            return d.selections.pen_value(self.kind);
        }
        let b = d.brush();
        match self.kind {
            Size => b.size,
            Power if d.tool == Tool::Smudge => b.smudge_strength * 100.,
            Power => b.opacity * 100.,
            Flow => b.flow * 100.,
            Hardness => b.hardness * 100.,
            Smooth => b.stabilization * 100.,
        }
    }
    pub(super) fn set(self, d: &mut Desk, value: f32) {
        if !self.current(d) || !value.is_finite() { return; }
        if self.special() {
            let (lo, hi) = self.bounds();
            let value = value.clamp(lo, hi);
            if self.shape {
                d.paths.set_shape_rail(self.kind == Size, value);
            } else if self.code == 332 {
                d.selections.set_magnetic_width(value);
            } else if self.code == 269 {
                let options = &mut d.bucket.settings.options;
                if self.kind == Size { options.diameter = value.round() as u16; }
                else { options.opacity = to_word(value); }
            } else if self.code == 270 {
                d.set_gradient_rail(to_word(value), self.gradient_layer);
            } else if Desk::retouch_tool(self.code) {
                d.set_retouch_value(self.code, self.kind, value);
            } else {
                d.selections.set_pen_value(self.kind, value);
            }
            return;
        }
        let smudge = d.tool == Tool::Smudge;
        let b = d.brush_mut();
        match self.kind {
            Size => b.size = value,
            Power if smudge => b.smudge_strength = value * 0.01,
            Power => b.opacity = value * 0.01,
            Flow => b.flow = value * 0.01,
            Hardness => b.hardness = value * 0.01,
            Smooth => b.stabilization = value * 0.01,
        }
    }
}

impl Desk {
    /// A tool with no diameter (e.g. patch) still consumes the shortcut;
    /// otherwise a hidden ordinary brush could be modified.
    pub(crate) fn adjust_special_tip(&mut self, code: u16) -> bool {
        if !Binding::custom(self) { return false; }
        let kind = if code <= 307 { Size } else { Hardness };
        if let Some(binding) = Binding::for_desk(self, kind) {
            let v = binding.get(self);
            let next = match code {
                306 if binding.code == 332 => v - 1.,
                307 if binding.code == 332 => v + 1.,
                306 => (v * 0.87).floor(),
                307 => (v * 1.16).ceil(),
                308 => v - 25.,
                309 => v + 25.,
                _ => return false,
            };
            binding.set(self, next);
        }
        true
    }

    pub(crate) fn adjust_special_wheel(&mut self, delta: f32) -> bool {
        if !Binding::custom(self) { return false; }
        if let Some(binding) = Binding::for_desk(self, Size) {
            let value = binding.get(self) * (delta * 0.004).exp();
            binding.set(self, value);
        }
        true
    }

    pub(crate) fn adjust_special_amount(&mut self, amount: u8, shift: bool) -> bool {
        if !Binding::custom(self) { return false; }
        if self.tool_id() == 270 { self.prepare_gradient_shortcut(); }
        let kind = if shift && matches!(self.tool_id(), 275 | 346) { Flow } else { Power };
        if let Some(binding) = Binding::for_desk(self, kind) {
            binding.set(self, f32::from(amount));
        }
        true
    }
}
