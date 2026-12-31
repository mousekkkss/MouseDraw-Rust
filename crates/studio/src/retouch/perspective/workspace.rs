use super::*;
use std::{path::PathBuf,time::Duration};

pub(super) enum Task{Capture(vp::Input,bool),Commit,Export(PathBuf)}
pub(super) enum Work{Texture(Texture,bool),Document(Document),File(PathBuf)}
impl Panel{
    pub(super) fn schedule(&mut self,time:f64){
        if let Some(t)=self.ticket.take(){t.cancel()}
        self.debounce=Some(if time>0.{time+0.072}else{0.});
    }
    fn request(&mut self,d:&Desk)->Result<(),String>{
        let doc=d.editor.doc().clone();
        let scene=self.history.edit.scene.clone();
        let settings=self.settings;
        let backdrop=self.backdrop.clone();
        let side=if d.limit_previews(){448}else if d.android{684}else{1032};
        let lut=d.filters.display_lut(&doc);
        let budget=jobs::budget(d).min(108<<20);
        self.ticket=Some(d.resources.queue()?.submit(Priority::Interactive,budget,move|ctx|{
            let ([w,h],pixels,cache)=vp::preview_cached(&doc,&scene,settings,side,budget,backdrop,ctx)?;
            let mut bytes=Vec::with_capacity(pixels.len()*4);
            for p in pixels{bytes.extend_from_slice(&rgba8(icc::lookup(lut.as_ref(),p)));}
            ctx.checkpoint()?;
            Ok((egui::ColorImage::from_rgba_unmultiplied([w as usize,h as usize],&bytes),scene.art.is_empty(),cache))
        })?);
        Ok(())
    }
    pub(super) fn submit(&mut self,d:&Desk,task:Task)->Result<(),String>{
        if !self.stamp.valid(d){return Err("工程已更改，请重新进入消失点".into())}
        if self.blocked(){return Err("请等待当前操作结束".into())}
        if self.gesture.is_some(){return Err("请先完成拖动或绘制".into())}
        if !self.pending.is_empty(){return Err("请完成当前平面的四角，或按 Esc 清除未完成的平面".into())}
        let doc=d.editor.doc().clone();
        let scene=self.history.edit.scene.clone();
        let (options,ruler,trim,format,side)=(self.settings,self.ruler,self.trim,self.format,self.side);
        let budget=jobs::budget(d);
        let note=match task{Task::Capture(_,_)=>"正在取样",Task::Commit=>"正在投影到原图",Task::Export(_)=>"正在导出平面数据"};
        if let Some(t)=self.ticket.take(){t.cancel();self.debounce=Some(0.);}
        self.task=Some(d.resources.queue()?.submit(Priority::Interactive,budget,move|ctx|{
            ctx.checkpoint()?;
            match task{
                Task::Capture(input,copy)=>Ok(Work::Texture(Texture::capture(&doc,input,trim,ctx)?,copy)),
                Task::Commit=>{
                    let mut out=vp::apply(&doc,&scene,options,budget,ctx)?;
                    if ruler{file::add_ruler(&mut out,scene.book.current().ok_or("请选择一个平面")?)?;}
                    ctx.checkpoint()?;
                    Ok(Work::Document(out))
                }
                Task::Export(path)=>{
                    let path=file::write_new(path,format,ctx,|file|vp::export(file,&doc,&scene,options,format,side,budget,ctx))?;
                    Ok(Work::File(path))
                }
            }
        })?);
        self.notice=note.into();self.warning.clear();Ok(())
    }
    fn receive(&mut self,d:&mut Desk,work:Work)->Result<(),String>{
        match work{
            Work::Texture(t,true)=>{
                self.copied=Some(t);self.source=SourceChoice::Copied;self.notice="已拷贝平面图像，可粘贴到其他平面".into();
            }
            Work::Texture(t,false)=>{
                let mut edit=self.history.edit.clone();edit.add_stamp(t,self.fit)?;
                self.change(edit,None,d);self.select(Tool::Paste);
            }
            Work::Document(next)=>{
                d.editor.edit("消失点",move|doc|{*doc=next;Ok(())})?;
                d.after_history();d.message.clear();self.closed=true;
            }
            Work::File(path)=>{
                if d.android{d.requests.push(crate::Request::Share(path));}
                self.notice=format!("已导出 {}",self.format.suffix().to_ascii_uppercase());
            }
        }
        Ok(())
    }
    pub(super) fn poll(&mut self,d:&mut Desk){
        if !self.stamp.valid(d){self.cancel();d.message="画布已变化，消失点草稿未写回".into();return}
        if let Some(t)=&mut self.task{
            if let Some(r)=t.try_take(){
                self.task=None;self.notice.clear();
                if let Err(e)=r.and_then(|v|self.receive(d,v)){self.warning=e}
                d.context.request_repaint();
            }
            return
        }
        if let Some(when)=self.debounce{
            if when<=d.now{
                self.debounce=None;
                if let Err(e)=self.request(d){self.warning=e}
            }else{d.context.request_repaint_after(Duration::from_secs_f64((when-d.now).min(0.1)));}
        }
        if let Some(r)=self.ticket.as_mut().and_then(Ticket::try_take){
            self.ticket=None;
            match r{
                Ok((image,original,cache))=>{
                    self.backdrop=Some(cache);
                    if let Some(t)=&mut self.preview&&self.original.as_ref().is_none_or(|o|o.id()!=t.id()){
                        t.set(image,egui::TextureOptions::LINEAR)
                    }else{self.preview=Some(d.context.load_texture("消失点预览",image,egui::TextureOptions::LINEAR))}
                    if original{self.original=self.preview.clone();}
                }
                Err(e)=>self.warning=e,
            }
            d.context.request_repaint();
        }
    }
    pub(super) fn acquire(&mut self,d:&Desk,choice:SourceChoice,copy:bool)->Result<(),String>{
        let input=match choice{
            SourceChoice::Clipboard=>{
                let t=d.edits.clipboard().ok_or("请先拷贝图像")?;
                vp::Input::Pixels("剪贴板".into(),t.pixels.clone(),t.size)
            }
            SourceChoice::Merged=>vp::Input::Merged,
            SourceChoice::Layer(id)=>vp::Input::Layer(id),
            SourceChoice::Selection=>vp::Input::Selection,
            SourceChoice::Marquee=>self.history.edit.source()?,
            SourceChoice::Pattern=>{
                let pattern=d.current_pattern().ok_or("请先从素材库选取图案")?;
                vp::Input::Pixels(pattern.name,pattern.pixels,[pattern.width,pattern.height])
            }
            SourceChoice::Copied=>{
                let t=self.copied.clone().ok_or("请先拷贝平面图像")?;
                return self.receive_copy(d,t)
            }
        };
        if !copy{self.history.edit.editable()?;}
        self.submit(d,Task::Capture(input,copy))
    }
    pub(super) fn receive_copy(&mut self,d:&Desk,t:Texture)->Result<(),String>{
        let mut edit=self.history.edit.clone();edit.add_stamp(t,self.fit)?;
        self.change(edit,None,d);self.select(Tool::Paste);Ok(())
    }
    pub(super) fn copy(&mut self,d:&Desk)->Result<(),String>{
        if self.history.edit.area.is_some(){return self.acquire(d,SourceChoice::Marquee,true)}
        if let Some(t)=self.history.edit.selected.and_then(|i|self.history.edit.scene.paste(i)){
            self.copied=Some(t.texture.clone());self.source=SourceChoice::Copied;self.notice="已拷贝贴图来源".into();return Ok(())
        }
        let p=self.history.edit.plane()?.clone();
        self.submit(d,Task::Capture(vp::Input::Surface(Box::new(p),Area::full()),true))
    }
}
