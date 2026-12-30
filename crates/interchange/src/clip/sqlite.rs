//! Read only table b-trees and bounded records from the supplied bytes.
//! No database engine, query evaluation, schema expressions or side files.
use super::{Context,Result,LIMIT};
use std::{borrow::Cow,collections::BTreeMap};

const BAD:&str="CLIP 的内嵌数据库页面或记录不完整";
const SCHEMA:&str="CLIP 的图层表结构暂不支持";
const TABLES:[&str;10]=["Canvas","CanvasPreview","Layer","Mipmap","MipmapInfo","Offscreen","TimeLine","Track","Ruler","RulerPerspective"];
const COLUMNS:usize=1024;

fn get<'a>(data:&mut &'a [u8],n:usize)->Result<&'a [u8]>{
    let (a,b)=data.split_at_checked(n).ok_or(BAD)?;
    *data=b;
    Ok(a)
}
fn short(input:&[u8])->Result<usize>{
    Ok(u16::from_be_bytes(input.get(..2).ok_or(BAD)?.try_into().map_err(|_|BAD)?) as usize)
}
fn long(input:&[u8])->Result<usize>{
    Ok(u32::from_be_bytes(input.get(..4).ok_or(BAD)?.try_into().map_err(|_|BAD)?) as usize)
}
fn variable(input:&mut &[u8])->Result<u64>{
    let mut n=0u64;
    for _ in 0..8{
        let c=get(input,1)?[0];
        n=n*128+u64::from(c&127);
        if c<128{return Ok(n);}
    }
    Ok((n<<8)|u64::from(get(input,1)?[0]))
}
fn length(data:&mut &[u8])->Result<usize>{
    usize::try_from(variable(data)?).map_err(|_|BAD.into())
}
fn decode(raw:&[u8],encoding:u8)->Result<Cow<'_,str>>{
    if encoding==1{
        return std::str::from_utf8(raw).map(Cow::Borrowed).map_err(|_|BAD.into());
    }
    if !raw.len().is_multiple_of(2){return Err(BAD.into());}
    let chars=raw.chunks_exact(2).map(|v|if encoding==2{u16::from_le_bytes([v[0],v[1]])}else{u16::from_be_bytes([v[0],v[1]])});
    Ok(Cow::Owned(char::decode_utf16(chars).collect::<std::result::Result<String,_>>().map_err(|_|BAD)?))
}

#[derive(Clone,Copy)]
enum Cell<'a>{
    Empty,Number(i64),Real(f64),Text(&'a [u8]),Blob(&'a [u8])
}
impl<'a> Cell<'a>{
    fn string(self,enc:u8,max:usize)->Result<Cow<'a,str>>{
        match self{
            Cell::Text(bytes) if bytes.len()<=max=>decode(bytes,enc),
            _=>Err(SCHEMA.into()),
        }
    }
    fn number(self)->Option<f64>{
        match self{
            Cell::Number(v)=>Some(v as f64),
            Cell::Real(v) if v.is_finite()=>Some(v),
            _=>None,
        }
    }
}
fn record(data:&[u8])->Result<Vec<Cell<'_>>>{
    let mut head=data;
    let header=length(&mut head)?;
    let prefix=data.len()-head.len();
    let mut types=data.get(prefix..header).ok_or(BAD)?;
    let mut content=&data[header..];
    let mut cells=Vec::with_capacity(types.len().min(128));
    while !types.is_empty(){
        if cells.len()>=COLUMNS{return Err(SCHEMA.into());}
        let t=length(&mut types)?;
        cells.push(match t{
            0=>Cell::Empty,
            1..=6=>{
                let bytes=get(&mut content,[0,1,2,3,4,6,8][t])?;
                let mut n=[if bytes[0]&128!=0{255}else{0};8];
                n[8-bytes.len()..].copy_from_slice(bytes);
                Cell::Number(i64::from_be_bytes(n))
            }
            7=>Cell::Real(f64::from_be_bytes(get(&mut content,8)?.try_into().map_err(|_|BAD)?)),
            8|9=>Cell::Number((t-8) as i64),
            10|11=>return Err(BAD.into()),
            _=>{
                let bytes=get(&mut content,(t-12)/2)?;
                if t%2==0{Cell::Blob(bytes)}else{Cell::Text(bytes)}
            }
        });
    }
    if !content.is_empty(){return Err(BAD.into());}
    Ok(cells)
}

