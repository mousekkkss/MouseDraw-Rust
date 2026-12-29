//! The named local palette library is independent of the existing quick
//! swatches. Preserve native channels and annotations until a chip is edited.
use super::{Rgb, hex, model, rgb};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{Error, SeqAccess, Visitor},
};
use std::{fmt, marker::PhantomData, sync::Arc};

pub(super) const MAX_SET: usize = 2048;
pub(super) const MAX_BOOKS: usize = 48;
const TOTAL: usize = 8192;
pub(super) const BOOK_BYTES: usize = 16 << 20;
pub(super) type Result<T> = std::result::Result<T, String>;
const INVALID: &str = "无效的色板数据";
pub(super) fn check(condition: bool, text: &str) -> Result<()> {
    if condition { Ok(()) } else { Err(text.into()) }
}
fn valid_text(s: &str, max: usize) -> bool {
    s.len() <= max * 4 && s.chars().count() <= max && !s.chars().any(char::is_control)
}
pub(super) fn safe_title(title: &str) -> String {
    title
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || r#"\/:*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .take(80)
        .collect()
}

// Limit sequences while decoding. Never use untrusted array lengths as an
// allocation hint, even for a file nominally saved by this application.
pub(super) fn bounded<'de, D, T, const N: usize>(de: D) -> std::result::Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Limit<T, const N: usize>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>, const N: usize> Visitor<'de> for Limit<T, N> {
        type Value = Vec<T>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "最多 {N} 项")
        }
        fn visit_seq<A: SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut out = Vec::new();
            while let Some(v) = seq.next_element()? {
                if out.len() >= N {
                    return Err(A::Error::custom("色板条目过多"));
                }
                out.push(v);
            }
            Ok(out)
        }
    }
    de.deserialize_seq(Limit::<T, N>(PhantomData))
}
fn groups<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<String>, D::Error> {
    bounded::<_, _, 32>(d)
}
fn entries<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<Chip>, D::Error> {
    bounded::<_, _, MAX_SET>(d)
}
fn sets<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<Book>, D::Error> {
    bounded::<_, _, MAX_BOOKS>(d)
}

