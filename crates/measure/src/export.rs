use super::*;
use std::io::{BufWriter,Write};
use std::path::Path;
use zip::{CompressionMethod,ZipWriter,write::SimpleFileOptions};

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub enum Format{#[default] Csv,Text,Zip}
impl Format{
    pub fn suffix(self)->&'static str{match self{Self::Csv=>"csv",Self::Text=>"txt",Self::Zip=>"zip"}}
}
fn io(e:impl std::fmt::Display)->String{format!("导出测量记录失败，{e}")}
fn cell(text:&str,tab:bool,numeric:bool)->String{
    let mut out=String::new();
    let start=text.trim_start_matches(|ch:char|ch.is_whitespace()||ch.is_control()||ch=='\u{feff}');
    let protect=!numeric&&start.starts_with(['=','+','-','@']);
    let quote=!tab&&text.contains(['\r','\n','"',',']);
    if quote{out.push('"');}
    if protect{out.push('\'');}
    for ch in text.chars(){
        match ch{
            '"' if !tab=>out.push_str("\"\""),
            '\r'|'\n'|'\t' if tab=>out.push(' '),
            ch=>out.push(ch)
        }
    }
    if quote{out.push('"');}
    out
}
fn line(out:&mut impl Write,text:&str,tab:bool)->Result<()>{
    if tab{
        let bytes=text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
        out.write_all(&bytes).and_then(|_|out.write_all(b"\r\0\n\0")).map_err(io)
    }else{
        out.write_all(text.as_bytes()).and_then(|_|out.write_all(b"\r\n")).map_err(io)
    }
}
fn table(out:&mut impl Write,rows:&[Record],fields:&[Column],tab:bool,ctx:&Context)->Result<()>{
    let delimiter=if tab{"\t"}else{","};
    out.write_all(if tab{&[255,254]}else{&[239,187,191]}).map_err(io)?;
    let header=fields.iter().map(|c|c.title()).collect::<Vec<_>>().join(delimiter);
    line(out,&header,tab)?;
    for (i,r) in rows.iter().enumerate(){
        if i.is_multiple_of(32){ctx.checkpoint()?;}
        let text=fields.iter().map(|&c|cell(&r.cell(c,false),tab,r.numeric(c).is_some())).collect::<Vec<_>>().join(delimiter);
        line(out,&text,tab)?;
    }
    Ok(())
}
impl Record{
    pub fn channels(&self)->Option<[[u64;256];5]>{
        let h=self.histogram.as_ref()?;
        let mut matrix=[[0;256];5];
        for (i,channel) in h.iter().enumerate(){
            for pair in channel.0.chunks_exact(2){
                if pair[0]<256{matrix[i][pair[0]as usize]=pair[1];}
            }
        }
        Some(matrix)
    }
}
fn save(out:&mut (impl Write+std::io::Seek),rows:&[Record],fields:&[Column],format:Format,ctx:&Context)->Result<()>{
    if format!=Format::Zip{return table(out,rows,fields,format==Format::Text,ctx);}
    let mut writer=ZipWriter::new(out);
    let settings=SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    writer.start_file("measurements.csv",settings).map_err(io)?;
    table(&mut writer,rows,fields,false,ctx)?;
    if fields.contains(&Column::Histogram){
        let mut names=BTreeSet::new();
        for entry in rows{
            ctx.checkpoint()?;
            let Some(h)=entry.channels()else{continue;};
            let name=entry.histogram_name();
            if !names.insert(name.clone()){return Err("相同测量编号的直方图重复，请分别导出".into());}
            writer.start_file(name,settings).map_err(io)?;
            writer.write_all("\u{feff}色阶,R,G,B,Alpha,灰度\r\n".as_bytes()).map_err(io)?;
            for i in 0..256{
                write!(&mut writer,"{i},{},{},{},{},{}\r\n",h[0][i],h[1][i],h[2][i],h[3][i],h[4][i]).map_err(io)?;
            }
        }
    }
    writer.finish().map_err(io)?;Ok(())
}
pub fn write(path:&Path,rows:&[Record],fields:&[Column],format:Format,ctx:&Context)->Result<()>{
    if rows.is_empty()||fields.is_empty(){return Err("请至少选择一行记录和一个字段".into());}
    if rows.len()>MAX_ROWS||fields.len()>Column::ALL.len()||!rows.iter().all(Record::valid){return Err(BAD.into());}
    ctx.checkpoint()?;
    let file=std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(io)?;
    let result=(||{
        let mut out=BufWriter::new(file);
        save(&mut out,rows,fields,format,ctx)?;
        out.flush().map_err(io)?;ctx.checkpoint()?;
        out.get_ref().sync_all().map_err(io)
    })();
    if result.is_err(){let _=std::fs::remove_file(path);}
    result
}
#[cfg(test)]
mod tests{
    use super::*;
    use std::io::{Cursor,Read};
    #[test]
    fn spreadsheet_text_fields_cannot_become_formulas(){
        assert_eq!(cell("\t\u{feff}=1+2",true,false),"'\u{20}\u{feff}=1+2");
        assert_eq!(cell("  -0.5",false,true),"  -0.5");
        assert_eq!(cell("@x,\"z\"",false,false),"\"'@x,\"\"z\"\"\"");
    }
    #[test]
    fn archive_has_one_utf8_table_and_strict_numeric_histogram_name(){
        let mut b=Book{line:Some(Line{a:Point::ZERO,b:Point::new(12.,8.),c:None}),..Default::default()};
        b.record(Source::Ruler,"sample",None).unwrap();
        Arc::make_mut(&mut b.log)[0].histogram=Some(Arc::new(Default::default()));
        let mut raw=Cursor::new(vec![]);
        save(&mut raw,&b.log,&[Column::Source,Column::Histogram],Format::Zip,&Context::standalone()).unwrap();
        let mut zip=zip::ZipArchive::new(raw).unwrap();
        assert_eq!(zip.len(),2);
        let mut data=String::new();
        zip.by_name("histogram-1-0.csv").unwrap().read_to_string(&mut data).unwrap();
        assert_eq!(data.lines().count(),257);
        assert!(data.starts_with('\u{feff}'));
    }
}
