use crate::{Event, Request, View, display::Projection, input::Input};
use egui::{
    Context, FontData, FontDefinitions, FontFamily, Pos2, RawInput, Rect, ViewportId, vec2,
};
use mousedraw_canvas::{Brush, Depth, Document, Editor, Tool, rgba16};
use std::{path::PathBuf, time::Duration};

pub struct Desk {
    pub context: Context,
    pub fonts: FontDefinitions,
    pub data: PathBuf,
    pub android: bool,
    pub size: [u32; 2],
    pub ppp: f32,
    pub max_texture: usize,
    pub backend: String,
    pub raw: RawInput,
    pub requests: Vec<Request>,
    pub refresh: f32,
    pub editor: Editor,
    pub paint: crate::paint::Paint,
    pub view: View,
    pub projection: Projection,
    pub input: Input,
    pub brushes: [Brush; 3],
    pub tool: Tool,
    pub color: [u8; 3],
    pub background: [u8;3],
    pub controls: crate::gesture::Controls,
    pub focus: bool,
    pub rulers:bool,
    pub grid:bool,
    pub brush_open: bool,
    pub history_open: bool,
    pub prediction: bool,
    pub finger_paint: bool,
    pub seed: u64,
    pub panel: bool,
    pub panel_w: f32,
    pub close: bool,
    pub message: String,
    pub keyboard: bool,
    pub frame_count: u64,
    pub now: f64,
    pub timing: crate::timing::Timing,
}

