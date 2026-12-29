//! Local configuration stores command identifiers only, never tool data.
use super::catalog::{CATALOG, COUNT, Command, get, valid_chord};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::Read,
    path::Path,
};

const MAX_BYTES: usize = 256 * 1024;
pub const MAX_KEYS: usize = 8;
pub const MAX_PINS: usize = 16;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    #[default]
    Ps,
    Csp,
}
impl Profile {
    pub fn title(self) -> &'static str {
        match self {
            Self::Ps => "Photoshop",
            Self::Csp => "CLIP STUDIO PAINT",
        }
    }
}

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Wheel {
    #[default]
    Zoom,
    Turn,
    Size,
    ScrollY,
    ScrollX,
    Disabled,
}
impl Wheel {
    pub const ALL: [Self; 6] = [
        Self::Zoom,
        Self::Turn,
        Self::Size,
        Self::ScrollY,
        Self::ScrollX,
        Self::Disabled,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Zoom => "缩放画布",
            Self::Turn => "旋转视图",
            Self::Size => "笔刷大小",
            Self::ScrollY => "上下平移",
            Self::ScrollX => "左右平移",
            Self::Disabled => "关闭",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Extras {
    pub pins: Vec<u16>,
    pub show_pins: bool,
    pub wheel: [Wheel; 4],
}
impl Default for Extras {
    fn default() -> Self {
        Self {
            pins: vec![26, 27, 209, 235],
            show_pins: false,
            wheel: [Wheel::Zoom, Wheel::Turn, Wheel::Zoom, Wheel::Zoom],
        }
    }
}

type Keys = BTreeMap<u16, Vec<String>>;
type ExternalKeys = BTreeMap<String, Vec<String>>;
pub type Index = BTreeMap<String, u16>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Bindings {
    pub profile: Profile,
    overrides: [Keys; 2],
    pub temporary: bool,
    pub extras: Extras,
}
impl Default for Bindings {
    fn default() -> Self {
        Self {
            profile: Profile::Ps,
            overrides: Default::default(),
            temporary: true,
            extras: Extras::default(),
        }
    }
}

// Retain the earlier .json field names for two-way interchange. An absent
// key inherits a default, an explicit [] disables that shortcut.
#[derive(Serialize, Deserialize)]
struct Exchange {
    profile: Profile,
    #[serde(deserialize_with = "bindings_map")]
    ps: ExternalKeys,
    #[serde(deserialize_with = "bindings_map")]
    csp: ExternalKeys,
    #[serde(default = "yes")]
    temporary: bool,
    #[serde(default)]
    shortcuts: Extras,
}
fn yes() -> bool {
    true
}

fn bindings_map<'de, D: serde::Deserializer<'de>>(d: D) -> Result<ExternalKeys, D::Error> {
    struct Entries;
    impl<'de> serde::de::Visitor<'de> for Entries {
        type Value = ExternalKeys;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a map of command names and shortcuts")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut input: A,
        ) -> Result<Self::Value, A::Error> {
            let mut result = ExternalKeys::new();
            while let Some((name, keys)) = input.next_entry::<String, Vec<String>>()? {
                if result.len() >= COUNT as usize + 1 || result.insert(name, keys).is_some() {
                    return Err(serde::de::Error::custom("命令字段重复或数量过多"));
                }
            }
            Ok(result)
        }
    }
    d.deserialize_map(Entries)
}

fn checked_keys(values: Vec<String>) -> Result<Vec<String>, String> {
    if values.len() > MAX_KEYS || values.iter().any(|k| k.len() > 36 || !valid_chord(k)) {
        return Err("键名或组合格式不正确，每项最多可设置 8 个快捷键".into());
    }
    let mut result = Vec::new();
    for key in values {
        if !result.contains(&key) {
            result.push(key);
        }
    }
    Ok(result)
}
fn decode_profile(mut external: ExternalKeys) -> Result<Keys, String> {
    // The public command table groups ordinary export and web export as C009.
    // If only one of the older commands changed, inherit the other one's key.
    if external.contains_key("exportWeb") || external.contains_key("export") {
        let mut export = external
            .remove("export")
            .unwrap_or_else(|| vec!["Ctrl+Alt+Shift+W".into()]);
        let web = external
            .remove("exportWeb")
            .unwrap_or_else(|| vec!["Ctrl+Alt+Shift+S".into()]);
        export.extend(web);
        external.insert("export".into(), export);
    }
    let mut map = Keys::new();
    for (name, values) in external {
        let entry = CATALOG
            .iter()
            .find(|c| c.name == name || c.id == name)
            .ok_or("键位文件包含未知命令，请确认文件版本")?;
        if map.insert(entry.code, checked_keys(values)?).is_some() {
            return Err(format!("命令 {} 使用了重复的标识", entry.id));
        }
    }
    // Pre-0.10 keymaps may explicitly use Delete for a different action.
    if !map.contains_key(&117) && map.values().flatten().any(|key| key == "Delete") {
        map.insert(117, Vec::new());
    }
    Ok(map)
}

fn encode_profile(map: &Keys) -> ExternalKeys {
    let mut result = ExternalKeys::new();
    for (&code, keys) in map {
        if let Some(c) = get(code) {
            result.insert(c.name.into(), keys.clone());
            if c.code == 9 {
                result.insert("exportWeb".into(), Vec::new());
            }
        }
    }
    result
}

impl Bindings {
    fn list(&self) -> &Keys {
        &self.overrides[self.profile as usize]
    }
    fn list_mut(&mut self) -> &mut Keys {
        &mut self.overrides[self.profile as usize]
    }
    pub fn custom(&self, code: u16) -> bool {
        self.list().contains_key(&code)
    }
    pub fn keys(&self, c: &'static Command) -> &[String] {
        self.list()
            .get(&c.code)
            .map_or_else(|| c.defaults(self.profile), Vec::as_slice)
    }
    pub fn owner(&self, key: &str) -> Option<&'static Command> {
        CATALOG
            .iter()
            .find(|c| self.keys(c).iter().any(|k| k == key))
    }
    pub fn index(&self) -> Result<Index, String> {
        let mut index = Index::new();
        for c in CATALOG.iter() {
            for k in self.keys(c) {
                if let Some(conflict) = index.insert(k.clone(), c.code) {
                    let old = get(conflict).unwrap();
                    return Err(format!(
                        "{} 方案中，{} 同时分配给「{}」和「{}」",
                        self.profile.title(),
                        k,
                        old.title,
                        c.title
                    ));
                }
            }
        }
        Ok(index)
    }
    fn validate(&self) -> Result<(), String> {
        let mut test = self.clone();
        for p in [Profile::Ps, Profile::Csp] {
            test.profile = p;
            test.index()?;
        }
        let pins = &self.extras.pins;
        if pins.len() > MAX_PINS
            || pins.iter().any(|&v| get(v).is_none())
            || pins.iter().copied().collect::<BTreeSet<_>>().len() != pins.len()
        {
            return Err("快捷栏包含无效或重复命令".into());
        }
        Ok(())
    }
    fn store(&mut self, c: &'static Command, keys: Vec<String>) {
        if keys == c.defaults(self.profile) {
            self.list_mut().remove(&c.code);
        } else {
            self.list_mut().insert(c.code, keys);
        }
    }
    pub fn remove(&mut self, c: &'static Command, key: &str) {
        let mut keys = self.keys(c).to_vec();
        keys.retain(|k| k != key);
        self.store(c, keys);
    }
    pub fn assign(&mut self, c: &'static Command, key: &str) -> Result<(), String> {
        if !valid_chord(key) {
            return Err("空格和 Esc 为保留键，请选择字母、数字、功能键或常用符号".into());
        }
        let mut values = self.keys(c).to_vec();
        values.retain(|k| k != key);
        if values.len() >= MAX_KEYS {
            return Err("此命令已有 8 个键位，请先移除一个".into());
        }
        if let Some(old) = self.owner(key).filter(|old| old.code != c.code) {
            self.remove(old, key);
        }
        values.insert(0, key.into());
        self.store(c, values);
        Ok(())
    }
    pub fn restore(&mut self, c: &'static Command) {
        for key in c.defaults(self.profile) {
            if let Some(other) = self.owner(key).filter(|other| other.code != c.code) {
                self.remove(other, key);
            }
        }
        self.list_mut().remove(&c.code);
    }
    pub fn reset(&mut self) {
        self.list_mut().clear();
    }
    pub fn pin(&mut self, code: u16) -> Result<(), String> {
        let pins = &mut self.extras.pins;
        if let Some(i) = pins.iter().position(|v| *v == code) {
            pins.remove(i);
        } else if pins.len() < MAX_PINS && get(code).is_some() {
            pins.push(code);
        } else {
            return Err("快捷栏最多可固定 16 项".into());
        }
        Ok(())
    }
    pub fn from_json(data: &[u8]) -> Result<Self, String> {
        if data.len() > MAX_BYTES {
            return Err("键位文件不能超过 256 KiB".into());
        }
        let raw: Exchange =
            serde_json::from_slice(data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(data))
                .map_err(|e| format!("键位文件格式错误  {e}"))?;
        let result = Self {
            profile: raw.profile,
            temporary: raw.temporary,
            extras: raw.shortcuts,
            overrides: [decode_profile(raw.ps)?, decode_profile(raw.csp)?],
        };
        result.validate()?;
        Ok(result)
    }
    pub fn to_json(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        let raw = Exchange {
            profile: self.profile,
            temporary: self.temporary,
            shortcuts: self.extras.clone(),
            ps: encode_profile(&self.overrides[0]),
            csp: encode_profile(&self.overrides[1]),
        };
        let bytes = serde_json::to_vec_pretty(&raw).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_BYTES {
            return Err("键位文件不能超过 256 KiB".into());
        }
        Ok(bytes)
    }
    pub fn read(path: &Path) -> Result<Self, String> {
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|f| f.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes))
            .map_err(|e| format!("无法读取键位  {e}"))?;
        Self::from_json(&bytes)
    }
    pub fn write(&self, path: &Path) -> Result<(), String> {
        let bytes = self.to_json()?;
        if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(dir).map_err(|e| format!("无法创建键位目录  {e}"))?;
        }
        crate::brushes::atomic_write(path, &bytes)
    }
}
