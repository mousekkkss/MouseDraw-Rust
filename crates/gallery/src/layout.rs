use crate::{Bank, Card, DATA_LIMIT, INVALID, Kind, MAX, Result, Stamp, catalog, io, parent};
use mousedraw_workset::Context;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Debug, PartialEq, Eq, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    #[default]
    Gallery,
    Grid,
    List,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    #[default]
    Time,
    Name,
    Size,
    Kind,
    Manual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Projects,
    Recent,
    Star,
    Folder,
    Assets,
    Samples,
}
impl Mode {
    pub const ALL: [Self; 6] = [
        Self::Projects,
        Self::Recent,
        Self::Star,
        Self::Folder,
        Self::Assets,
        Self::Samples,
    ];
    pub fn label(self) -> &'static str {
        [
            "全部工程",
            "最近打开",
            "我的收藏",
            "文件夹",
            "素材文件",
            "内置示例",
        ][self as usize]
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Before,
    After,
    Stack,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Stack {
    pub id: String,
    pub title: String,
    pub paths: Vec<String>,
}

/// Compatible with a user's explicitly exported gallery.layout.1 record.
/// Only project-relative paths are stored. This module never reads browser
/// profiles or relies on a previous installation.
#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Arrangement {
    pub stacks: Vec<Stack>,
    pub order: Vec<String>,
    pub manual: bool,
}

fn unique(list: &mut Vec<String>, virtual_ids: bool) {
    let mut seen = HashSet::new();
    list.truncate(MAX);
    list.retain(|key| {
        (catalog::validate(key).is_ok() || virtual_ids && stack_id(key)) && seen.insert(key.clone())
    });
}
fn stack_id(key: &str) -> bool {
    key.strip_prefix(":stack/").is_some_and(|s| {
        !s.is_empty()
            && s.len() <= 128
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    })
}

