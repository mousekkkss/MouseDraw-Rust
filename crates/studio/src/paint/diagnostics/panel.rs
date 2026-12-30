//! The recorder never writes a file or opens a connection.
//! Export is a deliberate clipboard action on a stopped aggregate.
use super::*;
use egui::Ui;
use matrix::{CEILINGS,Series};
use serde_json::{Value,json};

const SOURCES:[&str;4]=["pen","eraser","mouse","finger"];
const LABELS:[&str;4]=["手写笔","倒置橡皮","鼠标","手指绘画"];
impl Session{
    pub(super) fn report(&self)->Value{
        let elapsed=self.stopped.unwrap_or_else(Instant::now).saturating_duration_since(self.started);
        let rates:Vec<_>=self.stats.frames.interactive.iter()
            .map(|r|r.submitted_hz()).collect();
        json!({
            "schema":"mousedraw.input.v1",
            "build":env!("CARGO_PKG_VERSION"),
            "duration_ms":elapsed.as_millis().min(u128::from(u64::MAX))as u64,
            "origin":if cfg!(test){"synthetic_test"}else{"application_events"},
            "evidence":"encoded_overlay_or_changed_document_revision_then_present_return",
            "visible_pixels_verified":false,
            "physical_device_verified":false,
            "optical_latency_measured":false,
            "gpu_completion_measured":false,
            "process":&self.resources.usage,
            "lan_mode_order":["live","stroke","interval","manual","once"],
            "lan":&self.network.totals,
            "unavailable":["gpu_utilization","gpu_memory","temperature","frequency","physical_disk_throughput"],
            "clock_unit":"us",
            "histogram":"nearest rank upper bound, 64 bins per octave, exact maximum",
            "source_order":SOURCES,
            "refresh_upper_hz":CEILINGS,
            "application_submission_hz":rates,
            "max_active_contacts":TRACKS,
            "max_pending_observations_per_contact":WAITERS,
            "max_pending_progress_per_contact":WAITERS,
            "point_progress":"receipt_to_first_covering_batch_completed_and_adopted",
            "point_dispatch":"receipt_to_first_covering_packet_send_attempt_that_succeeded",
            "point_start":"receipt_to_first_covering_worker_start",
            "batch_timing":"queue_send_to_start_compute_to_result_delivery_to_owner_before_adoption",
            "batch_seal_compute":"includes_pending_points_in_the_final_packet",
            "point_batch_classification":"counts_of_down_move_inputs_by_first_batch_change",
            "individual_point_ink_verified":false,
            "aggregate":&self.stats,
        })
    }
}

fn rows(ui:&mut Ui,id:&str,lines:&[(&str,&Series)]){
    egui::ScrollArea::horizontal().id_salt(("diag-scroll",id)).show(ui,|ui|{
        egui::Grid::new(("diag",id)).spacing([9.,5.]).striped(true).show(ui,|ui|{
            for label in ["软件内部 · ms","样本","P50","P95","P99","最长"]{ui.strong(label);}
            ui.end_row();
            for &(name,s) in lines{
                ui.label(name);
                ui.monospace(s.n.to_string());
                for v in [s.us(50),s.us(95),s.us(99),(s.n>0).then_some(s.max)]{
                    ui.monospace(v.map_or_else(||"—".into(),|v|format!("{:.2}",v as f64/1000.)));
                }
                ui.end_row();
            }
        });
    });
}

