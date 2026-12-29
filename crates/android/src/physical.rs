//! Physical keyboard distinctions which cannot survive egui::Key.
pub(crate) fn name(code: i32) -> Option<&'static str> {
    const DIGITS: [&str;10] = [
        "Numpad0","Numpad1","Numpad2","Numpad3","Numpad4",
        "Numpad5","Numpad6","Numpad7","Numpad8","Numpad9",
    ];
    Some(match code {
        115 => "CapsLock",
        144..=153 => DIGITS[(code - 144) as usize],
        154 => "NumpadDivide",
        155 => "NumpadMultiply",
        156 => "NumpadSubtract",
        157 => "NumpadAdd",
        158 | 159 => "NumpadDecimal",
        160 => "NumpadEnter",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keypad_bindings_are_distinct_from_the_main_row_and_enter() {
        for n in 0..10 {
            assert_eq!(name(n + 7), None);
            assert_eq!(name(n + 144).unwrap(), format!("Numpad{n}"));
        }
        assert_eq!(name(66), None);
        assert_eq!(name(160), Some("NumpadEnter"));
        assert_eq!(name(155), Some("NumpadMultiply"));
        assert_eq!(name(115), Some("CapsLock"));
        assert_eq!(name(4), None);
    }
}