impl Arrangement {
    fn normalize(&mut self) {
        let mut used = HashSet::new();
        let mut ids = HashSet::new();
        self.stacks.retain_mut(|s| {
            if !stack_id(&s.id) || !ids.insert(s.id.clone()) || s.title.len() > 512 {
                return false;
            }
            s.paths.retain(|p| {
                catalog::validate(p).is_ok() && crate::project_file(p) && used.insert(p.clone())
            });
            !s.paths.is_empty()
        });
        unique(&mut self.order, true);
    }
    pub fn stack(&self, id: &str) -> Option<&Stack> {
        self.stacks.iter().find(|s| s.id == id)
    }
    pub fn rename(&mut self, id: &str, title: &str) -> Result<()> {
        let title = title.trim();
        if title.is_empty() || title.len() > 512 {
            return Err(INVALID.into());
        }
        self.stacks
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or(INVALID)?
            .title = title.into();
        Ok(())
    }
    pub fn release(&mut self, id: &str, keys: &[String]) {
        let Some(s) = self.stacks.iter_mut().find(|s| s.id == id) else {
            return;
        };
        let set: HashSet<_> = keys.iter().map(String::as_str).collect();
        let mut moved = Vec::new();
        s.paths.retain(|k| {
            if keys.is_empty() || set.contains(k.as_str()) {
                moved.push(k.clone());
                false
            } else {
                true
            }
        });
        let empty = s.paths.is_empty();
        let moved_set: HashSet<_> = moved.iter().collect();
        self.order.retain(|p| !moved_set.contains(p));
        let pos = self
            .order
            .iter()
            .position(|p| p == id)
            .unwrap_or(self.order.len());
        if empty {
            self.stacks.retain(|s| s.id != id);
            self.order.retain(|p| p != id);
        }
        let at = (pos + usize::from(!empty)).min(self.order.len());
        self.order.splice(at..at, moved);
    }
    pub fn arrange(
        &mut self,
        items: &[Arc<Card>],
        inside: &str,
        moving: &[String],
        target: &str,
        place: Place,
        title: &str,
    ) -> Result<()> {
        let selected: HashSet<_> = moving.iter().map(String::as_str).collect();
        if selected.is_empty() || selected.contains(target) || selected.len() != moving.len() {
            return Err(INVALID.into());
        }
        let at = items.iter().find(|c| c.key == target).ok_or(INVALID)?;
        let mut order = Vec::new();
        let mut found = 0;
        for item in items {
            if selected.contains(item.key.as_str()) {
                if item.kind != Kind::Project
                    && !(place != Place::Stack && item.kind == Kind::Stack)
                {
                    return Err(INVALID.into());
                }
                found += 1;
            } else {
                order.push(item.key.clone());
            }
        }
        if found != moving.len() {
            return Err(INVALID.into());
        }
        let index = order.iter().position(|p| p == target).ok_or(INVALID)?;
        if place == Place::Stack {
            if !inside.is_empty() {
                return Err(INVALID.into());
            }
            if at.kind == Kind::Stack {
                let s = self
                    .stacks
                    .iter_mut()
                    .find(|s| s.id == target)
                    .ok_or(INVALID)?;
                s.paths.extend(moving.iter().cloned());
                return Ok(());
            }
            if at.kind != Kind::Project || title.trim().is_empty() || title.len() > 512 {
                return Err(INVALID.into());
            }
            let mut nonce = [0u8; 16];
            getrandom::fill(&mut nonce).map_err(|_| "堆叠编号生成失败")?;
            let id = format!(":stack/{:032x}", u128::from_le_bytes(nonce));
            let mut paths = vec![target.to_string()];
            paths.extend(moving.iter().cloned());
            self.stacks.push(Stack {
                id: id.clone(),
                title: title.trim().into(),
                paths,
            });
            order[index] = id;
        } else {
            let p = index + usize::from(place == Place::After);
            order.splice(p..p, moving.iter().cloned());
        }
        let dest = if inside.is_empty() {
            self.manual = true;
            &mut self.order
        } else {
            &mut self
                .stacks
                .iter_mut()
                .find(|s| s.id == inside)
                .ok_or(INVALID)?
                .paths
        };
        // Offline members survive a temporary unmount. Only visible cards
        // participate in this edit.
        let visible: HashSet<_> = items.iter().map(|c| c.key.as_str()).collect();
        order.extend(
            dest.iter()
                .filter(|p| !visible.contains(p.as_str()))
                .cloned(),
        );
        *dest = order;
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct State {
    pub layout: Arrangement,
    pub stars: BTreeSet<String>,
    pub recent: Vec<String>,
    pub view: View,
    pub zoom: f32,
    pub sort: Sort,
    pub asc: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            layout: Default::default(),
            stars: Default::default(),
            recent: vec![],
            view: View::Gallery,
            zoom: 1.,
            sort: Sort::Time,
            asc: false,
        }
    }
}
impl State {
    pub fn recent(&mut self, path: &str) {
        if catalog::validate(path).is_err() {
            return;
        }
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.into());
        self.recent.truncate(100);
    }
    pub fn remap(&mut self, src: &str, dst: Option<&str>) {
        self.remap_batch(&[crate::Change {
            from: Some(src.to_owned()),
            to: dst.map(str::to_owned),
        }]);
    }
    /// Apply successful changes from one disk operation against the same
    /// input snapshot. Resolve the closest changed ancestor once per path.
    pub fn remap_batch(&mut self, changes: &[crate::Change]) {
        let table: HashMap<_, _> = changes
            .iter()
            .filter_map(|c| Some((c.from.as_deref()?, c.to.as_deref())))
            .collect();
        if table.is_empty() {
            return;
        }
        let update = |s: &mut String| -> bool {
            let mut candidate = s.as_str();
            while !candidate.is_empty() {
                if let Some(target) = table.get(candidate) {
                    let Some(to) = target else {
                        return false;
                    };
                    let cut = candidate.len();
                    s.replace_range(..cut, to);
                    return true;
                }
                candidate = parent(candidate);
            }
            true
        };
        self.stars = std::mem::take(&mut self.stars)
            .into_iter()
            .filter_map(|mut s| update(&mut s).then_some(s))
            .collect();
        self.recent.retain_mut(update);
        let mut dissolved = HashSet::new();
        self.layout.stacks.retain_mut(|stack| {
            stack.paths.retain_mut(update);
            if stack.paths.is_empty() {
                dissolved.insert(stack.id.clone());
                false
            } else {
                true
            }
        });
        self.layout
            .order
            .retain_mut(|s| !dissolved.contains(s) && update(s));
    }
    fn normalize(&mut self) {
        self.layout.normalize();
        self.stars.retain(|p| catalog::validate(p).is_ok());
        self.recent.truncate(100);
        unique(&mut self.recent, false);
        self.zoom = self.zoom.clamp(0.62, 2.0);
        if self.layout.manual {
            self.sort = Sort::Manual;
        }
    }
    /// Accept a single layout record or a dictionary of selected legacy
    /// organization keys. Never crawl WebView or Electron storage.
    pub fn from_legacy(bytes: &[u8], owner: &str) -> Result<Self> {
        use serde_json::Value;
        if bytes.len() as u64 > DATA_LIMIT {
            return Err(INVALID.into());
        }
        let src: Value = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
        let lookup = |s: &str| -> Option<Value> {
            let v = src.get(format!("md:{s}")).or_else(|| src.get(s))?;
            if let Some(s) = v.as_str() {
                serde_json::from_str(s).ok().or_else(|| Some(v.clone()))
            } else {
                Some(v.clone())
            }
        };
        let data = lookup(&format!("gallery.layout.1:{owner}")).unwrap_or_else(|| src.clone());
        if !data["stacks"].is_array() || !data["order"].is_array() {
            return Err(INVALID.into());
        }
        let mut out = State {
            layout: serde_json::from_value(data).map_err(|_| INVALID)?,
            ..Default::default()
        };
        if let Some(v) = lookup(&format!("recent:{owner}")) {
            out.recent = serde_json::from_value(v).map_err(|_| INVALID)?;
        }
        if let Some(v) = lookup(&format!("stars:{owner}")) {
            out.stars = serde_json::from_value(v).map_err(|_| INVALID)?;
        }
        if let Some(v) = lookup("gallery.zoom").and_then(|v| v.as_f64()) {
            out.zoom = v as f32;
        }
        if let Some(v) = lookup("view") {
            out.view = serde_json::from_value(v).unwrap_or_default();
        }
        out.normalize();
        Ok(out)
    }
    fn path(data: &Path, root: &Path) -> PathBuf {
        let id = Sha256::digest(root.as_os_str().as_encoded_bytes());
        data.join("Gallery").join(format!("{id:x}.json"))
    }
    fn local_bytes(path: &Path) -> Result<Option<Vec<u8>>> {
        let parent = path.parent().ok_or(INVALID)?;
        if !parent.try_exists().map_err(io)? {
            return Ok(None);
        }
        catalog::check_root(parent)?;
        let meta = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io(e)),
        };
        if !meta.is_file() || catalog::linked(&meta) || meta.len() > DATA_LIMIT {
            return Err(INVALID.into());
        }
        let mut bytes = Vec::new();
        fs::File::open(path)
            .map_err(io)?
            .take(DATA_LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(io)?;
        if bytes.len() as u64 > DATA_LIMIT {
            return Err(INVALID.into());
        }
        Ok(Some(bytes))
    }
    fn parse(bytes: &[u8]) -> Result<Self> {
        let mut s: Self = serde_json::from_slice(bytes).map_err(|_| "本机工程库布局无法读取")?;
        s.normalize();
        Ok(s)
    }
    pub fn load(data: &Path, root: &Path) -> Result<Self> {
        if !data.is_absolute() || !root.is_absolute() {
            return Err(INVALID.into());
        }
        let path = Self::path(data, root);
        Self::local_bytes(&path)?
            .as_deref()
            .map(Self::parse)
            .transpose()
            .map(Option::unwrap_or_default)
    }
    fn write_local(path: &Path, bytes: &[u8], exclusive: bool, ctx: &Context) -> Result<()> {
        ctx.checkpoint()?;
        let folder = path.parent().ok_or(INVALID)?;
        catalog::check_root(folder)?;
        if let Ok(meta) = fs::symlink_metadata(path)
            && (!meta.is_file() || catalog::linked(&meta) || meta.len() > DATA_LIMIT)
        {
            return Err(INVALID.into());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(folder).map_err(io)?;
        tmp.write_all(bytes).map_err(io)?;
        tmp.as_file().sync_all().map_err(io)?;
        ctx.checkpoint()?;
        if exclusive {
            tmp.persist_noclobber(path).map_err(|e| io(e.error))?;
        } else {
            tmp.persist(path).map_err(|e| io(e.error))?;
        }
        Ok(())
    }
    fn preserve(path: &Path, bytes: &[u8], ctx: &Context) -> Result<()> {
        let hash = Sha256::digest(bytes);
        let target = path.with_extension(format!("damaged-{hash:x}.json"));
        if let Some(original) = Self::local_bytes(&target)? {
            if original == bytes {
                return Ok(());
            }
            return Err("无法安全保留原来的整理记录".into());
        }
        Self::write_local(&target, bytes, true, ctx)
    }
    /// Read the main record first. Keep malformed files byte-for-byte in the
    /// app's private folder before using the last complete recovery copy.
    /// A failed backup keeps the library usable with read-only preferences.
    pub fn recover(data: &Path, root: &Path, ctx: &Context) -> Result<(Self, Option<String>)> {
        if !data.is_absolute() || !root.is_absolute() {
            return Err(INVALID.into());
        }
        ctx.checkpoint()?;
        let path = Self::path(data, root);
        let mirror = path.with_extension("recovery.json");
        let mut damaged = false;
        if let Some(bytes) = Self::local_bytes(&path)? {
            if let Ok(state) = Self::parse(&bytes) {
                return Ok((state, None));
            }
            Self::preserve(&path, &bytes, ctx)?;
            damaged = true;
        }
        ctx.checkpoint()?;
        if let Some(bytes) = Self::local_bytes(&mirror)? {
            if let Ok(state) = Self::parse(&bytes) {
                Self::write_local(&path, &bytes, false, ctx)?;
                return Ok((state, Some("已从本机备份恢复工程库布局".into())));
            }
            Self::preserve(&mirror, &bytes, ctx)?;
            damaged = true;
        }
        let note = damaged.then(|| "已保留损坏的整理记录，暂用默认布局".into());
        Ok((Self::default(), note))
    }
    pub fn store(&self, data: &Path, root: &Path, ctx: &Context) -> Result<()> {
        if !data.is_absolute() || !root.is_absolute() {
            return Err(INVALID.into());
        }
        let path = Self::path(data, root);
        let folder = path.parent().ok_or(INVALID)?;
        fs::create_dir_all(data).map_err(io)?;
        catalog::check_root(data)?;
        fs::create_dir_all(folder).map_err(io)?;
        catalog::check_root(folder)?;
        let bytes = serde_json::to_vec(self).map_err(|_| INVALID)?;
        if bytes.len() as u64 > DATA_LIMIT {
            return Err(INVALID.into());
        }
        Self::write_local(&path, &bytes, false, ctx)?;
        Self::write_local(&path.with_extension("recovery.json"), &bytes, false, ctx)
            .map_err(|e| format!("已保存布局，备份未更新，{e}"))
    }
}

