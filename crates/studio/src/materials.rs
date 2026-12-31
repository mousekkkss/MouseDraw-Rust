//! Native material browser, offline image actions and floating reference board.
//! UI methods only enqueue work or handle already-decoded display pixels.
use crate::{
    Phase, Pointer, Request, Source,
    desk::{Desk, slot},
    widgets::{color, icon},
};
use egui::{
    Align, Align2, Color32 as C, Context, FontId, Id, Layout, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2,
};
use lucide_icons::Icon;
use mousedraw_canvas::{Blend, Brush, Document, Tool};
use mousedraw_ink::Texture;
use mousedraw_materials::{
    self as materials, Arrange, Book, Capture, Card, Collection, Export, Fit, Kind, Library,
    Material, Meta, Origin, Placement, Query, Repeat, Report, Scope, Sort, Tint, Tone, clean, tags,
};
use mousedraw_workset::{Priority, Scheduler, Ticket};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
mod board;
mod browser;
mod cache;
mod dragging;
mod forms;
mod inspector;
mod jobs;
mod legacy;
mod trash;
mod parts;
#[cfg(test)]
mod tests;
mod tiles;
mod viewport;
use board::Reference;
use viewport::{Gesture, Target, Zoom};

type Result<T> = std::result::Result<T, String>;
const MIB: usize = 1024 * 1024;
const MAX_REFERENCES: usize = 12;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Mode {
    Small,
    #[default]
    Grid,
    Large,
    List,
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Surface {
    #[default]
    Checks,
    Light,
    Gray,
    Dark,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    mode: Mode,
    surface: Surface,
    sort: Sort,
    reverse: bool,
    scope: Scope,
    selected: String,
    refs: Vec<Reference>,
    hidden: bool,
    single: bool,
    palette: bool,
    tiled_refs: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Next {
    Image,
    Reference,
}
#[derive(Clone)]
struct Destination {
    mode: Export,
    items: Vec<Card>,
}
#[derive(Clone)]
enum Action {
    Browse(Next),
    ImportBrush,
    Purge(Box<Card>),
    Reload,
    Export(Export),
    Pin,
    UseBrush(String),
    Pattern(Box<Card>),
    Place {
        new: bool,
        items: Vec<Card>,
        at: Option<[f32; 2]>,
    },
    Texture {
        paper: bool,
        card: Box<Card>,
    },
    Capture(Capture),
    Embedded,
    Extract(bool),
    Pick([u8; 3]),
    ClearRefs,
    Inspect,
    RegisterParts,
}
enum Form {
    Card {
        ids: Vec<String>,
        title: String,
        keywords: String,
        kind: Kind,
        folder: String,
        replace: bool,
    },
    Folder {
        id: Option<String>,
        name: String,
        parent: String,
    },
    RemoveFolder(String),
    Hide(Vec<String>),
    Delete(Vec<String>),
    Purge(String),
    Reset(Vec<String>),
    Capture,
    ConfirmClearRefs,
    Parts,
}
#[derive(Default)]
struct BrushSource {
    items: BTreeMap<String, (String, Brush)>,
    awaiting: bool,
    importing: bool,
}
#[derive(Default)]
struct Results {
    list: Vec<usize>,
    tally: Vec<(Scope, usize)>,
    tags: Vec<(String, usize)>,
    by_id: BTreeMap<String, usize>,
}
pub(crate) struct Shelf {
    pub open: bool,
    choosing_pattern:bool,
    library: Library,
    loaded: bool,
    initialized: bool,
    was_open: bool,
    prefs: Preferences,
    book: Book,
    dirty: bool,
    saving: Option<Ticket<()>>,
    task: Option<jobs::Job>,
    pending: Option<(PathBuf, Next)>,
    picker: Option<Next>,
    destination: Option<Destination>,
    message: String,
    error: bool,
    cards: Vec<Card>,
    sources: BrushSource,
    results: Results,
    changed: bool,
    checked: BTreeSet<String>,
    many: bool,
    query: Query,
    all_tags: bool,
    side: bool,
    detail: bool,
    form: Option<Form>,
    loupe: bool,
    action: Option<Action>,
    cache: cache::Cache,
    zoom: Zoom,
    viewports: Vec<(Target, Rect)>,
    gesture: Gesture,
    current_ref: usize,
    pick: bool,
    board_tools: bool,
    reference_changed: bool,
    board_control: Option<Rect>,
    options: Placement,
    tone: Tone,
    invert: bool,
    paper_strength: f32,
    paper_scale: f32,
    nib_size: f32,
    spacing: f32,
    kind: Kind,
    title: String,
    trim: bool,
    busy_label: String,
    search_focus: bool,
    scroll_to: bool,
    previous_width: f32,
    has_selection: bool,
    has_embedded: bool,
    tint: [u8; 3],
    touch: bool,
    card_tab: u8,
    parts: Vec<parts::Part>,
    scan_failed: bool,
    purging: bool,
    android_copy: Option<PathBuf>,
    packs: Vec<legacy::Pack>,
    active_pack: Option<legacy::Pack>,
    pack_failures: usize,
    dragging: dragging::Dragging,
}
impl Shelf {
    pub fn new(data: &Path) -> Self {
        Self {
            open: false,
            choosing_pattern:false,
            library: Library::new(data),
            initialized: false,
            loaded: false,
            was_open: false,
            prefs: Preferences::default(),
            book: Book::default(),
            dirty: false,
            saving: None,
            task: None,
            pending: None,
            picker: None,
            destination: None,
            message: String::new(),
            error: false,
            cards: Vec::new(),
            sources: BrushSource::default(),
            results: Results::default(),
            changed: true,
            checked: BTreeSet::new(),
            many: false,
            query: Query::default(),
            all_tags: false,
            side: true,
            detail: true,
            form: None,
            loupe: false,
            action: None,
            cache: cache::Cache::default(),
            zoom: Zoom::default(),
            viewports: Vec::new(),
            gesture: Gesture::default(),
            current_ref: 0,
            pick: false,
            board_tools: true,
            reference_changed: false,
            board_control: None,
            options: Placement::default(),
            tone: Tone::Auto,
            invert: false,
            paper_strength: 0.75,
            paper_scale: 1.,
            nib_size: 72.,
            spacing: 0.12,
            kind: Kind::Image,
            title: "新建素材".into(),
            trim: true,
            busy_label: String::new(),
            search_focus: false,
            scroll_to: false,
            previous_width: 0.,
            has_selection: false,
            has_embedded: false,
            tint: [0; 3],
            touch: false,
            card_tab: 0,
            parts: Vec::new(),
            scan_failed: false,
            purging: false,
            android_copy: None,
            packs: Vec::new(),
            active_pack: None,
            pack_failures: 0,
            dragging: Default::default(),
        }
    }
    pub fn modal(&self) -> bool {
        self.open || self.form.is_some() || self.loupe || self.dragging.live()
    }
    pub fn busy(&self) -> bool {
        self.saving.is_some()
            || !self.packs.is_empty() || self.active_pack.is_some()
            || (self.dirty && self.loaded)
            || self.pending.is_some()
            || self.task.as_ref().is_some_and(|t| t.write)
    }
    pub fn back(&mut self) -> bool {
        if self.dragging.cancel() {
            return true;
        }
        if self.form.take().is_some() {
            self.parts.clear();
            return true;
        }
        if self.loupe {
            self.loupe = false;
            return true;
        }
        if self.open {
            if self.all_tags {
                self.all_tags = false;
            } else if self.many {
                self.many = false;
                self.checked.clear();
            } else if self.previous_width < 925. && self.detail {
                self.detail = false;
            } else if self.previous_width < 1110. && self.side {
                self.side = false;
            } else {
                self.open = false;
            }
            return true;
        }
        if self.pick {
            self.pick = false;
            return true;
        }
        false
    }
    pub fn reset_graphics(&mut self) {
        self.cache = Default::default();
        for part in &mut self.parts {
            part.handle = None;
        }
        self.cancel_gesture();
    }
    pub fn accepts(&self, path: &Path) -> bool {
        self.picker.is_some()
            || Library::recognizes(path)
            || path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("layer") || e.eq_ignore_ascii_case("mdassets"))
    }
    pub fn exporting(&self) -> bool {
        self.destination.is_some()
    }
    pub fn cancel_picker(&mut self) {
        self.picker = None;
    }
    fn notice(&mut self, text: impl Into<String>) {
        self.message = text.into();
        self.error = false;
    }
    fn fail(&mut self, text: impl Into<String>) {
        self.message = text.into();
        self.error = true;
    }
    fn choose(&mut self, id: String) {
        if self.prefs.selected != id {
            self.prefs.selected = id;
            self.zoom = Zoom::default();
            self.options.repeat = Repeat::None;
            if self.query.scope != Scope::Surface
                && let Some(i) = self.selected()
                && matches!(self.cards[i].kind, Kind::Pattern | Kind::Texture)
            {
                self.options.repeat = Repeat::Tile;
                self.zoom.repeat = Repeat::Tile;
                self.zoom.factor = 0.45;
            }
            self.pick = false;
        }
    }
    fn selected(&self) -> Option<usize> {
        self.results.by_id.get(&self.prefs.selected).copied()
    }
    fn chosen(&self) -> Vec<usize> {
        if self.many && !self.checked.is_empty() {
            self.results
                .list
                .iter()
                .copied()
                .filter(|i| self.checked.contains(self.cards[*i].id()))
                .collect()
        } else {
            self.selected().into_iter().collect()
        }
    }
    fn selected_ids(&self) -> Vec<String> {
        self.chosen()
            .iter()
            .map(|i| self.cards[*i].id().to_owned())
            .collect()
    }
    fn target(&mut self, action: Action) {
        self.action = Some(action);
    }
    fn updated(&mut self, ids: &[String]) {
        self.dirty = true;
        self.changed = true;
        for id in ids {
            if let Some(i) = self.results.by_id.get(id) {
                self.cards[*i].update(&self.book);
            }
        }
    }
    fn remember(&mut self, ids: &[String]) {
        let t = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        for id in ids {
            self.book.remember(id, t);
        }
        self.updated(ids);
    }
    fn scope(&mut self, value: Scope) {
        self.query.scope = value;
        self.query.tags.clear();
        self.checked.clear();
        self.changed = true;
        self.scroll_to = true;
        self.dirty = true;
        if self.previous_width < 920. {
            self.side = false;
        }
    }
    fn reindex(&mut self) {
        self.results.by_id = self
            .cards
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id().to_owned(), i))
            .collect();
        self.changed = true;
    }
    fn rebuild(&mut self) {
        if !self.changed {
            return;
        }
        self.changed = false;
        let mut q = self.query.clone();
        q.tags.clear();
        let mut list = q.select(&self.cards);
        let mut counts = BTreeMap::<String, usize>::new();
        for &i in &list {
            for tag in &self.cards[i].keywords {
                *counts.entry(tag.clone()).or_default() += 1;
            }
        }
        if !self.query.tags.is_empty() {
            list.retain(|i| {
                self.query
                    .tags
                    .iter()
                    .all(|t| self.cards[*i].keywords.contains(t))
            });
            for t in &self.query.tags {
                counts.entry(t.clone()).or_default();
            }
        }
        let mut tags: Vec<_> = counts.into_iter().collect();
        tags.sort_by_key(|(t, n)| (!self.query.tags.contains(t), std::cmp::Reverse(*n)));
        self.results.tags = tags;
        if !self.checked.is_empty() {
            let shown: BTreeSet<usize> = list.iter().copied().collect();
            self.checked.retain(|id| {
                self.results
                    .by_id
                    .get(id)
                    .is_some_and(|i| shown.contains(i))
            });
        }
        if !list
            .iter()
            .any(|i| self.cards[*i].id() == self.prefs.selected)
        {
            self.choose(
                list.first()
                    .map_or_else(String::new, |i| self.cards[*i].id().to_owned()),
            );
        }
        self.results.list = list;
        self.count_scopes();
    }
    fn mark(&mut self, ids: &[String], edit: impl Fn(&mut materials::Mark)) {
        for id in ids {
            edit(self.book.mark(id));
        }
        self.updated(ids);
    }
}

