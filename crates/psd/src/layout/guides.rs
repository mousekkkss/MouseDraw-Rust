use super::*;
use mousedraw_guides::{self as guides,Axis,Book,Grid,Line};

const EMPTY:&str="00000000-0000-0000-0000-000000000000";
const ANGLE:&str="标准 PSD 只显示水平和垂直参考线，斜线与锁定状态另存为 MouseDraw 附加设置";

fn clean(mut book:Book)->Res<Book>{
    book.validate()?;
    book.extra.clear();
    if let Some(grid)=&mut book.grid{grid.extra.clear();}
    for guide in &mut book.items{guide.extra.clear();}
    Ok(book)
}
fn decode(data:Value)->Res<Book>{
    clean(serde_json::from_value(data).map_err(|_|BAD)?)
}
fn position(line:&Line)->Option<(i32,u8)>{
    let n=line.normal();
    let (at,axis)=if n.y.abs()<1e-12{(line.at*n.x,0)}
        else if n.x.abs()<1e-12{(line.at*n.y,1)}else{return None;};
    Some(((32.*at).round()as i32,axis))
}
fn records(book:&Book)->Res<Vec<(u16,Vec<u8>)>>{
    let mut plain=vec![];
    let mut colors=vec![];
    let mut names=vec![];
    let grid=book.grid.as_ref();
    let lines=book.items.iter().filter_map(|g|position(g).map(|p|(p,g))).collect::<Vec<_>>();
    for (out,version) in [(&mut plain,1),(&mut colors,2)]{
        push(out,version);
        for axis in [Axis::X,Axis::Y]{
            let interval=grid.map_or(64*32,|q|(q.pitch(axis)*32.).round().max(1.)as u32);
            push(out,interval);
        }
        push(out,lines.len()as u32);
    }
    push(&mut names,lines.len()as u32);
    for ((at,axis),line) in lines{
        for out in [&mut plain,&mut colors]{
            push(out,at as u32);out.push(axis);
        }
        colors.push(0);
        colors.extend_from_slice(&guides::rgb(&line.color).ok_or(BAD)?);
        let id=&line.id;
        push(&mut names,id.len()as u32);names.extend_from_slice(id.as_bytes());
        push(&mut names,0);push(&mut names,36);names.extend_from_slice(EMPTY.as_bytes());
    }
    Ok(vec![(1032,plain),(1092,colors),(1097,names)])
}
pub(super) fn encode(input:Value,b:&mut Budget<'_>)->Res<OutputData>{
    let book=decode(input)?;
    if book.items.iter().any(|g|position(g).is_none()){b.warn(ANGLE);}
    Ok(OutputData{native:records(&book)?,options:serde_json::to_value(book).map_err(|_|BAD)?})
}

fn lines(raw:&[u8],version:u32)->Res<Book>{
    let mut c=Cursor(raw);
    if c.number()?!=version{return Err(BAD.into());}
    let x=f64::from(c.number()?)/32.;
    let y=f64::from(c.number()?)/32.;
    let count=c.number()? as usize;
    let stride=if version==1{5}else{9};
    if count>guides::MAX_LINES||c.0.len()!=count*stride{return Err(BAD.into());}
    let mut result=Book::default();
    let grid=Grid{x,y,..Grid::default()};
    if grid.valid(){result.grid=Some(grid);}
    for n in 0..count{
        let at=f64::from(c.number()?as i32)/32.;
        let axis=match c.byte()?{0=>Axis::X,1=>Axis::Y,_=>return Err(BAD.into())};
        let mut line=Line{id:format!("psd-guide-{}",n+1),at,axis,..Line::default()};
        if version==2{
            c.byte()?;
            line.color=guides::hex([c.byte()?,c.byte()?,c.byte()?]);
        }
        result.items.push(line);
    }
    clean(result)
}
fn read_ids(raw:&[u8],count:usize)->Res<Vec<String>>{
    let mut r=Cursor(raw);
    if r.number()?as usize!=count{return Err(BAD.into());}
    let mut names=vec![];
    let mut taken=BTreeSet::new();
    for _ in 0..count{
        let n=r.number()?as usize;
        let id=std::str::from_utf8(r.take(n)?).map_err(|_|BAD)?;
        if !valid_id(id)||!taken.insert(id){return Err(BAD.into());}
        names.push(id.to_owned());
        r.number()?;
        let n=r.number()?as usize;r.take(n)?;
    }
    if !r.0.is_empty(){return Err(BAD.into());}
    Ok(names)
}
pub(super) fn read(doc:&Document,precise:Option<Value>,b:&mut Budget<'_>)->Res<Value>{
    if let Some(value)=precise{
        if let Ok(book)=decode(value)&&let Ok(rebuilt)=records(&book)
            &&rebuilt.iter().all(|(id,data)|doc.assets.get(&asset(*id)).is_some_and(|v|v.as_ref()==data.as_slice())){
            return serde_json::to_value(book).map_err(|_|BAD.into());
        }
        b.warn(FALLBACK);
    }
    let mut plain=doc.assets.get(&asset(1032)).map(|raw|lines(raw,1)).transpose();
    let mut colors=doc.assets.get(&asset(1092)).map(|raw|lines(raw,2)).transpose();
    if plain.is_err(){b.preserve(SKIP);plain=Ok(None);}
    if colors.is_err(){b.preserve(SKIP);colors=Ok(None);}
    let mut book=match (plain?,colors?){
        (Some(mut base),Some(tinted))=>{
            if base.items.len()==tinted.items.len()&&base.items.iter().zip(&tinted.items).all(|(a,c)|a.axis==c.axis&&a.at==c.at){
                for (row,source) in base.items.iter_mut().zip(tinted.items){row.color=source.color;}
            }else{b.warn(FALLBACK);}
            base
        }
        (Some(base),None)|(None,Some(base))=>base,
        (None,None)=>return Err(BAD.into()),
    };
    if let Some(raw)=doc.assets.get(&asset(1097)){
        match read_ids(raw,book.items.len()){
            Ok(ids)=>{for (line,id) in book.items.iter_mut().zip(ids){line.id=id;}}
            Err(_)=>b.warn(FALLBACK),
        }
    }
    serde_json::to_value(book).map_err(|_|BAD.into())
}