#[derive(Clone, Default)]
pub struct Query {
    pub mode: Mode,
    pub folder: String,
    pub inside: String,
    pub search: String,
}
impl Query {
    pub fn organized(&self) -> bool {
        self.mode == Mode::Projects && self.search.trim().is_empty()
    }
}

#[derive(Default)]
pub struct Page {
    pub counts: [usize; 6],
    pub items: Vec<Arc<Card>>,
    pub eligible: usize,
}

fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    while !a.is_empty() && !b.is_empty() {
        if a[0].is_ascii_digit() && b[0].is_ascii_digit() {
            let split = |x: &[u8]| {
                x.iter()
                    .position(|n| !n.is_ascii_digit())
                    .unwrap_or(x.len())
            };
            let (an, ar) = a.split_at(split(a));
            let (bn, br) = b.split_at(split(b));
            let trim = |x: &[u8]| x.iter().position(|&n| n != b'0').unwrap_or(x.len());
            let (an, bn) = (&an[trim(an)..], &bn[trim(bn)..]);
            let ord = an.len().cmp(&bn.len()).then_with(|| an.cmp(bn));
            if !ord.is_eq() {
                return ord;
            }
            a = ar;
            b = br;
        } else {
            let ord = a[0].to_ascii_lowercase().cmp(&b[0].to_ascii_lowercase());
            if !ord.is_eq() {
                return ord;
            }
            a = &a[1..];
            b = &b[1..];
        }
    }
    a.len().cmp(&b.len())
}

