//! Avoid dispatching a click in new physical coordinates to a layout
//! that was computed for the previous DPI or viewport. No allocation
//! or extra frame is required during ordinary input.
use crate::{App, Event, Phase, Pointer};
use std::time::Instant;

const LIMIT: usize = 4096;

enum Item {
    Pointer(Pointer,Option<Instant>),
    Scroll { x:f32,y:f32,dx:f32,dy:f32 },
}

struct Packet {
    item: Item,
    modifiers: egui::Modifiers,
}

#[derive(Default)]
pub(super) struct Pending {
    wait_for: Option<u64>,
    project: Option<u64>,
    packets: Vec<Packet>,
    overflow: bool,
}

impl Pending {
    pub(super) fn invalidate(&mut self, frame:u64) {
        // No coordinates from a never-displayed intermediate geometry
        // may leak into the final layout, even after A -> B -> A.
        self.discard();
        self.wait_for=Some(frame);
    }

    pub(super) fn discard(&mut self) {
        self.overflow=false;
        self.project=None;
        self.packets.clear();
    }

    pub(super) fn cancel_press(&mut self)->bool {
        let down=self.packets.iter().any(|packet|matches!(&packet.item,
            Item::Pointer(p,_) if p.phase==Phase::Down));
        self.discard();
        down
    }

    fn enqueue(&mut self,project:u64,modifiers:egui::Modifiers,item:Item) {
        if self.overflow {return;}
        if self.project!=Some(project) {
            self.packets.clear();
            self.project=Some(project);
        }
        // Hover is position-only. Never fold a pressure change, click,
        // historical point, release or cancellation into another sample.
        if let Item::Pointer(p,_) = &item
            && p.phase==Phase::Hover
            && let Some(last)=self.packets.last_mut()
            && let Item::Pointer(prior,_) = &last.item
            && prior.phase==Phase::Hover && prior.id==p.id && prior.source==p.source
        {
            *last=Packet{item,modifiers};
            return;
        }
        if self.packets.len()==LIMIT {
            // A prolonged driver stall must never create an unbounded input
            // log or deliver only one end of a gesture.
            self.packets.clear();
            self.overflow=true;
            return;
        }
        self.packets.push(Packet{item,modifiers});
    }
}

impl App {
    fn wait_for_layout(&mut self)->bool {
        let Some(start)=self.layout_input.wait_for else{return false;};
        if start==self.desk.frame_count {return true;}
        self.publish_layout();
        false
    }

    pub(super) fn route_pointer(&mut self,p:Pointer,sampled:Option<Instant>){
        if self.layout_input.wait_for.is_some() && self.window_limited(){return;}
        if self.wait_for_layout() {
            self.layout_input.enqueue(self.desk.projects.current.key,self.desk.raw.modifiers,
                Item::Pointer(p,sampled));
        } else {
            self.deliver_pointer(p,sampled);
        }
    }

    pub(super) fn route_scroll(&mut self,x:f32,y:f32,dx:f32,dy:f32){
        if self.layout_input.wait_for.is_some() && self.window_limited(){return;}
        if self.wait_for_layout() {
            self.layout_input.enqueue(self.desk.projects.current.key,self.desk.raw.modifiers,
                Item::Scroll{x,y,dx,dy});
        } else {
            self.desk.event(Event::Scroll{x,y,dx,dy});
        }
    }

    // Called after presenting the layout that owns these hit regions.
    // Taking the queue before delivery makes re-entry and a second drain
    // harmless. A timeout that did not run the layout cannot release it.
    pub(super) fn publish_layout(&mut self)->bool {
        let Some(start)=self.layout_input.wait_for else {return false;};
        if start==self.desk.frame_count {return false;}
        let pending=std::mem::take(&mut self.layout_input);
        if pending.project!=Some(self.desk.projects.current.key) {return false;}
        if pending.overflow {
            self.desk.message="窗口调整时输入积压，已取消未显示的手势".into();
            return true;
        }
        let saved=self.desk.raw.modifiers;
        for packet in pending.packets {
            self.desk.raw.modifiers=packet.modifiers;
            match packet.item {
                Item::Pointer(point,time)=>self.deliver_pointer(point,time),
                Item::Scroll{x,y,dx,dy}=>self.desk.event(Event::Scroll{x,y,dx,dy}),
            }
        }
        self.desk.raw.modifiers=saved;
        self.end_pointer_batch();
        true
    }
}

#[cfg(test)]
mod tests;
