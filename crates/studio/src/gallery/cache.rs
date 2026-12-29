//! Two bounded, viewport-driven caches. A visible card asks for a small
//! cover immediately. Only a stable large view schedules a second decode.
use super::*;
use egui::{ColorImage,TextureHandle,TextureOptions};
use std::collections::{HashMap,HashSet};

#[derive(Clone,PartialEq,Eq,Hash)]
struct Key (String,model::Stamp,u32);

#[derive(Clone)]
pub(super) struct Thumb{
    pub texture:TextureHandle,
    pub info:model::Info,
}
struct Ready{thumb:Result<Thumb,String>,frame:u64,bytes:usize}
struct Pending{key:Key,task:Ticket<model::Picture>}

#[derive(Default)]
pub(super) struct Cache{
    textures:HashMap<Key,Ready>,
    tasks:Vec<Pending>,
    seen:HashSet<Key>,
    todo:Vec<(Key,Arc<Card>,bool)>,
    frame:u64,
    android:bool,
    low:bool,
    first:HashMap<Key,(Instant,u64)>,
    max_edge:u32,
    cover_edge:u32,
}
impl Cache{
    fn limits(&self,high:bool)->(usize,usize){
        match (high,self.android,self.low){
            (true,_,true)=>(1,3<<20),
            (true,true,false)=>(4,10<<20),
            (true,false,false)=>(10,20<<20),
            (false,_,true)=>(512,6<<20),
            (false,true,false)=>(1024,12<<20),
            (false,false,false)=>(2048,28<<20),
        }
    }
    /// Size the entire visible set, including overscan and stack collage
    /// members, before requesting any decodes. Reserve 20% for scrolling.
    pub fn shelf(&mut self,items:usize,grid:bool)->bool{
        let n=items.max(1);
        let (_,cap)=self.limits(false);
        let limit=(cap/n/5) as u32;
        self.cover_edge=[320_u32,256,192,160,128,96,64,48].into_iter()
            .find(|&v|v*v<=limit).unwrap_or(48).min(if grid{320}else{160});
        let (slots,high)=self.limits(true);
        n<=slots&&n<=high/(768*768*4)
    }
    pub fn begin(&mut self,ctx:&Context,android:bool,low:bool){
        self.android=android;
        self.low=low;
        self.frame=self.frame.wrapping_add(1);
        self.cover_edge=320;
        self.max_edge=ctx.input(|i|i.max_texture_side).min(1920) as u32;
        self.todo.clear();
        self.seen.clear();
        self.first.retain(|_,(_,f)|*f+2>=self.frame);
        let mut i=0;
        while i<self.tasks.len(){
            let Some(result)=self.tasks[i].task.try_take() else{i+=1;continue;};
            let item=self.tasks.swap_remove(i);
            let thumb=result.map(|p|{
                let size=[p.width as usize,p.height as usize];
                let image=ColorImage::from_rgba_unmultiplied(size,&p.rgba);
                Thumb{texture:ctx.load_texture("gallery-cover",image,TextureOptions::LINEAR),info:p.info}
            });
            let bytes=thumb.as_ref().map_or(0,|p|p.texture.size().iter().product::<usize>()*4);
            self.textures.insert(item.key,Ready {thumb,bytes,frame:self.frame});
        }
        for high in [false,true]{
            let (max,cap)=self.limits(high);
            let members=self.textures.iter().filter(|(k,_)|(k.2>384)==high);
            let (size,mut total)=members.clone().fold((0,0),|(n,b),(_,v)|(n+1,b+v.bytes));
            if size>max||total>cap{
                let mut keys:Vec<_>=members.map(|(k,v)|(v.frame,v.bytes,k.clone())).collect();
                keys.sort_by_key(|v|std::cmp::Reverse(v.0));
                while keys.len()>1&&(keys.len()>max||total>cap){
                    let (_,bytes,key)=keys.pop().unwrap();
                    total=total.saturating_sub(bytes);
                    self.textures.remove(&key);
                }
            }
        }
    }
    fn fetch(&mut self,c:&Arc<Card>,edge:u32,front:bool)->Option<Thumb>{
        let key=Key(c.key.clone(),c.stamp,edge);
        let new=self.seen.insert(key.clone());
        if let Some(hit)=self.textures.get_mut(&key){
            hit.frame=self.frame;
            return hit.thumb.as_ref().ok().cloned();
        }
        if new&&!self.tasks.iter().any(|t|t.key==key){
            self.todo.push((key,c.clone(),front));
        }
        None
    }
    fn edges(&self,edge:u32)->(u32,u32){
        let base=if self.low{192}else if self.android{256}else{320};
        let small=base.min(self.max_edge).min(self.cover_edge);
        let mut large=edge.min(self.max_edge);
        if self.low {large=large.min(768);}
        else if self.android{large=large.min(1536);}
        (small,large)
    }
    /// An embedded cover can be unreadable even when the complete
    /// document still opens. Wait for the high-resolution attempt too.
    pub fn failure(&self,item:&Card,edge:u32)->Option<&str>{
        let c=item.source();
        if !c.previewable(){return Some("这种文件暂时不支持预览");}
        let (small,large)=self.edges(edge);
        let key=Key(c.key.clone(),c.stamp,if large>384{large}else{small});
        self.textures.get(&key)?.thumb.as_ref().err().map(String::as_str)
    }
    pub fn clear_failures(&mut self){
        self.textures.retain(|_,value|value.thumb.is_ok());
    }
    pub fn get(&mut self,ui:&Ui,item:&Arc<Card>,edge:u32)->Option<Thumb>{
        let c=item.members.first().unwrap_or(item);
        if !c.previewable(){return None;}
        let (small,large)=self.edges(edge);
        if large>384 {
            let key=Key(c.key.clone(),c.stamp,large);
            let (at,frame)=self.first.entry(key).or_insert((Instant::now(),self.frame));
            *frame=self.frame;
            let wait=Duration::from_millis(if large>=1024{115}else{280});
            if let Some(left)=wait.checked_sub(at.elapsed()){
                ui.ctx().request_repaint_after(left);
            }else if let Some(thumb)=self.fetch(c,large,true){return Some(thumb);}
        }
        self.fetch(c,small,edge!=0)
    }
    pub fn submit(&mut self,pool:&Scheduler,root:&std::path::Path,ctx:&Context){
        self.tasks.retain(|t|self.seen.contains(&t.key));
        self.todo.sort_by_key(|(k,_,focus)|(!*focus,k.2<=384));
        let mut high=self.tasks.iter().any(|t|t.key.2>384);
        let slots=if self.low{1}else if self.android{2}else{4};
        for (key,c,front) in self.todo.drain(..) {
            if self.tasks.len()>=slots{break;}
            let large=key.2>384;
            if large&&high{continue;}
            let edge=key.2;
            let cap=match c.kind{
                Kind::Study(_)=>if large{32<<20}else{4<<20},
                Kind::Picture=>if self.android{96<<20}else{192<<20},
                _=>if large{if self.android{144<<20}else{384<<20}}else{36<<20},
            };
            let cap=pool.stats().memory_limit.min(cap);
            let folder=root.to_owned();
            let priority=if front{Priority::Background}else{Priority::Idle};
            match pool.submit(priority,cap,move|work|model::thumbnail(&folder,&c,edge,cap,work)){
                Ok(task)=>{self.tasks.push(Pending{key,task});high|=large;}
                Err(_)=>{ctx.request_repaint_after(Duration::from_millis(90));break;}
            }
        }
    }
}

