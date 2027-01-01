use super::*;
use mousedraw_workset::Context;
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ReadMode {
    /// External sources always open as independent projects.
    Import,
    Library,
    Repair,
    Resume,
    Version(u64),
}
pub struct Opened {
    pub doc: Document,
    pub title: String,
    pub origin: Option<PathBuf>,
    pub base: Option<mds::Stamp>,
    pub warnings: Vec<String>,
}
pub struct RestorePoint {
    pub title: String,
    pub path: PathBuf,
    pub age: Duration,
    pub len: u64,
}
fn scan(store: PathBuf, mut budget:usize,ctx: &Context) -> Result<Vec<RestorePoint>, String> {
    if !store.is_absolute() || !store.try_exists().map_err(|e| e.to_string())? {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    // Keep cancellation at every entry, but pace actual work. Under
    // thermal pressure a per-entry delay can cost far more than reading
    // all the small recovery headers. Recheck after every long file.
    let mut slice = std::time::Instant::now();
    for file in fs::read_dir(&store).map_err(|e| e.to_string())?.flatten() {
        if ctx.cancelled() || slice.elapsed() >= Duration::from_millis(1) {
            ctx.checkpoint()?;
            slice = std::time::Instant::now();
        }
        if !file.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let path = file.path();
        if path.extension().and_then(|p|p.to_str())==Some("mdcache"){
            mds::JournalCache::sweep_with_limit(&path,budget);
            continue;
        }
        if path.extension().and_then(|p| p.to_str()) != Some("mds") {
            continue;
        }
        let Ok(info) = file.metadata() else {
            continue;
        };
        let age = info
            .modified()
            .ok()
            .and_then(|m| m.elapsed().ok())
            .unwrap_or_default();
        // Keep a recoverable file in the list even if its directory is
        // damaged or too large for this scan. Opening it gets a new budget.
        let charge=path.as_os_str().len().saturating_mul(2).saturating_add(1024);
        budget=budget.checked_sub(charge).ok_or("恢复目录过大，请整理已保存的恢复副本")?;
        let title = fs::File::open(&path).ok()
            .and_then(|file|mds::Reader::new_with_limit(file,budget.saturating_sub(8192)).ok())
            .and_then(|reader| {
                let label = reader.metadata("mousedraw.recovery.title")?;
                if label.len()>4096{return None;}
                serde_json::from_str::<String>(label)
                    .ok()
                    .map(|t| safe_name(&t))
            })
            .unwrap_or_else(|| {
                format!(
                    "恢复副本  {}",
                    name(&path).chars().take(12).collect::<String>()
                )
            });
        files.push(RestorePoint {
            title,
            path,
            age,
            len: info.len(),
        });
    }
    if ctx.cancelled() { ctx.checkpoint()?; }
    files.sort_by_key(|r| r.age);
    Ok(files)
}
fn read(path: PathBuf, mode: ReadMode, limit: usize, ctx: &Context) -> Result<Opened, String> {
    let mut prefix = [0; 8];
    let mut source = fs::File::open(&path).map_err(|e| e.to_string())?;
    source
        .read_exact(&mut prefix)
        .map_err(|e| format!("无法读取文件  {e}"))?;
    if &prefix != mds::MAGIC
        && &prefix != mousedraw_legacy::MAGIC
        && &prefix != mousedraw_legacy::MDRAW
    {
        let mut backup = [0; 8];
        if source.seek(SeekFrom::Start(4096)).is_ok()
            && source.read_exact(&mut backup).is_ok()
            && &backup == mds::MAGIC
        {
            prefix = backup;
        }
    }
    drop(source);
    ctx.checkpoint()?;
    let mut warnings = Vec::new();
    let mut base = None;
    let mut title = name(&path);
    let mut doc = if &prefix == mds::MAGIC {
        match mode {
            ReadMode::Repair => {
                let rescued = mds::recover_with_limit(&path, limit, ctx)?;
                warnings = rescued.warnings;
                title.push_str(" - 修复");
                rescued.doc
            }
            ReadMode::Version(generation) => {
                title.push_str(&format!(" - 版本 {generation}"));
                mds::load_version_for_editing(&path, generation, limit, ctx)?
            }
            ReadMode::Import | ReadMode::Library | ReadMode::Resume => {
                let (doc, stamp) = if mode == ReadMode::Import {
                    mds::load_for_placement(&path, limit, ctx)?
                } else {
                    mds::load_for_editing(&path, limit, ctx)?
                };
                if let Some(newer)=stamp.incomplete_newer(){
                    // A partially transferred cloud file can end exactly
                    // at an older, valid root. Never make this fallback the
                    // base of an automatic in-place save or compaction.
                    warnings.push(format!(
                        "第 {} 次提交的数据不完整，已恢复到第 {} 次提交并打开为独立工程。请保留原件，核对完整副本后另存。",
                        newer.generation,stamp.generation
                    ));
                    if mode!=ReadMode::Resume{
                        title.push_str(&format!(" - 恢复到版本 {}",stamp.generation));
                    }
                }else if mode == ReadMode::Library {
                    base = Some(stamp);
                }
                doc
            }
        }
    } else if &prefix == b"MDS\x1a0001" || &prefix == b"MDRAW001" {
        let legacy = mousedraw_legacy::read(&path, mode == ReadMode::Repair, limit, ctx)?;
        warnings = legacy.warnings;
        warnings.insert(
            0,
            "原工程将保持不变，本次编辑保存在新的 MDS 2 文件中。".into(),
        );
        if mode == ReadMode::Repair {
            title.push_str(" - 修复");
        }
        let mut imported=legacy.doc;
        let remaining=limit.saturating_sub(mds::document_charge(&imported,limit,ctx)?);
        warnings.extend(mousedraw_legacy::complete_masks(&mut imported,mode==ReadMode::Repair,remaining,ctx)?);
        imported
    } else if matches!(mode, ReadMode::Import | ReadMode::Library) {
        let imported = mousedraw_interchange::open(&path, limit, ctx)?;
        warnings=imported.warnings;
        imported.doc
    } else {
        return Err("文件标识无效，无法读取为 MouseDraw 工程".into());
    };
    let local_editable = matches!(mode, ReadMode::Library | ReadMode::Resume | ReadMode::Version(_));
    if &prefix==mds::MAGIC{
        if mode==ReadMode::Repair{
            let rest=limit.saturating_sub(mds::document_charge(&doc,limit,ctx)?);
            warnings.extend(mousedraw_refine::repair_with_limit(&mut doc,rest,ctx)?);
            let remaining=limit.saturating_sub(mds::document_charge(&doc,limit,ctx)?);
            warnings.extend(mousedraw_legacy::complete_masks(&mut doc,true,remaining,ctx)?);
        }else if local_editable{
            warnings.extend(mousedraw_interchange::guard_local_editable(&mut doc,limit,ctx)?);
        }else{
            warnings.extend(mousedraw_interchange::guard_native(&mut doc,limit,ctx)?);
        }
    }
    if &prefix==mds::MAGIC&&doc.metadata.contains_key(mousedraw_psd::CHANNELS_KEY){
        // Older native projects can carry a raw Photoshop channel directory.
        // Promote the in-memory copy only, retaining the current on-disk stamp.
        // Completing masks or sanitizing the frame may have changed the
        // resident pages since the guard. Recount before allocating metadata.
        let retained = if local_editable {
            mds::editable_postload_charge(&doc, limit, ctx)?
        } else {
            mds::document_charge(&doc, limit, ctx)?
        };
        let available = limit.saturating_sub(retained);
        match mousedraw_psd::upgrade_channels(&mut doc,available,ctx){
            Ok(notes)=>warnings.extend(notes),
            Err(e)=>{
                ctx.checkpoint()?;
                warnings.push(format!("已保留 Photoshop 通道原数据，暂时无法加入通道面板。{e}"));
            }
        }
    }
    if mode == ReadMode::Resume {
        if let Some(v) = doc.metadata.remove("mousedraw.recovery.title")
            && let Ok(s) = serde_json::from_str::<String>(&v)
        {
            title = safe_name(&s);
        }
        title.push_str(" - 恢复");
        warnings.push("已从本地记录恢复为独立工程。保存后仍可从恢复列表打开原副本。".into());
    }
    ctx.checkpoint()?;
    doc.validate()?;
    Ok(Opened {
        doc,
        title,
        origin: Some(path),
        base,
        warnings,
    })
}
impl Desk {
    pub fn read_project(&mut self, path: PathBuf, mode: ReadMode) {
        if !self.can_leave_fill() || !self.selection_finish() || !self.actions_finish()
            || self.keep_canvas_draft() { return; }
        if mode == ReadMode::Library
            && let Some(id) = self.projects.contains(&path)
        {
            self.choose_tab(id);
            return;
        }
        if self.projects.opening.is_some() || self.projects.ready.is_some() {
            self.message = "请等待当前工程载入完成".into();
            return;
        }
        if self.gallery.open {
            self.gallery.pause_covers();
        }
        #[cfg(feature = "open-probe")]
        crate::open_probe::event("admit");
        let budget = self.resources.limits.bytes();
        match self.resources.queue().and_then(|pool| {
            #[cfg(feature = "open-probe")]
            crate::open_probe::admission(pool.stats());
            pool.submit(Priority::Interactive, budget, move |ctx| {
                #[cfg(feature = "open-probe")]
                crate::open_probe::event("read");
                let result = read(path, mode, budget, ctx);
                #[cfg(feature = "open-probe")]
                crate::open_probe::event(if result.is_ok() { "decoded" } else { "failure" });
                result
            })
        }) {
            Ok(t) => {
                self.projects.opening = Some(t);
                self.message = "正在读取工程…".into();
                self.context.request_repaint();
            }
            Err(e) => self.message = e,
        }
    }
    pub fn scan_recovery(&mut self, pool: &Scheduler) {
        let store = self.projects.store.clone();
        if self.projects.rescan.is_some() {
            return;
        }
        let budget=pool.stats().memory_limit.min(mds::HISTORY_RESERVATION);
        let scan = pool.submit(Priority::Background,budget, move |ctx| scan(store,budget, ctx));
        match scan {
            Ok(t) => self.projects.rescan = Some(t),
            Err(e) => self.message = e,
        }
    }
    pub fn file_history(&mut self) {
        let Some(path) = self.projects.current.path.clone() else {
            self.message = "请先保存当前工程".into();
            return;
        };
        let key = self.projects.current.key;
        self.projects.versions.clear();
        match self.resources.queue().and_then(|p| {
            let budget=p.stats().memory_limit.min(mds::HISTORY_RESERVATION);
            p.submit(Priority::Background,budget, move |ctx| {
                mds::history_with_limit(path,budget, ctx)
            })
        }) {
            Ok(t) => {
                self.projects.listing = Some((key, t));
                self.projects.history_open = true;
            }
            Err(e) => self.message = e,
        }
    }
    pub(super) fn poll_loads(&mut self, pool: &Scheduler) {
        if !self.projects.recovering_scanned {
            self.projects.recovering_scanned = true;
            if self.data.is_absolute() {
                self.scan_recovery(pool);
            }
        }
        let p = &mut self.projects;
        if let Some((path, t)) = &mut p.archiving
            && let Some(result) = t.try_take()
        {
            match result {
                Ok(()) => p.recovery.retain(|r| r.path != *path),
                Err(e) => self.message = e,
            }
            p.archiving = None;
        }
        if let Some(job) = &mut p.rescan
            && let Some(result) = job.try_take()
        {
            p.rescan = None;
            match result {
                Ok(mut files) => {
                    files.retain(|r| {
                        p.current.io.log_path != r.path
                            && p.tabs.iter().all(|t| t.file.io.log_path != r.path)
                    });
                    p.recovery = files;
                    if !p.recovery.is_empty() {
                        p.restore_open = true;
                    }
                }
                Err(e) => self.message = e,
            }
        }
        if let Some((key, job)) = &mut p.listing
            && let Some(result) = job.try_take()
        {
            if *key == p.current.key {
                match result {
                    Ok(mut versions) => {
                        versions.sort_by_key(|v| std::cmp::Reverse(v.generation));
                        p.versions = versions;
                    }
                    Err(e) => self.message = e,
                }
            }
            p.listing = None;
        }
        if let Some(task) = &mut p.opening
            && let Some(result) = task.try_take()
        {
            #[cfg(feature = "open-probe")]
            crate::open_probe::event("adopt");
            p.opening = None;
            if let Some(staged)=p.android_staged.take(){
                self.requests.push(Request::ReleaseAndroidCopy(staged));
            }
            match result {
                Ok(doc) => p.ready = Some(doc),
                Err(e) => {
                    self.message = e;
                    p.report_open = true;
                    p.current.warning.push(self.message.clone());
                }
            }
        }
        if self.input.contact.is_none()
            && !self.paint.busy()
            && !self.editor.drawing()
            && !self.close
            && p.leaving.is_none()
            && p.ready.is_some()
            && (self.pending_canvas_draft().is_some() || self.selection_finish())
            && let Some(opened) = self.projects.ready.take()
        {
            self.install_project(opened);
        }
    }
    pub(super) fn install_project(&mut self, opened: Opened) {
        self.install_at(opened, false);
    }
    /// Keep a generated copy in a new tab without changing the input
    /// target, even when the current editor is in the middle of a stroke.
    pub(crate) fn open_generated_background(&mut self, doc: Document, title: String) {
        self.install_at(Opened {
            doc,
            title,
            origin: None,
            base: None,
            warnings: vec![],
        }, true);
    }
    fn install_at(&mut self, opened: Opened, background: bool) {
        let Opened {
            doc,
            title,
            origin,
            base,
            warnings,
        } = opened;
        let mut file = Project::blank(&self.projects.root, &self.projects.store);
        file.title = safe_name(&title);
        file.warning = warnings;
        let mut editor = Editor::new(doc);
        if let Some(stamp) = base {
            file.io.generation_count = stamp.generation;
            file.base = Some(stamp);
            file.path = origin;
            if let Some(dir) = file.path.as_deref().and_then(Path::parent) {
                file.directory = dir.to_owned();
            }
        } else {
            file.source = origin;
            editor.mark_dirty();
            if self.data.is_absolute() {
                file.io.request(Destination::Library);
            }
        }
        let draft = self.pending_canvas_draft();
        if background || draft.is_some() {
            // Imported and generated documents can finish while a local form
            // owns the current editor. Install a real independent tab, leaving
            // the form, selection, undo bank and input target untouched.
            self.projects.tabs.push(Tab::background(file, editor, self.now));
            if let Some(message) = draft {
                self.message = format!("新工程已在后台打开。{message}");
            }
            self.context.request_repaint();
            return;
        }
        self.activate_editor(file, editor, Default::default(), None);
        #[cfg(feature = "open-probe")]
        crate::open_probe::event("installed");
        self.message = String::new();
        self.projects.blank = false;
    }
}

#[cfg(test)]
mod admission;

#[cfg(test)]
mod import_safety {
    use super::*;
    use mousedraw_canvas::{Depth,Layer};
    use mousedraw_psd::Format;

    #[test]
    fn cancelling_a_short_recovery_scan_does_not_publish_a_partial_index() {
        use std::sync::{Arc, atomic::AtomicBool};
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("draft.mds");
        fs::write(&file, b"unreadable").unwrap();
        let stop = Context::from_stop(Arc::new(AtomicBool::new(true)));
        assert!(scan(dir.path().into(), 2 << 20, &stop).is_err());
        let next = scan(dir.path().into(), 2 << 20, &Context::standalone()).unwrap();
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].path, file);
        assert_eq!(fs::read(file).unwrap(), b"unreadable");
    }

    #[test]
    fn a_small_scan_keeps_large_recovery_documents_available_without_decoding_their_titles(){
        let dir=tempfile::tempdir().unwrap();
        let ctx=Context::standalone();
        let file=dir.path().join("abc-12-34.mds");
        let mut d=Document::new(4,3,Depth::Sixteen).unwrap();
        d.metadata.insert("mousedraw.recovery.title".into(),"\"蓝色练习\"".into());
        d.metadata.insert("synthetic".into(),format!("\"{}\"","x".repeat(96<<10)).into());
        let base=mds::checkpoint(&file,&d,None,8,&ctx).unwrap().stamp;
        let small=scan(dir.path().into(),64<<10,&ctx).unwrap();
        assert_eq!(small.len(),1);
        assert_eq!(small[0].path,file);
        assert!(small[0].title.starts_with("恢复副本"));
        let normal=scan(dir.path().into(),2<<20,&ctx).unwrap();
        assert_eq!(normal[0].title,"蓝色练习");
        assert_eq!(mds::stamp(&file).unwrap(),base);
    }

    #[test]
    fn a_partial_sync_is_an_independent_foreground_recovery_before_paste_or_conversion(){
        let temp=tempfile::tempdir().unwrap();
        let path=temp.path().join("cloud-copy.mds");
        let ctx=Context::standalone();
        let budget=32<<20;
        let mut doc=Document::new(8,7,Depth::Sixteen).unwrap();
        let pixel=[65535,7,1234,0];
        doc.active_mut().pixels.row_mut(4,5,8)[0]=pixel;
        doc.metadata.insert("mousedraw.recovery.title".into(),"\"练习\"".into());
        let first=mds::checkpoint(&path,&doc,None,177,&ctx).unwrap().stamp;
        doc.active_mut().pixels.row_mut(4,5,8)[0]=[99;4];
        let second=mds::checkpoint(&path,&doc,Some(&first),13,&ctx).unwrap().stamp;
        let whole=fs::read(&path).unwrap();
        let healthy=read(path.clone(),ReadMode::Library,budget,&ctx).unwrap();
        assert_eq!(healthy.base.as_ref(),Some(&second));
        assert!(healthy.warnings.is_empty());
        // The provider returns exactly the old length, with an intact second
        // commit header. Size matching alone cannot identify this state.
        let short=&whole[..first.len()as usize];
        fs::write(&path,short).unwrap();
        for mode in [ReadMode::Library,ReadMode::Import,ReadMode::Resume,ReadMode::Repair]{
            let opened=read(path.clone(),mode,budget,&ctx).unwrap();
            assert!(opened.base.is_none());
            assert_eq!(opened.doc.active_layer().pixels.pixel(4,5),pixel);
            assert!(opened.warnings.iter().any(|s|s.contains("第 2 次提交")&&s.contains("恢复到第 1 次提交")));
            let mut desk=Desk::new(Default::default(),false,None);
            desk.install_project(opened);
            assert!(desk.projects.report_open);
            assert!(desk.projects.current.base.is_none()&&desk.projects.current.path.is_none());
            assert_eq!(desk.projects.current.source.as_deref(),Some(path.as_path()));
            assert!(desk.editor.unsaved());
            assert_eq!(fs::read(&path).unwrap().as_slice(),short);
        }
        for result in [
            mousedraw_interchange::open(&path,budget,&ctx),
            mousedraw_interchange::open_merged(&path,budget,&ctx),
            mousedraw_interchange::from_bytes(short,budget,&ctx),
        ]{
            assert!(result.is_err_and(|e|e.contains("第 2 次提交")&&e.contains("另存")));
        }
        assert_eq!(fs::read(&path).unwrap().as_slice(),short);
        assert_eq!(mousedraw_interchange::from_bytes(&whole,budget,&ctx).unwrap().doc
            .active_layer().pixels.pixel(4,5),[99;4]);
    }

    #[test]
    fn native_open_and_recovery_remove_active_fields_before_publishing_any_snapshot(){
        let dir=tempfile::tempdir().unwrap();
        let ctx=Context::standalone();
        let path=dir.path().join("drawing.mds");
        let mut doc=Document::new(53,34,Depth::Sixteen).unwrap();
        doc.active_mut().pixels.row_mut(4,7,53)[0]=[271,777,5799,35287];
        let mut project=mousedraw_refine::Project::default();
        let mut frame=mousedraw_refine::Frame::new([2,1,7,9]);
        frame.prompt="旧图".into();project.boxes.push(frame);
        project.write(&mut doc).unwrap();
        let mut meta:serde_json::Value=serde_json::from_str(&doc.metadata["mds1.root"]).unwrap();
        meta["extra"]["boxes"][0]["transport"]=serde_json::json!({"token":"example","autoUpload":true,"custom":"保留"});
        doc.metadata.insert("mds1.root".into(),meta.to_string().into());
        mds::save(&path,&doc,None,1,&ctx).unwrap();
        let original=fs::read(&path).unwrap();
        let limit=64<<20;
        let inspect=|cleaned:&Document|{
            let root=&cleaned.metadata["mds1.root"];
            assert!(!root.contains("example"));assert!(!root.contains("autoUpload"));
            assert!(root.contains("保留"));
            assert_eq!(mousedraw_refine::Project::read(cleaned).unwrap().boxes[0].prompt,"旧图");
            assert_eq!(cleaned.layers[0].pixels.pixel(4,7),[271,777,5799,35287]);
        };
        for kind in [ReadMode::Import,ReadMode::Library,ReadMode::Version(1),ReadMode::Resume,ReadMode::Repair]{
            let opened=read(path.clone(),kind,limit,&ctx).unwrap();
            inspect(&opened.doc);
            assert!(!opened.warnings.is_empty());
        }
        inspect(&mousedraw_interchange::open(&path,limit,&ctx).unwrap().doc);
        inspect(&mousedraw_interchange::from_bytes(&original,limit,&ctx).unwrap().doc);
        assert_eq!(fs::read(&path).unwrap(),original);
    }
    #[test]
    fn spot_planes_from_a_photoshop_file_or_older_mds_are_visible_without_saving_over_the_source(){
        let dir=tempfile::tempdir().unwrap();
        let ctx=Context::standalone();
        let budget=64<<20;
        let mut d=Document::new(20,7,Depth::Sixteen).unwrap();
        let mut ink=mousedraw_canvas::Tiles::default();
        ink.row_mut(19,6,20)[0][3]=38503;
        d.planes.insert("psd.channel.0".into(),ink);
        d.metadata.insert(mousedraw_psd::CHANNELS_KEY.into(),
            r##"[{"plane":"psd.channel.0","name":"专色","display":"spot","color":"#cc3399","opacity":0.73}]"##.into());
        let src=dir.path().join("spot.psd");
        mousedraw_psd::write(fs::File::create(&src).unwrap(),&d,Format::Psd,budget,&ctx).unwrap();
        let mds_path=dir.path().join("previous.mds");
        mds::save(&mds_path,&d,None,41,&ctx).unwrap();
        for (path,legacy) in [(src,false),(mds_path,true)]{
            let original=fs::read(&path).unwrap();
            let opened=read(path.clone(),ReadMode::Library,budget,&ctx).unwrap();
            assert_eq!(opened.base.is_some(),legacy);
            let channels=mousedraw_selection::channels(&opened.doc).unwrap();
            assert_eq!(channels.len(),1);
            let c=&channels[0];
            assert_eq!(c.display,mousedraw_selection::Display::Spot);
            assert_eq!(c.color,[204,51,153]);
            assert_eq!(c.opacity,0.73);
            assert_eq!(opened.doc.planes[&c.key()].pixel(19,6)[3],38503);
            assert_eq!(fs::read(&path).unwrap(),original);
            if legacy{assert_eq!(opened.base.unwrap(),mds::stamp(&path).unwrap());}
        }
    }

    #[test]
    fn layered_artwork_never_grants_write_access_to_the_import_source(){
        let dir=tempfile::tempdir().unwrap();
        let ctx=Context::standalone();
        let budget=64<<20;
        let mut doc=Document::new(18,7,Depth::Sixteen).unwrap();
        let pixel=[1902,37,63400,32897];
        doc.paper=None;
        doc.active_mut().pixels.row_mut(2,5,18)[0]=pixel;
        doc.layers.push(Layer::empty(2,"次图层"));
        for (extension,kind) in [("psd",Some(Format::Psd)),("psb",Some(Format::Psb)),("ora",None)] {
            let src=dir.path().join(format!("分层.{extension}"));
            let file=fs::File::create(&src).unwrap();
            if let Some(format)=kind{
                mousedraw_psd::write(file,&doc,format,budget,&ctx).unwrap();
            }else{
                mousedraw_interchange::write_ora(file,&doc,budget,&ctx).unwrap();
            }
            let bytes=fs::read(&src).unwrap();
            let opened=read(src.clone(),ReadMode::Library,budget,&ctx).unwrap();
            assert!(opened.base.is_none());
            assert_eq!(opened.doc.layers.len(),2);
            assert_eq!(opened.doc.depth,Depth::Sixteen);
            assert_eq!(opened.doc.layers[0].pixels.pixel(2,5),pixel);
            let mut desk=Desk::new(Default::default(),false,None);
            desk.install_project(opened);
            assert_eq!(desk.projects.current.source.as_deref(),Some(src.as_path()));
            assert!(desk.projects.current.path.is_none());
            assert!(desk.editor.unsaved());
            let dest=src.with_extension(format!("{extension}.mds"));
            mds::save(&dest,desk.editor.doc(),None,1,&ctx).unwrap();
            assert_eq!(mds::load(&dest,&ctx).unwrap().0.layers[0].pixels.pixel(2,5),pixel);
            assert_eq!(fs::read(&src).unwrap(),bytes);
        }
    }
}
