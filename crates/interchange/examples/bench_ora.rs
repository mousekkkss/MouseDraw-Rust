//! Synthetic, opt-in large-image acceptance. No source file, project
//! directory or original image is read. Header tampering affects only the
//! temporary archive created and owned by this process.
use mousedraw_canvas::{Color,Depth,Document};
use mousedraw_interchange::{open,write_ora};
use mousedraw_workset::Context;
use serde_json::json;
use std::{
    fs::{self,File,OpenOptions},
    io::{BufWriter,Read,Seek,SeekFrom,Write},
    path::PathBuf,
    time::{Instant,SystemTime,UNIX_EPOCH},
};

const W:u32=8192;
const H:u32=4352;
const MIB:u64=1<<20;
const READ_BUDGET:usize=352<<20;
const SMALL:usize=4<<20;
const WRITE_BUDGET:usize=64<<20;
const ENTRY:&[u8]=b"data/1.png";
type Result<T>=std::result::Result<T,Box<dyn std::error::Error>>;

struct Archive(PathBuf);
impl Archive{
    fn create()->Result<(Self,File)>{
        let id=SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let name=format!("mousedraw-ora-{}-{id:x}.ora",std::process::id());
        let path=std::env::temp_dir().join(name);
        let file=OpenOptions::new().create_new(true).read(true).write(true).open(&path)?;
        Ok((Self(path),file))
    }
}
impl Drop for Archive{
    fn drop(&mut self){let _=fs::remove_file(&self.0);}
}

