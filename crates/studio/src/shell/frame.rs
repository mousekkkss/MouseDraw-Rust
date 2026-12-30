use crate::{
    Request, WindowOp,
    desk::Desk,
    dock::chrome::{cell, glyph},
    widgets::color,
};
use egui::{Color32 as C, Rect, Sense, Stroke, StrokeKind, Ui, vec2};
use lucide_icons::Icon;

impl Desk {
    pub fn window_drag(&mut self, ui: &Ui, rect: Rect) {
        if self.shell.window_width() == 0. || !rect.is_positive() {
            return;
        }
        let response = ui.interact(rect, ui.id().with("window-move"), Sense::click_and_drag());
        if crate::widgets::double(&response) {
            self.requests
                .push(Request::Window(WindowOp::ToggleMaximize));
        } else if response.drag_started_by(egui::PointerButton::Primary) {
            // A native move loop may consume the next button-up event.
            self.interrupt();
            self.requests.push(Request::Window(WindowOp::StartDrag));
        }
    }
    pub fn window_buttons(&mut self, ui: &mut Ui, rect: Rect) {
        if self.shell.window_width() == 0. || rect.width() < 98. {
            return;
        }
        let c = color(ui);
        for (i, tip) in [
            "最小化",
            if self.shell.maximized {
                "还原"
            } else {
                "最大化"
            },
            "关闭",
        ]
        .into_iter()
        .enumerate()
        {
            let r = cell(
                rect.right() - 102. + 34. * i as f32,
                rect.center().y - 16.,
                34.,
                32.,
            );
            let response = ui
                .interact(r, ui.id().with(("window", i)), Sense::click())
                .on_hover_text(tip);
            let hot = response.hovered();
            if hot {
                ui.painter().rect_filled(
                    r,
                    3.,
                    if i == 2 {
                        C::from_rgb(196, 43, 58)
                    } else {
                        c.hover
                    },
                );
            }
            let tint = if hot && i == 2 {
                C::WHITE
            } else if hot {
                c.text
            } else {
                c.sub
            };
            if i == 1 {
                let mut a = Rect::from_center_size(r.center(), vec2(10., 10.));
                if self.shell.maximized {
                    a = a.shrink(0.7);
                    ui.painter().rect_stroke(
                        a.translate(vec2(1.2, -1.2)),
                        1.,
                        Stroke::new(1., tint),
                        StrokeKind::Inside,
                    );
                    a = a.translate(vec2(-1.2, 1.2));
                    ui.painter()
                        .rect_filled(a, 1., if hot { c.hover } else { self.shell.panel() });
                }
                ui.painter()
                    .rect_stroke(a, 1., Stroke::new(1., tint), StrokeKind::Inside);
            } else {
                glyph(ui, r, if i == 0 { Icon::Minus } else { Icon::X }, 14., tint);
            }
            if response.clicked() {
                match i {
                    0 => self.requests.push(Request::Window(WindowOp::Minimize)),
                    1 => self
                        .requests
                        .push(Request::Window(WindowOp::ToggleMaximize)),
                    _ => self.prompt_close(true),
                }
            }
        }
    }
    pub(crate) fn fullscreen(&mut self) {
        self.requests
            .push(Request::Window(WindowOp::ToggleFullscreen));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fullscreen_waits_for_the_platform_and_does_not_replace_focus_mode() {
        for android in [false, true] {
            let mut desk = Desk::new(Default::default(), android, None);
            desk.gallery.open = false;
            let key = desk.projects.current.key;
            let revision = desk.editor.revision();
            let prior = desk.requests.len();
            for (pressed, repeat) in [(true, false), (true, true), (false, false)] {
                desk.event(crate::Event::Ui(egui::Event::Key {
                    key: egui::Key::F11,
                    physical_key: Some(egui::Key::F11),
                    pressed,
                    repeat,
                    modifiers: egui::Modifiers::default(),
                }));
            }
            assert_eq!(desk.requests.len(), prior + 1);
            assert!(matches!(desk.requests.pop(), Some(Request::Window(WindowOp::ToggleFullscreen))));
            assert!(!desk.shell.fullscreen && !desk.focus);
            desk.event(crate::Event::WindowState {
                custom: false,
                maximized: false,
                fullscreen: true,
            });
            assert!(desk.run_command(237));
            assert!(desk.shell.fullscreen && desk.focus);
            assert!(desk.run_command(237));
            assert!(matches!(desk.requests.pop(), Some(Request::Window(WindowOp::ToggleFullscreen))));
            assert!(!desk.focus);
            desk.event(crate::Event::WindowState {
                custom: false,
                maximized: false,
                fullscreen: false,
            });
            assert!(desk.run_command(235));
            assert!(desk.focus && !desk.shell.fullscreen);
            assert_eq!(desk.projects.current.key, key);
            assert_eq!(desk.editor.revision(), revision);
        }
    }
}