pub fn select(bank: &Bank, state: &State, q: &Query, ctx: &Context) -> Result<Page> {
    let mut page = Page::default();
    let needle = q.search.trim().to_lowercase();
    let organized = q.organized();
    let mut used = HashSet::new();
    if organized {
        for group in &state.layout.stacks {
            ctx.checkpoint()?;
            let members: Vec<_> = group
                .paths
                .iter()
                .filter_map(|p| bank.entries.get(p))
                .filter(|c| c.kind == Kind::Project && used.insert(c.path.clone()))
                .cloned()
                .collect();
            if members.is_empty() {
                continue;
            }
            if !q.inside.is_empty() {
                if q.inside == group.id {
                    page.items = members;
                }
                continue;
            }
            let bytes = members
                .iter()
                .map(|m| m.bytes)
                .fold(0u64, u64::saturating_add);
            let time = members.iter().map(|m| m.time).max().unwrap_or(0);
            page.items.push(Arc::new(Card {
                key: group.id.clone(),
                path: group.id.clone(),
                title: group.title.clone(),
                kind: Kind::Stack,
                bytes,
                time,
                stamp: Stamp::default(),
                members,
            }));
        }
    }
    for (i, c) in bank.entries.values().enumerate() {
        if i % 512 == 0 {
            ctx.checkpoint()?;
        }
        let project = c.kind == Kind::Project;
        let folder = parent(&c.path) == q.folder;
        let star = state.stars.contains(&c.path);
        let asset = !project && c.kind != Kind::Folder;
        let flags = [project, false, star, folder, asset, false];
        for (n, hit) in page.counts.iter_mut().zip(flags) {
            *n += usize::from(hit);
        }
        let hit = if !needle.is_empty() {
            c.path.to_lowercase().contains(&needle)
        } else if organized {
            q.inside.is_empty() && project && !used.contains(c.path.as_str())
        } else {
            flags[q.mode as usize]
        };
        if hit {
            page.items.push(c.clone());
        }
    }
    let recent: Vec<_> = state
        .recent
        .iter()
        .filter_map(|key| bank.entries.get(key))
        .cloned()
        .collect();
    page.counts[1] = recent.len();
    page.counts[5] = crate::STUDIES.len();
    if needle.is_empty() && q.mode == Mode::Recent {
        page.items = recent;
    } else if needle.is_empty() && q.mode == Mode::Samples {
        page.items = (0..crate::STUDIES.len()).map(Card::study).collect();
    } else if organized && (!q.inside.is_empty() || state.sort == Sort::Manual) {
        if q.inside.is_empty() {
            let rank: HashMap<_, _> = state
                .layout
                .order
                .iter()
                .enumerate()
                .map(|(i, k)| (k.as_str(), i))
                .collect();
            page.items
                .sort_by_key(|c| rank.get(c.key.as_str()).copied().unwrap_or(usize::MAX));
        }
    } else {
        let by = state.sort;
        let asc = state.asc && by != Sort::Manual;
        page.items.sort_by(|a, b| {
            if (a.kind == Kind::Folder) != (b.kind == Kind::Folder) {
                return (b.kind == Kind::Folder).cmp(&(a.kind == Kind::Folder));
            }
            let cmp = match by {
                Sort::Time | Sort::Manual => a.time.cmp(&b.time),
                Sort::Name => natural(&a.title, &b.title),
                Sort::Size => a.bytes.cmp(&b.bytes),
                Sort::Kind => natural(&a.label(), &b.label()),
            };
            (if asc { cmp } else { cmp.reverse() }).then_with(|| natural(&a.key, &b.key))
        });
    }
    ctx.checkpoint()?;
    page.eligible = page
        .items
        .iter()
        .filter(|c| c.kind == Kind::Project)
        .count();
    Ok(page)
}

