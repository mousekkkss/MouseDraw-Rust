//! Only the dedicated review button starts an image generation request.
//! The queue and imported project are inert, including when credentials exist.
use super::*;
use previews::Media;
use crate::widgets::icon;

fn modal(ctx:&Context,id:&'static str,w:f32,body:impl FnOnce(&mut Ui)){
    egui::Modal::new(id.into()).show(ctx,|ui|{
        let area=ctx.screen_rect();
        ui.set_width((area.width()-54.).clamp(208.,w));
        theme(ui);
        egui::ScrollArea::vertical().id_salt(id).max_height((area.height()-78.).max(108.)).show(ui,body);
    });
}
impl Room{
    pub(super) fn dialogs(&mut self,d:&mut Desk,b:&mut Book,ctx:&Context){
        if self.check_quit{
            modal(ctx,"generation-close",420.,|ui|{
                ui.heading("精修或图像任务尚未完成");
                let pending=self.jobs.product.as_ref().is_some_and(|p|!p.issue.is_empty());
                if pending{ui.label("返回的图片还未保存，请先从队列另存或置入工程。");}
                else if self.mixer.open(){ui.label("请先完成或放弃本次画笔编辑。");}
                else{ui.label("关闭前需要先完成本机处理。已发送的请求即使停止等待也可能扣费。");}
                ui.horizontal_wrapped(|ui|{
                    if ui.button("继续工作").clicked(){self.check_quit=false;self.closing=None;if pending{self.page=Page::Queue;}}
                    if !pending&&!self.mixer.open()&&ui.button("完成后关闭").clicked(){self.check_quit=false;self.wait_quit=true;}
                });
            });return;
        }
        if self.mixer.open(){self.mixer.ui(d,b,ctx);return;}
        if self.restore{
            modal(ctx,"generation-conflict",460.,|ui|{
                ui.heading("保护未保存的精修草稿");
                if !b.failure.is_empty(){ui.colored_label(ERROR,&b.failure);}
                ui.label("重新载入会放弃本次未保存的精修更改。可先把草稿保存为独立文件。");
                ui.horizontal_wrapped(|ui|{
                    if ui.button("保留草稿").clicked(){self.restore=false;}
                    if b.matches(d)&&ui.button("重试保存").clicked(){b.failure.clear();b.due=d.now;self.restore=false;}
                    if b.project.board.is_some()&&ui.button("另存工作台").clicked(){
                        let res=self.files.save(d,b,true,files::Out::Board);self.tell(res);
                    }
                    if !b.frames(false).is_empty()&&ui.button("另存细化框").clicked(){
                        let res=self.files.save(d,b,false,files::Out::Regions);self.tell(res);
                    }
                    if ui.add_enabled(!self.files.busy(),egui::Button::new("放弃草稿并重载")).clicked(){
                        self.pending_reload=true;self.restore=false;self.scene.release();
                    }
                });
                if !self.error.is_empty(){ui.colored_label(ERROR,&self.error);}
            });return;
        }
        if self.files.overwrite.is_some(){
            modal(ctx,"replace-board",386.,|ui|{
                ui.heading("替换当前工作台？");
                ui.label("原来的底图、精修框和候选将一同替换。绘画图层不会改动。");
                ui.horizontal(|ui|{
                    if ui.button("保留原工作台").clicked(){self.files.cancel();}
                    if primary(ui,"替换",true).clicked(){self.files.replace(b,d.now,&mut self.info);self.scene.release();}
                });
            });return;
        }
        if self.preview.is_some(){
            modal(ctx,"generation-picture",980.,|ui|{
                if let Some((title,bytes))=self.preview.clone(){
                    ui.horizontal(|ui|{
                        if ui.button("返回").clicked(){self.preview=None;}
                        ui.strong(title);
                        if ui.button("另存图片").clicked(){
                            let r=self.files.save(d,b,self.full,files::Out::Picture(bytes.clone()));self.tell(r);
                        }
                    });
                    let (r,_)=ui.allocate_exact_size(vec2(ui.available_width(),(ctx.screen_rect().height()-160.).max(64.)),egui::Sense::hover());
                    self.images.draw(d,ui,r,Media::Data(bytes));
                }
            });return;
        }
        if let Some(id)=self.confirm_remove.clone(){
            modal(ctx,"generation-delete",396.,|ui|{
                ui.heading("删除本机历史记录？");
                ui.label("只会删除历史里的这张图片和参数。已置入的图层与候选会保留。");
                ui.horizontal(|ui|{
                    if ui.button("取消").clicked(){self.confirm_remove=None;}
                    if primary(ui,"删除记录",true).clicked(){
                        let r=self.gallery.remove(d,id);self.tell(r);self.confirm_remove=None;
                    }
                });
            });return;
        }
        if self.services.dialog{self.account(d,b,ctx);return;}
        if self.catalog.open(){self.picker(d,b,ctx);return;}
        if self.jobs.stop_prompt{
            modal(ctx,"stop-image",396.,|ui|{
                ui.heading("停止等待这次请求？");
                ui.label("已提交的任务可能继续执行并扣费。停止后不会自动重试。");
                ui.horizontal(|ui|{
                    if ui.button("继续等待").clicked(){self.jobs.stop_prompt=false;}
                    if ui.button("停止等待").clicked(){self.jobs.stop();}
                });
            });return;
        }
        if self.jobs.review.is_some(){self.review(d,ctx);}
    }
    fn account(&mut self,d:&mut Desk,b:&Book,ctx:&Context){
        let mut close=false;
        let mut action=None;
        let rat=b.local(self.full).rat.is_some();
        let s=&mut self.services;
        modal(ctx,"generation-account",477.,|ui|{
            ui.horizontal(|ui|{
                ui.heading(if rat{"Rat Image AI"}else{"NovelAI 访问令牌"});
                if s.busy(){ui.spinner();}
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{close=icon(ui,Icon::X,"关闭",false,26.).clicked();});
            });
            ui.add_enabled_ui(!s.busy(),|ui|{
                if !rat{
                    ui.label(if s.transient(){"正在使用本次会话的令牌"}else if s.present{"本机已安全保存令牌"}else{"可在 NovelAI 账户中创建持久访问令牌"});
                    d.ime.secret(ui,"novel-vault",&mut s.key,"输入访问令牌",8192);
                    small(ui,"密钥留在设备凭据库中，不写入画稿、导出参数或局域网同步。");
                    ui.horizontal_wrapped(|ui|{
                        if ui.add_enabled(!s.key.is_empty(),egui::Button::new("仅本次使用")).clicked(){action=Some(s.accept(d,false));}
                        if primary(ui,"保存至本机",d.vault.available()&&!s.key.is_empty()).clicked(){action=Some(s.accept(d,true));}
                    });
                    if !d.vault.available(){small(ui,"此设备的安全存储暂不可用，请选仅本次使用。");}
                    if s.present||s.transient(){
                        ui.separator();
                        if let Some(a)=s.account{
                            ui.strong(format!("剩余 {} Anlas{}",a.balance,if a.opus{" · Opus"}else{""}));
                        }
                        ui.horizontal_wrapped(|ui|{
                            if ui.button("从 NovelAI 查询额度").clicked(){action=Some(s.balance(d));}
                            if ui.button(if s.transient(){"清除本次密钥"}else{"删除本机密钥"}).clicked(){s.forget=true;}
                        });
                        if s.forget{
                            ui.horizontal_wrapped(|ui|{
                                ui.label("确定清除这份凭据吗？");
                                if ui.button("取消").clicked(){s.forget=false;}
                                if ui.button("确认清除").clicked(){action=Some(s.forget(d));}
                            });
                        }
                    }
                }else{
                    ui.label("读取已启动服务提供的静态图片工作流、模型和 LoRA。");
                    ui.horizontal(|ui|{
                        ui.label("本机端口");
                        ui.add(egui::TextEdit::singleline(&mut s.port).desired_width(76.).char_limit(5));
                        if ui.button("连接本机").clicked(){action=Some(s.connect(d,false,false));}
                    });
                    ui.horizontal_wrapped(|ui|{
                        if ui.button("连接配对电脑").clicked(){action=Some(s.connect(d,true,false));}
                        if let Some(c)=&s.rat{
                            let paired=c.is_remote();
                            if ui.button("刷新目录").clicked(){action=Some(s.connect(d,paired,true));}
                            if ui.button("断开").clicked(){s.disconnect(d);}
                        }
                    });
                    small(ui,"本机只访问回环地址。配对设备需要在电脑端单独允许共享。服务端可能使用外部提供商。");
                }
            });
            if !s.info.is_empty(){ui.colored_label(MUTED,&s.info);}
            if !self.error.is_empty(){ui.colored_label(ERROR,&self.error);}
            if ui.button("返回工作台").clicked(){close=true;}
        });
        if close{s.dismiss();}
        if let Some(out)=action{self.tell(out);}
    }
    fn review(&mut self,d:&Desk,ctx:&Context){
        let Some(v)=&self.jobs.review else{return;};
        let mut accepted=false;let mut cancel=false;
        let row=&v.row;
        let params=&row.plan.params;
        let rat=params.rat.is_some();
        modal(ctx,"generation-confirmation",555.,|ui|{
            ui.heading(if row.upscale(){"核对远端放大"}else{"核对本次生成"});
            ui.colored_label(PINK,&v.endpoint);
            ui.strong(row.label());
            if !row.upscale(){
                let details=if let Some(s)=&params.rat{
                    format!("{} · {} · {} 步",s.flow,if s.model.is_empty(){"工作流模型"}else{&s.model},s.steps)
                }else{format!("{} · {} · {} 步",params.model,params.sampler,params.steps)};
                small(ui,format!("{} · {} · 种子 {}",params.mode.name(),details,row.plan.seed));
                ui.collapsing("核对发送的提示词",|ui|{
                    ui.label(&params.prompt);small(ui,&params.negative);
                    for (i,c)in params.characters.iter().enumerate(){
                        ui.strong(format!("角色 {}",i+1));ui.label(&c.prompt);small(ui,&c.negative);
                    }
                });
            }
            let media=[("底图",v.source_preview.as_ref()),("蒙版",v.input.mask.as_ref())];
            if v.source_preview.is_none()&&row.refs.is_empty(){ui.label("本次不发送图片");}
            else{
                ui.label(format!("本次发送的图片 · {} 张参考图",row.refs.len()));
                ui.horizontal_wrapped(|ui|{
                    for (pic,data)in media.into_iter().filter_map(|(s,v)|Some((s,v?))).chain(row.refs.iter().map(|r|("参考",&r.data))){
                        let (r,res)=ui.allocate_exact_size(Vec2::splat(87.),egui::Sense::click());
                        self.images.draw(d,ui,r,Media::Data(data.clone()));
                        ui.painter().text(r.left_bottom()+vec2(5.,-4.),egui::Align2::LEFT_BOTTOM,pic,egui::FontId::proportional(12.),Color32::WHITE);
                        if res.clicked(){self.preview=Some((pic.into(),data.clone()));}
                    }
                });
            }
            ui.separator();
            ui.colored_label(if v.enough{PINK}else{ERROR},&v.estimate);
            if !rat{
                if let Some(a)=self.services.account{
                    let left=if let Some(price)=v.price{format!(" · 预估剩余 {}",a.balance.saturating_sub(price.into()))}else{String::new()};
                    ui.label(format!("上次查询余额 {} Anlas{left}",a.balance));
                }else{small(ui,"还没有当前余额。可返回面板查询。");}
                if !v.enough{ui.colored_label(ERROR,"预估用量超过余额");}
                small(ui,"本次操作会向 NovelAI 发送以上内容，可能产生生成和参考编码费用。实际费用以服务端为准。");
            }else{small(ui,"将发送给已连接的 Rat Image 服务。请核对服务端的外部请求和费用设置。");}
            if row.target.key!=d.projects.current.key||row.target.revision!=d.editor.revision(){
                ui.colored_label(ERROR,"画稿或活动工程已变化，发送内容仍来自创建任务时的快照。");
            }
            ui.horizontal_wrapped(|ui|{
                cancel=ui.button("返回队列").clicked();
                accepted=primary(ui,if rat{"确认提交到服务"}else{"确认发送并接受可能的扣费"},v.enough&&!self.services.busy()).clicked();
            });
        });
        if cancel{self.jobs.dismiss();self.page=Page::Queue;}
        else if accepted{
            let r=self.jobs.confirm(d,&self.services);
            if r.is_err(){self.jobs.dismiss();}
            self.tell(r);self.page=Page::Queue;
        }
    }

    pub(super) fn queue(&mut self,d:&mut Desk,b:&mut Book,ui:&mut Ui){
        if let Some((title,fraction))=self.jobs.status(){
            card(ui,"生成中",|ui|{
                ui.label(title);
                if let Some(p)=fraction{ui.add(egui::ProgressBar::new(p).show_percentage());}else{ui.spinner();}
                if ui.button("停止等待").clicked(){self.jobs.stop_prompt=true;}
            });
        }
        if let Some(product)=self.jobs.product.as_ref(){
            let mut action=0;
            let mut at=self.result_index.min(product.images.len().saturating_sub(1));
            let issue=!product.issue.is_empty();
            card(ui,"返回的图片",|ui|{
                if issue{ui.colored_label(ERROR,&product.issue);}
                ui.horizontal_wrapped(|ui|{
                    for (i,img)in product.images.iter().enumerate(){
                        let (r,res)=ui.allocate_exact_size(Vec2::splat(90.),egui::Sense::click());
                        self.images.draw(d,ui,r,Media::Data(img.clone()));
                        if res.clicked(){at=i;}
                        if res.double_clicked(){self.preview=Some((format!("结果 {}",i+1),img.clone()));}
                        if at==i{ui.painter().rect_stroke(r,4,Stroke::new(2.,PINK),egui::StrokeKind::Inside);}
                    }
                });
                if self.jobs.placing.is_some(){ui.spinner();return;}
                ui.horizontal_wrapped(|ui|{
                    if ui.button("另存图片").clicked(){action=1;}
                    if ui.button("作为整图置入").clicked(){action=2;}
                    if product.plan.canvas==d.editor.doc().dimensions()&&ui.button("原位置置入").clicked(){action=3;}
                    if b.project.board.is_some()&&product.target.key==b.key&&product.plan.region.is_some()
                        &&ui.button("加入候选").clicked(){action=4;}
                    if !issue&&ui.button("留在历史中").clicked(){action=5;}
                    if issue&&ui.button("放弃未保存的图片").double_clicked(){action=5;}
                });
                if issue{small(ui,"双击放弃会清除尚未另存的图片。");}
            });
            self.result_index=at;
            let selected=product.images.get(at).cloned();
            let result=match action{
                1 if selected.is_some()=>self.files.save(d,b,self.full,files::Out::Picture(selected.unwrap())),
                2|3=>{
                    if let Some(p)=self.jobs.product.as_mut()&&at<p.images.len(){p.images.swap(0,at);}
                    self.result_index=0;
                    self.jobs.begin_layer(d,true,action==2)
                }
                4=>self.jobs.attach(b,false,d.now),
                5=>{self.jobs.product=None;self.jobs.recently_done=false;Ok(())},
                _=>Ok(())
            };
            if action!=0{self.tell(result);}
        }
        let mut inspect=None;let mut remove=None;let mut reorder=None;let mut inherit=None;
        let n=self.jobs.rows.len();
        ui.strong(format!("待确认任务  {n}"));
        small(ui,"每一项都需单独确认。任务使用创建时的底图和参数，关闭程序会清除未提交的队列。");
        let can=!self.jobs.busy()&&self.jobs.product.is_none()&&!self.services.busy();
        for (i,row)in self.jobs.rows.iter().enumerate(){
            ui.push_id(i,|ui|card(ui,&row.label(),|ui|{
                let rat=row.plan.params.rat.is_some();
                small(ui,format!("{} · {} · 种子 {}",if rat{"Rat Image AI"}else{"NovelAI"},row.plan.params.mode.name(),row.plan.seed));
                if row.target.late(d,b){small(ui,"创建任务后画稿已变化");}
                ui.horizontal_wrapped(|ui|{
                    if primary(ui,"核对",can).clicked(){inspect=Some(i);}
                    if ui.small_button("取参数").clicked(){inherit=Some(row.plan.params.clone());}
                    if i>0&&ui.small_button("上移").clicked(){reorder=Some((i,i-1));}
                    if i+1<n&&ui.small_button("下移").clicked(){reorder=Some((i,i+1));}
                    if ui.small_button("移除").clicked(){remove=Some(i);}
                });
            }));
        }
        if let Some(i)=inspect{
            let result=self.jobs.inspect(d,&self.services,i);
            self.tell(result);
        }
        if let Some(i)=remove{self.jobs.rows.remove(i);}
        if let Some((i,j))=reorder{self.jobs.rows.swap(i,j);}
        if let Some(p)=inherit{self.inherit(b,p,d.now);}
        if !self.jobs.messages.is_empty(){
            ui.separator();ui.strong("最近状态");
            for text in self.jobs.messages.iter().take(10){small(ui,text);}
        }
        if ui.button("查看本机历史").clicked(){self.page=Page::History;}
    }
}
