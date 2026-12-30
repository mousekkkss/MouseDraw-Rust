//! Optional drawing rulers. The visible guide defines an orientation, not
//! a path an artist has to hit. A stroke is anchored at its own first contact.
//!
//! ## 输入顺序
//!
//! 工作台选择绘画工具后，用 begin_adjust 判断首笔定轴或手柄拖动。
//! 此类手势只交给 adjust 和 end_adjust，取消用 cancel_adjust。
//! 其余笔画在真实落笔时冻结一次 begin_ink，送出 Trace::start 一次。
//! 移动用 Trace::push，真实抬笔只用 Trace::finish。Gap 表示抬起笔尖、
//! 移至新起点，保持已画里程和笔刷状态。折返期间暂停驻留喷枪。
//! 工具全关和临时解除时不创建 Trace，原有输入和辅助线逻辑可原样运行。
#![forbid(unsafe_code)]

use mousedraw_ink::InkPoint;
use serde::{Deserialize,Serialize};
use std::collections::VecDeque;

mod geometry;
mod handles;
mod lazy;
mod trace;

pub use geometry::{Ellipse,Guide,Line,Point,Viewport};
pub use handles::{Handle,Knob};
pub use lazy::{Cursor,Lazy};
pub use trace::{Mode,Output,Trace};
use handles::Drag;

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Serialize,Deserialize)]
pub enum Tool{
    #[default] Off,
    Line,
    Ellipse,
}

/// Spacing is measured in document pixels. Zero preserves freehand spacing.
/// With no geometric guide, angle can lock the direction in radians (y down).
/// None keeps the natural path and uses its initial motion as the gate.
#[derive(Clone,Copy,Debug,Default,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Hatching{
    pub enabled:bool,
    pub spacing:f32,
    pub angle:Option<f32>,
}

#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Settings{
    pub tool:Tool,
    pub line:Option<Line>,
    pub ellipse:Option<Ellipse>,
    pub hatching:Hatching,
    pub lazy:Lazy,
    /// Magnetic stops every 45 degrees. Numeric entry always stays exact.
    pub snap:bool,
}
impl Default for Settings{
    fn default()->Self{
        Self{tool:Tool::Off,line:None,ellipse:None,hatching:Hatching::default(),lazy:Lazy::default(),snap:true}
    }
}
impl Settings{
    pub fn guide(self)->Option<Guide>{
        match self.tool{
            Tool::Line=>self.line.map(Guide::Line),
            Tool::Ellipse=>self.ellipse.map(Guide::Ellipse),
            Tool::Off=>None,
        }
    }
    pub fn valid(self)->bool{
        self.line.is_none_or(Line::valid)&&self.ellipse.is_none_or(Ellipse::valid)
            &&(0.0..=65536.0).contains(&self.hatching.spacing)
            &&self.hatching.angle.is_none_or(f32::is_finite)&&self.lazy.valid()
    }
    fn put(&mut self,g:Guide){
        match g{
            Guide::Line(line)=>{self.line=Some(line);self.tool=Tool::Line;}
            Guide::Ellipse(ellipse)=>{self.ellipse=Some(ellipse);self.tool=Tool::Ellipse;}
        }
    }
}

const HISTORY:usize=64;

