//! Brush files are read on the device. No part of the catalogue has a network endpoint.
use crate::{
    Request,
    desk::{Desk, slot},
};
use mousedraw_brushio::{MAX_FILE_BYTES, Preset};
use mousedraw_canvas::{Brush, Depth, Document, Editor, InkPoint, StrokeSpec, Tool, rgba8};
use mousedraw_ink::{Curve, DualTip, TipShape};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender},
};
mod editor;
mod feel;
mod migration;
mod picker;
mod preparation;
mod scratch;
#[cfg(test)]
mod file_wake;
pub(crate) use scratch::{FLASH_MEMORY, flash_sample};
use egui::{Color32, RichText, Sense, TextureHandle, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

type Result<T> = std::result::Result<T, String>;
const CUSTOM: &str = "MouseDraw-native-brush-1";
#[derive(Clone, Serialize, Deserialize)]
struct LocalBrush {
    format: String,
    preset: Preset,
}
#[derive(Clone)]
struct Item {
    key: String,
    preset: Preset,
    original: Option<PathBuf>,
}
enum Job {
    Load(PathBuf),
    Import(PathBuf),
    Migration(PathBuf),
    Merge(Box<mousedraw_brushio::migration::Migration>),
    Save(u64, Box<Preset>),
    Export(PathBuf, Box<Preset>),
    Copy(PathBuf, PathBuf, String),
}
enum Reply {
    Loaded(Vec<Item>, bool),
    Saved(u64, Result<Vec<Item>>),
    Written(PathBuf),
    Error(String),
    Preview(Box<mousedraw_brushio::migration::Migration>),
    Merged(Box<(Vec<Item>, Choices)>),
    Done,
}
#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    pub active: [String; 3],
    pub stars: BTreeSet<String>,
    pub recent: [VecDeque<String>; 3],
    pub tuning: [BTreeMap<String, Brush>; 3],
    suspended: [BTreeMap<String, feel::Suspended>; 3],
    pub names: BTreeMap<String, String>,
    pub groups: BTreeMap<String, String>,
    pub hidden: BTreeSet<String>,
}
pub struct Catalogue {
    items: Vec<Item>,
    pub choices: Choices,
    query: String,
    category: usize,
    tx: SyncSender<Job>,
    rx: Receiver<Reply>,
    pending: usize,
    pub import_next: bool,
    save_next: Option<Job>,
    pub migration_next: bool,
    migration: Option<Box<mousedraw_brushio::migration::Migration>>,
    pub status: String,
    pub name: String,
    tab: usize,
    preview: scratch::Preview,
    binding: picker::Binding,
    preparation: preparation::Selection,
    draft: Option<feel::Draft>,
    temporary: [Option<String>; 3],
    temporary_settings: [Option<Box<feel::Suspended>>; 3],
    session: u64,
    curve_key: usize,
    curve_drag: Option<usize>,
    pub pen_open: bool,
    pub studio: bool,
    search: bool,
    pub pinned: bool,
    group_name: String,
    pub title: [String; 3],
}
fn raw_preset(name: &str, brush: Brush) -> Preset {
    Preset {
        name: name.to_string(),
        group: Some("基础".into()),
        brush,
        warnings: Vec::new(),
        eraser: None,
        smudge: None,
        prbr_tools: None,
        smudge_drag: None,
        inactive_pressure: None,
        inactive_material: None,
    }
}
fn builtins() -> Vec<Item> {
    // Procedural heads. Imported texture data always stays in the application directory.
    let choices = [
        raw_preset("G 笔", Brush::studio_default(Tool::Brush)),
        raw_preset(
            "软圆笔",
            Brush {
                size: 72.,
                hardness: 0.10,
                flow: 0.36,
                pressure_opacity: true,
                ..Brush::default()
            },
        ),
        raw_preset(
            "扁头马克笔",
            Brush {
                size: 126.,
                hardness: 0.98,
                shape: TipShape::Rectangle,
                ratio: 0.32,
                angle: 0.48,
                spacing: 0.045,
                pressure_size: false,
                opacity: 0.76,
                ..Brush::default()
            },
        ),
        raw_preset(
            "细线笔",
            Brush {
                size: 8.,
                hardness: 0.98,
                stabilization: 0.36,
                minimum_size: 0.06,
                taper_end: 24.,
                ..Brush::default()
            },
        ),
        raw_preset(
            "颗粒铅笔",
            Brush {
                size: 16.,
                shape: mousedraw_ink::Program::Grain.shape(),
                opacity: 0.90,
                pressure_opacity: true,
                tilt: true,
                ..Brush::default()
            },
        ),
        raw_preset(
            "喷枪",
            Brush {
                size: 128.,
                hardness: 0.,
                flow: 0.05,
                airbrush_hz: 36.,
                pressure_opacity: true,
                ..Brush::default()
            },
        ),
        raw_preset(
            "湿混画笔",
            Brush {
                size: 64.,
                hardness: 0.55,
                color_pickup: 0.65,
                wetness: 0.60,
                dilution: 0.24,
                drag: 0.45,
                ..Brush::default()
            },
        ),
        raw_preset("硬橡皮", Brush::studio_default(Tool::Eraser)),
        raw_preset("柔边涂抹", Brush::studio_default(Tool::Smudge)),
    ];
    choices
        .into_iter()
        .enumerate()
        .map(|(i, preset)| Item {
            key: format!("base-{i}"),
            preset,
            original: None,
        })
        .collect()
}
pub fn brush_extension(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "prbr" | "przp" | "abr" | "mdbrush" | "sut" | "sutg" | "tool" | "json"
    )
}
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or("没有目标目录")?)
        .map_err(|e| e.to_string())?;
    file.write_all(bytes)
        .and_then(|_| file.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}
