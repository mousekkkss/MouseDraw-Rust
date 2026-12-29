//! Validated, portable 16-bit ramp evaluation shared by editable fills
//! and layer effects. This crate has no canvas or graphics dependencies.
#![forbid(unsafe_code)]
use serde::{Deserialize,Serialize};
type Color=[u16;4];
type Result<T>=std::result::Result<T,String>;
const FULL:u16=u16::MAX;
mod ramp;
mod space;
pub use ramp::*;
pub use space::hash;
#[derive(Debug,Clone,Copy,Default,PartialEq,Serialize,Deserialize)]
pub struct Point{pub x:f64,pub y:f64}
impl From<[f64;2]> for Point{fn from([x,y]:[f64;2])->Self{Self{x,y}}}
impl From<Point> for [f64;2]{fn from(p:Point)->Self{[p.x,p.y]}}
impl Point{
    pub fn translated(self,dx:f64,dy:f64)->Self{Self{x:self.x+dx,y:self.y+dy}}
    pub fn distance(self,q:Point)->f64{(self.x-q.x).hypot(self.y-q.y)}
    pub fn check(self)->bool{self.x.abs()<=1e8&&self.y.abs()<=1e8}
}
