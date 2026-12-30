//! Reproducible 256-square paper sources and their editable tone responses.
//! The persistent brush holds parameters and the unmodified local image, if
//! any. Only a worker's private stroke copy receives the derived A16 sheet.
use super::{SIDE, Sequence, resample};
use crate::{Brush, Curve, Texture, finite, fraction};
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, sync::{Arc, Mutex, OnceLock, Weak}};

#[cfg(test)]
#[path = "../tests/paper_recipes.rs"]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaperKind {
    Paper,
    Graphite,
    Rock,
    Metal,
    Fibre,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PaperBlend {
    #[default]
    Multiply,
    Height,
    Subtract,
    Burn,
    Contrast,
    Light,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaperRecipe {
    /// None selects the original sampled paper supplied with the brush.
    pub source: Option<PaperKind>,
    pub profile: Curve,
    pub mode: PaperBlend,
    pub brightness: f32,
    pub contrast: f32,
    pub noise: f32,
    pub invert: bool,
    /// Independent repeat stretch for non-material sheets.
    pub stretch: f32,
}

impl Default for PaperRecipe {
    fn default() -> Self {
        Self {
            source: None, profile: Curve::default(), mode: PaperBlend::default(),
            brightness: 0., contrast: 0., noise: 0., invert: false, stretch: 1.,
        }
    }
}

impl PaperRecipe {
    pub(crate) fn normalized(mut self) -> Option<Self> {
        self.profile.normalize();
        if self.profile.0.as_slice() == [[0.,0.],[1.,1.]] {
            self.profile.0.clear();
        }
        self.brightness = finite(self.brightness, 0.).clamp(-1., 1.);
        self.contrast = finite(self.contrast, 0.).clamp(-1., 1.);
        self.noise = fraction(self.noise);
        self.stretch = finite(self.stretch, 1.).clamp(0.1, 24.);
        (self != Self::default()).then_some(self)
    }

    // Stretch changes only source addressing. It does not invalidate
    // either the resampled image or its response.
    fn same_tone(&self, other: &Self) -> bool {
        self.source == other.source && self.profile == other.profile && self.mode == other.mode
            && self.brightness == other.brightness && self.contrast == other.contrast
            && self.invert == other.invert && self.noise == other.noise
    }

    fn render(&self, input: &[f32]) -> Texture {
        let gain = (2.75 * f64::from(self.contrast)).exp2();
        let shift = 0.5 + f64::from(self.brightness);
        let random = (self.noise > 0.).then(field);
        let mut words = Vec::with_capacity(SIDE * SIDE);
        for (i, &sample) in input.iter().enumerate() {
            // Unlike a transparent brush head the zero end of a paper
            // response can be lifted. Mapping it to zero would lose ink.
            let level = f64::from(self.profile.sample(sample));
            let mut v = ((level - 0.5) * gain + shift).clamp(0., 1.);
            if self.invert { v = 1. - v; }
            if let Some(values) = random {
                let grain = values[wrap(i % SIDE + 87, i / SIDE + 43)];
                v = (v + (f64::from(grain) - 0.5) * f64::from(self.noise)).clamp(0., 1.);
            }
            let output = match self.mode {
                PaperBlend::Multiply => v,
                PaperBlend::Height => (2. * (v - 0.32)).clamp(0., 1.),
                PaperBlend::Subtract => (2. * v - 1.).max(0.),
                PaperBlend::Burn if v <= 0.29 => 0.,
                PaperBlend::Burn => 1. - 0.29 / v,
                PaperBlend::Contrast => v * (2. - v),
                PaperBlend::Light if v < 0.5 => 2. * v * v,
                PaperBlend::Light => 1. - 2. * (1. - v).powi(2),
            };
            words.push((output * 65535.).round_ties_even() as u16);
        }
        let mut sheet = Texture::new(SIDE as u32,SIDE as u32,words).expect("bounded paper source");
        sheet.generated = true;
        sheet
    }
}

#[inline]
fn wrap(x: usize, y: usize) -> usize {
    (y % SIDE) * SIDE + x % SIDE
}

// All five materials share one independent, repeating noise field. Do not
// consume the brush's pressure, scatter or per-stroke random stream.
fn field() -> &'static [f32] {
    static NOISE: OnceLock<Box<[f32]>> = OnceLock::new();
    NOISE.get_or_init(|| {
        let mut rng = Sequence(775131);
        (0..SIDE * SIDE).map(|_| rng.unit64() as f32).collect()
    })
}