fn read_source(path: &Path) -> Result<Vec<u8>> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    use std::io::Read;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err("笔刷文件超过读取上限".into());
    }
    Ok(bytes)
}
// The key recorded at import is the identity of an entire brush pack.
fn original_bytes(source: &Path, key: &str) -> Result<Vec<u8>> {
    let (expected, _) = key.split_once('-').ok_or("原始笔刷缺少校验信息")?;
    let bytes = read_source(source)?;
    if expected != format!("{:x}", Sha256::digest(&bytes)) {
        return Err("本机笔刷原件已改变，请重新选择原件。已有导出文件保持不变。".into());
    }
    Ok(bytes)
}

fn cache_source(dir: &Path, path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::{Read,Write};
    // Repeated imports only need a bounded comparison. Never replace an
    // unexpected file or follow a link as an implicit export destination.
    let verify = || -> Result<()> {
        let mismatch = "同名笔刷缓存与原件不符，已保留现有文件。请移出冲突文件后重新导入。";
        let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.len() != bytes.len() as u64 {
            return Err(mismatch.into());
        }
        let mut file = fs::File::open(path).map_err(|e|e.to_string())?;
        let mut block = [0;16384];
        for chunk in bytes.chunks(block.len()) {
            file.read_exact(&mut block[..chunk.len()]).map_err(|e|e.to_string())?;
            if &block[..chunk.len()] != chunk { return Err(mismatch.into()); }
        }
        if file.read(&mut block[..1]).map_err(|e|e.to_string())? != 0 { return Err(mismatch.into()); }
        Ok(())
    };
    if path.try_exists().map_err(|e|e.to_string())? { return verify(); }
    fs::create_dir_all(dir).map_err(|e|e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e|e.to_string())?;
    temp.write_all(bytes).and_then(|_|temp.as_file().sync_all()).map_err(|e|e.to_string())?;
    match temp.persist_noclobber(path) {
        Ok(_) => Ok(()),
        Err(err) if err.error.kind() == std::io::ErrorKind::AlreadyExists => verify(),
        Err(err) => Err(err.error.to_string()),
    }
}

