//! One portable spelling for a relative path on every device. Even on
//! Linux, reject aliases and special filenames accepted by Win32.
use crate::{DENIED, INVALID, Result};

pub const INTERNAL: &str = ".mousedraw-exchange";
pub const PATH: usize = 1024;
pub const DEPTH: usize = 16;

pub fn sensitive(s: &str) -> bool {
    s.split(['.', '/', '\\', ':']).any(|part| {
        matches!(
            part.to_ascii_lowercase().as_str(),
            "prbr"
                | "przp"
                | "abr"
                | "tpl"
                | "sut"
                | "brush"
                | "brushes"
                | "brushset"
                | "mdbrush"
                | "presets"
                | "key"
                | "keys"
                | "keychain"
                | "keystore"
                | "jks"
                | "p12"
                | "pfx"
                | "pem"
                | "private_key"
                | "api_key"
                | "apikey"
                | "credentials"
                | "password"
                | "token"
                | "secrets"
                | "settings"
                | "preferences"
                | "config"
                | "配置"
                | "密钥"
                | "笔刷"
                | "笔刷库"
        )
    })
}

pub fn leaf(name: &str) -> Result<()> {
    if name.is_empty() || name.len()>240 || name.trim()!=name || name.starts_with('.')
        || name.ends_with('.') || name.chars().any(|c|c.is_control() || matches!(c,
            '/'|'\\'|':'|'<'|'>'|'|'|'?'|'*'|'"'|'~'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        || sensitive(name) {return Err(DENIED.into());}
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|s| {
        stem.strip_prefix(*s).is_some_and(|tail| {
            tail.chars().count() == 1
                && tail.contains([
                    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³',
                ])
        })
    }) {
        return Err(DENIED.into());
    }
    Ok(())
}

pub fn folder(path: &str) -> Result<()> {
    if path.is_empty() {
        return Ok(());
    }
    if path.len() > PATH || path.split('/').count() > DEPTH {
        return Err(DENIED.into());
    }
    for part in path.split('/') {
        leaf(part)?;
    }
    Ok(())
}

pub fn split(path: &str) -> Result<(&str, &str)> {
    folder(path)?;
    if path.is_empty() {
        return Err(DENIED.into());
    }
    Ok(path.rsplit_once('/').unwrap_or(("", path)))
}

pub fn join(parent: &str, name: &str) -> Result<String> {
    leaf(name)?;
    let path = if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    };
    folder(&path)?;
    Ok(path)
}

pub fn extension(name: &str) -> Result<String> {
    leaf(name)?;
    let ext = name.rsplit_once('.').ok_or(DENIED)?.1.to_ascii_lowercase();
    if !matches!(ext.as_str(), "mds" | "png" | "jpeg" | "jpg" | "webp") {
        return Err(DENIED.into());
    }
    Ok(ext)
}

pub fn token(s: &str) -> Result<()> {
    if s.len() != 32
        || !s
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        return Err(INVALID.into());
    }
    Ok(())
}
