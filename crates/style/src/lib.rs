//! Non-destructive RGBA16 layer appearance. This crate has no dependency
//! on a document, viewport or filesystem. Callers supply bounded row reads.
#![forbid(unsafe_code)]
use mousedraw_ink::blend::{Blend,blend_at,mul};
use mousedraw_ink::Color;
use mousedraw_tone::{MAX,luma,word};
use serde::{Deserialize,Serialize};
use serde_json::Value;
use std::{collections::{BTreeSet,BTreeMap},sync::Arc};
mod model;
mod curve;
mod pigment;
mod field;
mod render;
pub use model::*;
pub use curve::evaluate;
pub use pigment::{Swatch,pattern_tile};
pub use render::*;
#[cfg(test)]mod tests;
pub const MAX_EFFECTS:usize=26;
pub const MAX_BYTES:usize=24<<20;
pub const LIMIT:&str="样式参数或纹理超出支持范围";
const CLEAR:Color=[0;4];
fn unit(a:f64)->f64{a.clamp(0.,1.)}
fn alpha(v:f64)->u16{word(v*MAX)}
fn norm(v:u16)->f64{v as f64/MAX}
fn white(rgb:[u16;3])->Color{[rgb[0],rgb[1],rgb[2],65535]}
fn one()->f64{1.}
fn yes()->bool{true}
fn no()->bool{false}
pub fn hex(rgb:[u16;3])->String{
    let [r,g,b]=rgb.map(|v|(v as u32+128)/257);
    format!("#{r:02x}{g:02x}{b:02x}")
}
pub fn words(color:&str,high:Option<[u16;3]>)->Option<[u16;3]>{
    let c=color.strip_prefix('#')?;
    if c.len()!=6||!c.bytes().all(|v|v.is_ascii_hexdigit()){return None}
    let v=u32::from_str_radix(c,16).ok()?;
    let bytes=[(v>>16)as u8,(v>>8)as u8,v as u8];
    Some(high.filter(|rgb|rgb.map(|v|((v as u32+128)/257)as u8)==bytes).unwrap_or_else(||bytes.map(|v|v as u16*257)))
}
