//! The recorder never writes a file, opens a connection or starts a timer.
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
            "clock_unit":"us",
            "histogram":"nearest rank upper bound, 64 bins per octave, exact maximum",
            "source_order":SOURCES,
            "refresh_upper_hz":CEILINGS,
            "application_submission_hz":rates,
            "max_active_contacts":TRACKS,
            "max_pending_observations_per_contact":WAITERS,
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
                ui.small("仅在本机内存汇总。请在落笔前启动，在结束绘画并等待确认后停止。");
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
                    ui.label(format!("计算 {} 个轨迹点，{} 批，合并输入 {} 个，未关联帧 {} 个",
                        q.worker_points,q.worker_batches,q.raw_merged,q.raw_no_frame));
                    if q.no_projection>0||q.synthetic_ends>0{
                        ui.label(format!("未匹配提交修订 {} 笔，缺少真实抬笔 {} 笔",q.no_projection,q.synthetic_ends));
                    }
                    rows(ui,SOURCES[i],&[
                        ("落笔收点到反馈",&q.down),("移动收点到反馈",&q.motion),
                        ("设备落笔到反馈",&q.device_down),("设备移动到反馈",&q.device_motion),
                        ("收笔到算完",&q.lift_worker),("算完到主线程采纳",&q.worker_adoption),
                        ("收笔到采纳",&q.lift_adoption),("收笔到正式帧",&q.lift_projection),
                        ("设备抬笔到正式帧",&q.device_lift_projection),
                    ]);
                });
            }
            ui.collapsing("帧与保存",|ui:&mut Ui|{
                rows(ui,"all",&[("整帧",&f.all),("取得交换链",&f.acquire),("工作台",&f.layout),
                    ("编码和提交",&f.encode_and_submit),("呈现调用",&f.present),
                    ("定时保存发起",&op.automatic_launch),("请求保存发起",&op.explicit_launch)]);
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
