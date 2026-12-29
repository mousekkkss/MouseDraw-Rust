//! Stable references shared by layer comps, rulers, artboards and slices.
//! A numerical layer slot can be recycled. Persistent references are names.
use super::*;
mod index;

#[derive(Default,Deserialize)]
struct Owner{
    id:Option<String>,
}
#[derive(Default,Deserialize)]
struct Header{
    id:Option<String>,
    #[serde(rename="mouseDrawRustV1")]
    state:Option<Owner>,
}
impl Header{
    fn get(layer:&Layer)->Self{
        layer.metadata.get(ROW).and_then(|s|serde_json::from_str(s).ok()).unwrap_or_default()
    }
    fn owner(&self)->Option<LayerId>{
        self.state.as_ref()?.id.as_deref()?.parse().ok()
    }
    fn name(&self,id:LayerId)->Option<&str>{
        if self.owner().is_some_and(|original|original!=id){return None;}
        self.id.as_deref().filter(|s|!s.is_empty()&&s.len()<=96&&
            s.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'_'|b'-')))
    }
}
fn fallback(id:LayerId)->String{format!("rust-{id}")}
pub fn layer_key(layer:&Layer)->String{
    Header::get(layer).name(layer.id).map_or_else(||fallback(layer.id),str::to_owned)
}
/// Only convert an absent, machine-generated name when the numeric owner
/// still has its original generated key. An explicit name always wins.
pub fn layout_aliases<'a>(doc:&Document,keys:impl IntoIterator<Item=&'a str>)->BTreeMap<String,String>{
    let mut requested=BTreeMap::new();
    for key in keys{
        if let Some(tail)=key.strip_prefix("layer-").or_else(||key.strip_prefix("rust-"))
            &&let Ok(id)=tail.parse::<LayerId>(){
            let flags=requested.entry(id).or_insert((false,false));
            if key.starts_with("layer-"){flags.0=true;}else{flags.1=true;}
        }
    }
    if requested.is_empty(){return BTreeMap::new();}
    let mut aliases=BTreeMap::new();
    for l in &doc.layers{
        let Some(&(ruler,region))=requested.get(&l.id)else{continue;};
        let h=Header::get(l);
        if h.owner().is_some_and(|owner|owner!=l.id){continue;}
        let key=h.name(l.id).map_or_else(||fallback(l.id),str::to_owned);
        let default=fallback(l.id);
        if key==default||h.owner()==Some(l.id)&&key==format!("mdr-{:x}",l.id){
            if ruler{aliases.insert(format!("layer-{}",l.id),key.clone());}
            if region&&key!=default{aliases.insert(default,key);}
        }
    }
    if aliases.is_empty(){return aliases;}
    let mut occupied=BTreeSet::new();
    let mut ambiguous=BTreeSet::new();
    for l in &doc.layers{
        let key=layer_key(l);
        if !occupied.insert(key.clone()){ambiguous.insert(key);}
    }
    aliases.retain(|from,to|!occupied.contains(from)&&!ambiguous.contains(to));
    aliases
}
pub(super) fn fresh(used:&mut BTreeSet<String>,id:LayerId)->String{
    let mut key=fallback(id);
    let mut i=1;
    while !used.insert(key.clone()){i+=1;key=format!("rust-{id}-{i}");}
    key
}
pub(super) fn channels(doc:&Document,used:&mut BTreeSet<String>)->Result<()>{
    index::channels(doc,used)
}
fn layout_root(doc:&Document)->Option<&Arc<str>>{
    doc.metadata.get(ROOT).filter(|raw|["\"artboards\"","\"slices\"","\"rulers\""].iter().any(|k|raw.contains(k)))
}
fn visit(root:&mut Value,mut f:impl FnMut(&mut Value)){
    if let Some(boards)=root.pointer_mut("/extra/artboards").and_then(Value::as_array_mut){
        for board in boards{
            if let Some(ids)=board.get_mut("layerIds").and_then(Value::as_array_mut){
                for id in ids{f(id);}
            }
        }
    }
    for path in ["/extra/slices/items","/extra/rulers/items"]{
        if let Some(rows)=root.pointer_mut(path).and_then(Value::as_array_mut){
            for row in rows{
                if let Some(id)=row.get_mut("layer"){f(id);}
            }
        }
    }
}
pub(crate) fn assign_copies(doc:&Document,copies:&mut [Layer])->Result<()>{
    if !doc.metadata.contains_key(ROOT)&&doc.layers.iter().all(|l|!l.metadata.contains_key(ROW)){return Ok(());}
    let mut used=doc.layers.iter().map(layer_key).collect::<BTreeSet<_>>();
    channels(doc,&mut used)?;
    index::comps(doc,&mut used)?;
    if let Some(raw)=layout_root(doc){
        // Reserve unresolved references, too. A duplicate must not silently
        // become a replacement for a deleted layer in an older project.
        used.extend(index::layout(raw)?);
    }
    for copy in copies{
        let key=fresh(&mut used,copy.id);
        if key==fallback(copy.id){
            let header=Header::get(copy);
            if header.id.is_none()&&header.owner().is_none(){continue;}
        }
        let mut raw=data(copy)?;
        if !raw[STATE].is_null()&&!raw[STATE].is_object(){return Err(INVALID.into());}
        raw["id"]=key.into();
        raw[STATE]["id"]=copy.id.to_string().into();
        store(copy,&raw)?;
    }
    Ok(())
}
/// Keep deleted references missing even if a subsequent layer happens to
/// reuse the numeric slot. Keep the rectangle and its export settings. The
/// original bindings are recovered with the same undo as the removed layers.
pub(crate) fn retire(doc:&mut Document,removed:&BTreeSet<LayerId>)->Result<()>{
    let Some(raw)=layout_root(doc)else{return Ok(());};
    let mut names=index::layout(raw)?;
    if names.is_empty(){return Ok(());}
    let aliases=layout_aliases(doc,names.iter().map(String::as_str));
    let protected=names.iter().map(|v|aliases.get(v).unwrap_or(v)).collect::<BTreeSet<_>>();
    if !doc.layers.iter().any(|l|removed.contains(&l.id)&&protected.contains(&layer_key(l))){return Ok(());}
    let mut removed_keys=BTreeMap::new();
    let mut keep=BTreeSet::new();
    for l in &doc.layers{
        let name=layer_key(l);
        names.insert(name.clone());
        if removed.contains(&l.id){removed_keys.insert(name,l.id);}else{keep.insert(name);}
    }
    removed_keys.retain(|name,_|!keep.contains(name));
    if removed_keys.is_empty(){return Ok(());}
    let mut root=unpack(Some(raw),32<<20)?;
    let mut retired=BTreeMap::new();
    let mut changed=false;
    visit(&mut root,|row|{
        let Some(name)=row.as_str()else{return;};
        let target=aliases.get(name).map_or(name,String::as_str);
        let Some(&id)=removed_keys.get(target)else{return;};
        let missing=retired.entry(id).or_insert_with(||{
            let mut key=format!("missing-{id}");
            let mut n=1;
            while !names.insert(key.clone()){n+=1;key=format!("missing-{id}-{n}");}
            key
        });
        *row=Value::String(missing.clone());
        changed=true;
    });
    if changed{doc.metadata.insert(ROOT.into(),pack(&root,32<<20)?);}
    Ok(())
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::{Depth,Editor};

    fn layout()->Document{
        let mut d=Document::new(20,40,Depth::Sixteen).unwrap();
        d.layers.push(Layer::empty(2,"目标"));
        d.active=2;
        d.metadata.insert(ROOT.into(),json!({"extra":{
            "artboards":[{"layerIds":["rust-2","other"]}],
            "rulers":{"items":[{"layer":"layer-2"}]},
            "slices":{"items":[{"layer":"rust-2","format":"png"}]},
            "unknown":{"layer":"rust-2"}
        }}).to_string().into());
        d
    }

    #[test]
    fn new_comp_preserves_layout_and_only_uses_verified_legacy_aliases(){
        let mut d=layout();
        let mut book=Book::default();
        let id=book.add(&mut d,"初始","",Flags::ALL).unwrap();
        assert_eq!(book.find(id).unwrap().rows[1].id,"rust-2");
        assert_eq!(layer_key(d.active_layer()),"rust-2");
        assert_eq!(layout_aliases(&d,["layer-2"])["layer-2"],"rust-2");
        d.active_mut().metadata.insert(ROW.into(),r#"{"id":"mdr-2"}"#.into());
        assert!(layout_aliases(&d,["layer-2","rust-2"]).is_empty());
        d.active_mut().metadata.insert(ROW.into(),r#"{"id":"mdr-2","mouseDrawRustV1":{"id":"2"}}"#.into());
        let aliases=layout_aliases(&d,["layer-2","rust-2"]);
        assert_eq!(aliases["rust-2"],"mdr-2");
        assert_eq!(aliases["layer-2"],"mdr-2");
        d.layers[0].metadata.insert(ROW.into(),r#"{"id":"rust-2"}"#.into());
        assert!(!layout_aliases(&d,["rust-2"]).contains_key("rust-2"));
        d.layers[0].metadata.insert(ROW.into(),r#"{"id":"mdr-2"}"#.into());
        assert!(layout_aliases(&d,["layer-2","rust-2"]).is_empty());
    }

    #[test]
    fn copied_named_layer_has_its_own_identity_and_keeps_other_metadata(){
        let mut d=layout();
        d.active_mut().metadata.insert(ROW.into(),r#"{"id":"source","tag":"unchanged","mouseDrawRustV1":{"id":"2","other":4}}"#.into());
        d.layers[0].metadata.insert(ROW.into(),r#"{"id":"rust-3"}"#.into());
        let mut e=Editor::new(d);
        e.duplicate_layer().unwrap();
        let d=e.doc();
        let copy=d.active_layer();
        assert_eq!(layer_key(copy),"rust-3-2");
        let record=data(copy).unwrap();
        assert_eq!(record["tag"],"unchanged");
        assert_eq!(record[STATE]["id"],"3");
        assert_eq!(record[STATE]["other"],4);
        assert_eq!(references(d).unwrap()["source"],2);
        assert_eq!(references(d).unwrap()["rust-3-2"],3);
        e.remove_layers(&[2]).unwrap();
        assert!(!references(e.doc()).unwrap().contains_key("source"));
    }

    #[test]
    fn removing_a_target_retires_only_its_own_layout_bindings_and_undo_recovers_them(){
        let mut e=Editor::new(layout());
        let before=e.doc().metadata[ROOT].clone();
        e.remove_layer().unwrap();
        e.add_layer().unwrap();
        let d=e.doc();
        assert_eq!(d.active,2);
        let root=unpack(d.metadata.get(ROOT),65536).unwrap();
        let extra=&root["extra"];
        let key=&extra["artboards"][0]["layerIds"][0];
        assert_ne!(key.as_str().unwrap(),layer_key(d.active_layer()));
        assert_eq!(key,&extra["rulers"]["items"][0]["layer"]);
        assert_eq!(key,&extra["slices"]["items"][0]["layer"]);
        assert_eq!(extra["slices"]["items"][0]["format"],"png");
        assert_eq!(extra["artboards"][0]["layerIds"][1],"other");
        assert_eq!(extra["unknown"]["layer"],"rust-2");
        assert!(e.undo()&&e.undo());
        assert_eq!(e.doc().metadata[ROOT],before);
    }

    #[test]
    fn recycled_names_and_channel_keys_are_never_assigned_to_new_comps(){
        let mut d=layout();
        d.metadata.insert(ROOT.into(),r#"{"channels":[{"id":"rust-1"}]}"#.into());
        let mut book=Book::default();
        let id=book.add(&mut d,"A","",Flags::ALL).unwrap();
        let one=&book.find(id).unwrap().rows[0];
        assert_ne!(one.id,"rust-1");
        d.layers[1]=Layer::empty(2,"新建");
        let other=book.add(&mut d,"B","",Flags::ALL).unwrap();
        assert_ne!(book.find(other).unwrap().rows[1].id,"rust-2");
        assert_eq!(book.find(id).unwrap().missing(&references(&d).unwrap()),1);
    }
}
