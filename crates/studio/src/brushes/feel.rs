//! The brush studio owns a private edit session. Nothing in this file writes
//! a working brush, a calibration profile or a shared name until Apply/Save.
use super::*;

pub(super) const ADVANCED: std::ops::RangeInclusive<usize> = 5..=13;
const HISTORY: usize = 90;
const GROUP_S: f64 = 0.450;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Suspended {
    fields: Brush,
    muted: u16,
    configured: u16,
    #[serde(default)]
    bypass: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    paused_secondary: Option<mousedraw_ink::DualStroke>,
    #[serde(default)]
    pub(super) paused_bundles: [Option<mousedraw_ink::Bristles>;2],
}

#[derive(Clone, PartialEq)]
pub(super) struct Style {
    pub name: String,
    pub brush: Brush,
    pub configured: u16,
    pub muted: u16,
    pub bypass: bool,
    paused_secondary: Option<mousedraw_ink::DualStroke>,
    pub(super) paused_bundles: [Option<mousedraw_ink::Bristles>;2],
}

// The primary pressure, tilt, wetness and smoothing controls remain available
// when advanced dynamics are bypassed. One map drives detection, bypass, and
// restoration so they cannot disagree about which controls a switch owns.
fn transfer(to: &mut Brush, from: &Brush, mask: u16) -> u16 {
    let mut changed = 0;
    macro_rules! channel {
        ($id:literal, $($field:ident $(.$path:ident)*),+ $(,)?) => {
            if $(to.$field$(.$path)* != from.$field$(.$path)*)||+ {
                changed |= 1 << $id;
                if mask & (1 << $id)!=0 {
                    $(to.$field$(.$path)* = from.$field$(.$path)*.clone();)+
                }
            }
        }
    }
    channel!(
        5,
        controls.size,
        controls.roundness,
        controls.spacing,
        controls.angle,
        controls.angle_range,
        controls.force_direction,
        controls.mirror_jitter,
        follow_initial,
        follow_azimuth,
        projection,
        rotation,
        tilt_offset,
        start_angle_jitter,
        size_jitter,
        angle_jitter
    );
    channel!(
        6,
        controls.count,
        controls.scatter,
        scatter,
        scatter_both,
        count,
        dynamics.pressure_scatter,
        dynamics.tilt_scatter,
        dynamics.velocity_scatter
    );
    channel!(7, controls.flow, controls.opacity, controls.deposition, flat_deposit, flow_jitter, dynamics.tilt_flow, dynamics.velocity_flow);
    channel!(
        8,
        controls.background,
        controls.pigment_jitter,
        color_per_tip,
        background_mix,
        temperature,
        purity,
        hue_shift,
        hue_jitter,
        saturation_jitter,
        value_jitter,
        start_hue_jitter,
        start_saturation_jitter,
        start_value_jitter
    );
    channel!(9, dual);
    channel!(
        10,
        grain,
        texture_strength,
        paper,
        controls.paper_motion,
        controls.paper_surface,
        controls.paper_gradation,
        controls.paper_recipe,
        dynamics.texture,
        dynamics.tilt_texture,
        dynamics.velocity_texture,
        dynamics.head_depth,
        dynamics.tilt_head_depth,
        dynamics.velocity_head_depth
    );
    channel!(
        11,
        controls.wet_edges,
        dryout,
        bleed_spread,
        bleed_glaze,
        airbrush_hz,
        spray_flow
    );
    channel!(
        12,
        taper_start,
        taper_end,
        taper_minimum,
        taper_unit,
        taper_flow,
        taper_ease,
        keep_point
    );
    channel!(
        13,
        pressure_low,
        pressure_high,
        pressure_smoothing,
        max_tilt,
        speed_damping,
        speed_limit,
        fixed_pressure,
        fixed_tilt_x,
        fixed_tilt_y,
        fixed_angle,
        fade_steps
    );
    changed
}

impl Style {
    fn from_preset(preset:&Preset, tool:Tool) -> Self {
        let mut style=Self::new(preset.name.clone(),preset.for_tool(tool));
        style.import_pressure(preset);
        style
    }

    fn import_pressure(&mut self,preset:&Preset) {
        if let Some(saved)=&preset.inactive_pressure {
            let b=&mut self.brush;
            if !b.pressure_size && b.dynamics.size.0.is_empty() {
                b.dynamics.size=saved.size.clone();
            }
            if !b.pressure_opacity && b.dynamics.flow.0.is_empty() {
                b.dynamics.flow=saved.flow.clone();
            }
        }
    }
    pub(super) fn new(name: String, mut brush: Brush) -> Self {
        let configured = transfer(&mut brush, &Brush::default(), 0);
        Self {
            name,
            brush,
            configured,
            muted: 0,
            bypass: false,
            paused_secondary: None,
            paused_bundles: [None;2],
        }
    }
    pub(super) fn active(&self, tab: usize) -> bool {
        !self.bypass && (self.configured & !self.muted & (1 << tab)) != 0
    }

    pub(super) fn trial_classic_random(&self, tool: Tool, sixteen: bool) -> bool {
        if self.brush.controls.match_sampler_random {
            self.effective().at_contact(tool, sixteen).classic_random
        } else {
            self.brush.classic_random
        }
    }
    /// Keep unlinked controls alongside the preset, outside the live brush.
    /// Linking the dabs again restores the legacy wire representation.
    pub(super) fn set_independent(&mut self, on: bool) {
        let tip = self.brush.dual.get_or_insert_with(DualTip::default);
        if on == tip.independent.is_some() {
            return;
        }
        if on {
            tip.independent = Some(self.paused_secondary.take().unwrap_or_default());
        } else {
            self.paused_secondary = tip.independent.take();
        }
    }
    pub(super) fn switch(&mut self, tab: usize, on: bool) {
        if !ADVANCED.contains(&tab) {
            return;
        }
        if tab == 9 && on {
            self.brush.dual.get_or_insert_with(DualTip::default);
        }
        self.configured |= 1 << tab;
        if on {
            self.bypass = false;
            self.muted &= !(1 << tab);
        } else {
            self.muted |= 1 << tab;
        }
    }
    pub(super) fn effective(&self) -> Brush {
        let mut out = self.brush.clone();
        let suspended = if self.bypass {
            self.configured
        } else {
            self.muted
        };
        if suspended != 0 {
            transfer(&mut out, &Brush::default(), suspended);
        }
        // Normalization enables imported curves for compatibility. Omit a
        // disabled curve only from this live copy so it stays editable.
        if !out.pressure_size {
            out.dynamics.size.0.clear();
        }
        if !out.pressure_opacity {
            out.dynamics.flow.0.clear();
        }
        out
    }