// Coordinate-dependent test colours. Include both fully transparent
// samples with nonzero RGB and arbitrary low bits in every channel.
fn sample(x:u32,y:u32)->Color{
    let i=u64::from(y)*u64::from(W)+u64::from(x);
    let mut state=i.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    state=(state^(state>>30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    state=(state^(state>>27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    state^=state>>31;
    [state as u16,(state>>16)as u16,(state>>32)as u16,
        if i.is_multiple_of(257){0}else{(state>>48)as u16}]
}
fn drawing()->Result<Document>{
    let mut d=Document::new(W,H,Depth::Sixteen)?;
    d.paper=None;
    d.dpi=360.;
    let pixels=&mut d.active_mut().pixels;
    for y in 0..H{
        let mut x=0;
        while x<W{
            let row=pixels.row_mut(x,y,W);
            for (n,p) in row.iter_mut().enumerate(){*p=sample(x+n as u32,y);}
            x+=row.len()as u32;
        }
    }
    Ok(d)
}
fn verify(d:&Document)->Result<u64>{
    if d.dimensions()!=[W,H]||d.depth!=Depth::Sixteen||d.layers.len()!=1||d.dpi!=360.{
        return Err("Incorrect ORA document geometry, depth or density".into());
    }
    let mut hidden=0;
    let pixels=&d.active_layer().pixels;
    for y in 0..H{
        let mut x=0;
        while x<W{
            let row=pixels.row(x,y,W);
            for (n,&p) in row.iter().enumerate(){
                if p!=sample(x+n as u32,y){
                    return Err(format!("Non-identical 16-bit sample at {}, {y}",x+n as u32).into());
                }
                if p[3]==0&&p[..3]!=[0,0,0]{hidden+=1;}
            }
            x+=row.len()as u32;
        }
    }
    if hidden==0{return Err("Missing transparent test colours".into());}
    Ok(hidden)
}
fn damage_checksum(file:&mut File)->Result<()>{
    // The producer emits just five short-name entries. Restrict the edit
    // to the directory, never search for signatures in compressed pixels.
    let len=file.metadata()?.len();
    let mut trailer=[0;22];
    file.seek(SeekFrom::End(-22))?;
    file.read_exact(&mut trailer)?;
    if !trailer.starts_with(b"PK\x05\x06"){return Err("Expected a ZIP end marker".into());}
    let start=u64::from(u32::from_le_bytes(trailer[16..20].try_into()?));
    let n=(len-22).checked_sub(start).ok_or("Invalid central directory")?;
    if n>65536{return Err("Unexpected directory size".into());}
    let mut bytes=vec![0;n as usize];
    file.seek(SeekFrom::Start(start))?;
    file.read_exact(&mut bytes)?;
    let mut pos=0;
    while let Some(header)=bytes.get(pos..pos+46){
        if !header.starts_with(b"PK\x01\x02"){break;}
        let word=|at:usize|usize::from(u16::from_le_bytes([header[at],header[at+1]]));
        let name_len=word(28);
        if bytes.get(pos+46..pos+46+name_len)==Some(ENTRY){
            file.seek(SeekFrom::Start(start+pos as u64+16))?;
            file.write_all(&[header[16]^1])?;
            file.sync_all()?;
            return Ok(());
        }
        pos+=46+name_len+word(30)+word(32);
    }
    Err("Expected layer was absent".into())
}

#[cfg(target_os="linux")]
fn peak()->Option<u64>{
    // One process counter only. No host, path or user identifiers.
    let text=fs::read_to_string("/proc/self/status").ok()?;
    let n=text.lines().find_map(|line|line.strip_prefix("VmHWM:"))?;
    n.split_whitespace().next()?.parse::<u64>().ok()?.checked_mul(1024)
}
#[cfg(not(target_os="linux"))]
fn peak()->Option<u64>{None}

fn main()->Result<()>{
    let ctx=Context::standalone();
    let all=Instant::now();
    let doc=drawing()?;
    let build_ms=all.elapsed().as_millis();
    let (archive,mut file)=Archive::create()?;
    let start=Instant::now();
    {
        let mut out=BufWriter::with_capacity(256<<10,&mut file);
        let warnings=write_ora(&mut out,&doc,WRITE_BUDGET,&ctx)?;
        if !warnings.is_empty(){return Err(format!("Unexpected writer warnings: {warnings:?}").into());}
        out.flush()?;
    }
    file.sync_all()?;
    let write_ms=start.elapsed().as_millis();
    drop(doc);
    let bytes=file.metadata()?.len();
    if bytes>640*MIB{return Err("Synthetic archive exceeded the disk limit".into());}
    let layer_bytes={
        let mut z=zip::ZipArchive::new(&mut file)?;
        let layer=z.by_name(std::str::from_utf8(ENTRY)?)?;
        layer.size()
    };
    if layer_bytes<=256*MIB{return Err("Fixture did not exercise the former PNG size limit".into());}
    let low=open(&archive.0,SMALL,&ctx).err().ok_or("Insufficient budget was not enforced")?;
    if !low.contains("内存"){return Err(format!("Unexpected low budget failure: {low}").into());}
    let start=Instant::now();
    let out=open(&archive.0,READ_BUDGET,&ctx)?;
    let read_ms=start.elapsed().as_millis();
    if !out.warnings.is_empty()||!out.doc.assets.is_empty(){return Err("Unexpected source fallback".into());}
    let start=Instant::now();
    let hidden=verify(&out.doc)?;
    let verify_ms=start.elapsed().as_millis();
    drop(out);
    if file.metadata()?.len()!=bytes{return Err("Source length changed during import".into());}
    damage_checksum(&mut file)?;
    let start=Instant::now();
    if open(&archive.0,READ_BUDGET,&ctx).is_ok(){return Err("A modified ZIP checksum was accepted".into());}
    let rejected_ms=start.elapsed().as_millis();
    drop(file);
    drop(archive);
    let rss=peak();
    let report=json!({
        "schema":1,"format":"OpenRaster","synthetic":true,"sparse":false,
        "width":W,"height":H,"channel_bits":16,"pixel_count":u64::from(W)*u64::from(H),
        "verified_channels":u64::from(W)*u64::from(H)*4,"transparent_rgb":hidden,
        "file_bytes":bytes,"layer_png_bytes":layer_bytes,"peak_rss_bytes":rss,
        "read_budget_bytes":READ_BUDGET,"write_scratch_bytes":WRITE_BUDGET,
        "refused_budget_bytes":SMALL,"crc_rejected":true,"full_equality":true,
        "build_ms":build_ms,"write_ms":write_ms,"read_ms":read_ms,
        "verify_ms":verify_ms,"crc_rejection_ms":rejected_ms,"total_ms":all.elapsed().as_millis()
    });
    let data=serde_json::to_vec_pretty(&report)?;
    OpenOptions::new().create_new(true).write(true).open("ora-report.json")?.write_all(&data)?;
    println!("{report}");
    if rss.is_some_and(|n|n>640*MIB){return Err("Synthetic import exceeded the RSS guard".into());}
    Ok(())
}