impl Desk {
    pub fn import_material(&mut self) {
        self.materials.open = true;
        self.pick_material_file(Next::Image);
    }
    pub fn reference_from_file(&mut self) {
        self.pick_material_file(Next::Reference);
    }
    fn pick_material_file(&mut self, kind: Next) {
        if self.materials.picker.is_none() && self.materials.pending.is_none() {
            self.materials.picker = Some(kind);
            self.requests.push(Request::Open);
        }
    }
    pub fn material_opened(&mut self, path: PathBuf) {
        self.materials.scan_failed = false;
        let next = self.materials.picker.take().unwrap_or(Next::Image);
        if next == Next::Image {
            self.materials.open = true;
        }
        if self.materials.pending.is_some() {
            self.materials.fail("已有一个导入请求，请完成后再选择文件");
            return;
        }
        self.materials.pending = Some((path, next));
    }
    pub fn material_destination(&mut self, path: Option<PathBuf>) {
        let Some(destination) = self.materials.destination.take() else {
            return;
        };
        if let Some(path) = path
            && let Err(e) = self.write_material(path, destination)
        {
            self.materials.fail(e);
        }
    }
    pub(crate) fn begin_materials_frame(&mut self) {
        let active = self.materials.open;
        if !active{self.materials.choosing_pattern=false;}
        let low = self.limit_previews();
        let shelf = &mut self.materials;
        shelf.touch = self.android;
        shelf.viewports.clear();
        shelf.board_control = None;
        shelf.cache.begin_frame(low, self.android, self.max_texture, self.frame_count, self.paint.busy());
        shelf.has_selection = self.editor.doc().selection.is_some();
        shelf.has_embedded = Material::has_embedded(self.editor.doc());
        shelf.tint = self.color;
        if shelf.changed && shelf.loaded {
            shelf.rebuild();
        }
    }
    pub fn materials_ui(&mut self, ctx: &Context) {
        let active = self.materials.open;
        let shelf = &mut self.materials;
        let free = !self.projects.modal() && !self.catalogue.studio;
        if !free || shelf.loupe || shelf.form.is_some() {
            shelf.dragging.cancel();
        }
        if !shelf.handle_drag(ctx, &self.view) {
            shelf.dragging.clear_zones();
            if !active && !shelf.prefs.refs.is_empty() && free {
                shelf.reference_board(ctx, self.view.rect);
            }
            if !active && shelf.prefs.palette && free {
                shelf.quick_palette(ctx);
            }
            if active {
                shelf.browser(ctx);
            }
            if shelf.loupe {
                shelf.loupe_ui(ctx);
            }
            if shelf.form.is_some() {
                shelf.form_ui(ctx);
            }
        }
        if !shelf.gesture.active()
            && shelf.reference_changed
            && !ctx.input(|i| i.pointer.any_down())
        {
            shelf.reference_changed = false;
            shelf.dirty = true;
        }
        if let Some(action) = self.materials.action.take()
            && let Err(message) = self.material_action(action)
        {
            self.message.clone_from(&message);
            self.materials.fail(message);
        }
        if self.materials.open != self.materials.was_open
            || self.materials.changed && self.materials.loaded
        {
            ctx.request_repaint();
        }
        self.schedule_material_previews(ctx);
    }
}
impl Desk{
    pub(crate) fn open_pattern_shelf(&mut self,create:bool){
        let panel=&mut self.materials;
        panel.choosing_pattern=true;
        panel.open=true;
        panel.kind=Kind::Pattern;
        panel.many=false;
        panel.scope(Scope::Kind(Kind::Pattern));
        panel.card_tab=0;
        if create{
            panel.title=format!("{} 图案",self.editor.doc().active_layer().name);
            panel.trim=false;panel.form=Some(Form::Capture);
        }
        self.context.request_repaint();
    }
}