fn unpack(dir: &Path, name: &str, bytes: &[u8], copy: bool) -> Result<Vec<Item>> {
    let ext = name
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "prbr"
            | "przp"
            | "abr"
            | "mdbrush"
            | "json"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "sut"
            | "sutg"
            | "tool"
    ) {
        return Err("无法确定笔刷格式".into());
    }
    let hash = format!("{:x}", Sha256::digest(bytes));
    let target = if copy {
        dir.join(format!("{hash}.{ext}"))
    } else {
        let leaf = Path::new(name).file_name().ok_or("无效的笔刷文件名")?;
        let stem = Path::new(leaf).file_stem().and_then(|s|s.to_str()).unwrap_or("");
        if stem.len() == 64 && stem.bytes().all(|c|c.is_ascii_hexdigit())
            && !stem.eq_ignore_ascii_case(&hash)
        {
            return Err("本机笔刷缓存校验失败，已跳过该文件".into());
        }
        dir.join(leaf)
    };
    let presets = if ext == "mdbrush"
        && bytes.starts_with(b"{\"format\":\"MouseDraw-native-brush-1\"")
    {
        let mut local: LocalBrush = serde_json::from_slice(bytes).map_err(|_| "损坏的本地笔刷")?;
        if local.format != CUSTOM || local.preset.name.chars().count() > 96 {
            return Err("无法识别的笔刷版本".into());
        }
        local.preset.brush = local.preset.brush.normalized();
        if let Some(tools) = &mut local.preset.prbr_tools {
            for tool in tools.iter_mut() {
                *tool = tool.normalized();
            }
        }
        local.preset.smudge_drag=local.preset.smudge_drag.map(|n|n.clamp(0.,1.));
        local.preset.inactive_pressure=local.preset.inactive_pressure.map(|p|p.normalized());
        vec![local.preset]
    } else {
        mousedraw_brushio::import(name, bytes)?
    };
    if copy { cache_source(dir,&target,bytes)?; }
    Ok(presets
        .into_iter()
        .enumerate()
        .map(|(index, preset)| Item {
            key: format!("{hash}-{index}"),
            preset,
            original: Some(target.clone()),
        })
        .collect())
}
struct BoundedBrush {
    data: Vec<u8>,
    limit: usize,
    full: bool,
}

impl std::io::Write for BoundedBrush {
    fn write(&mut self, block: &[u8]) -> std::io::Result<usize> {
        let room = self.limit - self.data.len();
        if block.len() > room {
            self.full = true;
            return Err(std::io::Error::other("brush limit"));
        }
        if self.data.capacity() - self.data.len() < block.len() {
            let more = self.data.len().max(16 * 1024).max(block.len()).min(room);
            self.data.try_reserve_exact(more).map_err(|_| std::io::Error::other("笔刷保存内存不足"))?;
        }
        self.data.extend_from_slice(block);
        Ok(block.len())
    }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}

fn encode(preset: Preset) -> Result<Vec<u8>> {
    encode_with_limit(preset,MAX_FILE_BYTES)
}

