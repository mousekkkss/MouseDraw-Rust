//! A hardware keyboard may operate the open calculator directly. Do not
//! focus a text field just to capture those keys on a touch device: that
//! would also request the system software keyboard.
use egui::{Event, Key, Ui};

pub(super) fn press(text: &mut String, fresh: &mut bool, key: &str) {
    match key {
        "退格" => { text.pop(); }
        "清空" => text.clear(),
        _ => {
            if *fresh || (text.as_str() == "0" && key != ".") {
                text.clear();
            }
            if key == "." && text.is_empty() {
                text.push('0');
            }
            if text.len() < 8 && (key != "." || !text.contains('.')) {
                text.push_str(key);
            }
        }
    }
    *fresh = false;
}

pub(super) fn physical(ui: &Ui, text: &mut String, fresh: &mut bool) {
    if !ui.is_enabled() || ui.memory(|m| m.any_popup_open()) { return; }
    let mut changed = false;
    ui.input(|input| {
        // Platforms may emit both Key and Text. Only the former belongs
        // to this calculator when no editor owns the text input channel.
        for event in &input.events {
            let Event::Key { key, pressed: true, modifiers, .. } = event else { continue; };
            if *modifiers != egui::Modifiers::NONE { continue; }
            let digit = match key {
                Key::Num0 => "0", Key::Num1 => "1", Key::Num2 => "2", Key::Num3 => "3",
                Key::Num4 => "4", Key::Num5 => "5", Key::Num6 => "6", Key::Num7 => "7",
                Key::Num8 => "8", Key::Num9 => "9",
                Key::Comma | Key::Period => ".", Key::Backspace => "退格", Key::Delete => "清空",
                Key::Enter | Key::Escape => break,
                _ => continue,
            };
            press(text, fresh, digit);
            changed = true;
        }
    });
    if changed {
        ui.ctx().request_repaint();
    }
}
