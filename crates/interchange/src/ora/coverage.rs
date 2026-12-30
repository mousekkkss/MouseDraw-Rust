//! A layer's visible PNG can already have its mask applied. The raw source
//! may therefore be restored only with the matching controls. This is a
//! consistency check for edits by other programs, not a trust credential.
use super::*;

pub(super) const TAG:&str="coverage-hash";
const HIDDEN:&str="图层组的蒙版或扩展不完整，已暂时隐藏该组并保留子图层。请检查蒙版后再显示";
const HIDDEN_LAYER:&str="无法核实该图层的蒙版，已暂时隐藏并保留像素。请检查遮挡范围后再显示";

struct Mask{
    hash:String,default:u16,density:u16,disabled:bool,unlinked:bool,feather:f64,
}

#[derive(Default)]
pub(super) struct Binding{
    pub vector:String,
    mask:Option<Mask>,
}
impl Binding{
    pub fn raster(&mut self,text:&mut String,path:&str,layer:&Layer,hash:String,base:u16,merged:bool){
        let m=Mask{
            hash,default:base,density:if merged{65535}else{layer.mask_density},
            disabled:!merged&&!layer.mask_enabled,unlinked:!layer.mask_linked,
            feather:if merged{0.}else{layer.mask_feather().max(0.)},
        };
        text.push_str(&format!(r#" md:mask="{path}" md:mask-hash="{}" md:mask-codec="xor16" md:mask-default="{}" md:mask-density="{}" md:mask-disabled="{}" md:mask-unlinked="{}""#,
            m.hash,m.default,m.density,u8::from(m.disabled),u8::from(m.unlinked)));
        if m.feather>0.{text.push_str(&format!(r#" md:mask-feather="{}""#,m.feather));}
        self.mask=Some(m);
    }

    pub fn hash(&self)->&str{self.mask.as_ref().map_or("",|m|m.hash.as_str())}
    pub fn present(&self)->bool{self.mask.is_some()||!self.vector.is_empty()}
    fn digest(&self,size:[u32;2],group:bool,visible:&str,source:&str)->String{
        let mut h=Sha256::new();
        h.update(b"MouseDraw-ORA-Coverage-1");
        for n in size{h.update(n.to_le_bytes());}
        h.update([u8::from(group),u8::from(self.mask.is_some())]);
        for token in [self.hash(),self.vector.as_str(),visible,source]{
            h.update((token.len()as u32).to_le_bytes());
            h.update(token.as_bytes());
        }
        if let Some(m)=&self.mask{
            h.update(m.default.to_le_bytes());
            h.update(m.density.to_le_bytes());
            h.update([u8::from(m.disabled),u8::from(m.unlinked)]);
            h.update(m.feather.to_bits().to_le_bytes());
        }
        format!("{:x}",h.finalize())
    }

    pub fn write(&self,text:&mut String,size:[u32;2],group:bool,visible:&str,source:&str){
        if self.present(){
            text.push_str(&format!(r#" md:{TAG}="{}""#,self.digest(size,group,visible,source)));
        }
    }
}

pub(super) fn verify(n:Node<'_,'_>,size:[u32;2],group:bool)->Result<()>{
    let attr=|k:&str|n.attribute((NS,k));
    if attr("mask-codec").is_some_and(|c|c!="xor16"){return Err(BAD_EXT.into());}
    let Some(expected)=attr(TAG)else{
        // Earlier documents had separate hashes but no combined binding.
        // Require them before taking unmasked colour from a second PNG.
        if attr("source").is_some()&&
            (attr("mask").is_some()&&attr("mask-hash").is_none()
            ||attr("vector").is_some()&&attr("vector-hash").is_none()){
            return Err(BAD_EXT.into());
        }
        return Ok(());
    };
    let checksum=|key:&str|attr(key).filter(|s|s.len()==64&&s.bytes().all(|v|v.is_ascii_hexdigit())).ok_or(BAD_EXT);
    let bit=|key:&str|match attr(key){Some("1")=>Ok(true),Some("0")=>Ok(false),_=>Err(BAD_EXT)};
    let mut b=Binding::default();
    if attr("mask").is_some(){
        if attr("mask-codec")!=Some("xor16"){return Err(BAD_EXT.into());}
        b.mask=Some(Mask{
            hash:checksum("mask-hash")?.to_owned(),
            default:number(Some(attr("mask-default").ok_or(BAD_EXT)?),0)?,
            density:number(Some(attr("mask-density").ok_or(BAD_EXT)?),0)?,
            disabled:bit("mask-disabled")?,unlinked:bit("mask-unlinked")?,
            feather:number(attr("mask-feather"),0.)?,
        });
    }
    if attr("vector").is_some(){b.vector=checksum("vector-hash")?.to_owned();}
    let visible=if group{""}else{checksum("visible-hash")?};
    let source=if attr("source").is_some(){checksum("source-hash")?}else{visible};
    if !b.present()||b.digest(size,group,visible,source)!=expected{return Err(BAD_EXT.into());}
    Ok(())
}

/// A group has no standard baked PNG to display if a mask fails. Keeping
/// the child layers intact while hiding the group is reversible and avoids
/// exposing the pixels that the failed group mask may have concealed.
pub(super) fn protect(n:Node<'_,'_>,l:&mut Layer,warnings:&mut Vec<String>){
    let possible=[TAG,"mask","mask-hash","outer-mask","outer-mask-hash","vector","vector-hash"]
        .iter().any(|&k|n.attribute((NS,k)).is_some());
    if !possible{return;}
    if !l.group&&(n.attribute((NS,"source")).is_some()||n.attribute((NS,"visible-hash")).is_some()
        ||flag(n,"baked-style")){return;}
    l.visible=false;
    let text=if l.group{HIDDEN}else{HIDDEN_LAYER};
    if !warnings.iter().any(|s|s==text){warnings.push(text.into());}
}