fn encode_with_limit(preset: Preset, limit: usize) -> Result<Vec<u8>> {
    let mut out = BoundedBrush { data: Vec::new(), limit, full: false };
    let model = LocalBrush { format: CUSTOM.into(), preset };
    // Shared frames expand independently in JSON. Stop the serializer as
    // soon as the next token cannot fit, before creating the output file.
    if let Err(error) = serde_json::to_writer(&mut out,&model) {
        if out.full { return Err("笔刷纹理数据过大，请缩小后再保存".into()); }
        return Err(error.to_string());
    }
    Ok(out.data)
}
fn worker(data: PathBuf, input: Receiver<Job>, output: SyncSender<Reply>, wake: crate::wake::Wake) {
    struct OnDisconnect(crate::wake::Wake);
    impl Drop for OnDisconnect {
        fn drop(&mut self) { self.0.notify(); }
    }
    // Locals drop in reverse order. Close both channels before waking the
    // desk, even on unwind, so it can actually observe the disconnection.
    let signal = OnDisconnect(wake);
    let (job, reply) = (input, output);
    // A directory can fill the three-slot queue before it reaches Done.
    // Publish first, then let the native latch coalesce the notifications.
    let publish = |packet| reply.send(packet).map(|()| signal.0.notify());
    let dir = data.join("brushes");
    let process = |request: Job| -> Result<Reply> {
        match request {
            Job::Migration(source) => {
                let res = if source.is_dir() {
                    mousedraw_brushio::migration::directory(&source)
                } else {
                    mousedraw_brushio::migration::backup(&read_source(&source)?)
                }?;
                Ok(Reply::Preview(Box::new(res)))
            }
            Job::Merge(m) => Ok(Reply::Merged(Box::new(migration::merge(&dir, *m)?))),
            Job::Load(folder) => {
                if folder.is_dir() {
                    let entries = fs::read_dir(folder).map_err(|e| e.to_string())?;
                    for entry in entries.flatten() {
                        if !entry.file_type().is_ok_and(|t| t.is_file()) {
                            continue;
                        }
                        let path = entry.path();
                        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                            continue;
                        };
                        let result =
                            read_source(&path).and_then(|bytes| unpack(&dir, name, &bytes, false));
                        let packet = match result {
                            Ok(items) => Reply::Loaded(items, false),
                            Err(e) => Reply::Error(e),
                        };
                        if publish(packet).is_err() {
                            break;
                        }
                    }
                }
                Ok(Reply::Done)
            }
            Job::Import(source) => {
                let name = source
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or("笔刷文件名无效")?;
                let bytes = read_source(&source)?;
                Ok(Reply::Loaded(unpack(&dir, name, &bytes, true)?, true))
            }
            Job::Save(session, preset) => Ok(Reply::Saved(
                session,
                encode(*preset).and_then(|bytes| unpack(&dir, "new.mdbrush", &bytes, true)),
            )),
            Job::Export(path, preset) => {
                atomic_write(&path, &encode(*preset)?)?;
                Ok(Reply::Written(path))
            }
            Job::Copy(source, path, key) => {
                let bytes = original_bytes(&source, &key)?;
                if source != path {
                    atomic_write(&path, &bytes)?;
                }
                Ok(Reply::Written(path))
            }
        }
    };
    for request in job {
        let result = process(request);
        if !matches!(result, Ok(Reply::Done))
            && publish(result.unwrap_or_else(Reply::Error)).is_err()
        {
            break;
        }
        if publish(Reply::Done).is_err() {
            break;
        }
    }
}
impl Catalogue {
    #[cfg(test)]
    pub(crate) fn select_tab(&mut self, tab: usize) {
        self.tab = tab;
    }
    pub(crate) fn option_strip(&mut self, ui: &Ui, brush: &Brush, r: egui::Rect) {
        self.preview.strip(ui, "toolbar", brush, r);
    }
    #[cfg(test)]
    pub fn new(path: &Path) -> Self {
        Self::with_wake(path, Default::default())
    }
    pub(crate) fn with_wake(path: &Path, wake: crate::wake::Wake) -> Self {
        let (tx, job) = mpsc::sync_channel(32);
        let (reply, rx) = mpsc::sync_channel(3);
        let dir = path.to_path_buf();
        let ok = std::thread::Builder::new()
            .name("brush-files".into())
            .spawn(move || worker(dir, job, reply, wake))
            .is_ok();
        let load = ok && path.is_absolute() && tx.try_send(Job::Load(path.join("brushes"))).is_ok();
        let items = builtins();
        Self {
            items,
            choices: Choices {
                active: ["base-0".into(), "base-7".into(), "base-8".into()],
                ..Default::default()
            },
            query: String::new(),
            category: 2,
            tx,
            rx,
            pending: load as usize,
            preparation: Default::default(),
            import_next: false,
            save_next: None,
            migration_next: false,
            migration: None,
            status: String::new(),
            name: "G 笔".into(),
            tab: 0,
            preview: Default::default(),
            binding: Default::default(),
            draft: None,
            temporary: Default::default(),
            temporary_settings: Default::default(),
            session: 0,
            curve_key: 0,
            curve_drag: None,
            pen_open: false,
            studio: false,
            search: false,
            pinned: false,
            group_name: String::new(),
            title: ["G 笔".into(), "硬橡皮".into(), "柔边涂抹".into()],
        }
    }
    pub fn reset_graphics(&mut self) {
        self.preview.reset();
    }
    fn post(&mut self, job: Job) {
        match self.tx.try_send(job) {
            Ok(()) => {
                self.pending += 1;
                self.status = "正在处理笔刷…".into();
            }
            Err(_) => self.status = "笔刷队列繁忙，请稍后再试".into(),
        }
    }
    pub fn import(&mut self, path: PathBuf) {
        self.import_next = false;
        self.post(Job::Import(path));
    }
    pub fn exporting(&self) -> bool {
        self.save_next.is_some()
    }
    pub fn export_to(&mut self, path: Option<PathBuf>) {
        let job = self.save_next.take();
        if let Some(to) = path {
            match job {
                Some(Job::Copy(from, _, key)) => self.post(Job::Copy(from, to, key)),
                Some(Job::Export(_, p)) => self.post(Job::Export(to, p)),
                _ => {}
            }
        }
    }
    // Preserve the independent pull of the other tool, including any
    // remembered changes, without embedding the originating file path.
    fn copy_as(&self, title:&str, brush:Brush, key:&str, tool:Tool)->Preset {
        let mut result=raw_preset(title,brush);
        if let Some(source)=self.items.iter().find(|p|p.key==key) {
            result.inherit_drag(&source.preset,tool);
            result.prbr_tools = source.preset.prbr_tools.clone();
            result.inactive_material = source.preset.inactive_material.clone();
            if tool == Tool::Brush {
                picker::inherit_tool_metadata(&mut result, &source.preset);
            }
            if tool==Tool::Smudge {
                if let Some(saved)=self.choices.tuning[slot(Tool::Brush)].get(key) {
                    result.smudge_drag.get_or_insert(result.brush.drag);
                    result.brush.drag=saved.drag;
                }
            } else if let Some(saved)=self.choices.tuning[slot(Tool::Smudge)].get(key) {
                result.smudge_drag=Some(saved.drag);
                result.brush.smudge_strength=saved.smudge_strength;
                result.brush.set_smudge_flow(saved.smudge_flow());
                result.brush.smudge_blur=saved.smudge_blur;
                result.brush.sample_lower=saved.sample_lower;
            }
        }
        result
    }
    pub(super) fn restore(&mut self, tool: Tool) -> Option<Brush> {
        let index = slot(tool);
        let id = &self.choices.active[index];
        let p = self.items.iter().find(|p| p.key == *id)?;
        self.temporary[index] = None;
        self.temporary_settings[index] = None;
        self.title[index] = self.choices.names.get(id).unwrap_or(&p.preset.name).clone();
        let mut brush = p.preset.for_tool(tool);
        if let Some(saved) = self.choices.tuning[index].get(id) {
            brush = saved.clone().with_resources_from(&brush).normalized();
        }
        Some(brush)
    }
    pub(super) fn remember(&mut self, tool: Tool, brush: &Brush) {
        let index = slot(tool);
        let id = &self.choices.active[index];
        if self.temporary[index].as_ref() == Some(id) || !self.items.iter().any(|i| i.key == *id) {
            return;
        }
        self.choices.tuning[index].insert(id.clone(), brush.style_only());
    }
    fn choose(&mut self, id: &str, tool: Tool) -> Option<Brush> {
        let p = self.items.iter().find(|v| v.key == id)?;
        let index = slot(tool);
        self.preparation = Default::default();
        self.status = p.preset.warnings.join(" · ");
        let old = std::mem::replace(&mut self.choices.active[index], id.into());
        let recent = &mut self.choices.recent[index];
        recent.retain(|v| *v != old && v != id);
        if old != id {
            recent.push_front(old);
        }
        recent.push_front(id.into());
        recent.truncate(24);
        let value = self.restore(tool);
        self.name = self.title[index].clone();
        value
    }
    pub fn busy(&self) -> bool {
        self.pending > 0
    }
    pub(crate) fn action_images(&self, recipe: &mousedraw_actions::Recipe, working: &[Brush])
        -> mousedraw_actions::LocalImages
    {
        let mut images = mousedraw_actions::LocalImages::default();
        if mousedraw_actions::LocalImages::needs(recipe) {
            for item in &self.items {
                if !self.choices.hidden.contains(&item.key) {
                    images.add_brush(&item.preset.brush);
                }
            }
            // The worker consumes recent working brushes first.
            for brush in working { images.add_brush(brush); }
        }
        images
    }
    pub(crate) fn has_material_pack(&self, hash: &str) -> bool {
        self.items.iter().any(|v| v.key.split_once('-').is_some_and(|(key, _)| key == hash))
    }
    pub(crate) fn material_brushes(&self) -> Vec<(String, String, Brush)> {
        self.items
            .iter()
            .filter(|v| !self.choices.hidden.contains(&v.key))
            .map(|v| {
                let title = self
                    .choices
                    .names
                    .get(&v.key)
                    .unwrap_or(&v.preset.name)
                    .clone();
                let mut b = v.preset.for_tool(Tool::Brush);
                if let Some(brush) = self.choices.tuning[0].get(&v.key) {
                    b = brush.clone().with_resources_from(&b).normalized();
                }
                (v.key.clone(), title, b)
            })
            .collect()
    }
    pub(crate) fn use_material_brush(&mut self, key: &str, tool: Tool) -> Option<Brush> {
        if self.choices.hidden.contains(key) {
            return None;
        }
        self.choose(key, tool)
    }

