//! MouseDraw.Refine v1 stores region settings without candidate pictures,
//! board-specific settings or references to layers in another document.
use super::*;

pub const MAX_JSON:usize=4_000_000;
const FORMAT:&str="MouseDraw.Refine";
const WRONG:&str="请选择 MouseDraw 导出的精修区域 JSON 文件";
fn check(size:[u32;2])->Result<[u32;2]>{
    if size.into_iter().any(|n|!(1..=16384).contains(&n)){return Err(SIZE.into());}
    Ok(size)
}
fn scaled(edges:[f64;4],from:[u32;2],to:[u32;2])->Result<Area>{
    let [x,y,w,h]=edges;
    if w<=0.||h<=0.||edges.into_iter().any(|v|!v.is_finite()){return Err(SIZE.into());}
    let start=|z:f64,k:usize|(z*to[k]as f64/from[k]as f64).floor().clamp(0.,to[k]as f64)as i32;
    let end=|z:f64,k:usize|(z*to[k]as f64/from[k]as f64).ceil().clamp(0.,to[k]as f64)as i32;
    let (a,b)=(start(x,0),start(y,1));
    bounds([a,b,end(x+w,0)-a,end(y+h,1)-b],to)
}
fn id_for(raw:&str,n:usize,ids:&mut BTreeSet<String>)->String{
    if valid_id(raw)&&ids.insert(raw.to_owned()){return raw.to_owned();}
    let mut index=n+1;
    loop{
        let id=format!("box-{index}");
        if ids.insert(id.clone()){return id;}
        index+=1;
    }
}
fn short(s:&str,n:usize)->String{s.chars().take(n).collect()}
fn row(f:&Frame,n:usize,area:Area,ids:&mut BTreeSet<String>)->Frame{
    let mut output=Frame::new(area);
    output.id=id_for(&f.id,n,ids);
    output.name=if f.name.trim().is_empty(){format!("区域 {}",n+1)}else{short(&f.name,96)};
    output.prompt=short(&f.prompt,16000);
    output.negative=short(&f.negative,16000);
    output.seed=short(&f.seed,10);
    output.seed.retain(|c|c.is_ascii_digit());
    if output.seed.parse::<u32>().is_err(){output.seed.clear();}
    output.seed_mode=match f.seed_mode.as_str(){"fixed"=>"fixed","random"=>"random",_=>"global"}.into();
    if color(&f.color){output.color.clone_from(&f.color);}
    output.fill=f.fill.clamp(0.,1.);
    output.border=f.border.clamp(0.,1.);
    output.stroke=f.stroke.clamp(1.,8.);
    output.locked=f.locked;output.ratio_lock=f.ratio_lock;output.enabled=f.enabled;output.own=f.own;
    output.overlap=f.overlap.clamp(0,256);
    output.feather=f.feather.clamp(0,200);
    output.strength=f.strength.clamp(0.01,1.);
    output.noise=f.noise.clamp(0.,1.);
    output
}
/// Scale both edges outwards to retain thin regions. The returned drawing
/// boxes never carry a reference to the source workbench.
pub fn remap(frames:&[Frame],from:[u32;2],to:[u32;2])->Result<Vec<Frame>>{
    check(from)?;check(to)?;
    if frames.len()>MAX_BOXES{return Err(BIG.into());}
    let mut ids=BTreeSet::new();
    frames.iter().enumerate().map(|(n,f)|{
        let area=scaled(f.area.map(f64::from),from,to)?;
        let result=row(f,n,area,&mut ids);
        validate_frame(&result,to,false)?;
        Ok(result)
    }).collect()
}
pub fn read(raw:&[u8],target:[u32;2],budget:usize,ctx:&Context)->Result<Vec<Frame>>{
    check(target)?;
    let mut w=Work::new(budget,ctx)?;
    let mut data=w.exchange(raw,MAX_JSON)?;
    if data["format"]!=FORMAT||data["version"]!=1{return Err(WRONG.into());}
    let from=check([whole(&data["width"])?as u32,whole(&data["height"])?as u32])?;
    let Value::Array(mut rows)=take(&mut data,"boxes")else{return Err(WRONG.into());};
    if rows.len()>MAX_BOXES{return Err(BIG.into());}
    let mut ids=BTreeSet::new();
    for (n,item) in rows.iter_mut().enumerate(){
        w.ctx.checkpoint()?;
        item.as_object_mut().ok_or(WRONG)?.retain(|k,_|FRAME_FIELDS.contains(&k.as_str()));
        guards::clean(item,&mut w)?;
        let mut edges=[0.;4];
        for (edge,key) in edges.iter_mut().zip(AREA_KEYS){*edge=item[key].as_f64().ok_or(SIZE)?;}
        rect_into(item,scaled(edges,from,target)?);
        item["id"]=json!(id_for(item["id"].as_str().unwrap_or(""),n,&mut ids));
        for (key,limit) in [("name",96),("prompt",16000),("negative",16000)]{
            if let Some(text)=item[key].as_str(){item[key]=json!(short(text,limit));}
        }
        let mut seed=short(item["seed"].as_str().unwrap_or(""),10);
        seed.retain(|c|c.is_ascii_digit());
        if seed.parse::<u32>().is_err(){seed.clear();}
        item["seed"]=json!(seed);
        if !item["seedMode"].is_null()&&!matches!(item["seedMode"].as_str(),Some("fixed"|"random")){
            item["seedMode"]=json!("global");
        }
        for (key,min,max,default) in [("fill",0.,1.,0.05),("border",0.,1.,0.85),("stroke",1.,8.,2.),
            ("overlap",0.,256.,32.),("feather",0.,200.,22.),("strength",0.01,1.,0.5),("noise",0.,1.,0.)]{
            item[key]=json!(item[key].as_f64().unwrap_or(default).clamp(min,max));
        }
    }
    let tmp=Document::new(1,1,mousedraw_canvas::Depth::Eight)?;
    frames(Value::Array(rows),target,None,&mut album::Reader::new(&tmp),&mut w)
}
pub fn write(frames:&[Frame],size:[u32;2],budget:usize,ctx:&Context)->Result<Vec<u8>>{
    let mut w=Work::new(budget,ctx)?;
    if frames.len()>MAX_BOXES{return Err(BIG.into());}
    for f in frames{
        w.claim(1800+f.prompt.len().min(64000)+f.negative.len().min(64000))?;
    }
    let rows=remap(frames,size,size)?;
    let mut obj=json!({"format":FORMAT,"version":1,"width":size[0],"height":size[1]});
    obj["boxes"]=write_frames(&rows,size,None,&mut w)?;
    let mut out=store::Text{raw:vec![],cap:MAX_JSON.min(w.left)};
    serde_json::to_writer(&mut out,&obj).map_err(|_|"精修区域配置超过 400 万字节或本次内存额度")?;
    ctx.checkpoint()?;
    Ok(out.raw)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn drawing_boxes_expand_both_edges_and_drop_foreign_attachments(){
        let ctx=Context::standalone();
        let mut f=Frame::new([1,1,2,2]);
        f.name="细部".into();
        f.seed="004".into();f.seed_mode="fixed".into();
        f.prompt="Bearer synthetic-credential".into();
        f.extra=json!({"name":"hidden","url":"link"});
        f.mask=Some(Mask::new(Arc::from([42]),f.area));
        f.push(Candidate::new(Arc::from([50]),f.area)).unwrap();
        let bytes=write(&[f.clone(),f],[6,6],1<<20,&ctx).unwrap();
        let text=std::str::from_utf8(&bytes).unwrap();
        for key in ["credential","hidden","mask","candidates","url"]{assert!(!text.contains(key));}
        let rows=read(&bytes,[3,6],1<<20,&ctx).unwrap();
        assert_eq!(rows[0].area,[0,1,2,2]);
        assert_eq!(rows[0].seed,"004");
        assert_eq!(rows[0].name,"细部");
        assert_ne!(rows[0].id,rows[1].id);
        assert_eq!(remap(&rows,[3,6],[6,12]).unwrap()[0].area,[0,2,4,4]);
    }
    #[test]
    fn area_only_exchange_requires_dimensions_and_its_own_header(){
        let ctx=Context::standalone();
        let mut value=json!({"format":"NovelAI.FitResolution","version":1,"width":8,"height":8,"boxes":[]});
        assert!(read(value.to_string().as_bytes(),[4,4],1<<20,&ctx).is_err());
        value["format"]=json!(FORMAT);
        value["boxes"]=json!([{"x":-3,"y":1,"w":4,"h":1,"strength":0.0}]);
        let bytes=serde_json::to_vec(&value).unwrap();
        assert!(read(&bytes,[0,3],1<<20,&ctx).is_err());
        assert!(read(&bytes,[4,4],8,&ctx).is_err());
        let restored=read(&bytes,[8,8],1<<20,&ctx).unwrap();
        assert_eq!(restored[0].area,[0,1,1,1]);
        assert_eq!(restored[0].strength,0.01);
    }
}
