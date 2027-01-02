use super::*;
use crate::{
    Request,
    dock::chrome::{center, glyph, label},
    widgets::{color, icon, stroke_diamond},
};
use egui::{Color32 as C, Frame, Margin, Rect, RichText, Sense, Stroke, TextEdit, Ui, pos2, vec2};
use lucide_icons::Icon;
const RED: C = C::from_rgb(163, 22, 42);

fn action(ui: &mut Ui, text: &str, allowed: bool, primary: bool) -> bool {
    let mut b = egui::Button::new(text).min_size(vec2(73., 32.));
    if primary {
        b = b.fill(RED);
        if allowed {
            b = egui::Button::new(RichText::new(text).color(C::WHITE))
                .fill(RED)
                .min_size(vec2(78., 32.));
        }
    }
    ui.add_enabled(allowed, b).clicked()
}
fn qr(ui: &mut Ui, code: &qrcode::QrCode) {
    let cells = code.width();
    let unit = ((164. * ui.ctx().pixels_per_point() / (cells + 8) as f32)
        .floor()
        .max(1.))
        / ui.ctx().pixels_per_point();
    let size = unit * (cells + 8) as f32;
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 4., C::WHITE);
    for y in 0..cells {
        let mut x = 0;
        while x < cells {
            if code[(x, y)] != qrcode::Color::Dark {
                x += 1;
                continue;
            }
            let first = x;
            while x < cells && code[(x, y)] == qrcode::Color::Dark {
                x += 1;
            }
            let at = rect.min + vec2((first + 4) as f32, (y + 4) as f32) * unit;
            painter.rect_filled(
                Rect::from_min_size(at, vec2(unit * (x - first) as f32, unit)),
                0.,
                C::BLACK,
            );
        }
    }
}
fn card(ui: &Ui) -> Frame {
    let c = color(ui);
    Frame::new()
        .fill(c.mist)
        .stroke(Stroke::new(1., c.edge))
        .corner_radius(6.)
        .inner_margin(13)
}

