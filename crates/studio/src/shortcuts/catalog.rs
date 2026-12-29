//! Public command numbers are the join key for dispatch, JSON and the UI.
use super::config::Profile;
use std::sync::LazyLock;

pub const COUNT: u16 = 469;
pub const SEARCH: &str = "Ctrl+Shift+P";

pub struct Command {
    pub code: u16,
    pub id: &'static str,
    pub group: &'static str,
    pub title: &'static str,
    pub name: &'static str,
    pub defaults: [Vec<String>; 2],
    search: String,
}

impl Command {
    pub fn defaults(&self, profile: Profile) -> &[String] {
        &self.defaults[profile as usize]
    }
    pub fn matches(&self, query: &str, active: &[String]) -> bool {
        query.split_whitespace().all(|word| {
            self.search.contains(word)
                || active.iter().any(|k| k.to_ascii_lowercase().contains(word))
        })
    }
    pub fn tool(&self) -> bool {
        self.name.starts_with("tool.")
    }
    pub fn repeatable(&self) -> bool {
        matches!(
            self.code,
            26 | 27 | 154 | 155 | 157..=160 | 211 | 212 | 306 | 307 | 311 | 312
        )
    }
}

pub fn query(text: &str) -> String {
    let q = text.trim().to_ascii_lowercase().replace('＋', "+");
    let mut words = q.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.contains('+') {
        words = words.replace(" +", "+").replace("+ ", "+");
    }
    words
}

fn keys(text: &str) -> Vec<String> {
    text.split('、')
        .filter(|s| !s.is_empty() && *s != "—")
        .map(str::to_owned)
        .collect()
}

pub static CATALOG: LazyLock<Vec<Command>> = LazyLock::new(|| {
    let rows = include_str!("../../../../docs/commands.tsv")
        .lines()
        .skip(1);
    let mut names = include_str!("../../../../docs/key-ids.tsv").lines().skip(1);
    let mut result = Vec::with_capacity(COUNT.into());
    for row in rows {
        let mut cells = row.split('\t');
        let id = cells.next().unwrap();
        let code = id.strip_prefix('C').unwrap().parse::<u16>().unwrap();
        let (mapped, name) = names.next().unwrap().split_once('\t').unwrap();
        assert_eq!(code as usize, result.len() + 1);
        assert_eq!(id, mapped);
        let group = cells.next().unwrap();
        let title = cells.next().unwrap();
        let defaults = [keys(cells.next().unwrap()), keys(cells.next().unwrap())];
        let search = format!("{id} {group} {title} {name}").to_ascii_lowercase();
        result.push(Command {
            code,
            id,
            group,
            title,
            name,
            defaults,
            search,
        });
    }
    assert_eq!(result.len(), usize::from(COUNT));
    assert!(names.next().is_none());
    result
});

pub fn get(code: u16) -> Option<&'static Command> {
    CATALOG.get(usize::from(code.checked_sub(1)?))
}

pub fn valid_chord(chord: &str) -> bool {
    let mut name = chord;
    for prefix in ["Ctrl+", "Alt+", "Shift+"] {
        name = name.strip_prefix(prefix).unwrap_or(name);
    }
    if name.len() == 1 {
        let b = name.as_bytes()[0];
        return b.is_ascii_uppercase() || b.is_ascii_digit() || b"=-~;,./'\\[]".contains(&b);
    }
    if let Some(f) = name.strip_prefix('F') {
        return !f.starts_with('0')
            && !f.starts_with('+')
            && f.parse::<u8>().is_ok_and(|v| (1..=24).contains(&v));
    }
    if let Some(n) = name.strip_prefix("Numpad") {
        return n.len() == 1 && n.as_bytes()[0].is_ascii_digit()
            || matches!(
                n,
                "Enter" | "Add" | "Subtract" | "Divide" | "Multiply" | "Decimal"
            );
    }
    matches!(
        name,
        "Delete"
            | "Backspace"
            | "Insert"
            | "Home"
            | "End"
            | "PageDown"
            | "PageUp"
            | "Enter"
            | "Tab"
            | "CapsLock"
            | "ArrowLeft"
            | "ArrowRight"
            | "ArrowUp"
            | "ArrowDown"
    )
}

/// Map both physical key names and egui fallback names to the same symbols.
/// Winit preserves the distinction between the keypad and the top number row.
pub fn canonical(name: &str) -> &str {
    match name {
        "BracketLeft" | "OpenBracket" | "OpenCurlyBracket" => "[",
        "BracketRight" | "CloseBracket" | "CloseCurlyBracket" => "]",
        "Backquote" | "Backtick" => "~",
        "Minus" => "-",
        "Equal" | "Equals" | "Plus" => "=",
        "Comma" => ",",
        "Period" => ".",
        "Slash" | "Questionmark" => "/",
        "Backslash" | "Pipe" => "\\",
        "Quote" => "'",
        "Semicolon" | "Colon" => ";",
        _ if name.starts_with("Key") && name.len() == 4 => &name[3..],
        _ if name.starts_with("Digit") && name.len() == 6 => &name[5..],
        _ if name.starts_with("Num") && name.len() == 4 => &name[3..],
        _ => name,
    }
}

pub fn chord(key: &str, modifiers: egui::Modifiers) -> String {
    let mut result = String::with_capacity(28);
    if modifiers.ctrl || modifiers.command || modifiers.mac_cmd {
        result.push_str("Ctrl+");
    }
    if modifiers.alt {
        result.push_str("Alt+");
    }
    if modifiers.shift {
        result.push_str("Shift+");
    }
    result.push_str(key);
    result
}
