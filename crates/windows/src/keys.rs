use arboard::Clipboard;
use egui::{Event as Ui, Key, Modifiers};
use mousedraw_studio::{App, Event};
use winit::event::{Ime, KeyEvent};
use winit::keyboard::{Key as WinitKey, KeyCode, ModifiersState, PhysicalKey};

pub fn modifiers(state: ModifiersState) -> Modifiers {
    Modifiers {
        alt: state.alt_key(),
        ctrl: state.control_key(),
        shift: state.shift_key(),
        command: state.control_key(),
        mac_cmd: false,
    }
}

pub fn paste(app: &mut App) {
    match Clipboard::new().and_then(|mut c| c.get_text()) {
        Ok(text) => app.event(Event::Paste(text.replace("\r\n", "\n"))),
        Err(_) => app.event(Event::Status("剪贴板中没有可用的文本".into())),
    }
}

pub fn copy(app: &mut App, text: String) {
    if Clipboard::new().and_then(|mut c| c.set_text(text)).is_err() {
        app.event(Event::Status("无法写入剪贴板，请稍后再试".into()));
    }
}

pub fn ime(event: Ime) -> Ui {
    Ui::Ime(match event {
        Ime::Enabled => egui::ImeEvent::Enabled,
        Ime::Preedit(text, _) => egui::ImeEvent::Preedit(text),
        Ime::Commit(text) => egui::ImeEvent::Commit(text),
        Ime::Disabled => egui::ImeEvent::Disabled,
    })
}

fn physical_key(key: PhysicalKey) -> Option<Key> {
    let PhysicalKey::Code(code) = key else {
        return None;
    };
    match code {
        KeyCode::NumpadEnter => Some(Key::Enter),
        KeyCode::NumpadAdd => Some(Key::Plus),
        KeyCode::NumpadSubtract => Some(Key::Minus),
        KeyCode::NumpadDivide => Some(Key::Slash),
        KeyCode::NumpadDecimal => Some(Key::Period),
        KeyCode::BracketLeft => Some(Key::OpenBracket),
        KeyCode::BracketRight => Some(Key::CloseBracket),
        _ => {
            // Winit's KeyA..KeyZ, Digit0..Digit9 and F1..F35, independent
            // of the current language or whether an IME owns the keystroke.
            let name = format!("{code:?}");
            Key::from_name(name.strip_prefix("Key").unwrap_or(&name))
        }
    }
}

pub fn keyboard(app: &mut App, event: KeyEvent, modifiers: Modifiers) {
    let pressed = event.state.is_pressed();
    // Preserve keypad identity and platform-specific keys (e.g. CapsLock).
    // Let the workbench bind commands before converting a chord to Copy,
    // Cut or Paste. Text editors and the IME keep the normal path below.
    if let PhysicalKey::Code(code) = event.physical_key
        && app.shortcut_key(&format!("{code:?}"), pressed, event.repeat, modifiers)
    {
        return;
    }
    let physical_key = physical_key(event.physical_key);
    let logical = match &event.logical_key {
        WinitKey::Character(value) => Key::from_name(value.as_str()),
        WinitKey::Named(value) => Key::from_name(&format!("{value:?}")),
        _ => None,
    };
    if let Some(key) = logical.or(physical_key) {
        let ctrl = modifiers.ctrl && !modifiers.alt;
        let shift = modifiers.shift && !modifiers.ctrl && !modifiers.alt;
        // Send one semantic event per clipboard operation, even if a key
        // repeats. Preserve Ctrl+Shift+C for application shortcuts.
        if key == Key::Copy || (ctrl && !modifiers.shift && matches!(key, Key::C | Key::Insert)) {
            if pressed && !event.repeat {
                app.event(Event::Ui(Ui::Copy));
            }
            return;
        }
        if key == Key::Cut
            || (ctrl && !modifiers.shift && key == Key::X)
            || (shift && key == Key::Delete)
        {
            if pressed && !event.repeat {
                app.event(Event::Ui(Ui::Cut));
            }
            return;
        }
        if key == Key::Paste || (ctrl && key == Key::V) || (shift && key == Key::Insert) {
            if pressed && !event.repeat {
                paste(app);
            }
            return;
        }
        app.event(Event::Ui(Ui::Key {
            key,
            physical_key,
            pressed,
            repeat: event.repeat,
            modifiers,
        }));
    }
    // Windows represents AltGr as Ctrl+Alt. Suppress shortcuts and controls
    // from the text stream without swallowing printable AltGr characters.
    if pressed
        && modifiers.ctrl == modifiers.alt
        && let Some(text) = event.text
        && !text.is_empty()
        && !text.chars().any(char::is_control)
    {
        app.event(Event::Ui(Ui::Text(text.to_string())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_keys_do_not_depend_on_ime() {
        for (code, key) in [
            (KeyCode::KeyZ, Key::Z),
            (KeyCode::BracketLeft, Key::OpenBracket),
            (KeyCode::NumpadEnter, Key::Enter),
            (KeyCode::Digit9, Key::Num9),
            (KeyCode::F12, Key::F12),
        ] {
            assert_eq!(physical_key(PhysicalKey::Code(code)), Some(key));
        }
        let keys = modifiers(ModifiersState::CONTROL | ModifiersState::SHIFT);
        assert!(keys.command && keys.shift && keys.ctrl && !keys.mac_cmd);
    }
}