impl Desk {
    fn policy_row(&mut self, ui: &mut Ui, enabled: bool) {
        let old = self.lan.policy;
        ui.horizontal(|ui| {
            ui.strong("工程同步");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if action(ui, "立即同步", enabled, true) {
                    self.lan.command(Cmd::Sync);
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            for (mode, title) in [
                (Mode::Once, "连接时一次"),
                (Mode::Manual, "手动"),
                (Mode::Interval, "定时同步"),
                (Mode::Stroke, "每笔结束"),
                (Mode::Live, "实时协作"),
            ] {
                ui.selectable_value(&mut self.lan.policy.mode, mode, title);
            }
        });
        if self.lan.policy.mode == Mode::Interval {
            ui.horizontal(|ui| {
                let k = if self.lan.minutes { 60 } else { 1 };
                let mut v = self.lan.policy.seconds / k;
                ui.label("每");
                if ui
                    .add(egui::DragValue::new(&mut v).range(1..=86400 / k))
                    .changed()
                {
                    self.lan.policy.seconds = v * k;
                }
                if ui
                    .selectable_value(&mut self.lan.minutes, false, "秒")
                    .clicked()
                {
                    self.lan.policy.seconds = v;
                }
                if ui
                    .selectable_value(&mut self.lan.minutes, true, "分钟")
                    .clicked()
                {
                    self.lan.policy.seconds = (v * 60).min(86400);
                }
                ui.label("核对更改");
            });
        }
        if old != self.lan.policy
            && self.lan.active()
            && !self.lan.command(Cmd::Policy(self.lan.policy))
        {
            self.lan.policy = old;
        }
        ui.weak(match self.lan.policy.mode {
            Mode::Once => "连接时接收工程。之后可在本机独立绘画，按需立即同步。",
            Mode::Manual => "首次连接后，点击立即同步以交换修改。",
            Mode::Interval => "定时交换已提交的修改。网络中断时可在本机继续画。",
            Mode::Stroke => "每次抬笔后交换完整笔迹和图层修改。",
            Mode::Live => {
                "实时显示其他设备的笔尖。以电脑确认的顺序合并笔迹，不同位置的修改可以共存。"
            }
        });
    }
    fn host_card(&mut self, ui: &mut Ui, started: bool) {
        card(ui).show(ui,|ui|{
            ui.set_width(ui.available_width());
            ui.horizontal(|ui|{
                let (r,_)=ui.allocate_exact_size(vec2(28.,33.),Sense::hover());
                glyph(ui,r,Icon::MonitorSmartphone,26.,color(ui).sub);
                ui.strong("Windows 工作台");
                if !started && icon(ui,Icon::RefreshCw,"刷新电脑地址",false,30.).clicked(){self.lookup_routes();}
                if !started {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                        if action(ui,"开启共享",self.lan.route.is_some(),true)
                            && let Err(e)=self.start_lan(true){self.lan.hint=e;}
                    });
                }
            });
            if !started {
                ui.horizontal_wrapped(|ui|{
                    ui.label("网卡");
                    let selected=self.lan.route.map_or_else(||"请选择".to_string(),|ip|ip.to_string());
                    egui::ComboBox::from_id_salt("net-card").selected_text(selected).width(212.).show_ui(ui,|ui|{
                        for &ip in &self.lan.local {ui.selectable_value(&mut self.lan.route,Some(ip),ip.to_string());}
                    });
                    if self.lan.scan.is_some(){ui.spinner();}
                });
                if self.lan.route.is_some_and(|p|p.is_loopback()){ui.weak("环回地址仅可供本机连接。平板配对请选 Wi-Fi 或有线网络。");}
                ui.label(format!("当前工程　{}",self.projects.current.title));
                ui.weak("允许持有邀请的设备读取和编辑整个工程，包括隐藏图层和内嵌附件。请在可信的局域网使用。");
            } else if !self.lan.invitation.is_empty() {
                ui.horizontal_wrapped(|ui|{
                    if action(ui,if self.lan.show_code{"收起配对码"}else{"显示配对码"},true,false){
                        self.lan.show_code=!self.lan.show_code;
                        self.lan.code=if self.lan.show_code{ qrcode::QrCode::new(self.lan.invitation.as_bytes()).ok()}else{None};
                    }
                    if action(ui,"复制配对信息",true,false){
                        self.requests.push(Request::Copy(self.lan.invitation.to_string()));
                        self.lan.hint="已复制，配对后请清除系统剪贴板中的邀请".into();
                    }
                });
                if self.lan.show_code{
                    ui.horizontal_wrapped(|ui|{
                        if let Some(code)=&self.lan.code{qr(ui,code);}
                        let mut parts=self.lan.invitation.split('|').skip(1);
                        if let (Some(addr),Some(code))=(parts.next(),parts.next()){
                            ui.vertical(|ui|{
                                ui.label("平板上点击「扫描配对码」");
                                ui.weak("电脑地址与端口");
                                ui.monospace(addr);
                                ui.weak("手动配对码");
                                for row in code.as_bytes().chunks(22){
                                    if let Ok(text)=std::str::from_utf8(row){ui.monospace(text);}
                                }
                            });
                        }
                    });
                }
                ui.weak("邀请仅本次有效，可供多台平板使用。请勿转发给他人。误传时停止共享并重新开启。");
            }
        });
    }
    fn join_card(&mut self, ui: &mut Ui) {
        card(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.strong("连接电脑");
            ui.weak("请与电脑连接到同一局域网，在电脑的「局域网同步」中开启共享。");
            ui.horizontal_wrapped(|ui| {
                if self.android && action(ui, "扫描配对码", !self.lan.camera, true) {
                    self.lan.camera = true;
                    self.requests.push(Request::ScanPairing);
                }
                if action(ui, "粘贴配对信息", true, false) {
                    self.lan.paste = true;
                    self.requests.push(Request::Paste);
                }
            });
            ui.label("电脑地址与端口");
            let address = ui.add(
                TextEdit::singleline(&mut self.lan.address)
                    .char_limit(96)
                    .desired_width(f32::INFINITY)
                    .hint_text("192.168.1.8:46321"),
            );
            crate::ime::reveal_row(ui, &address);
            ui.label("配对码");
            self.ime.secret(ui, "lan-pairing", &mut self.lan.key, "电脑本次生成的配对码", 70);
            if self.lan.address.starts_with("[fe80:") {
                if ui.button("选择本机 IPv6 网卡").clicked() {
                    self.lookup_routes();
                }
                for &ip in self
                    .lan
                    .local
                    .iter()
                    .filter(|p| matches!(p,IpAddr::V6(v) if v.is_unicast_link_local()))
                {
                    ui.selectable_value(&mut self.lan.ipv6, Some(ip), ip.to_string());
                }
            }
            if action(
                ui,
                "连接并同步",
                !self.lan.address.is_empty() && !self.lan.key.is_empty(),
                true,
            ) && let Err(e) = self.start_lan(false)
            {
                self.lan.hint = e;
            }
            ui.weak("首次同步会新建独立工程。断开后，已保存的本机副本仍可使用。");
        });
    }
    fn peers_panel(&mut self, ui: &mut Ui, status: &Status, host: bool) {
        let stats = status.stats;
        let mut personal = self.lan.personal;
        if ui
            .checkbox(&mut personal, "单人跨端　允许撤销从其他设备收到的更改")
            .changed()
            && self.lan.command(Cmd::Personal(personal))
        {
            self.lan.personal = personal;
        }
        if personal {
            ui.weak("仅在所有设备均由你使用时开启。新收到的一批修改会作为一次可撤销操作。");
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("在线设备  {}", status.connected));
            ui.label(format!(
                "修订 {}    待同步 {}    撤销 {}",
                stats.revision, stats.pending, status.history[0]
            ));
            if let Some(t) = status.latency {
                ui.label(format!("往返 {t} ms"));
            }
        });
        if status.congested {
            ui.weak("当前网络拥堵，待确认操作保留在队列中。");
        }
        self.handoff_panel(ui, status, host);
        if host {
            for &id in &status.devices {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("设备 {id}    已连接"));
                    if let Some((_, p)) = status.device_policies.iter().find(|(peer, _)| *peer == id) {
                        ui.weak(match p.mode {
                            Mode::Manual => "手动".to_owned(),
                            Mode::Once => "连接时一次".to_owned(),
                            Mode::Interval => format!("每 {} 秒", p.seconds),
                            Mode::Stroke => "每笔结束".to_owned(),
                            Mode::Live => "实时协作".to_owned(),
                        });
                    }
                    if ui.button("断开").clicked() {
                        self.lan.command(Cmd::Kick(id));
                    }
                    if status.rat.peer==Some(id){
                        if action(ui,"停止共享 Rat",true,false){
                            self.lan.rat_revoke(id);
                        }
                    }else if self.lan.rat_port().is_some()&&status.rat.eligible.contains(&id)
                        &&action(ui,"共享 Rat 目录",status.rat.peer.is_none(),false){
                        self.lan.rat_offer(id);
                    }
                });
            }
            if let Some(port)=self.lan.rat_port()&&!status.rat.eligible.is_empty(){
                ui.weak(format!("Rat · 本机端口 {port}　一次只向一台设备共享模型列表和预览。每次生图需电脑另行确认。"));
            }
            if let Some(peer)=status.rat.peer{
                self.rat_review(ui,peer,&status.rat);
            }
        }else if status.rat.peer.is_some(){
            ui.weak("电脑已开放 Rat 图片服务。可在 AI 工作台选用，提交后请在电脑端核对费用。");
        }
        if let Some(why) = &status.conflict {
            ui.colored_label(color(ui).accent, why);
            if status.local_conflict {
                if !host && ui.button("重新合并").clicked() {
                    self.lan.command(Cmd::Retry);
                }
                if ui.button("保留本机原稿并采用电脑版本…").clicked() {
                    self.lan.confirm_fork = true;
                }
                if self.lan.confirm_fork {
                    ui.label("原稿将另存为独立工程。共享画布会切回电脑已确认的内容。");
                    ui.horizontal(|ui| {
                        if ui.button("取消").clicked() {
                            self.lan.confirm_fork = false;
                        }
                        if ui.button("保留并切换").clicked() && self.lan.command(Cmd::Fork) {
                            self.lan.confirm_fork = false;
                        }
                    });
                }
            } else {
                ui.label("请在发生冲突的设备上处理原稿。");
            }
        }
        ui.horizontal_wrapped(|ui| {
            if !status.online && !host && ui.button("立即重连").clicked() {
                self.lan.command(Cmd::Reconnect);
            }
            if status.connected > 0 && ui.button("重新对账").clicked() {
                self.lan.command(Cmd::Repair);
            }
            if self
                .lan
                .key()
                .is_some_and(|key| key != self.projects.current.key)
                && ui.button("返回共享工程").clicked()
            {
                self.choose_tab(self.lan.key().unwrap());
            }
            if ui
                .button(if host {
                    "停止共享…"
                } else {
                    "断开连接…"
                })
                .clicked()
            {
                self.lan.stop_confirm = true;
            }
        });
        if self.lan.stop_confirm {
            ui.weak("将停止同步，未上传的修改保留在本机工程。当前邀请停止共享后失效。");
            ui.horizontal(|ui| {
                if ui.button("继续协作").clicked() {
                    self.lan.stop_confirm = false;
                    self.lan.closing = None;
                }
                let title = if self.lan.closing.is_some() {
                    "断开并继续关闭"
                } else {
                    "确认断开"
                };
                if action(ui, title, true, true) {
                    let close = self.lan.closing.take();
                    self.end_sharing();
                    self.lan.hint = "已断开".into();
                    if let Some(all) = close {
                        self.lan.hide();
                        self.prompt_close(all);
                    }
                }
            });
        }
        ui.collapsing("同步详情", |ui| {
            ui.label(format!(
                "已发 {:.2} MiB    已收 {:.2} MiB    队列 {:.2} MiB",
                status.sent as f64 / 1048576.,
                status.received as f64 / 1048576.,
                stats.queued_bytes as f64 / 1048576.
            ));
            ui.label(format!(
                "去重 {}    重传与对账 {}    修复 {}    冲突 {}",
                stats.duplicates, stats.retries, stats.repairs, stats.conflicts
            ));
        });
    }
    fn rat_review(&mut self,ui:&mut Ui,peer:Peer,s:&rat::Snapshot){
        use mousedraw_generation::rat::relay::Stage;
        if let Some(request)=s.review.as_deref(){
            card(ui).show(ui,|ui|{
                ui.strong(format!("设备 {peer} 申请生成　编号 {}",request.reference));
                let mode=match request.mode.as_str(){"image"=>"图生图","inpaint"=>"局部重绘",_=>"文生图"};
                ui.label(format!("{} · {mode}　{} × {} px",request.workflow,request.width,request.height));
                ui.label(format!("模型　{}",request.model));
                ui.label(format!("LoRA {} 个　参考图 {} 张　种子 {}",request.loras,request.refs,request.seed));
                if !request.prompt.is_empty(){
                    ui.collapsing("查看提示词摘要",|ui|{ui.label(&request.prompt);});
                }
                ui.colored_label(color(ui).accent,format!("采样 {} 次，共 {} 步。Rat 可能将图片和提示词发送到云端，RunPod 可能计费。",request.samples,request.steps));
                ui.weak("90 秒内未确认会自动拒绝。结束共享无法撤回已产生的费用。");
                ui.push_id(request.nonce,|ui|{
                    ui.horizontal_wrapped(|ui|{
                        if action(ui,"拒绝",true,false){
                            self.lan.rat_decide(peer,request.nonce,false);
                        }
                        if action(ui,"确认本次生成",true,true){
                            self.lan.rat_decide(peer,request.nonce,true);
                        }
                    });
                });
            });
        }else if let Some(r)=&s.receipt{
            let status=match r.stage{
                Stage::Review=>"等待确认",
                Stage::Approved=>"已确认，正在复核生成参数",
                Stage::Submitting=>"正在确认提交状态，请勿重复生成",
                Stage::Accepted=>"已受理，等待结果",
                Stage::Returned=>"已取得候选，请在原设备核对接收结果",
                Stage::Declined=>"已拒绝或超时，未提交",
                Stage::CheckService=>"请在 Rat 核对本次任务，可能已计费，请勿重复提交",
            };
            ui.label(format!("Rat　{}　{status}",r.reference));
        }
    }
    fn assist_panel(&mut self, ui: &mut Ui, status: &Status, host: bool) {
        ui.separator();
        ui.strong("电脑辅助计算");
        if host {
            let mut on = status.allowed;
            if ui.checkbox(&mut on, "本次允许平板请求放大和滤镜").changed() {
                self.lan.command(Cmd::Permit(on));
            }
        } else if !status.allowed {
            ui.weak("可在电脑上开启本次辅助计算。");
        } else {
            let valid = self.lan.sharing(self.projects.current.key)
                && status.online
                && status.stats.pending == 0
                && status.task.is_none()
                && self.lan.product.is_none();
            ui.horizontal_wrapped(|ui| {
                for task in Task::ALL {
                    if action(ui, task.name(), valid, false) {
                        self.lan
                            .command(Cmd::Compute(self.editor.doc().active, task));
                    }
                }
            });
        }
        ui.weak("只处理已同步图层的原始像素。结果单独打开，绘画仍在本机进行。");
        if let Some(task) = &status.task {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(task);
                if ui.button("取消任务").clicked() {
                    self.lan.command(Cmd::Cancel);
                }
            });
        }
    }
    fn lan_form(&mut self, ui: &mut Ui) {
        let connected = self
            .lan
            .session
            .as_ref()
            .is_some_and(|s| s.status.connected > 0);
        self.policy_row(ui, connected);
        ui.separator();
        if let Some(s) = &self.lan.session {
            let host = s.host;
            let state = s.status.clone();
            if host {
                self.host_card(ui, true);
            }
            self.peers_panel(ui, &state, host);
            if self.lan.active() {
                self.library_section(ui, host);
                self.assist_panel(ui, &state, host);
            }
        } else {
            if !self.android {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.lan.client, false, "共享此工程");
                    ui.selectable_value(&mut self.lan.client, true, "连接另一台电脑");
                });
            }
            if self.android || self.lan.client {
                self.join_card(ui);
            } else {
                self.host_card(ui, false);
            }
        }
        if self.lan.product.is_some() && action(ui, "打开辅助计算结果", !self.paint.busy(), true)
        {
            let (label, doc) = self.lan.product.take().unwrap();
            self.open_generated(*doc, label);
            self.lan.hide();
        }
        if !self.lan.hint.is_empty() {
            ui.weak(&self.lan.hint);
        }
    }
    pub fn lan_panel(&mut self, ctx: &egui::Context) {
        if !self.lan.open {
            return;
        }
        let w = (ctx.screen_rect().width() - 28.).clamp(218., 610.);
        let fill = if ctx.style().visuals.dark_mode {
            C::from_rgb(43, 43, 46)
        } else {
            C::from_rgb(248, 247, 245)
        };
        let mut close = false;
        egui::Modal::new("lan".into())
            .frame(
                Frame::new()
                    .fill(fill)
                    .corner_radius(7.)
                    .inner_margin(Margin::ZERO),
            )
            .show(ctx, |ui| {
                let c = color(ui);
                ui.set_width(w);
                ui.spacing_mut().item_spacing.y = 0.;
                let (r, _) = ui.allocate_exact_size(vec2(w, 58.), Sense::hover());
                ui.painter().hline(
                    r.left()..=r.left() + w * 0.24,
                    r.top() + 1.5,
                    Stroke::new(3., RED),
                );
                stroke_diamond(ui, pos2(r.left() + 31., r.center().y), 8., c.accent, RED);
                label(ui, r.translate(vec2(51., 0.)), "局域网同步", 17., c.text);
                if w > 330. {
                    label(
                        ui,
                        r.translate(vec2(153., 0.)),
                        "L O C A L   N E T W O R K",
                        9.5,
                        c.sub,
                    );
                }
                let x = Rect::from_center_size(pos2(r.right() - 29., r.center().y), vec2(31., 32.));
                close |= ui
                    .interact(x, ui.id().with("back"), Sense::click())
                    .clicked();
                glyph(ui, x, Icon::X, 15., c.sub);
                ui.painter()
                    .hline(r.x_range(), r.bottom(), Stroke::new(1., c.edge));
                egui::ScrollArea::vertical()
                    .id_salt("lan-scroll")
                    .max_height((ctx.screen_rect().height() - 150.).max(84.))
                    .show(ui, |ui| {
                        let margin = if w > 440. { 22 } else { 13 };
                        Frame::new()
                            .inner_margin(Margin::symmetric(margin, 18))
                            .show(ui, |ui| {
                                ui.set_width(w - 2. * f32::from(margin));
                                ui.spacing_mut().item_spacing = vec2(7., 9.);
                                ui.spacing_mut().interact_size.y = 27.;
                                self.lan_form(ui);
                            });
                    });
                let (foot, _) = ui.allocate_exact_size(vec2(w, 60.), Sense::hover());
                ui.painter()
                    .hline(foot.x_range(), foot.top(), Stroke::new(1., c.edge));
                let text = match &self.lan.session {
                    Some(s) if s.status.connected > 0 => "已连接",
                    Some(s) if s.host => "等待配对",
                    Some(_) => "连接中",
                    None => "未连接",
                };
                label(ui, foot.translate(vec2(22., 0.)), text, 12., c.sub);
                let done = Rect::from_center_size(
                    pos2(foot.right() - 64., foot.center().y),
                    vec2(84., 34.),
                );
                ui.painter().rect_filled(done, 4., RED);
                center(ui, done, "完成", 13., C::WHITE);
                close |= ui
                    .interact(done, ui.id().with("done"), Sense::click())
                    .clicked();
            });
        if close {
            self.dismiss_editor();
            self.lan.hide();
        }
    }
}
