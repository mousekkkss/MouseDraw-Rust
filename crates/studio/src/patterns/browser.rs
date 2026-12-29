use super::*;
mod cards;
mod dock;
pub(super) use dock::Quick;
mod controls;
mod form;
#[cfg(test)]mod tests;

#[derive(Clone,PartialEq,Eq)]
enum Scope{All,Stock,Mine,Stars,Group(String),Category(&'static str)}
impl Scope{
    fn label(&self)->&str{match self{
        Self::All=>"全部图案",Self::Stock=>"内置图案",Self::Mine=>"本机图案",Self::Stars=>"已收藏",
        Self::Group(s)=>s,Self::Category(s)=>s,
    }}
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Order{Manual,Name,Size}
impl Order{
    fn label(self)->&'static str{match self{Self::Manual=>"原有顺序",Self::Name=>"按名称",Self::Size=>"按尺寸"}}
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Edit{NewGroup,GroupName,Ungroup,Copy,Rename,Move,Delete}
struct Entry{
    key:u64,p:Pattern,folder:String,own:bool,
}
type Batch=Vec<(u64,egui::ColorImage)>;
#[derive(Default)]
struct Cache{
    images:BTreeMap<u64,TextureHandle>,want:BTreeMap<u64,Pattern>,
    work:Option<Ticket<Batch>>,working:BTreeSet<u64>,error:String,
}
impl Cache{
    fn clear(&mut self){
        if let Some(t)=self.work.take(){t.cancel()}
        *self=Self::default();
    }
    fn tick(&mut self,d:&Desk){
        if let Some(result)=self.work.as_mut().and_then(Ticket::try_take){
            self.work=None;self.working.clear();
            match result{
                Ok(list)=>{
                    if self.images.len()+list.len()>192{self.images.clear();}
                    for (id,image)in list{
                        self.images.insert(id,d.context.load_texture("图案预设",image,egui::TextureOptions::LINEAR));
                    }
                }
                Err(e)=>{self.error=e;self.want.clear();}
            }
            d.context.request_repaint();
        }
        if self.work.is_some()||self.want.is_empty(){return}
        let batch=std::mem::take(&mut self.want);
        self.working=batch.keys().copied().collect();
        let task=d.resources.queue().and_then(|q|q.submit(Priority::Background,2<<20,move|ctx|{
            let mut out=Vec::with_capacity(batch.len());
            for (key,p)in batch{ctx.checkpoint()?;out.push((key,capture::icon(&p)));}
            Ok(out)
        }));
        match task{
            Ok(t)=>self.work=Some(t),
            Err(e)=>{self.error=e;self.working.clear();d.context.request_repaint();}
        }
    }
    fn draw(&mut self,ui:&Ui,r:Rect,c:Chrome,item:&Entry){
        self.draw_tile(ui,r,c,item.key,&item.p)
    }
    fn draw_tile(&mut self,ui:&Ui,r:Rect,c:Chrome,key:u64,p:&Pattern){
        if !ui.is_rect_visible(r){return}
        dialog::checker(ui,r,c);
        if let Some(t)=self.images.get(&key){ui.painter().image(t.id(),r,dialog::unit(),C::WHITE);}
        else if self.error.is_empty()&&self.want.len()<16&&!self.working.contains(&key)&&!self.want.contains_key(&key){
            self.want.insert(key,p.clone());ui.ctx().request_repaint();
        }
    }
}

pub(super) struct Browser{
    pub list:bool,scope:Scope,order:Order,query:String,multiple:bool,
    chosen:BTreeSet<u64>,current:u64,anchor:u64,external:Option<Pattern>,
    stage:Option<files::Pack>,cache:Cache,format:Format,folder:String,
    form:Option<Edit>,name:String,drag:Option<u64>,pub warning:String,
    view:u64,all_requested:bool,old_selection:Option<(BTreeSet<u64>,u64,bool)>,
}
impl Browser{
    pub fn new(store:&Store,current:Option<Pattern>)->Self{
        let mut b=Self{
            list:false,scope:Scope::All,order:Order::Manual,query:String::new(),multiple:false,
            chosen:BTreeSet::new(),current:1,anchor:1,external:None,stage:None,cache:Cache::default(),
            format:Format::default(),folder:HOME.into(),form:None,name:String::new(),drag:None,warning:String::new(),
            view:0,all_requested:false,old_selection:None,
        };
        b.loaded(store,current);b
    }
    pub fn loaded(&mut self,store:&Store,current:Option<Pattern>){
        let key=store.current(current.clone());
        let external=current.filter(|p|store::valid([p.width,p.height]).is_ok()
            &&store.get(key).is_none_or(|q|p.width!=q.width||p.height!=q.height||!q.pixels.same(&p.pixels)));
        self.external=external;self.list=store.index.list;
        self.focus(if self.external.is_some(){0}else{key},None);
        self.cache.clear();
    }
    pub fn stop(&mut self){self.cache.clear();}
    pub fn reset_graphics(&mut self){self.cache.clear();}
    pub fn busy(&self)->bool{self.cache.work.is_some()||!self.cache.want.is_empty()}
    #[cfg(test)]
    pub fn ready(&self)->Result<bool,String>{
        if !self.cache.error.is_empty(){return Err(self.cache.error.clone())}
        Ok(!self.busy()&&!self.cache.images.is_empty())
    }
    pub fn tick(&mut self,d:&Desk){self.cache.tick(d)}
    pub fn pending(&self)->bool{self.stage.is_some()}
    pub fn error(&self)->&str{if self.warning.is_empty(){&self.cache.error}else{&self.warning}}
    pub fn back(&mut self)->bool{
        self.warning.clear();
        if self.form.take().is_some(){return true}
        if self.stage.take().is_some(){
            self.cache.clear();self.view+=1;
            if let Some((chosen,current,multiple))=self.old_selection.take(){
                self.chosen=chosen;self.current=current;self.anchor=current;self.multiple=multiple;
            }
            return true
        }
        false
    }
    pub fn import(&mut self,pack:files::Pack){
        if pack.entries.is_empty(){self.warning="文件内没有可用图案".into();return}
        self.old_selection=Some((std::mem::take(&mut self.chosen),self.current,self.multiple));
        self.folder=if pack.folder.trim().is_empty(){HOME.into()}else{pack.folder.clone()};
        self.multiple=true;self.current=u64::MAX;self.anchor=self.current;
        self.chosen=(0..pack.entries.len()).map(|n|u64::MAX-n as u64).collect();
        self.cache.clear();self.stage=Some(pack);self.view+=1;self.warning.clear();
    }
    pub fn imported(&mut self,id:u64,store:&Store){
        self.stage=None;self.old_selection=None;self.cache.clear();
        self.focus(id,store.index.rows.iter().find(|r|r.id==id).map(|r|r.folder.clone()));
    }
    fn single(&mut self,id:u64){
        self.chosen.clear();self.chosen.insert(id);self.current=id;self.anchor=id;
    }
    pub fn focus(&mut self,id:u64,group:Option<String>){
        self.single(id);self.scope=group.map_or(Scope::All,Scope::Group);
        self.multiple=false;self.query.clear();self.order=Order::Manual;self.view+=1;
    }
    pub fn saved(&mut self){self.form=None;self.warning.clear();self.drag=None;}
    fn entries(&self,store:&Store)->Vec<Entry>{
        if let Some(pack)=&self.stage{
            return pack.entries.iter().enumerate().map(|(i,p)|Entry{
                key:u64::MAX-i as u64,p:p.clone(),folder:self.folder.clone(),own:false,
            }).collect()
        }
        let mut rows=Vec::new();let filter=self.query.trim().to_lowercase();
        let mut push=|key,p:&Pattern,folder:&str,own|{
            let include=match &self.scope{
                Scope::All=>true,Scope::Stock=>store::builtin(key),Scope::Stars=>store.index.favorites.contains(&key),Scope::Mine=>own,
                Scope::Category(c)=>!own&&*c==folder,Scope::Group(g)=>own&&g==folder,
            };
            if include&&(filter.is_empty()||p.name.to_lowercase().contains(&filter)||folder.to_lowercase().contains(&filter)){
                rows.push(Entry{key,p:p.clone(),folder:folder.to_string(),own});
            }
        };
        for (i,p)in builtins().iter().enumerate(){push(i as u64+1,p,stock::NAMES[i].1,false);}
        for (r,p)in store.index.rows.iter().zip(&store.tiles){push(r.id,p,&r.folder,true)}
        if let Some(p)=&self.external{push(0,p,"外部图案",false);}
        match self.order{
            Order::Manual=>{}
            Order::Name=>rows.sort_by(|a,b|a.p.name.cmp(&b.p.name)),
            Order::Size=>rows.sort_by_key(|e|std::cmp::Reverse(e.p.width*e.p.height)),
        }
        rows
    }
    fn reconcile(&mut self,rows:&[Entry]){
        if self.chosen.len()<=4{self.chosen.retain(|k|rows.iter().any(|e|e.key==*k));}
        else{let visible=rows.iter().map(|e|e.key).collect::<BTreeSet<_>>();self.chosen.retain(|k|visible.contains(k));}
        if !rows.iter().any(|e|e.key==self.current){
            if let Some(item)=rows.iter().find(|e|self.chosen.contains(&e.key)).or_else(||rows.first()){
                self.current=item.key;self.anchor=item.key;
                if !self.multiple&&self.chosen.is_empty(){self.single(item.key);}
            }else{self.current=0;}
        }
    }
    fn click(&mut self,rows:&[Entry],key:u64,ctrl:bool,shift:bool){
        if shift&&let Some(a)=rows.iter().position(|e|e.key==self.anchor)
            &&let Some(b)=rows.iter().position(|e|e.key==key){
            if !ctrl{self.chosen.clear();}
            self.chosen.extend(rows[a.min(b)..=a.max(b)].iter().map(|e|e.key));
            self.multiple=true;self.current=key;
        }else if ctrl||self.multiple{
            self.multiple=true;
            if !self.chosen.insert(key){self.chosen.remove(&key);}
            self.current=key;self.anchor=key;
        }else{self.single(key);}
        if !self.chosen.is_empty()&&!self.chosen.contains(&self.current)
            &&let Some(row)=rows.iter().find(|e|self.chosen.contains(&e.key)){self.current=row.key;}
    }
    fn rows_selected(&self,rows:&[Entry])->Vec<Pattern>{
        rows.iter().filter(|e|self.chosen.contains(&e.key)).map(|e|e.p.clone()).collect()
    }
    fn confirm(&mut self,rows:&[Entry],store:&Store,mode:Use)->Result<Act,String>{
        if self.pending(){
            let mut next=store.clone();
            let key=next.add(self.rows_selected(rows),&self.folder)?;
            Ok(self.persist(next,After::Import(key),false))
        }else if let Some(row)=rows.iter().find(|e|e.key==self.current&&self.chosen.contains(&e.key)){
            Ok(Act::Choose(row.key,row.p.clone(),mode))
        }else{Err("请先选择图案".into())}
    }
    fn persist(&self,mut next:Store,after:After,clean:bool)->Act{
        next.index.list=self.list;
        Act::Task(Task::Save(Box::new(next),after,clean))
    }
    fn check(&mut self,result:Result<Act,String>)->Act{
        match result{Ok(a)=>{self.warning.clear();a},Err(e)=>{self.warning=e;Act::None}}
    }
}
