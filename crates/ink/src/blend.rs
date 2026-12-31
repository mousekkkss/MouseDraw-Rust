//! Straight-alpha compositing. Mode codes follow the workbench's layer order.
//! Shared by the pen, layers, picking, flattening, import and export.
use crate::{Brush, Color};
use serde::{Deserialize, Serialize};

macro_rules! modes {
    ($( $name:ident=$index:literal,$wire:literal,$chinese:literal; )*) => {
        #[repr(u32)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        pub enum Blend { $( $name = $index, )* }
        impl Blend {
            pub const ALL:&'static [Self]=&[$(Self::$name,)*];
            pub fn name(self)->&'static str{match self{$(Self::$name=>$chinese,)*}}
            pub fn code(self)->&'static str{match self{$(Self::$name=>$wire,)*}}
            pub fn from_code(s:&str)->Option<Self>{
                match s.trim().replace(' ',"-").trim_start_matches("svg:"){
                    "normal"=>Some(Self::Normal),"linear-dodge"=>Some(Self::Add),
                    $($wire=>Some(Self::$name),)*
                    _=>None,
                }
            }
        }
    }
}
modes! {
    Normal=0,"source-over","正常";
    Dissolve=1,"dissolve","溶解";
    Darken=2,"darken","变暗";
    Multiply=3,"multiply","正片叠底";
    ColorBurn=4,"color-burn","颜色加深";
    LinearBurn=5,"linear-burn","线性加深";
    DarkerColor=6,"darker-color","深色";
    Lighten=7,"lighten","变亮";
    Screen=8,"screen","滤色";
    ColorDodge=9,"color-dodge","颜色减淡";
    Add=10,"lighter","线性减淡（添加）";
    LighterColor=11,"lighter-color","浅色";
    Overlay=12,"overlay","叠加";
    SoftLight=13,"soft-light","柔光";
    HardLight=14,"hard-light","强光";
    VividLight=15,"vivid-light","亮光";
    LinearLight=16,"linear-light","线性光";
    PinLight=17,"pin-light","点光";
    HardMix=18,"hard-mix","实色混合";
    Difference=19,"difference","差值";
    Exclusion=20,"exclusion","排除";
    Subtract=21,"subtract","减去";
    Divide=22,"divide","划分";
    Hue=23,"hue","色相";
    Saturation=24,"saturation","饱和度";
    Color=25,"color","颜色";
    Luminosity=26,"luminosity","明度";
}
impl Default for Blend {
    fn default() -> Self {
        Self::Normal
    }
}
/// Brush-local interaction with the original layer colour. A numeric code
/// from an external preset can suggest a mode, but cannot switch it on.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Pigment {
    pub mode: Blend,
    pub strength: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<Blend>,
}

impl Default for Pigment {
    fn default() -> Self {
        Self { mode:Blend::Normal, strength:1., suggestion:None }
    }
}

impl Pigment {
    pub fn normalized(mut self) -> Option<Self> {
        self.strength = crate::fraction(self.strength);
        if self.mode == Blend::Dissolve { self.mode = Blend::Normal; }
        self.suggestion = self.suggestion.filter(|m| matches!(m,Blend::Multiply | Blend::ColorBurn));
        (self != Self::default()).then_some(self)
    }
}
/// Behind and clear are tools for writing a layer and never layer modes.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum PaintMode {
    Color(Blend),
    Behind,
    Clear,
}
impl Default for PaintMode {
    fn default() -> Self {
        Self::Color(Blend::Normal)
    }
}
impl PaintMode {
    pub fn all() -> impl Iterator<Item = Self> {
        Blend::ALL
            .iter()
            .copied()
            .map(Self::Color)
            .chain([Self::Behind, Self::Clear])
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Color(b) => b.name(),
            Self::Behind => "背后",
            Self::Clear => "清除",
        }
    }
    pub fn index(self) -> u32 {
        match self {
            Self::Color(b) => b as u32,
            Self::Behind => 27,
            Self::Clear => 28,
        }
    }
}

impl Brush {
    #[inline]
    fn coating(&self) -> (PaintMode,f32) {
        if self.paint_mode == PaintMode::default()
            && let Some(p) = self.controls.pigment
            && !matches!(p.mode,Blend::Normal | Blend::Dissolve)
            && p.strength > 0.
        {
            (PaintMode::Color(p.mode), p.strength.min(1.))
        } else { (self.paint_mode,1.) }
    }

