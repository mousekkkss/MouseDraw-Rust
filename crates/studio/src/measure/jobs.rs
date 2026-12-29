use super::*;

pub(super) struct Keyset{
    project:u64,size:[u32;2],root:Option<Arc<str>>,color:Option<Arc<str>>,
}
fn same(old:&Option<Arc<str>>,fresh:Option<&Arc<str>>)->bool{
    match (old,fresh){(None,None)=>true,(Some(x),Some(y))=>Arc::ptr_eq(x,y),_=>false}
}
impl Keyset{
    fn capture(d:&Desk)->Self{
        let doc=d.editor.doc();
        Self{project:d.projects.current.key,size:doc.dimensions(),root:doc.metadata.get(ROOT).cloned(),color:doc.metadata.get(measure::COLOR).cloned()}
    }
    pub(super) fn matches(&self,d:&Desk)->bool{
        let doc=d.editor.doc();
        self.project==d.projects.current.key&&self.size==doc.dimensions()&&same(&self.root,doc.metadata.get(ROOT))&&same(&self.color,doc.metadata.get(measure::COLOR))
    }
    fn bytes(&self)->usize{self.root.as_ref().map_or(0,|v|v.len())+self.color.as_ref().map_or(0,|v|v.len())}
}
pub(super) struct Export{rows:Vec<Record>,columns:Vec<Column>,format:Format}
pub(super) struct Sampling{
    project:u64,revision:u64,active:u64,pub spots:Vec<Spot>,pub merged:bool,ticket:Option<Ticket<Vec<Color>>>,
    pub result:Vec<Color>,pub error:String,
}
struct Delivery{doc:Document,book:Book,notice:String}
pub(super) enum After{Close,Show(Tab),Straighten(f64),Tool(u16),Pick([u8;3],bool)}
pub(super) struct Job{
    revision:u64,project:u64,active:u64,selection:Option<SelectionToken>,ticket:Ticket<Delivery>,
    pub label:&'static str,after:After,focus:Focus,
}
impl Job{
    fn current(&self,d:&Desk)->bool{
        self.project==d.projects.current.key&&self.revision==d.editor.revision()&&self.active==d.editor.doc().active&&
            !d.editor.drawing()&&!d.paint.busy()&&match (&self.selection,&d.editor.doc().selection){
                (Some(a),Some(b))=>a.matches(b),(None,None)=>true,_=>false
            }
    }
}
impl Desk{
    pub(super) fn sync_measure(&mut self){
        if !self.measures.key.as_ref().is_some_and(|k|k.matches(self)){
            let key=Keyset::capture(self);
            let switched=self.measures.key.as_ref().is_some_and(|p|p.project!=key.project);
            let bytes=key.bytes();
            let m=&mut self.measures;
            if m.job.take().is_some(){self.message="画布已变化，取消原测量操作".into();}
            m.key=Some(key);m.dialog=None;m.drag=None;m.book=Book::default();m.failed=None;m.loading=None;
            m.sampling=None;m.last=None;
            if switched{m.focus=Focus::default();m.remove=false;m.add_leg=false;}
            let doc=self.editor.doc();
            if bytes<=48*1024{
                match Book::load(doc){
                    Ok(b)=>{m.focus.sync(&b);m.book=b;}
                    Err(e)=>m.failed=Some(e),
                }
            }else{
                let doc=doc.clone();
                let job=self.resources.queue().and_then(|q|q.submit(Priority::Interactive,(bytes*4).max(4*MIB),move|ctx|{
                    ctx.checkpoint()?;Book::load(&doc)
                }));
                match job{Ok(t)=>m.loading=Some(t),Err(e)=>m.failed=Some(e)}
            }
        }
        if let Some(done)=self.measures.loading.as_mut().and_then(Ticket::try_take){
            let m=&mut self.measures;m.loading=None;
            match done{Ok(b)=>{m.focus.sync(&b);m.book=b;},Err(e)=>m.failed=Some(e)}
        }
    }
    pub(super) fn measure_ready(&mut self)->bool{
        if let Some(e)=&self.measures.failed{self.message=e.clone();return false;}
        if self.measures.loading.is_some(){self.message="正在载入测量数据".into();return false;}
        if self.measures.busy(){self.message="正在处理测量数据".into();return false;}
        true
    }
    pub(super) fn measure_samples(&mut self){
        let m=&mut self.measures;
        let source=if let Some(p)=&m.dialog{
            if p.tab!=Tab::Samples{m.sampling=None;return;}
            (&p.book,p.prefs.analysis.merged)
        }else if self.input.extra==Some(243){
            (&m.book,m.prefs.analysis.merged)
        }else{m.sampling=None;return;};
        let spots=&source.0.samples;
        let merged=source.1;
        if spots.is_empty(){m.sampling=None;return;}
        let project=self.projects.current.key;
        let revision=self.editor.revision();let active=self.editor.doc().active;
        if !m.sampling.as_ref().is_some_and(|s|s.project==project&&s.revision==revision&&s.active==active&&s.spots==*spots&&s.merged==merged){
            let doc=self.editor.doc().clone();
            let points=spots.clone();
            let request=self.resources.queue().and_then(|q|q.submit(Priority::Background,2*MIB,move|ctx|{
                points.into_iter().map(|p|measure::sample(&doc,p,merged,ctx)).collect::<Result<Vec<_>,String>>()
            }));
            let (ticket,error)=match request{Ok(t)=>(Some(t),String::new()),Err(e)=>(None,e)};
            m.sampling=Some(Sampling{project,revision,active,spots:spots.clone(),merged,ticket,error,result:vec![]});
        }
        if let Some(s)=&mut m.sampling&&let Some(done)=s.ticket.as_mut().and_then(Ticket::try_take){
            s.ticket=None;
            match done{Ok(colors)=>s.result=colors,Err(e)=>s.error=e}
        }
    }
    fn accept_measure(&mut self,book:Book,mut focus:Focus,after:After){
        if let Some(panel)=self.measures.dialog.take(){
            self.shell.options.sample_side=panel.sample_side;
            self.measures.restore_preferences(panel.prefs);
        }
        self.measures.key=Some(Keyset::capture(self));self.measures.loading=None;self.measures.failed=None;
        focus.sync(&book);
        self.measures.focus=focus;self.measures.book=book;
        match after{
            After::Close=>{}
            After::Show(tab)=>self.open_measure(tab,self.measures.book.clone(),focus),
            After::Straighten(degrees)=>{self.straighten_canvas(degrees);}
            After::Tool(code)=>self.choose_measure(code),
            After::Pick(rgb,background)=>if background{self.background=rgb;}else{self.color=rgb;},
        }
    }
    fn measure_job(&mut self,label:&'static str,focus:Focus,after:After,max:usize,
        task:impl FnOnce(&mut Document,usize,&Work)->Result<(Book,String),String>+Send+'static){
        if !self.measure_ready(){return;}
        if !self.measures.key.as_ref().is_some_and(|k|k.matches(self)){self.measure_error("原画布已变化，请重新操作".into());return;}
        let mut doc=self.editor.doc().clone();
        let project=self.projects.current.key;let revision=self.editor.revision();
        let active=doc.active;let selection=doc.selection.as_ref().map(Selection::token);
        let bytes=self.measures.key.as_ref().unwrap().bytes();
        let budget=(self.resources.limits.bytes()/2).min(max*MIB);
        let request=self.resources.queue().and_then(|q|q.submit(Priority::Interactive,budget,move|ctx|{
            let available=budget.checked_sub((bytes*3).max(MIB)).ok_or("测量扩展数据超出工作预算")?;
            ctx.checkpoint()?;
            let (book,notice)=task(&mut doc,available,ctx)?;
            ctx.checkpoint()?;
            book.save(&mut doc)?;
            doc.validate()?;ctx.checkpoint()?;
            Ok(Delivery{doc,book,notice})
        }));
        match request{
            Ok(ticket)=>self.measures.job=Some(Job{label,focus,project,revision,active,selection,ticket,after}),
            Err(e)=>self.measure_error(e),
        }
    }
    pub(super) fn save_measure(&mut self,book:Book,title:&'static str,focus:Focus){
        self.commit_measure(book,title,focus,After::Close);
    }
    pub(super) fn commit_measure(&mut self,book:Book,title:&'static str,focus:Focus,after:After){
        if !self.measure_ready(){return;}
        let Some(k)=&self.measures.key else{return;};
        if !k.matches(self)||self.paint.busy()||self.editor.drawing(){self.measure_error("画布已变化，请重试".into());return;}
        if self.measures.book==book{self.accept_measure(book,focus,after);return;}
        if k.bytes()<=48*1024&&book.count()<256&&book.log.len()<32&&book.notes.len()<16{
            match self.editor.edit(title,|d|book.save(d)){
                Ok(())=>self.accept_measure(book,focus,after),
                Err(e)=>self.measure_error(e),
            }
        }else{self.measure_job(title,focus,after,128,move|_,_,_|Ok((book,String::new())));}
    }
    pub(super) fn measure_record(&mut self,mut book:Book,source:Source,mut opts:Analysis,auto:bool){
        let title=self.projects.current.title.clone();
        let label=if auto{"自动计数"}else{"记录测量"};
        let after=if self.measures.dialog.is_some(){After::Show(if auto{Tab::Count}else{Tab::Log})}else{After::Close};
        let mut focus=self.measures.dialog.as_ref().map_or(self.measures.focus,|d|d.focus);
        if auto{focus.count=None;}
        opts.markers=auto;opts.gray=book.columns.iter().copied().any(Column::gray);opts.histogram=book.columns.contains(&Column::Histogram);
        self.measure_job(label,focus,after,192,move|doc,budget,ctx|{
            let summary=if matches!(source,Source::Layer|Source::Selection){
                Some(measure::analyze(doc,source,opts,budget,ctx)?)
            }else{None};
            let notice=if auto{
                let points=summary.ok_or("请选择选区或图层")?.markers;
                let n=points.len();
                book.add_group(points)?;
                let title=format!("自动计数 {}",book.groups.len());book.group_mut().name=title;
                format!("已标记 {n} 个独立区域")
            }else{
                let n=book.record(source,&title,summary.as_ref())?;
                format!("已添加 {n} 条测量记录")
            };
            Ok((book,notice))
        });
    }
    pub(super) fn measure_marker(&mut self,book:Book,marker:Marker,focus:Focus){
        let at=match marker.position(self.editor.doc().dimensions(),&book.scale){Ok(v)=>v,Err(e)=>{self.measure_error(e);return;}};
        let label=at.text.map(|(value,center)|{
            let mut spec=mousedraw_typography::Spec{x:center.x as f32,y:center.y as f32,value,..Default::default()};
            spec.character.color=hex(marker.color);spec.character.size=marker.size as f32;
            spec.paragraph.align=mousedraw_typography::Align::Center;
            self.measure_label(spec)
        });
        self.measure_job("添加比例条",focus,After::Close,192,move|d,budget,ctx|{
            let bar=measure::scale_bar(d,&book.scale,&marker,budget/2,ctx)?;
            if let Some(draw)=label{
                let metric=draw(d,budget/2,ctx)?;
                if metric.missing>0{return Err("标签字体缺字，请更改单位或关闭文字标签".into());}
                if let Some([x,y,w,h])=metric.ink&&(x<0.||y<0.||x+w>d.width as f32||y+h>d.height as f32){
                    return Err("标签超出画布，请减小字号或调整边距".into());
                }
                d.active_mut().link=Some(bar);
                if let Some(line)=d.layer_mut(bar){line.link=Some(bar);}
            }
            Ok((book,"已加入可编辑比例条".into()))
        });
    }
    pub(super) fn poll_measure(&mut self){
        if let Some(result)=self.measures.job.as_mut().and_then(|job|job.ticket.try_take()){
            let job=self.measures.job.take().unwrap();
            let saved=result.and_then(|result|{
                if !job.current(self){return Err("工程、图层或选区已变化，未应用测量结果".into());}
                self.editor.edit(job.label,move|doc|{*doc=result.doc;Ok(())})?;
                self.message=result.notice;self.accept_measure(result.book,job.focus,job.after);
                Ok(())
            });
            if let Err(e)=saved{self.measure_error(e);}
        }
        if let Some(done)=self.measures.outgoing.as_mut().and_then(Ticket::try_take){
            self.measures.outgoing=None;
            match done{
                Ok(file)=>{if self.android{self.requests.push(Request::Share(file));}self.message="测量记录已导出".into();}
                Err(e)=>self.measure_error(e),
            }
        }
    }
    pub(super) fn measure_export(&mut self,rows:Vec<Record>,columns:Vec<Column>,format:Format){
        if self.measures.busy(){return;}
        if rows.is_empty()||columns.is_empty(){self.measure_error("请至少选择一条记录和一个字段".into());return;}
        self.measures.waiting=Some(Export{rows,columns,format});
        self.requests.push(Request::SaveAs{name:format!("MouseDraw-Measurements.{}",format.suffix())});
    }
    pub fn measure_file(&mut self,event:&Event)->bool{
        let Event::SavePath(file)=event else{return false;};
        let Some(data)=self.measures.waiting.take()else{return false;};
        let Some(path)=file.clone()else{return true;};
        match self.resources.queue().and_then(|q|q.submit(Priority::Interactive,24*MIB,move|ctx|{
            measure::write(&path,&data.rows,&data.columns,data.format,ctx)?;Ok(path)
        })){
            Ok(ticket)=>self.measures.outgoing=Some(ticket),
            Err(e)=>self.measure_error(e),
        }
        true
    }
}
