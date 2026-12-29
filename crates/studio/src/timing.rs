//! Internal submission metrics. These clocks never estimate display scan-out.
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

pub const WINDOW: usize = 512;
#[derive(Default)]
pub struct Distribution(VecDeque<u32>);
impl Distribution {
    pub(crate) fn record(&mut self, duration: Duration) {
        if self.0.len() >= WINDOW {
            self.0.pop_front();
        }
        self.0
            .push_back(duration.as_micros().min(u128::from(u32::MAX)) as u32);
    }
    pub fn summary(&self) -> Option<[f32; 4]> {
        if self.0.is_empty() {
            return None;
        }
        let mut samples = self.0.iter().copied().collect::<Vec<_>>();
        samples.sort_unstable();
        Some(
            [50, 95, 99, 100]
                .map(|p| samples[(samples.len() * p).div_ceil(100) - 1] as f32 * 0.001),
        )
    }
    pub fn count(&self) -> usize {
        self.0.len()
    }
}
#[derive(Default)]
pub struct Timing {
    pub down: Distribution,
    pub moved: Distribution,
    pub commit: Distribution,
    pub submitted: Distribution,
    pub frame_work: Distribution,
    pub surface: Distribution,
    pub widgets: Distribution,
    pub submit: Distribution,
    pub interface: Distribution,
    pub movement: Distribution,
    /// Counts frame preparation overruns only while responding to input.
    pub interactive: u64,
    pub over_budget: u64,
    control: Option<Instant>,
    transform: Option<Instant>,
    pub contacts: u64,
    pub points: u64,
    pub cancelled: u64,
    start: Option<Instant>,
    motion: Option<Instant>,
    previous: Option<Instant>,
    pub open: bool,
}
impl Timing {
    pub fn control(&mut self) {
        self.control.get_or_insert_with(Instant::now);
    }
    pub fn transform(&mut self) {
        self.transform.get_or_insert_with(Instant::now);
    }
    pub fn interacting(&self) -> bool {
        self.control.is_some() || self.transform.is_some()
    }
    pub fn prepared(&mut self, work: Duration, hz: f32, active: bool) {
        if active || self.interacting() || self.start.is_some() || self.motion.is_some() {
            self.interactive += 1;
            if work.as_secs_f64() * f64::from(hz) > 1.0 {
                self.over_budget += 1;
            }
        }
    }
    pub fn begin(&mut self, time: Instant) {
        self.start.get_or_insert(time);
        self.contacts += 1;
        self.points += 1;
    }
    pub fn moved(&mut self, time: Instant) {
        self.motion.get_or_insert(time);
        self.points += 1;
    }
    pub fn up(&mut self) {
        self.points += 1;
    }
    pub fn cancel(&mut self) {
        self.cancelled += 1;
        self.start = None;
        self.motion = None;
        self.previous = None;
    }
    pub fn present(&mut self, frame_start: Instant, drawing: bool) {
        let now = Instant::now();
        self.frame_work.record(now.duration_since(frame_start));
        if let Some(t) = self.control.take() {
            self.interface.record(now.saturating_duration_since(t));
        }
        if let Some(t) = self.transform.take() {
            self.movement.record(now.saturating_duration_since(t));
        }
        if let Some(t) = self.start.take() {
            self.down.record(now.duration_since(t));
        }
        if let Some(t) = self.motion.take() {
            self.moved.record(now.duration_since(t));
        }
        if let Some(last) = self.previous {
            self.submitted.record(now.duration_since(last));
        }
        self.previous = drawing.then_some(now);
    }
}
impl crate::desk::Desk {
    pub fn timing_panel(&mut self, ctx: &egui::Context) {
        if !self.timing.open {
            return;
        }
        let mut open = true;
        egui::Window::new("画笔性能").open(&mut open).default_width(430.).resizable(true).show(ctx,|ui|{
            ui.label(&self.backend);
            if ui.button("性能设置…").clicked(){self.resources.settings=true;}
            if let Some((available,total,low))=self.memory{
                ui.label(format!("可用内存 {available} / {total} MiB   {}",if low{"内存压力高"}else{"正常"}));
            }
            if let Some(level)=self.thermal{
                ui.label(format!("系统温控状态  {}",["正常","轻度","中度","严重","临界","紧急","即将关机"][level.min(6) as usize]));
            }
            ui.label(format!("刷新率 {:.1} Hz    帧预算 {:.2} ms",self.refresh,1000./self.refresh));
            ui.label(format!("输入期间 CPU 准备超出预算   {} / {} 帧",self.timing.over_budget,self.timing.interactive));
            ui.label(format!("{} 次落笔    {} 个采样    {} 次取消",self.timing.contacts,self.timing.points,self.timing.cancelled));
            ui.label(format!("{} 笔已确认   {} 点待计算   峰值 {} 点",self.paint.committed,self.paint.backlog(),self.paint.peak_backlog));
            ui.separator();
            egui::ScrollArea::horizontal().show(ui,|ui|{
                egui::Grid::new("timers").spacing([10.,8.]).striped(true).show(ui,|ui|{
                    for s in ["项目","样本","P50","P95","P99","最大值"]{ui.strong(s);}ui.end_row();
                    for (name,series) in [("落笔到提交",&self.timing.down),("移动到提交",&self.timing.moved),("抬笔计算",&self.timing.commit),("笔中提交间隔",&self.timing.submitted),("控件到提交",&self.timing.interface),("视图操作到提交",&self.timing.movement),("等待交换链",&self.timing.surface),("工作台与布局",&self.timing.widgets),("渲染编码与提交",&self.timing.submit),("整帧含呈现",&self.timing.frame_work)]{
                        ui.label(name);ui.monospace(series.count().to_string());
                        if let Some(data)=series.summary(){for ms in data{ui.monospace(format!("{ms:.2}"));}}
                        else{for _ in 0..4{ui.weak("—");}}
                        ui.end_row();
                    }
                });
            });
            ui.label("单位为毫秒，每项保留最近 512 个样本。计时从工作台收到输入开始，到调用呈现接口返回为止。移动取同一帧最早收到的移动样本。系统排队和屏幕发光延迟需另测。");
            if ui.button("重置记录").clicked(){self.timing=Timing{open:true,..Default::default()};}
        });
        self.timing.open = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_input_time_from_wait_and_do_not_count_idle_frames() {
        let mut t = Timing::default();
        t.prepared(Duration::from_millis(80), 144., false);
        t.control();
        t.control();
        t.transform();
        t.prepared(Duration::from_millis(8), 144., false);
        t.present(Instant::now(), false);
        t.prepared(Duration::from_millis(8), 120., true);
        assert_eq!((t.interactive, t.over_budget), (2, 1));
        assert_eq!(
            (t.movement.count(), t.interface.count(), t.down.count()),
            (1, 1, 0)
        );
        assert!(!t.interacting());
    }
    #[test]
    fn percentile_uses_nearest_rank_and_retires_old_samples() {
        let mut d = Distribution::default();
        assert!(d.summary().is_none());
        for ms in 1..=100 {
            d.record(Duration::from_millis(ms));
        }
        assert_eq!(d.summary().unwrap().map(f32::round), [50., 95., 99., 100.]);
        for _ in 0..WINDOW {
            d.record(Duration::from_millis(1));
        }
        assert_eq!(d.count(), WINDOW);
        assert_eq!(d.summary().unwrap(), [1.; 4]);
    }
}
