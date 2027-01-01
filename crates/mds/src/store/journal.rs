//! A private, reusable copy of a *saved* recovery log. No reference to a
//! project file is ever emitted. The hot .mds entry is self contained.
//! Only app-generated, exactly identified recovery logs can be parked.
//! Call filesystem methods on a workset thread.
use super::*;
use std::{path::PathBuf,sync::{Arc,Mutex},time::{Duration,Instant}};

const WINDOW:Duration=Duration::from_secs(90);
const MAX_BYTES:u64=1024<<20;
const MIN_BYTES:u64=256<<10;
const MAX_GENERATIONS:u64=192;
const EXT:&str="mdcache";

#[derive(Default,Clone)]
pub struct JournalCache(Arc<Mutex<Option<Idle>>>);

struct Idle{
    live:PathBuf,
    name:PathBuf,
    held:File,
    stamp:Stamp,
    since:Instant,
}

fn private_name(path:&Path)->bool{
    let Some(name)=path.file_stem().and_then(|s|s.to_str()) else{return false;};
    let mut parts=name.split('-');
    [32usize,8,16].into_iter().all(|n|parts.next().is_some_and(|s|{
        !s.is_empty()&&s.len()<=n&&s.bytes().all(|c|c.is_ascii_hexdigit())
    }))&&parts.next().is_none()
}

fn cache_name(path:&Path,stamp:&Stamp)->PathBuf{
    let digest=stamp.digest().iter().map(|v|format!("{v:02x}")).collect::<String>();
    path.with_extension(format!("{digest}.{EXT}"))
}
fn eligible(dir:&Path,stamp:&Stamp)->bool{
    // Reuse is optional *only after* the exact project revision is durable.
    // A short series of broad, noisy brushes can outgrow hundreds of line
    // edits. Bound the dead tail without scanning or rewriting any tiles.
    // Scale with the encoded base so a large project with small edits
    // keeps its incremental cache. Never truncate an active recovery log.
    let cap = stamp.cache.as_ref().and_then(|c| c.journal_start)
        .map_or(MAX_BYTES, |base| base.saturating_add(
            base.saturating_mul(2).clamp(12 << 20, 128 << 20)).min(MAX_BYTES));
    (MIN_BYTES..=cap).contains(&stamp.len())&&stamp.generation<=MAX_GENERATIONS
        &&space(dir,(384<<20).max(stamp.len().saturating_mul(2))).is_ok()
}

impl Drop for Idle{
    fn drop(&mut self){
        // This optional name is never the recovery or project name. If
        // someone has replaced or edited it, leave their file alone.
        if writable_path(&self.name,&self.held).is_ok()
            &&info(&self.held).ok().as_ref()==Some(&self.stamp.file){
            let _=fs::remove_file(&self.name);
        }
    }
}

impl JournalCache{
    /// Only retarget this parked journal's own descriptors. A busy, expired
    /// or different cache is a miss. Resume still checks the locked file.
    pub fn try_rebind(&self, path: &Path, thaw: &mousedraw_workset::VerifiedThaw) -> usize {
        let Ok(mut slot) = self.0.try_lock() else { return 0 };
        let Some(entry) = slot.as_mut() else { return 0 };
        if entry.live != path || entry.since.elapsed() >= WINDOW { return 0; }
        entry.stamp.rebind(thaw)
    }

