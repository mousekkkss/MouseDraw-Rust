use egui::{Key, Modifiers};

pub(crate) fn modifiers(bits: i32) -> Modifiers {
    Modifiers {
        alt: bits & 1 != 0,
        ctrl: bits & 2 != 0,
        shift: bits & 4 != 0,
        mac_cmd: false,
        command: bits & (2 | 8) != 0,
    }
}

/// android.view.KeyEvent key codes. Text comes through the Unicode / IME path.
pub(crate) fn key(code: i32) -> Option<Key> {
    use Key::*;
    const LETTERS: [Key; 26] = [
        A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y, Z,
    ];
    const NUMBERS: [Key; 10] = [
        Num0, Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9,
    ];
    const FUNCTION: [Key; 12] = [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12];
    Some(match code {
        7..=16 => NUMBERS[(code - 7) as usize],
        19 => ArrowUp,
        20 => ArrowDown,
        21 => ArrowLeft,
        22 => ArrowRight,
        29..=54 => LETTERS[(code - 29) as usize],
        55 | 159 => Comma,
        56 | 158 => Period,
        61 => Tab,
        62 => Space,
        66 | 160 => Enter,
        67 => Backspace,
        68 => Backtick,
        69 | 156 => Minus,
        70 | 161 => Equals,
        71 => OpenBracket,
        72 => CloseBracket,
        73 => Backslash,
        74 => Semicolon,
        75 => Quote,
        76 | 154 => Slash,
        81 | 157 => Plus,
        92 => PageUp,
        93 => PageDown,
        111 => Escape,
        112 => Delete,
        122 => Home,
        123 => End,
        124 => Insert,
        131..=142 => FUNCTION[(code - 131) as usize],
        144..=153 => NUMBERS[(code - 144) as usize],
        _ => return None,
    })
}