    /// A non-normal toolbar choice wins over the stored pigment.
    #[inline]
    pub fn ink_mode(&self) -> PaintMode { self.coating().0 }

    #[inline]
    pub fn pigment_strength(&self) -> f32 { self.coating().1 }

    #[inline]
    pub(crate) fn lay_ink(
        &self,
        mut base: Color,
        mut src: Color,
        weight: u16,
        lock: bool,
        x: u32,
        y: u32,
    ) -> Color {
        let (paint, strength) = self.coating();
        if lock && (base[3] == 0 || !matches!(paint, PaintMode::Color(_))) {
            return base;
        }
        src[3] = weight;
        match paint {
            PaintMode::Color(mode) => {
                let alpha = base[3];
                if lock {
                    base[3] = u16::MAX;
                }
                let mut out = blend_strength(base, src, u16::MAX, mode, x, y, f64::from(strength));
                if lock {
                    out[3] = alpha;
                }
                out
            }
            PaintMode::Behind => blend_at(src, base, u16::MAX, Blend::Normal, x, y),
            PaintMode::Clear => crate::color::erase(base, weight),
        }
    }
}
mod opaque;
pub use opaque::blend_span;
const HIGH: u64 = u16::MAX as u64;
const WHITE: f64 = HIGH as f64;
#[inline]
pub fn mul(a: u16, b: u16) -> u16 {
    ((u32::from(a) * u32::from(b) + 32767) / 65535) as u16
}
fn noise(x: u32, y: u32) -> u16 {
    let a = x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263))
        .wrapping_add(23_281);
    let b = (a ^ (a >> 13)).wrapping_mul(1_274_126_177);
    (b ^ (b >> 16)) as u16
}
fn burn(a: f64, b: f64) -> f64 {
    if a >= 1. {
        1.
    } else if b <= 0. {
        0.
    } else {
        (1. - (1. - a) / b).max(0.)
    }
}
fn dodge(a: f64, b: f64) -> f64 {
    if a <= 0. {
        0.
    } else if b >= 1. {
        1.
    } else {
        (a / (1. - b)).min(1.)
    }
}
fn vivid(a: f64, b: f64) -> f64 {
    if b < 0.5 {
        burn(a, 2. * b)
    } else {
        dodge(a, 2. * b - 1.)
    }
}
fn hard(a: f64, b: f64) -> f64 {
    if b <= 0.5 {
        2. * a * b
    } else {
        1. - (1. - a) * (2. - 2. * b)
    }
}
fn soft(a: f64, b: f64) -> f64 {
    if b < 0.5 {
        return a - a * (1. - a) * (1. - 2. * b);
    }
    let d = if a > 0.25 {
        a.sqrt()
    } else {
        a * (4. + a * (16. * a - 12.))
    };
    a + (2. * b - 1.) * (d - a)
}
#[inline]
fn simple(mode: Blend, a: f64, b: f64) -> f64 {
    match mode {
        Blend::Multiply => a * b,
        Blend::Darken => a.min(b),
        Blend::Lighten => a.max(b),
        Blend::ColorBurn => burn(a, b),
        Blend::LinearBurn => (a + b - 1.).max(0.),
        Blend::Screen => 1. - (1. - a) * (1. - b),
        Blend::ColorDodge => dodge(a, b),
        Blend::Add => (a + b).min(1.),
        Blend::Overlay => hard(b, a),
        Blend::SoftLight => soft(a, b),
        Blend::HardLight => hard(a, b),
        Blend::VividLight => vivid(a, b),
        Blend::LinearLight => (a + 2. * b - 1.).clamp(0., 1.),
        Blend::PinLight => a.clamp((2. * b - 1.).max(0.), (2. * b).min(1.)),
        Blend::HardMix => {
            if a > 0. && (a * WHITE).round() + (b * WHITE).round() >= WHITE {
                1.
            } else {
                0.
            }
        }
        Blend::Difference => (a - b).abs(),
        Blend::Exclusion => a + b - 2. * a * b,
        Blend::Subtract => (a - b).max(0.),
        Blend::Divide => {
            if b <= 0. {
                1.
            } else {
                (a / b).min(1.)
            }
        }
        _ => b,
    }
}
type Rgb = [f64; 3];
fn low([r, g, b]: Rgb) -> f64 {
    r.min(g).min(b)
}
fn high([r, g, b]: Rgb) -> f64 {
    r.max(g).max(b)
}
fn lum([r, g, b]: Rgb) -> f64 {
    r * 0.30 + g * 0.59 + b * 0.11
}
fn desaturate_to(rgb: Rgb, sat: f64) -> Rgb {
    let min = low(rgb);
    let range = high(rgb) - min;
    if range <= 0. {
        return [0.; 3];
    }
    rgb.map(|c| (c - min) * sat / range)
}
fn set_lum(rgb: Rgb, target: f64) -> Rgb {
    let diff = target - lum(rgb);
    let adjusted = rgb.map(|c| c + diff);
    let min = low(adjusted);
    let max = high(adjusted);
    let scale = if min < 0. {
        target / (target - min)
    } else if max > 1. {
        (1. - target) / (max - target)
    } else {
        1.
    };
    adjusted.map(|x| target + (x - target) * scale)
}
fn intersection(mode: Blend, a: Rgb, b: Rgb) -> Rgb {
    match mode {
        Blend::DarkerColor => {
            if (lum(b) * WHITE * 100.).round() < (lum(a) * WHITE * 100.).round() {
                b
            } else {
                a
            }
        }
        Blend::LighterColor => {
            if (lum(b) * WHITE * 100.).round() > (lum(a) * WHITE * 100.).round() {
                b
            } else {
                a
            }
        }
        Blend::Hue => set_lum(desaturate_to(b, high(a) - low(a)), lum(a)),
        Blend::Saturation => set_lum(desaturate_to(a, high(b) - low(b)), lum(a)),
        Blend::Color => set_lum(b, lum(a)),
        Blend::Luminosity => set_lum(a, lum(b)),
        _ => std::array::from_fn(|i| simple(mode, a[i], b[i])),
    }
}
fn word(v: f64) -> u16 {
    (v * WHITE + 0.5).clamp(0., WHITE) as u16
}
fn rgb(c: Color) -> Rgb {
    [
        c[0] as f64 / WHITE,
        c[1] as f64 / WHITE,
        c[2] as f64 / WHITE,
    ]
}

