//! Project the editor's stable bindings onto the string namespace of MDS 1.
//! A new layer earlier in paint order must not claim a surviving layer's key.
use super::*;
use mousedraw_canvas::history::comps;

pub(super) fn legal(key:&str)->bool {
    !key.is_empty() && key.len()<=96 &&
        key.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c,b'-'|b'_'))
}

pub(super) fn fresh(used:&mut HashSet<String>, id:u64)->String {
    let mut key=format!("rust-{id}");
    let mut suffix=1;
    while !used.insert(key.clone()) {
        suffix+=1;
        key=format!("rust-{id}-{suffix}");
    }
    key
}

fn items(v:&mut Value)->impl Iterator<Item=&mut Value> {
    v.as_array_mut().into_iter().flatten()
}

// Visit only fields which refer to layer keys. The same string elsewhere
// might be a preset name, a user note or a future extension.
fn layout(root:&mut Value,mut visit:impl FnMut(&mut Value)) {
    if let Some(boards)=root.pointer_mut("/extra/artboards") {
        for board in items(boards) {
            if let Some(list)=board.get_mut("layerIds") {
                for key in items(list) { visit(key); }
            }
        }
    }
    for name in ["/extra/slices/items","/extra/rulers/items"] {
        if let Some(rows)=root.pointer_mut(name) {
            for row in items(rows) {
                if let Some(key)=row.get_mut("layer") { visit(key); }
            }
        }
    }
}

fn persistently_bound(root:&mut Value,mut visit:impl FnMut(&Value)) {
    if let Some(events)=root.pointer_mut("/coInk/events") {
        for event in items(events) { visit(&event["layer"]); }
    }
    if let Some(comps)=root.pointer_mut("/extra/layerComps/items") {
        for comp in items(comps) {
            if let Some(rows)=comp.get_mut("rows") {
                for row in items(rows) { visit(&row["id"]); }
            }
        }
    }
    if let Some(tracks)=root.pointer_mut("/extra/animation/tracks") {
        for track in items(tracks) {
            visit(&track["group"]);
            if let Some(cels)=track.get_mut("cels") {
                for cel in items(cels) {
                    if let Some(keys)=cel.get_mut("layers") {
                        for key in items(keys) { visit(key); }
                    }
                }
            }
        }
    }
}

pub(crate) fn references_layer(root: &mut Value, id: &str) -> bool {
    let mut found = false;
    layout(root, |key| found |= key.as_str() == Some(id));
    persistently_bound(root, |key| found |= key.as_str() == Some(id));
    found
}

pub(super) fn resolve(
    doc:&Document, root:&mut Value, rows:&[Value], used:&mut HashSet<String>, budget:&mut Budget
)->Result<HashMap<u64,String>> {
    let mut owners=HashMap::<&str,(bool,u64)>::new();
    let mut defaults=HashMap::new();
    let mut candidates=HashSet::new();
    for (l,row) in doc.layers.iter().zip(rows) {
        let origin=row[STATE]["id"].as_str().and_then(|s|s.parse::<u64>().ok());
        if origin.is_some_and(|owner|owner!=l.id) {continue;}
        candidates.insert(format!("layer-{}",l.id));
        candidates.insert(format!("rust-{}",l.id));
        if let Some(key)=row["id"].as_str().filter(|key|!key.is_empty()) {
            // Same ownership rule used by the layer comp editor.
            let rank=(origin.is_none(),l.id);
            let dest=owners.entry(key).or_insert(rank);
            *dest=(*dest).min(rank);
        } else {
            defaults.insert(format!("rust-{}",l.id),l.id);
        }
    }
    let mut ids=HashMap::new();
    for (key,(_,id)) in owners {
        if !used.insert(key.to_owned()) {
            return Err("图层与命名通道使用相同标识，请先保留 MDS 2 原稿".into());
        }
        ids.insert(id,key.to_owned());
        defaults.remove(key);
    }
    // A removed comp or animation target remains missing even when a new
    // layer recycles the old numeric slot. Reserve synthetic names too.
    let mut exceeded=false;
    let mut protect=|key:&str| {
        if !exceeded && key.starts_with("rust-") && legal(key) && !used.contains(key) {
            if budget.spend(key.len()+96).is_err() {
                exceeded=true;
            } else {
                used.insert(key.to_owned());
            }
        }
    };
    persistently_bound(root,|v|if let Some(key)=v.as_str() {protect(key);});
    let mut requested=HashSet::new();
    layout(root,|v| {
        let Some(key)=v.as_str() else {return;};
        if candidates.contains(key) { requested.insert(key.to_owned()); }
        if !defaults.contains_key(key) {protect(key);}
    });
    if exceeded {return Err(BUDGET.into());}
    let aliases=comps::layout_aliases(doc,requested.iter().map(String::as_str));
    for layer in &doc.layers {
        ids.entry(layer.id).or_insert_with(||fresh(used,layer.id));
    }
    layout(root,|v| {
        let Some(key)=v.as_str() else {return;};
        let alias=aliases.get(key).map_or(key,String::as_str);
        let dest=defaults.get(alias).map_or(alias,|id|ids[id].as_str());
        if dest!=key { *v=Value::String(dest.to_owned()); }
    });
    Ok(ids)
}