pub fn slot(t: Tool) -> usize {
    match t {
        Tool::Brush => 0,
        Tool::Eraser => 1,
        Tool::Smudge => 2,
    }
}
impl Desk {
    pub fn new(data: PathBuf, android: bool, font: Option<Vec<u8>>) -> Self {
        let mut fonts = FontDefinitions::default();
        fonts.font_data.insert("lucide".into(),FontData::from_static(lucide_icons::LUCIDE_FONT_BYTES).into());
        fonts.families.insert(FontFamily::Name("lucide".into()),vec!["lucide".into()]);
        if let Some(bytes) = font {
            let font = FontData::from_owned(bytes);
            fonts.font_data.insert("system-cjk".into(), font.into());
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .push("system-cjk".into());
            }
        }
        let doc = Document::new(1920, 1080, Depth::Sixteen).unwrap();
        let view = View::new(doc.dimensions());
        let mut desk = Self {
            context: Context::default(),
            fonts,
            data,
            android,
            size: [0, 0],
            ppp: 1.,
            max_texture: 4096,
            backend: String::new(),
            raw: RawInput::default(),
            requests: Vec::new(),
            refresh: 60.,
            editor: Editor::new(doc),
            paint: Default::default(),
            view,
            projection: Projection::default(),
            input: Input::default(),
            brushes: [
                Brush {
                    size: 18.,
                    minimum_size: 0.22,
                    ..Default::default()
                },
                Brush {
                    size: 48.,
                    hardness: 0.92,
                    ..Default::default()
                },
                Brush {
                    size: 66.,
                    hardness: 0.52,
                    ..Default::default()
                },
            ],
            tool: Tool::Brush,
            color: [157,23,39],
            background: [255;3],
            controls:crate::gesture::Controls{
                barrel:if android{crate::gesture::Barrel::Erase}else{crate::gesture::Barrel::Pick},
                ..Default::default()
            },
            focus:false,
            rulers:false,
            grid:false,
            brush_open:false,
            history_open:false,
            prediction: true,
            finger_paint: false,
            seed: 0,
            panel: !android,
            panel_w: 239.,
            close: false,
            message: String::new(),
            keyboard: false,
            frame_count: 0,
            timing: Default::default(),
            now: 0.,
        };
        desk.reset_graphics();
        desk
    }
    pub fn reset_graphics(&mut self) {
        self.projection = Projection::default();
        self.context = Context::default();
        self.context.set_fonts(self.fonts.clone());
        self.configure_ui();
    }
    pub fn color16(&self) -> [u16; 4] {
        rgba16([self.color[0], self.color[1], self.color[2], 255])
    }
    pub fn brush(&self) -> &Brush {
        &self.brushes[slot(self.tool)]
    }
    pub fn brush_mut(&mut self) -> &mut Brush {
        &mut self.brushes[slot(self.tool)]
    }
    pub fn select_tool(&mut self, t: Tool) {
        if !self.editor.drawing() {
            self.tool = t;
            self.input.pan_tool = false;
            self.input.picker = false;
        }
    }
    pub fn interrupt(&mut self) {
        self.finish_ink();
        if let Some((_, _, button)) = self.input.ui.take() {
            let pos = egui::pos2(-999., -999.);
            self.raw.events.push(egui::Event::PointerButton {
                pos,
                button,
                pressed: false,
                modifiers: self.raw.modifiers,
            });
        }
        self.input = Input::default();
        self.raw.events.push(egui::Event::PointerGone);
    }
    pub fn event(&mut self, event: Event) {
        match event {
            Event::Pointer(p) => self.pointer(p),
            Event::Scroll { x, y, dx, dy } => {
                let pos = egui::pos2(x / self.ppp, y / self.ppp);
                if self.in_canvas(pos) && !self.editor.drawing() {
                    let delta=dy.clamp(-250.,250.);
                    if self.raw.modifiers.alt{
                        self.view.gesture(pos,pos,1.,(-delta.signum()*5.).to_radians());
                    }else{
                        self.view.gesture(pos,pos,(delta*0.0016).exp(),0.);
                    }
                } else {
                    self.raw.events.push(egui::Event::PointerMoved(pos));
                    self.raw.events.push(egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: vec2(dx, dy),
                        modifiers: self.raw.modifiers,
                    });
                }
            }
            Event::Modifiers(m) => self.raw.modifiers = m,
            Event::Ui(ev) => {
                if !self.shortcut(&ev) {
                    self.raw.events.push(ev);
                }
            }
            Event::Paste(s) => self.raw.events.push(egui::Event::Paste(s)),
            Event::Focus(f) => {
                self.raw.focused = f;
                if !f {
                    self.interrupt();
                    self.raw.modifiers = Default::default();
                }
                self.raw.events.push(egui::Event::WindowFocused(f));
            }
            Event::RefreshHz(hz) => {
                if hz.is_finite() {
                    self.refresh = hz.clamp(24., 480.)
                }
            }
            Event::MemoryPressure => {
                self.projection = Projection::default();
                self.editor.set_history_limit(64 << 20, 32);
            }
            Event::Pause | Event::Interrupted => self.interrupt(),
            Event::Resume => self.raw.focused = true,
            Event::Back => {
                if self.input.contact.is_some() {
                    self.paint.cancel(&mut self.editor);
                    self.timing.cancel();
                    self.input = Input::default();
                } else if self.close {
                    self.close = false;
                } else if self.editor.unsaved() {
                    self.close = true;
                } else {
                    self.requests.push(Request::Exit);
                }
            }
            Event::Status(msg) => self.message = msg,
            Event::Open(_) | Event::SavePath(_) => {
                self.message = "此开发版本尚未启用文件交换".into()
            }
        }
    }
    pub fn finish_ink(&mut self){
        self.paint.finish_all(&mut self.editor,&mut self.timing);
        self.input.contact=None;
        self.input.last=None;
    }
    pub fn undo(&mut self){
        self.finish_ink();
        self.editor.undo();
    }
    pub fn run(&mut self, time: Duration) -> (egui::FullOutput, Option<Duration>) {
        self.paint.poll(&mut self.editor,&mut self.timing);
        if let Some(p)=self.input.gesture.timer(&self.context){self.pick(p);}
        self.frame_count += 1;
        self.now = time.as_secs_f64();
        let size = vec2(self.size[0] as f32, self.size[1] as f32) / self.ppp;
        self.raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, size));
        self.raw.max_texture_side = Some(self.max_texture);
        self.raw.time = Some(self.now);
        self.raw.predicted_dt = 1. / self.refresh;
        self.raw
            .viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(self.ppp);
        let ctx = self.context.clone();
        let raw = self.raw.take();
        let out = ctx.run(raw, |ctx| self.ui(ctx));
        let input = ctx.wants_keyboard_input();
        if input != self.keyboard {
            self.requests.push(Request::Keyboard(input));
            self.keyboard = input;
        }
        for cmd in &out.platform_output.commands {
            if let egui::OutputCommand::CopyText(s) = cmd {
                self.requests.push(Request::Copy(s.clone()));
            }
        }
        let next = out
            .viewport_output
            .get(&ViewportId::ROOT)
            .map(|o| o.repaint_delay)
            .filter(|&d| d < Duration::from_secs(3600));
        (out, if self.paint.busy() && (self.paint.backlog()>0||self.input.contact.is_none()) {Some(Duration::ZERO)} else {next})
    }
}
