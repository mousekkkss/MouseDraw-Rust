//! A pen rail, a number pad and a shortcut must address the same setting.
//! Bind to the document and tool on press. Never redirect an old release to
//! the next tool or to the ink brush that remains selected in the background.
use super::{Desk, Param, Param::*, Tool};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Binding {
    pub(super) kind: Param,
    pub(super) code: u16,
    project: u64,
    brush: Tool,
}

impl Binding {
    #[cfg(test)]
    pub(super) fn ordinary(kind: Param) -> Self {
        Self { kind, code: 259, project: 0, brush: Tool::Brush }
    }

    pub(super) fn current(self, d: &Desk) -> bool {
        self.project == d.projects.current.key && self.code == d.tool_id() && self.brush == d.tool
    }

    fn custom(code: u16) -> bool {
        Desk::retouch_tool(code) || matches!(code, 333 | 335 | 336)
    }

    pub(super) fn special(self) -> bool { Self::custom(self.code) }

    pub(super) fn for_desk(d: &Desk, kind: Param) -> Option<Self> {
        let code = d.tool_id();
        let enabled = match code {
            281 => kind == Power,
            333 => kind == Size,
            335 | 336 => matches!(kind, Size | Power | Hardness),
            275 | 346 => matches!(kind, Size | Power | Flow | Hardness),
            c if Desk::retouch_tool(c) => matches!(kind, Size | Power | Hardness),
            _ => true,
        };
        enabled.then_some(Self { kind, code, project: d.projects.current.key, brush: d.tool })
    }

    pub(super) fn bounds(self) -> (f32, f32) {
        match self.kind {
            Size => (1., 1200.),
            Flow if !self.special() => (0.1, 100.),
            Flow => (1., 100.),
            Power if matches!(self.code, 275 | 279..=281 | 346) => (1., 100.),
            _ => (0., 100.),
        }
    }

    pub(super) fn title(self, d: &Desk) -> &str {
        match self.code {
            281 => "修补",
            333 => "快速选择",
            335 => "选择笔",
            336 => "擦除选区",
            code => mousedraw_filters::retouch::Kind::command(code)
                .map_or(d.catalogue.title[crate::desk::slot(d.tool)].as_str(), |kind| kind.label()),
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self.kind {
            Size => "笔尖大小",
            Power => match self.code {
                276 => "涂抹强度",
                277 | 278 => "曝光度",
                279 | 280 => "修复不透明度",
                281 => "修补不透明度",
                283 | 344 | 345 => "强度",
                335 | 336 => "选区不透明度",
                _ => "不透明度",
            },
            Flow => "流量",
            Hardness => "硬度",
            Smooth => "防抖",
        }
    }
    pub(super) fn unit(self) -> &'static str { if self.kind == Size { "px" } else { "%" } }

    pub(super) fn ratio(self, value: f32, rail: bool) -> f32 {
        let (a, b) = self.bounds();
        let u = ((value - a) / (b - a)).clamp(0., 1.);
        if self.kind != Size { u } else if rail { u.powf(1. / 2.6) } else { u.cbrt() }
    }
    pub(super) fn value(self, fraction: f32, rail: bool) -> f32 {
        let (a, b) = self.bounds();
        let v = fraction.clamp(0., 1.);
        a + (b - a) * if self.kind != Size { v } else if rail { v.powf(2.6) } else { v * v * v }
    }

    pub(super) fn get(self, d: &Desk) -> f32 {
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
            if Desk::retouch_tool(self.code) {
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
        if !Binding::custom(self.tool_id()) { return false; }
        let kind = if code <= 307 { Size } else { Hardness };
        if let Some(binding) = Binding::for_desk(self, kind) {
            let v = binding.get(self);
            let next = match code {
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
        if !Binding::custom(self.tool_id()) { return false; }
        if let Some(binding) = Binding::for_desk(self, Size) {
            let value = binding.get(self) * (delta * 0.004).exp();
            binding.set(self, value);
        }
        true
    }

    pub(crate) fn adjust_special_amount(&mut self, amount: u8, shift: bool) -> bool {
        if !Binding::custom(self.tool_id()) { return false; }
        let kind = if shift && matches!(self.tool_id(), 275 | 346) { Flow } else { Power };
        if let Some(binding) = Binding::for_desk(self, kind) {
            binding.set(self, f32::from(amount));
        }
        true
    }
}