impl Monitor{
    pub(crate) fn panel(&mut self,ui:&mut Ui){
        let title=if self.active(){"逐笔诊断 · 记录中"}else{"逐笔诊断"};
        egui::CollapsingHeader::new(title).id_salt("ink-evidence").show(ui,|ui|{
            if self.active(){
                if ui.button("停止并查看").clicked()&&let Some(s)=self.session(){s.stop();}
            }else{
                ui.horizontal_wrapped(|ui|{
                    if ui.button(if self.run.is_some(){"重新记录"}else{"开始记录"}).clicked(){self.begin();}
                    if let Some(s)=self.run.as_deref().filter(|s|!s.active){
                        if ui.button("复制汇总 JSON").clicked(){
                            ui.ctx().copy_text(s.report().to_string());
                        }
                        if ui.button("清除").clicked(){self.run=None;}
                    }
                });
            }
            let Some(s)=self.run.as_deref()else{
                ui.small("仅在本机内存汇总。记录期间每秒采样进程占用。请在落笔前启动，在结束绘画并等待确认后停止。");
                return;
            };
            if s.active{
                let count=s.stats.lanes.iter().map(|r|r.strokes).sum::<u64>();
                ui.label(format!("{} 笔 · {} 帧 · 等待 {} 笔",count,s.stats.frames.all.n,s.tracks.len()));
                ui.small("可关闭面板后绘制，记录会持续到手动停止或退出。");
                return;
            }
            ui.small("以预览绘制命令或图块更新后的画布提交为依据。统计到呈现接口返回，无法判断每个像素是否可见、GPU 执行完成或屏幕发光时刻。");
            ui.small("空缺表示没有对应时钟或有效样本。分位数按整段记录分桶取上界，小样本不宜比较尾延迟。");
            let op=&s.stats.operations;
            let f=&s.stats.frames;
            ui.collapsing("局域网版本确认",|ui|{
                let q=&s.network.totals;
                ui.label(format!("本机请求 {} 次 · 未完成 {} 次 · 记录超限 {} 次",
                    q.requested,q.open_at_stop,q.overflow+q.mailbox_dropped));
                ui.label(format!("无对端 {} 次，未生成版本 {} 次，提交失败 {} 次，被合并 {} 次，断开 {} 次，放弃 {} 次",
                    q.no_peer,q.no_operation,q.rejected,q.superseded,q.disconnected,q.retired));
                for (i,name) in ["实时","每笔","定时","手动","一次"].into_iter().enumerate(){
                    let host=&q.host_to_all_peers[i];
                    let guest=&q.guest_to_authority[i];
                    if host.n+guest.n>0{
                        ui.label(name);
                        rows(ui,&format!("lan-{i}"),&[("主机到全部对端",host),("客户端到主机",guest)]);
                    }
                }
                ui.small("从本机提交协作操作到远端确认回到本机，包含同步等待和应用处理时间，不代表网络往返或对端显示。");
            });
            ui.collapsing("进程资源",|ui|{
                let v=&s.resources.usage;
                let bytes=|n:Option<u64>|n.map_or_else(||"不可用".into(),|b|format!("{:.1} MiB",b as f64/1048576.));
                ui.label(format!("常驻内存 {} 次 · 开始 {} · 最近 {} · 采样峰值 {}",
                    v.resident_samples,bytes(v.resident_first_bytes),bytes(v.resident_last_bytes),bytes(v.resident_sampled_peak_bytes)));
                if let (Some(elapsed),Some(cpu),Some(pct))=(v.cpu_elapsed_us,v.cpu_process_us,v.average_cpu_one_core_percent){
                    ui.label(format!("进程 CPU 时间 {:.2} 秒 / {:.2} 秒 · 单核基准 {pct:.1}%",
                        cpu as f64/1e6,elapsed as f64/1e6));
                }else{ui.label("进程 CPU 时间不可用或采样不足");}
                ui.small("约每秒一次，短峰值可能未采到。多核处理可超过 100%。GPU 占用、显存、温度、频率和物理磁盘吞吐量不可用。");
            });
            ui.label(format!("积压峰值 {} 点 / {} 笔　工作线程重启 {} 次",
                f.waiting_peak,f.pending_contacts_peak,op.worker_resets));
            if op.archived_contacts+op.dropped_observations+op.unmatched_source>0{
                ui.colored_label(egui::Color32::from_rgb(233,153,48),format!(
                    "记录未完整覆盖 {} 笔，移除 {} 个等待计时，未配对 {} 次。不会删改画布输入。",
                    op.archived_contacts,op.dropped_observations,op.unmatched_source));
            }
            for (i,q) in s.stats.lanes.iter().enumerate(){
                if q.strokes==0{continue;}
                ui.collapsing(format!("{} · {} 笔",LABELS[i],q.strokes),|ui|{
                    ui.label(format!("移动 {} 次，抬笔 {} 次，取消 {} 笔，修改 {} 笔，无变化 {} 笔",
                        q.moves,q.lifts,q.cancelled,q.changes,q.unchanged));
                    ui.label(format!("预览覆盖 {} 个输入，图块覆盖 {} 个输入，含预测印记 {} 个",
                        q.drawn_by_preview,q.drawn_by_raster,q.prediction_dabs));
                    ui.label(format!("计算 {} 个轨迹点，{} 批，每批最多 {} 点，合并输入 {} 个，未关联帧 {} 个",
                        q.worker_points,q.worker_batches,q.batch_points_max,q.raw_merged,q.raw_no_frame));
                    ui.label(format!("首个覆盖批次有变化 {} 点，无变化 {} 点。单笔最多等待 {} 点，未计入进度 {} 点",
                        q.point_dirty_batch,q.point_clean_batch,q.point_progress_peak,q.point_progress_dropped));
                    ui.small("逐点从工作台收到落笔或移动事件计时，到首次覆盖该点的整批任务算完、由主线程采纳。批次有变化不代表每个点都落墨。同步回退时只在收笔时确认。");
                    if q.no_projection>0||q.synthetic_ends>0{
                        ui.label(format!("未匹配提交修订 {} 笔，缺少真实抬笔 {} 笔",q.no_projection,q.synthetic_ends));
                    }
                    rows(ui,SOURCES[i],&[
                        ("落笔收点到反馈",&q.down),("移动收点到反馈",&q.motion),
                        ("设备落笔到反馈",&q.device_down),("设备移动到反馈",&q.device_motion),
                        ("逐点收点到发出",&q.point_dispatch),("逐点收点到开始计算",&q.point_start),
                        ("逐点收点到批次算完",&q.point_worker),("逐点收点到主线程采纳",&q.point_adoption),
                        ("每批等待后台接收",&q.batch_queue),("每批计算",&q.batch_compute),
                        ("每批算完到主线程接收",&q.batch_delivery),("收笔批次计算",&q.batch_seal_compute),
                        ("收笔到算完",&q.lift_worker),("收笔算完到主线程采纳",&q.worker_adoption),
                        ("收笔到采纳",&q.lift_adoption),("收笔到正式帧",&q.lift_projection),
                        ("设备抬笔到正式帧",&q.device_lift_projection),
                    ]);
                    ui.small("逐点统计从应用收到输入开始。收笔批次可能同时包含移动点。各阶段独立计算分位数，无法直接相减得到另一个阶段的分位数。");
                });
            }
            ui.collapsing("帧、图层与保存",|ui:&mut Ui|{
                rows(ui,"all",&[("整帧",&f.all),("描画收发",&f.early_ink),("取得交换链",&f.acquire),("工作台",&f.layout),
                    ("编码和提交",&f.encode_and_submit),("呈现调用",&f.present),
                    ("切层到激活",&op.layer_activate),("切层到对应画布帧",&op.layer_projection),
                    ("定时保存发起",&op.automatic_launch),("请求保存发起",&op.explicit_launch)]);
                if op.layer_refused+op.layer_superseded+op.layer_no_projection>0{
                    ui.label(format!("图层切换拒绝 {} 次，被替代 {} 次，未匹配画布帧 {} 次",
                        op.layer_refused,op.layer_superseded,op.layer_no_projection));
                }
                if op.schedule_error>0{ui.label(format!("保存任务发起失败 {} 次",op.schedule_error));}
                for (index,rate) in f.interactive.iter().enumerate(){
                    if rate.frames==0{continue;}
                    let key=if index+1==CEILINGS.len(){"高于 240 Hz".to_owned()}
                        else{format!("{} Hz 档",CEILINGS[index])};
                    let speed=rate.submitted_hz().map_or_else(||"—".into(),|n|format!("{n:.1}"));
                    ui.label(format!("{key} · 应用提交 {speed} 次/秒　长间隔 {} 次",rate.above_150_percent));
                    rows(ui,&key,&[("交互帧",&rate.frame),("连续提交间隔",&rate.interval)]);
                }
                ui.small("提交率仅取相同刷新率下连续交互帧。长间隔超过目标周期的 1.5 倍。保存耗时仅计主线程发起。");
            });
        });
    }
}