impl PaperKind {
    fn build(self) -> Vec<f32> {
        let field = field();
        let at = |x,y| f64::from(field[wrap(x,y)]);
        let mut out = Vec::with_capacity(SIDE * SIDE);
        for y in 0..SIDE {
            for x in 0..SIDE {
                let v = at(x,y);
                let value = match self {
                    Self::Metal => 0.76 + v * 0.24,
                    Self::Graphite => (v - 0.32) * 1.65,
                    Self::Fibre => 0.2 + 0.32 * v + 0.6 * at(0,y),
                    Self::Paper | Self::Rock => {
                        let mean = (v + at(x+SIDE-1,y) + at(x+1,y)
                            + at(x,y+SIDE-1) + at(x,y+1)) * 0.2;
                        if self == Self::Rock {
                            let broad = at(x / 4, y / 4);
                            4. * (mean * 0.65 + broad * 0.25 + v * 0.1 - 0.36)
                        } else {
                            1.4 * (v + mean - 0.6)
                        }
                    }
                };
                out.push(value.clamp(0., 1.) as f32);
            }
        }
        out
    }
}

#[derive(Clone)]
struct Entry {
    origin: Option<Weak<dyn Send + Sync>>,
    settings: PaperRecipe,
    base: Arc<Vec<f32>>,
    map: Texture,
}

impl Entry {
    fn matches(&self, origin: &Option<Weak<dyn Send + Sync>>, source: Option<PaperKind>) -> bool {
        if self.settings.source != source { return false; }
        match (&self.origin,origin) {
            (None,None) => source.is_some(),
            (Some(a),Some(b)) => a.ptr_eq(b),
            _ => false,
        }
    }
}

// At most two editing sessions' scaled source and one adjusted sheet
// each. A weak reference to Prepared never retains a source bitmap.
// No resampling or pixel transforms run inside the lock.
#[derive(Default)]
struct Cache(Mutex<VecDeque<Entry>>);
static CACHE: Cache = Cache(Mutex::new(VecDeque::new()));

impl Cache {
    fn prepare(&self, settings: &PaperRecipe, raw: Option<&Texture>) -> Option<Texture> {
        let origin = match settings.source {
            Some(_) => None,
            None => Some(raw?.preview_owner()),
        };
        let prior = {
            let mut entries = self.0.lock().unwrap_or_else(|e|e.into_inner());
            let found = entries.iter().position(|v| v.matches(&origin,settings.source));
            found.map(|index| {
                let item = entries.remove(index).unwrap();
                entries.push_back(item.clone());
                item
            })
        };
        let base = match prior {
            Some(last) if settings.same_tone(&last.settings) => return Some(last.map),
            Some(last) => last.base,
            None => Arc::new(match settings.source {
                Some(kind) => kind.build(),
                None => resample(raw?),
            }),
        };
        let map = settings.render(&base);
        let mut entries = self.0.lock().unwrap_or_else(|e|e.into_inner());
        entries.retain(|v| !v.matches(&origin,settings.source)
            && v.origin.as_ref().is_none_or(|p| p.strong_count() != 0));
        if entries.len() >= 2 { entries.pop_front(); }
        entries.push_back(Entry { origin, settings: settings.clone(), base, map: map.clone() });
        Some(map)
    }
}

impl Brush {
    #[inline]
    pub fn has_paper_source(&self) -> bool {
        self.texture.is_some() || self.controls.paper_recipe.as_ref().is_some_and(|v|v.source.is_some())
    }

    pub(crate) fn prepare_recipe(&mut self) {
        let Some(recipe) = &self.controls.paper_recipe else { return };
        if self.texture_strength <= 0. { return; }
        if let Some(sheet) = CACHE.prepare(recipe, self.texture.as_ref()) {
            self.texture = Some(sheet);
        }
    }
}
