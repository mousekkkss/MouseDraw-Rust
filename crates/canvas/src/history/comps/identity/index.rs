//! A bounded read-only view of the reference columns. serde skips large
//! fields such as saved effects, ramps, action recordings and image data.
use super::*;
use serde::de::{SeqAccess,Visitor};
use std::{fmt,marker::PhantomData};

struct Rows<T,const N:usize>(Vec<T>);
impl<'de,T:Deserialize<'de>,const N:usize> Deserialize<'de> for Rows<T,N>{
    fn deserialize<D:serde::Deserializer<'de>>(deserializer:D)->std::result::Result<Self,D::Error>{
        struct List<T,const N:usize>(PhantomData<T>);
        impl<'de,T:Deserialize<'de>,const N:usize> Visitor<'de> for List<T,N>{
            type Value=Rows<T,N>;
            fn expecting(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{write!(f,"at most {N} entries")}
            fn visit_seq<A:SeqAccess<'de>>(self,mut seq:A)->std::result::Result<Self::Value,A::Error>{
                let mut rows=Vec::new();
                while let Some(item)=seq.next_element()?{
                    if rows.len()==N{return Err(serde::de::Error::invalid_length(N+1,&self));}
                    rows.push(item);
                }
                Ok(Rows(rows))
            }
        }
        deserializer.deserialize_seq(List::<T,N>(PhantomData))
    }
}
fn rows<T,const N:usize>(items:Option<Rows<T,N>>)->std::vec::IntoIter<T>{
    items.map_or_else(Vec::new,|r|r.0).into_iter()
}

#[derive(Deserialize)]
struct Board{
    #[serde(rename="layerIds")]
    ids:Option<Rows<String,512>>,
}
#[derive(Deserialize)]
struct Linked{layer:Option<String>}
#[derive(Deserialize)]
struct Layout{items:Option<Rows<Linked,512>>}
#[derive(Deserialize)]
struct Capture{rows:Option<Rows<Owner,1024>>}
#[derive(Deserialize)]
struct Captures{items:Option<Rows<Capture,256>>}
#[derive(Deserialize)]
struct Links{
    artboards:Option<Rows<Board,128>>,
    slices:Option<Layout>,
    rulers:Option<Layout>,
}
#[derive(Deserialize)]
struct Extra<T>{extra:Option<T>}
#[derive(Deserialize)]
struct History{
    #[serde(rename="layerComps")]
    comps:Option<Captures>,
}
#[derive(Deserialize)]
struct Channels{channels:Option<Rows<Owner,512>>}

fn selected<T:serde::de::DeserializeOwned>(raw:&str)->Result<T>{
    if raw.len()>32<<20{return Err(LARGE.into());}
    serde_json::from_str(raw).map_err(|_|INVALID.into())
}
pub(super) fn channels(doc:&Document,used:&mut BTreeSet<String>)->Result<()>{
    if let Some(raw)=doc.metadata.get(ROOT).filter(|v|v.contains("\"channels\"")){
        let data:Channels=selected(raw)?;
        used.extend(rows(data.channels).filter_map(|r|r.id));
    }
    Ok(())
}
pub(super) fn comps(doc:&Document,used:&mut BTreeSet<String>)->Result<()>{
    if !present(doc){return Ok(());}
    let data:Extra<History>=selected(&doc.metadata[ROOT])?;
    if let Some(book)=data.extra.and_then(|e|e.comps){
        for page in rows(book.items){
            used.extend(rows(page.rows).filter_map(|r|r.id));
        }
    }
    Ok(())
}
pub(super) fn layout(raw:&str)->Result<BTreeSet<String>>{
    let data:Extra<Links>=selected(raw)?;
    let mut names=BTreeSet::new();
    if let Some(extra)=data.extra{
        for board in rows(extra.artboards){
            names.extend(rows(board.ids).filter(|s|s.len()<=96));
        }
        for section in [extra.slices,extra.rulers].into_iter().flatten(){
            names.extend(rows(section.items).filter_map(|r|r.layer).filter(|s|s.len()<=96));
        }
    }
    Ok(names)
}

#[test]
fn the_index_skips_unrelated_payloads_and_rejects_unbounded_lists(){
    let raw=json!({"extra":{
        "artboards":[{"layerIds":["one","two"]}],
        "slices":{"items":[{"layer":"two","url":"#metadata"},{"layer":"three"}]},
        "rulers":{"items":[{"layer":"one"}]},
        "unrelated":{"items":[{"layer":"four"}],"values":vec![0;32768]}
    }});
    assert_eq!(layout(&raw.to_string()).unwrap(),BTreeSet::from(["one".into(),"two".into(),"three".into()]));
    let large=json!({"extra":{"artboards":vec![json!({});129]}});
    assert!(layout(&large.to_string()).is_err());
}