    /// Copy a working brush into a different slot. Textures are immutable,
    /// but both live controls and disabled editor settings belong to the slot.
    pub(crate) fn copy_to_tool(&mut self, from: Tool, to: Tool, brushes: &mut [Brush; 3]) -> bool {
        let (source, target) = (slot(from), slot(to));
        let key = self.choices.active[source].clone();
        if source == target {
            return true;
        }
        if self.choices.hidden.contains(&key) || !self.items.iter().any(|item| item.key == key) {
            return false;
        }
        self.remember(from, &brushes[source]);
        self.remember(to, &brushes[target]);
        if self.choose(&key, to).is_none() {
            return false;
        }
        brushes[target] = brushes[source].clone();
        self.title[target] = self.title[source].clone();
        self.name = self.title[target].clone();
        if self.temporary[source].as_ref() == Some(&key) {
            // "Use once" must not become a permanent edit in the other slot.
            self.temporary[target] = Some(key);
            self.temporary_settings[target] = self.temporary_settings[source].clone();
        } else {
            if let Some(saved) = self.choices.suspended[source].get(&key).cloned() {
                self.choices.suspended[target].insert(key, saved);
            } else {
                self.choices.suspended[target].remove(&key);
            }
            self.remember(to, &brushes[target]);
        }
        true
    }
}
#[test]
fn copying_a_trial_preserves_prior_tuning_and_only_temporarily_shares_the_name() {
    let mut cat = Catalogue::new(Path::new(""));
    let (source, target) = (Tool::Brush, Tool::Eraser);
    let (a, b) = (slot(source), slot(target));
    let mut brushes = [source, target, Tool::Smudge].map(|tool| cat.restore(tool).unwrap());
    let key = cat.choices.active[a].clone();
    brushes[b] = cat.choose(&key, target).unwrap();
    brushes[b].size = 71.;
    cat.remember(target, &brushes[b]);
    let original = cat.title[a].clone();
    cat.studio = true;
    let mut draft = cat.begin_draft(source, &brushes[a]);
    draft.value.name = "临时试用".to_owned();
    draft.value.brush.size = 156.;
    draft.value.brush.pressure_size = false;
    draft.value.brush.dynamics.size = Curve(vec![[0., 0.22], [1., 0.94]]);
    brushes[a] = cat.apply_draft(&draft, true).unwrap();
    cat.studio = false;
    assert!(cat.copy_to_tool(source, target, &mut brushes));
    assert_eq!(cat.title[b], "临时试用");
    assert_eq!(brushes[b].size, 156.);
    assert!(cat.temporary_settings[b].is_some());
    brushes[b].size = 99.;
    cat.remember(target, &brushes[b]);
    assert_eq!(cat.choices.tuning[b][&key].size, 71.);
    cat.choose("base-1", target).unwrap();
    assert_eq!(cat.choose(&key, target).unwrap().size, 71.);
    assert_eq!(cat.title[b], original);
    assert!(cat.temporary_settings[b].is_none());
    assert_eq!(cat.title[a], "临时试用");
    assert_eq!(brushes[a].size, 156.);
}

