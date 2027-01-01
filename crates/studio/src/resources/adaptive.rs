//! Sample only completed frames. No timer or extra repaint is needed to
//! leave a pressure state after a pause. Never include a wait for vsync.
use super::Load;

#[derive(Default, Debug)]
pub(crate) struct Adaptive {
    last: Option<f64>,
    slow: u8,
    uploading: bool,
    transfer_until: f64,
    transferring: bool,
    frame_until: f64,
    pen_until: f64,
    thermal_until: f64,
    limited: bool,
    saving: bool,
    hot: bool,
    moderate: bool,
    late: bool,
    queued: bool,
}

impl Adaptive {
    pub(crate) fn set_saving(&mut self, enabled: bool) {
        self.saving = enabled;
    }

    // A severe report and its recovery can both arrive while the same
    // surface is outstanding. Remember the report even without a frame.
    pub(crate) fn note_heat(&mut self, now: f64, level: u8) {
        if level >= 3 {
            self.thermal_until = now + 2.;
        }
    }

    fn update_heat(&mut self, now: f64, level: u8) {
        self.note_heat(now, level);
        self.hot = now < self.thermal_until;
        self.moderate = level >= 2;
        if !self.hot { self.thermal_until = 0.; }
    }

    fn memory_hint(mut load: Load, total_mib: u32) -> Load {
        // Zero free with a known capacity is different from missing metrics.
        if total_mib != 0 && load.available_mib == 0 { load.low_memory = true; }
        load
    }

    pub(super) fn observe(
        &mut self,
        now: f64,
        load: Load,
        total_mib: u32,
        backlog: usize,
    ) -> Load {
        // The work queue has no device-total field. Preserve the difference
        // between a missing sample and a measured value below one MiB.
        // This advisory does not change the OS low-memory flag or undo limits.
        let mut load = Self::memory_hint(load, total_mib);
        // The previous frame itself can take longer than the idle cutoff
        // during a severe overload. Only discount time outside that work.
        let frame_seconds = f64::from(load.frame_ms.max(0.)) / 1000.;
        let fresh = self
            .last
            .replace(now)
            .is_some_and(|last| (0.0..0.25 + frame_seconds).contains(&(now - last)));
        // A window resize, first upload or shader compilation is often a
        // single outlier. Two slow frames or a queue of real input points
        // justify yielding speculative work until the renderer catches up.
        if !fresh {
            self.slow = 0;
            load.frame_ms = 0.;
        } else if load.frame_ms > load.target_ms {
            self.slow = (self.slow + 1).min(3);
            if self.slow >= 2 {
                self.frame_until = now + 0.6;
            }
        } else {
            self.slow = self.slow.saturating_sub(1);
        }
        // Two consecutive bandwidth-heavy projections using most of a
        // frame. Yield speculative work only. A full first upload, or a
        // workstation that fits these transfers easily, stays unrestricted.
        let transfer = fresh && load.gpu_busy && load.target_ms > 0.
            && load.frame_ms >= load.target_ms * 0.75;
        if transfer && self.uploading {
            self.transfer_until = now + 0.25;
        }
        self.uploading = transfer;
        self.transferring = now < self.transfer_until;
        if backlog >= 32 {
            self.pen_until = now + 0.4;
        }
        self.update_heat(now, load.thermal);
        self.queued = now < self.pen_until;
        self.late = now < self.frame_until;

        // Use the OS warning immediately. For advisory free-memory samples
        // allow a separate exit threshold so releasing a cache cannot
        // immediately cause that cache to be grown again.
        let floor = (total_mib / 12).clamp(256, 768);
        let threshold = if self.limited {
            floor + floor / 4
        } else {
            floor
        };
        // (0, 0) means unknown. A real sample can report < 1 MiB free.
        self.limited = load.low_memory
            || (total_mib != 0 || load.available_mib != 0) && load.available_mib < threshold;
        load.gpu_busy = self.busy();
        load
    }

    pub(crate) fn busy(&self) -> bool {
        self.limited || self.under_load()
    }

    fn under_load(&self) -> bool {
        self.saving || self.moderate || self.hot || self.late || self.queued || self.transferring
    }

    /// A mildly low free-memory sample should encourage reclaiming visible
    /// pages on compact devices. Never start at a critical level or while
    /// the OS, active rendering or the pen is asking for priority.
    pub(super) fn defer_reclaim(&self, compact: bool, free_mib: u32) -> bool {
        self.under_load() || self.limited && (!compact || free_mib < 192)
    }

    // The pen backlog includes the samples already in the terminal packet.
    // Its owner separately checks that no later input is waiting.
    pub(super) fn defer_early_spill(&self) -> bool {
        self.saving || self.moderate || self.hot || self.late || self.transferring
    }

