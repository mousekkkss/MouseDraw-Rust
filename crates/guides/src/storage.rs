use super::*;
use mousedraw_canvas::history::comps::{layer_key,layout_aliases};
use std::sync::Arc;
const LIMIT:usize=mousedraw_paths::DIRECTORY_LIMIT;

#[derive(Deserialize,Default)]
struct Header{
    #[serde(default)]
    extra:Option<Both>,
}
#[derive(Default,Deserialize)]
struct Both{
    #[serde(default)]
    guides:Option<Book>,
    #[serde(default)]
    rulers:Option<Rulers>,
}
#[derive(Default,Clone,Debug,PartialEq)]
pub struct State{
    pub guides:Book,pub rulers:Rulers,
}
fn root(d:&Document)->Result<Value>{
    match d.metadata.get(ROOT){
        Some(s) if s.len()<=LIMIT=>serde_json::from_str(s).map_err(|_|BAD.into()),
        Some(_)=>Err(BIG.into()),
        None=>Ok(json!({})),
    }
}
fn encode(d:&mut Document,v:&Value)->Result<()>{
    let text=serde_json::to_string(v).map_err(|_|BAD)?;
    if text.len()>LIMIT{return Err(BIG.into());}
    d.metadata.insert(ROOT.into(),Arc::from(text));Ok(())
}
impl State{
    pub fn load(d:&Document)->Result<Self>{
        let Some(raw)=d.metadata.get(ROOT)else{return Ok(Self::default());};
        if raw.len()>LIMIT{return Err(BIG.into());}
        let data:Header=serde_json::from_str(raw).map_err(|_|"无法解析工程参考线与尺规，原数据保留")?;
        let Some(extra)=data.extra else{return Ok(Self::default());};
        let mut state=Self{guides:extra.guides.unwrap_or_default(),rulers:extra.rulers.unwrap_or_default()};
        let aliases=layout_aliases(d,state.rulers.items.iter().filter_map(|r|r.layer.as_deref()));
        for key in state.rulers.items.iter_mut().filter_map(|r|r.layer.as_mut()){
            if let Some(current)=aliases.get(key.as_str()){key.clone_from(current);}
        }
        state.validate()?;
        Ok(state)
    }
    pub fn validate(&self)->Result<()>{
        self.guides.validate()?;self.rulers.validate()
    }
    pub fn save(&self,d:&mut Document)->Result<()>{
        self.validate()?;
        let mut data=root(d)?;
        let top=data.as_object_mut().ok_or(BAD)?;
        let extra=top.entry("extra").or_insert_with(||json!({}));
        if extra.is_null(){*extra=json!({});}
        let extra=extra.as_object_mut().ok_or(BAD)?;
        if self.guides!=Book::default()||extra.contains_key("guides"){
            extra.insert("guides".into(),serde_json::to_value(&self.guides).map_err(|_|BAD)?);
        }
        if self.rulers!=Rulers::default()||extra.contains_key("rulers"){
            extra.insert("rulers".into(),serde_json::to_value(&self.rulers).map_err(|_|BAD)?);
        }
        encode(d,&data)
    }
}
pub fn layer_name(d:&Document,id:u64)->String{
    d.layer(id).map_or_else(||format!("rust-{id}"),layer_key)
}
fn move_line(line:&mut Line,f:&impl Fn(Point)->Point,span:f64)->Result<()>{
    let n=line.normal();
    let start=f(n*line.at);let end=f(n*line.at+n.perp()*span);
    if !start.valid()||!end.valid()||(end-start).norm()<1e-8{return Err(BAD.into());}
    let mut normal=(start-end).unit().perp();
    let axis=if normal.x.abs()>=normal.y.abs(){Axis::X}else{Axis::Y};
    if axis.coord(normal)<0.{normal=normal*(-1.);}
    let angle=if axis==Axis::X{normal.y.atan2(normal.x)}else{(-normal.x).atan2(normal.y)};
    line.axis=axis;line.angle=angle.to_degrees();line.at=normal.dot(start);
    if !line.valid(){return Err(BAD.into());}
    Ok(())
}
/// Transform the entire canvas, or only rulers linked to the specified layers.
/// A malformed coordinate aborts before any metadata changes.
pub fn transform(d:&mut Document,ids:Option<&[u64]>,map:impl Fn([f64;2])->[f64;2])->Result<()>{
    let Some(raw)=d.metadata.get(ROOT)else{return Ok(());};
    if !raw.contains("guides")&&!raw.contains("rulers"){return Ok(());}
    let mut state=State::load(d)?;
    let f=|v:Point|Point::from(map(v.xy()));
    let span=f64::from(d.width.max(d.height).max(256));
    let mut data=root(d)?;
    let Some(extra)=data.get_mut("extra").and_then(Value::as_object_mut)else{return Ok(());};
    let mut changed=false;
    if ids.is_none()&&let Some(g)=extra.get_mut("guides").filter(|v|v.is_object()){
        if let Some(rows)=g.get_mut("items").and_then(Value::as_array_mut){
            for (line,row) in state.guides.items.iter_mut().zip(rows){
                move_line(line,&f,span)?;
                row["axis"]=json!(line.axis);row["at"]=json!(line.at);row["angle"]=json!(line.angle);
                changed=true;
            }
        }
        if let Some(origin)=g.get_mut("origin").filter(|v|v.is_object()){
            let p=f(state.guides.origin);
            if !p.valid(){return Err(BAD.into());}
            origin["x"]=json!(p.x);origin["y"]=json!(p.y);changed=true;
        }
    }
    if let Some(rows)=extra.get_mut("rulers").and_then(|v|v.get_mut("items")).and_then(Value::as_array_mut){
        let layers=ids.map(|v|v.iter().map(|&id|layer_name(d,id)).collect::<BTreeSet<_>>());
        for (r,row) in state.rulers.items.iter().zip(rows){
            if layers.as_ref().is_some_and(|ids|r.layer.as_ref().is_none_or(|id|!ids.contains(id))){continue;}
            if let Some(key)=&r.layer{row["layer"]=json!(key);}
            let base=r.points[0];
            let p=f(base);
            let det=(f(base+Point::new(1.,0.))-p).cross(f(base+Point::new(0.,1.))-p);
            if !det.is_finite()||det.abs()<1e-14{return Err(BAD.into());}
            let points=row.get_mut("points").and_then(Value::as_array_mut).ok_or(BAD)?;
            for (q,record) in r.points.iter().copied().zip(points){
                let v=f(q);
                if !v.valid(){return Err(BAD.into());}
                record["x"]=json!(v.x);record["y"]=json!(v.y);
            }
            row["spacing"]=json!((r.spacing*det.abs().sqrt()).clamp(1.,8192.));
            changed=true;
        }
    }
    if changed{encode(d,&data)?;}
    Ok(())
}

