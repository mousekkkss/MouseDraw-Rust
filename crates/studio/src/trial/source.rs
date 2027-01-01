//! An offline run can only be armed by creating a numbered, bounded inbox
//! in the *debug* package's private files directory. No URI, file picker,
//! command line, network endpoint or gallery is accepted as an input.
use mousedraw_canvas::{Brush, Depth, Document, Layer, Tool};
use mousedraw_ink::TipShape;
use std::{
    fs::{self, File},
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender},
};

// The only compatibility data crossing the trial input boundary is a
// fixed set of counts. Never forward strings from an importer or its input.
#[derive(Clone, Copy, Default, serde::Serialize)]
pub(super) struct Notices {
    pub(super) affected: usize,
    generated_tip: usize,
    fallback_round: usize,
    disabled_paper: usize,
    wet_mix: usize,
    other: usize,
}

impl Notices {
    pub(super) fn from_messages(messages: &[String]) -> Self {
        let mut result = Self { affected: usize::from(!messages.is_empty()), ..Self::default() };
        for message in messages {
            let entry = match message.as_str() {
                "来源内置笔尖由本机形状参数近似" => &mut result.generated_tip,
                "缺少来源内置笔尖，按圆头参数近似" => &mut result.fallback_round,
                "未找到内嵌纸纹，已停用该纹理" => &mut result.disabled_paper,
                "颜料扩散以本机湿混色近似" => &mut result.wet_mix,
                _ => &mut result.other,
            };
            *entry += 1;
        }
        result
    }

    pub(super) fn include(&mut self, item: Self) -> usize {
        self.affected += item.affected;
        self.generated_tip += item.generated_tip;
        self.fallback_round += item.fallback_round;
        self.disabled_paper += item.disabled_paper;
        self.wet_mix += item.wet_mix;
        self.other += item.other;
        item.generated_tip + item.fallback_round + item.disabled_paper + item.wet_mix + item.other
    }
}

pub(super) enum Item {
    Sheet(Document),
    Stroke { tool: Tool, brush: Box<Brush>, imported: bool, warnings: Notices },
    Rejected,
    Save,
    Done,
}

fn bytes(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > limit {
        return None;
    }
    let mut out = Vec::with_capacity(meta.len() as usize);
    File::open(path).ok()?.take(limit + 1).read_to_end(&mut out).ok()?;
    (out.len() as u64 == meta.len()).then_some(out)
}

pub(super) fn open(data: &Path, android: bool) -> Option<(PathBuf, usize)> {
    if !android || !data.is_absolute() || !data.ends_with("studio.mousedraw.rust.preview.dev/files") {
        return None;
    }
    let root = data.join("bench");
    if !fs::symlink_metadata(data).ok()?.is_dir() || !fs::symlink_metadata(&root).ok()?.is_dir() {
        return None;
    }
    let raw = bytes(&root.join("ready"), 4)?;
    let count = std::str::from_utf8(&raw).ok()?.trim().parse::<usize>().ok()?;
    if !(1..=64).contains(&count) || root.join("result.json").try_exists().ok()? {
        return None;
    }
    // An interrupted test cannot silently start again on the next launch.
    fs::create_dir(root.join("workspace")).ok()?;
    Some((root, count))
}

pub(super) fn scenario(root: &Path) -> Option<bool> {
    let marker = root.join("scenario");
    if !marker.try_exists().ok()? { return Some(false); }
    let data = bytes(&marker, 8)?;
    (std::str::from_utf8(&data).ok()?.trim() == "layers").then_some(true)
}

// Never stream application or imported input. An explicit zero-byte
// marker is valid only in the generated layers workload on this engine.
pub(super) fn owner_clock(root: &Path, layered: bool) -> Option<bool> {
    match fs::symlink_metadata(root.join("stream")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(false),
        Ok(info) if layered && !super::REFERENCE && info.is_file() && info.len() == 0 => Some(true),
        _ => None,
    }
}

// The main importer deliberately salvages good presets from a damaged
// collection. A numbered trial input must instead identify just one
// candidate, including failed siblings. Inspect only after import has
// validated the directory and bounded expansion. Do not parse warnings.
fn single_candidate(data: &[u8], outer: bool) -> Option<()> {
    let mut archive = zip::ZipArchive::new(Cursor::new(data)).ok()?;
    let mut found = false;
    let mut child = None;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).ok()?;
        let path = std::str::from_utf8(entry.name_raw()).ok()?;
        let file = path.rsplit('/').next()?;
        let base = file.split('.').next()?;
        // Match brushio's unpack rules, including extensionless child
        // archives, without mistaking a loose bitmap for another preset.
        if file.is_empty() || path.starts_with("__MACOSX/")
            || base.eq_ignore_ascii_case("preview") || base.eq_ignore_ascii_case("thumbnail")
        {
            continue;
        }
        if !file.eq_ignore_ascii_case("properties.json") {
            if !outer { continue; }
            if !file.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("prbr")) {
                if file.contains('.') || entry.size() < 4 { continue; }
                let mut signature = [0; 4];
                entry.read_exact(&mut signature).ok()?;
                if &signature != b"PK\x03\x04" { continue; }
            }
            child = Some(index);
        }
        if found { return None; }
        found = true;
    }
    let Some(index) = child else { return found.then_some(()); };
    // Only a sole child needs a second directory check. The importer
    // already verified this exact entry, including its size and CRC.
    let mut entry = archive.by_index(index).ok()?;
    let len = usize::try_from(entry.size()).ok()?;
    if len > 24 << 20 { return None; }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).ok()?;
    bytes.resize(len, 0);
    entry.read_exact(&mut bytes).ok()?;
    single_candidate(&bytes, false)
}

