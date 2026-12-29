//! Native resource 1065 and per-layer shmd/cmls metadata. Offsets in a PSD
//! are relative to the bitmap as written, not to a layer's original position.
use super::*;
use descriptor::{Field,Fields,Reader};
use mousedraw_canvas::history::comps::{self as model,Book,Comp,Flags,Look,Point,Row};
use std::collections::{BTreeMap,BTreeSet};
use serde_json::{Value,json};
use styles::{composition,tileset::Pool};
const RESOURCE:&str="psd.resource.1065";
const FALLBACK:&str="部分 PSD 图层复合不受支持或已损坏，保留了图层像素和可用的原生记录";
const EFFECTS:&str="部分图层复合的样式需使用原始 PSD 或 MDS 工程完整编辑";
const CAP:usize=8<<20;

const MODES:[&str;27]=[
    "Nrml","Dslv","Drkn","Mltp","CBrn","linearBurn","darkerColor","Lghn","Scrn",
    "CDdg","linearDodge","lighterColor","Ovrl","SftL","HrdL","vividLight","linearLight",
    "pinLight","hardMix","Dfrn","Xclu","blendSubtraction","blendDivide","H   ","Strt","Clr ","Lmns",
];
pub(super) fn mode(key:&str)->Option<&'static str>{
    if matches!(key,"passThrough"|"pass"){return Some("pass");}
    if key=="Sbtr"{return Some(Blend::Subtract.code());}
    MODES.iter().position(|&name|name==key).and_then(|n|Blend::ALL.get(n)).copied()
        .or_else(||key.as_bytes().try_into().ok().and_then(blend)).map(Blend::code)
}
pub(super) fn name(value:&str)->&'static str{
    if value=="pass"{return "passThrough";}
    MODES[Blend::from_code(value).unwrap_or_default() as usize]
}
fn flags(f:Flags)->i32{
    i32::from(f.visibility)|(i32::from(f.position)<<1)|(i32::from(f.appearance)<<2)|(i32::from(f.objects)<<3)
}
fn capture(v:i32)->Flags{
    Flags{visibility:v&1!=0,position:v&2!=0,appearance:v&4!=0,objects:v&8!=0}
}
fn object(f:Fields)->Field{Field::Object("null".into(),f)}
fn map(f:&Field)->Option<&Fields>{match f{Field::Object(_,values)=>Some(values),_=>None}}
fn integer(f:&Field)->Option<i32>{match f{Field::Int(v)=>Some(*v),_=>None}}
fn boolean(f:&Field)->Option<bool>{match f{Field::Bool(v)=>Some(*v),_=>None}}
fn list(f:&Field)->Option<&[Field]>{match f{Field::List(v)=>Some(v),_=>None}}
fn dist(p:Point,origin:Point)->Point{Point{x:p.x-origin.x,y:p.y-origin.y}}
fn offset(p:Point,exact:bool)->Field{
    let value=|n:f64|if exact{Field::Real(n)}else{Field::Int(n.round() as i32)};
    object(Fields::from([("Hrzn".into(),value(p.x)),("Vrtc".into(),value(p.y))]))
}
fn xy(p:&Field)->Option<Point>{
    let f=map(p)?;
    let point=Point{x:descriptor::number(f,"Hrzn",0.)?,y:descriptor::number(f,"Vrtc",0.)?};
    point.valid().then_some(point)
}
fn group(id:i32,f:Flags)->Fields{
    Fields::from([("compID".into(),Field::Int(id)),("capturedInfo".into(),Field::Int(flags(f)))])
}
fn blend_options(look:&Look)->Field{
    let mut options=Fields::from([
        ("Opct".into(),Field::Unit(*b"#Prc",100.*look.opacity)),
        ("fillOpacity".into(),Field::Unit(*b"#Prc",100.*look.fill.unwrap_or(1.))),
        ("Md  ".into(),Field::choice("BlnM",name(&look.blend))),
    ]);
    if let Some(style)=&look.style{
        for (key,old) in [("blendClipped","clippedAsGroup"),("blendInterior","interiorAsGroup")]{
            if let Some(v)=style[old].as_bool(){options.insert(key.into(),Field::Bool(v));}
        }
        if let Some(s)=style["knockout"].as_str().filter(|s|matches!(*s,"none"|"shallow"|"deep")){
            options.insert("knockout".into(),Field::choice("knockout",s));
        }
    }
    object(options)
}
fn setting(id:i32,f:Flags,r:&Row,origin:[Point;2],l:&Layer,plan:&mut styles::Plan,b:&mut Budget<'_>)->Field{
    let mut state=Fields::from([("compList".into(),Field::List(vec![Field::Int(id)]))]);
    let mut extra=Fields::new();
    if f.visibility&&let Some(v)=r.visible{state.insert("enab".into(),Field::Bool(v));}
    if f.position{
        let primary=r.at.map(|p|dist(p,origin[0]));
        let mask=r.mask_at.map(|p|dist(p,origin[1]));
        let native=if l.group{mask.or(primary)}else{primary};
        if let Some(p)=native{
            state.insert("Ofst".into(),offset(p,false));
            if l.metadata.contains_key(mousedraw_canvas::vector_mask::BASE){
                state.insert("vectorMask".into(),object(Fields::from([("Ofst".into(),offset(p,false))])));
            }
        }
        if let (Some(p),Some(q))=(primary,native)&&(p.x!=q.x.round()||p.y!=q.y.round()){
            extra.insert("origin".into(),offset(p,true));
        }
        if let Some(p)=mask{extra.insert("maskOffset".into(),offset(p,true));}
    }
    if f.appearance&&let Some(look)=&r.look{
        let options=blend_options(look);
        if let Some(style)=&look.style{
            match composition::encode(style,options.clone(),plan,b){
                Ok(settings)=>state.extend(settings),
                Err(_)=>{b.warn(EFFECTS);state.insert("blendOptions".into(),options);}
            }
        }else{
            state.insert("blendOptions".into(),options);
            if l.metadata.get(mousedraw_canvas::effect::OLD_ROW).is_some_and(|s|s.contains("\"style\"")){
                state.insert("Lefx".into(),composition::clear());
                extra.insert("clearStyle".into(),Field::Bool(true));
            }
        }
        for (k,v) in [("clip",look.clip),("mask",look.mask),("vector",look.vector)]{
            if let Some(v)=v{extra.insert(k.into(),Field::Bool(v));}
        }
        for (k,v) in [("density",look.density),("feather",look.feather),
            ("vectorDensity",look.vector_density),("vectorFeather",look.vector_feather)]{
            if let Some(v)=v{extra.insert(k.into(),Field::Real(v));}
        }
    }
    if f.objects&&let Some(id)=r.variant{
        let placed=object(Fields::from([("placedLayerCompID".into(),Field::Int(id))]));
        state.insert("layerSpecific".into(),object(Fields::from([("placedLayerSettings".into(),placed)])));
    }
    if !extra.is_empty(){state.insert("mouseDrawProperties".into(),object(extra));}
    object(state)
}
pub(super) struct Encoded{
    pub resource:Vec<u8>,
    rows:BTreeMap<u64,Vec<(i32,Flags,Row)>>,
}
impl Encoded{
    pub fn plan(doc:&Document,b:&mut Budget<'_>)->Res<Option<Self>>{
        if !model::present(doc){return Ok(None);}
        let stored=doc.metadata.get("mds1.root").map_or(0,|v|v.len());
        if stored.saturating_mul(5)>b.free{return Err(LIMIT.into());}
        let book=Book::load(doc)?;
        if book.items.is_empty(){return Ok(None);}
        let keys=model::references(doc)?;
        let mut entries=Vec::with_capacity(book.items.len());
        let mut rows=BTreeMap::<u64,Vec<_>>::new();
        for c in book.items{
            b.ctx.checkpoint()?;
            let mut data=group(c.id,c.capture);
            data.insert("Nm  ".into(),Field::Text(c.name));
            if !c.comment.is_empty(){data.insert("comment".into(),Field::Text(c.comment));}
            entries.push(Field::Object("Comp".into(),data));
            for row in c.rows{
                if let Some(&id)=keys.get(&row.id){
                    rows.entry(id).or_default().push((c.id,c.capture,row));
                }else{b.warn("PSD 图层复合已跳过被删除的图层");}
            }
        }
        let mut fields=Fields::from([("list".into(),Field::List(entries))]);
        if let Some(id)=book.active{fields.insert("lastAppliedComp".into(),Field::Int(id));}
        let mut resource=Vec::new();
        descriptor::write(&mut resource,"CompList",&fields);
        resource.resize(resource.len().next_multiple_of(4),0);
        b.claim(resource.len().saturating_add(stored*2))?;
        Ok(Some(Self{resource,rows}))
    }
    pub fn layer(&mut self,l:&Layer,id:u32,plan:&mut styles::Plan,b:&mut Budget<'_>)->Res<Option<Vec<u8>>>{
        let Some(rows)=self.rows.remove(&l.id)else{return Ok(None);};
        let origin=model::origins(l)?;
        if rows.len()*4096>b.free{return Err(LIMIT.into());}
        let mut layers=Vec::with_capacity(rows.len());
        let mut spent=0usize;
        for (key,flags,row) in rows{
            b.ctx.checkpoint()?;
            let mut state=setting(key,flags,&row,origin,l,plan,b);
            if let Field::Object(_,fields)=&mut state{
                let mut probe=Vec::new();
                descriptor::write(&mut probe,"null",fields);
                if spent+probe.len()>CAP-16384||spent+probe.len()>b.free/10{
                    fields.remove("Lefx");fields.remove("mouseDrawAppearance");
                    b.warn(EFFECTS);
                    probe.clear();descriptor::write(&mut probe,"null",fields);
                }
                spent+=probe.len();
                if spent>CAP-256||spent>b.free/5{return Err(LIMIT.into());}
            }
            layers.push(state);
        }
        let fields=Fields::from([("LyrI".into(),Field::Int(id as i32)),("layerSettings".into(),Field::List(layers))]);
        let mut block=Vec::new();
        descriptor::write(&mut block,"null",&fields);
        block.resize(block.len().next_multiple_of(4),0);
        b.claim(block.len()+20)?;
        Ok(Some(block))
    }
}
struct Metadata<'a>{raw:&'a [u8],cmls:bool}
fn split(raw:&[u8])->Option<Vec<Metadata<'_>>>{
    let n=u32::from_be_bytes(raw.get(..4)?.try_into().ok()?)as usize;
    if n>512||raw.len()>CAP{return None;}
    let mut input=&raw[4..];
    let mut entries=Vec::with_capacity(n);
    for _ in 0..n{
        if !matches!(input.get(..4)?,b"8BIM"|b"8ELE"){return None;}
        let key=input.get(4..8)?;
        let size=u32::from_be_bytes(input.get(12..16)?.try_into().ok()?)as usize;
        let (item,rest)=input.split_at_checked(size.checked_add(16)?)?;
        entries.push(Metadata{raw:item,cmls:key==b"cmls"});
        input=rest;
    }
    if input.len()>3||input.iter().any(|&v|v!=0){return None;}
    Some(entries)
}
/// Keep unrelated animation and timestamp records byte-for-byte.
pub(super) fn merge(doc:&Document,tags:&mut Vec<String>,new:Option<&[u8]>,b:&mut Budget<'_>)->Res<Option<Vec<u8>>>{
    let mut data=vec![0;4];let mut count=0u32;
    for label in tags.iter().filter(|k|extra::tag(k)==Some(*b"shmd")){
        let raw=doc.assets.get(label).ok_or(BAD)?;
        let Some(entries)=split(raw)else{b.warn(FALLBACK);continue;};
        for old in entries{
            if !old.cmls{
                b.claim(old.raw.len())?;
                data.extend_from_slice(old.raw);count+=1;
            }
        }
    }
    tags.retain(|k|extra::tag(k)!=Some(*b"shmd"));
    if let Some(raw)=new{
        data.extend_from_slice(b"8BIMcmls");
        data.extend_from_slice(&[0;4]);
        data.extend_from_slice(&(raw.len()as u32).to_be_bytes());
        data.extend_from_slice(raw);count+=1;
    }
    data[..4].copy_from_slice(&count.to_be_bytes());
    Ok((count>0).then_some(data))
}

