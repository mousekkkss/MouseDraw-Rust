use super::{
    Book, Card, Context, Kind, LIMIT, MAX_BOOK, MAX_CARD, MIB, Material, Meta, Origin, Preview,
    Result,
    catalog::valid,
    codec::{self, CONTAINER},
    guard, new_id, stock,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

mod trash;

const INDEX: &str = "分类.mdmaterials";
const BACKUP: &str = "分类.previous";
const MAX_ARCHIVE: usize = 512 * MIB;
const MAX_BATCH: usize = 512;
const MAX_DESCRIPTORS: usize = 32 * MIB;
const INVALID: &str = "备份结构异常，未导入";
const IO_ERROR: &str = "无法读取素材文件，请检查文件权限";
const DISK: &str = "无法写入素材，请检查存储空间和权限";
const CONFLICT: &str = "其他窗口已修改分类簿。可先导出当前分类簿，再刷新后合并。";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Version {
    #[default]
    Unknown,
    Empty,
    Bytes([u8; 32]),
}
impl Version {
    fn of(raw: Option<&[u8]>) -> Self {
        raw.map_or(Self::Empty, |v| Self::Bytes(Sha256::digest(v).into()))
    }
}

#[derive(Clone)]
pub struct Library {
    root: PathBuf,
    version: Arc<Mutex<Version>>,
}
pub struct Report {
    pub cards: Vec<Card>,
    pub book: Book,
    pub warnings: Vec<String>,
    pub recovered: bool,
}
#[derive(Default)]
pub struct Collection {
    pub cards: Vec<Card>,
    pub book: Book,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Export {
    Png,
    Material,
    Book,
    Collection,
}
impl Export {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Material => "mdmaterial",
            Self::Book => "mdmaterials",
            Self::Collection => "mdcollection",
        }
    }
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn read_limit(input: impl Read, max: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| IO_ERROR)?;
    if bytes.len() > max {
        return Err("素材文件过大".into());
    }
    Ok(bytes)
}
fn safe_file(path: &Path) -> Result<File> {
    let info = path.symlink_metadata().map_err(|_| IO_ERROR)?;
    if !info.file_type().is_file() {
        return Err("只读取常规素材文件".into());
    }
    File::open(path).map_err(|_| IO_ERROR.into())
}
fn file_size(file: &File) -> Result<usize> {
    file.metadata()
        .map_err(|_| IO_ERROR)?
        .len()
        .try_into()
        .map_err(|_| "素材文件过大".into())
}
fn atomic(path: &Path, data: &[u8], replace: bool) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or(DISK)?).map_err(|_| DISK)?;
    file.write_all(data)
        .and_then(|_| file.as_file().sync_all())
        .map_err(|_| DISK)?;
    if replace {
        file.persist(path).map_err(|_| DISK)?;
    } else {
        file.persist_noclobber(path)
            .map_err(|_| "目标已存在或不可写，原文件未更改")?;
    }
    Ok(())
}
fn read_book(root: &Path, name: &str) -> Result<Book> {
    Book::decode(&read_limit(safe_file(&root.join(name))?, MAX_BOOK)?)
}
fn suffix(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}
impl Library {
    /// Original procedural recipes. This accessor does not query the filesystem.
    pub fn samples(book: &Book) -> Vec<Card> {
        stock::cards(book)
    }
    pub fn new(data: &Path) -> Self {
        Self {
            root: data.join("materials"),
            version: Default::default(),
        }
    }
    pub fn presentation(&self) -> Option<serde_json::Value> {
        read_book(&self.root, INDEX)
            .or_else(|_| read_book(&self.root, BACKUP))
            .ok()?
            .layout
    }
    pub fn recognizes(path: &Path) -> bool {
        matches!(
            suffix(path).as_str(),
            "mdmaterial" | "mdmaterials" | "mdcollection"
        )
    }
    fn path(&self, id: &str) -> Result<PathBuf> {
        if !valid(id) {
            return Err("素材编号不正确".into());
        }
        Ok(self.root.join(format!("item-{id}.mdmaterial")))
    }
    fn prepare(&self) -> Result<()> {
        fs::create_dir_all(&self.root).map_err(|_| DISK)?;
        if !self.root.symlink_metadata().map_err(|_| DISK)?.is_dir() {
            return Err("素材目录不可用".into());
        }
        Ok(())
    }
    fn primary(&self) -> Result<Option<Vec<u8>>> {
        let index = self.root.join(INDEX);
        if !index.try_exists().map_err(|_| IO_ERROR)? {
            return Ok(None);
        }
        Ok(Some(read_limit(safe_file(&index)?, MAX_BOOK)?))
    }
    pub fn scan(&self, ctx: &Context) -> Result<Report> {
        self.prepare()?;
        let mut warnings = Vec::new();
        let mut recovered = false;
        let original = self.primary()?;
        let version = Version::of(original.as_deref());
        let book = if original.is_some() || self.root.join(BACKUP).is_file() {
            match Book::decode(original.as_deref().unwrap_or_default()) {
                Ok(book) => book,
                Err(_) => match read_book(&self.root, BACKUP) {
                    Ok(b) => {
                        recovered = true;
                        warnings.push("已找回上一份有效分类簿".into());
                        b
                    }
                    Err(_) => {
                        warnings.push("原分类簿损坏，已从独立素材重建列表".into());
                        Book::default()
                    }
                },
            }
        } else {
            Book::default()
        };
        let mut cards = stock::cards(&book);
        let mut cost = 0;
        let mut skipped = 0usize;
        for entry in fs::read_dir(&self.root).map_err(|_| IO_ERROR)? {
            ctx.checkpoint()?;
            let Ok(entry) = entry else {
                skipped += 1;
                continue;
            };
            let path = entry.path();
            if suffix(&path) != "mdmaterial" {
                continue;
            }
            if cards.len() >= MAX_CARD || cost >= MAX_DESCRIPTORS {
                warnings.push("目录较大，已停止载入额外条目".into());
                break;
            }
            let read = || -> Result<Card> {
                let file = safe_file(&path)?;
                let len = file_size(&file)?;
                let added = file
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_millis() as u64);
                let (m, _) = codec::prefix(file, len, false)?;
                if self.path(&m.id)? != path
                    || m.id.starts_with("recipe-")
                    || m.id.starts_with("brush-")
                {
                    return Err(INVALID.into());
                }
                Ok(Card::new(m, Origin::Local, added, &book))
            };
            match read() {
                Ok(card) => {
                    cost += card.meta.tags.iter().map(String::len).sum::<usize>() + 1024;
                    if let Some(g) = &card.meta.geometry {
                        cost += g.to_string().len();
                    }
                    cards.push(card);
                }
                Err(_) => skipped += 1,
            }
        }
        if skipped > 0 {
            warnings.push(format!("已跳过 {skipped} 个无法读取的文件，原件仍保留"));
        }
        cards.sort_by_key(|c| std::cmp::Reverse(c.added));
        *self.version.lock().map_err(|_| CONFLICT)? = version;
        Ok(Report {
            cards,
            book,
            warnings,
            recovered,
        })
    }
    pub fn save_book(&self, book: &Book) -> Result<()> {
        self.prepare()?;
        let data = book.encode()?;
        let index = self.root.join(INDEX);
        // A second window may have loaded an earlier version. Only replace
        // the exact version we observed, even when the new bytes are valid.
        let mut expected = self.version.lock().map_err(|_| CONFLICT)?;
        let lock_path = self.root.join(".catalog.lock");
        if lock_path
            .symlink_metadata()
            .is_ok_and(|m| !m.file_type().is_file())
        {
            return Err(DISK.into());
        }
        let writer = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock_path)
            .map_err(|_| DISK)?;
        mousedraw_workset::try_lock_exclusive(&writer).map_err(|_| CONFLICT)?;
        let prior = self.primary()?;
        let version = Version::of(prior.as_deref());
        if prior.as_ref() == Some(&data) {
            *expected = version;
            return Ok(());
        }
        if *expected != version && !(*expected == Version::Unknown && version == Version::Empty) {
            return Err(CONFLICT.into());
        }
        if let Some(old) = prior {
            if Book::decode(&old).is_ok() {
                atomic(&self.root.join(BACKUP), &old, true)?;
            } else {
                // Preserve the broken original for offline recovery.
                let spare = self.root.join(format!("{}.damaged", new_id()?));
                atomic(&spare, &old, false)?;
            }
        }
        atomic(&index, &data, true)?;
        *expected = Version::of(Some(&data));
        Ok(())
    }
    pub fn load(&self, card: &Card, budget: usize) -> Result<Material> {
        let mut packed = match card.origin {
            Origin::Stock => stock::load(card.id())?,
            Origin::Brush => return Err("请在笔刷库导出笔刷，图像素材可单独导出".into()),
            Origin::Local => {
                let file = safe_file(&self.path(card.id())?)?;
                let len = file_size(&file)?;
                guard(len + MIB, budget)?;
                let data = Material::decode(read_limit(file, CONTAINER)?)?;
                if card.id() != data.meta.id || card.meta.sha256 != data.meta.sha256 {
                    return Err("素材已变化，请刷新后重试".into());
                }
                data
            }
        };
        packed.meta.name.clone_from(&card.title);
        packed.meta.tags.clone_from(&card.keywords);
        if packed.meta.kind != card.kind {
            packed.meta.kind = card.kind;
            packed.meta.category = card.kind.name().into();
        }
        Ok(packed)
    }
    /// Resolve a local catalogue image in a worker. Missing, damaged or stale
    /// thumbnails must not prevent a real stroke from being previewed.
    pub fn brush_preview(
        &self,
        key: &str,
        brush: mousedraw_canvas::Brush,
        max: u32,
        budget: usize,
        ctx: &Context,
    ) -> Result<Preview> {
        if self.root.parent().is_some_and(|p| !p.as_os_str().is_empty())
            && let Ok(Some(preview)) = super::source_preview::read(&self.root, key, max, budget, ctx)
        {
            return Ok(preview);
        }
        ctx.checkpoint()?;
        guard(18 * MIB, budget)?;
        let preview = super::brush_preview(brush, ctx)?;
        if max >= preview.width.max(preview.height) {
            return Ok(preview);
        }
        let image = image::RgbaImage::from_raw(preview.width, preview.height, preview.pixels)
            .ok_or("笔刷预览图尺寸错误")?;
        Ok(Preview::render(image::DynamicImage::ImageRgba8(image), max))
    }
    pub fn preview(&self, card: &Card, max: u32, budget: usize, ctx: &Context) -> Result<Preview> {
        ctx.checkpoint()?;
        let image = if max <= 300 && card.origin == Origin::Local {
            let file = safe_file(&self.path(card.id())?)?;
            let len = file_size(&file)?;
            let (meta, thumb) = codec::prefix(file, len, true)?;
            if meta.id != card.id() || meta.sha256 != card.meta.sha256 {
                return Err("素材目录已变化".into());
            }
            codec::decode(&thumb, budget)?
        } else {
            self.load(card, budget)?.image(budget)?
        };
        ctx.checkpoint()?;
        Ok(Preview::render(image, max))
    }
    pub fn store(&self, mut material: Material) -> Result<Card> {
        self.prepare()?;
        if material.meta.id.starts_with("recipe-") || material.meta.id.starts_with("brush-") {
            material.meta.id = new_id()?;
        }
        let mut dest = self.path(&material.meta.id)?;
        if dest.try_exists().map_err(|_| IO_ERROR)? {
            if let Ok(data) = safe_file(&dest)
                .and_then(|f| read_limit(f, CONTAINER))
                .and_then(Material::decode)
                && data.meta.id == material.meta.id
                && data.meta.sha256 == material.meta.sha256
            {
                return Ok(Card::new(data.meta, Origin::Local, now(), &Book::default()));
            }
            // A different original bearing the same identifier remains independent.
            material.meta.id = new_id()?;
            dest = self.path(&material.meta.id)?;
        }
        atomic(&dest, &material.encode()?, false)?;
        Ok(Card::new(
            material.meta,
            Origin::Local,
            now(),
            &Book::default(),
        ))
    }
    pub fn import(
        &self,
        path: &Path,
        kind: Kind,
        budget: usize,
        ctx: &Context,
    ) -> Result<Collection> {
        ctx.checkpoint()?;
        let file = safe_file(path)?;
        let len = file_size(&file)?;
        let mut result = Collection::default();
        let item = match suffix(path).as_str() {
            "mdmaterials" => {
                result.book = Book::decode(&read_limit(file, MAX_BOOK)?)?;
                result.book.layout = None;
                return Ok(result);
            }
            "mdcollection" => return self.restore(file, budget, ctx),
            "mdmaterial" => {
                guard(len.saturating_mul(2), budget)?;
                let item = Material::decode(read_limit(file, CONTAINER)?)?;
                validate_images(&item, budget)?;
                item
            }
            _ => {
                guard(len.saturating_mul(2), budget)?;
                let name = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("新素材");
                Material::from_bytes(name, kind, read_limit(file, LIMIT)?, budget)?
            }
        };
        ctx.checkpoint()?;
        result.cards.push(self.store(item)?);
        Ok(result)
    }

    pub fn export(
        &self,
        path: &Path,
        mode: Export,
        items: &[Card],
        book: &Book,
        budget: usize,
        ctx: &Context,
    ) -> Result<()> {
        ctx.checkpoint()?;
        match mode {
            Export::Book => {
                let mut index = book.clone();
                index.layout = None;
                atomic(path, &index.encode()?, false)
            }
            Export::Png | Export::Material => {
                let card = items.first().ok_or("请先选择素材")?;
                let material = self.load(card, budget)?;
                ctx.checkpoint()?;
                if mode == Export::Png {
                    atomic(path, material.original(), false)
                } else {
                    atomic(path, &material.encode()?, false)
                }
            }
            Export::Collection => self.backup(path, items, book, budget, ctx),
        }
    }
    fn backup(
        &self,
        path: &Path,
        items: &[Card],
        book: &Book,
        budget: usize,
        ctx: &Context,
    ) -> Result<()> {
        if items.is_empty() || items.len() > MAX_BATCH {
            return Err("一次备份请选择 1 至 512 项".into());
        }
        let mut file =
            tempfile::NamedTempFile::new_in(path.parent().ok_or(DISK)?).map_err(|_| DISK)?;
        let mut zip = ZipWriter::new(file.as_file_mut());
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let mut index = Book::default();
        let mut copied = BTreeSet::new();
        let mut total = 0usize;
        for card in items {
            ctx.checkpoint()?;
            if card.origin == Origin::Brush {
                return Err("素材备份只包含选中的图像，请从笔刷库单独导出笔刷".into());
            }
            let mut data = self.load(card, budget)?;
            if card.origin == Origin::Stock {
                data.meta.id = new_id()?;
            }
            let key = data.meta.id.clone();
            if !copied.insert(key.clone()) {
                return Err("请移除重复素材".into());
            }
            if let Some(mark) = book.marks.get(card.id()) {
                index.marks.insert(key.clone(), mark.clone());
                if let Some(id) = &mark.folder {
                    for f in book.chain(id)? {
                        if !index.folders.contains(f) {
                            index.folders.push(f.clone());
                        }
                    }
                }
            }
            if let Some(usage) = book.usage.get(card.id()) {
                index.usage.insert(key.clone(), *usage);
            }
            guard(data.original.len() * 2 + 2 * MIB, budget)?;
            let bytes = data.encode()?;
            total += bytes.len();
            if total > MAX_ARCHIVE - 6 * MIB {
                return Err("本次备份超过 512 MiB，请分批导出".into());
            }
            zip.start_file(format!("{key}.mdmaterial"), options)
                .map_err(|_| DISK)?;
            zip.write_all(&bytes).map_err(|_| DISK)?;
        }
        zip.start_file(INDEX, options).map_err(|_| DISK)?;
        zip.write_all(&index.encode()?).map_err(|_| DISK)?;
        zip.finish().map_err(|_| DISK)?;
        file.as_file().sync_all().map_err(|_| DISK)?;
        ctx.checkpoint()?;
        file.persist_noclobber(path)
            .map_err(|_| "目标已存在或不可写，原文件未更改")?;
        Ok(())
    }
    fn restore(&self, file: File, budget: usize, ctx: &Context) -> Result<Collection> {
        self.prepare()?;
        if file_size(&file)? > MAX_ARCHIVE {
            return Err("备份超过 512 MiB".into());
        }
        let mut zip = ZipArchive::new(file).map_err(|_| INVALID)?;
        if !(2..=MAX_BATCH + 1).contains(&zip.len()) {
            return Err(INVALID.into());
        }
        let stage = tempfile::tempdir_in(&self.root).map_err(|_| DISK)?;
        let mut staged = BTreeMap::<String, Meta>::new();
        let mut names = BTreeSet::new();
        let mut size = 0usize;
        let mut descriptors = 0usize;
        let mut book = None;
        for index in 0..zip.len() {
            ctx.checkpoint()?;
            let entry = zip.by_index(index).map_err(|_| INVALID)?;
            let name = entry.name().to_owned();
            if !entry.is_file()
                || name.len() > 110
                || name.contains(['\\', '/'])
                || !names.insert(name.to_ascii_lowercase())
            {
                return Err(INVALID.into());
            }
            let length = usize::try_from(entry.size()).map_err(|_| INVALID)?;
            if length > CONTAINER || length == 0 || length > MAX_ARCHIVE - size {
                return Err(INVALID.into());
            }
            size += length;
            guard(length * 2, budget.saturating_sub(descriptors))?;
            if name == INDEX {
                book = Some(Book::decode(&read_limit(entry, MAX_BOOK)?)?);
                continue;
            }
            let key = name
                .strip_suffix(".mdmaterial")
                .filter(|k| valid(k))
                .ok_or(INVALID)?;
            let data = read_limit(entry, length)?;
            if data.len() != length {
                return Err(INVALID.into());
            }
            let mut item = Material::decode(data)?;
            descriptors += serde_json::to_vec(&item.meta).map_err(|_| INVALID)?.len() + 1024;
            guard(descriptors, MAX_DESCRIPTORS.min(budget / 3))?;
            if key != item.meta.id || key.starts_with("recipe-") || key.starts_with("brush-") {
                return Err(INVALID.into());
            }
            validate_images(&item, budget.saturating_sub(descriptors))?;
            let path = self.path(key)?;
            let mut install = true;
            if path.try_exists().map_err(|_| IO_ERROR)? {
                let same = safe_file(&path)
                    .and_then(|f| read_limit(f, CONTAINER))
                    .and_then(Material::decode)
                    .is_ok_and(|old| {
                        old.meta.id == item.meta.id && old.meta.sha256 == item.meta.sha256
                    });
                if same {
                    install = false;
                } else {
                    item.meta.id = new_id()?;
                }
            }
            if install {
                atomic(&stage.path().join(key), &item.encode()?, false)?;
            }
            staged.insert(key.into(), item.meta);
        }
        let mut book = book.ok_or(INVALID)?;
        book.layout = None;
        book.marks.retain(|id, _| staged.contains_key(id));
        book.usage.retain(|id, _| staged.contains_key(id));
        ctx.checkpoint()?;
        let mut cards = Vec::new();
        for (key, meta) in staged {
            if key != meta.id {
                if let Some(mark) = book.marks.remove(&key) {
                    book.marks.insert(meta.id.clone(), mark);
                }
                if let Some(usage) = book.usage.remove(&key) {
                    book.usage.insert(meta.id.clone(), usage);
                }
            }
            let tmp = stage.path().join(&key);
            if tmp.is_file() {
                let dest = self.path(&meta.id)?;
                // Files are fully validated before publication. Never replace an old original.
                let body = read_limit(safe_file(&tmp)?, CONTAINER)?;
                atomic(&dest, &body, false)?;
            }
            cards.push(Card::new(meta, Origin::Local, now(), &book));
        }
        Ok(Collection { cards, book })
    }
}
fn validate_images(item: &Material, budget: usize) -> Result<()> {
    drop(item.image(budget)?);
    drop(codec::decode(
        &item.thumb,
        budget.saturating_sub(item.original.len()),
    )?);
    Ok(())
}