fn preset(root: &Path, index: usize, layered: bool) -> Option<Item> {
    let data = if layered {
        super::layered::preset(index)?
    } else {
        bytes(&root.join(format!("{index:03}.prbr")), 8 << 20)?
    };
    let mut presets = mousedraw_brushio::import("input.prbr", &data).ok()?;
    if presets.len() != 1 {
        return None;
    }
    single_candidate(&data, true)?;
    let preset = presets.pop()?;
    Some(Item::Stroke {
        tool: Tool::Brush,
        brush: Box::new(preset.for_tool(Tool::Brush)),
        imported: true,
        warnings: Notices::from_messages(&preset.warnings),
    })
}

pub(super) const CONTROLS: usize = 8;
fn control(index: usize) -> Item {
    let tool = match index {
        6 => Tool::Eraser,
        7 => Tool::Smudge,
        _ => Tool::Brush,
    };
    let mut b = Brush::studio_default(tool);
    b.size = [13., 13., 126., 256., 512., 85., 58., 74.][index];
    match index {
        1 => b.opacity = 0.79,
        2 => {
            b.shape = TipShape::Rectangle;
            b.angle = 0.38;
            b.ratio = 0.34;
            b.spacing = 0.09;
            b.flow = 0.82;
            b.opacity = 0.71;
        }
        3 | 4 => {
            b.spacing = 0.17;
            b.hardness = 0.55;
            b.opacity = 0.62;
        }
        5 => {
            b.hardness = 0.;
            b.airbrush_hz = 180.;
            b.flow = 0.15;
            b.spray_flow = 0.23;
            b.spacing = 0.21;
        }
        6 => b.opacity = 0.62,
        7 => {
            b.sample_lower = true;
            b.smudge_strength = 0.67;
        }
        _ => {}
    }
    Item::Stroke { tool, brush: Box::new(b.normalized()), imported: false, warnings: Notices::default() }
}

fn sheet(depth: Depth, layered: bool) -> Option<Document> {
    let [width, height] = if layered { super::layered::spec(depth).0 } else { [5760, 3240] };
    let mut doc = Document::new(width, height, depth).ok()?;
    doc.layers.push(Layer::empty(2, "Ink"));
    doc.active = 2;
    // A coloured patch beneath both tracks gives the wet/erase controls
    // something to actually sample. The rest of the document stays sparse.
    let mut row = [[0; 4]; 448];
    for y in 0..176u32 {
        for (x, pixel) in row.iter_mut().enumerate() {
            let v = (x as u32 * 3 + y * 2) % 128;
            *pixel = [124 + v, 232 - v, 78 + v, 255].map(|c| (c * 257) as u16);
        }
        doc.layers[0].pixels.blit([width / 2 - 224, height / 2 - 88 + y], [448, 1], &row, width);
    }
    if layered { super::layered::underlay(&mut doc)?; }
    Some(doc)
}

/// Optional sustained drawing in the isolated trial only. Bound both the
/// work and number of in-flight decoded brushes. Never grow the inbox.
pub(super) fn passes(root: &Path, count: usize) -> Option<usize> {
    let path = root.join("passes");
    if !path.try_exists().ok()? { return Some(1); }
    let raw = bytes(&path, 2)?;
    let passes = std::str::from_utf8(&raw).ok()?.trim().parse::<usize>().ok()?;
    ((1..=8).contains(&passes) && count.checked_mul(passes)? <= 272).then_some(passes)
}

fn produce(root: PathBuf, count: usize, passes: usize, layered: bool, tx: SyncSender<Item>) -> Option<()> {
    for depth in [Depth::Eight, Depth::Sixteen] {
        tx.send(Item::Sheet(sheet(depth, layered)?)).ok()?;
        for index in 0..CONTROLS {
            tx.send(control(index)).ok()?;
        }
        for _ in 0..passes {
            for index in 0..count {
                tx.send(preset(&root, index, layered).unwrap_or(Item::Rejected)).ok()?;
            }
        }
        tx.send(Item::Save).ok()?;
    }
    tx.send(Item::Done).ok()
}

pub(super) fn stream(root: PathBuf, count: usize, passes: usize, layered: bool) -> Option<Receiver<Item>> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new().name("trial-source".into()).spawn(move || {
        let _ = produce(root, count, passes, layered, tx);
    }).ok()?;
    Some(rx)
}