#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub columns: usize,
    pub width: f32,
    pub thumb: f32,
    pub height: f32,
    pub gap: f32,
}
impl Metrics {
    pub fn new(width: f32, screen: f32, grid: bool, touch: bool, zoom: f32) -> Self {
        let gap = if !grid {
            2.
        } else if screen < 920. {
            10.
        } else {
            16.
        };
        let base = if touch {
            (screen * 0.157).clamp(170., 246.)
        } else {
            (screen * 0.17).clamp(if screen < 756. { 138. } else { 161. }, 252.)
        };
        let min = (base * zoom.clamp(0.62, 2.)).max(if touch { 142. } else { 128. });
        let columns = if grid {
            ((width + gap) / (min + gap)).floor().max(1.) as usize
        } else {
            1
        };
        let width = ((width + gap) / columns as f32 - gap).max(1.);
        let thumb = if grid {
            ((width - 2.) / 1.42).floor().max(56.)
        } else {
            0.
        };
        Self {
            columns,
            width,
            thumb,
            height: thumb + if touch { 68. } else { 60. },
            gap,
        }
    }
    pub fn pitch(self) -> f32 {
        self.height + self.gap
    }
    pub fn extent(self, n: usize) -> f32 {
        (n.div_ceil(self.columns) as f32 * self.pitch() - self.gap).max(0.)
    }
    pub fn visible(self, n: usize, top: f32, height: f32) -> std::ops::Range<usize> {
        let a = ((top.max(0.) / self.pitch()) as usize).saturating_sub(2);
        let b = ((top.max(0.) + height.max(0.)) / self.pitch()).ceil() as usize;
        (a * self.columns).min(n)..((b + 3) * self.columns).min(n)
    }
}