#[cfg(test)]
#[test]
fn old_ruler_link_is_resolved_in_memory_and_stays_on_its_original_during_a_transform(){
    use mousedraw_canvas::{Depth,Editor};
    let mut d=Document::new(24,26,Depth::Eight).unwrap();
    let mut state=State::default();
    let mut ruler=Ruler::new(Kind::Line,d.dimensions());
    let start=ruler.points[0];
    ruler.layer=Some("layer-1".into());
    state.rulers.add(ruler).unwrap();
    state.save(&mut d).unwrap();
    let old=d.metadata[ROOT].clone();
    d.active_mut().metadata.insert("mds1.row".into(),r#"{"id":"mdr-1","mouseDrawRustV1":{"id":"1"}}"#.into());
    let loaded=State::load(&d).unwrap();
    assert!(loaded.rulers.items[0].belongs_to(&layer_name(&d,d.active)));
    assert_eq!(d.metadata[ROOT],old);
    let mut e=Editor::new(d);
    e.duplicate_layer().unwrap();
    let mut work=e.snapshot().1;
    let new_id=work.active;
    transform(&mut work,Some(&[new_id]),|[x,y]|[x+5.,y]).unwrap();
    assert_eq!(work.metadata[ROOT],old);
    transform(&mut work,Some(&[1]),|[x,y]|[x+5.,y]).unwrap();
    let moved=State::load(&work).unwrap();
    assert_eq!(moved.rulers.items[0].points[0].x,start.x+5.);
    assert_eq!(root(&work).unwrap()["extra"]["rulers"]["items"][0]["layer"],"mdr-1");
}