// Read an identifier only. Attribute types, default expressions and
// constraints are skipped without constructing an executable statement.
fn identifier(text:&str)->Result<(&str,&str)>{
    let value=text.trim_start();
    let c=*value.as_bytes().first().ok_or(SCHEMA)?;
    let (name,end)=if matches!(c,b'"'|b'['|b'\''|0x60){
        let close=if c==b'['{b']'}else{c};
        let n=value.as_bytes()[1..].iter().position(|&v|v==close).ok_or(SCHEMA)?+1;
        (&value[1..n],n+1)
    }else{
        let n=value.bytes().take_while(|c|c.is_ascii_alphanumeric()||*c==b'_'||*c==b'$'||*c>=128).count();
        (&value[..n],n)
    };
    if name.is_empty()||name.len()>256{return Err(SCHEMA.into());}
    Ok((name,&value[end..]))
}
fn columns(table:&str,sql:&str)->Result<(BTreeMap<String,usize>,Option<usize>)>{
    let (first,tail)=identifier(sql)?;
    let (kind,mut tail)=identifier(tail)?;
    if !first.eq_ignore_ascii_case("CREATE")||!kind.eq_ignore_ascii_case("TABLE"){return Err(SCHEMA.into());}
    let (mut name,after)=identifier(tail)?;
    tail=after;
    if name.eq_ignore_ascii_case("IF"){
        for keyword in ["NOT","EXISTS"]{
            let (word,next)=identifier(tail)?;
            if !word.eq_ignore_ascii_case(keyword){return Err(SCHEMA.into());}
            tail=next;
        }
        (name,tail)=identifier(tail)?;
    }
    if !name.eq_ignore_ascii_case(table){return Err(SCHEMA.into());}
    let body=tail.trim_start().strip_prefix('(').ok_or(SCHEMA)?;
    let mut start=0;
    let mut quote=0u8;
    let mut depth=0;
    let mut names=BTreeMap::new();
    let mut primary=None;
    let mut folded=std::collections::BTreeSet::new();
    for (i,ch) in body.bytes().enumerate(){
        if quote!=0{
            if ch==quote{quote=0;}
            continue;
        }
        match ch{
            b'"'|b'\''|0x60=>quote=ch,
            b'['=>quote=b']',
            b'('=>{depth+=1;if depth>64{return Err(SCHEMA.into());}}
            b')' if depth!=0=>depth-=1,
            b','|b')' if depth==0=>{
                let (field,qualifiers)=identifier(&body[start..i])?;
                let lower=field.to_ascii_lowercase();
                if !matches!(lower.as_str(),"constraint"|"primary"|"foreign"|"check"|"unique"){
                    if names.len()>=COLUMNS||!folded.insert(lower){return Err(SCHEMA.into());}
                    let words=qualifiers.split_whitespace().map(str::to_ascii_lowercase).collect::<Vec<_>>();
                    if words.iter().any(|s|s=="generated"){return Err(SCHEMA.into());}
                    if words.first().is_some_and(|s|s=="integer")
                        &&words.windows(2).any(|p|p[0]=="primary"&&p[1]=="key"){
                        primary=Some(names.len());
                    }
                    names.insert(field.to_string(),names.len());
                }
                start=i+1;
                if ch==b')'{
                    let trailing=body[start..].trim().trim_end_matches(';').trim();
                    if !names.is_empty()&&(trailing.is_empty()||trailing.eq_ignore_ascii_case("STRICT")){
                        return Ok((names,primary));
                    }
                    return Err(SCHEMA.into());
                }
            }
            _=>{}
        }
    }
    Err(SCHEMA.into())
}

