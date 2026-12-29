use super::*;
use serde::de::{Deserializer,Error,SeqAccess,Visitor};
use serde_json::value::{RawValue,to_raw_value};
use std::marker::PhantomData;
const ROOT_LIMIT:usize=mousedraw_paths::DIRECTORY_LIMIT;

fn capped<'de,T:Deserialize<'de>,D:Deserializer<'de>,const N:usize>(deserializer:D)->std::result::Result<Vec<T>,D::Error>{
    struct List<T,const MAX:usize>(PhantomData<T>);
    impl<'de,T:Deserialize<'de>,const MAX:usize> Visitor<'de> for List<T,MAX>{
        type Value=Vec<T>;
        fn expecting(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{write!(f,"at most {MAX} items")}
        fn visit_seq<A:SeqAccess<'de>>(self,mut seq:A)->std::result::Result<Self::Value,A::Error>{
            let mut list=Vec::new();
            while let Some(v)=seq.next_element()?{
                if list.len()==MAX{return Err(A::Error::custom(LIMIT));}
                list.push(v);
            }
            Ok(list)
        }
    }
    deserializer.deserialize_seq(List::<T,N>(PhantomData))
}
macro_rules! bounded{
    ($name:ident,$kind:ty,$limit:expr,$out:ty)=>{
        pub(super) fn $name<'de,D:Deserializer<'de>>(d:D)->std::result::Result<$out,D::Error>{
            capped::<$kind,_,{$limit}>(d).map(Into::into)
        }
    };
}
bounded!(groups,Group,MAX_GROUPS,Vec<Group>);
bounded!(notes,Note,MAX_NOTES,Vec<Note>);
bounded!(points,Point,MAX_POINTS,Arc<Vec<Point>>);
bounded!(records,Record,MAX_ROWS,Arc<Vec<Record>>);
bounded!(columns,Column,64,Vec<Column>);
bounded!(hidden,Hidden,MAX_SPOTS,Vec<Hidden>);
bounded!(spots,Spot,MAX_SPOTS,Vec<Spot>);
bounded!(words,u64,512,Vec<u64>);

