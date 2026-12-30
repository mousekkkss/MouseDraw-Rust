use super::*;
use mousedraw_canvas::SelectionToken;
use sha2::{Digest, Sha256};

pub(super) struct Job {
    ticket: Ticket<Done>,
    pub write: bool,
}
struct Revision {
    key: u64,
    revision: u64,
    active: u64,
    selection: Option<SelectionToken>,
}
impl Revision {
    fn capture(d: &Desk) -> Self {
        Self {
            key: d.projects.current.key,
            revision: d.editor.revision(),
            active: d.editor.doc().active,
            selection: d.editor.doc().selection.as_ref().map(|v| v.token()),
        }
    }
    fn current(&self, d: &Desk) -> bool {
        self.key == d.projects.current.key
            && self.revision == d.editor.revision()
            && self.active == d.editor.doc().active
            && !d.paint.busy()
            && !d.editor.drawing()
            && match (&self.selection, &d.editor.doc().selection) {
                (None, None) => true,
                (Some(a), Some(b)) => a.matches(b),
                _ => false,
            }
    }
}
enum Done {
    Pattern(crate::fills::Pattern,String),
    Parts(Vec<parts::Part>),
    Layout(Option<Preferences>),
    Loaded(Report),
    Legacy(legacy::Imported),
    Purged(String),
    Collection(Collection, Next),
    Exported(PathBuf),
    Applied(Box<(Revision, Document, Vec<String>, Option<String>)>),
    Texture {
        texture: Texture,
        paper: bool,
        id: String,
        active: String,
        tool: Tool,
    },
}

#[cfg(test)]
#[test]
fn refreshing_one_brush_preserves_other_same_named_previews_by_full_id() {
    let ctx=Context::default();
    let mut shelf=Shelf::new(std::path::Path::new(""));
    shelf.loaded=true;
    shelf.open=true;
    let mut cat=crate::brushes::Catalogue::new(std::path::Path::new(""));
    for key in ["base-0","base-1","base-2"] {
        cat.choices.names.insert(key.to_owned(),"同名笔刷".to_owned());
    }
    cat.choices.hidden.insert("base-2".to_owned());
    shelf.sources.awaiting=true;
    shelf.refresh_brushes(&cat,false);
    let find=|key:&str| {
        let id=format!("brush-{:x}",Sha256::digest(key.as_bytes()));
        shelf.cards.iter().find(|c|c.id()==id.as_str()).unwrap().clone()
    };
    let a=find("base-0");
    let b=find("base-1");
    assert_ne!(a.id(),b.id());
    assert_eq!(a.title,b.title);
    for (card,red) in [(&a,16),(&b,210)] {
        shelf.cache.fixture(&ctx,card,materials::Preview {
            width:1,height:1,pixels:vec![red,4,7,255],palette:vec![],
        });
    }
    cat.choices.hidden.remove("base-2");
    shelf.sources.awaiting=true;
    shelf.refresh_brushes(&cat,false);
    for (card,red) in [(&a,16),(&b,210)] {
        let visual=shelf.cache.show(&ctx,card,300).unwrap();
        assert_eq!(visual.color(pos2(0.,0.)),Some([red,4,7]));
    }
    let mut edited=cat.restore(Tool::Brush).unwrap();
    edited.size=91.;
    cat.remember(Tool::Brush,&edited);
    shelf.sources.awaiting=true;
    shelf.refresh_brushes(&cat,false);
    assert!(shelf.cache.show(&ctx,&a,300).is_none());
    assert_eq!(shelf.cache.show(&ctx,&b,300).unwrap().color(pos2(0.,0.)),Some([210,4,7]));
}

