//! Project metadata is serialized on a worker. The commit changes only the
//! refinement fields and their attachment slots. Later paint, masks, active
//! layer and other application metadata stay exactly as they are.
use super::*;

const PREFIX:&str="mds1.asset.";
#[derive(Clone)]
pub struct Anchor{
    size:[u32;2],
    root:Option<Arc<str>>,
    parts:Option<Arc<str>>,
    attachments:BTreeMap<String,Bytes>,
}
fn same(a:Option<&Arc<str>>,b:Option<&Arc<str>>)->bool{
    match (a,b){(None,None)=>true,(Some(a),Some(b))=>Arc::ptr_eq(a,b),_=>false}
}
impl Anchor{
    pub fn capture(doc:&Document)->Self{
        Self{
            size:doc.dimensions(),
            root:doc.metadata.get(ROOT).cloned(),parts:doc.metadata.get(PARTS).cloned(),
            attachments:doc.assets.iter().filter(|(s,_)|s.starts_with(PREFIX))
                .map(|(s,b)|(s.clone(),b.clone())).collect(),
        }
    }
    pub fn matches(&self,doc:&Document)->bool{
        if self.size!=doc.dimensions()||!same(self.root.as_ref(),doc.metadata.get(ROOT))
            ||!same(self.parts.as_ref(),doc.metadata.get(PARTS)){return false;}
        let mut now=doc.assets.iter().filter(|(k,_)|k.starts_with(PREFIX));
        self.attachments.iter().all(|(k,a)|now.next().is_some_and(|(key,b)|key==k&&Arc::ptr_eq(a,b)))
            &&now.next().is_none()
    }
    fn install(&self,doc:&mut Document){
        for (name,value)in [(ROOT,&self.root),(PARTS,&self.parts)]{
            if let Some(v)=value{doc.metadata.insert(name.into(),v.clone());}
            else{doc.metadata.remove(name);}
        }
        doc.assets.retain(|name,_|!name.starts_with(PREFIX));
        doc.assets.extend(self.attachments.iter().map(|(k,v)|(k.clone(),v.clone())));
    }
}

pub struct Patch{before:Anchor,after:Anchor,stored:Project}
impl Patch{
    /// The caller also checks the owning project tab. Do not bind these
    /// objects to a file name or to a different blank document.
    pub fn prepare(before:Anchor,mut draft:Project,mut snapshot:Document,budget:usize,ctx:&Context)->Result<Self>{
        ctx.checkpoint()?;
        if !before.matches(&snapshot){return Err(STALE.into());}
        if before.root.is_none(){
            // A stroke on a blank document may have changed the first
            // layer since the panel opened. Rebind only an empty manifest.
            let mut fresh=Project::read_with_limit(&snapshot,budget,ctx)?;
            fresh.boxes=draft.boxes;
            fresh.board=draft.board;
            fresh.warnings=draft.warnings;
            draft=fresh;
        }
        draft.write_with_limit(&mut snapshot,budget,ctx)?;
        ctx.checkpoint()?;
        Ok(Self{before,after:Anchor::capture(&snapshot),stored:draft})
    }
    pub fn install(&self,doc:&mut Document)->Result<()>{
        if !self.before.matches(doc){return Err(STALE.into());}
        self.after.install(doc);
        Ok(())
    }
    /// Keep the next in-flight changes while adopting the verified slot
    /// identities of this save. Do this only after install succeeds.
    pub fn finish(self,draft:&mut Project)->Anchor{
        draft.revision=self.stored.revision;
        self.after
    }
}

#[cfg(test)]mod tests{
    use super::*;
    use mousedraw_canvas::Depth;
    #[test]
    fn concurrent_drawing_is_independent_from_refinement_autosave_and_repeated_saves(){
        let mut d=Document::new(640,320,Depth::Sixteen).unwrap();
        let mut project=Project::read(&d).unwrap();
        let ctx=Context::standalone();
        let anchor=Anchor::capture(&d);
        d.layers[0].pixels.row_mut(2,3,640)[0]=[1,2,3,4];
        project.boxes.push(Frame::new([3,5,108,200]));
        let prepared=Patch::prepare(anchor,project.clone(),d.clone(),DEFAULT_BUDGET,&ctx).unwrap();
        project.boxes[0].name="新标题".into();
        d.layers[0].pixels.row_mut(2,3,640)[0]=[123,45,678,12345];
        d.assets.insert("other".into(),Arc::from(&b"other"[..]));
        d.metadata.insert("unrelated".into(),"new".into());
        prepared.install(&mut d).unwrap();
        let after=prepared.finish(&mut project);
        assert_ne!(Project::read(&d).unwrap().boxes[0].name,project.boxes[0].name);
        let patch=Patch::prepare(after,project,d.clone(),DEFAULT_BUDGET,&ctx).unwrap();
        let mut changed=d.clone();
        changed.assets.insert("mds1.asset.0".into(),Arc::from(&b"new"[..]));
        assert!(patch.install(&mut changed).is_err());
        patch.install(&mut d).unwrap();
        assert!(patch.install(&mut d).is_err());
        assert_eq!(Project::read(&d).unwrap().boxes[0].name,"新标题");
        assert_eq!(d.layers[0].pixels.pixel(2,3),[123,45,678,12345]);
        assert_eq!(d.metadata["unrelated"].as_ref(),"new");
        assert_eq!(d.assets["other"].as_ref(),b"other");
    }
}