type Object<'a>=BTreeMap<String,&'a RawValue>;
fn obj(text:Option<&str>)->Result<Object<'_>>{
    let Some(s)=text.filter(|s|*s!="null")else{return Ok(Object::new());};
    if s.len()>ROOT_LIMIT{return Err(LIMIT.into());}
    let obj=serde_json::from_str::<Object>(s).map_err(|_|BAD)?;
    if obj.len()>8192{return Err(LIMIT.into());}
    Ok(obj)
}
fn child<'a>(map:&Object<'a>,key:&str)->Result<Object<'a>>{obj(map.get(key).copied().map(RawValue::get))}
fn field<T:Serialize+?Sized>(value:&T)->Result<Box<RawValue>>{to_raw_value(&value).map_err(|_|BAD.into())}
#[derive(Deserialize)]
struct List(#[serde(deserialize_with="spots")]Vec<Spot>);
fn decode_samples(data:&Object<'_>,size:Coord,native:bool)->Result<Vec<Spot>>{
    let Some(raw)=data.get("samples")else{return Ok(vec![]);};
    if raw.get()=="null"{return Ok(vec![]);}
    let List(mut samples)=serde_json::from_str(raw.get()).map_err(|_|BAD)?;
    let [w,h]=size.map(f64::from);
    for spot in &mut samples{
        if !spot.valid(){return Err(BAD.into());}
        let p=spot.at;
        spot.at=if native{Point::new(p.x+0.5,p.y+0.5)}
            else{Point::new((p.x*w).clamp(0.,w-1e-6),(p.y*h).clamp(0.,h-1e-6))};
    }
    Ok(samples)
}
fn profile(d:&Document)->Result<Option<Object<'_>>>{
    let Some(text)=d.metadata.get(COLOR)else{return Ok(None);};
    if text.len()>64*1024{return Err(LIMIT.into());}
    let data=obj(Some(text))?;
    if data.get("version").is_some_and(|v|v.get()!="1"){return Err("无法编辑此版本的颜色取样点".into());}
    Ok(Some(data))
}
impl Book{
    pub fn load(d:&Document)->Result<Self>{Self::read_size(d,d.dimensions())}
    fn read_size(d:&Document,size:Coord)->Result<Self>{
        let root=obj(d.metadata.get(ROOT).map(AsRef::as_ref))?;
        let extra=child(&root,"extra")?;
        let mut book=if let Some(raw)=extra.get("measurements").filter(|r|r.get()!="null"){
            serde_json::from_str::<Book>(raw.get()).map_err(|_|BAD)?
        }else{Self::default()};
        let mut samples=decode_samples(&child(&extra,"colorManagement")?,size,false)?;
        if let Some(data)=profile(d)?{
            let modern=decode_samples(&data,size,true)?;
            // A native ICC spot is addressed by pixel index. Retain the old
            // sub-pixel point only while it addresses the same pixel.
            let same=modern.len()==samples.len()&&modern.iter().zip(&samples).all(|(a,b)|
                a.size==b.size&&a.at.x.floor()==b.at.x.floor()&&a.at.y.floor()==b.at.y.floor());
            if !same{samples=modern;}
        }
        book.samples=samples;
        if book.groups.is_empty(){book.groups.push(Group::new(0,"count-1".into()));}
        book.active=book.group().id.clone();
        for entry in book.log.iter(){book.next=book.next.max(entry.number.saturating_add(1));}
        if book.columns.is_empty(){book.columns=Column::standard();}
        book.validate()?;Ok(book)
    }
    pub fn save(&self,d:&mut Document)->Result<()>{
        self.write_size(d,d.dimensions())
    }
    fn write_size(&self,d:&mut Document,size:Coord)->Result<()>{
        self.validate()?;
        if !self.log.is_empty()&&field(&self.log)?.get().len()>5*MIB{return Err(LIMIT.into());}
        let [w,h]=size.map(f64::from);
        if self.samples.iter().any(|s|!inside(s.at,size)){return Err("取样点超出画布范围".into());}
        let normalized=self.samples.iter().map(|s|Spot{at:Point::new(s.at.x/w,s.at.y/h),size:s.size}).collect::<Vec<_>>();
        let pixels=self.samples.iter().map(|s|serde_json::json!({"x":s.at.x.floor()as u32,"y":s.at.y.floor()as u32,"size":s.size})).collect::<Vec<_>>();
        let sample_data=field(&normalized)?;
        let profile_data=field(&pixels)?;
        let mut root=obj(d.metadata.get(ROOT).map(AsRef::as_ref))?;
        let mut extra=child(&root,"extra")?;
        let mut color=child(&extra,"colorManagement")?;
        let mut native=profile(d)?;
        let config=if let Some(p)=native.as_mut(){
            p.insert("samples".into(),&profile_data);
            let text=serde_json::to_string(p).map_err(|_|BAD)?;
            if text.len()>64*1024{return Err(LIMIT.into());}
            Some(Arc::<str>::from(text))
        }else{None};
        let data=field(self)?;
        let add_data=extra.contains_key("measurements")||self.samples.is_empty()||{
            let mut other=self.clone();other.samples.clear();other!=Self::default()
        };
        if add_data{extra.insert("measurements".into(),&data);}
        if !self.samples.is_empty()||color.contains_key("samples"){color.insert("samples".into(),&sample_data);}
        let color_data=field(&color)?;
        if color.contains_key("samples"){extra.insert("colorManagement".into(),&color_data);}
        let extra_data=field(&extra)?;
        root.insert("extra".into(),&extra_data);
        let text=serde_json::to_string(&root).map_err(|_|BAD)?;
        if text.len()>ROOT_LIMIT{return Err(LIMIT.into());}
        d.metadata.insert(ROOT.into(),text.into());
        if let Some(config)=config{d.metadata.insert(COLOR.into(),config);}
        Ok(())
    }
}
fn inside(p:Point,[w,h]:Coord)->bool{p.x>=0.&&p.y>=0.&&p.x<w as f64&&p.y<h as f64}
fn update_scale(book:&mut Book,original:Option<Line>,source:Coord,f:&impl Fn(Point)->Point)->Result<()>{
    if book.scale.unit=="px"&&book.scale.pixels==book.scale.units{return Ok(());}
    let center=Point::new(source[0]as f64*0.5,source[1]as f64*0.5);
    let p=f(center);
    let u=f(center+Point::new(1.,0.))-p;
    let v=f(center+Point::new(0.,1.))-p;
    let (x,y)=(u.norm(),v.norm());
    if !p.valid()||!x.is_finite()||!y.is_finite()||x.min(y)<1e-10{return Err(BAD.into());}
    let uniform=(x-y).abs()<x.max(y)*1e-5&&u.dot(v).abs()<=x*y*1e-5&&
        [Point::ZERO,Point::new(center.x*2.,0.),Point::new(0.,center.y*2.)].iter().all(|&q|{
            let expected=p+u*(q.x-center.x)+v*(q.y-center.y);
            (f(q)-expected).norm()<1e-4*x.max(y)*center.norm().max(1.)
        });
    let ratio=match (uniform,original,book.line){
        (true,_,_)=>x,
        (false,Some(a),Some(b))=>(b.b-b.a).norm()/(a.b-a.a).norm(),
        _=>(x*y).sqrt(),
    };
    if (ratio-1.).abs()>1e-7{book.scale.pixels*=ratio;}
    book.scale.recheck|=!uniform;
    Ok(())
}
/// Canvas mappings use pixel edges. If a crop puts a spot outside the new
/// frame it keeps its original ordinal, ready to reappear on a later expansion.
pub fn transform(d:&mut Document,source:Coord,into:Coord,map:impl Fn([f64;2])->[f64;2])->Result<()>{
    if !d.metadata.contains_key(COLOR)&&d.metadata.get(ROOT).is_none_or(|s|!s.contains("measurements")&&!s.contains("samples")){return Ok(());}
    if source.contains(&0)||into.contains(&0){return Err(BAD.into());}
    let mut book=Book::read_size(d,source)?;
    if book.hidden_samples.is_empty()&&book.samples.is_empty()&&d.metadata.get(ROOT).is_none_or(|s|!s.contains("measurements")){return Ok(());}
    let f=|q:Point|Point::from(map(q.xy()));
    let old=book.line;
    book.line=old.map(|line|line.map(f));
    for g in &mut book.groups{for p in Arc::make_mut(&mut g.points){*p=f(*p);}}
    for n in &mut book.notes{n.at=f(n.at);}
    update_scale(&mut book,old,source,&f)?;
    let mut all=std::mem::take(&mut book.samples);
    let mut hidden=std::mem::take(&mut book.hidden_samples);
    hidden.sort_by_key(|e|e.index);
    for h in hidden{all.insert(h.index.min(all.len()),h.spot);}
    for (index,mut spot) in all.into_iter().enumerate(){
        spot.at=f(spot.at);
        if !spot.valid(){return Err(BAD.into());}
        if inside(spot.at,into){book.samples.push(spot);}
        else{book.hidden_samples.push(Hidden{index,spot});}
    }
    book.write_size(d,into)
}