fn percent(fields:&Fields,k:&str)->Option<f64>{
    match fields.get(k)?{
        Field::Unit(unit,n)if unit==b"#Prc"=>Some((*n/100.).clamp(0.,1.)),
        Field::Int(v)if (0..=255).contains(v)=>Some(f64::from(*v)/255.),
        Field::Real(v)if (0.0..=1.).contains(v)=>Some(*v),
        _=>None,
    }
}
fn appearance(look:&mut Look,state:&Fields,extra:Option<&Fields>){
    if let Some(options)=state.get("blendOptions").and_then(map){
        if let Some(n)=percent(options,"Opct"){look.opacity=n;}
        if let Some(n)=percent(options,"fillOpacity"){look.fill=Some(n);}
        if let Some(key)=descriptor::get(options,"Md  ").and_then(mode){look.blend=key.into();}
        let mut style=look.style.take().unwrap_or_else(||json!({}));
        if style.is_object(){
            for (key,old) in [("blendClipped","clippedAsGroup"),("blendInterior","interiorAsGroup")]{
                if let Some(v)=options.get(key).and_then(boolean){style[old]=v.into();}
            }
            if let Some(v @ ("none"|"shallow"|"deep"))=descriptor::get(options,"knockout"){style["knockout"]=v.into();}
        }
        if style!=json!({}){look.style=Some(style);}
    }
    if let Some(values)=extra{
        let boolean_field=|key:&str|values.get(key).and_then(boolean);
        let scalar=|key:&str,max:f64|descriptor::number(values,key,-1.).filter(|v|(0.0..=max).contains(v));
        look.clip=boolean_field("clip").or(look.clip);
        look.mask=boolean_field("mask").or(look.mask);
        look.vector=boolean_field("vector").or(look.vector);
        look.density=scalar("density",1.).or(look.density);
        look.feather=scalar("feather",512.).or(look.feather);
        look.vector_density=scalar("vectorDensity",1.).or(look.vector_density);
        look.vector_feather=scalar("vectorFeather",512.).or(look.vector_feather);
    }
}
fn apply(r:&mut Row,flags:Flags,l:&Layer,state:&Fields){
    let extra=state.get("mouseDrawProperties").and_then(map);
    if flags.visibility&&let Some(on)=state.get("enab").and_then(boolean){r.visible=Some(on);}
    if flags.position{
        let offset=state.get("Ofst").and_then(xy);
        r.at=extra.and_then(|v|v.get("origin")).and_then(xy).or(offset).or(r.at);
        if l.mask.is_some(){
            let linked=if l.mask_linked||l.group{offset}else{None};
            r.mask_at=extra.and_then(|v|v.get("maskOffset")).and_then(xy).or(linked).or(r.mask_at);
        }
    }
    if flags.appearance&&let Some(look)=&mut r.look{appearance(look,state,extra);}
    if flags.objects&&let Some(v)=state.get("layerSpecific").and_then(map)
        .and_then(|v|v.get("placedLayerSettings")).and_then(map)
        .and_then(|v|v.get("placedLayerCompID")).and_then(integer).filter(|v|*v>=-1){
        r.variant=Some(v);
    }
}
fn template(row:&Row,f:Flags)->Row{
    Row{id:row.id.clone(),visible:if f.visibility{row.visible}else{None},
        at:if f.position{row.at}else{None},mask_at:if f.position{row.mask_at}else{None},
        look:if f.appearance{row.look.clone()}else{None},
        variant:if f.objects{row.variant}else{None}}
}
fn load(raw:&[u8],doc:&mut Document,pool:&Pool,b:&mut Budget<'_>)->Option<Book>{
    if raw.len()>CAP||raw.len().saturating_mul(8)>b.free{return None;}
    let (_,fields)=Reader::new(raw).descriptor()?;
    let values=list(fields.get("list")?)?;
    let n=values.len();
    if !(1..=model::MAX).contains(&n)||doc.layers.len()*n*2600>b.free{return None;}
    let base=Comp::capture(doc,&Book::default(),-1,"","",Flags::ALL).ok()?;
    let base_bytes=base.rows.iter().filter_map(|r|r.look.as_ref()?.style.as_ref())
        .map(|s|s.to_string().len()).sum::<usize>();
    if base_bytes.saturating_mul(n)>b.free/6{return None;}
    let mut book=Book::default();
    let mut ids=BTreeMap::new();
    for item in values{
        let properties=map(item)?;
        let id=integer(properties.get("compID")?)?;
        let capture=capture(integer(properties.get("capturedInfo")?)?);
        if id<0||!capture.any()||ids.insert(id,book.items.len()).is_some(){return None;}
        let rows=base.rows.iter().map(|r|template(r,capture)).collect();
        let name=descriptor::get(properties,"Nm  ").unwrap_or("图层复合").chars().take(140).collect();
        let comment=descriptor::get(properties,"comment").unwrap_or("").chars().take(750).collect();
        book.items.push(Comp{id,name,comment,rows,capture});
    }
    book.active=fields.get("lastAppliedComp").and_then(integer).filter(|id|ids.contains_key(id));
    for (index,layer) in doc.layers.iter().enumerate(){
        b.ctx.checkpoint().ok()?;
        let Some(tags)=layer.metadata.get(extra::TAGS)else{continue;};
        if tags.len()>65536{return None;}
        let labels=serde_json::from_str::<Value>(tags).ok()?;
        let keys=labels["keys"].as_array()?;
        for label in keys.iter().filter_map(Value::as_str).filter(|k|extra::tag(k)==Some(*b"shmd")){
            let raw=doc.assets.get(label)?;
            if raw.len().saturating_mul(12)>b.free{return None;}
            for entry in split(raw)?.into_iter().filter(|v|v.cmls){
                let (_,settings)=Reader::presets(&entry.raw[16..]).descriptor()?;
                for item in list(settings.get("layerSettings")?)?{
                    let state=map(item)?;
                    let captured=match composition::decode(state,pool,b){
                        Ok(v)=>v,
                        Err(_)=>{b.preserve(EFFECTS);composition::Capture::Unchanged}
                    };
                    let style_bytes=if let composition::Capture::Set(v)=&captured{v.to_string().len()}else{0};
                    let mut seen=BTreeSet::new();
                    for key in list(state.get("compList")?)?{
                        let id=integer(key)?;
                        if !seen.insert(id){continue;}
                        let Some(&i)=ids.get(&id)else{continue;};
                        let slot=&mut book.items[i];
                        apply(&mut slot.rows[index],slot.capture,layer,state);
                        if let Some(look)=slot.rows[index].look.as_mut(){
                            match &captured{
                                composition::Capture::Clear=>look.style=None,
                                composition::Capture::Set(v)=>{
                                    b.claim(style_bytes.saturating_mul(3)).ok()?;
                                    look.style=Some(v.clone());
                                }
                                composition::Capture::Unchanged=>{}
                            }
                        }
                    }
                }
            }
        }
    }
    Some(book)
}
pub(super) fn import(doc:&mut Document,pool:&Pool,b:&mut Budget<'_>)->Res<()>{
    let Some(raw)=doc.assets.get(RESOURCE)else{return Ok(());};
    let mut candidate=doc.clone();
    let before=b.free;
    if let Some(book)=load(raw,&mut candidate,pool,b)
        &&book.save(&mut candidate).is_ok(){
        b.free=before;
        let size=candidate.metadata.get("mds1.root").map_or(0,|v|v.len());
        b.claim(size+candidate.layers.len()*192)?;
        candidate.assets.remove(RESOURCE);
        // When the user deletes the last composition, an older shmd entry
        // must not bring it back. Keep all non-comp records for re-export.
        candidate.metadata.insert("psd.comps.decoded".into(),"true".into());
        *doc=candidate;
    }else{
        b.ctx.checkpoint()?;
        b.free=before;
        b.preserve(FALLBACK);
    }
    Ok(())
}
