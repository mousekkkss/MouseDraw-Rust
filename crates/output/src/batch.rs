use super::*;
use std::{collections::BTreeSet,fs,io::{BufWriter,Read},path::PathBuf};
use tempfile::NamedTempFile;
use zip::{ZipWriter,write::SimpleFileOptions};

#[derive(Clone,Copy,Debug,PartialEq,Eq,Default,Serialize,Deserialize)]
pub enum Mode{#[default] Current,Variations,Layers,Compositions}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Default,Serialize,Deserialize)]
pub enum Fit{#[default] Contain,Cover,Stretch}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub enum Size{Percent(f64),Pixels(Coord)}
#[derive(Clone,Debug,Default,PartialEq,Serialize,Deserialize)]
pub struct Axis{
    pub parent:Option<LayerId>,
    pub selected:Vec<LayerId>,
    pub optional:bool,
    pub preserve_others:bool,
}
#[derive(Clone,Debug,Default,PartialEq,Serialize,Deserialize)]
pub struct Composition{
    pub title:String,
    pub visible:Vec<(LayerId,bool)>,
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Batch{
    pub mode:Mode,
    pub axes:Vec<Axis>,
    pub layers:Vec<LayerId>,
    pub compositions:Vec<Composition>,
    /// Explicit canvas regions, in the same coordinate system as Settings::area.
    pub regions:Vec<(String,[i32;4])>,
    pub exclude:Vec<LayerId>,
    pub settings:Settings,
    pub formats:Vec<Format>,
    pub sizes:Vec<Size>,
    pub fit:Fit,
    pub prefix:String,
    /// Optional suffix for each scale preset, e.g. @2x.
    pub suffixes:Vec<String>,
}
impl Default for Batch{
    fn default()->Self{Self{
        mode:Mode::Current,axes:vec![],layers:vec![],compositions:vec![],regions:vec![],exclude:vec![],
        settings:Settings::default(),formats:vec![Format::Png],sizes:vec![Size::Percent(100.)],
        fit:Fit::Contain,prefix:"作品".into(),suffixes:vec![],
    }}
}
pub enum Destination{
    File(PathBuf),
    Archive(PathBuf,u64),
    Directory(PathBuf),
}
impl Destination{
    pub fn path(&self)->&Path{match self{Self::File(p)|Self::Archive(p,_)|Self::Directory(p)=>p}}
}
#[derive(Default)]
pub struct Report{pub count:usize,pub bytes:u64,pub warnings:Vec<String>}
pub fn safe_name(raw:&str)->String{
    let mut text=String::new();
    for c in raw.trim().chars(){
        if text.len()+c.len_utf8()>96{break;}
        text.push(if c.is_control()||r#"<>:"/\|?*"#.contains(c){'_'}else{c});
    }
    let text=text.trim_matches([' ','.']);
    let device=text.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    if text.is_empty(){return "作品".into();}
    if matches!(device.as_str(),"CON"|"PRN"|"AUX"|"NUL"|"CONIN$"|"CONOUT$")||
        device.strip_prefix("COM").or_else(||device.strip_prefix("LPT"))
            .is_some_and(|s|s.len()==1&&s.starts_with(|c:char|c.is_ascii_digit())){format!("_{text}")}
    else{text.into()}
}
fn checked(size:Coord)->Result<Coord>{
    if size.contains(&0)||size[0].max(size[1])>mousedraw_canvas::MAX_SIDE{return Err("输出尺寸超过限制".into());}
    Ok(size)
}
fn scale(s:Coord,n:f64)->Result<Coord>{
    if !n.is_finite()||n<=0.||n>1000.{return Err("缩放比例无效".into());}
    checked(s.map(|v|((f64::from(v)*n).round() as u32).max(1)))
}
pub struct Plan{
    batch:Batch,
    count:usize,
    total:usize,
}
pub struct Item{
    pub doc:Document,
    pub settings:Settings,
    pub size:Coord,
    pub name:String,
    pub variant:String,
}
impl Plan{
    pub fn new(doc:&Document,batch:Batch)->Result<Self>{
        doc.validate()?;
        if batch.formats.is_empty()||batch.sizes.is_empty(){return Err("请至少选择一个尺寸和一种格式".into());}
        if batch.formats.len()>8||batch.sizes.len()>64||batch.prefix.trim().is_empty(){
            return Err("请检查导出前缀、尺寸和格式".into());
        }
        if !batch.suffixes.is_empty(){
            let mut names=BTreeSet::new();
            if batch.suffixes.len()!=batch.sizes.len()||
                batch.suffixes.iter().any(|s|s.trim().len()>32||!names.insert(s.trim().to_lowercase())
                    ||s.chars().any(|c|c.is_control()||r#"<>:"/\|?*"#.contains(c))){
                return Err("倍率后缀含非法字符或有重复".into());
            }
        }
        let mut count=1usize;
        if !batch.regions.is_empty(){
            if batch.mode!=Mode::Current||batch.formats.iter().any(|f|f.layered())||batch.regions.len()>20000
                ||batch.regions.iter().any(|(name,[_,_,w,h])|name.len()>1024||!(1..=65536).contains(w)||!(1..=65536).contains(h)){
                return Err("请检查导出区域尺寸并选择平面格式".into());
            }
            count=batch.regions.len();
        }
        match batch.mode{
            Mode::Current=>{},
            Mode::Compositions=>{
                count=batch.compositions.len();
                if batch.compositions.iter().any(|c|c.visible.iter().any(|(id,_)|doc.layer(*id).is_none())){return Err(MISSING.into());}
            }
            Mode::Layers=>{
                count=batch.layers.len();
                if batch.layers.iter().any(|&id|doc.layer(id).is_none()){return Err(MISSING.into());}
            }
            Mode::Variations=>{
                if batch.axes.is_empty(){return Err("请选择一个差分图层组".into());}
                let mut parents=BTreeSet::new();
                for axis in &batch.axes{
                    if !parents.insert(axis.parent)||axis.selected.is_empty(){return Err("请为每个差分组选取至少一个选项".into());}
                    if let Some(id)=axis.parent&&doc.layer(id).is_none_or(|l|!l.group){return Err(MISSING.into());}
                    let mut members=BTreeSet::new();
                    if axis.selected.iter().any(|&id|!members.insert(id)||doc.layer(id).is_none_or(|l|l.parent!=axis.parent)){
                        return Err("差分选项重复或已移出对应组".into());
                    }
                    count=count.checked_mul(axis.selected.len()+usize::from(axis.optional)).ok_or(LIMIT)?;
                }
                for a in &batch.axes{
                    for b in &batch.axes{
                        if a.parent==b.parent{continue;}
                        let Some(id)=b.parent else{continue;};
                        let child=doc.layer(id).into_iter().chain(doc.ancestors(id)).find(|l|l.parent==a.parent);
                        if child.is_some_and(|l|!a.preserve_others||a.selected.contains(&l.id)){
                            return Err("差分组互相包含，请改用并列分组".into());
                        }
                    }
                }
            }
        }
        if count==0{return Err("请选择需要导出的图层或复合".into());}
        let total=count.checked_mul(batch.formats.len()*batch.sizes.len()).ok_or(LIMIT)?;
        if total>20000{return Err("超过两万张，请减少尺寸或分批处理".into());}
        Ok(Self{batch,count,total})
    }
    pub fn count(&self)->usize{self.count}
    pub fn total(&self)->usize{self.total}
    /// Decode one mixed-radix index. The full Cartesian product is never
    /// allocated or applied to the user's live layer tree.
    pub fn item(&self,doc:&Document,index:usize,ctx:&Context)->Result<Item>{
        if index>=self.total{return Err("输出索引无效".into());}
        let b=&self.batch;
        let fi=index%b.formats.len();
        let si=index/b.formats.len()%b.sizes.len();
        let vi=index/b.formats.len()/b.sizes.len();
        let mut s=b.settings.clone();
        s.format=b.formats[fi];
        let mut d=doc.clone();
        let mut variant=String::from("成图");
        if let Some((name,area))=b.regions.get(vi){
            variant=name.clone();
            s.area=Some(*area);
        }
        match b.mode{
            Mode::Current=>{},
            Mode::Layers=>{
                let id=b.layers[vi];
                variant=d.layer(id).ok_or(MISSING)?.name.clone();
                s.source=Source::Layer(id);
                s.paper=false;
            }
            Mode::Compositions=>{
                let comp=&b.compositions[vi];
                variant=comp.title.clone();
                for &(id,show) in &comp.visible{d.layer_mut(id).ok_or(MISSING)?.visible=show;}
            }
            Mode::Variations=>{
                let mut n=vi;
                let mut names=vec![];
                for a in b.axes.iter().rev(){
                    let count=a.selected.len()+usize::from(a.optional);
                    let id=a.selected.get(n%count).copied();
                    n/=count;
                    names.push(if let Some(id)=id{doc.layer(id).ok_or(MISSING)?.name.clone()}
                        else{format!("无{}",a.parent.and_then(|id|doc.layer(id)).map_or("差分",|l|l.name.as_str()))});
                    if let Some(id)=a.parent{
                        for l in doc.layer(id).into_iter().chain(doc.ancestors(id)){d.layer_mut(l.id).ok_or(MISSING)?.visible=true;}
                    }
                    for l in &mut d.layers{
                        if l.parent==a.parent&&(!a.preserve_others||a.selected.contains(&l.id)){l.visible=Some(l.id)==id;}
                    }
                }
                names.reverse();
                variant=names.join(" · ");
            }
        }
        for &id in &b.exclude{d.layer_mut(id).ok_or(MISSING)?.visible=false;}
        let natural=dimensions(&d,&Settings{image:None,canvas:None,..s.clone()},ctx)?;
        if !s.format.layered(){
            let base=s.image.unwrap_or(natural);
            match b.sizes[si]{
                Size::Percent(p)=>{
                    if p!=100.{
                        s.image=Some(scale(base,p/100.)?);
                        s.canvas=Some(scale(s.canvas.unwrap_or(base),p/100.)?);
                    }
                }
                Size::Pixels(size)=>{
                    let [w,h]=checked(size)?;
                    let x=f64::from(w)/f64::from(base[0]);
                    let y=f64::from(h)/f64::from(base[1]);
                    s.image=Some(match b.fit{
                        Fit::Stretch=>size,
                        Fit::Contain=>scale(base,x.min(y))?,
                        Fit::Cover=>scale(base,x.max(y))?,
                    });
                    s.canvas=Some(size);
                }
            }
        }
        let size=checked(s.canvas.or(s.image).unwrap_or(natural))?;
        let stem=safe_name(&b.prefix);
        let ext=s.format.extension();
        let title=safe_name(&variant);
        let mut base=if !b.suffixes.is_empty(){
            let name=if self.count>1{format!("{stem}_{title}")}else{stem};
            format!("{}{}",name,b.suffixes[si].trim())
        }else if self.total==1{stem}
        else{format!("{stem}_{:03}_{title}_{}x{}",vi+1,size[0],size[1])};
        while base.len()>224{base.pop();}
        Ok(Item{doc:d,settings:s,name:format!("{base}.{ext}"),variant,size})
    }
}

fn parent(path:&Path)->Result<&Path>{
    let p=path.parent().filter(|p|p.is_absolute()).ok_or("请指定完整的输出路径")?;
    let meta=fs::symlink_metadata(p).map_err(err)?;
    if !meta.is_dir()||meta.file_type().is_symlink(){return Err("输出目录不是普通文件夹".into());}
    Ok(p)
}
fn staged(path:&Path)->Result<NamedTempFile>{
    if path.try_exists().map_err(err)?{return Err("已有同名文件，请选择新的保存名称".into());}
    NamedTempFile::new_in(parent(path)?).map_err(err)
}
fn commit(tmp:NamedTempFile,path:&Path,ctx:&Context)->Result<u64>{
    let len=tmp.as_file().metadata().map_err(err)?.len();
    tmp.as_file().sync_all().map_err(err)?;
    ctx.checkpoint()?;
    tmp.persist_noclobber(path).map_err(|e|err(e.error))?;
    Ok(len)
}
pub fn write_file(path:&Path,doc:&Document,s:&Settings,budget:usize,ctx:&Context)->Result<Report>{
    ctx.checkpoint()?;
    let mut tmp=staged(path)?;
    let mut out=BufWriter::new(tmp.as_file_mut());
    let warnings=write(&mut out,doc,s,budget,ctx)?;
    out.flush().map_err(err)?;
    drop(out);
    Ok(Report{count:1,bytes:commit(tmp,path,ctx)?,warnings})
}
fn unique(name:&str,names:&mut BTreeSet<String>)->String{
    if names.insert(name.to_lowercase()){return name.to_owned();}
    let (stem,ext)=name.rsplit_once('.').unwrap_or((name,"png"));
    for i in 2..{
        let out=format!("{stem}_{i}.{ext}");
        if names.insert(out.to_lowercase()){return out;}
    }
    unreachable!()
}
/// Directory delivery keeps already completed files on cancellation. A ZIP
/// is committed only after every item and its manifest have been flushed.
pub fn deliver(
    destination:&Destination,doc:&Document,plan:&Plan,budget:usize,ctx:&Context,
    mut progress:impl FnMut(usize,usize,&str)
)->Result<Report>{
    ctx.checkpoint()?;
    let total=plan.total();
    if let Destination::File(path)=destination{
        if total!=1{return Err("多项输出请选择 ZIP 或工程目录".into());}
        let item=plan.item(doc,0,ctx)?;
        progress(0,1,&item.name);
        let result=write_file(path,&item.doc,&item.settings,budget,ctx)?;
        progress(1,1,&item.name);
        return Ok(result);
    }
    let mut result=Report::default();
    let mut names=BTreeSet::new();
    let mut manifest=Vec::new();
    let path=destination.path();
    let mut zip=match destination{
        Destination::Archive(path,limit)=>Some((ZipWriter::new(staged(path)?),*limit)),
        Destination::Directory(path)=>{
            parent(path)?;
            fs::create_dir(path).map_err(err)?;
            None
        }
        Destination::File(_)=>unreachable!(),
    };
    let entry=SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let reserve=plan.total().saturating_mul(1536).min(32<<20);
    let cap=budget.checked_sub(reserve).ok_or(LIMIT)?;
    for index in 0..total{
        ctx.checkpoint()?;
        let item=plan.item(doc,index,ctx)?;
        let name=unique(&item.name,&mut names);
        progress(index,total,&name);
        let current=if let Some((archive,limit))=&mut zip{
            let mut temp=tempfile::tempfile_in(parent(path)?).map_err(err)?;
            let warnings=write(&mut temp,&item.doc,&item.settings,cap,ctx)?;
            let bytes=temp.metadata().map_err(err)?.len();
            if result.bytes.saturating_add(bytes)>*limit{return Err("压缩包超出上限，请改用工程目录输出".into());}
            temp.rewind().map_err(err)?;
            archive.start_file(&name,entry).map_err(err)?;
            let mut buffer=[0u8;65536];
            loop{
                ctx.checkpoint()?;
                let n=temp.read(&mut buffer).map_err(err)?;
                if n==0{break;}
                archive.write_all(&buffer[..n]).map_err(err)?;
            }
            if item.variant.len()>16384{return Err("差分名称过长".into());}
            manifest.push(serde_json::json!({"name":name,"variant":item.variant,"width":item.size[0],"height":item.size[1],
                "format":item.settings.format.extension(),"depth":item.settings.bits(&item.doc)}));
            Report{count:1,bytes,warnings}
        }else{
            write_file(&path.join(&name),&item.doc,&item.settings,cap,ctx)?
        };
        result.count+=1;result.bytes=result.bytes.saturating_add(current.bytes);
        for warning in current.warnings{
            if !result.warnings.contains(&warning){result.warnings.push(warning);}
        }
        progress(index+1,total,&name);
    }
    if let Some((mut archive,limit))=zip{
        ctx.checkpoint()?;
        archive.start_file("manifest.json",entry).map_err(err)?;
        serde_json::to_writer(&mut archive,&serde_json::json!({"files":manifest})).map_err(err)?;
        let tmp=archive.finish().map_err(err)?;
        if tmp.as_file().metadata().map_err(err)?.len()>limit{return Err("压缩包超出上限，请改用工程目录输出".into());}
        result.bytes=commit(tmp,path,ctx)?;
    }
    Ok(result)
}
