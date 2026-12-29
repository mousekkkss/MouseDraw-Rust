//! Bounded Photoshop action descriptors. Unknown field types prevent
//! editing that object and leave the original block and visible pixels intact.
use std::collections::BTreeMap;
pub(super) type Fields=BTreeMap<String,Field>;
#[derive(Debug,Clone)]
pub(super) enum Field{
    Text(String),Enum(String,String),Data(Vec<u8>),Int(i32),Real(f64),Bool(bool),
    Object(String,Fields),List(Vec<Field>),Unit([u8;4],f64),Channel(String),
}
impl Field{
    pub fn choice(group:&str,key:&str)->Self{Self::Enum(group.into(),key.into())}
}
pub(super) fn get<'a>(fields:&'a Fields,key:&str)->Option<&'a str>{
    match fields.get(key)?{Field::Enum(_,value)|Field::Text(value)=>Some(value),_=>None}
}
pub(super) fn number(fields:&Fields,key:&str,default:f64)->Option<f64>{
    match fields.get(key){
        Some(Field::Real(v)|Field::Unit(_,v))=>Some(*v),
        Some(Field::Int(v))=>Some(f64::from(*v)),None=>Some(default),_=>None,
    }
}
pub(super) struct Reader<'a>{rest:&'a [u8],items:usize}
impl<'a> Reader<'a>{
    pub fn new(raw:&'a [u8])->Self{Self{rest:raw,items:16384}}
    pub fn presets(raw:&'a [u8])->Self{Self{rest:raw,items:262144}}
    pub fn remaining(&self)->&'a [u8]{self.rest}
    fn take(&mut self,n:usize)->Option<&'a [u8]>{
        let (first,rest)=self.rest.split_at_checked(n)?;
        self.rest=rest;Some(first)
    }
    fn exact<const N:usize>(&mut self)->Option<[u8;N]>{self.take(N)?.try_into().ok()}
    pub fn u16(&mut self)->Option<u16>{Some(u16::from_be_bytes(self.exact()?))}
    fn word(&mut self)->Option<u32>{Some(u32::from_be_bytes(self.exact()?))}
    pub fn float(&mut self)->Option<f64>{
        let v=f64::from_be_bytes(self.exact()?);
        v.is_finite().then_some(v)
    }
    fn name(&mut self)->Option<String>{
        let len=self.word()? as usize;
        if len>1024{return None;}
        let text=self.take(if len==0{4}else{len})?;
        Some(std::str::from_utf8(text).ok()?.to_owned())
    }
    fn unicode(&mut self)->Option<String>{
        let count=self.word()? as usize;
        if count>65538{return None;}
        let v=self.take(count*2)?.chunks_exact(2).map(|x|u16::from_be_bytes([x[0],x[1]])).collect::<Vec<_>>();
        Some(String::from_utf16(&v).ok()?.trim_end_matches('\0').to_owned())
    }
    fn field(&mut self,depth:usize)->Option<Field>{
        if depth>16{return None;}
        self.items=self.items.checked_sub(1)?;
        Some(match &self.exact::<4>()?{
            b"TEXT"=>Field::Text(self.unicode()?),
            b"enum"=>Field::Enum(self.name()?,self.name()?),
            b"tdta"|b"alis"|b"Pth "=>{
                let n=self.word()?;
                Field::Data(self.take(n as usize)?.to_vec())
            }
            b"long"=>Field::Int(self.word()? as i32),
            b"doub"=>Field::Real(self.float()?),
            b"bool"=>Field::Bool(self.take(1)?[0]!=0),
            b"UntF"=>Field::Unit(self.exact()?,self.float()?),
            b"obj "=>{
                // A single enumerated channel reference. Never follow an
                // object path, file alias, or a reference to another layer.
                if self.word()?!=1||self.exact::<4>()?!=*b"Enmr"{return None;}
                self.unicode()?;
                if self.name()?!="Chnl"||self.name()?!="Chnl"{return None;}
                Field::Channel(self.name()?)
            }
            b"ObAr"=>{
                // Placed image envelopes use arrays of unit-bearing numbers.
                self.word()?;
                self.unicode()?;
                let class=self.name()?;
                let n=self.word()? as usize;
                if n>16{return None;}
                let mut axes=Fields::new();
                for _ in 0..n{
                    let name=self.name()?;
                    if self.exact::<4>()?!=*b"UnFl"{return None;}
                    let units=self.exact()?;
                    let count=self.word()? as usize;
                    self.items=self.items.checked_sub(count)?;
                    let mut values=Vec::with_capacity(count);
                    for _ in 0..count{values.push(Field::Unit(units,self.float()?));}
                    if axes.insert(name,Field::List(values)).is_some(){return None;}
                }
                Field::Object(class,axes)
            }
            b"Objc"|b"GlbO"=>{
                let (class,data)=self.object(depth+1)?;
                Field::Object(class,data)
            }
            b"VlLs"=>{
                let count=self.word()? as usize;
                if count>self.items{return None;}
                let mut out=Vec::new();
                for _ in 0..count{out.push(self.field(depth+1)?);}
                Field::List(out)
            }
            _=>return None,
        })
    }
    fn object(&mut self,depth:usize)->Option<(String,Fields)>{
        self.unicode()?;
        let class=self.name()?;
        let n=self.word()? as usize;
        if n>self.items{return None;}
        let mut map=Fields::new();
        for _ in 0..n{
            if map.insert(self.name()?,self.field(depth)?).is_some(){return None;}
        }
        Some((class,map))
    }
    pub fn descriptor(&mut self)->Option<(String,Fields)>{
        if self.word()?!=16{return None;}
        self.object(0)
    }
}
fn word(b:&mut Vec<u8>,n:usize){b.extend_from_slice(&(n as u32).to_be_bytes());}
fn unicode(b:&mut Vec<u8>,s:&str){
    word(b,s.encode_utf16().count()+1);
    for n in s.encode_utf16().chain([0]){b.extend_from_slice(&n.to_be_bytes());}
}
fn name(b:&mut Vec<u8>,s:&str){
    word(b,if s.len()==4{0}else{s.len()});
    b.extend_from_slice(s.as_bytes());
}
fn field(b:&mut Vec<u8>,item:&Field){
    match item{
        Field::Text(s)=>{b.extend_from_slice(b"TEXT");unicode(b,s);}
        Field::Enum(ty,id)=>{b.extend_from_slice(b"enum");name(b,ty);name(b,id);}
        Field::Channel(id)=>{
            b.extend_from_slice(b"obj ");word(b,1);b.extend_from_slice(b"Enmr");unicode(b,"");
            name(b,"Chnl");name(b,"Chnl");name(b,id);
        }
        Field::Data(raw)=>{b.extend_from_slice(b"tdta");word(b,raw.len());b.extend_from_slice(raw);}
        Field::Int(n)=>{b.extend_from_slice(b"long");b.extend_from_slice(&n.to_be_bytes());}
        Field::Real(n)=>{b.extend_from_slice(b"doub");b.extend_from_slice(&n.to_be_bytes());}
        Field::Bool(v)=>{b.extend_from_slice(b"bool");b.push(u8::from(*v));}
        Field::Unit(unit,v)=>{b.extend_from_slice(b"UntF");b.extend_from_slice(unit);b.extend_from_slice(&v.to_be_bytes());}
        Field::Object(class,entries)=>{b.extend_from_slice(b"Objc");object(b,class,entries);}
        Field::List(items)=>{b.extend_from_slice(b"VlLs");word(b,items.len());for item in items{field(b,item);}}
    }
}
fn object(b:&mut Vec<u8>,class:&str,data:&Fields){
    unicode(b,"");name(b,class);word(b,data.len());
    for (key,value) in data{name(b,key);field(b,value);}
}
pub(super) fn write(b:&mut Vec<u8>,class:&str,data:&Fields){
    word(b,16);object(b,class,data);
}