struct Table{
    root:usize,
    fields:BTreeMap<String,usize>,
    primary:Option<usize>,
}
pub(super) struct Row<'a>{
    fields:&'a Table,
    values:&'a [Cell<'a>],
    id:i64,
    encoding:u8,
}
impl<'a> Row<'a>{
    fn get(&self,name:&str)->Cell<'a>{
        let Some(&index)=self.fields.fields.get(name)else{return Cell::Empty;};
        let value=self.values.get(index).copied().unwrap_or(Cell::Empty);
        if matches!(value,Cell::Empty)&&self.fields.primary==Some(index){Cell::Number(self.id)}else{value}
    }
    pub fn present(&self,key:&str)->bool{!matches!(self.get(key),Cell::Empty)}
    pub fn number(&self,key:&str,default:f64)->f64{self.get(key).number().unwrap_or(default)}
    pub fn index(&self,key:&str)->Result<u64>{
        match self.get(key){
            Cell::Empty=>Ok(0),
            value=>{
                let n=value.number().ok_or(SCHEMA)?;
                if n.fract()!=0.||n>u32::MAX as f64{return Err(BAD.into());}
                Ok(n.max(0.) as u64)
            }
        }
    }
    pub fn bytes(&self,key:&str)->Option<&'a [u8]>{
        match self.get(key){Cell::Blob(raw)=>Some(raw),_=>None}
    }
    pub fn text(&self,name:&str,limit:usize)->Option<Cow<'a,str>>{
        self.get(name).string(self.encoding,limit).ok()
    }
}

struct Pages<'a>{
    data:&'a [u8],
    size:usize,
    usable:usize,
    seen:Vec<bool>,
    ctx:&'a Context,
    left:usize,
}