    pub(super) fn urgent(&self) -> bool {
        (self.queued || self.late) && !self.saving && !self.moderate && !self.hot && !self.limited
    }

    pub(crate) fn limited(&self) -> bool {
        self.limited
    }

    pub(super) fn single_worker(&self, load: Load) -> bool {
        self.hot || load.critical_memory()
    }

    pub(super) fn status(&self) -> &'static str {
        if self.limited {
            "可用内存偏低，缩小显示缓存"
        } else if self.hot {
            "设备较热，新笔画暂用单线程"
        } else if self.moderate {
            "设备温度升高，减少预读"
        } else if self.saving {
            "系统省电模式，减少后台预读"
        } else if self.queued {
            "优先处理待绘笔迹"
        } else if self.late {
            "帧耗时偏高，减少后台工作"
        } else if self.transferring {
            "图块上传较多，减少预读"
        } else {
            "正常"
        }
    }
}

impl super::Desk {
    pub(super) fn resource_load(&mut self, low: bool, backlog: usize) -> Load {
        let transfer = std::mem::take(&mut self.resources.transfer);
        let mut load = self.resources.adaptive.observe(self.now, Load {
            thermal: self.thermal.unwrap_or_default(),
            available_mib: self.memory.map_or(0, |m| m.0),
            low_memory: low,
            frame_ms: self.resources.frame_ms,
            target_ms: 1000. / self.refresh,
            gpu_busy: transfer,
        }, self.memory.map_or(0, |m| m.1), backlog);
        // A recent trim already selects critical queue limits and keeps
        // the UI busy. Counting the same signal as a GPU transfer would
        // prevent even a lone large undo write from returning memory.
        // Protect actual uploads, input backlog and thermal recovery, and
        // keep normal delays below the spill floor or during an OS alarm.
        if low && !transfer && self.resources.limits.scratch != 0
            && self.memory.is_some_and(|(free, total, alarm)| {
                !alarm && total <= 1024 && (192..=total).contains(&free)
            })
        {
            load.gpu_busy = self.resources.adaptive.under_load();
        }
        load
    }

