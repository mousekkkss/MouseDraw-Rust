use super::*;
#[derive(PartialEq,Eq,Clone,Copy)]
pub(super) enum LayoutTool{Select,Draw,Hand,Content}
#[derive(PartialEq,Eq,Clone,Debug)]
pub(super) enum Contents{Empty,Layer(u64),Group,Existing,File(PathBuf)}
impl Contents{
    pub(super) fn resolve(&self,ids:&[u64])->picture::Content{
        match self{
            Self::Empty=>picture::Content::Empty,Self::Group=>picture::Content::Layers(ids.to_vec()),
            Self::Existing=>picture::Content::Existing,Self::File(path)=>picture::Content::File(path.clone()),
            Self::Layer(id)=>picture::Content::Layers(vec![*id]),
        }
    }
}
#[derive(Clone,PartialEq,Debug)]
pub(super) struct Draft{
    pub book:Book,pub selected:BTreeSet<usize>,pub focus:Option<usize>,pub spec:Option<picture::Spec>,pub source:Contents,
}
impl Draft{
    pub fn size_bytes(&self)->usize{
        self.book.items.iter().map(|v|std::mem::size_of::<Item>()+v.id.len()+v.name.len()+v.alt.len()+v.url.len()+
            v.message.len()+v.text.len()+v.layers.as_ref().map_or(0,|a|a.iter().map(|s|s.len()+32).sum())).sum::<usize>()+512
    }
    pub fn select(&mut self,i:Option<usize>){
        self.focus=i.filter(|&n|n<self.book.items.len());self.selected.clear();self.selected.extend(self.focus);
    }
    pub fn toggle(&mut self,i:usize){
        if self.selected.remove(&i){self.focus=self.selected.last().copied();}
        else{self.selected.insert(i);self.focus=Some(i);}
    }
    pub fn all(&mut self){
        if self.selected.len()==self.book.items.len(){self.select(None);}
        else{self.selected=(0..self.book.items.len()).collect();self.focus=self.selected.first().copied();}
    }
    pub fn current(&self)->Option<&Item>{self.focus.and_then(|n|self.book.items.get(n))}
    pub fn current_mut(&mut self)->Option<&mut Item>{self.focus.and_then(|n|self.book.items.get_mut(n))}
    pub fn spec(&self)->Option<picture::Spec>{
        let mut style=self.spec.clone()?;let item=self.current()?;
        style.area=item.area;style.name=item.name.clone();Some(style)
    }
    pub fn selection_bounds(&self)->Option<BoxPx>{
        data::union(self.selected.iter().filter_map(|i|self.book.items.get(*i)).map(|v|v.area))
    }
    pub fn free(&self)->bool{
        !self.book.locked&&self.selected.iter().all(|i|self.book.items.get(*i).is_some_and(|v|v.linked.is_none()))
    }
    pub fn move_by(&mut self,[dx,dy]:[i32;2],size:[u32;2]){
        if !self.free(){return;}
        let Some([x,y,w,h])=self.selection_bounds()else{return;};
        let dx=dx.clamp(-x,size[0] as i32-x-w);let dy=dy.clamp(-y,size[1]as i32-y-h);
        for i in &self.selected{
            let b=&mut self.book.items[*i].area;b[0]+=dx;b[1]+=dy;
        }
    }
    pub fn add(&mut self,b:BoxPx)->Result<usize>{
        let i=self.book.push(Item::new(self.book.kind,self.book.items.len(),b))?;
        self.select(Some(i));Ok(i)
    }
    pub fn remove(&mut self){
        if self.spec.is_some()||self.book.locked{return;}
        let old=self.focus.unwrap_or(0);
        for i in self.selected.iter().rev(){self.book.items.remove(*i);}
        self.select(self.book.items.len().checked_sub(1).map(|n|n.min(old)));
    }
    pub fn duplicate(&mut self,size:[u32;2])->Result<()>{
        if self.book.locked||self.spec.is_some(){return Ok(());}
        if self.book.items.len()+self.selected.len()>self.book.kind.max_items(){return Err("复制后超出区域上限".into());}
        let mut created=BTreeSet::new();
        for &i in &self.selected{
            let mut copy=self.book.items[i].clone();copy.name.push_str(" 副本");
            copy.area[0]+=12;copy.area[1]+=12;copy.linked=None;copy.area=data::limit(copy.area,size);
            created.insert(self.book.push(copy)?);
        }
        self.selected=created;self.focus=self.selected.last().copied();Ok(())
    }
    pub fn reorder(&mut self,delta:isize){
        if self.book.locked||self.spec.is_some(){return;}
        if let Some(i)=self.focus&&let Some(j)=i.checked_add_signed(delta)&&j<self.book.items.len(){
            self.book.items.swap(i,j);self.select(Some(j));
        }
    }
}
impl Panel{
    pub(super) fn new(d:&Desk,target:Target,cmd:u16,setup:Setup)->Result<Self>{
        let size=d.editor.doc().dimensions();let full=[0,0,size[0]as i32,size[1]as i32];
        let mut book=if cmd==66{setup.slices.clone()}else if cmd==170{Book::empty(Kind::Boards)}else{setup.boards.clone()};
        let mut tool=LayoutTool::Select;
        let mut spec=None;
        let mut source=Contents::Empty;
        let mut selected=(!book.items.is_empty()).then_some(0);
        let title=match cmd{
            66=>{if selected.is_none()&&!book.locked{tool=LayoutTool::Draw;}"切片"}
            168=>{
                let b=setup.selection.or(setup.extent).unwrap_or(full);
                selected=Some(book.push(Item::new(Kind::Boards,book.items.len(),b))?);
                "新建画板"
            }
            170=>{
                let b=setup.selection.or(setup.extent).unwrap_or(full);
                let style=setup.old.clone().unwrap_or_else(||{
                    let mut s=picture::Spec::new(b);
                    s.shape=if setup.selection.is_some(){picture::Shape::Selection}else{picture::Shape::Rect};
                    s.name=format!("{} 图框",d.editor.doc().active_layer().name);
                    s.fit=picture::Fit::Keep;s
                });
                let mut item=Item::new(Kind::Boards,0,style.area);item.name=style.name.clone();
                selected=Some(book.push(item)?);spec=Some(style);
                if setup.old.is_some(){source=Contents::Existing;}
                else if setup.extent.is_some(){source=Contents::Group;}
                if setup.old.is_some(){"编辑图框"}else{"来自图层的图框"}
            }
            _=>{if selected.is_none(){tool=LayoutTool::Draw;}"画板"}
        }.to_owned();
        let draft=Draft{book,selected:selected.into_iter().collect(),focus:selected,spec,source};
        let mut panel=Self{target,setup,draft,size,view:View::new(size),title,left:d.controls.left_handed,
            inspector:true,tab:0,tool,scale:Division::default(),align:0,snap:true,zoom_fit:true,
            drag:None,pinch:None,hover:None,history:vec![],redo:vec![],control:None,auto:vec![],
            delivery:None,awaiting:false,proof:Default::default(),message:String::new(),apply:false,dismiss:false,advanced:false};
        panel.refresh();Ok(panel)
    }
    pub(super) fn refresh(&mut self){
        self.auto.clear();
        if self.draft.book.automatic{
            match data::gaps(&self.draft.book.items,self.size,1024){
                Ok(v)=>self.auto=v,Err(e)=>self.message=e,
            }
        }
    }
    pub(super) fn remember(&mut self,old:Draft){
        if self.draft==old{return;}
        self.redo.clear();
        self.history.push(old);
        let mut bytes=0;
        let mut keep=0;
        for m in self.history.iter().rev(){
            bytes+=m.size_bytes();
            if keep>=96||bytes>12*MIB&&keep>0{break;}
            keep+=1;
        }
        self.history.drain(..self.history.len()-keep);
        self.refresh();
    }
    pub(super) fn finish_control(&mut self){if let Some(prior)=self.control.take(){self.remember(prior);}}
    pub(super) fn undo(&mut self,redo:bool){
        if self.delivery.is_some()||self.awaiting{return;}
        if self.drag.is_some(){self.interrupt();return;}
        self.finish_control();
        let (src,dest)=if redo{(&mut self.redo,&mut self.history)}else{(&mut self.history,&mut self.redo)};
        if let Some(item)=src.pop(){
            dest.push(std::mem::replace(&mut self.draft,item));self.message.clear();self.refresh();
        }
    }
    pub(super) fn interrupt(&mut self){
        if let Some(drag)=self.drag.take(){self.draft=drag.before;}
        self.pinch=None;self.hover=None;self.finish_control();self.refresh();
    }
    pub(super) fn full(&self)->BoxPx{[0,0,self.size[0]as i32,self.size[1]as i32]}
    pub(super) fn new_from(&mut self,mode:u8)->Result<()>{
        if self.draft.book.locked{return Err("切片已锁定".into());}
        let ext=||self.setup.extent.ok_or("所选图层没有像素");
        match mode{
            0=>{self.draft.add(self.full())?;}
            1=>{self.draft.add(self.setup.selection.ok_or("请先建立选区")?)?;}
            2 if self.draft.book.kind==Kind::Boards=>{
                let i=self.draft.add(ext()?)?;
                self.draft.book.items[i].layers=Some(self.setup.layers.iter().filter(|l|self.setup.selected.contains(&l.id)).map(|l|l.key.clone()).collect());
            }
            2=>{
                let list:Vec<_>=self.setup.layers.iter().filter(|l|self.setup.selected.contains(&l.id)&&l.area.is_some()).collect();
                if list.is_empty(){return Err("所选图层没有像素".into());}
                if self.draft.book.items.len()+list.len()>Kind::Slices.max_items(){return Err("图层过多，请分批建立切片".into());}
                let start=self.draft.book.items.len();
                for layer in list{
                    let i=self.draft.add(layer.area.unwrap())?;
                    self.draft.book.items[i].linked=Some(layer.key.clone());
                    self.draft.book.items[i].name=layer.name.clone();
                }
                self.draft.selected=(start..self.draft.book.items.len()).collect();
            }
            3=>{
                if self.setup.boards.items.is_empty(){return Err("当前工程没有画板".into());}
                if self.draft.book.items.len()+self.setup.boards.items.len()>Kind::Slices.max_items(){return Err("区域数量达到上限".into());}
                let start=self.draft.book.items.len();
                for v in &self.setup.boards.items{
                    let i=self.draft.add(v.area)?;
                    let item=&mut self.draft.book.items[i];item.name=v.name.clone();item.background=v.background;
                }
                self.draft.selected=(start..self.draft.book.items.len()).collect();
            }
            4=>{let b=ext()?;let item=self.draft.current_mut().ok_or("请选择画板")?;item.area=b;}
            5=>{let item=self.draft.current_mut().ok_or("请选择画板")?;item.area=self.setup.selection.ok_or("请先建立选区")?;}
            _=>return Err("请选择来源".into()),
        }
        self.tool=LayoutTool::Select;Ok(())
    }
    pub(super) fn split(&mut self,chosen:bool)->Result<()>{
        if self.draft.book.locked{return Err("切片已锁定".into());}
        let targets=if chosen{self.draft.selected.iter().map(|&i|self.draft.book.items[i].clone()).collect::<Vec<_>>()}
            else{vec![Item::new(self.draft.book.kind,0,self.full())]};
        if targets.is_empty(){return Err("请先选择要分割的区域".into());}
        let old=self.draft.book.items.len()-if chosen{targets.len()}else{0};
        let mut result=Vec::new();
        for base in targets{
            for area in self.scale.split(base.area,self.draft.book.kind.max_items()-old-result.len())?{
                let mut item=base.clone();item.area=area;item.id.clear();item.linked=None;
                item.name=self.draft.book.kind.title(old+result.len());result.push(item);
            }
        }
        if chosen{self.draft.remove();}
        for item in result{self.draft.book.push(item)?;}
        self.draft.selected=(old..self.draft.book.items.len()).collect();self.draft.focus=Some(old);
        self.tool=LayoutTool::Select;
        Ok(())
    }
    pub(super) fn confirm(&mut self,d:&mut Desk)->Result<()>{
        let draft=self.draft.clone();
        if let Some(style)=draft.spec(){
            let selected=self.setup.selected.clone();let prior=self.setup.old.is_some();
            let content=draft.source.resolve(&selected);
            if style.name.trim().is_empty(){return Err("请填写图框名称".into());}
            let label=if prior{"编辑图框"}else{"建立图框"};
            if let Some(verified)=self.proof.take(&style,&draft.source){
                d.submit_edit(label,move|_,_,ctx|{ctx.checkpoint()?;Ok(crate::edits::Outcome::update(verified))});
            }else{
                if self.proof.failed(){return Err(self.proof.note.clone());}
                self.proof=Default::default();
                d.edit_pixels(label,move|doc,w|picture::install(doc,style,content,&selected,prior,w));
            }
        }else{
            if draft.book.items.iter().any(|i|i.name.trim().is_empty()){return Err("请填写每个区域的名称".into());}
            if draft.book==self.setup.slices||draft.book==self.setup.boards{return Ok(());}
            let label=if draft.book.kind==Kind::Boards{"应用画板"}else{"保存切片"};
            d.edit_pixels(label,move|doc,_|draft.book.save(doc));
        }
        if !d.edits.busy(){return Err(d.message.clone());}
        Ok(())
    }
}
