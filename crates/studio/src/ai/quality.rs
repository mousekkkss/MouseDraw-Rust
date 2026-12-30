//! High-resolution jobs take a read-only snapshot. The user decides whether
//! to save the result, keep a new candidate, or start a new board from it.
use super::*;
use super::controls::{slider,option};
use mousedraw_detail::{hd,matte};
use std::sync::atomic::{AtomicU32,Ordering};

#[derive(Clone,Copy,Default,PartialEq,Eq)]
enum Target{#[default] Composite,Base,Candidate}
struct Prepared{
    key:u64,serial:u64,id:Option<String>,candidate:Option<Candidate>,settings:Value,
    image:Bytes,size:[u32;2],note:String,
}
#[derive(Default)]
pub(super) struct Panel{
    target:Target,settings:hd::Settings,mask:matte::Options,
    progress:Arc<AtomicU32>,job:Option<Ticket<Prepared>>,
    done:Option<Prepared>,error:String,
}
fn input(board:&Board,target:Target,current:Option<&Candidate>,depth:Depth,max:usize,ctx:&Work)->Result<Plane>{
    match target{
        Target::Base=>fusion::base_plane(board,max,ctx),
        Target::Composite=>{
            let scene=fusion::Scene::prepare(board,None,depth,max,ctx)?;
            scene.render(fusion::View::full(board.size),max.saturating_sub(scene.bytes()),ctx)
        }
        Target::Candidate=>{
            let c=current.ok_or("请选择一份候选")?;
            let size=mousedraw_refine::image_info_with_context(&c.data,ctx)?.size;
            Plane::decode(&c.data,generation::whole(size),max,ctx)
        }
    }
}
impl Panel{
    pub fn busy(&self)->bool{self.job.is_some()}
    pub fn cancel(&mut self){
        if let Some(task)=self.job.take(){task.cancel();}
    }
    pub fn tick(&mut self,d:&Desk,b:&mut Book,info:&mut String)->Result<()>{
        if let Some(task)=&mut self.job{
            if let Some(out)=task.try_take(){
                self.job=None;
                let prepared=match out{Ok(v)=>v,Err(e)=>{self.error=e;return Ok(());}};
                if b.key!=prepared.key{return Err("工作台已切换，未自动应用高清结果".into());}
                *info=format!("已完成 {} × {} 高清预览",prepared.size[0],prepared.size[1]);
                self.done=Some(prepared);
            }else{d.context.request_repaint_after(Duration::from_millis(110));}
        }
        Ok(())
    }
    fn start(&mut self,d:&Desk,b:&Book,files:&files::Files,matting:bool)->Result<()>{
        if self.busy(){return Err("已有本机任务".into());}
        let board=b.board()?.clone();
        let key=b.key;let serial=b.serial;
        let target=self.target;
        let candidate=b.frame(true).and_then(Frame::current).cloned();
        if target==Target::Candidate&&candidate.is_none(){return Err("请选择一份候选".into());}
        let id=b.frame(true).map(|f|f.id.clone());
        let hd=self.settings.normalized();let mask=self.mask.normalized();
        let model=files.model.clone();
        let manual=files.subject.clone();
        let tablet=d.android;
        let max=work_limit(d);
        let depth=d.editor.doc().depth;
        self.error.clear();
        let progress=Arc::new(AtomicU32::new(0));self.progress=progress.clone();
        let allow=d.gpu_enabled&&!d.low_memory()&&d.resources.limits.accelerated;
        self.job=Some(d.resources.queue()?.submit(Priority::Background,max,move|ctx|{
            let report=|v:f32|progress.store((v.clamp(0.,1.)*1000.)as u32,Ordering::Relaxed);
            let src=input(&board,target,candidate.as_ref(),depth,max,ctx)?;
            let cap=max.saturating_sub(src.bytes());
            let mut note=String::new();
            let (out,settings)=if matting{
                let mut basis=None;
                let mut remain=cap;
                if let Some(bytes)=&manual{
                    let supplied=Plane::decode(bytes,src.area,remain,ctx)?;
                    let plane=matte::coverage(&supplied,remain.saturating_sub(supplied.bytes()),ctx)?;
                    remain=remain.saturating_sub(plane.bytes());basis=Some(plane);
                }
                let mut original=None;
                if target==Target::Candidate&&let Some(ref version)=candidate{
                    let base=fusion::base_plane(&board,remain,ctx)?;
                    let mut crop=base.crop(version.area,remain.saturating_sub(base.bytes()),ctx)?;
                    drop(base);
                    crop.area=generation::whole(crop.size());
                    remain=remain.saturating_sub(crop.bytes());original=Some(crop);
                }
                let refs=matte::References{mask:basis.as_ref(),..Default::default()};
                let options=if manual.is_some(){matte::Options{source:matte::Source::Mask,..mask}}else{mask};
                let result=matte::render_progress(original.as_ref().unwrap_or(&src),&src,refs,&options,depth,remain,ctx,report)?;
                note.push_str("本机主体与透明边缘");
                (result,json!({"matte":options}))
            }else{
                let mut local=None;
                if let Some(bytes)=model&&matches!(hd.model,hd::Model::Anime|hd::Model::Bold){
                    if allow{match hd::Local::open(&bytes,cap,ctx){
                        Ok(v)=>local=Some(v),Err(e)=>{note=e;ctx.checkpoint()?;}
                    }}else{note="设备当前不允许 GPU 推理".into();}
                }
                let out=hd::render_with(&src,&hd,tablet,depth,cap,ctx,local.as_ref(),report)?;
                if let Some(reason)=out.fallback{note.push_str(&format!("  {reason}"));}
                note=format!("{} · {} 块  {note}",out.engine.label(),out.tiles);
                (out.image,json!({"hd":hd}))
            };
            let size=out.size();drop(src);
            let image=out.png(depth,max.saturating_sub(out.bytes()),ctx)?;
            ctx.checkpoint()?;
            Ok(Prepared{key,serial,id,candidate:if target==Target::Candidate{candidate}else{None},settings,image,size,note})
        })?);
        Ok(())
    }
    fn controls(&mut self,ui:&mut Ui,size:[u32;2],tablet:bool){
        use hd::{Alpha,Model,Style,Stripe,Precision,Size};
        let s=&mut self.settings;
        option(ui,"尺寸",&mut s.size,&[Size::Balanced,Size::X1,Size::X15,Size::X2,Size::X3,Size::X4,Size::Long,Size::Scale],|m|match m{
            Size::Balanced=>"平衡",Size::X1=>"原尺寸",Size::X15=>"1.5 倍",Size::X2=>"2 倍",Size::X3=>"3 倍",
            Size::X4=>"4 倍",Size::Long=>"指定长边",Size::Scale=>"自定义比例"
        });
        if s.size==Size::Scale{slider(ui,"倍率",&mut s.scale,1.0..=4.0);}
        if s.size==Size::Long{slider(ui,"长边",&mut s.long_side,256..=12288);}
        if self.target!=Target::Candidate&&let Ok(p)=hd::plan(size,s,tablet){
            small(ui,format!("{} × {}  →  {} × {}{}",size[0],size[1],p.size[0],p.size[1],if p.limited{" · 已按设备限制调整"}else{""}));
        }
        option(ui,"方法",&mut s.model,&[Model::Faithful,Model::Anime,Model::Bold,Model::Lite,Model::None],|m|match m{
            Model::Faithful=>"忠实还原",Model::Anime=>"插画模型",Model::Bold=>"加强轮廓",Model::Lite=>"轻量",Model::None=>"仅重采样"
        });
        let mut style=s.style;
        option(ui,"风格",&mut style,&[Style::Smooth,Style::Crisp,Style::Ink,Style::Soft,Style::Custom],|m|match m{
            Style::Smooth=>"平滑",Style::Crisp=>"锐利",Style::Ink=>"线稿",Style::Soft=>"柔和",Style::Custom=>"自定义"
        });
        if style!=s.style{s.apply_style(style);}
        ui.collapsing("精度与细节",|ui|{
            slider(ui,"抗锯齿",&mut s.aa,0..=4);
            slider(ui,"锐化",&mut s.sharpen,0..=100);
            slider(ui,"线稿保护",&mut s.ink,0..=100);
            slider(ui,"线条宽度",&mut s.line_width,-100..=100);
            slider(ui,"线条浓度",&mut s.line_dark,0..=200);
            slider(ui,"纹理",&mut s.texture,-100..=100);
            option(ui,"去条纹",&mut s.destripe,&[Stripe::Off,Stripe::Light,Stripe::Standard,Stripe::Strong],|v|match v{
                Stripe::Off=>"关",Stripe::Light=>"轻",Stripe::Standard=>"标准",Stripe::Strong=>"强"
            });
            option(ui,"精度",&mut s.precision,&[Precision::Fast,Precision::Exact],|v|if v==Precision::Exact{"精确"}else{"快速"});
            option(ui,"透明通道",&mut s.alpha,&[Alpha::Protect,Alpha::Smooth,Alpha::Pixel],|v|match v{
                Alpha::Protect=>"保护",Alpha::Smooth=>"平滑",Alpha::Pixel=>"像素"
            });
            ui.checkbox(&mut s.color_fix,"保持原色");
        });
        *s=s.normalized();
    }
    fn matte(&mut self,ui:&mut Ui){
        use matte::{Source,Outline};
        let m=&mut self.mask;
        option(ui,"来源",&mut m.source,&[Source::Auto,Source::Alpha,Source::Subject],|s|match s{
            Source::Subject=>"本机主体分析",Source::Alpha=>"原透明通道",_=>"自动"
        });
        option(ui,"边缘",&mut m.outline,&[Outline::Auto,Outline::Source,Outline::Result],|s|match s{
            Outline::Auto=>"自动",Outline::Source=>"原图",Outline::Result=>"结果"
        });
        slider(ui,"边缘范围",&mut m.reach,0.0..=4.);
        slider(ui,"收缩",&mut m.choke,-4.0..=4.);
        ui.checkbox(&mut m.decontaminate,"清除背景杂色");
        ui.checkbox(&mut m.colour_only,"仅修正边缘颜色");
        ui.horizontal_wrapped(|ui|{ui.checkbox(&mut m.strands,"保留发丝");ui.checkbox(&mut m.holes,"保留孔洞");});
    }
}
impl Room{
    pub(super) fn quality_ui(&mut self,d:&mut Desk,b:&mut Book,ui:&mut Ui){
        let size=b.size(d,true);
        let mut start=None;
        if let Some(p)=&self.quality.done{
            let mut action=0;
            card(ui,"处理结果",|ui|{
                let (r,res)=ui.allocate_exact_size(vec2(ui.available_width(),149.),egui::Sense::click());
                self.images.draw(d,ui,r,previews::Media::Data(p.image.clone()));
                if res.clicked(){self.preview=Some(("高清预览".into(),p.image.clone()));}
                small(ui,format!("{} × {} · {}",p.size[0],p.size[1],p.note));
                ui.horizontal_wrapped(|ui|{
                    if ui.button("另存 PNG").clicked(){action=1;}
                    if p.key==b.key&&p.candidate.is_some()&&ui.button("加入候选").clicked(){action=2;}
                    if ui.button("作为新底图").clicked(){action=3;}
                    if ui.button("清除预览").clicked(){action=4;}
                });
            });
            if action!=0{
                let res=(||{
                    match action{
                        1=>self.files.save(d,b,true,files::Out::Picture(p.image.clone()))?,
                        2=>{
                            let src=p.candidate.as_ref().ok_or(CHANGED)?;
                            if p.serial!=b.serial||p.id.as_deref()!=b.frame(true).map(|f|f.id.as_str()){return Err(CHANGED.into());}
                            let mut f=b.frame(true).unwrap().clone();
                            let mut c=Candidate::new(p.image.clone(),src.area);
                            c.source="local".into();c.params=src.params.clone();c.extra["enhancement"]=p.settings.clone();
                            f.push(c)?;
                            b.remember();*b.frame_mut(true).unwrap()=f;b.invalidate();b.touch(d.now);
                            self.page=Page::Boxes;
                        }
                        3=>{
                            let mut board=Board::new(p.size);board.source=Some(p.image.clone());board.source_size=Some(p.size);
                            board.settings=b.board_params.value()?;
                            board.settings["enhancement"]=p.settings.clone();
                            board.boxes=regions::grid(p.size,1,1);
                            self.files.overwrite=Some((board,"已从处理结果创建新底图".into()));
                        }
                        _=>{}
                    }
                    Ok(())
                })();
                if action==4||action==2&&res.is_ok(){self.quality.done=None;}
                self.tell(res);
            }
        }
        if !self.quality.error.is_empty(){ui.colored_label(ERROR,&self.quality.error);}
        if self.quality.busy(){
            let p=self.quality.progress.load(Ordering::Relaxed)as f32*0.001;
            ui.add(egui::ProgressBar::new(p).show_percentage());
            if ui.button("取消本机任务").clicked(){self.quality.cancel();}
            return;
        }
        card(ui,"本机高清",|ui|{
            option(ui,"处理对象",&mut self.quality.target,&[Target::Composite,Target::Base,Target::Candidate],|v|match v{
                Target::Composite=>"完整合成",Target::Base=>"原底图",Target::Candidate=>"当前候选"
            });
            self.quality.controls(ui,size,d.android);
            if matches!(self.quality.settings.model,hd::Model::Anime|hd::Model::Bold){
                if ui.button("选择本机 ONNX 权重").clicked(){let res=self.files.open(d,b,true,files::In::Model);self.tell(res);}
                if self.files.model.is_some(){
                    if ui.button("移除本次模型").clicked(){self.files.model=None;}
                }else{small(ui,"未加载兼容权重时使用本机边缘重构。");}
            }
            if primary(ui,"开始本机高清",true).clicked(){start=Some(false);}
        });
        card(ui,"透明背景与边缘",|ui|{
            self.quality.matte(ui);
            if ui.button("选择主体蒙版").clicked(){let res=self.files.open(d,b,true,files::In::Subject);self.tell(res);}
            if self.files.subject.is_some()&&ui.button("移除所选蒙版").clicked(){self.files.subject=None;}
            if primary(ui,"预览边缘处理",true).clicked(){start=Some(true);}
        });
        if let Some(matting)=start{
            let result=self.quality.start(d,b,&self.files,matting);self.tell(result);
        }
        if b.board_params.rat.is_none()&&let Some(c)=b.frame(true).and_then(Frame::current).map(|v|v.data.clone()){
            ui.separator();
            if ui.button("核对 NovelAI 远端放大").clicked(){self.submit(d,b,false,false,Some(c));}
            small(ui,"会发送当前候选并可能扣费，提交前需再次确认。");
        }
    }
}