impl Desk {
    pub fn step_brush(&mut self, step: i32) {
        let cat = &mut self.catalogue;
        let index = slot(self.tool);
        let active = &cat.choices.active[index];
        let Some(start) = cat.items.iter().position(|p| p.key == *active) else {
            return;
        };
        for n in 1..=cat.items.len() {
            let i = (start as i32 + step * n as i32).rem_euclid(cat.items.len() as i32) as usize;
            let key = cat.items[i].key.clone();
            if cat.choices.hidden.contains(&key) {
                continue;
            }
            cat.remember(self.tool, &self.brushes[index]);
            if let Some(b) = cat.choose(&key, self.tool) {
                self.brushes[index] = b;
            }
            break;
        }
    }
    pub fn last_brush(&mut self) {
        let index = slot(self.tool);
        self.catalogue.remember(self.tool, &self.brushes[index]);
        let cat = &self.catalogue;
        let key = cat.choices.recent[index].iter().find(|id| {
            **id != cat.choices.active[index]
                && !cat.choices.hidden.contains(*id)
                && cat.items.iter().any(|item| item.key == **id)
        }).cloned();
        if let Some(key) = key
            && let Some(brush) = self.catalogue.choose(&key, self.tool)
        {
            self.brushes[index] = brush;
        } else {
            self.brush_open = true;
            self.catalogue.category = 1;
        }
    }
    pub(crate) fn brush_wake(&self, ctx: &egui::Context) {
        if self.catalogue.busy() {
            // Native hosts are notified after each publication. Keep a
            // watchdog for a suspended window or a lost native callback.
            let ms = if self.wake.active() { 250 } else { 16 };
            ctx.request_repaint_after(std::time::Duration::from_millis(ms));
        }
    }
    pub fn receive_brushes(&mut self) {
        let cat = &mut self.catalogue;
        for _ in 0..8 {
            let packet = match cat.rx.try_recv() {
                Ok(p) => p,
                Err(mpsc::TryRecvError::Disconnected) => {
                    if cat.busy() {
                        cat.pending = 0;
                        if let Some(draft) = &mut cat.draft {
                            draft.saving = false;
                        }
                        cat.status = "笔刷任务意外中断，请检查处理结果。".into();
                        self.message = cat.status.clone();
                    }
                    return;
                }
                Err(mpsc::TryRecvError::Empty) => return,
            };
            match packet {
                Reply::Done => cat.pending = cat.pending.saturating_sub(1),
                Reply::Preview(backup) => {
                    cat.status.clear();
                    cat.migration = Some(backup);
                }
                Reply::Merged(data) => {
                    let (items, choices) = *data;
                    cat.merge_choices(items, choices, &mut self.brushes);
                    self.brush_open = true;
                }
                Reply::Error(e) => {
                    cat.status = e;
                    self.message = cat.status.clone();
                }
                Reply::Saved(session, result) => {
                    if let Some((tool, brush)) = cat.finish_copy(session, result) {
                        self.brushes[slot(tool)] = brush;
                    }
                    self.message = cat.status.clone();
                }
                Reply::Loaded(items, select) => {
                    let first = items.first().map(|i| i.key.clone());
                    let n = items.len();
                    for item in items {
                        if cat.items.iter().all(|v| v.key != item.key) {
                            let key = item.key.clone();
                            cat.items.push(item);
                            for tool in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
                                if cat.choices.active[slot(tool)] == key
                                    && let Some(b) = cat.restore(tool)
                                {
                                    self.brushes[slot(tool)] = b;
                                }
                            }
                        }
                    }
                    if select {
                        cat.remember(self.tool, &self.brushes[slot(self.tool)]);
                    }
                    if select
                        && let Some(id) = first
                        && let Some(brush) = cat.choose(&id, self.tool)
                    {
                        self.brushes[slot(self.tool)] = brush;
                        cat.status = format!("已载入 {n} 支笔刷   {}", cat.status);
                        cat.category = 0;
                        cat.query.clear();
                        self.brush_open = true;
                    }
                }
                Reply::Written(path) => {
                    if self.android {
                        self.requests.push(Request::Share(path));
                    }
                    cat.status = "已导出本机副本".into();
                }
            }
        }
        // Reaching the per-frame budget is not proof of an empty queue.
        // One more wake also covers a disconnect behind the last packet.
        if cat.busy() {
            self.wake.notify();
        }
    }
}
