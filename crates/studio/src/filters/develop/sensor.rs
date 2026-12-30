//! A session owns at most one in-flight decode. Neither its full-size output
//! nor the original file enters the local series of undoable parameter edits.
use super::*;
use mousedraw_canvas::Tiles;
use mousedraw_interchange::camera::{self, Balance, Denoise, Highlights, Method, Recipe, Report};
use std::time::Instant;

pub(in crate::filters) struct Sensor {
    source: Option<camera::Source>,
    original: Tiles,
    initial: Report,
    shown: Report,
    pub(super) desired: Recipe,
    decode: Option<Ticket<camera::Frame>>,
    defer: Option<Instant>,
    failure: Option<String>,
    histogram: Option<Box<camera::Histogram>>,
    measuring: Option<Ticket<Box<camera::Histogram>>>,
    measure_error: Option<String>,
    measure: bool,
}

impl Sensor {
    pub(super) fn new(d: &Document, stack: &Stack) -> Option<Self> {
        let layer = d.active_layer();
        let initial = camera::report(layer)?;
        let source = (!stack.editing)
            .then(|| camera::Source::for_layer(d, layer))
            .flatten();
        Some(Self {
            source,
            original: stack.base.clone(),
            shown: initial.clone(),
            desired: initial.recipe,
            initial,
            decode: None,
            defer: None,
            failure: None,
            histogram: None,
            measuring: None,
            measure_error: None,
            measure: false,
        })
    }
    pub(in crate::filters) fn changed(&self) -> bool {
        self.desired != self.initial.recipe
    }
    pub(in crate::filters) fn report(&self) -> &Report {
        &self.shown
    }
    pub(in crate::filters) fn pending(&self) -> bool {
        self.desired != self.shown.recipe || self.decode.is_some() || self.failure.is_some()
    }
    pub(in crate::filters) fn busy(&self) -> bool {
        self.measuring.is_some() || self.measure || self.pending() && self.failure.is_none()
    }
    pub(super) fn request(&mut self, r: Recipe) {
        if self.source.is_none() {
            return;
        }
        self.desired = r;
        self.decode = None;
        self.measuring = None;
        self.measure = false;
        self.failure = None;
        self.defer = (r != self.initial.recipe && r != self.shown.recipe)
            .then(|| Instant::now() + Duration::from_millis(85));
    }
    fn reservation(&self, d: &Desk) -> usize {
        let [w, h] = self.initial.size;
        let limit = d.resources.limits.bytes() / if d.low_memory() { 2 } else { 1 };
        (w as usize * h as usize)
            .saturating_mul(48)
            .saturating_add(16 << 20)
            .min(limit)
    }
    fn refresh_meter(&mut self, d: &Desk) {
        if let Some(result) = self.measuring.as_mut().and_then(Ticket::try_take) {
            self.measuring = None;
            match result {
                Ok(m) => self.histogram = Some(m),
                Err(e) => self.measure_error = Some(e),
            }
        }
        if !self.measure || self.pending() || self.measuring.is_some() {
            return;
        }
        self.measure = false;
        let Some(src) = self.source.clone() else {
            return;
        };
        let bytes = self.reservation(d);
        let task = d.resources.queue().and_then(|pool| {
            pool.submit(Priority::Background, bytes, move |ctx| {
                src.histogram(bytes, ctx).map(Box::new)
            })
        });
        match task {
            Ok(t) => self.measuring = Some(t),
            Err(e) => self.measure_error = Some(e),
        }
    }
    pub(in crate::filters) fn update(
        &mut self,
        d: &Desk,
        stack: &mut Stack,
    ) -> Result<bool, String> {
        self.refresh_meter(d);
        if let Some(e) = self.failure.as_ref() {
            return Err(e.clone());
        }
        if self.desired == self.shown.recipe {
            return Ok(false);
        }
        if self.desired == self.initial.recipe {
            self.shown = self.initial.clone();
            stack.base = self.original.clone();
            self.decode = None;
            return Ok(true);
        }
        if let Some(task) = &mut self.decode {
            let Some(result) = task.try_take() else {
                return Ok(false);
            };
            self.decode = None;
            match result {
                Ok(frame) if frame.info.recipe == self.desired => {
                    self.shown = frame.info;
                    stack.base = frame.pixels;
                    return Ok(true);
                }
                Err(e) => self.failure = Some(e),
                _ => self.failure = Some("所选原片参数不适用于此相机，请重置参数。".into()),
            }
        } else if self.defer.is_none_or(|deadline| Instant::now() >= deadline) {
            let Some(src) = self.source.clone() else {
                return Err("此图层缺少可用的原始传感器数据".into());
            };
            let wanted = self.desired;
            let bytes = self.reservation(d);
            let task = d.resources.queue().and_then(|q| {
                q.submit(Priority::Background, bytes, move |ctx| {
                    src.decode(wanted, bytes, ctx)
                })
            });
            match task {
                Ok(t) => self.decode = Some(t),
                Err(e) => self.failure = Some(e),
            }
        }
        match self.failure.as_ref() {
            Some(e) => Err(e.clone()),
            None => Ok(false),
        }
    }
    fn meter(&mut self, ui: &mut Ui) {
        if let Some(m) = self.histogram.as_deref() {
            ui.label("传感器直方图");
            let size = vec2(ui.available_width().max(24.), 81.);
            let (r, _) = ui.allocate_exact_size(size, Sense::hover());
            let p = ui.painter_at(r);
            p.rect_filled(r, 4., ui.visuals().extreme_bg_color);
            let box_rect = r.shrink(4.);
            let max = m.counts[3].iter().copied().max().unwrap_or(1).max(1) as f32;
            for (c, color) in [
                (3, ui.visuals().weak_text_color()),
                (0, C::from_rgb(238, 88, 76)),
                (1, C::from_rgb(74, 184, 114)),
                (2, C::from_rgb(80, 150, 250)),
            ] {
                if !m.channels && c != 3 {
                    continue;
                }
                let points = (0..256)
                    .map(|x| {
                        pos2(
                            box_rect.left() + box_rect.width() * x as f32 / 255.,
                            box_rect.bottom()
                                - box_rect.height() * (m.counts[c][x] as f32 / max).sqrt(),
                        )
                    })
                    .collect();
                p.add(egui::Shape::line(points, Stroke::new(1., color)));
            }
            ui.small(format!(
                "黑位以下 {}　白位以上 {}　共 {} 个采样",
                m.clipped[0], m.clipped[1], m.total
            ));
            ui.small("传感器归一化数值，不含白平衡和显影调整。");
        } else if self.measuring.is_some() || self.measure {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("正在读取原始采样");
            });
        } else {
            if let Some(e) = &self.measure_error {
                ui.small(e);
            }
            if ui
                .add_enabled(!self.pending(), egui::Button::new("读取传感器直方图"))
                .clicked()
            {
                self.measure_error = None;
                self.measure = true;
            }
        }
    }
    pub(super) fn draw(&mut self, ui: &mut Ui) {
        let r = &self.shown;
        ui.strong(format!("{}  ·  {} 位  {}", r.format, r.bits, r.camera));
        if !r.exposure.is_empty() {
            ui.label(&r.exposure);
        }
        ui.small(format!("黑电平 {:.1}    白电平 {}", r.black, r.white));
        if let Some([red, green, blue]) = r.multipliers {
            ui.small(format!("白平衡 {red:.2} / {green:.2} / {blue:.2}"));
        }
        if self.source.is_none() {
            ui.small("重新显影需要内嵌原稿、原始画布尺寸和 16 位图层。其他面板仍可调整当前像素。");
            return;
        }
        ui.separator();
        let r = &mut self.desired;
        let bayer = self.initial.bayer;
        let cfa = self.initial.mosaic;
        ui.add_enabled_ui(cfa, |ui| {
            ui.label("去马赛克");
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut r.demosaic, Method::Auto, "自动");
                ui.selectable_value(&mut r.demosaic, Method::Bilinear, "双线性");
                ui.selectable_value(&mut r.demosaic, Method::EdgeAware, "边缘感知");
                if bayer {
                    ui.selectable_value(&mut r.demosaic, Method::Ahd, "AHD");
                    ui.selectable_value(&mut r.demosaic, Method::Rcd, "RCD");
                }
            });
        });
        ui.label("白平衡");
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut r.white_balance, Balance::AsShot, "拍摄时");
            ui.selectable_value(&mut r.white_balance, Balance::Auto, "自动");
            ui.selectable_value(&mut r.white_balance, Balance::Daylight, "日光");
        });
        ui.label("高光");
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut r.highlights, Highlights::Reconstruct, "重建");
            ui.selectable_value(&mut r.highlights, Highlights::Blend, "混合");
            ui.selectable_value(&mut r.highlights, Highlights::Neutral, "中性");
            ui.selectable_value(&mut r.highlights, Highlights::Clip, "裁切");
        });
        ui.label("降噪");
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut r.noise_reduction, Denoise::Off, "关");
            ui.selectable_value(&mut r.noise_reduction, Denoise::Low, "低");
            ui.selectable_value(&mut r.noise_reduction, Denoise::Medium, "中");
            ui.selectable_value(&mut r.noise_reduction, Denoise::High, "高");
        });
        ui.add_enabled(
            bayer,
            egui::Checkbox::new(&mut r.chromatic_aberration, "校正色差"),
        );
        ui.add_enabled(
            self.initial.gain_map,
            egui::Checkbox::new(&mut r.apply_gain_table_map, "应用 DNG 增益表"),
        );
        ui.label("原片曝光补偿");
        let mut ev = f32::from(r.compensation) * 0.01;
        if ui
            .add(
                egui::Slider::new(&mut ev, -5.0..=5.0)
                    .step_by(0.01)
                    .suffix(" EV"),
            )
            .changed()
        {
            r.compensation = (ev * 100.).round() as i16;
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("复位原片参数").clicked() {
                *r = Recipe::default();
            }
            if ui.button("恢复打开时").clicked() {
                *r = self.initial.recipe;
            }
        });
        if self.changed() {
            ui.small("将从传感器重新计算并输出到新图层，保留当前图层。");
        }
        if let Some(e) = self.failure.clone() {
            ui.colored_label(ui.visuals().error_fg_color, e);
            if ui.button("重试").clicked() {
                self.request(self.desired);
            }
        } else if self.pending() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("正在重新显影原片");
            });
        }
        ui.separator();
        self.meter(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mousedraw_canvas::Editor;
    use mousedraw_workset::Context as Worker;
    fn desk() -> Desk {
        let mut d = Desk::new(Default::default(), false, None);
        let picture = mousedraw_interchange::from_bytes(
            &crate::camera_fixture::dng(1),
            96 << 20,
            &Worker::standalone(),
        )
        .unwrap();
        d.gallery.open = false;
        d.editor = Editor::new(picture.doc);
        d
    }
    fn finish_decode(s: &mut Session, d: &Desk) {
        let sensor = s.develop.sensor.as_mut().unwrap();
        sensor.defer = None;
        let until = Instant::now() + Duration::from_secs(10);
        while sensor.pending() || sensor.busy() {
            sensor.update(d, &mut s.stack).unwrap();
            assert!(Instant::now() < until);
            std::thread::yield_now();
        }
    }
    #[test]
    fn camera_history_cancels_stale_requests_and_commits_the_latest_as_a_sibling() {
        let mut d = desk();
        let start = d.editor.doc().active_layer().pixels.clone();
        let original = d.editor.revision();
        let mut s = Session::development(&d).unwrap();
        let edited = Recipe {
            compensation: -100,
            ..Default::default()
        };
        assert_eq!(s.develop.tab, 7);
        s.develop.record(s.step.clone(), false);
        let sensor = s.develop.sensor.as_mut().unwrap();
        sensor.request(Recipe {
            compensation: 120,
            ..Default::default()
        });
        sensor.defer = None;
        assert!(!sensor.update(&d, &mut s.stack).unwrap());
        assert!(sensor.decode.is_some());
        sensor.request(edited);
        assert!(sensor.decode.is_none());
        assert!(s.job(d.editor.doc()).is_err());
        finish_decode(&mut s, &d);
        assert!(s.stack.base.pixel(97, 38)[1] < start.pixel(97, 38)[1]);
        assert!(s.develop.navigate(&mut s.step, false));
        finish_decode(&mut s, &d);
        assert!(s.stack.base.same(&start));
        assert!(s.develop.navigate(&mut s.step, true));
        finish_decode(&mut s, &d);
        s.develop.sensor.as_mut().unwrap().measure = true;
        finish_decode(&mut s, &d);
        assert_eq!(
            s.develop
                .sensor
                .as_ref()
                .unwrap()
                .histogram
                .as_ref()
                .unwrap()
                .total,
            128 * 80
        );
        let (job, _) = s.job(d.editor.doc()).unwrap();
        assert_eq!(job.output, Output::NewStack);
        let mut filters = Filters {
            panel: Some(Box::new(s)),
            ..Default::default()
        };
        filters.run(&d, job, None).unwrap();
        let until = Instant::now() + Duration::from_secs(15);
        while filters.pending.is_some() {
            filters.poll(&mut d);
            assert!(Instant::now() < until);
            std::thread::yield_now();
        }
        assert!(!filters.modal(), "{}", d.message);
        assert_eq!(d.editor.doc().layers.len(), 2);
        assert_eq!(
            camera::report(d.editor.doc().active_layer())
                .unwrap()
                .recipe,
            edited
        );
        assert_eq!(
            Session::development(&d).unwrap().develop.recipe(),
            Some(edited)
        );
        assert!(d.editor.undo());
        assert_eq!(d.editor.revision(), original);
        assert_eq!(d.editor.doc().layers.len(), 1);
        assert!(start.same(&d.editor.doc().active_layer().pixels));
        assert!(d.editor.redo());
        assert_eq!(d.editor.doc().layers.len(), 2);
    }
    #[test]
    fn stale_or_missing_sources_never_replace_the_open_layer() {
        let mut d = desk();
        d.editor
            .edit("测试附件变动", |doc| {
                doc.assets.insert(
                    mousedraw_interchange::ORIGINAL_KEY.into(),
                    crate::camera_fixture::dng(8).into(),
                );
                Ok(())
            })
            .unwrap();
        let saved = d.editor.revision();
        let mut s = Session::development(&d).unwrap();
        let sensor = s.develop.sensor.as_mut().unwrap();
        sensor.request(Recipe {
            compensation: 70,
            ..Default::default()
        });
        sensor.defer = None;
        let until = Instant::now() + Duration::from_secs(10);
        while sensor.update(&d, &mut s.stack).is_ok() {
            assert!(Instant::now() < until);
            std::thread::yield_now();
        }
        assert!(s.job(d.editor.doc()).is_err());
        assert!(s.stack.base.same(&d.editor.doc().active_layer().pixels));
        assert_eq!(d.editor.revision(), saved);
        s.develop
            .sensor
            .as_mut()
            .unwrap()
            .request(Default::default());
        finish_decode(&mut s, &d);
        assert!(s.job(d.editor.doc()).is_ok());
    }
}