#[cfg(test)]
impl Cache {
    pub(super) fn prefill(&mut self,ctx:&Context,item:&Arc<Card>,edge:u32){
        let work=mousedraw_workset::Context::standalone();
        let picture=model::thumbnail(std::path::Path::new(""),item,edge,48<<20,&work).unwrap();
        let size=[picture.width as usize,picture.height as usize];
        let image=ColorImage::from_rgba_unmultiplied(size,&picture.rgba);
        let texture=ctx.load_texture("synthetic-study",image,TextureOptions::LINEAR);
        let ready=Ready {frame:0,bytes:picture.rgba.len(),thumb:Ok(Thumb{texture,info:picture.info})};
        let key=Key(item.key.clone(),item.stamp,edge);
        self.first.insert(key.clone(),(Instant::now()-Duration::from_secs(1),0));
        self.textures.insert(key,ready);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thumbnails_can_share_budget_and_retry_failed_decodes(){
        let mut cache=Cache {max_edge:1920,..Default::default()};
        for low in [false,true]{
            cache.low=low;
            for n in [1,36,96,228,450]{
                cache.shelf(n,true);
                let (edge,high)=cache.edges(1920);
                assert!(n*4*edge as usize*edge as usize<=cache.limits(false).1);
                assert!(4*high as usize*high as usize<=cache.limits(true).1);
            }
        }
        let item=Card::study(0);
        let (small,large)=cache.edges(1920);
        for edge in [small,large]{
            cache.textures.insert(Key(item.key.clone(),item.stamp,edge),
                Ready{thumb:Err("预算不足".into()),frame:1,bytes:0});
        }
        assert_eq!(cache.failure(&item,1920),Some("预算不足"));
        cache.clear_failures();
        assert!(cache.failure(&item,1920).is_none());
    }
}
