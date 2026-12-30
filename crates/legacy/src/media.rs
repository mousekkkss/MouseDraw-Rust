//! Attachment formats for which a valid directory checksum alone is
//! insufficient for a compatibility copy to open in the legacy editor.
use crate::*;
use mousedraw_workset::Context;
use std::collections::HashMap;

const PROFILE:&str="旧版无法读取该 ICC 配置文件或色彩空间，请保留 MDS 2 原稿";
const REFERENCE:&str="旧版无法读取参考图或缩略图，缩略图最长边限 128 像素，请保留 MDS 2 原稿";

#[derive(Clone,Copy,PartialEq,Eq,Debug)]
pub(crate) enum Model {Rgb,Cmyk}

fn word(data:&[u8],pos:usize)->usize {
    u32::from_be_bytes(data[pos..pos+4].try_into().unwrap()) as usize
}

pub(crate) fn profile(data:&[u8])->Result<Model> {
    if !(132..=(8<<20)).contains(&data.len()) { return Err(PROFILE.into()); }
    let size=word(data,0);
    if size<132 || size>data.len() || data.len()-size>3
        || !matches!(data[8],2|4) || &data[36..40]!=b"acsp"
        || !matches!(&data[12..16],b"scnr"|b"mntr"|b"prtr"|b"spac")
        || !matches!(&data[20..24],b"XYZ "|b"Lab ")
    {return Err(PROFILE.into());}
    let n=word(data,128);
    if !(1..=1024).contains(&n) || 132+n*12>size {return Err(PROFILE.into());}
    let table_end=132+n*12;
    let (mut input,mut output)=(false,false);
    for pos in (132..table_end).step_by(12) {
        let start=word(data,pos+4);
        let len=word(data,pos+8);
        // Several curves may share one span. Validate each reference
        // against the payload, without adding up aliased byte lengths.
        if start<table_end || !start.is_multiple_of(4) || start>size || len<8 || len>size-start {
            return Err(PROFILE.into());
        }
        input|=matches!(&data[pos..pos+4],b"A2B0"|b"A2B1");
        output|=matches!(&data[pos..pos+4],b"B2A0"|b"B2A1");
    }
    match &data[16..20] {
        b"RGB "=>Ok(Model::Rgb),
        b"CMYK" if input&&output=>Ok(Model::Cmyk),
        _=>Err(PROFILE.into()),
    }
}

pub(crate) fn check(
    root:&Value, parts:&[(&[u8],Vec<usize>)], ctx:&Context,
)->Result<()> {
    let bytes=|i:usize| parts.get(i).map(|part|part.0).ok_or_else(||MISSING.to_owned());
    for (path,working) in [
        ("/extra/colorManagement/assigned",true),
        ("/extra/colorManagement/proof/target",false),
    ] {
        let Some(role)=root.pointer(path).filter(|v|!v.is_null()) else {continue};
        let model=match role["id"].as_str() {
            Some("icc")=>profile(bytes(count(&role["attachment"])?)?)?,
            Some("sRGB-v4"|"DisplayP3-v4"|"AdobeCompat-v4"|"Rec709-v4"|"Rec2020-v4"|"ColorMatchCompat-v4")=>Model::Rgb,
            Some("craft-coated-fogra39"|"photocraft-coated-cmyk")=>Model::Cmyk,
            _=>return Err(PROFILE.into()),
        };
        if working && model!=Model::Rgb {return Err(PROFILE.into());}
    }
    if let Some(board)=nonnull(root,"referenceBoard") {
        let photos=board["photos"].as_array().ok_or(REFERENCE)?;
        if photos.len()>64 {return Err(REFERENCE.into());}
        let mut cache=HashMap::<usize,[u32;2]>::new();
        for photo in photos {
            for field in ["data","thumb"] {
                let i=count(&photo[field])?;
                let size=match cache.entry(i) {
                    std::collections::hash_map::Entry::Occupied(p)=>*p.get(),
                    std::collections::hash_map::Entry::Vacant(p)=>{
                        let info=mousedraw_refine::image_info_with_context(bytes(i)?,ctx);
                        ctx.checkpoint()?;
                        *p.insert(info.map_err(|_|REFERENCE)?.size)
                    }
                };
                if field=="thumb" && size.into_iter().max().unwrap_or(0)>128 {
                    return Err(REFERENCE.into());
                }
            }
        }
    }
    Ok(())
}
