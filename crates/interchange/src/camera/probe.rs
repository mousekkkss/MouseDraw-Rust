use super::super::{Result,err};
use std::io::{Read,Seek,SeekFrom};

pub const EXTENSIONS:&[&str]=&[
    "dng","cr2","cr3","crw","nef","nrw","arw","sr2","srf","arq","raf","rw2","rwl",
    "orf","ori","pef","srw","mrw","iiq","mos","3fr","fff","kdc","dcr","dcs","erf","mef","x3f","ari",
];
pub fn extension(s:&str)->bool{EXTENSIONS.iter().any(|x|s.eq_ignore_ascii_case(x))}

// Some system pickers provide an opaque name. A camera make tag alone
// is common on regular TIFFs. Require explicit DNG, CFA, or LinearRaw tags.
// Never accept the thumbnail IFD of a known camera file as the document.
pub(super) fn has_sensor(r:&mut(impl Read+Seek),tag:[u8;8])->Result<bool>{
    if tag.starts_with(b"FUJIFILM")||tag.starts_with(b"IIU\0")||tag.starts_with(b"IIRO")
        ||tag.starts_with(b"MMOR")||tag.starts_with(b"FOVb")
        ||tag.starts_with(b"\0MRM"){return Ok(true);}
    if &tag[4..]==b"ftyp"{
        let mut codec=[0u8;4];
        r.seek(SeekFrom::Start(8)).map_err(err)?;
        let ok=r.read_exact(&mut codec).is_ok()&&matches!(&codec,b"crx "|b"cr3 ");
        r.rewind().map_err(err)?;
        return Ok(ok);
    }
    let little=tag.starts_with(b"II*\0");
    if !little&&!tag.starts_with(b"MM\0*"){return Ok(false);}
    let word=|b:[u8;2]|if little{u16::from_le_bytes(b)}else{u16::from_be_bytes(b)};
    let long=|b:[u8;4]|if little{u32::from_le_bytes(b)}else{u32::from_be_bytes(b)};
    let header=long(tag[4..8].try_into().unwrap());
    let mut prefix=[0u8;4];
    r.seek(SeekFrom::Start(8)).map_err(err)?;
    let cr2=r.read_exact(&mut prefix).is_ok()&&prefix==*b"CR\x02\0";
    let mut inspect=||->Result<bool>{
        if cr2{return Ok(true);}
        if header<8{return Ok(false);}
        r.seek(SeekFrom::Start(header.into())).map_err(err)?;
        let mut count=[0u8;2];
        if r.read_exact(&mut count).is_err(){return Ok(false);}
        let n=word(count) as usize;
        if n==0||n>4096{return Ok(false);}
        let mut directory=vec![0u8;n*12];
        if r.read_exact(&mut directory).is_err(){return Ok(false);}
        for entry in directory.chunks_exact(12){
            match word([entry[0],entry[1]]){
                50706=>return Ok(true),
                262 if word([entry[2],entry[3]])==3&&matches!(word([entry[8],entry[9]]),32803|34892)=>return Ok(true),
                _=>{}
            }
        }
        Ok(false)
    };
    let found=inspect();
    r.rewind().map_err(err)?;
    found
}
