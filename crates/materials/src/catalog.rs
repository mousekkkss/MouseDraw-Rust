use super::{MAX_BOOK, MAX_CARD, Result, new_id};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use unicode_normalization::UnicodeNormalization;

pub fn clean(input: &str) -> String {
    input
        .nfc()
        .map(|c| {
            if c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
                ' '
            } else {
                c
            }
        })
        .take(120)
        .collect::<String>()
        .trim()
        .to_owned()
}
fn norm(text: &str) -> String {
    text.nfkc()
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .trim()
        .to_owned()
}
pub fn tags(text: &str) -> Vec<String> {
    unique_tags(text.split(|c: char| c.is_whitespace() || ",，;；、".contains(c)))
}
pub(crate) fn unique_tags<'a>(list: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    list.map(|s| clean(s).chars().take(36).collect::<String>())
        .filter(|s| !s.is_empty() && seen.insert(norm(s)))
        .take(48)
        .collect()
}
pub(crate) fn valid(id: &str) -> bool {
    (7..=88).contains(&id.len())
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        && !matches!(id, "constructor" | "prototype")
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Image,
    Tip,
    Texture,
    Pattern,
    Paper,
    Frame,
    Brush,
}
impl Kind {
    pub const ALL: [Self; 7] = [
        Self::Image,
        Self::Tip,
        Self::Texture,
        Self::Pattern,
        Self::Paper,
        Self::Frame,
        Self::Brush,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Image => "图像素材",
            Self::Tip => "笔尖图案",
            Self::Texture => "纸张纹理",
            Self::Pattern => "平铺图案",
            Self::Paper => "纸张底色",
            Self::Frame => "版式图像",
            Self::Brush => "本机笔刷",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Meta {
    pub id: String,
    pub name: String,
    pub original: String,
    pub kind: Kind,
    pub category: String,
    pub set: String,
    pub ordinal: u32,
    pub width: u32,
    pub height: u32,
    pub preview_width: u32,
    pub preview_height: u32,
    pub preview_dark: bool,
    pub format: String,
    pub tags: Vec<String>,
    pub sha256: String,
    pub bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_kind: Option<Kind>,
}
impl Meta {
    pub fn brush(id: String, name: String) -> Self {
        Self {
            id,
            name: clean(&name),
            category: Kind::Brush.name().into(),
            kind: Kind::Brush,
            set: "笔刷库".into(),
            width: 300,
            height: 108,
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    Local,
    Stock,
    Brush,
}

#[derive(Clone, Debug)]
pub struct Card {
    pub meta: Meta,
    pub origin: Origin,
    pub added: u64,
    pub title: String,
    pub kind: Kind,
    pub keywords: Vec<String>,
    pub folder: String,
    pub favorite: bool,
    pub hidden: bool,
    pub deleted: bool,
    pub used: u64,
    pub count: u64,
    search: String,
    numbers: Vec<u32>,
    lineage: Vec<String>,
}
impl Card {
    pub fn new(meta: Meta, origin: Origin, added: u64, book: &Book) -> Self {
        let mut card = Self {
            meta,
            origin,
            added,
            title: String::new(),
            kind: Kind::Image,
            keywords: Vec::new(),
            folder: String::new(),
            favorite: false,
            hidden: false,
            deleted: false,
            used: 0,
            count: 0,
            search: String::new(),
            numbers: Vec::new(),
            lineage: Vec::new(),
        };
        card.update(book);
        card
    }
    pub fn id(&self) -> &str {
        &self.meta.id
    }
    pub fn update(&mut self, book: &Book) {
        let m = &self.meta;
        let mark = book.marks.get(&m.id);
        self.title = mark
            .and_then(|q| q.name.clone())
            .unwrap_or_else(|| m.name.clone());
        self.kind = if self.origin == Origin::Brush {
            Kind::Brush
        } else {
            mark.and_then(|s| s.kind)
                .filter(|k| *k != Kind::Brush)
                .unwrap_or(m.kind)
        };
        self.keywords = mark
            .and_then(|q| q.tags.clone())
            .unwrap_or_else(|| m.tags.clone());
        self.folder = mark.and_then(|q| q.folder.clone()).unwrap_or_default();
        self.favorite = mark.is_some_and(|q| q.star);
        self.hidden = mark.is_some_and(|q| q.hidden);
        self.deleted = mark.is_some_and(|q| q.deleted);
        let usage = book.usage.get(&m.id).copied().unwrap_or_default();
        self.used = usage.time;
        self.count = usage.count;
        let mut search = norm(
            &[
                self.title.as_str(),
                &m.name,
                &m.original,
                &m.category,
                self.kind.name(),
                &self.keywords.join(" "),
            ]
            .join(" "),
        );
        self.numbers = search
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|s| s.parse::<u32>().ok())
            .collect();
        self.lineage.clear();
        for folder in book.chain(&self.folder).unwrap_or_default() {
            self.lineage.push(folder.id.clone());
            search.push(' ');
            search.push_str(&norm(&folder.name));
        }
        search.push_str(&format!(
            " {} {} {:03}",
            norm(&m.set),
            norm(&m.id),
            m.ordinal
        ));
        self.search = search;
    }
    pub fn export_meta(&self) -> Meta {
        let mut output = self.meta.clone();
        output.name.clone_from(&self.title);
        output.tags.clone_from(&self.keywords);
        if output.kind != self.kind {
            output.kind = self.kind;
            output.category = self.kind.name().into();
        }
        output
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<Kind>,
    pub star: bool,
    pub hidden: bool,
    pub deleted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub parent: String,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub time: u64,
    pub count: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Book {
    version: u32,
    pub folders: Vec<Folder>,
    pub marks: BTreeMap<String, Mark>,
    #[serde(default)]
    pub usage: BTreeMap<String, Usage>,
    /// Workbench presentation only. Paths and document data have no place here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<serde_json::Value>,
}
impl Default for Book {
    fn default() -> Self {
        Self {
            version: 1,
            folders: Vec::new(),
            marks: BTreeMap::new(),
            usage: BTreeMap::new(),
            layout: None,
        }
    }
}
impl Book {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_BOOK {
            return Err("分类簿超过 4 MiB".into());
        }
        let mut book: Self = serde_json::from_slice(bytes).map_err(|_| "无法解析素材分类簿")?;
        if book.version != 1
            || book.folders.len() > 1024
            || book.marks.len() > MAX_CARD
            || book.usage.len() > MAX_CARD
        {
            return Err("分类簿版本或条目数量不受支持".into());
        }
        let mut ids = BTreeSet::new();
        for f in &mut book.folders {
            f.name = clean(&f.name);
            if !valid(&f.id) || f.name.is_empty() || !ids.insert(f.id.clone()) {
                return Err("文件夹名称或编号不正确".into());
            }
        }
        for f in &mut book.folders {
            if !ids.contains(&f.parent) {
                f.parent.clear();
            }
        }
        for f in &book.folders {
            book.chain(&f.id)?;
        }
        book.marks.retain(|id, m| {
            if !valid(id) {
                return false;
            }
            m.name = m.name.as_deref().map(clean).filter(|n| !n.is_empty());
            m.tags = m
                .tags
                .as_ref()
                .map(|v| unique_tags(v.iter().map(String::as_str)));
            m.folder = m.folder.take().filter(|f| ids.contains(f));
            if m.kind == Some(Kind::Brush) {
                m.kind = None;
            }
            m != &Mark::default()
        });
        book.usage.retain(|k, _| valid(k));
        Ok(book)
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self).map_err(|_| "分类簿编码失败")?;
        Self::decode(&bytes)?;
        Ok(bytes)
    }
    pub fn chain(&self, id: &str) -> Result<Vec<&Folder>> {
        let mut path = Vec::new();
        let mut next = id;
        while !next.is_empty() {
            let f = self
                .folders
                .iter()
                .find(|f| f.id == next)
                .ok_or("找不到上级文件夹")?;
            if path.len() >= 12 || path.contains(&f) {
                return Err("文件夹循环嵌套或超过 12 层".into());
            }
            path.push(f);
            next = &f.parent;
        }
        path.reverse();
        Ok(path)
    }
    pub fn folder(&mut self, id: Option<&str>, parent: &str, name: &str) -> Result<String> {
        let name = clean(name);
        if name.is_empty() {
            return Err("请填写文件夹名称".into());
        }
        let key = id.map_or_else(new_id, |s| Ok(s.to_owned()))?;
        if self
            .folders
            .iter()
            .any(|f| f.parent == parent && f.id != key && norm(&f.name) == norm(&name))
        {
            return Err("已有同名文件夹".into());
        }
        let folder = Folder {
            id: key.clone(),
            name,
            parent: parent.into(),
        };
        let mut working = Self {
            folders: self.folders.clone(),
            ..Self::default()
        };
        if id.is_some() {
            *working
                .folders
                .iter_mut()
                .find(|f| f.id == key)
                .ok_or("文件夹已移除")? = folder;
        } else {
            if working.folders.len() >= 1024 {
                return Err("文件夹数已达上限".into());
            }
            working.folders.push(folder);
        }
        for f in &working.folders {
            working.chain(&f.id)?;
        }
        self.folders = working.folders;
        Ok(key)
    }
    pub fn dissolve(&mut self, id: &str) {
        let Some(pos) = self.folders.iter().position(|f| f.id == id) else {
            return;
        };
        let parent = self.folders.remove(pos).parent;
        for f in &mut self.folders {
            if f.parent == id {
                f.parent.clone_from(&parent);
            }
        }
        for m in self.marks.values_mut() {
            if m.folder.as_deref() == Some(id) {
                m.folder = (!parent.is_empty()).then(|| parent.clone());
            }
        }
    }
    pub fn mark(&mut self, id: &str) -> &mut Mark {
        self.marks.entry(id.to_string()).or_default()
    }
    pub fn remember(&mut self, id: &str, now: u64) {
        let v = self.usage.entry(id.to_string()).or_default();
        v.count = v.count.saturating_add(1);
        v.time = now;
    }
    pub fn merge(&mut self, other: Self) -> Result<()> {
        let mut working = self.clone();
        for f in other.folders {
            if let Some(existing) = working.folders.iter().find(|q| q.id == f.id) {
                if existing != &f {
                    return Err("分类簿包含同编号的不同文件夹，已保留原分类".into());
                }
            } else {
                working.folders.push(f);
            }
        }
        for (id, mut m) in other.marks {
            // An imported catalogue is never a deletion request.
            m.deleted = false;
            working.marks.entry(id).or_insert(m);
        }
        for (id, v) in other.usage {
            let old = working.usage.entry(id).or_default();
            old.time = old.time.max(v.time);
            old.count = old.count.max(v.count);
        }
        *self = Self::decode(&working.encode()?)?;
        Ok(())
    }
}

#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    #[default]
    All,
    Star,
    Recent,
    Local,
    Surface,
    Unfiled,
    Hidden,
    Trash,
    Kind(Kind),
    Folder(String),
}
impl Scope {
    pub fn includes(&self, item: &Card) -> bool {
        if item.deleted { return self == &Self::Trash; }
        if item.hidden {
            return self == &Self::Hidden;
        }
        match self {
            Self::All => true,
            Self::Hidden | Self::Trash => false,
            Self::Star => item.favorite,
            Self::Recent => item.used > 0,
            Self::Local => item.origin == Origin::Local,
            Self::Surface => item.origin != Origin::Brush,
            Self::Kind(Kind::Image) => matches!(item.kind, Kind::Image | Kind::Frame),
            Self::Kind(k) => *k == item.kind,
            Self::Unfiled => item.folder.is_empty(),
            Self::Folder(k) => item.lineage.contains(k),
        }
    }
}
#[derive(Default, Clone, Debug, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sort {
    #[default]
    Featured,
    Title,
    Type,
    Added,
    Used,
    Frequency,
    Pixels,
}
#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Query {
    pub scope: Scope,
    pub text: String,
    pub tags: Vec<String>,
    pub sort: Sort,
    pub reverse: bool,
}
impl Query {
    pub fn select(&self, list: &[Card]) -> Vec<usize> {
        let query = norm(&self.text);
        let words: Vec<_> = query
            .split_whitespace()
            .take(32)
            .map(|s| {
                let number = if s.len() <= 3 {
                    s.parse::<u32>().ok()
                } else {
                    None
                };
                (s, number)
            })
            .collect();
        let mut result: Vec<usize> = list
            .iter()
            .enumerate()
            .filter(|(_, card)| {
                self.scope.includes(card)
                    && words.iter().all(|(s, n)| {
                        n.map_or_else(
                            || card.search.contains(*s),
                            |v| {
                                (words.len() == 1 && card.meta.ordinal == v && v > 0)
                                    || card.numbers.contains(&v)
                            },
                        )
                    })
                    && self.tags.iter().all(|t| card.keywords.contains(t))
            })
            .map(|(i, _)| i)
            .collect();
        let sort = match (&self.scope, self.sort) {
            (Scope::Recent, Sort::Featured) => Sort::Used,
            (Scope::Local, Sort::Featured) => Sort::Added,
            _ => self.sort,
        };
        result.sort_by(|a, b| {
            let (a, b) = (&list[*a], &list[*b]);
            match sort {
                Sort::Featured => std::cmp::Ordering::Equal,
                Sort::Title => a.title.cmp(&b.title),
                Sort::Type => a.kind.cmp(&b.kind),
                Sort::Added => b.added.cmp(&a.added),
                Sort::Used => b.used.cmp(&a.used),
                Sort::Frequency => b.count.cmp(&a.count).then(b.used.cmp(&a.used)),
                Sort::Pixels => (u64::from(b.meta.width) * u64::from(b.meta.height))
                    .cmp(&(u64::from(a.meta.width) * u64::from(a.meta.height))),
            }
        });
        if self.reverse {
            result.reverse();
        }
        result
    }
}