pub fn blend(back: Color, src: Color, opacity: u16, mode: Blend) -> Color {
    blend_at(back, src, opacity, mode, 0, 0)
}
/// Position must be absolute for dissolve. Use unrounded alpha products
/// until the last conversion to a 16-bit output word.
#[inline]
pub fn blend_at(d: Color, s: Color, opacity: u16, mode: Blend, x: u32, y: u32) -> Color {
    blend_strength(d,s,opacity,mode,x,y,1.)
}

#[inline]
fn blend_strength(d: Color, s: Color, opacity: u16, mode: Blend, x: u32, y: u32, strength:f64) -> Color {
    compute::<true>(d, s, opacity, mode, x, y, strength)
}

#[inline]
fn compute<const FAST: bool>(d: Color, s: Color, opacity: u16, mode: Blend,
                             x: u32, y: u32, strength: f64) -> Color {
    if s[3] == 0 || opacity == 0 {
        return d;
    }
    if mode == Blend::Dissolve {
        let hash = u64::from(noise(x, y)) * HIGH * HIGH;
        let cutoff = u64::from(s[3]) * u64::from(opacity) * 65536;
        return if hash < cutoff {
            [s[0], s[1], s[2], 65535]
        } else {
            d
        };
    }
    if d[3] == 0 {
        return [s[0], s[1], s[2], mul(s[3], opacity)];
    }
    if mode == Blend::Normal {
        if s[3] == 65535 && opacity == 65535 {
            return s;
        }
        // Integer source-over fits in 64 bits even at full opacity.
        let source = u64::from(s[3]) * u64::from(opacity);
        if FAST && d[3] == u16::MAX {
            // Both weights and the shared denominator have a common HIGH.
            // Their sum is HIGH². Dividing them first leaves the rounded
            // quotient identical, including at partial layer opacity.
            return opaque::normal(d, s, source);
        }
        let a = source * HIGH;
        let b = u64::from(d[3]) * (HIGH * HIGH - source);
        let cov = a + b;
        let c = |i: usize| ((u64::from(d[i]) * b + u64::from(s[i]) * a + cov / 2) / cov) as u16;
        return [
            c(0),
            c(1),
            c(2),
            ((cov + HIGH * HIGH / 2) / (HIGH * HIGH)) as u16,
        ];
    }
    let da = f64::from(d[3]) / WHITE;
    let sa = (f64::from(s[3]) * f64::from(opacity)) / (WHITE * WHITE);
    let a = rgb(d);
    let b = rgb(s);
    let mixed = intersection(mode, a, b);
    let remain = da * (1. - sa);
    let cov = remain + sa;
    // Only the intersecting pigment changes. Coverage and the alpha of
    // the untouched layer retain their full precision until the final word.
    let influence = da * strength;
    // Float-to-u16 conversion already saturates. Preserve the previous
    // operation order, including the final half-unit before truncation.
    let pack = |v: f64| if FAST { (v * WHITE + 0.5) as u16 } else { word(v) };
    if FAST && influence == 1. && cov == 1. {
        let c = |i: usize| pack(a[i] * remain + sa * mixed[i]);
        return [c(0), c(1), c(2), 65535];
    }
    let c = |i: usize| pack((a[i] * remain + sa * ((1. - influence) * b[i] + influence * mixed[i])) / cov);
    [c(0), c(1), c(2), pack(cov)]
}
/// Cross-fade premultiplied results to avoid a dark fringe at group borders.
pub fn interpolate(a: Color, b: Color, fade: u16) -> Color {
    if fade == 0 || a == b {
        return a;
    }
    if fade == u16::MAX {
        return b;
    }
    // Equal nonzero alpha cancels exactly. HIGH is odd, so division by
    // it cannot land on a half word. Preserve hidden words at alpha zero.
    if a[3] == b[3] {
        return if a[3] == 0 { a } else { crate::color::mix_rgb(a, b, fade) };
    }
    let lo = u64::from(a[3]) * (HIGH - u64::from(fade));
    let hi = u64::from(b[3]) * u64::from(fade);
    let total = lo + hi;
    if total == 0 {
        return a;
    }
    let c = |i: usize| ((lo * u64::from(a[i]) + hi * u64::from(b[i]) + total / 2) / total) as u16;
    [c(0), c(1), c(2), ((total + HIGH / 2) / HIGH) as u16]
}
#[cfg(test)]
mod pressure;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mode_ids_roundtrip_and_channels_obey_intersection() {
        assert_eq!(Blend::ALL.len(), 27);
        let dst = [12800, 30000, 15000, 44100];
        for (index, &mode) in Blend::ALL.iter().enumerate() {
            assert_eq!(Blend::from_code(mode.code()), Some(mode));
            assert_eq!(index, mode as usize);
            assert_eq!(blend_at(dst, [30000, 5200, 50, 0], 44128, mode, 7, 8), dst);
            for alpha in [1, 127, 2031, 34567, 65534, 65535] {
                let out = blend(dst, [0, 48301, 65535, alpha], 65535, mode);
                assert!(out[3] >= dst[3]);
            }
        }
        let transparent = [65535, 0, 0, 0];
        let opaque = [0, 0, 65535, 65535];
        assert_eq!(
            interpolate(transparent, opaque, 32768),
            [0, 0, 65535, 32768]
        );
    }
    #[test]
    fn extremes_and_nonseparable_modes() {
        assert_eq!(
            blend([65535; 4], [0, 0, 0, 65535], 65535, Blend::ColorBurn),
            [65535; 4]
        );
        assert_eq!(
            blend([0, 0, 0, 65535], [65535; 4], 65535, Blend::ColorDodge),
            [0, 0, 0, 65535]
        );
        for m in [
            Blend::Hue,
            Blend::Saturation,
            Blend::Color,
            Blend::Luminosity,
        ] {
            let a = [62881, 2204, 5884, 65535];
            let b = [1757, 15936, 60338, 65535];
            let out = blend(a, b, 65535, m);
            let ref_lum = lum(rgb(if m == Blend::Luminosity { b } else { a }));
            assert!((lum(rgb(out)) - ref_lum).abs() < 1.1 / WHITE);
        }
    }
    #[test]
    fn dissolve_uses_document_not_tile_coordinates() {
        let pixel = [0, 255, 126, 32768];
        let count = (0..8192)
            .filter(|x| blend_at([0; 4], pixel, 65535, Blend::Dissolve, *x, 11)[3] > 0)
            .count();
        assert!((3890..=4305).contains(&count));
        let equal = (0..128).all(|x| {
            blend_at([0; 4], pixel, 65535, Blend::Dissolve, x, 11)
                == blend_at([0; 4], pixel, 65535, Blend::Dissolve, x + 128, 11)
        });
        assert!(!equal);
    }
}
