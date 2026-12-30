use crate::color::unit;
use crate::controls::Sensors;
use crate::{Brush, Color, Dab, InkPoint, InputSource, fraction};
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;

/// Input and output are normalized, with increasing y meaning a stronger
/// response. File importers invert screen-space y before creating this curve.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Curve(pub Vec<[f32; 2]>);

impl Curve {
    pub(crate) fn normalize(&mut self) {
        self.0.retain(|p| p[0].is_finite() && p[1].is_finite());
        self.0.truncate(128);
        for p in &mut self.0 {
            p[0] = fraction(p[0]);
            p[1] = fraction(p[1]);
        }
        // An authored monotone sequence can contain a vertical edge.
        // At the threshold use its first ordinate, just above it use the
        // last one. Reordering malformed native data is different: keep
        // its previous last-writer rule where the order was ambiguous.
        if self.0.windows(2).any(|w| w[1][0] < w[0][0]) {
            self.0.sort_by(|a, b| a[0].total_cmp(&b[0]));
            self.0.dedup_by(|later, earlier| {
                if later[0] == earlier[0] {
                    earlier[1] = later[1];
                    true
                } else {
                    false
                }
            });
        }
        if self.0.len() < 2 {
            self.0.clear();
        }
    }

    /// Cubic Hermite response. Harmonic slopes avoid overshooting a local
    /// maximum, even for short segments next to long flat sections.
    pub fn sample(&self, input: f32) -> f32 {
        let x = fraction(input);
        let points = &self.0;
        if points.len() < 2 {
            return x;
        }
        let right = points.partition_point(|p| p[0] < x);
        if right == 0 {
            return fraction(points[0][1]);
        }
        if right == points.len() {
            return fraction(points[right - 1][1]);
        }
        let left = right - 1;
        let span = (points[right][0] as f64 - points[left][0] as f64).max(1e-5);
        let t = ((x as f64 - points[left][0] as f64) / span).clamp(0., 1.);
        let y0 = points[left][1] as f64;
        let y1 = points[right][1] as f64;
        let slope = |i: usize| {
            let a = points[i];
            let b = points[i + 1];
            (b[1] as f64 - a[1] as f64) / (b[0] as f64 - a[0] as f64).max(1e-5)
        };
        let tangent = |i: usize| {
            if i == 0 || i + 1 == points.len() {
                return y1 - y0;
            }
            let (a, b) = (slope(i - 1), slope(i));
            if a * b <= 0.0 {
                0.0
            } else {
                span * 2.0 * a * b / (a + b)
            }
        };
        let s = 1.0 - t;
        let result = s * s * ((1.0 + 2.0 * t) * y0 + t * tangent(left))
            + t * t * ((1.0 + 2.0 * s) * y1 - s * tangent(right));
        fraction(result as f32)
    }