    /// Retire a log only after the matching project revision is durable,
    /// or after explicit discard. An unsupported filesystem or low free
    /// space uses the original remove-and-rebuild strategy.
    pub fn retire(&self,path:&Path,expected:&Stamp,reuse:bool,ctx:&Context)->Result<bool>{
        ctx.checkpoint()?;
        if !path.is_absolute() || path.extension().and_then(|v|v.to_str())!=Some("mds")||!private_name(path){
            return Err("恢复文件名不属于应用会话，已保留".into());
        }
        if !path.try_exists().map_err(io)?{return Ok(false);}
        // Inspect only the locked commit, never a larger unrelated file
        // swapped in after the caller reserved this stamp's directory.
        let mut held=locked(path,expected)?;
        if Reader::at(&mut held,expected.head,expected.directory_reservation())?
            .metadata("mousedraw.recovery.title").is_none(){
            return Err("无法确认恢复文件来源，已保留".into());
        }
        let dir=directory(path);
        if reuse&&eligible(dir,expected){
            let name=cache_name(path,expected);
            ctx.checkpoint()?;
            // Two short-lived names for the SAME private log only. Never
            // hard-link a project into this directory. Creation is exclusive.
            if fs::hard_link(path,&name).is_ok(){
                let entry=Idle{live:path.to_owned(),name,held,stamp:expected.clone(),since:Instant::now()};
                check_path(&entry.name,&entry.held)?;
                check_path(path,&entry.held)?;
                fs::remove_file(path).map_err(io)?;
                let old=self.0.lock().unwrap_or_else(|e|e.into_inner()).replace(entry);
                drop(old);
                return Ok(true);
            }
        }
        ctx.checkpoint()?;
        current(path,&mut held,expected)?;
        fs::remove_file(path).map_err(io)?;
        Ok(false)
    }

    /// Activate the unmodified base before appending any more data. A
    /// crash before reactivation can only leave already-saved work parked.
    /// Success transfers the exact stamp, including the COW tile table.
    pub fn resume(&self,path:&Path,ctx:&Context)->Result<Option<Stamp>>{
        ctx.checkpoint()?;
        let Some(mut entry)=self.take_if(|e|e.live==path)else{return Ok(None);};
        if entry.since.elapsed()>=WINDOW||!eligible(directory(path),&entry.stamp)
            ||current(&entry.name,&mut entry.held,&entry.stamp).is_err(){
            return Ok(None);
        }
        ctx.checkpoint()?;
        if let Err(e)=fs::hard_link(&entry.name,path){
            if e.kind()==std::io::ErrorKind::AlreadyExists||path.try_exists().map_err(io)?{
                return Err(CONFLICT.into());
            }
            return Ok(None);
        }
        // The normal incremental writer validates identity again and syncs
        // the commit. No cancellation point after this name goes live.
        check_path(path,&entry.held)?;
        let _=sync_parent(directory(path));
        Ok(Some(entry.stamp.clone()))
    }

    fn take_if(&self,f:impl FnOnce(&Idle)->bool)->Option<Idle>{
        let mut guard=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if guard.as_ref().is_some_and(f){guard.take()}else{None}
    }

    /// Lightweight next wake calculation. No filesystem access or waiting
    /// for the I/O worker, even while it is retiring a large log.
    pub fn remaining(&self)->Option<Duration>{
        match self.0.try_lock(){
            Ok(cache)=>cache.as_ref().map(|e|WINDOW.saturating_sub(e.since.elapsed())),
            Err(_)=>Some(Duration::from_millis(100)),
        }
    }
    pub fn discard(&self,path:&Path){
        drop(self.take_if(|e|e.live==path));
    }
    pub fn evict(&self,force:bool){
        drop(self.take_if(|e|force||e.since.elapsed()>=WINDOW));
    }

    /// A crash releases the OS file lock. Remove only the inactive cache
    /// name with a matching session stem, directory digest and private title.
    /// Active .mds names and non-matching files are never removed by a scan.
    pub fn sweep(path:&Path){
        Self::sweep_with_limit(path,LIMIT);
    }

