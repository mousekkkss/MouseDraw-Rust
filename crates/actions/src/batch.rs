use super::{Colors,LocalImages,MAX_INPUTS,Recipe,Result,clean,engine::run_with_images};
use mousedraw_canvas::{Document,tiles::BYTES};
use mousedraw_output::{self as output,Format};
use mousedraw_workset::Context;
use serde::Serialize;
use std::{collections::HashSet,fs::File,io::{Read,Write},path::{Path,PathBuf}};
use zip::{CompressionMethod,ZipWriter,write::SimpleFileOptions};

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Target{Image(Format),Mds}
impl Target{
    pub fn extension(self)->&'static str{match self{Self::Mds=>"mds",Self::Image(f)=>f.extension()}}
    pub fn label(self)->&'static str{match self{Self::Mds=>"MDS · 原生工程",Self::Image(f)=>f.label()}}
}
#[derive(Clone)]
pub struct BatchOptions{
    pub target:Target,
    pub quality:u8,
    pub prefix:String,
    pub suffix:String,
    pub counter:bool,
    pub start:u32,
    pub skip_errors:bool,
    pub paper:bool,
    pub limit:u64,
}
impl Default for BatchOptions{
    fn default()->Self{
        Self{target:Target::Image(Format::Png),quality:95,prefix:String::new(),suffix:"-处理".into(),
            counter:false,start:1,skip_errors:true,paper:true,limit:if cfg!(target_os="android"){2<<30}else{8<<30}}
    }
}
impl BatchOptions{
    pub fn name(&self,source:&str,index:usize)->String{
        let stem=Path::new(source).file_stem().and_then(|s|s.to_str()).unwrap_or("作品");
        let stem=clean(stem,"作品",80);
        let number=if self.counter{format!("-{:04}",self.start.saturating_add(index as u32))}else{String::new()};
        let base=output::safe_name(&format!("{}{}{}",clean(&self.prefix,"",32),stem,clean(&self.suffix,"",32)));
        format!("{base}{number}.{}",self.target.extension())
    }
}
#[derive(Clone)]
pub enum Item{
    File(PathBuf),
    Current(String,Box<Document>),
}
impl Item{
    pub fn name(&self)->String{
        let raw=match self{
            Self::File(path)=>path.file_name().and_then(|n|n.to_str()).unwrap_or("图像"),
            Self::Current(name,_)=>name.as_str(),
        };
        output::safe_name(&clean(raw,"图像",120))
    }
    fn open(&self,budget:usize,ctx:&Context)->Result<(Document,usize,usize)>{
        match self{
            Self::Current(_,d)=>Ok(((**d).clone(),0,budget)),
            Self::File(path)=>{
                if !path.symlink_metadata().is_ok_and(|m|m.is_file()){return Err("需要本机普通文件".into());}
                let imported=mousedraw_interchange::open(path,budget/2,ctx)?;
                let d=imported.doc;
                let stored=d.assets.values().fold(d.stored_tiles().saturating_mul(BYTES+96),|n,b|n.saturating_add(b.len()))
                    .saturating_add(d.selection.as_ref().map_or(0,|s|s.bytes()));
                let remaining=budget.checked_sub(stored).ok_or("输入图像已超过作业预算")?;
                Ok((d,imported.warnings.len(),remaining))
            }
        }
    }
}
pub struct Batch{
    pub inputs:Vec<Item>,pub recipe:Recipe,pub colors:Colors,pub options:BatchOptions,
}
pub struct Progress{pub done:usize,pub total:usize,pub current:String,pub succeeded:usize}
#[derive(Serialize)]
pub struct Record{
    pub input:String,
    pub output:Option<String>,
    pub warnings:usize,
    pub error:Option<String>,
}
#[derive(Serialize)]
pub struct BatchReport{
    pub action:String,
    pub succeeded:usize,
    pub records:Vec<Record>,
}
fn unique(name:String,seen:&mut HashSet<String>)->String{
    if seen.insert(name.to_lowercase()){return name;}
    let (stem,ext)=name.rsplit_once('.').unwrap_or((&name,"png"));
    for n in 2..{
        let alternate=format!("{stem}-{n}.{ext}");
        if seen.insert(alternate.to_lowercase()){return alternate;}
    }
    unreachable!()
}
const ARCHIVE:&str="无法写入批处理压缩包，请检查空间与权限";
const LIMIT:&str="批处理文件总量超过上限，请拆成更小的批次";
const WRITE:&str="无法写入临时结果";
fn encode(path:&Path,d:&Document,options:&BatchOptions,budget:usize,ctx:&Context)->Result<usize>{
    match options.target{
        Target::Mds=>{
            mousedraw_mds::save(path,d,None,1,ctx)?;
            Ok(0)
        }
        Target::Image(format)=>{
            let file=File::create_new(path).map_err(|_|WRITE)?;
            let settings=output::Settings{format,quality:options.quality.clamp(1,100),paper:options.paper,..Default::default()};
            let warnings=output::write(&file,d,&settings,budget,ctx)?;
            file.sync_data().map_err(|_|WRITE)?;
            Ok(warnings.len())
        }
    }
}