    fn factor(&self, value: f32) -> f32 {
        if self.0.is_empty() {
            1.0
        } else {
            self.sample(value)
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dynamics {
    pub size: Curve,
    pub flow: Curve,
    pub tilt_size: Curve,
    pub tilt_flow: Curve,
    pub tilt_scatter: Curve,
    pub velocity_flow: Curve,
    pub texture: Curve,
    pub velocity_texture: Curve,
    pub tilt_texture: Curve,
    pub stroke_size: Curve,
    pub stroke_flow: Curve,
    pub velocity_size: Curve,
    pub pressure_scatter: Curve,
    pub velocity_scatter: Curve,
    pub dilution: Curve,
    pub tilt_dilution: Curve,
    pub velocity_dilution: Curve,
    pub head_depth: Curve,
    pub tilt_head_depth: Curve,
    pub velocity_head_depth: Curve,
}

impl Dynamics {
    pub(crate) fn normalize(&mut self) {
        for curve in [
            &mut self.size,
            &mut self.flow,
            &mut self.tilt_size,
            &mut self.tilt_flow,
            &mut self.tilt_scatter,
            &mut self.velocity_flow,
            &mut self.texture,
            &mut self.velocity_texture,
            &mut self.tilt_texture,
            &mut self.stroke_size,
            &mut self.stroke_flow,
            &mut self.velocity_size,
            &mut self.pressure_scatter,
            &mut self.velocity_scatter,
            &mut self.dilution,
            &mut self.tilt_dilution,
            &mut self.velocity_dilution,
            &mut self.head_depth,
            &mut self.tilt_head_depth,
            &mut self.velocity_head_depth,
        ] {
            curve.normalize();
        }
    }

    pub(crate) fn needs_length(&self) -> bool {
        !self.stroke_size.0.is_empty() || !self.stroke_flow.0.is_empty()
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Signals {
    pub point: InkPoint,
    pub continuous: bool,
    pub distance: f64,
    pub total: Option<f64>,
    pub speed: f32,
    pub direction: f32,
    pub initial: Option<f32>,
    pub spray: bool,
}

/// Derived values for one impression. No bitmap or brush is cloned per dab.
#[derive(Clone, Copy)]
pub(crate) struct Mark {
    pub dab: Dab,
    pub seed: u64,
    /// The primary paper generator is a nonzero xorshift state. A secondary
    /// mark is a mask only and owns no paper sample. Together with direction
    /// this occupies the former role flag and its padding on 64-bit targets.
    pub paper_cursor: Option<std::num::NonZeroU32>,
    pub direction: f32,
}

impl Mark {
    pub(crate) fn fixed(dab: Dab, seed: u64) -> Self {
        Self { dab, seed, paper_cursor: Some(std::num::NonZeroU32::MIN), direction: 0. }
    }

    #[inline]
    pub(crate) fn secondary(self) -> bool {
        self.paper_cursor.is_none()
    }
}

/// The archived brushes use the 13/17/5 xorshift32 recurrence. Preserve its
/// unsigned 32-bit wrap and one saved state per dynamic channel group.
#[derive(Clone, Copy)]
pub(crate) struct Sequence(pub(crate) u32);

impl Sequence {
    #[inline]
    pub(crate) fn unit64(&mut self) -> f64 {
        let mut v = self.0;
        v ^= v.wrapping_shl(13);
        v ^= v.wrapping_shr(17);
        self.0 = v ^ v.wrapping_shl(5);
        f64::from(self.0) / 4294967296.0
    }
    #[inline]
    fn next(&mut self) -> f32 {
        self.unit64() as f32
    }
    fn jitter(&mut self, extent: f32) -> f32 {
        if extent == 0.0 {
            0.0
        } else {
            (self.next() * 2.0 - 1.0) * extent
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Streams {
    step: u32,
    secondary_step: u32,
    dual: Sequence,
    start: [f32; 4],
    stroke_color: Option<Color>,
    picker: crate::sequence::Picker,
    shape: Sequence,
    scatter: Sequence,
    color: Sequence,
    flow: Sequence,
    material: Sequence,
    classic: Sequence,
}

impl Streams {
    pub(crate) fn new(seed: u64) -> Self {
        let key = seed as u32;
        let stream = |mask: u32| {
            let n = key ^ mask;
            Sequence(if n == 0 { 114067 } else { n })
        };
        Self {
            step: 0,
            secondary_step: 0,
            dual: stream(0x2ef4_7973_u32.wrapping_neg()),
            start: [0.; 4],
            stroke_color: None,
            picker: crate::sequence::Picker::default(),
            shape: stream(0x5ac2_991d),
            scatter: stream(0x7de6_0ba9_u32.wrapping_neg()),
            color: stream(0x5443_8b03_u32.wrapping_neg()),
            flow: stream(0x65cd_87cd),
            material: stream(0x17e3_2aef),
            classic: Sequence(if key == 0 { 12345 } else { key }),
        }
    }
}

impl Default for Streams {
    fn default() -> Self {
        Self::new(0)
    }
}

fn jitter_color(source: Color, hue: f32, saturation: f32, light: f32) -> Color {
    let [r, g, b, _] = source.map(|v| v as f32 / 65535.0);
    let value = r.max(g).max(b);
    let range = value - r.min(g).min(b);
    let sector = if range == 0.0 {
        0.0
    } else if r == value {
        (g - b) / range
    } else if g == value {
        (b - r) / range + 2.0
    } else {
        (r - g) / range + 4.0
    };
    let h = (sector + 6.0 * hue / TAU).rem_euclid(6.0);
    let s = fraction(range / value.max(1e-8) + saturation);
    let v = fraction(value + light);
    let rgb = |k: f32| {
        let t = (k + h).rem_euclid(6.0);
        unit(v * (1.0 - s * (2.0 - (t - 3.0).abs()).clamp(0.0, 1.0)))
    };
    [rgb(0.0), rgb(4.0), rgb(2.0), source[3]]
}

impl Brush {
    /// A desktop colour driver can advance the separate colour stream even
    /// when its mix multiplier is zero. This only matters when a later
    /// contact-colour draw observes that stream. Keep classic ink unchanged.
    pub(crate) fn rolls_unmixed_background(&self) -> bool {
        !self.controls.background.is_empty()
            && !self.classic_random
            && self.background_mix == 0.
            && self.temperature == 0.
            && (self.hue_jitter != 0. || self.saturation_jitter != 0.
                || self.value_jitter != 0. || self.controls.pigment_jitter != [0.; 2])
            && self.controls.background.iter().any(|d| d.jitter > 0.)
    }

    pub(crate) fn needs_length(&self) -> bool {
        self.dynamics.needs_length()
            || self.controls.needs_length()
            || self.second().is_some_and(|(_, stroke)| stroke.needs_length())
            || match self.taper_unit {
                crate::TaperUnit::Pixels => self.taper_end > 0.0,
                crate::TaperUnit::Percent => self.taper_start > 0.0 || self.taper_end > 0.0,
                crate::TaperUnit::Fade => false,
            }
    }

    /// A profile with a physical span keeps its two outside thirds fixed in
    /// canvas pixels on long lines. Short lines use proportional progress.
    fn profile(&self, curve: &Curve, input: Signals) -> f32 {
        if curve.0.is_empty() {
            return 1.0;
        }
        let length = input.distance;
        let span = self.size as f64 * self.profile_span as f64;
        let u = match input.total {
            None if span == 0.0 => return 1.0,
            None => (length / span).min(1.0) / 3.0,
            Some(total) if span == 0.0 || total <= 3.0 * span => length / total.max(0.001),
            Some(total) if length >= total - span => 1.0 - (total - length) / (3.0 * span),
            Some(_) if length <= span => length / (3.0 * span),
            Some(total) => (1.0 + (length - span) / (total - 2.0 * span)) / 3.0,
        };
        curve.sample(u as f32)
    }

    fn taper(&self, s: Signals) -> f32 {
        let mut factor = 1.0_f32;
        let scale = match self.taper_unit {
            crate::TaperUnit::Pixels => 1.0,
            crate::TaperUnit::Percent => match s.total {
                Some(n) if n > 0.0 => n / 100.0,
                _ => return 1.0,
            },
            crate::TaperUnit::Fade => {
                if self.taper_end <= 0.0 {
                    return 1.0;
                }
                return fraction(1.0 - (s.distance / self.taper_end as f64) as f32)
                    .powf(self.taper_ease);
            }
        };
        if self.taper_start > 0.0 {
            factor = factor.min((s.distance / (scale * self.taper_start as f64)) as f32);
        }
        if self.taper_end > 0.0
            && let Some(total) = s.total
        {
            factor = factor.min(((total - s.distance) / (scale * self.taper_end as f64)) as f32);
        }
        if factor == 1.0 {
            1.0
        } else {
            fraction(factor).powf(self.taper_ease)
        }
    }

    #[inline]
    pub(crate) fn calibrated_pressure(&self, raw: f32) -> f32 {
        let normalized = fraction(
            (raw - self.pressure_low) / (self.pressure_high - self.pressure_low),
        );
        if self.pressure_curve == 1.0 {
            normalized
        } else {
            normalized.powf(self.pressure_curve)
        }
    }

    #[inline]
    fn size_driver(&self, input: Sensors, random: impl FnMut() -> f32) -> f32 {
        let base = if self.pressure_size {
            self.minimum_size + (1.0 - self.minimum_size) * self.dynamics.size.sample(input.pressure)
        } else {
            1.0
        };
        input.response(&self.controls.size, base, random)
    }

    /// Deterministic pressure-to-size multiplier used by the brush studio.
    /// Evaluate at rest with configured sensor overrides and full fade /
    /// progress, before physical tilt enlargement, taper and size jitter.
    /// This shares the pressure mapping and all size drivers with a real dab.
    pub fn size_response(&self, pressure: f32) -> f32 {
        let inclination = self.fixed_tilt_x.unwrap_or(0.).hypot(self.fixed_tilt_y.unwrap_or(0.));
        let input = Sensors {
            pressure: self.calibrated_pressure(self.fixed_pressure.unwrap_or(pressure)),
            tilt: fraction(inclination / self.max_tilt),
            speed: 0.,
            progress: 1.,
            fade: 1.,
        };
        self.size_driver(input, || 0.)
    }

    #[inline]
    fn tilt_gain(&self, t: f32) -> f32 {
        if !self.tilt { return 1.; }
        if self.dynamics.tilt_size.0.is_empty() {
            1.0 + t * 0.86
        } else {
            1.0 + 1.35 * self.dynamics.tilt_size.sample(t)
        }
    }

    #[inline]
    fn projected_ratio(&self, inclination: f32, t: f32) -> f32 {
        let projected = self.tilt || self.projection;
        if self.classic() && projected {
            if inclination > 8_f32.to_radians() {
                (self.ratio * (1. - inclination.to_degrees() / 130.)).max(0.12)
            } else {
                self.ratio
            }
        } else if projected {
            (self.ratio * (1.0 - t * 0.67)).max(0.02)
        } else {
            self.ratio
        }
    }

    #[inline]
    fn tip_rotation(&self, point: InkPoint, input: Sensors, inclination: f32,
                    direction: f32, initial: Option<f32>) -> f32 {
        if self.follow_azimuth {
            point.azimuth
        } else if self.follow_initial {
            initial.unwrap_or(direction)
        } else if self.controls.force_direction {
            direction
        } else if self.controls.angle != InputSource::Off {
            input.value(self.controls.angle) * self.controls.angle_range
        } else if (self.tilt || self.projection) && inclination > 8.0_f32.to_radians() {
            point.tilt_y.atan2(point.tilt_x) + self.rotation * direction
        } else if self.rotation != 0.0 {
            direction * self.rotation
        } else if self.follow_direction {
            direction
        } else {
            0.0
        }
    }

    /// Nominal primary tip radii in document pixels, clockwise rotation, and
    /// boundary type at hover. No path, pressure history or random streams are
    /// consumed. Use full pressure and a resting pen unless overridden by the
    /// brush. A custom stamp shows its rectangular bounds, never its contents.
    pub fn tip_outline(&self, point: InkPoint) -> ([f32; 2], f32, crate::DabShape) {
        use crate::DabShape;
        let point = crate::motion::Motion::sensors(self, InkPoint { pressure: 1., ..point });
        let inclination = point.tilt_x.hypot(point.tilt_y);
        let t = fraction(inclination / self.max_tilt);
        let input = Sensors {
            pressure: self.calibrated_pressure(point.pressure),
            tilt: t, speed: 0., progress: 1., fade: 1.,
        };
        let rotation = self.tip_rotation(point, input, inclination, 0., None);
        let mut angle = self.fixed_angle.unwrap_or(self.angle + rotation);
        let size = (self.size * self.size_driver(input, || 0.) * self.tilt_gain(t))
            .clamp(if self.keep_point { 1. } else if self.classic() { 0.38 } else { 0.36 }, 4100.);
        let ratio = self.projected_ratio(inclination, t);
        let round = input.factor(&self.controls.roundness, || 0.);
        let ratio = (ratio * round).clamp(if ratio < 0.02 { 0.01 } else { 0.02 }, 1.);
        let mut rx = 0.5 * (size * (1. + self.bleed_spread * 0.35)).max(0.35);
        let mut ry = rx * ratio;
        let mut shape = self.shape.contact_shape();
        let tip = self.tip_at(0);
        if shape == DabShape::Pixel && tip.is_none_or(crate::Texture::is_generated) {
            rx = (2. * rx).round().max(1.) * 0.5;
            ry = (2. * ry).round().max(1.) * 0.5;
            angle = 0.;
        }
        if let Some(image) = tip {
            let span = image.width().max(image.height()) as f32;
            rx *= image.width() as f32 / span;
            ry *= image.height() as f32 / span;
            shape = DabShape::Rectangle;
        }
        ([rx.max(0.5), ry.max(0.5)], angle, shape)
    }

    /// Continuous image strips and independent stamps share the input,
    /// physical diameter and pressure transfer, before particle variation.
    #[inline(always)]
    fn driven(&self, s: Signals, seed: u64, random: &mut Streams) -> Driven {
        let point = s.point;
        let d = &self.dynamics;
        if random.step == 0 {
            let key = seed as u32 ^ 0x248c_37dc_u32.wrapping_neg();
            let mut variation = Sequence(if key == 0 { 114067 } else { key });
            random.start = [
                variation.jitter(self.start_hue_jitter),
                variation.jitter(self.start_saturation_jitter),
                variation.jitter(self.start_value_jitter),
                variation.jitter(self.start_angle_jitter),
            ];
        }
        let p = self.calibrated_pressure(point.pressure);
        let inclination = point.tilt_x.hypot(point.tilt_y);
        let t = fraction(inclination / self.max_tilt);
        // Explicit control sources read the real sensor. The classic tilt
        // response only sees a tilt when tilt-dependent painting is enabled.
        let tilt = if self.tilt { t } else { 0. };
        let fade_position = if s.continuous {
            (s.distance / (f64::from(self.size) * f64::from(self.spacing)).max(0.42)) as f32
        } else {
            random.step as f32
        };
        let input = Sensors {
            pressure: p,
            tilt: t,
            speed: s.speed,
            progress: s
                .total
                .filter(|length| *length > 0.)
                .map_or(1., |length| fraction((s.distance / length) as f32)),
            fade: fraction(1.0 - fade_position / self.fade_steps.max(1) as f32),
        };
        random.step = random.step.saturating_add(1);
        let tilt_gain = self.tilt_gain(t);
        let taper = self.taper(s);
        let shape = self.profile(&d.stroke_size, s);
        let size_driver = self.size_driver(input, || random.shape.next());
        let size = (self.size
            * size_driver
            * tilt_gain
            * shape
            * d.velocity_size.factor(s.speed)
            * (self.taper_minimum + (1.0 - self.taper_minimum) * taper))
            .clamp(if self.keep_point { 1.0 } else if self.classic() { 0.38 } else { 0.36 }, 4100.0);
        let response = if self.pressure_opacity {
            d.flow.sample(p)
        } else {
            1.0
        };
        let response = input.response(&self.controls.flow, response, || random.flow.next());
        let ceiling = input.factor(&self.controls.opacity, || random.flow.next());
        Driven { input, inclination, tilt, tilt_gain, taper, size, response, ceiling }
    }

    /// A strip cross-section has no stamp-sized random draw, angular roll
    /// or projected short axis. Shape and flow each retain their own driver.
    pub(crate) fn ribbon_station(&self, s: Signals, seed: u64, random: &mut Streams, color: Color) -> Dab {
        let Driven { input, tilt, size, response, ceiling, taper, .. } = self.driven(s,seed,random);
        let ratio = self.ratio * input.factor(&self.controls.roundness, || random.shape.next());
        let d = &self.dynamics;
        let flow = fraction(self.flow * response
            * if self.tilt { d.tilt_flow.factor(tilt) } else { 1. }
            * d.velocity_flow.factor(s.speed)
            * self.profile(&d.stroke_flow,s)
            * (self.taper_flow + (1. - self.taper_flow) * taper));
        let dilution = self.dilution * d.dilution.factor(input.pressure)
            * d.tilt_dilution.factor(tilt) * d.velocity_dilution.factor(s.speed);
        Dab {
            mirror: [false;2], break_before:false, distance:s.distance, flow, ceiling,
            pickup:None, dilution, shape:self.shape.contact_shape(), tip_index:0,
            texture:0., depth:0., x:s.point.x, y:s.point.y, radius:0.5*size, ratio,
            angle:s.direction, opacity:self.opacity * flow, hardness:self.hardness,
            color: Frame::tint(input,self,random,color),
        }
    }

    /// Resolve pressure, orientation and transfer once for a cluster. Particle
    /// variations consume their own streams independently below.
    pub(crate) fn frame(&self, s: Signals, seed: u64, random: &mut Streams) -> Frame {
        let Driven { input, inclination, tilt, tilt_gain, taper, size, response, ceiling }
            = self.driven(s,seed,random);
        let point = s.point;
        let p = input.pressure;
        let t = input.tilt;
        let d = &self.dynamics;
        let flow_variation = if self.flow_jitter > 0.0 {
            self.flow_jitter * random.flow.next()
        } else {
            0.0
        };
        let dry = if self.dryout == 0.0 {
            1.0
        } else {
            (-self.dryout * s.distance as f32 / (2.0 * self.size).max(10.0)).exp()
        };
        let modulate = |pressure: &Curve, incline: &Curve, speed: &Curve| {
            pressure.factor(p) * incline.factor(tilt) * speed.factor(s.speed)
        };
        let texture = modulate(&d.texture, &d.tilt_texture, &d.velocity_texture);
        let fixed_overlay = self.fixed_overlay();
        // A fixed mask is independent of the stroke. Pressure, speed and
        // tilt instead vary how much pigment reaches it at each contact.
        let paper_flow = if fixed_overlay { 0.45 + 0.55 * texture } else { 1. };
        let deposit = fraction(
            self.flow
                * response
                * if tilt > 0.0 { d.tilt_flow.factor(tilt) } else { 1.0 }
                * d.velocity_flow.factor(s.speed)
                * self.profile(&d.stroke_flow, s)
                * (self.taper_flow + (1.0 - self.taper_flow) * taper)
                * paper_flow
                * if s.spray { self.spray_flow } else { 1.0 }
                * (1.0 - flow_variation),
        );
        // A flat deposit limits the final colour, not the coverage. Soft
        // contacts may fill their edges but they cannot exceed the largest
        // pressure-driven deposit at that pixel. A zero-flow contact is inert.
        let (flow,ceiling) = if self.flat_flow() && deposit>0. {
            (1.,ceiling*deposit)
        } else {(deposit,ceiling)};
        let flow=flow*dry*(1.0-self.bleed_glaze*0.75);
        let count = ((self.count as f32
            * input.factor(&self.controls.count, || random.scatter.next()))
        .round() as u32)
            .clamp(1, 12);
        let tilt_scatter = if d.tilt_scatter.0.is_empty() {
            0.0
        } else {
            0.2 * d.tilt_scatter.sample(tilt)
        };
        let spread = (self.scatter + tilt_scatter)
            * size
            * input.factor(&self.controls.scatter, || random.scatter.next())
            * d.pressure_scatter.factor(p)
            * d.velocity_scatter.factor(s.speed);
        let rotation = self.tip_rotation(point, input, inclination, s.direction, s.initial);
        let tilt_scale = if self.tilt_offset == 0.0 || tilt_gain == 1.0 {
            0.0
        } else {
            // The original guard was one thousandth of a degree. Both
            // sensor components and their magnitude are in radians here.
            self.tilt_offset * 0.5 * size * (1.0 - 1.0 / tilt_gain)
                / inclination.max(0.001_f32.to_radians())
        };
        let center = [
            point.x + point.tilt_x * tilt_scale,
            point.y + point.tilt_y * tilt_scale,
        ];
        Frame {
            input,
            count,
            size,
            spread,
            flow,
            ceiling,
            center,
            distance: s.distance,
            direction: s.direction,
            angle: self
                .fixed_angle
                .unwrap_or(self.angle + random.start[3] + rotation),
            ratio: self.projected_ratio(inclination, t),
            texture: if fixed_overlay {
                self.texture_strength
            } else {
                if let Some(paper)=self.paper && !self.tip_grain() {
                    fraction(self.texture_strength*(0.08+0.85*(1.-texture)+0.56*paper.depth))
                } else {
                    self.texture_strength*texture
                }
            },
            depth: self.head_depth
                * modulate(&d.head_depth, &d.tilt_head_depth, &d.velocity_head_depth),
            dilution: self.dilution * modulate(&d.dilution, &d.tilt_dilution, &d.velocity_dilution),
        }
    }

    #[cfg(test)]
    pub(crate) fn evaluate(
        &self,
        s: Signals,
        seed: u64,
        random: &mut Streams,
        color: Color,
    ) -> (Mark, f64) {
        let frame = self.frame(s, seed, random);
        (
            frame.mark(self, seed, random, color),
            frame.pitch(self, random),
        )
    }
}

struct Driven {
    input: Sensors,
    inclination: f32,
    tilt: f32,
    tilt_gain: f32,
    taper: f32,
    size: f32,
    response: f32,
    ceiling: f32,
}

pub(crate) struct Frame {
    input: Sensors,
    pub count: u32,
    size: f32,
    spread: f32,
    flow: f32,
    ceiling: f32,
    center: [f32; 2],
    distance: f64,
    direction: f32,
    angle: f32,
    ratio: f32,
    texture: f32,
    depth: f32,
    dilution: f32,
}

impl Frame {
    fn tint(input: Sensors, brush: &Brush, random: &mut Streams, mut color: Color) -> Color {
        if let Some(saved) = random.stroke_color {
            return saved;
        }
        let rng = if brush.classic_random {
            &mut random.classic
        } else {
            &mut random.color
        };
        if brush.background_mix > 0.0 || brush.temperature != 0.0 {
            let mix = (brush.background_mix
                * input.factor(&brush.controls.background, || rng.next()))
                as f64;
            let shift = brush.temperature as f64 * (68.0 * 257.0);
            for (i, delta) in [shift, 0., -shift].into_iter().enumerate() {
                let fg = color[i] as f64;
                let bg = brush.background[i] as f64;
                color[i] = (fg + (bg - fg) * mix + delta).round() as u16;
            }
        } else if brush.rolls_unmixed_background() {
            for d in &brush.controls.background {
                if d.jitter > 0. {
                    rng.next();
                }
            }
        }
        let hue = brush.hue_shift + random.start[0] + rng.jitter(brush.hue_jitter);
        let [sat, val] = brush.controls.pigment_jitter;
        let saturation = brush.purity + random.start[1] + rng.jitter(brush.saturation_jitter)
            + rng.jitter(sat);
        let value = random.start[2] + rng.jitter(brush.value_jitter) + rng.jitter(val);
        if hue != 0.0 || saturation != 0.0 || value != 0.0 {
            color = jitter_color(color, hue, saturation, value);
        }
        if !brush.color_per_tip {
            random.stroke_color = Some(color);
        }
        color
    }

    pub fn mark(&self, brush: &Brush, seed: u64, random: &mut Streams, color: Color) -> Mark {
        let (variation, mut offset_x, mut offset_y, turn, roundness) = if brush.classic_random {
            let rng = &mut random.classic;
            let round = self.input.factor(&brush.controls.roundness, || random.shape.next());
            // Classic contacts advance four draws, including zero jitter.
            (
                rng.next(),
                (2.0 * rng.next() - 1.0) * self.spread,
                (2.0 * rng.next() - 1.0) * self.spread,
                (2.0 * rng.next() - 1.0) * brush.angle_jitter,
                round,
            )
        } else {
            let variation = random.shape.next();
            let round = self
                .input
                .factor(&brush.controls.roundness, || random.shape.next());
            (
                variation,
                random.scatter.jitter(self.spread),
                if brush.scatter_both {
                    random.scatter.jitter(self.spread)
                } else {
                    0.0
                },
                random.shape.jitter(brush.angle_jitter),
                round,
            )
        };
        if !brush.scatter_both && self.spread > 0.0 {
            let radius = offset_x;
            let (sin, cos) = self.direction.sin_cos();
            offset_x = -sin * radius;
            offset_y = cos * radius;
        }
        let color = Self::tint(self.input, brush, random, color);
        let width =
            self.size * (1.0 - brush.size_jitter * variation) * (1.0 + brush.bleed_spread * 0.35);
        // The authored angle has already consumed its random value. Only
        // enabled axes advance the shape stream, horizontal first. Compare
        // in f64 so the largest word below half cannot round up to 0.5.
        let axes = brush.controls.mirror_jitter;
        let mirror = if axes != [false; 2] && !brush.has_ribbon() {
            axes.map(|active| active && random.shape.unit64() < 0.5)
        } else {
            [false; 2]
        };
        let dab = Dab {
            mirror,
            break_before:false,
            distance: self.distance,
            flow: self.flow,
            ceiling: self.ceiling,
            pickup: None,
            dilution: self.dilution,
            shape: brush.shape.contact_shape(),
            tip_index: brush.sequence.as_ref().map_or(0, |seq| {
                random.picker.choose(
                    seq,
                    seed as u32,
                    self.input.pressure,
                    self.input.tilt,
                    self.input.speed,
                )
            }),
            texture: if let Some(recipe) = &brush.controls.paper_recipe
                && !recipe.depth.is_empty() && brush.tip_grain()
            {
                self.texture * self.input.factor(&recipe.depth, || random.material.next())
            } else { self.texture },
            depth: self.depth,
            x: self.center[0] + offset_x,
            y: self.center[1] + offset_y,
            radius: 0.5 * width.max(0.35),
            // A second roundness input cannot flatten a conventional
            // projected tip below 2%. Preserve explicitly narrower heads.
            ratio: (self.ratio * roundness).clamp(if self.ratio < 0.02 { 0.01 } else { 0.02 }, 1.),
            angle: self.angle + turn,
            opacity: brush.opacity * self.flow,
            hardness: brush.hardness,
            color,
        };
        let paper_cursor = std::num::NonZeroU32::new(random.material.0);
        if let Some(motion) = brush.controls.paper_motion && brush.moving_paper() {
            motion.advance(&mut random.material);
        }
        Mark { dab, seed, direction: self.direction, paper_cursor }
    }

    pub fn pitch(&self, brush: &Brush, random: &mut Streams) -> f64 {
        let diameter = self.size as f64;
        let pacing = self
            .input
            .factor(&brush.controls.spacing, || random.shape.next()) as f64;
        // Classic spacing is defined solely by the authored size and gap.
        // The additional surface-work limit belongs to the advanced walker.
        // Applying it to the classic walker silently thins broad low-flow
        // strokes and shifts every subsequent random impression.
        if brush.classic() {
            return (diameter * (brush.spacing as f64 * pacing)).max(0.42);
        }
        let copies = f64::from(brush.symmetry.count());
        let floor = (diameter * (self.count as f64 * copies).sqrt() * 0.000024).min(0.065);
        (diameter * (brush.spacing as f64 * pacing).max(floor)).max(0.42)
    }
}

impl Brush {
    /// Only the filtered tablet signals, taper, distance and first direction
    /// are shared. The second head must not consume a primary random value or
    /// advance the primary fade counter, even when it emits several copies.
    pub(crate) fn secondary_marks(
        &self, s: Signals, seed: u64, streams: &mut Streams, mut emit: impl FnMut(Mark),
    ) -> f64 {
        let (tip, second) = self.second().expect("independent head");
        let p = s.point;
        let input = Sensors {
            pressure: self.calibrated_pressure(p.pressure),
            tilt: fraction(p.tilt_x.hypot(p.tilt_y) / self.max_tilt),
            speed: s.speed,
            progress: s.total.filter(|&n| n > 0.).map_or(1., |n| fraction((s.distance / n) as f32)),
            fade: fraction(1. - streams.secondary_step as f32 / self.fade_steps.max(1) as f32),
        };
        streams.secondary_step = streams.secondary_step.saturating_add(1);
        let rng = &mut streams.dual;
        let base = if second.press {
            self.minimum_size + (1. - self.minimum_size) * self.dynamics.size.sample(input.pressure)
        } else { 1. };
        let response = input.response(&second.diameter, base, || rng.next());
        let taper = self.taper_minimum + (1. - self.taper_minimum) * self.taper(s);
        let width = (self.size * tip.scale * response * taper).clamp(0.35, 4100.);
        let count = (second.count as f32 * input.factor(&second.amount, || rng.next()))
            .round().clamp(1., 12.) as u32;
        let spread = second.scatter * width * input.factor(&second.spread, || rng.next());
        let angle = tip.angle + if second.follow { s.direction } else { 0. };
        let (sin, cos) = angle.sin_cos();
        let x = p.x + self.size * (tip.offset_x * cos - tip.offset_y * sin);
        let y = p.y + self.size * (tip.offset_y * cos + tip.offset_x * sin);
        for _ in 0..count {
            let offset = rng.jitter(spread);
            let (dx, dy) = if second.both {
                (offset, rng.jitter(spread))
            } else {
                let (s, c) = s.direction.sin_cos();
                (-s * offset, c * offset)
            };
            if second.flow > 0. {
                let dab = Dab {
                    mirror: [false; 2],
                    x: x + dx, y: y + dy, angle,
                    radius: width * 0.5, ratio: tip.ratio, hardness: tip.hardness,
                    distance: s.distance, shape: tip.shape.contact_shape(), flow: second.flow, ceiling: 1.,
                    opacity: second.flow, tip_index: 0, texture: 0., depth: 0.,
                    color: [u16::MAX; 4], dilution: 0., pickup: None, break_before: false,
                };
                emit(Mark { dab, seed, paper_cursor: None, direction: s.direction });
            }
        }
        let n = f64::from(count) * f64::from(self.symmetry.count());
        let width = f64::from(width);
        let floor = (width * n.sqrt() * 0.000024).min(0.065);
        (width * f64::from(second.spacing).max(floor)).max(0.42)
    }
}

#[cfg(test)]
mod outline_tests {
    use super::*;
    use crate::{DabShape, Texture, TipShape};

    #[test]
    fn hover_uses_the_resting_dab_axes_without_advancing_the_stroke() {
        for mode in 0..5 {
            let brush = Brush {
                size: 52., ratio: 0.43, angle: 0.8,
                tilt: mode < 4, projection: mode == 4, follow_azimuth: mode == 1,
                fixed_angle: (mode == 2).then_some(0.3),
                fixed_tilt_x: (mode == 3).then_some(-0.2),
                ..Default::default()
            }.normalized();
            let point = InkPoint {
                tilt_x: 0.32, tilt_y: -0.47, azimuth: 1.1, ..InkPoint::new(20., 30., 0., 12)
            };
            let signals = Signals {
                point: crate::motion::Motion::sensors(&brush, InkPoint { pressure: 1., ..point }),
                continuous: false, distance: 0., total: None, speed: 0.,
                direction: 0., initial: None, spray: false,
            };
            let mut stream = Streams::new(71);
            let mut reference = stream;
            let (radii, angle, shape) = brush.tip_outline(point);
            let dab = brush.evaluate(signals, 71, &mut stream, [65535; 4]).0.dab;
            assert_eq!(radii, [dab.radius, dab.radius * dab.ratio]);
            assert_eq!(angle, dab.angle);
            assert_eq!(shape, dab.shape);
            for _ in 0..100 { let _ = brush.tip_outline(point); }
            assert_eq!(dab, brush.evaluate(signals, 71, &mut reference, [65535; 4]).0.dab);
        }
    }

    #[test]
    fn pixel_tip_stays_axis_aligned_and_imported_image_keeps_real_proportions() {
        let point = InkPoint::new(12., 6., 0., 7);
        let pixel = Brush {
            size: 11.7, ratio: 0.5, angle: 1., shape: TipShape::Pixel,
            pressure_size: false, ..Default::default()
        };
        assert_eq!(pixel.tip_outline(point), ([6., 3.], 0., DabShape::Pixel));
        let image = Brush {
            size: 40., ratio: 0.5, angle: 1., pressure_size: false,
            tip: Texture::new(3, 8, vec![65535; 24]), ..Default::default()
        };
        assert_eq!(image.tip_outline(point), ([7.5, 10.], 1., DabShape::Rectangle));
    }
}
