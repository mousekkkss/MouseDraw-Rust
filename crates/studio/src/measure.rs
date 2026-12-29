//! Measurement tools share the document's undo log. A drag owns a private
//! candidate until pen-up. Background reports only publish to their source
//! document revision, never to a newly selected tab or a changed selection.
use crate::{desk::Desk,widgets,Event,Request,Pointer,Phase,Source as Device,View};
use egui::{Context,Ui,Pos2,Vec2,Rect,pos2,vec2,Align2,FontId,Color32 as C,Sense,Stroke,Key,Modifiers};
use mousedraw_measure::{self as measure,Book,Point,Scale,Column,Record,Spot,Line,Handle,Source,Analysis,Format,Marker,Corner,number,hex,rgb};
use mousedraw_canvas::{Document,Selection,SelectionToken,Color,rgba8};
use mousedraw_workset::{Priority,Ticket,Context as Work};
use lucide_icons::Icon;
use std::{sync::Arc,collections::BTreeSet,path::PathBuf};
use serde::{Deserialize,Serialize};
mod jobs;
mod tools;
mod draw;
mod ui;
#[cfg(test)]
mod tests;
use jobs::{Job,Export,Keyset,Sampling};
use tools::Drag;
use ui::Panel;

const MIB:usize=1<<20;
const ROOT:&str=mousedraw_paths::ROOT;
const COMMANDS:[(u16,&str);5]=[(261,"吸管"),(243,"颜色取样器"),(244,"标尺测量"),(245,"注释"),(246,"计数")];
fn point(p:Pos2)->Point{Point::from([p.x,p.y])}
fn pos(p:Point)->Pos2{pos2(p.x as f32,p.y as f32)}
fn ink(data:[u8;3])->C{C::from_rgb(data[0],data[1],data[2])}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Tab{Ruler,Scale,Count,Notes,Samples,Log}
impl Tab{
    const ALL:[Self;6]=[Self::Ruler,Self::Scale,Self::Count,Self::Notes,Self::Samples,Self::Log];
    fn title(self)->&'static str{
        match self{Self::Ruler=>"标尺与角度",Self::Scale=>"测量比例",Self::Count=>"计数与分组",
            Self::Notes=>"注释",Self::Samples=>"颜色取样点",Self::Log=>"测量记录"}
    }
    fn from(code:u16)->Self{
        match code{249=>Self::Scale,251=>Self::Log,246|252=>Self::Count,245|253=>Self::Notes,243|254|261=>Self::Samples,_=>Self::Ruler}
    }
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Preferences{
    author:String,note_color:[u8;3],analysis:Analysis,
    scales:Vec<(String,Scale)>,fields:Vec<(String,Vec<Column>)>,
}
impl Default for Preferences{
    fn default()->Self{Self{author:String::new(),note_color:[255,208,71],analysis:Analysis::default(),scales:vec![],fields:vec![]}}
}
#[derive(Clone,Copy,Default)]
struct Focus{count:Option<usize>,note:Option<usize>,spot:Option<usize>}
impl Focus{
    fn sync(&mut self,b:&Book){
        self.count=self.count.filter(|&i|i<b.group().points.len());
        self.note=self.note.filter(|&i|i<b.notes.len());
        self.spot=self.spot.filter(|&i|i<b.samples.len());
    }
}
#[derive(Default)]
pub struct Measures{
    prefs:Preferences,key:Option<Keyset>,book:Book,loading:Option<Ticket<Book>>,failed:Option<String>,
    job:Option<Job>,dialog:Option<Box<Panel>>,drag:Option<Drag>,focus:Focus,
    add_leg:bool,remove:bool,last:Option<(Point,u64)>,sampling:Option<Sampling>,
    waiting:Option<Export>,outgoing:Option<Ticket<PathBuf>>,
}
impl Measures{
    pub fn modal(&self)->bool{self.dialog.is_some()}
    pub fn busy(&self)->bool{self.job.is_some()||self.waiting.is_some()||self.outgoing.is_some()}
    pub fn preferences(&self)->&Preferences{&self.prefs}
    pub fn restore_preferences(&mut self,mut p:Preferences){
        p.author=p.author.chars().filter(|c|!c.is_control()).take(80).collect();
        p.scales.retain(|(n,v)|!n.trim().is_empty()&&n.chars().count()<=80&&v.valid());p.scales.truncate(128);
        p.fields.retain(|(n,v)|!n.trim().is_empty()&&n.chars().count()<=80&&!v.is_empty()&&v.len()<=Column::ALL.len());p.fields.truncate(128);
        p.analysis.connect=if p.analysis.connect==8{8}else{4};
        p.analysis.minimum=p.analysis.minimum.clamp(1,1u64<<32);p.analysis.markers=false;
        self.prefs=p;
    }
    fn display(&self)->(&Book,Focus){
        if let Some(panel)=&self.dialog{return (&panel.book,panel.focus);}
        if let Some(d)=&self.drag{return (&d.book,d.focus);}
        (&self.book,self.focus)
    }
    fn warn(&mut self,message:String){
        if let Some(panel)=&mut self.dialog{panel.error=message;}
    }
}
impl Desk{
    pub fn measure_supports(code:u16)->bool{(243..=258).contains(&code)}
    pub fn measure_captured(&self)->bool{self.measures.drag.is_some()}
    pub fn measure_interrupt(&mut self){self.measures.drag=None;self.measures.last=None;}
    pub fn measure_finish(&mut self)->bool{
        if self.measures.modal()||self.measures.busy()||self.measure_captured(){
            self.message="请先完成测量或注释操作".into();return false;
        }
        true
    }
    pub fn measure_cancel(&mut self)->bool{
        if self.measures.waiting.is_some(){return true;}
        if self.measures.job.take().is_some(){self.message="已取消测量".into();return true;}
        if self.measures.outgoing.take().is_some(){self.message="已取消导出".into();return true;}
        if self.measures.dialog.take().is_some(){return true;}
        if self.measures.drag.take().is_some(){return true;}
        if self.input.extra.is_some_and(|id|(243..=246).contains(&id))&&(self.measures.add_leg||self.measures.remove){
            self.measures.add_leg=false;self.measures.remove=false;return true;
        }
        false
    }
    fn current_measure(&self)->Option<u16>{
        if self.input.picker{Some(261)}else{self.input.extra.filter(|code|(243..=246).contains(code))}
    }
    fn measure_source(&self)->Source{
        match self.current_measure(){
            Some(244)=>Source::Ruler,Some(246)=>Source::Count,
            _ if self.editor.doc().selection.is_some()=>Source::Selection,
            _ if self.measures.book.line.is_some()=>Source::Ruler,
            _=>Source::Layer
        }
    }
    fn measure_error(&mut self,text:String){self.measures.warn(text.clone());self.message=text;}
    fn open_measure(&mut self,tab:Tab,book:Book,focus:Focus){
        let source=self.measure_source();
        self.measures.dialog=Some(Box::new(Panel::new(tab,book,focus,self,source)));
    }
    pub fn measure_command(&mut self,code:u16)->bool{
        if !Self::measure_supports(code){return false;}
        if !self.measure_finish(){return true;}
        self.finish_ink();
        if !self.selection_finish(){return true;}
        if self.selections.painting(){self.selection_command(361);}
        self.sync_measure();
        if code==247{
            let next=match self.current_measure(){Some(261)=>243,Some(n @ 243..=245)=>n+1,_=>261};
            if next==261{return self.run_command(261);}
            self.choose_measure(next);return true;
        }
        if matches!(code,243..=246){self.choose_measure(code);return true;}
        if !self.measure_ready(){return true;}
        let mut book=self.measures.book.clone();
        match code{
            248=>self.measure_record(book,self.measure_source(),self.measures.prefs.analysis,false),
            249..=254=>self.open_measure(Tab::from(code),book,self.measures.focus),
            255..=258=>{
                let flag=match code{255=>&mut book.show.ruler,256=>&mut book.show.counts,257=>&mut book.show.notes,_=>&mut book.show.samples};
                *flag=!*flag;
                self.save_measure(book,"切换测量标记",self.measures.focus);
            }
            _=>return false,
        }
        true
    }
    fn choose_measure(&mut self,code:u16){
        self.selection_tool_reset();self.input.clear_tools();self.input.extra=Some(code);
        self.measures.add_leg=false;self.measures.remove=false;self.measures.last=None;
        self.shell.chooser=false;self.message.clear();
    }
    pub fn tick_measure(&mut self){
        self.poll_measure();
        self.sync_measure();
        self.measure_samples();
    }
    #[cfg(test)]
    pub(crate) fn measure_example(&mut self){
        self.sync_measure();
        let dim=self.view.size;
        let p=|x:f32,y:f32|Point::from([dim.x*x,dim.y*y]);
        let book=Book{line:Some(Line{a:p(0.16,0.72),b:p(0.78,0.32),c:Some(p(0.81,0.78))}),
            scale:Scale::physical("mm",144.).unwrap(),..Default::default()};
        self.open_measure(Tab::Ruler,book,Focus::default());
    }
}