#[derive(Debug, Copy, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    Global,
    Spot,
    #[default]
    Normal,
}
impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Global => "全局色",
            Self::Spot => "专色",
            Self::Normal => "普通色",
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Serialize, Deserialize)]
pub(super) enum Native {
    Rgb([f32; 3]),
    Hsb([f32; 3]),
    Gray(f32),
    Cmyk([f32; 4]),
    WideCmyk([f32; 4]),
    Lab([f32; 3]),
}
impl Native {
    pub fn rgb(self) -> Result<Rgb> {
        let unit = |v: f32| (0.0..=1.0).contains(&v);
        let byte = |v: f32| (v * 255.).round() as u8;
        match self {
            Self::Rgb(q) if q.into_iter().all(unit) => Ok(q.map(byte)),
            Self::Hsb(q) if q.into_iter().all(unit) => Ok(rgb(q)),
            Self::Gray(q) if unit(q) => Ok([byte(q); 3]),
            Self::Cmyk(q) | Self::WideCmyk(q) if q.into_iter().all(unit) => Ok(model::process(q)),
            Self::Lab([l, a, b]) if unit(l) && a.abs() <= 256. && b.abs() <= 256. => {
                // CIE L*a*b* uses the D50 reference white. Adapt XYZ to
                // D65 before displaying the sample as sRGB.
                let y = (100. * l + 16.) / 116.;
                let inv = |f: f32| {
                    if f > 6. / 29. {
                        f.powi(3)
                    } else {
                        (116. * f - 16.) / 903.2963
                    }
                };
                let x = inv(y + a / 500.) * 0.96422;
                let z = inv(y - b / 200.) * 0.82521;
                let y = inv(y);
                let dx = 0.9555766 * x - 0.0230393 * y + 0.0631636 * z;
                let dy = -0.0282895 * x + 1.0099416 * y + 0.0210077 * z;
                let dz = 0.0122982 * x - 0.020483 * y + 1.3299098 * z;
                let linear = [
                    3.2404542 * dx - 1.5371385 * dy - 0.4985314 * dz,
                    -0.969266 * dx + 1.8760108 * dy + 0.041556 * dz,
                    0.0556434 * dx - 0.2040259 * dy + 1.0572252 * dz,
                ];
                Ok(linear.map(|v| {
                    byte(if v <= 0.0031308 {
                        v * 12.92
                    } else {
                        1.055 * v.powf(1. / 2.4) - 0.055
                    })
                }))
            }
            _ => Err("无法读取非有限或超出范围的原始颜色分量".into()),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Rgb(_) => "RGB",
            Self::Hsb(_) => "HSB",
            Self::Gray(_) => "Gray",
            Self::Cmyk(_) | Self::WideCmyk(_) => "CMYK",
            Self::Lab(_) => "Lab",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Chip {
    pub rgb: Rgb,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(
        default,
        deserialize_with = "groups",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub groups: Vec<String>,
    #[serde(default)]
    pub kind: Kind,
    #[serde(default)]
    pub transparent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<Native>,
}
impl Chip {
    pub fn new(rgb: Rgb) -> Self {
        Self {
            rgb,
            name: String::new(),
            groups: Vec::new(),
            kind: Kind::Normal,
            transparent: false,
            native: None,
        }
    }
    pub fn pigment(native: Native, name: String) -> Result<Self> {
        Ok(Self {
            native: Some(native),
            name,
            ..Self::new(native.rgb()?)
        })
    }
    pub fn color_space(&self) -> Native {
        self.native
            .unwrap_or_else(|| Native::Rgb(self.rgb.map(|v| f32::from(v) / 255.)))
    }
    pub fn describe(&self) -> String {
        let mut title = self.groups.join(" / ");
        if !self.name.is_empty() {
            if !title.is_empty() {
                title.push_str(" / ");
            }
            title.push_str(&self.name);
        }
        if !title.is_empty() {
            title.push('\n');
        }
        title.push_str(&format!(
            "{} · {} · {}",
            hex(self.rgb),
            self.color_space().name(),
            self.kind.name()
        ));
        if self.transparent {
            title.push_str(" · 透明索引");
        }
        title
    }
    pub fn validate(&self) -> Result<()> {
        check(valid_text(&self.name, 96), "色块名称无效或超过 96 字")?;
        check(
            self.groups.len() <= 32
                && self
                    .groups
                    .iter()
                    .all(|s| valid_text(s, 96) && !s.trim().is_empty())
                && self.groups.iter().map(|v| v.chars().count()).sum::<usize>() <= 192,
            "色板分组超限或无效",
        )?;
        if let Some(native) = self.native {
            check(
                native
                    .rgb()?
                    .into_iter()
                    .zip(self.rgb)
                    .all(|(a, b)| a.abs_diff(b) <= 1),
                "原始分量与显示颜色不匹配",
            )?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Book {
    pub name: String,
    #[serde(deserialize_with = "entries")]
    pub colors: Vec<Chip>,
}
impl Book {
    pub fn plain(name: &str, colors: &[Rgb]) -> Self {
        Self {
            name: name.into(),
            colors: colors.iter().copied().map(Chip::new).collect(),
        }
    }
    pub fn validate(&self) -> Result<()> {
        check(
            valid_text(&self.name, 96) && !self.name.trim().is_empty(),
            "色板名称不能为空，最长 96 字",
        )?;
        check(self.colors.len() <= MAX_SET, "单本色板最多 2048 色")?;
        for chip in &self.colors {
            chip.validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Catalog {
    #[serde(deserialize_with = "sets")]
    pub sets: Vec<Book>,
    pub active: Option<usize>,
    #[serde(default)]
    pub automatic: bool,
}
impl Catalog {
    pub fn decode(data: &[u8]) -> Result<Self> {
        check(data.len() <= BOOK_BYTES, "色板库文件过大")?;
        let books: Self = serde_json::from_slice(data).map_err(|_| INVALID.to_owned())?;
        check(
            books.total() <= TOTAL && books.active.is_none_or(|i| i < books.sets.len()),
            INVALID,
        )?;
        for (i, book) in books.sets.iter().enumerate() {
            book.validate()?;
            check(
                !books.sets[..i].iter().any(|b| b.name == book.name),
                "色板名称重复",
            )?;
        }
        Ok(books)
    }
    pub fn total(&self) -> usize {
        self.sets.iter().map(|b| b.colors.len()).sum()
    }
    pub fn active(&self) -> Option<&Book> {
        self.sets.get(self.active?)
    }
    fn unique(&self, name: &str) -> String {
        if !self.sets.iter().any(|b| b.name == name) {
            return name.to_owned();
        }
        let prefix: String = name.chars().take(90).collect();
        (2..)
            .map(|n| format!("{prefix} {n}"))
            .find(|v| !self.sets.iter().any(|b| b.name == *v))
            .unwrap()
    }
    pub fn add(&mut self, mut book: Book) -> Result<()> {
        book.name = book.name.trim().into();
        book.validate()?;
        check(self.sets.len() < MAX_BOOKS, "已有 48 本色板，请先整理")?;
        check(
            self.total() + book.colors.len() <= TOTAL,
            "色板库最多 8192 色，请先整理",
        )?;
        book.name = self.unique(&book.name);
        self.active = Some(self.sets.len());
        self.sets.push(book);
        Ok(())
    }
    pub fn push(&mut self, color: Rgb, unique: bool) -> Result<()> {
        let index = self.active.ok_or(INVALID)?;
        if unique && self.sets[index].colors.iter().any(|c| c.rgb == color) {
            return Ok(());
        }
        check(self.total() < TOTAL, "色板库最多 8192 色")?;
        let book = &mut self.sets[index];
        check(book.colors.len() < MAX_SET, "当前色板已满")?;
        book.colors.insert(0, Chip::new(color));
        Ok(())
    }
}

pub(super) struct Library {
    pub data: Arc<Catalog>,
    pub dirty: bool,
    pub loading: bool,
    pub read_error: Option<String>,
    pub due: Option<f64>,
}
impl Default for Library {
    fn default() -> Self {
        // Taking the desk's dock for a frame must not allocate a fresh library.
        static EMPTY: std::sync::OnceLock<Arc<Catalog>> = std::sync::OnceLock::new();
        Self {
            data: EMPTY.get_or_init(Arc::default).clone(),
            dirty: false,
            loading: false,
            due: None,
            read_error: None,
        }
    }
}
impl Library {
    pub fn mutable(&mut self) -> &mut Catalog {
        self.dirty = true;
        Arc::make_mut(&mut self.data)
    }
    pub fn current(&self) -> Option<&Book> {
        self.data.active()
    }
    pub fn colors(&mut self) -> Option<&mut Vec<Chip>> {
        let index = self.data.active?;
        Some(&mut self.mutable().sets[index].colors)
    }
    pub fn append(&mut self, book: Book) -> Result<()> {
        check(!self.loading, "本机色板仍在读取")?;
        Arc::make_mut(&mut self.data).add(book)?;
        self.dirty = true;
        Ok(())
    }
}