impl Batch{
    fn process(&self,item:&Item,out:&Path,budget:usize,ctx:&Context,images:&mut LocalImages)->Result<usize>{
        let (d,warnings,remaining)=item.open(budget,ctx)?;
        ctx.checkpoint()?;
        let d=run_with_images(d,self.recipe.clone(),self.colors,remaining,ctx,images)?;
        ctx.checkpoint()?;
        let stored=d.stored_tiles().saturating_mul(BYTES+96);
        let available=if matches!(item,Item::Current(..)){budget/2}else{budget.saturating_sub(stored).min(remaining)};
        Ok(warnings+encode(out,&d,&self.options,available,ctx)?)
    }
    /// Each decoded project and temporary output lives for one iteration.
    /// Failures while writing ZIP entries abort the whole archive, because a
    /// partially written entry cannot be silently dropped from a live stream.
    pub fn write(&self,path:&Path,budget:usize,ctx:&Context,progress:impl FnMut(Progress))->Result<BatchReport>{
        self.write_with_images(path,budget,ctx,LocalImages::default(),progress)
    }
    pub fn write_with_images(&self,path:&Path,budget:usize,ctx:&Context,mut images:LocalImages,
        mut progress:impl FnMut(Progress))->Result<BatchReport>{
        ctx.checkpoint()?;
        if !(1..=MAX_INPUTS).contains(&self.inputs.len()){return Err("请添加 1 至 500 个输入文件".into());}
        if path.try_exists().map_err(|_|ARCHIVE)?{return Err("目标文件已经存在，请另选名称".into());}
        if self.recipe.steps.iter().any(|s|s.enabled&&s.op["kind"]=="stop"&&s.op["resume"]==false){
            return Err("动作中含有不可继续的暂停步骤，请先关闭此步骤".into());
        }
        let folder=path.parent().ok_or(ARCHIVE)?;
        let temp=tempfile::NamedTempFile::new_in(folder).map_err(|_|ARCHIVE)?;
        let mut archive=ZipWriter::new(temp);
        let options=SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let mut names=HashSet::new();
        let mut remaining=self.options.limit.min(32<<30);
        let mut report=BatchReport{action:self.recipe.name.clone(),succeeded:0,records:Vec::new()};
        let mut buffer=vec![0;128<<10];
        for (index,item) in self.inputs.iter().enumerate(){
            ctx.checkpoint()?;
            let input=item.name();
            progress(Progress{done:index,total:self.inputs.len(),current:input.clone(),succeeded:report.succeeded});
            let dir=tempfile::tempdir_in(folder).map_err(|_|WRITE)?;
            let staged=dir.path().join(format!("result.{}",self.options.target.extension()));
            let mut record=Record{input:input.clone(),output:None,error:None,warnings:0};
            match self.process(item,&staged,budget,ctx,&mut images){
                Err(reason)=>{
                    ctx.checkpoint()?;
                    // Never put path-bearing OS errors into a portable report.
                    let error=if reason.contains(['\\','/']){"读写或处理失败".into()}else{clean(&reason,"处理失败",220)};
                    if !self.options.skip_errors{return Err(format!("「{input}」未完成，{error}"));}
                    record.error=Some(error);
                }
                Ok(warnings)=>{
                    let mut file=File::open(&staged).map_err(|_|WRITE)?;
                    let size=file.metadata().map_err(|_|WRITE)?.len();
                    remaining=remaining.checked_sub(size).ok_or(LIMIT)?;
                    let name=unique(self.options.name(&input,index),&mut names);
                    archive.start_file(&name,options.large_file(size>=u32::MAX as u64)).map_err(|_|ARCHIVE)?;
                    let mut copied=0;
                    loop{
                        ctx.checkpoint()?;
                        let n=file.read(&mut buffer).map_err(|_|WRITE)?;
                        if n==0{break;}
                        archive.write_all(&buffer[..n]).map_err(|_|ARCHIVE)?;
                        copied+=n as u64;
                    }
                    if copied!=size{return Err(WRITE.into());}
                    record.output=Some(name);
                    record.warnings=warnings;
                    report.succeeded+=1;
                }
            }
            report.records.push(record);
        }
        if report.succeeded==0{return Err(report.records[0].error.clone().unwrap_or_else(||"没有生成可用文件".into()));}
        ctx.checkpoint()?;
        archive.start_file("批处理记录.json",options).map_err(|_|ARCHIVE)?;
        serde_json::to_writer_pretty(&mut archive,&report).map_err(|_|ARCHIVE)?;
        let temp=archive.finish().map_err(|_|ARCHIVE)?;
        if temp.as_file().metadata().map_err(|_|ARCHIVE)?.len()>self.options.limit{return Err(LIMIT.into());}
        temp.as_file().sync_all().map_err(|_|ARCHIVE)?;
        ctx.checkpoint()?;
        temp.persist_noclobber(path).map_err(|_|"目标文件已存在或不可写，未覆盖任何文件")?;
        progress(Progress{done:self.inputs.len(),total:self.inputs.len(),current:String::new(),succeeded:report.succeeded});
        Ok(report)
    }
}