impl Shelf {
    fn install(&mut self, report: Report) {
        let Report {
            cards,
            book,
            warnings,
            recovered,
        } = report;
        self.book = book;
        self.cards = cards;
        if !self.loaded {
            if let Some(layout) = &self.book.layout
                && let Ok(value) = serde_json::from_value::<Preferences>(layout.clone())
            {
                self.prefs = value;
            }
            self.query.scope = self.prefs.scope.clone();
            self.query.sort = self.prefs.sort;
            self.query.reverse = self.prefs.reverse;
        }
        self.prefs.refs.truncate(MAX_REFERENCES);
        self.prefs
            .refs
            .retain(|r| r.valid() && self.cards.iter().any(|c| !c.deleted && c.id() == r.id));
        self.loaded = true;
        self.scan_failed = false;
        self.dirty |= recovered;
        self.sources.awaiting = true;
        self.sources.items.clear();
        self.reindex();
        self.reset_graphics();
        if warnings.is_empty() {
            self.notice("已载入本机素材");
        } else {
            self.fail(warnings.join(" · "));
        }
    }
    fn merge(&mut self, collection: Collection, kind: Next) -> Result<()> {
        let Collection { cards, book } = collection;
        let mut conflict = None;
        if book != Book::default() {
            conflict = self.book.merge(book).err();
            for c in &mut self.cards {
                c.update(&self.book);
            }
        }
        let ids: Vec<_> = cards.iter().map(|c| c.id().to_owned()).collect();
        for mut card in cards {
            // A direct re-import of a local image makes that card visible again.
            if card.origin == Origin::Local && let Some(mark) = self.book.marks.get_mut(card.id()) {
                mark.deleted = false;
            }
            card.update(&self.book);
            if let Some(&index) = self.results.by_id.get(card.id()) {
                self.cache.invalidate(card.id());
                self.cards[index] = card;
            } else {
                self.cards.push(card);
            }
        }
        self.checked.clear();
        self.query.text.clear();
        self.query.tags.clear();
        self.reindex();
        self.dirty = true;
        if let Some(id) = ids.first() {
            self.choose(id.clone());
            self.scope(Scope::Local);
            if kind == Next::Reference {
                self.pin(&ids)?;
                self.open = false;
            } else {
                self.open = true;
                self.detail = self.previous_width > 730.;
            }
            self.notice(format!("已加入 {} 项本机素材", ids.len()));
        } else {
            self.notice("分类簿已合并，本机已有的标记优先保留");
        }
        if let Some(warning) = conflict {
            self.fail(warning);
        }
        Ok(())
    }
    fn refresh_brushes(&mut self, catalogue: &crate::brushes::Catalogue,docked:bool) {
        if catalogue.busy() || catalogue.import_next {
            self.sources.importing = true;
            return;
        }
        if self.sources.importing {
            self.sources.importing = false;
            self.sources.awaiting = true;
        }
        if !(self.open || self.prefs.palette || docked)
            || !self.loaded
            || !self.sources.awaiting
            || catalogue.busy()
        {
            return;
        }
        self.sources.awaiting = false;
        let previous = std::mem::take(&mut self.sources.items);
        self.cards.retain(|v| v.origin != Origin::Brush);
        for (key, title, brush) in catalogue.material_brushes() {
            let id = format!("brush-{:x}", Sha256::digest(key.as_bytes()));
            self.cards.push(Card::new(
                Meta::brush(id.clone(), title),
                Origin::Brush,
                0,
                &self.book,
            ));
            self.sources.items.insert(id, (key, brush));
        }
        // Saving one brush does not invalidate the rest of the catalogue.
        // Compare stable source IDs and effective settings only on refresh,
        // never while scrolling. Legacy image imports reset all previews.
        let stale: BTreeSet<&str> = previous.iter().filter_map(|(id, old)| {
            (self.sources.items.get(id) != Some(old)).then_some(id.as_str())
        }).collect();
        if !stale.is_empty() {
            self.cache.invalidate_brushes(|id| stale.contains(id));
        }
        self.reindex();
    }
    fn save_if_needed(&mut self, pool: &Scheduler) -> Result<()> {
        if let Some(reply) = self.saving.as_mut().and_then(Ticket::try_take) {
            self.saving = None;
            reply?;
        }
        if self.loaded && self.dirty && self.saving.is_none() && !self.purging {
            let lib = self.library.clone();
            self.prefs.scope = self.query.scope.clone();
            self.prefs.sort = self.query.sort;
            self.prefs.reverse = self.query.reverse;
            self.book.layout = serde_json::to_value(&self.prefs).ok();
            let snapshot = self.book.clone();
            self.dirty = false;
            self.saving =
                Some(pool.submit(Priority::Save, 12 * MIB, move |_| lib.save_book(&snapshot))?);
        }
        Ok(())
    }
    pub(super) fn stop_work(&mut self) {
        if !self.purging && let Some(job) = &self.task {
            job.ticket.cancel();
        }
    }
}
impl Desk {
    fn material_task(
        &mut self,
        title: &str,
        write: bool,
        cap: usize,
        task: impl FnOnce(Library, usize, &materials::Context) -> Result<Done> + Send + 'static,
    ) -> Result<()> {
        if self.materials.task.is_some() {
            return Err("上一项任务尚未完成".into());
        }
        let budget = cap
            .min(self.resources.limits.bytes() * 2 / 3)
            .min(if self.low_memory() {
                80 * MIB
            } else if self.android {
                272 * MIB
            } else {
                640 * MIB
            });
        let library = self.materials.library.clone();
        let priority = if write {
            Priority::Save
        } else {
            Priority::Background
        };
        let ticket = self
            .resources
            .queue()?
            .submit(priority, budget, move |ctx| task(library, budget, ctx))?;
        self.materials.task = Some(Job { ticket, write });
        self.materials.busy_label = title.to_owned();
        Ok(())
    }
    fn scan_materials(&mut self) -> Result<()> {
        self.material_task("正在读取目录", false, 48 * MIB, |lib, _, ctx| {
            lib.scan(ctx).map(Done::Loaded)
        })
    }
    pub fn poll_materials(&mut self) {
        if let Err(message) = self.material_updates() {
            self.message.clone_from(&message);
            self.materials.fail(message);
        }
    }
    fn material_updates(&mut self) -> Result<()> {
        let docked=self.dock_library_selected();
        if !self.materials.initialized {
            self.materials.initialized = true;
            if !self.materials.open && self.materials.pending.is_none() {
                return self.material_task("正在恢复参考图", false, 8 * MIB, |lib, _, _| {
                    Ok(Done::Layout(
                        lib.presentation()
                            .and_then(|v| serde_json::from_value(v).ok()),
                    ))
                });
            }
        }
        if let Some(done) = self
            .materials
            .task
            .as_mut()
            .and_then(|t| t.ticket.try_take())
        {
            self.materials.task = None;
            self.materials.purging = false;
            if let Some(path) = self.materials.android_copy.take() {
                self.requests.push(Request::ReleaseAndroidCopy(path));
            }
            self.context.request_repaint();
            self.materials.busy_label.clear();
            let result = done.and_then(|done| self.material_complete(done));
            if let Err(error) = result {
                self.message.clone_from(&error);
                self.materials.fail(error);
                if !self.materials.loaded {
                    self.materials.scan_failed = true;
                    self.materials.pending = None;
                }
            }
        }
        let shelf = &mut self.materials;
        if shelf.open && !shelf.was_open {
            shelf.sources.awaiting = true;
            shelf.search_focus = false;
        } else if !shelf.open && shelf.was_open {
            shelf.dirty |= shelf.loaded;
            shelf.form = None;
            shelf.parts.clear();
            shelf.loupe = false;
            shelf.many = false;
            shelf.checked.clear();
            shelf.pick = false;
            shelf.cancel_gesture();
            shelf.cache.close_browser();
        }
        shelf.was_open = shelf.open;
        if !shelf.loaded
            && !shelf.scan_failed
            && shelf.task.is_none()
            && (shelf.open
                || shelf.prefs.palette
                || docked
                || shelf.pending.is_some()
                || !shelf.prefs.refs.is_empty())
        {
            if let Err(e) = self.scan_materials() {
                self.materials.pending = None;
                self.materials.scan_failed = true;
                return Err(e);
            }
            return Ok(());
        }
        if !self.catalogue.busy() && !self.catalogue.import_next
            && (shelf.active_pack.is_some() || !shelf.packs.is_empty())
        {
            if let Some(pack) = shelf.active_pack.take()
                && !self.catalogue.has_material_pack(&pack.hash)
            {
                shelf.pack_failures += 1;
            }
            while let Some(pack) = shelf.packs.pop() {
                if self.catalogue.has_material_pack(&pack.hash) {
                    continue;
                }
                self.catalogue.import(pack.path.to_path_buf());
                shelf.active_pack = Some(pack);
                break;
            }
            if shelf.active_pack.is_none() {
                shelf.sources.awaiting = true;
                if shelf.pack_failures > 0 {
                    shelf.fail(format!("{} 个笔刷包未能载入，请单独导入重试", shelf.pack_failures));
                }
            }
            self.context.request_repaint();
        }
        shelf.refresh_brushes(&self.catalogue,docked);
        if shelf.loaded && (shelf.saving.is_some() || shelf.dirty) {
            match self.resources.queue() {
                Ok(pool) => shelf.save_if_needed(&pool)?,
                Err(e) => {
                    shelf.dirty = false;
                    return Err(e);
                }
            }
        }
        if shelf.loaded
            && shelf.task.is_none() && shelf.packs.is_empty() && shelf.active_pack.is_none()
            && let Some((path, next)) = shelf.pending.take()
        {
            let kind = if next == Next::Reference {
                Kind::Image
            } else {
                shelf.kind
            };
            if next == Next::Image && parts::tool_file(&path) {
                return self.material_task(
                    "正在读取内嵌贴图",
                    false,
                    640 * MIB,
                    move |_, budget, ctx| parts::read(&path, budget, ctx).map(Done::Parts),
                );
            }
            if next == Next::Image && crate::brushes::brush_extension(&path) {
                self.catalogue.import(path);
                self.materials.sources.importing = true;
                self.materials.scope(Scope::Kind(Kind::Brush));
                return Ok(());
            }
            if next == Next::Image && path.extension().and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("mdassets") || s.eq_ignore_ascii_case("zip"))
            {
                let data = self.data.clone();
                let copy = self.android.then(|| path.clone());
                let result = self.material_task(
                    "正在导入旧版素材与预览",
                    true, 640 * MIB,
                    move |lib, budget, ctx| legacy::import(&lib, &data, &path, budget, ctx).map(Done::Legacy),
                );
                if result.is_ok() {
                    self.materials.android_copy = copy;
                } else if let Some(path) = copy {
                    self.requests.push(Request::ReleaseAndroidCopy(path));
                }
                return result;
            }
            return self.material_task(
                "正在校验并导入素材",
                true,
                640 * MIB,
                move |lib, budget, ctx| {
                    lib.import(&path, kind, budget, ctx)
                        .map(|items| Done::Collection(items, next))
                },
            );
        }
        Ok(())
    }
    fn material_complete(&mut self, done: Done) -> Result<()> {
        match done {
            Done::Parts(parts) => {
                self.materials.parts = parts;
                self.materials.open = true;
                self.materials.form = Some(Form::Parts);
                self.materials.error = false;
            }
            Done::Layout(Some(layout)) => self.materials.prefs = layout,
            Done::Layout(None) => {}
            Done::Loaded(report) => self.materials.install(report),
            Done::Purged(id) => self.materials.purged(&id),
            Done::Legacy(mut imported) => {
                let count = imported.collection.cards.len();
                let shelf = &mut self.materials;
                shelf.merge(imported.collection, Next::Image)?;
                shelf.reset_graphics();
                shelf.sources.awaiting = true;
                imported.packs.reverse();
                shelf.packs = imported.packs;
                shelf.pack_failures = 0;
                if count == 0 {
                    shelf.scope(Scope::Kind(Kind::Brush));
                }
                shelf.notice(format!("导入 {} 项素材、{} 张笔刷预览，跳过 {} 项", count, imported.previews, imported.skipped));
                self.context.request_repaint();
            }
            Done::Collection(new, kind) => self.materials.merge(new, kind)?,
            Done::Exported(path) => {
                if self.android {
                    self.requests.push(Request::Share(path));
                }
                self.materials.notice("素材已写出");
            }
            Done::Applied(output) => {
                let (stamp, doc, ids, title) = *output;
                if !stamp.current(self) {
                    return Err("工程、活动图层或选区已变化，请重新置入".into());
                }
                if let Some(title) = title {
                    self.open_generated(doc, title);
                } else {
                    self.editor.edit("置入素材", move |d| {
                        *d = doc;
                        Ok(())
                    })?;
                    self.keep_current();
                    self.after_history();
                }
                self.materials.remember(&ids);
                self.materials.open = false;
                self.materials.loupe = false;
                self.message = format!("已置入 {} 项素材", ids.len());
            }
            Done::Pattern(pattern,id)=>{
                self.message=format!("已选用图案 · {}",pattern.name);
                self.fills.set_pattern(pattern);
                self.materials.remember(&[id]);
                self.materials.open=false;
                self.materials.loupe=false;
                self.materials.choosing_pattern=false;
            }
            Done::Texture {
                texture,
                paper,
                id,
                active,
                tool,
            } => {
                if self.input.contact.is_some()
                    || self.tool != tool
                    || self.catalogue.choices.active[slot(tool)] != active
                {
                    return Err("当前工具已变化，请重新取样".into());
                }
                let brush = &mut self.brushes[slot(tool)];
                if paper {
                    brush.texture = Some(texture);
                    brush.texture_scale = self.materials.paper_scale;
                    brush.texture_strength = self.materials.paper_strength;
                } else {
                    brush.sequence = None;
                    brush.tip = Some(texture);
                    brush.size = self.materials.nib_size;
                    brush.spacing = self.materials.spacing;
                    brush.ratio = 1.;
                }
                self.materials.remember(&[id]);
                self.materials.open = false;
                self.materials.loupe = false;
                self.message = "已应用到当前工具，可在笔刷库另存为新笔刷".into();
            }
        }
        Ok(())
    }
    pub(super) fn write_material(&mut self, path: PathBuf, destination: Destination) -> Result<()> {
        let book = self.materials.book.clone();
        self.material_task(
            "正在导出素材",
            true,
            640 * MIB,
            move |lib, budget, ctx| {
                lib.export(
                    &path,
                    destination.mode,
                    &destination.items,
                    &book,
                    budget,
                    ctx,
                )?;
                Ok(Done::Exported(path))
            },
        )
    }
    pub(super) fn material_action(&mut self, action: Action) -> Result<()> {
        match action {
            Action::Inspect => {
                let item = self
                    .materials
                    .sources
                    .items
                    .get(&self.materials.prefs.selected);
                let brush = item.map_or_else(|| self.brush().clone(), |source| source.1.clone());
                let title = self
                    .materials
                    .selected()
                    .filter(|_| item.is_some())
                    .map_or_else(
                        || self.catalogue.title[slot(self.tool)].clone(),
                        |i| self.materials.cards[i].title.clone(),
                    );
                self.material_task(
                    "正在生成贴图预览",
                    false,
                    320 * MIB,
                    move |_, budget, ctx| {
                        parts::inspect([(title, brush)], budget, ctx).map(Done::Parts)
                    },
                )?;
            }
            Action::RegisterParts => {
                let mut parts = std::mem::take(&mut self.materials.parts);
                parts.retain(|p| p.marked);
                if parts.is_empty() {
                    return Err("请至少选择一张贴图".into());
                }
                let parts: Vec<_> = parts
                    .into_iter()
                    .map(|p| (p.title, p.image, p.kind))
                    .collect();
                self.material_task(
                    "正在登记选择的贴图",
                    true,
                    640 * MIB,
                    move |lib, budget, ctx| {
                        parts::store(parts, &lib, budget, ctx)
                            .map(|c| Done::Collection(c, Next::Image))
                    },
                )?;
            }
            Action::Purge(card) => {
                if self.materials.busy() || !self.materials.can_purge()
                    || self.materials.prefs.selected != card.id()
                {
                    return Err("素材状态已变化，请稍后重试".into());
                }
                self.material_task("正在删除素材副本", true, 96 * MIB, move |lib, budget, ctx| {
                    lib.purge(&card, budget, ctx)?;
                    Ok(Done::Purged(card.meta.id))
                })?;
                self.materials.purging = true;
            }
            Action::Browse(kind) => self.pick_material_file(kind),
            Action::ImportBrush => {
                self.materials.sources.importing = true;
                self.catalogue.import_next = true;
                self.requests.push(Request::Open);
            }
            Action::Pick(color) => {
                self.color = color;
                self.materials.notice(format!(
                    "前景色  #{:02X}{:02X}{:02X}",
                    color[0], color[1], color[2]
                ));
            }
            Action::Reload => {
                if self.materials.loaded && self.materials.busy() {
                    return Err("请等待分类保存后再刷新".into());
                }
                self.scan_materials()?;
            }
            Action::Export(mode) => {
                let indices = self.materials.chosen();
                let items: Vec<_> = if mode == Export::Book {
                    Vec::new()
                } else {
                    if indices.len() > 512 {
                        return Err("每次最多备份 512 项".into());
                    }
                    indices
                        .iter()
                        .map(|&i| self.materials.cards[i].clone())
                        .collect()
                };
                let title = match mode {
                    Export::Book => "分类",
                    Export::Collection => "素材备份",
                    _ => &items.first().ok_or("请先选择素材")?.title,
                };
                let name = format!(
                    "{}.{}",
                    title.replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_"),
                    mode.extension()
                );
                self.materials.destination = Some(Destination { mode, items });
                self.requests.push(Request::SaveAs { name });
            }
            Action::Place { new, items, at } => {
                if self.paint.busy() || self.input.contact.is_some() {
                    return Err("请先完成当前笔画".into());
                }
                if items.is_empty() || items.len() > 64 {
                    return Err("请选择 1 至 64 项".into());
                }
                let mut options = self.materials.options.clone();
                options.color = self.color;
                if let Some(offset) = at {
                    options.offset = offset;
                    options.origin = false;
                    options.selection = false;
                    options.margin = 0.;
                }
                let stamp = Revision::capture(self);
                let current = (!new).then(|| self.editor.doc().clone());
                self.material_task(
                    "正在置入原图",
                    false,
                    640 * MIB,
                    move |lib, budget, ctx| {
                        let ids = items.iter().map(|m| m.id().to_owned()).collect();
                        let title = new.then(|| {
                            if items.len() == 1 {
                                items[0].title.clone()
                            } else {
                                "分层贴图".into()
                            }
                        });
                        let result = if let Some(doc) = current {
                            materials::insert(doc, &lib, &items, &options, budget, ctx)?
                        } else {
                            materials::new_document(&lib, &items, &options, budget, ctx)?
                        };
                        Ok(Done::Applied(Box::new((stamp, result, ids, title))))
                    },
                )?;
            }
            Action::Pin => {
                let ids = self.materials.selected_ids();
                self.materials.pin(&ids)?;
                self.materials.open = false;
                self.materials.loupe = false;
            }
            Action::ClearRefs => {
                self.materials.prefs.refs.clear();
                self.materials.current_ref = 0;
                self.materials.dirty = true;
                self.materials.pick = false;
            }
            Action::UseBrush(id) => {
                if self.input.contact.is_some() {
                    return Err("请先完成当前笔画".into());
                }
                let (key, _) = self
                    .materials
                    .sources
                    .items
                    .get(&id)
                    .ok_or("笔刷已更新，请刷新")?;
                let tool = self.tool;
                self.catalogue.remember(tool, &self.brushes[slot(tool)]);
                let preset = self
                    .catalogue
                    .use_material_brush(key, tool)
                    .ok_or("找不到本机笔刷")?;
                self.brushes[slot(tool)] = preset;
                self.selection_tool_reset();
                self.input.clear_tools();
                self.materials.remember(&[id]);
                self.materials.open = false;
                self.materials.loupe = false;
            }
            Action::Pattern(card)=>{
                self.material_task("正在载入图案",false,480*MIB,move|lib,budget,ctx|{
                    let mat=lib.load(&card,budget)?;
                    ctx.checkpoint()?;
                    let pattern=crate::fills::decode(&mat,card.title,budget,ctx)?;
                    Ok(Done::Pattern(pattern,card.meta.id))
                })?;
            }
            Action::Texture { card, paper } => {
                let (tone, invert) = (self.materials.tone, self.materials.invert);
                let tool = self.tool;
                let active = self.catalogue.choices.active[slot(tool)].clone();
                self.material_task(
                    "正在读取笔刷通道",
                    false,
                    640 * MIB,
                    move |lib, budget, ctx| {
                        let mat = lib.load(&card, budget)?;
                        ctx.checkpoint()?;
                        let texture = mat.texture(tone, invert, paper, budget)?;
                        Ok(Done::Texture {
                            texture,
                            paper,
                            id: card.meta.id,
                            active,
                            tool,
                        })
                    },
                )?;
            }
            Action::Capture(_) | Action::Embedded | Action::Extract(_) => {
                if self.paint.busy() {
                    return Err("请先完成当前笔画".into());
                }
                let selected = self
                    .materials
                    .sources
                    .items
                    .get(&self.materials.prefs.selected);
                let extract = if let Action::Extract(paper) = action {
                    let brush = selected.map(|q| &q.1).unwrap_or_else(|| self.brush());
                    let texture = if paper {
                        brush.texture.clone()
                    } else {
                        brush
                            .tip
                            .clone()
                            .or_else(|| brush.sequence.as_ref()?.tips.first().cloned())
                    }
                    .ok_or("该笔刷没有此类内嵌贴图")?;
                    Some((paper, texture))
                } else {
                    None
                };
                let source = self.editor.doc().clone();
                let name = clean(&self.materials.title);
                let kind = self.materials.kind;
                let trim = self.materials.trim;
                self.material_task(
                    "正在创建素材",
                    true,
                    640 * MIB,
                    move |lib, budget, ctx| {
                        let item = if let Some((paper, t)) = extract {
                            Material::from_texture(&name, &t, paper)?
                        } else if let Action::Capture(mode) = action {
                            Material::from_image(
                                &name,
                                kind,
                                materials::capture(&source, mode, trim, budget, ctx)?,
                            )?
                        } else {
                            Material::embedded(&source, budget)?
                        };
                        ctx.checkpoint()?;
                        let card = lib.store(item)?;
                        Ok(Done::Collection(
                            Collection {
                                cards: vec![card],
                                book: Book::default(),
                            },
                            Next::Image,
                        ))
                    },
                )?;
            }
        }
        Ok(())
    }
}