    // A down can dispatch the initial raster packet before acquire or
    // layout. Recheck just the thermal window on the owner's clock. Never
    // resample a completed frame, poll jobs or schedule a cooldown frame.
    pub(crate) fn contact_heat(&mut self, start: std::time::Instant) {
        let Some(level) = self.thermal else { return; };
        if level < 3 && self.resources.adaptive.thermal_until == 0. { return; }
        let now = start.elapsed().as_secs_f64();
        let (available_mib, total_mib, _) = self.memory.unwrap_or_default();
        let load = Adaptive::memory_hint(Load {
            available_mib, low_memory: self.low_memory(), ..Default::default()
        }, total_mib);
        let compact = self.resources.compact() || load.critical_memory();
        let adaptive = &mut self.resources.adaptive;
        adaptive.update_heat(now, level);
        self.paint.set_workload(
            !load.critical_memory() && adaptive.urgent()
                && now < adaptive.pen_until.max(adaptive.frame_until),
            adaptive.single_worker(load),
            compact,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recent_trim_can_yield_less_on_large_spills_without_relaxing_queue_limits() {
        use crate::{Event, desk::Desk};
        for android in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let mut d = Desk::new(dir.path().to_owned(), android, None);
            let pool = d.resources.queue().unwrap();
            let limits = d.resources.limits.clone();
            d.event(Event::MemoryPressure);
            for (total_mib, available_mib, low, eligible) in [
                (0, 0, false, false), (512, 0, false, false), (512, 191, false, false),
                (512, 192, false, true), (512, 352, false, true), (512, 384, false, true),
                (512, 513, false, false), (1024, 460, false, true), (1025, 460, false, false),
                (512, 384, true, false), (512, 384, false, true),
            ] {
                d.event(Event::MemoryBudget { available_mib, total_mib, low });
                let load = d.resource_load(d.low_memory(), 0);
                assert!(load.low_memory && load.critical_memory() && d.limit_previews());
                assert!(d.resources.adaptive.busy() && d.resources.adaptive.limited());
                assert!(d.resources.adaptive.single_worker(load) && !d.resources.adaptive.urgent());
                assert_eq!(!load.gpu_busy, eligible, "{total_mib} {available_mib} {low}");
                let quotas = |report| {
                    pool.adapt(report);
                    let s = pool.stats();
                    (s.memory_limit, s.parallel_limit, s.background_limit)
                };
                assert_eq!(quotas(load), quotas(Load { gpu_busy: true, ..load }));
                assert_eq!(d.resources.limits, limits);
            }
            d.resources.limits.scratch = 0;
            assert!(d.resource_load(d.low_memory(), 0).gpu_busy);
            d.resources.limits.scratch = limits.scratch;
            d.now += 16.;
            let normal = d.resource_load(d.low_memory(), 0);
            assert!(!normal.critical_memory() && !normal.gpu_busy && !d.resources.adaptive.busy());
        }
    }

    #[test]
    fn trim_spill_keeps_upload_input_frame_and_temperature_delays() {
        use crate::{Event, desk::Desk};
        use mousedraw_composite_gpu::Stats;
        let dir = tempfile::tempdir().unwrap();
        let mut d = Desk::new(dir.path().to_owned(), true, None);
        d.event(Event::MemoryBudget { available_mib: 384, total_mib: 512, low: false });
        d.event(Event::MemoryPressure);
        d.refresh = 120.;
        let busy = |d: &mut Desk, backlog| {
            d.now += 1. / 120.;
            let load = d.resource_load(d.low_memory(), backlog);
            assert!(load.critical_memory() && d.resources.adaptive.busy());
            load.gpu_busy
        };
        assert!(!busy(&mut d, 0));
        d.resources.frame_ms = 7.;
        for _ in 0..2 {
            d.resources.observe_projection(Some(Stats {
                atlas_bytes: 32 << 20, upload_bytes: 4 << 20, ..Stats::default()
            }));
            assert!(busy(&mut d, 0));
        }
        assert!(busy(&mut d, 0));
        d.now += 0.3;
        assert!(!busy(&mut d, 0));
        assert!(busy(&mut d, 32) && busy(&mut d, 0));
        d.now += 0.5;
        assert!(!busy(&mut d, 0));
        d.resources.frame_ms = 10.;
        let _ = busy(&mut d, 0);
        assert!(busy(&mut d, 0));
        d.resources.frame_ms = 1.;
        assert!(busy(&mut d, 0));
        d.now += 0.7;
        assert!(!busy(&mut d, 0));
        d.event(Event::PowerSaver(true));
        assert!(busy(&mut d, 0));
        d.event(Event::PowerSaver(false));
        for level in [2, 3, 0] {
            d.event(Event::ThermalLevel(level));
            assert!(busy(&mut d, 0));
        }
        d.now += 2.1;
        assert!(!busy(&mut d, 0));
    }

    #[test]
    fn performance_window_shows_the_active_limit_separately_from_user_edits() {
        use crate::{Event, desk::Desk};
        use std::time::Duration;

        fn visible_limits(d: &mut Desk) -> Vec<String> {
            // Let the window settle after a size change. Inspect only visible labels.
            let mut labels = Vec::new();
            for _ in 0..3 {
                let (out, _) = d.run(Duration::from_secs_f64(d.now + 0.016));
                labels.clear();
                for s in out.shapes {
                    if let egui::Shape::Text(t) = s.shape {
                        let text = t.galley.text();
                        if text.starts_with("当前缓存上限") {
                            let rect = egui::Rect::from_min_size(t.pos, t.galley.size());
                            assert!(s.clip_rect.contains_rect(rect));
                            labels.push(text.to_string());
                        }
                    }
                }
            }
            labels
        }

        let mut d = Desk::new(Default::default(), true, None);
        d.size = [768, 1440];
        d.ppp = 2.;
        d.gallery.open = false;
        d.gpu_enabled = true;
        d.resources.settings = true;
        let saved = d.resources.limits.clone();
        let memory = |available_mib, low| Event::MemoryBudget {
            available_mib,
            total_mib: 6144,
            low,
        };
        d.event(memory(320, false));
        assert_eq!(
            visible_limits(&mut d),
            ["当前缓存上限 48 MiB，内存恢复后自动还原"]
        );
        d.resources.draft.as_mut().unwrap().vram = 16;
        d.event(memory(150, true));
        assert_eq!(
            visible_limits(&mut d),
            ["当前缓存上限 24 MiB，内存恢复后自动还原"]
        );
        d.gpu_enabled = false;
        assert!(visible_limits(&mut d).is_empty());
        d.gpu_enabled = true;
        d.event(memory(2000, false));
        d.now += 60.;
        assert!(visible_limits(&mut d).is_empty());
        d.event(Event::MemoryBudget { available_mib: 1980, total_mib: 4096, low: false });
        assert_eq!(visible_limits(&mut d), ["当前缓存上限 64 MiB，随可用内存动态调整"]);
        assert_eq!(d.resources.limits, saved);
        assert_eq!(d.resources.draft.as_ref().unwrap().vram, 16);
    }

    #[test]
    fn only_repeated_expensive_transfers_pause_speculation_once_per_render() {
        use crate::desk::Desk;
        use mousedraw_composite_gpu::Stats;
        for hz in [60., 90., 120., 144., 240.] {
            let mut d = Desk::new(Default::default(), true, None);
            d.refresh = hz;
            let upload = |mib: u64| Some(Stats {
                atlas_bytes: 32 << 20, upload_bytes: mib << 20, ..Stats::default()
            });
            let test = |d: &mut Desk, frame, cost: f32| {
                d.now += 1. / f64::from(hz);
                if let Some(stats) = frame {
                    d.resources.observe_projection(stats);
                }
                d.resources.frame_ms = cost * 1000. / hz;
                d.poll_resources();
                d.resources.adaptive.busy()
            };
            assert!(!test(&mut d, Some(upload(8u64)), 0.95));
            assert!(!test(&mut d, Some(upload(8)), 0.9));
            assert!(!test(&mut d, None, 0.9)); // no new submission
            assert!(!test(&mut d, Some(upload(8)), 0.4));
            assert!(!test(&mut d, Some(upload(3)), 0.9));
            assert!(!test(&mut d, Some(upload(4)), 0.8));
            assert!(test(&mut d, Some(upload(4)), 0.8));
            assert!(!d.resources.adaptive.urgent());
            assert!(!d.resources.adaptive.limited());
            assert!(!d.resources.adaptive.single_worker(Load::default()));
            assert!(test(&mut d, Some(None), 0.1));
            d.now += 0.3;
            assert!(!test(&mut d, Some(None), 0.1));
        }
    }

    #[test]
    fn late_frames_and_input_queues_release_without_a_polling_timer() {
        let mut a = Adaptive::default();
        let sample = |a: &mut Adaptive, t, ms, n| {
            a.observe(
                t,
                Load {
                    frame_ms: ms,
                    target_ms: 8.33,
                    ..Default::default()
                },
                0,
                n,
            )
        };
        assert_eq!(sample(&mut a, 0., 55., 0).frame_ms, 0.);
        assert!(!sample(&mut a, 0.01, 11., 0).gpu_busy);
        assert!(!sample(&mut a, 0.02, 6., 0).gpu_busy);
        assert!(!sample(&mut a, 0.03, 10., 0).gpu_busy);
        assert!(sample(&mut a, 0.04, 10., 0).gpu_busy);
        assert!(sample(&mut a, 0.05, 2., 0).gpu_busy);
        assert!(!a.limited() && !a.single_worker(Load::default()));
        assert!(!sample(&mut a, 1., 55., 0).gpu_busy);
        assert!(sample(&mut a, 1.01, 2., 32).gpu_busy);
        assert!(sample(&mut a, 1.02, 2., 0).gpu_busy);
        assert!(!sample(&mut a, 2., 2., 0).gpu_busy);
    }

    #[test]
    fn sustained_very_slow_frames_are_distinct_from_an_idle_gap() {
        let mut a = Adaptive::default();
        let slow = Load {
            frame_ms: 340.,
            target_ms: 16.67,
            ..Default::default()
        };
        assert!(!a.observe(0., slow, 0, 0).gpu_busy);
        assert!(!a.observe(0.36, slow, 0, 0).gpu_busy);
        assert!(a.observe(0.72, slow, 0, 0).gpu_busy && a.urgent());
        assert!(!a.observe(1.8, slow, 0, 0).gpu_busy);
        assert!(!a.observe(2.16, slow, 0, 0).gpu_busy);
    }

    #[test]
    fn memory_and_temperature_recover_independently() {
        let mut a = Adaptive::default();
        let sample = |a: &mut Adaptive, now, mib, heat| {
            a.observe(
                now,
                Load {
                    available_mib: mib,
                    thermal: heat,
                    ..Default::default()
                },
                6144,
                0,
            )
        };
        let l = a.observe(0., Load::default(), 0, 0);
        assert!(!a.limited() && !a.single_worker(l) && !l.critical_memory());
        let l = sample(&mut a, 0.05, 0, 0);
        assert!(a.limited() && a.single_worker(l) && l.critical_memory());
        let l = sample(&mut a, 0.1, 120, 0);
        assert!(a.limited() && a.single_worker(l));
        for (i, mib) in [191, 192, 224, 256].into_iter().enumerate() {
            let l = sample(&mut a, 0.11 + i as f64 * 0.01, mib, 0);
            assert!(a.limited());
            assert_eq!(a.single_worker(l), mib < 192);
            assert_eq!(l.critical_memory(), mib < 192);
        }
        let l = sample(&mut a, 0.2, 550, 0);
        assert!(a.limited() && !a.single_worker(l));
        let l = sample(&mut a, 0.3, 650, 3);
        assert!(!a.limited() && a.single_worker(l));
        let l = sample(&mut a, 1., 1000, 0);
        assert!(a.single_worker(l));
        let l = sample(&mut a, 3., 1000, 2);
        assert!(a.busy() && !a.single_worker(l));
        assert!(!sample(&mut a, 3.1, 1000, 0).gpu_busy);
        let l = a.observe(
            4.,
            Load {
                low_memory: true,
                ..Default::default()
            },
            0,
            0,
        );
        assert!(a.limited() && a.single_worker(l));
    }
}