    /// A startup scan never removes an entry whose directory cannot be
    /// validated inside its allowance. A future scan may try again.
    pub fn sweep_with_limit(path:&Path,budget:usize){
        if path.extension().and_then(|n|n.to_str())!=Some(EXT)
            || !fs::symlink_metadata(path).is_ok_and(|m|m.is_file()&&m.len()<=MAX_BYTES){return;}
        let live=path.with_extension("").with_extension("mds");
        if !private_name(&live){return;}
        let Ok(mut input)=File::open(path)else{return;};
        let Ok(before)=info(&input)else{return;};
        let Ok(head)=Head::read(&mut input)else{return;};
        let expected=Stamp::from_head(head,before,None);
        if cache_name(&live,&expected)!=path{return;}
        let Ok(reader)=Reader::at(input,head,budget)else{return;};
        if reader.metadata("mousedraw.recovery.title").is_none(){return;}
        drop(reader);
        let Ok(held)=locked(path,&expected)else{return;};
        if check_path(path,&held).is_ok(){let _=fs::remove_file(path);}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    use crate::{checkpoint_log,load,save};
    use mousedraw_canvas::Depth;

    fn document()->Document{
        let mut d=Document::new(256,256,Depth::Sixteen).unwrap();
        d.metadata.insert("mousedraw.recovery.title".into(),"\"Seed\"".into());
        let mut s=17u32;
        for y in 0..256{
            for x in [0,128]{
                for v in d.active_mut().pixels.row_mut(x,y,256){
                    for n in v{
                        s=s.wrapping_mul(1664525).wrapping_add(1013904223);
                        *n=(s>>16)as u16;
                    }
                }
            }
        }
        d
    }

    #[test]
    fn wake_rebinds_only_the_matching_idle_log_and_keeps_its_own_offsets() {
        use mousedraw_canvas::Tiles;
        use mousedraw_workset::Spool;
        let ctx = Context::standalone();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("abc0-ef-7.mds");
        let project = dir.path().join("project.mds");
        // Put another generation before the project's mask. There must be
        // no way to read this mask from the log at the project's offset.
        let seed = save(&project, &document(), None, 1, &ctx).unwrap().stamp;
        let mut doc = document();
        let mut mask = Tiles::default();
        mask.row_mut(0, 0, 256)[0] = [33, 77, 257, 0];
        doc.active_mut().mask = Some(mask);
        let mut main = save(&project, &doc, Some(&seed), 2, &ctx).unwrap().stamp;
        let log = checkpoint_log(&path, &doc, None, 2, &ctx).unwrap().stamp;
        let axis = crate::Axis::Mask(doc.active);
        let location = |s: &Stamp| {
            s.cache.as_ref().unwrap().planes[&axis].pages.get(&[0, 0]).unwrap().1
        };
        let old_block = location(&log);
        assert_ne!(old_block.at, location(&main).at);
        let cache = JournalCache::default();
        assert!(cache.retire(&path, &log, true, &ctx).unwrap());
        let disk = Spool::new(dir.path(), 8 << 20).unwrap();
        let frozen = disk.freeze_owned_history(doc, None, 8 << 20, &ctx).unwrap();
        let thaw = frozen.thaw_verified(&ctx, 8 << 20).unwrap();
        assert_eq!(cache.try_rebind(&path, &thaw), 0); // log still shared
        drop(log);
        let held = cache.0.lock().unwrap();
        assert_eq!(cache.try_rebind(&path, &thaw), 0);
        drop(held);
        assert_eq!(cache.try_rebind(&dir.path().join("abc0-ef-8.mds"), &thaw), 0);
        let bound = cache.try_rebind(&path, &thaw);
        assert!(bound >= 1);
        assert_eq!(cache.try_rebind(&path, &thaw), 0);
        assert_eq!(main.rebind(&thaw), bound);
        let ready = cache.resume(&path, &ctx).unwrap().unwrap();
        assert_eq!(location(&ready), old_block);
        assert_eq!(cache.try_rebind(&path, &thaw), 0);
        let mut d = thaw.into_document();
        d.active_mut().pixels.row_mut(0, 0, 256)[0] = [9, 23, 61, 0];
        ready.cache.as_ref().unwrap().ledger.lock().unwrap().clear();
        let next = checkpoint_log(&path, &d, Some(&ready), 3, &ctx).unwrap();
        assert_eq!(next.stats.encoded_tiles, 1);
        assert_eq!(next.stats.shared_planes, 1);
        assert_eq!(location(&next.stamp), old_block);
        assert_eq!(stamp(&project).unwrap(), main);
        fs::remove_file(&project).unwrap();
        let (restored, _) = load(&path, &ctx).unwrap();
        assert_eq!(restored.active_layer().mask.as_ref().unwrap().pixel(0, 0), [33, 77, 257, 0]);
        assert_eq!(restored.current_plane().pixel(0, 0), [9, 23, 61, 0]);
    }

    #[test]
    fn private_reactivation_is_incremental_and_independent_of_the_project(){
        let ctx=Context::standalone();
        let dir=tempfile::tempdir().unwrap();
        let path=dir.path().join("abc0-ef-1.mds");
        let original=dir.path().join("project.mds");
        let mut doc=document();
        let base=checkpoint_log(&path,&doc,None,1,&ctx).unwrap().stamp;
        let visible=save(&original,&doc,None,1,&ctx).unwrap().stamp;
        let cache=JournalCache::default();
        let parked=cache_name(&path,&base);
        assert!(cache.retire(&path,&base,true,&ctx).unwrap());
        assert!(!path.exists()&&parked.exists());
        assert!(cache.remaining().is_some_and(|d|!d.is_zero()));
        JournalCache::sweep(&parked);
        assert!(parked.exists());
        assert!(cache.resume(&dir.path().join("other.mds"),&ctx).unwrap().is_none());
        let ready=cache.resume(&path,&ctx).unwrap().unwrap();
        assert_eq!(ready,base);
        assert!(!parked.exists()&&path.exists());
        let prev=doc.active_layer().pixels.pixel(233,192);
        let pixel=[0xabc1,0x0102,0x018f,47777];
        doc.active_mut().pixels.row_mut(233,192,256)[0]=pixel;
        let next=checkpoint_log(&path,&doc,Some(&ready),2,&ctx).unwrap();
        assert_eq!(next.stats.encoded_tiles,1);
        assert!(next.stats.shared_tiles>=3);
        assert!(next.stats.written_bytes<base.len()/2);
        assert_eq!(stamp(&original).unwrap(),visible);
        assert_eq!(load(&original,&ctx).unwrap().0.active_layer().pixels.pixel(233,192),prev);
        fs::remove_file(original).unwrap();
        let recovered=load(&path,&ctx).unwrap();
        assert_eq!(recovered.1.revision,2);
        assert_eq!(recovered.0.active_layer().pixels.pixel(233,192),pixel);
        assert!(!cache.retire(&path,&next.stamp,false,&ctx).unwrap());
        assert!(!path.exists());
    }

    #[test]
    fn high_churn_cannot_park_a_long_recovery_tail_before_next_contact() {
        let ctx = Context::standalone();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("abc-1-2.mds");
        let project = dir.path().join("kept.mds");
        let mut d = document();
        let mut log = checkpoint_log(&path, &d, None, 1, &ctx).unwrap().stamp;
        let first = log.len();
        let mut saved = save(&project, &d, None, 1, &ctx).unwrap().stamp;
        for rev in 2..=27 {
            for y in [0, 128] {
                for x in [0, 128] {
                    d.active_mut().pixels.row_mut(x, y, 256)[0][0] = rev as u16;
                }
            }
            log = checkpoint_log(&path, &d, Some(&log), rev, &ctx).unwrap().stamp;
        }
        assert!(log.len() > first + (12 << 20) && log.generation < MAX_GENERATIONS);
        // The complete active journal must remain recoverable until save.
        let (latest, stamp) = load(&path, &ctx).unwrap();
        assert_eq!(stamp, log);
        assert_eq!(latest.active_layer().pixels.pixel(128, 128)[0], 27);
        saved = save(&project, &d, Some(&saved), 27, &ctx).unwrap().stamp;
        let cache = JournalCache::default();
        assert!(!cache.retire(&path, &log, true, &ctx).unwrap());
        assert!(!path.exists() && cache.remaining().is_none());
        assert_eq!(load(&project, &ctx).unwrap().1, saved);
        let next = checkpoint_log(&path, &d, None, 28, &ctx).unwrap().stamp;
        assert_eq!(next.generation, 1);
        assert_eq!(load(&path, &ctx).unwrap().1, next);
    }

    #[test]
    fn conflicting_active_or_idle_names_are_never_replaced(){
        let ctx=Context::standalone();
        let dir=tempfile::tempdir().unwrap();
        let path=dir.path().join("ab-33-77.mds");
        let doc=document();
        let cache=JournalCache::default();
        let base=checkpoint_log(&path,&doc,None,2,&ctx).unwrap().stamp;
        let parked=cache_name(&path,&base);
        fs::write(&parked,b"not our file").unwrap();
        assert!(!cache.retire(&path,&base,true,&ctx).unwrap());
        assert_eq!(fs::read(&parked).unwrap(),b"not our file");
        fs::remove_file(&parked).unwrap();
        let second=checkpoint_log(&path,&doc,None,3,&ctx).unwrap().stamp;
        assert!(cache.retire(&path,&base,true,&ctx).is_err());
        assert_eq!(stamp(&path).unwrap(),second);
        assert!(cache.retire(&path,&second,true,&ctx).unwrap());
        fs::write(&path,b"another file").unwrap();
        assert!(cache.resume(&path,&ctx).is_err());
        assert_eq!(fs::read(&path).unwrap(),b"another file");
        let visible=dir.path().join("artwork.mds");
        let visible_stamp=save(&visible,&doc,None,4,&ctx).unwrap().stamp;
        assert!(cache.retire(&visible,&visible_stamp,true,&ctx).is_err());
        assert_eq!(stamp(&visible).unwrap(),visible_stamp);
    }

    #[test]
    fn at_most_one_parked_generation_only_unlocked_caches_are_swept(){
        let ctx=Context::standalone();
        let dir=tempfile::tempdir().unwrap();
        let doc=document();
        let cache=JournalCache::default();
        let mut names=Vec::new();
        for i in 1..=2{
            let path=dir.path().join(format!("a-b-{i}.mds"));
            let base=checkpoint_log(&path,&doc,None,i,&ctx).unwrap().stamp;
            assert!(cache.retire(&path,&base,true,&ctx).unwrap());
            names.push(cache_name(&path,&base));
        }
        assert!(!names[0].exists()&&names[1].exists());
        cache.evict(false);
        assert!(names[1].exists());
        cache.evict(true);
        assert!(cache.remaining().is_none()&&!names[1].exists());
        let pending=dir.path().join("a-c-3.mds");
        let base=checkpoint_log(&pending,&doc,None,3,&ctx).unwrap().stamp;
        let stale=cache_name(&pending,&base);
        fs::hard_link(&pending,&stale).unwrap();
        JournalCache::sweep_with_limit(&stale,base.directory_reservation()-1);
        assert!(stale.exists());
        assert_eq!(stamp(&pending).unwrap(),base);
        JournalCache::sweep(&pending);
        JournalCache::sweep(&stale);
        assert!(!stale.exists());
        assert_eq!(stamp(&pending).unwrap(),base);
        let unrelated=dir.path().join("a-c-4.different.mdcache");
        fs::copy(&pending,&unrelated).unwrap();
        JournalCache::sweep(&unrelated);
        assert_eq!(load(&unrelated,&ctx).unwrap().1.revision,3);
        assert_eq!(load(&pending,&ctx).unwrap().1.revision,3);
    }
}
