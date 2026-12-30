use super::*;

pub(super) enum Done{
    Played(Box<Playback>,Pause),
    Imported(Book,usize,usize),
    Exported(PathBuf),
    Batch(PathBuf,act::BatchReport),
}
pub(super) struct Task{
    pub(super) label:&'static str,
    pub(super) saving:bool,
    ticket:Ticket<Done>,
}
impl Task{
    pub(super) fn new(label:&'static str,ticket:Ticket<Done>,saving:bool)->Self{Self{label,saving,ticket}}
}
pub(super) struct Player{
    target:Target,
    rows:Vec<u64>,
    pub(super) name:String,
    pub(super) paused:Option<Box<Playback>>,
    pub(super) resume:Option<f64>,
    pub(super) preview:crate::display::Projection,
}

impl Actions{
    pub(super) fn play(&mut self,d:&mut Desk,start:usize,single:bool)->Result<()>{
        if self.recording()||self.busy()||d.gallery.open{return Err("当前不可播放动作".into());}
        if d.edits.modal()||d.filters.modal()||d.selections.busy()||d.paint.busy()||d.editor.drawing(){
            return Err("请先完成正在编辑的内容".into());
        }
        if !d.selection_finish(){return Err(d.message.clone());}
        let recipe=self.book.selected().ok_or("请先选中动作")?.clone();
        let name=recipe.name.clone();
        let rows=d.selected_layers();
        let images=d.catalogue.action_images(&recipe,&d.brushes);
        let mut playback=Playback::new(d.editor.doc().clone(),recipe,colors(d),start,single)?;
        playback.set_images(images);
        playback.set_rows(&rows);
        self.player=Some(Player{target:Target::new(d),rows,name,paused:Some(Box::new(playback)),resume:None,preview:Default::default()});
        self.resume(d,false)
    }
    pub(super) fn resume(&mut self,d:&mut Desk,confirm:bool)->Result<()>{
        let Some(mut player)=self.player.take()else{return Err("动作已停止".into());};
        if !player.target.matches(d)||player.rows!=d.selected_layers(){return Err("工程或图层选择已变化，已取消回放".into());}
        let mut work=player.paused.take().ok_or("不存在待执行的步骤")?;
        let paced=self.book.pace>0;
        let bytes=budget(d);
        let ticket=d.resources.queue()?.submit(Priority::Interactive,bytes,move|ctx|{
            let state=work.advance(ctx,bytes,paced,confirm,false)?;
            ctx.checkpoint()?;
            Ok(Done::Played(work,state))
        })?;
        player.preview=Default::default();
        player.resume=None;
        self.player=Some(player);
        self.task=Some(Task::new("播放动作",ticket,false));
        self.error.clear();
        Ok(())
    }
    fn settle(&mut self,d:&mut Desk,done:Done)->Result<()>{
        match done{
            Done::Played(work,pause)=>{
                let mut player=self.player.take().ok_or("动作已取消")?;
                if !player.target.matches(d)||player.rows!=d.selected_layers(){return Err("原工程或选中图层有变化，保留当前画布".into());}
                match pause{
                    Pause::Complete=>{
                        let rows=work.rows().to_vec();
                        let doc=work.finish()?;
                        let old=if doc.selection.is_none(){d.editor.doc().selection.clone()}else{None};
                        d.editor.edit(&format!("播放动作 · {}",player.name),|before|{*before=doc;Ok(())})?;
                        if old.is_some(){d.shell.last_selection=old;}
                        d.set_action_layers(&rows);
                        d.after_history();
                        self.status(d,format!("已完成「{}」",player.name));
                    }
                    Pause::Prompt|Pause::Delay=>{
                        if pause==Pause::Delay{
                            player.resume=Some(d.now+f64::from(self.book.pace)*0.001);
                            d.context.request_repaint_after(Duration::from_millis(u64::from(self.book.pace)));
                        }
                        player.paused=Some(work);
                        self.player=Some(player);
                    }
                }
            }
            Done::Imported(book,count,disabled)=>{
                self.book=book;self.step=None;self.collapsed=false;self.open=true;
                self.dirty(d);
                if disabled>0{self.status(d,format!("导入 {count} 个动作，已停用 {disabled} 个不兼容步骤"));}
                else{self.status(d,format!("已导入 {count} 个动作"));}
            }
            Done::Exported(path)=>{
                if d.android{d.requests.push(Request::Share(path));}
                self.status(d,if d.android{"动作文件已生成，请选择系统保存位置"}else{"已导出动作"});
            }
            Done::Batch(path,report)=>{
                self.batch.progress=None;
                if d.android{d.requests.push(Request::Share(path));}
                self.status(d,format!("批处理完成，成功 {} / {}",report.succeeded,report.records.len()));
                self.batch.report=Some(report);self.dialog=Some(Dialog::Report);
            }
        }
        Ok(())
    }
    fn failed_job(&mut self,d:&mut Desk,reason:String){
        self.player=None;
        if self.batch.progress.take().is_some(){self.dialog=Some(Dialog::Batch);}
        self.fail(d,reason);
    }
    pub(super) fn poll_job(&mut self,d:&mut Desk){
        if let Some(done)=self.task.as_mut().and_then(|t|t.ticket.try_take()){
            self.task=None;
            if let Err(reason)=done.and_then(|out|self.settle(d,out)){self.failed_job(d,reason);}
            d.context.request_repaint();
        }
        if let Some(time)=self.player.as_ref().and_then(|p|p.resume){
            if d.now>=time{
                if let Err(e)=self.resume(d,false){self.failed_job(d,e);}
            }else{d.context.request_repaint_after(Duration::from_secs_f64((time-d.now).min(1.5)));}
        }
    }
    pub(super) fn cancel_task(&mut self,d:&mut Desk){
        if let Some(t)=self.task.take(){t.ticket.cancel();}
        self.player=None;
        if self.batch.progress.take().is_some(){self.dialog=Some(Dialog::Batch);}
        self.status(d,"已取消，当前工程保持不变");
    }
}
