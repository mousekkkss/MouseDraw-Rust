//! Irreversible removal of exactly one locally owned material. The catalogue
//! and the object are checked on disk even if the UI has already confirmed.
use super::*;
use same_file::Handle;
use std::fs::Metadata;

const REFUSED: &str = "仅可永久删除已保存到本机回收站的单个图像素材";
const CHANGED: &str = "素材或回收站状态已变化，请刷新后重新确认";
const LOCKED: &str = "素材正在使用、只读或位置不安全，未删除任何文件";

fn not_linked(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.is_file() && meta.nlink() != 1 {
            return false;
        }
    }
    !meta.file_type().is_symlink()
}

fn check_root(root: &Path) -> Result<()> {
    let data = root.parent().filter(|p| !p.as_os_str().is_empty()).ok_or(LOCKED)?;
    for path in [data, root] {
        let meta = path.symlink_metadata().map_err(|_| LOCKED)?;
        if !meta.is_dir() || !not_linked(&meta) {
            return Err(LOCKED.into());
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Lock,
    Book,
    Material,
}

struct Member {
    file: File,
    path: PathBuf,
    modified: SystemTime,
    len: usize,
}
impl Member {
    fn acquire(path: PathBuf, part: Part) -> Result<Self> {
        let create = match path.symlink_metadata() {
            Ok(m) if m.is_file() && not_linked(&m) && !m.permissions().readonly() => false,
            Err(e) if part == Part::Lock && e.kind() == std::io::ErrorKind::NotFound => true,
            _ => return Err(LOCKED.into()),
        };
        let mut options = File::options();
        options.read(true).write(part != Part::Book).create_new(create);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // Never follow a last-moment reparse point. Keep the catalogue
            // and writer lock from being replaced; permit unlink of the
            // validated material while its own exclusive lock is held.
            options.custom_flags(0x0020_0000).share_mode(if part == Part::Material { 5 } else { 1 });
        }
        let file = options.open(&path).map_err(|_| LOCKED)?;
        if part == Part::Book {
            mousedraw_workset::try_lock_shared(&file)
        } else {
            mousedraw_workset::try_lock_exclusive(&file)
        }
        .map_err(|_| LOCKED)?;
        let meta = file.metadata().map_err(|_| LOCKED)?;
        if !meta.is_file() || !not_linked(&meta) || meta.permissions().readonly() {
            return Err(LOCKED.into());
        }
        let result = Self {
            file,
            path,
            modified: meta.modified().map_err(|_| LOCKED)?,
            len: usize::try_from(meta.len()).map_err(|_| LOCKED)?,
        };
        result.unchanged()?;
        Ok(result)
    }

    fn unchanged(&self) -> Result<()> {
        let meta = self.path.symlink_metadata().map_err(|_| CHANGED)?;
        if !meta.is_file() || !not_linked(&meta) || meta.permissions().readonly()
            || meta.len() != self.len as u64
            || meta.modified().map_err(|_| CHANGED)? != self.modified
        {
            return Err(CHANGED.into());
        }
        let open = Handle::from_file(self.file.try_clone().map_err(|_| LOCKED)?)
            .map_err(|_| LOCKED)?;
        let here = Handle::from_path(&self.path).map_err(|_| CHANGED)?;
        if open != here {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    fn bytes(&mut self, cap: usize, budget: usize, ctx: &Context) -> Result<Vec<u8>> {
        if self.len == 0 || self.len > cap {
            return Err(CHANGED.into());
        }
        guard(self.len + 3 * MIB, budget)?;
        let mut raw = Vec::new();
        raw.try_reserve_exact(self.len).map_err(|_| "素材校验内存不足")?;
        raw.resize(self.len, 0);
        for chunk in raw.chunks_mut(64 * 1024) {
            ctx.checkpoint()?;
            self.file.read_exact(chunk).map_err(|_| CHANGED)?;
        }
        Ok(raw)
    }
}

fn verify_mark(index: &mut Member, version: Version, card: &Card, budget: usize, ctx: &Context) -> Result<()> {
    let raw = index.bytes(MAX_BOOK, budget, ctx)?;
    if Version::of(Some(&raw)) != version {
        return Err(CONFLICT.into());
    }
    // Never use a recovered backup to authorize permanent removal.
    guard(raw.len() * 4 + MIB, budget)?;
    let book = Book::decode(&raw)?;
    if !book.marks.get(card.id()).is_some_and(|m| m.deleted) {
        return Err(REFUSED.into());
    }
    let current = Card::new(card.meta.clone(), Origin::Local, card.added, &book);
    if current.title != card.title || current.folder != card.folder
        || current.kind != card.kind || current.keywords != card.keywords
        || current.hidden != card.hidden || current.favorite != card.favorite
    {
        return Err(CHANGED.into());
    }
    ctx.checkpoint()
}

fn verify_material(item: &mut Member, card: &Card, budget: usize, ctx: &Context) -> Result<()> {
    let raw = item.bytes(CONTAINER, budget, ctx)?;
    let packed = Material::decode(raw)?;
    ctx.checkpoint()?;
    if card.id() != packed.meta.id || packed.meta.sha256 != card.meta.sha256
        || serde_json::to_vec(&packed.meta).map_err(|_| CHANGED)?
            != serde_json::to_vec(&card.meta).map_err(|_| CHANGED)?
    {
        return Err(CHANGED.into());
    }
    // The wrapper CRC, original SHA-256 and both image headers have passed.
    // Verify all scanlines without expanding a full 16-bit texture in RAM.
    let available = budget.saturating_sub(item.len + 2 * MIB);
    verify_image(packed.original(), [packed.meta.width, packed.meta.height], available, ctx)?;
    verify_image(
        &packed.thumb,
        [packed.meta.preview_width, packed.meta.preview_height],
        available,
        ctx,
    )
}

fn verify_image(bytes: &[u8], size: [u32; 2], budget: usize, ctx: &Context) -> Result<()> {
    // Ordinary single-file imports can retain a source APNG. Preserve that
    // path's existing guarded first-frame validation. A four-byte coincidence
    // inside compressed pixel data must never select the animated decoder.
    let mut chunks = bytes.get(8..).ok_or(CHANGED)?;
    for n in 0.. {
        if n % 1024 == 0 {
            ctx.checkpoint()?;
        }
        let header = chunks.get(..8).ok_or(CHANGED)?;
        match &header[4..] {
            b"IDAT" => break,
            b"acTL" => {
                drop(codec::decode(bytes, budget)?);
                return ctx.checkpoint();
            }
            _ => {}
        }
        let length = u32::from_be_bytes(header[..4].try_into().map_err(|_| CHANGED)?);
        chunks = chunks.get((length as usize).checked_add(12).ok_or(CHANGED)?..).ok_or(CHANGED)?;
    }
    crate::legacy::verify_png(bytes, size, budget, ctx)
}

impl Library {
    /// Called on a worker only after permanent single-item confirmation.
    /// The caller can clear the corresponding mark only on success.
    pub fn purge(&self, card: &Card, budget: usize, ctx: &Context) -> Result<()> {
        ctx.checkpoint()?;
        if !card.deleted || card.origin != Origin::Local || card.kind == Kind::Brush
            || card.meta.kind == Kind::Brush || !valid(card.id())
            || card.id().to_ascii_lowercase().starts_with("recipe-")
            || card.id().to_ascii_lowercase().starts_with("brush-")
        {
            return Err(REFUSED.into());
        }
        check_root(&self.root)?;
        // Match save_book's lock order. No deletion is authorized by an
        // unobserved index, an unsaved mark, or a window's stale snapshot.
        let expected = self.version.try_lock().map_err(|_| CONFLICT)?;
        if !matches!(*expected, Version::Bytes(_)) {
            return Err(REFUSED.into());
        }
        let writer = Member::acquire(self.root.join(".catalog.lock"), Part::Lock)?;
        let mut index = Member::acquire(self.root.join(INDEX), Part::Book)?;
        verify_mark(&mut index, *expected, card, budget, ctx)?;
        let mut item = Member::acquire(self.path(card.id())?, Part::Material)?;
        verify_material(&mut item, card, budget, ctx)?;
        check_root(&self.root)?;
        writer.unchanged()?;
        index.unchanged()?;
        item.unchanged()?;
        if ctx.cancelled() {
            return Err("删除已取消，素材仍在回收站".into());
        }
        // This single unlink is the commit point. Never report cancellation
        // after it, and never derive a second path from a material's metadata.
        fs::remove_file(&item.path).map_err(|_| LOCKED.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, Rgba, RgbaImage};
    use std::sync::atomic::AtomicBool;

    const BUDGET: usize = 16 * MIB;

    fn material(color: u8) -> Material {
        let pixels = RgbaImage::from_pixel(3, 2, Rgba([color, 30, 130, 210]));
        Material::from_image("source.png", Kind::Image, DynamicImage::ImageRgba8(pixels)).unwrap()
    }
    fn trashed() -> (tempfile::TempDir, Library, Card, Book) {
        let data = tempfile::tempdir().unwrap();
        let lib = Library::new(data.path());
        let mut card = lib.store(material(90)).unwrap();
        let mut book = Book::default();
        book.mark(card.id()).deleted = true;
        lib.save_book(&book).unwrap();
        card.update(&book);
        (data, lib, card, book)
    }

    #[test]
    fn one_confirmed_unlink_leaves_the_source_sibling_and_book_untouched() {
        let (data, lib, card, book) = trashed();
        let ctx = Context::standalone();
        let source = data.path().join("source.png");
        let original = material(90);
        let raw = original.original().to_vec();
        fs::write(&source, &raw).unwrap();
        let sibling = lib.store(original).unwrap();
        assert_eq!(sibling.meta.sha256, card.meta.sha256);
        assert_ne!(sibling.id(), card.id());
        let sibling_path = lib.path(sibling.id()).unwrap();
        let before = fs::read(&sibling_path).unwrap();
        let reloaded = Library::new(data.path());
        let report = reloaded.scan(&ctx).unwrap();
        let actual = report.cards.iter().find(|c| c.id() == card.id()).unwrap();
        assert!(actual.deleted);
        reloaded.purge(actual, BUDGET, &ctx).unwrap();
        assert!(!lib.path(card.id()).unwrap().exists());
        assert_eq!(fs::read(&source).unwrap(), raw);
        assert_eq!(fs::read(&sibling_path).unwrap(), before);
        assert_eq!(read_book(&lib.root, INDEX).unwrap(), book);
        assert!(reloaded.purge(actual, BUDGET, &ctx).is_err());
    }

    #[test]
    fn large_static_material_is_validated_without_an_expanded_pixel_plane() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let ctx = Context::standalone();
        let image = DynamicImage::ImageRgba16(image::ImageBuffer::from_pixel(
            1536, 1024, Rgba([403, 41, 65004, 40107]),
        ));
        let mut card = lib.store(Material::from_image("纯色纸", Kind::Texture, image).unwrap()).unwrap();
        let mut book = Book::default();
        book.mark(card.id()).deleted = true;
        lib.save_book(&book).unwrap();
        card.update(&book);
        let budget = 10 * MIB;
        assert!(lib.load(&card, budget).unwrap().image(budget).is_err());
        lib.purge(&card, budget, &ctx).unwrap();
        assert!(!lib.path(card.id()).unwrap().exists());
    }

    #[test]
    fn hidden_unsaved_forged_or_not_owned_cards_cannot_be_purged() {
        let (data, lib, card, mut book) = trashed();
        let ctx = Context::standalone();
        let path = lib.path(card.id()).unwrap();
        let before = fs::read(&path).unwrap();
        assert!(Library::new(data.path()).purge(&card, BUDGET, &ctx).is_err());
        for origin in [Origin::Stock, Origin::Brush] {
            let mut fake = card.clone();
            fake.origin = origin;
            assert!(lib.purge(&fake, BUDGET, &ctx).is_err());
        }
        for id in ["../source", "recipe-test", "brush-123"] {
            let mut fake = card.clone();
            fake.meta.id = id.into();
            assert!(lib.purge(&fake, BUDGET, &ctx).is_err());
        }
        let mut fake = card.clone();
        fake.meta.width += 1;
        assert!(lib.purge(&fake, BUDGET, &ctx).is_err());
        fake = card.clone();
        fake.deleted = false;
        assert!(lib.purge(&fake, BUDGET, &ctx).is_err());
        book.mark(card.id()).deleted = false;
        book.mark(card.id()).hidden = true;
        lib.save_book(&book).unwrap();
        fake.update(&book);
        fake.deleted = true;
        assert!(lib.purge(&fake, BUDGET, &ctx).is_err());
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[test]
    fn stale_window_and_backup_recovery_never_grant_deletion() {
        let (data, lib, card, mut book) = trashed();
        let ctx = Context::standalone();
        let path = lib.path(card.id()).unwrap();
        let other = Library::new(data.path());
        other.scan(&ctx).unwrap();
        book.mark(card.id()).deleted = false;
        other.save_book(&book).unwrap();
        assert!(lib.purge(&card, BUDGET, &ctx).is_err());
        fs::write(lib.root.join(INDEX), b"broken primary").unwrap();
        let backup = lib.scan(&ctx).unwrap();
        assert!(backup.recovered && backup.book.marks[card.id()].deleted);
        assert!(lib.purge(&card, BUDGET, &ctx).is_err());
        assert!(path.is_file());
    }

    #[test]
    fn damaged_or_replaced_material_keeps_the_bytes_at_its_path() {
        let (_dir, lib, card, _) = trashed();
        let ctx = Context::standalone();
        let path = lib.path(card.id()).unwrap();
        let mut changed = material(120);
        changed.meta.id = card.id().into();
        let mut raw = changed.encode().unwrap();
        fs::write(&path, &raw).unwrap();
        assert!(lib.purge(&card, BUDGET, &ctx).is_err());
        assert_eq!(fs::read(&path).unwrap(), raw);
        *raw.last_mut().unwrap() ^= 1;
        fs::write(&path, &raw).unwrap();
        let mut rescan = lib.scan(&ctx).unwrap();
        let current = rescan.cards.iter_mut().find(|q| q.id() == card.id()).unwrap();
        assert!(lib.purge(current, BUDGET, &ctx).is_err());
        assert_eq!(fs::read(path).unwrap(), raw);
    }

    #[test]
    fn contention_read_only_budget_and_stop_leave_the_entry_recoverable() {
        let (_dir, lib, card, _) = trashed();
        let path = lib.path(card.id()).unwrap();
        let ctx = Context::standalone();
        let cancelled = Context::from_stop(Arc::new(AtomicBool::new(true)));
        assert!(lib.purge(&card, BUDGET, &cancelled).is_err());
        assert!(lib.purge(&card, 32, &ctx).is_err());
        for busy in [lib.root.join(".catalog.lock"), path.clone()] {
            let held = File::options().read(true).write(true).open(busy).unwrap();
            mousedraw_workset::try_lock_exclusive(&held).unwrap();
            assert!(lib.purge(&card, BUDGET, &ctx).is_err());
        }
        let original = path.metadata().unwrap().permissions();
        let mut read_only = original.clone();
        read_only.set_readonly(true);
        fs::set_permissions(&path, read_only).unwrap();
        assert!(lib.purge(&card, BUDGET, &ctx).is_err());
        fs::set_permissions(&path, original).unwrap();
        assert_eq!(lib.load(&card, BUDGET).unwrap().meta.sha256, card.meta.sha256);
        lib.purge(&card, BUDGET, &ctx).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn link_substitutions_and_multiple_hardlinks_are_rejected() {
        let (data, lib, card, _) = trashed();
        let ctx = Context::standalone();
        let path = lib.path(card.id()).unwrap();
        let external = data.path().join("other.mdmaterial");
        fs::hard_link(&path, &external).unwrap();
        assert!(lib.purge(&card, BUDGET, &ctx).is_err());
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&external, &path).unwrap();
        assert!(lib.purge(&card, BUDGET, &ctx).is_err());
        assert!(path.is_symlink() && external.is_file());
        fs::remove_file(&path).unwrap();
        fs::rename(&external, &path).unwrap();
        fs::rename(&lib.root, data.path().join("other")).unwrap();
        std::os::unix::fs::symlink(data.path().join("other"), &lib.root).unwrap();
        assert!(lib.purge(&card, BUDGET, &ctx).is_err());
        assert!(path.is_file());
    }
}