impl<'a> Pages<'a>{
    fn grab(&mut self,number:usize)->Result<&'a [u8]>{
        self.ctx.checkpoint()?;
        let index=number.checked_sub(1).ok_or(BAD)?;
        let flag=self.seen.get_mut(index).ok_or(BAD)?;
        if *flag{return Err(BAD.into());}
        *flag=true;
        let start=index*self.size;
        Ok(&self.data[start..start+self.usable])
    }
    fn leaf(&mut self,cell:&mut &'a [u8],n:usize)->Result<Cow<'a,[u8]>>{
        self.left=self.left.checked_sub(n).ok_or(BAD)?;
        let max=self.usable-35;
        if n<=max{return Ok(Cow::Borrowed(get(cell,n)?));}
        let min=(self.usable-12)*32/255-23;
        let choice=min+(n-min)%(self.usable-4);
        let local=if choice<=max{choice}else{min};
        let mut bytes=Vec::new();
        bytes.try_reserve_exact(n).map_err(|_|LIMIT)?;
        bytes.extend_from_slice(get(cell,local)?);
        let mut next=long(get(cell,4)?)?;
        while bytes.len()<n{
            let source=self.grab(next)?;
            next=long(source)?;
            let count=(self.usable-4).min(n-bytes.len());
            bytes.extend_from_slice(&source[4..4+count]);
        }
        if next!=0{return Err(BAD.into());}
        Ok(Cow::Owned(bytes))
    }
    fn scan(
        &mut self,root:usize,limit:usize,max_bytes:usize,
        mut accept:impl FnMut(i64,&[Cell<'_>])->Result<()>
    )->Result<()>{
        let mut todo=vec![(root,0u8)];
        let mut rows=0usize;
        while let Some((id,depth))=todo.pop(){
            if depth>32{return Err(BAD.into());}
            let page=self.grab(id)?;
            let base=if id==1{100}else{0};
            let interior=match page[base]{5=>true,13=>false,_=>return Err(SCHEMA.into())};
            let n=short(&page[base+3..])?;
            let start=base+if interior{12}else{8};
            let first=start+n*2;
            if first>page.len()||todo.len()+n>65536{return Err(BAD.into());}
            let mut cells=Vec::with_capacity(n);
            for i in 0..n{
                let p=short(&page[start+i*2..])?;
                if p<first||p>=page.len(){return Err(BAD.into());}
                cells.push((p,i));
            }
            cells.sort_unstable();
            let mut bounds=vec![0..0;n];
            let mut end=page.len();
            for (p,order) in cells.into_iter().rev(){
                if p>=end{return Err(BAD.into());}
                bounds[order]=p..end;
                end=p;
            }
            if interior{
                todo.push((long(&page[base+8..])?,depth+1));
                for span in bounds.into_iter().rev(){
                    let mut bytes=&page[span];
                    let child=long(get(&mut bytes,4)?)?;
                    variable(&mut bytes)?;
                    todo.push((child,depth+1));
                }
                continue;
            }
            for span in bounds{
                rows+=1;
                if rows>limit{return Err(LIMIT.into());}
                if rows.is_multiple_of(128){self.ctx.checkpoint()?;}
                let mut input=&page[span];
                let len=length(&mut input)?;
                let id=variable(&mut input)? as i64;
                if len==0||len>max_bytes{return Err(LIMIT.into());}
                let bytes=self.leaf(&mut input,len)?;
                accept(id,&record(&bytes)?)?;
            }
        }
        Ok(())
    }
}
pub(super) struct Database<'a>{
    tables:BTreeMap<&'static str,Table>,
    pages:Pages<'a>,
    encoding:u8,
}
impl<'a> Database<'a>{
    pub fn open(data:&'a [u8],ctx:&'a Context)->Result<Self>{
        if data.len()<512||!data.starts_with(b"SQLite format 3\0"){return Err(BAD.into());}
        let size=match short(&data[16..])?{1=>65536,v=>v};
        if size<512||!size.is_power_of_two()||!data.len().is_multiple_of(size)
            ||!matches!(data[18],1|2)||!matches!(data[19],1|2)||data[21..24]!=[64,32,32]{
            return Err(BAD.into());
        }
        let usable=size-data[20] as usize;
        let count=data.len()/size;
        let encoding=match long(&data[56..])?{v @ 1..=3=>v as u8,_=>return Err(SCHEMA.into())};
        if usable<480||count>131072{return Err(BAD.into());}
        let mut pages=Pages{data,size,usable,seen:vec![false;count],left:data.len(),ctx};
        let mut tables=BTreeMap::new();
        let mut names=0usize;
        pages.scan(1,2048,128<<10,|_,cells|{
            let [kind,name,owner,root,sql,..]=cells else{return Err(SCHEMA.into());};
            if !kind.string(encoding,64)?.eq_ignore_ascii_case("table"){return Ok(());}
            let title=name.string(encoding,512)?;
            let Some(&table)=TABLES.iter().find(|&&item|title.eq_ignore_ascii_case(item))else{return Ok(());};
            if !owner.string(encoding,512)?.eq_ignore_ascii_case(table){return Err(SCHEMA.into());}
            let Cell::Number(page)=*root else{return Err(SCHEMA.into());};
            if page<=1||page as usize>count||tables.contains_key(table){return Err(SCHEMA.into());}
            let definition=sql.string(encoding,128<<10)?;
            let (fields,primary)=columns(table,&definition)?;
            names+=fields.len();
            if names>4096{return Err(LIMIT.into());}
            tables.insert(table,Table{root:page as usize,fields,primary});
            Ok(())
        })?;
        Ok(Self{tables,pages,encoding})
    }
    pub fn has(&self,name:&str)->bool{self.tables.contains_key(name)}
    pub fn each(
        &mut self,name:&str,max_rows:usize,max_record:usize,
        mut receive:impl FnMut(&Row<'_>)->Result<()>,
    )->Result<()>{
        let table=self.tables.get(name).ok_or(SCHEMA)?;
        let encoding=self.encoding;
        self.pages.scan(table.root,max_rows,max_record,|id,values|{
            receive(&Row{fields:table,values,id,encoding})
        })
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn read_schema_names_but_never_accept_virtual_tables_or_expressions_as_a_source(){
        let (names,pk)=columns("Canvas","CREATE TABLE [Canvas] (MainId INTEGER PRIMARY KEY, \"Label\" TEXT DEFAULT 'a,b', X DECIMAL(12,2), UNIQUE(X, Label))").unwrap();
        assert_eq!(pk,Some(0));
        assert_eq!(names["X"],2);
        for sql in [
            "CREATE VIRTUAL TABLE Canvas USING extension",
            "CREATE TABLE Canvas AS SELECT 1",
            "CREATE TABLE Canvas(x BOOL); SELECT 1",
            "CREATE TABLE Canvas(A, a)",
            "CREATE TABLE Other(A)",
            "CREATE TABLE Canvas(x GENERATED ALWAYS AS (2))"
        ]{assert!(columns("Canvas",sql).is_err());}
    }
    #[test]
    fn raw_serial_types_and_utf16_read_without_loss(){
        let row=record(&[5,1,3,8,17,255,0xff,0x80,0,0x2d,0x4e]).unwrap();
        assert_eq!(row[0].number(),Some(-1.));
        assert_eq!(row[1].number(),Some(-32768.));
        assert_eq!(row[2].number(),Some(0.));
        assert_eq!(row[3].string(2,8).unwrap(),"中");
        assert!(record(&[2,11]).is_err());
        assert!(record(&[129,1,2]).is_err());
        assert!(record(&[2,6,0,0]).is_err());
    }
}