    fn dormant_pressure(&self) -> bool {
        let b=&self.brush;
        (!b.pressure_size && !b.dynamics.size.0.is_empty())
            || (!b.pressure_opacity && !b.dynamics.flow.0.is_empty())
    }
    fn suspended(&self, temporary:bool) -> Option<Suspended> {
        (self.muted!=0 || self.bypass || self.dormant_pressure() || self.paused_secondary.is_some()
            || self.paused_bundles.iter().any(Option::is_some)).then(|| Suspended {
            fields: if temporary { self.brush.clone() } else { self.brush.style_only() },
            muted: self.muted,
            configured: self.configured,
            bypass: self.bypass,
            paused_secondary: self.paused_secondary.clone(),
            paused_bundles: self.paused_bundles,
        })
    }

    fn restore_pressure(&mut self, saved:&Brush) {
        let b=&mut self.brush;
        if !b.pressure_size && !saved.pressure_size {
            b.dynamics.size=saved.dynamics.size.clone();
        }
        if !b.pressure_opacity && !saved.pressure_opacity {
            b.dynamics.flow=saved.dynamics.flow.clone();
        }
    }
    pub(super) fn update(&mut self, prev: &Brush, tab: usize) {
        let changed = transfer(&mut self.brush, prev, 0);
        if changed != 0 {
            self.bypass = false;
        }
        self.configured |= changed;
        self.muted &= !changed;
        if ADVANCED.contains(&tab) && changed != 0 {
            self.switch(tab, true);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Group {
    Name,
    Pointer(usize, egui::Pos2),
    Single,
}

pub(super) struct Draft {
    pub session: u64,
    pub tool: Tool,
    pub key: String,
    pub original: Style,
    pub value: Style,
    pub saving: bool,
    pub copy_name: Option<String>,
    undo: VecDeque<Style>,
    redo: Vec<Style>,
    last: Option<(Group, f64)>,
}
impl Draft {
    pub(super) fn material_curve<'a>(&self, cat: &'a Catalogue, key: usize) -> Option<&'a Curve> {
        if !(11..=13).contains(&key) { return None; }
        let item = &cat.items.iter().find(|p| p.key == self.key)?.preset;
        let saved = item.inactive_material.as_deref()?;
        let (source, current) = match key {
            11 => (&saved.velocity_size, &self.value.brush.dynamics.velocity_size),
            12 => (&saved.pressure_scatter, &self.value.brush.dynamics.pressure_scatter),
            _ => (&saved.velocity_scatter, &self.value.brush.dynamics.velocity_scatter),
        };
        (!source.0.is_empty() && source != current).then_some(source)
    }

    pub(super) fn load_material_curve(&mut self, cat: &Catalogue, key: usize) {
        if self.saving || !self.valid(self.tool, cat) { return; }
        let Some(source) = self.material_curve(cat, key) else { return; };
        let dst = &mut self.value.brush.dynamics;
        match key {
            11 => dst.velocity_size = source.clone(),
            12 => dst.pressure_scatter = source.clone(),
            13 => dst.velocity_scatter = source.clone(),
            _ => return,
        }
        // Bringing back one scatter curve must not defeat a deliberate
        // bypass or turn on its pressure/velocity sibling.
        if key != 11 { self.value.configured |= 1 << 6; }
    }

    pub(super) fn original_tools(&self, cat: &Catalogue) -> Option<[mousedraw_brushio::OriginalTool; 3]> {
        cat.items.iter().find(|p| p.key == self.key)?.preset.prbr_tools.as_deref().copied()
    }

    pub(super) fn load_tool(&mut self, cat: &Catalogue, index: usize) {
        if self.saving || !self.valid(self.tool, cat) {
            return;
        }
        if let Some(tools) = self.original_tools(cat)
            && let Some(tool) = tools.get(index)
        {
            tool.apply(&mut self.value.brush);
        }
    }

    pub(super) fn record(&mut self, before: Style, group: Group, now: f64) {
        if before == self.value {
            return;
        }
        let merging = group != Group::Single
            && self
                .last
                .is_some_and(|(g, t)| g == group && (0.0..=GROUP_S).contains(&(now - t)));
        if !merging {
            if self.undo.len() >= HISTORY - 1 {
                self.undo.pop_front();
            }
            self.undo.push_back(before);
        }
        self.redo.clear();
        self.last = Some((group, now));
    }
    pub(super) fn can_step(&self, redo: bool) -> bool {
        if redo {
            !self.redo.is_empty()
        } else {
            !self.undo.is_empty()
        }
    }
    pub(super) fn step(&mut self, redo: bool) {
        if self.saving {
            return;
        }
        self.last = None;
        if redo {
            if let Some(next) = self.redo.pop() {
                self.undo
                    .push_back(std::mem::replace(&mut self.value, next));
            }
        } else if let Some(prev) = self.undo.pop_back() {
            self.redo.push(std::mem::replace(&mut self.value, prev));
        }
    }
    pub(super) fn valid(&self, tool: Tool, cat: &Catalogue) -> bool {
        self.tool == tool && cat.choices.active[slot(tool)] == self.key
    }
    /// Preferences only store parameters. Compare shared image planes to
    /// the original library item, even after reopening a temporary brush.
    /// Pixel equality would scan large arrays while the dialog is visible.
    pub(super) fn needs_copy(&self, cat: &Catalogue) -> bool {
        use mousedraw_ink::Texture;
        fn shared(a: Option<&Texture>, b: Option<&Texture>) -> bool {
            a.map(|t| t.coverage().as_ptr()) == b.map(|t| t.coverage().as_ptr())
        }
        let Some(item) = cat.items.iter().find(|p| p.key == self.key) else {
            return false;
        };
        let (a, b) = (&self.value.brush, &item.preset.brush);
        if !shared(a.tip.as_ref(), b.tip.as_ref())
            || !shared(a.texture.as_ref(), b.texture.as_ref())
        {
            return true;
        }
        if let Some(dual) = &a.dual
            && !shared(
                dual.tip.as_ref(),
                b.dual.as_ref().and_then(|d| d.tip.as_ref()),
            )
        {
            return true;
        }
        if let Some(seq) = &a.sequence {
            let Some(source) = &b.sequence else {
                return true;
            };
            return seq.tips.len() != source.tips.len()
                || seq
                    .tips
                    .iter()
                    .zip(&source.tips)
                    .any(|(x, y)| !shared(Some(x), Some(y)));
        }
        false
    }
    pub(super) fn original_preset(&self, cat: &Catalogue) -> Option<Style> {
        let preset = &cat.items.iter().find(|p| p.key == self.key)?.preset;
        Some(Style::from_preset(preset,self.tool))
    }
}
impl Catalogue {
    pub(super) fn begin_draft(&mut self, tool: Tool, brush: &Brush) -> Draft {
        self.session = self.session.wrapping_add(1);
        self.curve_drag = None;
        let i = slot(tool);
        let key = self.choices.active[i].clone();
        let mut value = Style::new(self.title[i].clone(), brush.clone());
        let temporary=self.temporary[i].as_ref()==Some(&key);
        let pending=if temporary { self.temporary_settings[i].as_deref() }
            else { self.choices.suspended[i].get(&key) };
        if let Some(saved) = pending {
            let mut suspended = saved.fields.clone();
            if !temporary && let Some(item) = self.items.iter().find(|it| it.key == key) {
                suspended = suspended.with_resources_from(&item.preset.brush);
            }
            let mask = if saved.bypass {
                saved.configured
            } else {
                saved.muted
            };
            transfer(&mut value.brush, &suspended, mask);
            value.restore_pressure(&suspended);
            value.muted = saved.muted;
            value.bypass = saved.bypass;
            value.paused_secondary = saved.paused_secondary.clone();
            value.paused_bundles = saved.paused_bundles;
            value.configured |= saved.configured;
        } else if !temporary
            && let Some(item)=self.items.iter().find(|item|item.key==key) {
            value.import_pressure(&item.preset);
        }
        Draft {
            session: self.session,
            tool,
            key,
            original: value.clone(),
            value,
            saving: false,
            copy_name: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
            last: None,
        }
    }
    pub(super) fn apply_draft(&mut self, d: &Draft, temporary: bool) -> Option<Brush> {
        let name = d.value.name.trim();
        let i = slot(d.tool);
        if name.is_empty()
            || !d.valid(d.tool, self)
            || !self.items.iter().any(|p| p.key == d.key)
            || !temporary && d.needs_copy(self)
        {
            return None;
        }
        let value = d.value.effective().normalized();
        if temporary {
            // Save any toolbar edits made before opening the dialog. A
            // second temporary application must not promote the first.
            self.remember(d.tool, &d.original.effective());
        }
        self.title[i] = name.to_owned();
        self.name = self.title[i].clone();
        self.temporary[i] = temporary.then(|| d.key.clone());
        self.temporary_settings[i] = if temporary {
            d.value.suspended(true).map(Box::new)
        } else { None };
        if !temporary {
            self.remember(d.tool, &value);
            self.choices.names.insert(d.key.clone(), name.to_owned());
            for j in 0..3 {
                if self.choices.active[j] == d.key && self.temporary[j].is_none() {
                    self.title[j] = name.to_owned();
                }
            }
            let authored=self.items.iter().find(|p|p.key==d.key)
                .is_some_and(|p|p.preset.inactive_pressure.is_some());
            if let Some(saved)=d.value.suspended(false) {
                self.choices.suspended[i].insert(d.key.clone(),saved);
            } else if authored {
                // A cleared curve is an explicit override of the imported
                // preset. Do not restore it again on the next visit.
                self.choices.suspended[i].insert(d.key.clone(),Suspended{
                    fields:value.style_only(),muted:0,configured:d.value.configured,bypass:false,paused_secondary:None,paused_bundles:[None;2]
                });
            } else {
                self.choices.suspended[i].remove(&d.key);
            }
        }
        Some(value)
    }
    pub(super) fn save_copy(&mut self, d: &mut Draft) {
        let Some(name) = d
            .copy_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        if !d.valid(d.tool, self) || d.saving {
            return;
        }
        let mut preset = self.copy_as(name, d.value.effective().normalized(), &d.key, d.tool);
        preset.group = Some("我的笔刷".into());
        let pending = self.pending;
        self.post(Job::Save(d.session, Box::new(preset)));
        d.saving = self.pending > pending;
    }
    // A queued save may finish after Escape, after switching tools or after
    // opening a different brush. Keep the saved item without stealing focus.
    pub(super) fn finish_copy(
        &mut self,
        session: u64,
        result: Result<Vec<Item>>,
    ) -> Option<(Tool, Brush)> {
        let current = self
            .draft
            .as_ref()
            .filter(|d| self.studio && d.saving && d.session == session && d.valid(d.tool, self))
            .map(|d| d.tool);
        let items = match result {
            Ok(v) => v,
            Err(e) => {
                if current.is_some()
                    && let Some(d) = &mut self.draft
                {
                    d.saving = false;
                }
                self.status = e;
                return None;
            }
        };
        let first = items.first()?.key.clone();
        for it in items {
            if !self.items.iter().any(|p| p.key == it.key) {
                self.items.push(it);
            }
        }
        self.status = "已另存本机笔刷副本".into();
        let tool = current?;
        let b = self.choose(&first, tool)?;
        // A library copy stores only the effective brush. Keep disabled
        // pressure curves beside the local copy, never inside an export.
        if let Some(d)=self.draft.as_ref() && d.value.dormant_pressure() {
            let mut style=Style::new(self.title[slot(tool)].clone(),b.clone());
            style.restore_pressure(&d.value.brush);
            if let Some(saved)=style.suspended(false) {
                self.choices.suspended[slot(tool)].insert(first,saved);
            }
        }
        self.status = "已另存本机笔刷副本".into();
        self.studio = false;
        self.draft = None;
        self.preview.close_session();
        self.category = 0;
        self.query.clear();
        Some((tool, b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(cat: &mut Catalogue) -> Draft {
        let tool = Tool::Brush;
        let b = cat.restore(tool).unwrap();
        cat.studio = true;
        cat.begin_draft(tool, &b)
    }

    #[test]
    fn trial_follows_the_selected_tool_without_mutating_a_wet_preset() {
        let mut brush = Brush {
            wetness:0.63, hardness:0.6, hue_jitter:0.5,
            ..Brush::studio_default(Tool::Brush)
        };
        brush.controls.match_sampler_random=true;
        brush.controls.neutral_smudge=true;
        let trial=Style::new("合成湿笔".into(),brush.clone());
        for high in [false,true] {
            assert_eq!(trial.trial_classic_random(Tool::Smudge,high),!high);
            assert!(trial.trial_classic_random(Tool::Brush,high));
            assert_eq!(trial.effective(),brush);
        }
    }

    #[test]
    fn trial_streams_follow_active_sampling_until_the_manual_choice_is_saved() {
        let mut cat = Catalogue::new(Path::new(""));
        let key = cat.choices.active[0].clone();
        let brush = &mut cat.items.iter_mut().find(|p|p.key==key).unwrap().preset.brush;
        brush.flow = 0.5;
        brush.size_jitter = 0.125;
        brush.controls.match_sampler_random = true;
        let mut d = open(&mut cat);
        assert!(d.value.trial_classic_random(d.tool,false));
        assert!(!d.value.trial_classic_random(d.tool,true));
        let before = d.value.clone();
        d.value.brush.set_classic_random(true);
        d.record(before, Group::Single, 1.);
        assert!(d.value.trial_classic_random(d.tool,true));
        d.step(false);
        assert!(!d.value.trial_classic_random(d.tool,true));
        assert!(d.value.brush.controls.match_sampler_random);
        d.step(true);
        cat.apply_draft(&d,false).unwrap();
        cat.choose("base-1", d.tool).unwrap();
        let saved = cat.choose(&key,d.tool).unwrap();
        assert!(!saved.controls.match_sampler_random);
        for high in [false,true] {
            assert!(saved.clone().for_precision(high).classic_random);
        }
    }

    #[test]
    fn original_tool_buttons_are_single_draft_edits_and_keep_the_current_tool() {
        use mousedraw_brushio::OriginalTool;
        let mut cat = Catalogue::new(Path::new(""));
        let key = cat.choices.active[0].clone();
        let tools = [
            OriginalTool { size: 31., opacity: 0.51324, flow: Some(0.001) },
            OriginalTool { size: 96., opacity: 0., flow: None },
            OriginalTool { size: 59., opacity: 0.65, flow: Some(0.23147) },
        ];
        let source = &mut cat.items.iter_mut().find(|p| p.key == key).unwrap().preset;
        source.prbr_tools = Some(Box::new(tools));
        source.brush.set_smudge_flow(0.45);
        let mut live = cat.restore(Tool::Brush).unwrap();
        live.size = 28.25;
        live.opacity = 0.123456;
        live.flow = 0.73;
        cat.remember(Tool::Brush, &live);
        let mut d = open(&mut cat);
        assert_eq!(d.value.brush, live);
        for (i, raw) in tools.iter().enumerate() {
            let before = d.value.clone();
            d.load_tool(&cat, i);
            d.record(before.clone(), Group::Single, 0.01 * i as f64);
            let mut expected = before.brush.clone();
            expected.size = raw.size;
            expected.opacity = raw.opacity;
            expected.flow = raw.flow.unwrap_or(expected.flow);
            assert_eq!(d.value.brush, expected);
            assert_eq!(d.value.effective().smudge_flow(), 0.45);
            assert_eq!(d.tool, Tool::Brush);
            d.step(false);
            assert!(d.value == before);
            d.step(true);
            assert_eq!(d.value.brush, expected);
        }
        assert_eq!(d.undo.len(), 3);
        drop(d);
        assert_eq!(cat.restore(Tool::Brush).unwrap(), live);
        let mut d = open(&mut cat);
        d.load_tool(&cat, 2);
        let saved = cat.apply_draft(&d, false).unwrap();
        assert_eq!((saved.size, saved.opacity, saved.flow), (59., 0.65, 0.23147));
        cat.choose("base-1", d.tool).unwrap();
        assert_eq!(cat.choose(&key, d.tool).unwrap(), saved);
        let copy = cat.copy_as("合成副本", saved.clone(), &key, d.tool);
        let bytes = encode(copy.clone()).unwrap();
        assert!(encode_with_limit(copy, bytes.len() - 1).is_err());
        let loaded = unpack(Path::new(""), "generated.mdbrush", &bytes, false).unwrap().remove(0);
        assert_eq!(loaded.preset.prbr_tools.as_deref(), Some(&tools));
        assert_eq!(loaded.preset.for_tool(d.tool), saved);
    }

    #[test]
    fn dormant_material_curves_are_loaded_individually_and_can_be_restored_after_save() {
        let mut cat = Catalogue::new(Path::new(""));
        let key = cat.choices.active[0].clone();
        let preset = &mut cat.items.iter_mut().find(|p| p.key == key).unwrap().preset;
        preset.brush.pressure_size = false;
        let saved = mousedraw_brushio::InactiveMaterial {
            velocity_size: Curve(vec![[0.,0.25],[1.,0.25]]),
            pressure_scatter: Curve(vec![[0.,0.],[0.5,0.2],[0.5,0.9],[1.,1.]]),
            velocity_scatter: Curve(vec![[0.,1.],[1.,0.5]]),
        };
        preset.inactive_material = Some(Box::new(saved.clone()));
        let mut d = open(&mut cat);
        let prior = d.value.clone();
        d.load_material_curve(&cat,12);
        d.record(prior.clone(), Group::Single, 1.);
        assert_eq!(d.value.effective().dynamics.pressure_scatter, saved.pressure_scatter);
        assert!(d.value.effective().dynamics.velocity_scatter.0.is_empty());
        assert!(d.value.effective().dynamics.velocity_size.0.is_empty());
        assert!(!d.value.brush.pressure_size && !d.value.brush.pressure_opacity);
        d.step(false);
        assert!(d.value == prior);
        d.step(true);
        assert!(d.material_curve(&cat,12).is_none());
        let live = cat.apply_draft(&d,false).unwrap();
        cat.choose("base-1", d.tool).unwrap();
        assert_eq!(cat.choose(&key, d.tool).unwrap(), live);
        let mut d = open(&mut cat);
        assert!(d.material_curve(&cat,11).is_some());
        assert!(d.material_curve(&cat,12).is_none());
        d.value.switch(6,false);
        d.load_material_curve(&cat,13);
        assert!(!d.value.active(6));
        assert!(d.value.effective().dynamics.velocity_scatter.0.is_empty());
        d.value.switch(6,true);
        assert_eq!(d.value.effective().dynamics.velocity_scatter, saved.velocity_scatter);
        let copy = cat.copy_as("合成曲线副本", live, &key, d.tool);
        assert_eq!(copy.inactive_material.as_deref(), Some(&saved));
    }

    #[test]
    fn cancelled_drafts_and_default_preview_leave_the_library_unchanged() {
        let mut cat = Catalogue::new(Path::new(""));
        let mut b = cat.restore(Tool::Brush).unwrap();
        b.size = 129.;
        cat.remember(Tool::Brush, &b);
        let before = cat.choices.clone();
        let mut d = open(&mut cat);
        d.value.brush.pressure_low = 0.3;
        d.value.name = "草稿".into();
        d.value = d.original_preset(&cat).unwrap();
        assert_ne!(d.value.brush.size, b.size);
        drop(d);
        assert!(cat.choices == before);
        assert_eq!(cat.restore(Tool::Brush), Some(b));
    }

    #[test]
    fn drag_edits_coalesce_then_split_after_450_ms_and_branch_after_undo() {
        let mut cat = Catalogue::new(Path::new(""));
        let mut d = open(&mut cat);
        let group = Group::Pointer(0, pos2(20., 35.));
        for (t, size) in [(0., 40.), (0.20, 42.), (0.7, 43.)] {
            let before = d.value.clone();
            d.value.brush.size = size;
            d.record(before, group, t);
        }
        assert_eq!(d.undo.len(), 2);
        d.step(false);
        assert_eq!(d.value.brush.size, 42.);
        d.step(true);
        assert_eq!(d.value.brush.size, 43.);
        d.step(false);
        let before = d.value.clone();
        d.value.brush.size = 35.;
        d.record(before, group, 0.75);
        assert!(!d.can_step(true));
        for k in 0..180 {
            let before = d.value.clone();
            d.value.brush.size = 100. + k as f32;
            d.record(before, Group::Single, 1. + k as f64);
        }
        assert_eq!(d.undo.len(), 89);
    }

    #[test]
    fn temporary_edits_survive_only_until_a_brush_switch_or_restart() {
        let mut cat = Catalogue::new(Path::new(""));
        let mut d = open(&mut cat);
        d.value.brush.size = 112.;
        d.value.name = "临时试用".into();
        let applied = cat.apply_draft(&d, true).unwrap();
        cat.remember(d.tool, &applied);
        assert_eq!(cat.choices.tuning[0][&d.key].size, d.original.brush.size);
        assert!(!cat.choices.names.contains_key(&d.key));
        cat.choose("base-1", d.tool).unwrap();
        let restored = cat.choose(&d.key, d.tool).unwrap();
        assert_eq!(restored, d.original.brush);
        assert_eq!(cat.title[0], d.original.name);
    }

    #[test]
    fn imported_disabled_pressure_survives_switch_but_user_can_clear_it() {
        let mut cat=Catalogue::new(Path::new(""));
        let key=cat.choices.active[0].clone();
        let preset=&mut cat.items.iter_mut().find(|p|p.key==key).unwrap().preset;
        preset.brush.pressure_size=false;
        let shape=Curve(vec![[0.,0.],[0.5,0.23],[1.,1.]]);
        preset.inactive_pressure=Some(mousedraw_brushio::InactivePressure {
            size:shape.clone(),flow:Curve::default()
        });
        let live=cat.restore(Tool::Brush).unwrap();
        cat.remember(Tool::Brush,&live);
        cat.choose("base-1",Tool::Brush).unwrap();
        cat.choose(&key,Tool::Brush).unwrap();
        let mut d=open(&mut cat);
        assert_eq!(d.value.brush.dynamics.size,shape);
        assert_eq!(d.value.effective().normalized(),live);
        d.value.brush.dynamics.size.0.clear();
        cat.apply_draft(&d,false).unwrap();
        let again=open(&mut cat);
        assert!(again.value.brush.dynamics.size.0.is_empty());
        assert_eq!(again.original_preset(&cat).unwrap().brush.dynamics.size,shape);
    }

    #[test]
    fn pressure_switches_retain_local_curves_without_leaking_into_active_brush() {
        let mut cat=Catalogue::new(Path::new(""));
        let mut d=open(&mut cat);
        let size=Curve(vec![[0.,0.1],[0.5,0.3],[1.,1.]]);
        let flow=Curve(vec![[0.,0.2],[0.5,0.8],[1.,1.]]);
        d.value.brush.dynamics.size=size.clone();
        d.value.brush.dynamics.flow=flow.clone();
        d.value.brush.pressure_size=true;
        d.value.brush.pressure_opacity=true;
        let on=d.value.clone();
        d.value.brush.pressure_size=false;
        d.value.brush.pressure_opacity=false;
        d.record(on.clone(),Group::Single,1.);
        d.step(false);
        assert!(d.value==on);
        d.step(true);
        let applied=cat.apply_draft(&d,false).unwrap();
        assert!(!applied.pressure_size && !applied.pressure_opacity);
        assert!(applied.dynamics.size.0.is_empty() && applied.dynamics.flow.0.is_empty());
        assert_eq!(applied,d.value.effective().normalized());
        assert_eq!(applied.size_response(0.2),1.);
        let state=serde_json::to_vec(&cat.choices).unwrap();
        cat.choices=serde_json::from_slice(&state).unwrap();
        cat.choose("base-1",d.tool).unwrap();
        assert_eq!(cat.choose(&d.key,d.tool),Some(applied.clone()));
        let mut cancelled=open(&mut cat);
        cancelled.value.brush.pressure_size=true;
        cancelled.value.brush.dynamics.size.0.clear();
        drop(cancelled);
        let mut reopened=open(&mut cat);
        assert_eq!(reopened.value.effective().normalized(),applied);
        assert_eq!(reopened.value.brush.dynamics.size,size);
        assert_eq!(reopened.value.brush.dynamics.flow,flow);
        reopened.value.brush.pressure_size=true;
        reopened.value.brush.pressure_opacity=true;
        let active=cat.apply_draft(&reopened,false).unwrap();
        assert_eq!(active,on.effective().normalized());
        assert_eq!(cat.restore(d.tool),Some(active));
        assert!(!cat.choices.suspended[0].contains_key(&d.key));
    }

    #[test]
    fn temporary_disabled_pressure_is_restored_only_for_the_current_trial() {
        let mut cat=Catalogue::new(Path::new(""));
        let mut d=open(&mut cat);
        d.value.brush.pressure_size=false;
        d.value.brush.dynamics.size=Curve(vec![[0.,0.],[0.75,0.3],[1.,0.9]]);
        let trial=cat.apply_draft(&d,true).unwrap();
        let mut reopened=cat.begin_draft(d.tool,&trial);
        assert_eq!(reopened.value.effective().normalized(),trial);
        reopened.value.brush.pressure_size=true;
        assert_eq!(reopened.value.effective().dynamics.size,d.value.brush.dynamics.size);
        cat.choose("base-1",d.tool).unwrap();
        let restored=cat.choose(&d.key,d.tool).unwrap();
        assert_eq!(cat.begin_draft(d.tool,&restored).value.brush,d.original.brush);
        assert!(cat.temporary_settings[0].is_none());
    }

    #[test]
    fn save_keeps_disabled_stylus_controls_and_other_slots_independent() {
        let mut cat = Catalogue::new(Path::new(""));
        let mut d = open(&mut cat);
        let eraser = cat.choose(&d.key, Tool::Eraser).unwrap();
        d.value.brush.pressure_low = 0.35;
        d.value.brush.pressure_smoothing = 0.72;
        d.value.brush.size = 64.;
        d.value.switch(13, false);
        let applied = cat.apply_draft(&d, false).unwrap();
        assert_eq!(applied.pressure_low, 0.);
        assert_eq!(applied.size, 64.);
        assert_eq!(cat.restore(Tool::Eraser), Some(eraser));
        let state = serde_json::to_vec(&cat.choices).unwrap();
        cat.choices = serde_json::from_slice(&state).unwrap();
        let mut reopened = open(&mut cat);
        assert_eq!(reopened.value.effective().pressure_smoothing, 0.);
        reopened.value.switch(13, true);
        assert_eq!(reopened.value.effective().pressure_smoothing, 0.72);
        assert_eq!(reopened.value.effective().pressure_low, 0.35);
    }

    #[test]
    fn recipe_edits_reopen_without_replacing_the_stored_texture() {
        use mousedraw_ink::{PaperKind,PaperRecipe,PaperBlend};
        let mut cat = Catalogue::new(Path::new(""));
        let mut d = open(&mut cat);
        let recipe = Some(PaperRecipe {
            source:Some(PaperKind::Fibre), mode:PaperBlend::Burn, brightness: 0.13,
            profile:Curve(vec![[0.,0.17],[0.5,0.65],[1.,1.]]), per_tip: true,
            depth: vec![mousedraw_ink::Driver { source: mousedraw_ink::InputSource::Fade,
                minimum: 0.32, ..Default::default() }],
            ..Default::default()
        });
        let old = d.value.clone();
        d.value.switch(10,true);
        d.value.brush.controls.paper_recipe = recipe.clone();
        d.value.brush.texture_strength = 0.65;
        d.record(old.clone(),Group::Single,1.);
        d.step(false);
        assert!(d.value == old);
        d.step(true);
        assert_eq!(d.value.effective().controls.paper_recipe,recipe);
        d.value.switch(10,false);
        let brush = cat.apply_draft(&d,false).unwrap();
        assert!(brush.controls.paper_recipe.is_none());
        cat.choices = serde_json::from_slice(&serde_json::to_vec(&cat.choices).unwrap()).unwrap();
        let mut restored = open(&mut cat);
        restored.value.switch(10,true);
        let b = restored.value.effective();
        assert_eq!(b.controls.paper_recipe,recipe);
        assert!(b.tip_grain());
        assert_eq!(b.texture,old.brush.texture);
    }

    #[test]
    fn deposition_draft_undo_redo_and_reopen_keep_bleeding_independent() {
        let mut cat = Catalogue::new(Path::new(""));
        let mut draft = open(&mut cat);
        let before = draft.value.clone();
        let controls = Some(mousedraw_ink::Deposition { adhesion: 0.2, glaze: 0.75 });
        let rim = Some(mousedraw_ink::WetEdges { strength: 0.73, width: 0.32 });
        draft.value.switch(7,true);
        draft.value.switch(11,true);
        draft.value.brush.controls.deposition = controls;
        draft.value.brush.controls.wet_edges = rim;
        draft.value.brush.bleed_glaze = 0.31;
        draft.record(before.clone(), Group::Single, 1.);
        draft.step(false);
        assert!(draft.value == before);
        draft.step(true);
        assert_eq!(draft.value.effective().controls.deposition, controls);
        assert_eq!(draft.value.effective().controls.wet_edges, rim);
        draft.value.switch(11,false);
        let applied = cat.apply_draft(&draft,false).unwrap();
        assert_eq!(applied.controls.deposition, controls);
        assert_eq!(applied.bleed_glaze, 0.);
        assert_eq!(applied.controls.wet_edges, None);
        cat.choices = serde_json::from_slice(&serde_json::to_vec(&cat.choices).unwrap()).unwrap();
        let mut reopened = open(&mut cat);
        assert_eq!(reopened.value.effective().controls.deposition, controls);
        reopened.value.switch(11,true);
        assert_eq!(reopened.value.effective().bleed_glaze, 0.31);
        assert_eq!(reopened.value.effective().controls.wet_edges, rim);
    }

    #[test]
    fn suspended_transfer_survives_reopen_without_disabling_basic_pressure_or_shape() {
        use mousedraw_ink::{Driver, InputSource};
        let mut cat = Catalogue::new(Path::new(""));
        let mut d = open(&mut cat);
        let signal = |source| Driver {
            source,
            minimum: 0.125,
            invert: true,
            curve: Curve(vec![[0., 0.], [0.5, 0.25], [1., 1.]]),
            ..Driver::default()
        };
        let b = &mut d.value.brush;
        b.pressure_opacity = true;
        b.controls.flow = vec![Driver::default(), signal(InputSource::Speed)];
        b.controls.opacity = vec![signal(InputSource::Pressure), signal(InputSource::Progress)];
        b.controls.deposition = Some(mousedraw_ink::Deposition { adhesion: 0.42, glaze: 0.79 });
        b.controls.size = vec![signal(InputSource::Tilt)];
        let fields = b.controls.clone();
        d.value.switch(5, true);
        d.value.switch(7, false);
        let applied = cat.apply_draft(&d, false).unwrap();
        assert_eq!(applied.controls.size, fields.size);
        assert!(applied.pressure_opacity);
        assert!(applied.controls.flow.is_empty() && applied.controls.opacity.is_empty());
        assert!(applied.controls.deposition.is_none());
        let store = serde_json::to_vec(&cat.choices).unwrap();
        cat.choices = serde_json::from_slice(&store).unwrap();
        let mut reopened = open(&mut cat);
        assert_eq!(reopened.value.effective().normalized(), applied);
        reopened.value.switch(7, true);
        assert_eq!(reopened.value.effective().normalized().controls, fields);
        reopened.value.switch(5, false);
        let effective = reopened.value.effective().normalized();
        assert!(effective.controls.size.is_empty());
        assert_eq!(effective.controls.flow, fields.flow);
        assert_eq!(effective.controls.opacity, fields.opacity);
        assert_eq!(effective.controls.deposition, fields.deposition);
    }

    #[test]
    fn secondary_controls_survive_linking_muting_undo_and_reopening() {
        use mousedraw_ink::{Driver, InputSource};
        let mut cat = Catalogue::new(Path::new(""));
        let mut draft = open(&mut cat);
        draft.value.switch(9, true);
        draft.value.set_independent(true);
        let tip = draft.value.brush.dual.as_mut().unwrap();
        tip.scale = 0.8;
        let motion = tip.independent.as_mut().unwrap();
        motion.count = 7;
        motion.spacing = 0.68;
        motion.diameter.push(Driver { source:InputSource::Tilt, minimum:0.4, ..Driver::default() });
        let active = draft.value.effective().normalized();
        assert!(active.independent_dual());
        let prev = draft.value.clone();
        draft.value.set_independent(false);
        draft.record(prev, Group::Single, 1.);
        assert!(!draft.value.effective().independent_dual());
        draft.step(false);
        assert_eq!(draft.value.effective().normalized(), active);
        draft.step(true);
        let linked = cat.apply_draft(&draft, false).unwrap();
        assert!(linked.dual.as_ref().unwrap().independent.is_none());
        let data = serde_json::to_vec(&cat.choices).unwrap();
        cat.choices = serde_json::from_slice(&data).unwrap();
        let mut reopened = open(&mut cat);
        assert_eq!(reopened.value.effective().normalized(), linked);
        reopened.value.set_independent(true);
        assert_eq!(reopened.value.effective().normalized(), active);
        reopened.value.switch(9, false);
        let muted = cat.apply_draft(&reopened, false).unwrap();
        assert!(muted.dual.is_none());
        let mut next = open(&mut cat);
        next.value.switch(9, true);
        assert_eq!(next.value.effective().normalized(), active);
    }

    #[test]
    fn pigment_strength_and_suggestion_survive_undo_bypass_and_reopening() {
        use mousedraw_ink::{blend::Blend,PaintMode,Pigment};
        let mut cat = Catalogue::new(Path::new(""));
        let mut d = open(&mut cat);
        let before = d.value.clone();
        let p = Pigment {mode:Blend::Multiply,strength:0.34,suggestion:Some(Blend::ColorBurn)};
        d.value.brush.controls.pigment = Some(p);
        d.record(before,Group::Single,0.5);
        d.step(false);
        assert!(d.value.brush.controls.pigment.is_none());
        d.step(true);
        d.value.bypass = true;
        let live = cat.apply_draft(&d,false).unwrap();
        assert_eq!(live.ink_mode(),PaintMode::Color(Blend::Multiply));
        assert_eq!(live.pigment_strength(),p.strength);
        let data = serde_json::to_vec(&cat.choices).unwrap();
        cat.choices = serde_json::from_slice(&data).unwrap();
        let mut reopened = open(&mut cat);
        reopened.value.brush.paint_mode = PaintMode::Clear;
        assert_eq!(reopened.value.effective().ink_mode(),PaintMode::Clear);
        reopened.value.brush.paint_mode = PaintMode::default();
        assert_eq!(reopened.value.effective().controls.pigment,Some(p));
    }

    #[test]
    fn primary_contact_wash_survives_pausing_advanced_colour_and_reopening() {
        let mut cat = Catalogue::new(Path::new(""));
        let mut d = open(&mut cat);
        d.value.brush.wetness = 0.63;
        d.value.brush.color_pickup = 0.;
        d.value.brush.dilution = 0.;
        d.value.brush.wet_alpha = false;
        d.value.brush.controls.contact_wash = true;
        d.value.brush.hue_jitter = 0.31;
        d.value.switch(8, false);
        let live = cat.apply_draft(&d,false).unwrap();
        assert!(live.contact_wash());
        assert_eq!(live.hue_jitter,0.);
        let data = serde_json::to_vec(&cat.choices).unwrap();
        cat.choices = serde_json::from_slice(&data).unwrap();
        let mut restored = open(&mut cat);
        assert!(restored.value.effective().contact_wash());
        restored.value.switch(8,true);
        assert_eq!(restored.value.effective().hue_jitter,0.31);
        assert!(restored.value.effective().contact_wash());
    }

    #[test]
    fn independent_mirror_and_colour_rolls_follow_their_section_switches() {
        let mut cat = Catalogue::new(Path::new(""));
        let mut d = open(&mut cat);
        let old = d.value.clone();
        d.value.brush.controls.mirror_jitter = [true,false];
        d.value.brush.controls.pigment_jitter = [0.17,0.42];
        d.value.switch(5,true);
        d.value.switch(8,true);
        let live = d.value.effective().normalized();
        d.record(old,Group::Single, 0.5);
        d.step(false);
        assert_eq!(d.value.effective().controls.pigment_jitter, [0.;2]);
        d.step(true);
        assert_eq!(d.value.effective().normalized(),live);
        d.value.switch(5,false);
        assert_eq!(d.value.effective().controls.mirror_jitter,[false;2]);
        assert_eq!(d.value.effective().controls.pigment_jitter,[0.17,0.42]);
        d.value.switch(8,false);
        let muted = cat.apply_draft(&d,false).unwrap();
        assert_eq!(muted.controls.pigment_jitter,[0.;2]);
        assert_eq!(muted.controls.mirror_jitter,[false;2]);
        let data = serde_json::to_vec(&cat.choices).unwrap();
        cat.choices = serde_json::from_slice(&data).unwrap();
        let mut restored = open(&mut cat);
        restored.value.switch(8,true);
        assert_eq!(restored.value.effective().controls.mirror_jitter,[false;2]);
        restored.value.switch(5,true);
        assert_eq!(restored.value.effective().normalized(),live);
        restored.value.bypass = true;
        assert_eq!(restored.value.effective().controls.mirror_jitter,[false;2]);
        assert_eq!(restored.value.effective().controls.pigment_jitter,[0.;2]);
    }

    #[test]
    fn global_bypass_remembers_individually_muted_channels_after_reopen() {
        let mut cat = Catalogue::new(Path::new(""));
        let mut d = open(&mut cat);
        d.value.brush.scatter = 0.5;
        d.value.brush.background_mix = 0.7;
        d.value.switch(6, false);
        d.value.switch(8, true);
        d.value.bypass = true;
        let applied = cat.apply_draft(&d, false).unwrap();
        assert_eq!(applied.scatter, 0.);
        assert_eq!(applied.background_mix, 0.);
        let mut reopened = open(&mut cat);
        assert!(reopened.value.bypass);
        reopened.value.bypass = false;
        assert_eq!(reopened.value.effective().scatter, 0.);
        assert_eq!(reopened.value.effective().background_mix, 0.7);
        reopened.value.switch(6, true);
        assert_eq!(reopened.value.effective().scatter, 0.5);
    }

    #[test]
    fn reopening_a_temporary_image_cannot_discard_it_in_parameter_only_preferences() {
        let mut cat = Catalogue::new(Path::new(""));
        let mut d = open(&mut cat);
        assert!(!d.needs_copy(&cat));
        d.value.brush.tip = mousedraw_ink::Texture::new(2, 2, vec![1, 6000, 49000, 65535]);
        let current = cat.apply_draft(&d, true).unwrap();
        let reopened = cat.begin_draft(d.tool, &current);
        assert!(reopened.needs_copy(&cat));
        assert!(cat.apply_draft(&reopened, false).is_none());
        assert!(cat.choices.tuning[0][&d.key].tip.is_none());
        assert_eq!(reopened.value.brush.tip, current.tip);
    }

    #[test]
    fn stale_copy_completion_does_not_switch_the_working_brush() {
        let mut cat = Catalogue::new(Path::new(""));
        let mut d = open(&mut cat);
        d.saving = true;
        let token = d.session;
        cat.draft = Some(d);
        cat.choose("base-2", Tool::Brush).unwrap();
        let item = Item {
            key: "local-copy".into(),
            preset: raw_preset("测试", Brush::default()),
            original: None,
        };
        assert!(cat.finish_copy(token, Ok(vec![item])).is_none());
        assert_eq!(cat.choices.active[0], "base-2");
        assert!(cat.items.iter().any(|i| i.key == "local-copy"));
    }
}