/// Keep a separate instance per project. Only Settings is persisted. Input
/// capture, temporary bypass and the compact adjustment history stay local.
#[derive(Default)]
pub struct Rulers{
    state:Settings,
    suspended:bool,
    drag:Option<Drag>,
    past:VecDeque<Settings>,
    future:Vec<Settings>,
}
impl Rulers{
    pub fn settings(&self)->Settings{self.state}
    pub fn restore(&mut self,state:Settings)->bool{
        if !state.valid(){return false;}
        *self=Self{state,..Self::default()};
        true
    }
    pub fn guide(&self)->Option<Guide>{
        if self.suspended{None}else{self.state.guide()}
    }
    pub fn active(&self)->bool{
        !self.suspended&&(self.state.tool!=Tool::Off||self.state.hatching.enabled||self.state.lazy.enabled)
    }
    pub fn suspended(&self)->bool{self.suspended}
    pub fn suspend(&mut self,temporarily_off:bool){
        self.cancel_adjust();
        self.suspended=temporarily_off;
    }
    pub fn awaiting_axis(&self)->bool{
        !self.suspended&&self.state.tool!=Tool::Off&&self.state.guide().is_none()
    }
    pub fn select(&mut self,tool:Tool){
        self.cancel_adjust();
        self.state.tool=tool;
        self.suspended=false;
    }
    pub fn set_snap(&mut self,snap:bool){
        self.cancel_adjust();
        self.state.snap=snap;
    }
    pub fn set_hatching(&mut self,hatching:Hatching)->bool{
        self.cancel_adjust();
        self.replace(Settings{hatching,..self.state})
    }
    pub fn set_lazy(&mut self,lazy:Lazy)->bool{
        self.cancel_adjust();
        self.replace(Settings{lazy,..self.state})
    }
    /// Clear only the selected axis. Selecting a different tool or temporarily
    /// disabling it retains both the line and the ellipse.
    pub fn reset(&mut self)->bool{
        self.cancel_adjust();
        let mut state=self.state;
        match state.tool{
            Tool::Line=>state.line=None,
            Tool::Ellipse=>state.ellipse=None,
            Tool::Off=>return false,
        }
        self.replace(state)
    }
    pub fn set_guide(&mut self,g:Guide)->bool{
        self.cancel_adjust();
        let mut state=self.state;
        state.put(g);
        self.replace(state)
    }
    /// Rotate around the guide centre. Unlike handle drags, exact entry and
    /// small increments do not get pulled back to nearby magnetic stops.
    pub fn set_angle(&mut self,angle:f32)->bool{
        self.cancel_adjust();
        if !angle.is_finite(){return false;}
        match self.state.guide(){
            Some(g)=>self.set_guide(g.rotated(angle)),
            None if self.state.hatching.enabled=>self.set_hatching(Hatching{
                angle:Some(angle),..self.state.hatching
            }),
            _=>false,
        }
    }
    pub fn set_spacing(&mut self,spacing:f32)->bool{
        self.set_hatching(Hatching{spacing,..self.state.hatching})
    }
    pub fn translate(&mut self,delta:Point)->bool{
        self.cancel_adjust();
        self.state.guide().is_some_and(|g|self.set_guide(g.translated(delta)))
    }
    fn replace(&mut self,state:Settings)->bool{
        if !state.valid()||state==self.state{return false;}
        if self.past.len()==HISTORY{self.past.pop_front();}
        self.past.push_back(self.state);
        self.state=state;
        self.future.clear();
        true
    }
    pub fn can_undo(&self)->bool{self.drag.is_none()&&!self.past.is_empty()}
    pub fn can_redo(&self)->bool{self.drag.is_none()&&!self.future.is_empty()}
    pub fn undo(&mut self)->bool{
        if !self.can_undo(){return false;}
        self.future.push(self.state);
        self.state=self.past.pop_back().unwrap();
        true
    }
    pub fn redo(&mut self)->bool{
        if !self.can_redo(){return false;}
        self.past.push_back(self.state);
        self.state=self.future.pop().unwrap();
        true
    }
    pub fn begin_ink(&self,raw:InkPoint,pixel:f32)->Option<Trace>{
        if !self.active()||self.drag.is_some()||self.awaiting_axis(){return None;}
        Trace::new(self.state.guide(),self.state.hatching,self.state.lazy,raw,pixel)
    }
    /// The document guide has already selected a path. Keep its position
    /// authoritative and apply only the optional return gate and lazy pen.
    pub fn begin_auxiliary(&self,raw:InkPoint,pixel:f32)->Option<Trace>{
        if self.suspended||self.drag.is_some()||!(self.state.hatching.enabled||self.state.lazy.enabled){
            return None;
        }
        let hatch=Hatching{enabled:self.state.hatching.enabled,..Default::default()};
        Trace::new(None,hatch,self.state.lazy,raw,pixel)
    }
}

#[cfg(test)]
mod tests;
