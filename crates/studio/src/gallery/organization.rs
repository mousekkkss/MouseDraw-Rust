//! Explicit local migration. Read just the selected file and only the old
//! organization keys. No discovery of browser profiles or configuration.
use super::*;
use serde_json::{Map, Value};
use std::io::Read;

pub(super) struct Incoming {
    state: State,
    pub name: String,
    stars: bool,
    recent: bool,
    zoom: bool,
    view: bool,
}
impl Incoming {
    pub fn description(&self) -> String {
        let n = self
            .state
            .layout
            .stacks
            .iter()
            .map(|s| s.paths.len())
            .sum::<usize>();
        let mut parts = vec![format!(
            "{} 个堆叠，{} 个成员",
            self.state.layout.stacks.len(),
            n
        )];
        if self.stars {
            parts.push(format!("{} 项收藏", self.state.stars.len()));
        }
        if self.recent {
            parts.push(format!("{} 条最近记录", self.state.recent.len()));
        }
        parts.join("　")
    }
    fn apply(self, current: &mut State) {
        current.layout = self.state.layout;
        current.sort = self.state.sort;
        current.asc = self.state.asc;
        if self.stars {
            current.stars = self.state.stars;
        }
        if self.recent {
            current.recent = self.state.recent;
        }
        if self.view {
            current.view = self.state.view;
        }
        if self.zoom {
            current.zoom = self.state.zoom;
        }
    }
}

const INVALID: &str = "未找到可用的工程库布局，请选择导出的组织 JSON";
fn from_bytes(bytes: &[u8], ctx: &mousedraw_workset::Context) -> Result<Vec<Incoming>, String> {
    let source: Value = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    let map = source.as_object().ok_or(INVALID)?;
    let direct = source["stacks"].is_array() && source["order"].is_array();
    if direct {
        let state = State::from_legacy(bytes, "local")?;
        return Ok(vec![Incoming {
            state,
            name: "工程库布局".into(),
            stars: false,
            recent: false,
            zoom: false,
            view: false,
        }]);
    }
    let mut owners = BTreeSet::new();
    for key in map.keys() {
        let name = key.strip_prefix("md:").unwrap_or(key);
        if let Some(owner) = name.strip_prefix("gallery.layout.1:")
            && owner.len() <= 256
        {
            owners.insert(owner.to_owned());
            if owners.len() > 32 {
                return Err("导出记录包含过多工程库，请单独导出要迁移的库".into());
            }
        }
    }
    if owners.is_empty() {
        return Err(INVALID.into());
    }
    let get = |name: &str| map.get(&format!("md:{name}")).or_else(|| map.get(name));
    let mut imports = Vec::new();
    for (i, id) in owners.into_iter().enumerate() {
        ctx.checkpoint()?;
        let mut allowed = Map::new();
        let keys = [
            format!("gallery.layout.1:{id}"),
            format!("stars:{id}"),
            format!("recent:{id}"),
            "view".into(),
            "gallery.zoom".into(),
        ];
        for key in &keys {
            if let Some(value) = get(key) {
                allowed.insert(key.clone(), value.clone());
            }
        }
        let bytes = serde_json::to_vec(&allowed).map_err(|_| INVALID)?;
        let state = State::from_legacy(&bytes, &id)?;
        let name = if id == "local" {
            "本机工程".into()
        } else {
            let hint = state.layout.stacks.first().map_or("", |s| s.title.as_str());
            format!(
                "工程库 {}　{}",
                i + 1,
                hint.chars().take(21).collect::<String>()
            )
        };
        imports.push(Incoming {
            state,
            name,
            stars: allowed.contains_key(&keys[1]),
            recent: allowed.contains_key(&keys[2]),
            view: allowed.contains_key(&keys[3]),
            zoom: allowed.contains_key(&keys[4]),
        });
    }
    Ok(imports)
}
pub(super) fn read(
    path: PathBuf,
    cap: usize,
    ctx: &mousedraw_workset::Context,
) -> Result<Vec<Incoming>, String> {
    ctx.checkpoint()?;
    if !path.is_absolute() {
        return Err(INVALID.into());
    }
    let meta = std::fs::symlink_metadata(&path).map_err(|_| INVALID)?;
    let limit = (cap / 12).min(4 << 20);
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err("布局文件过大或来源不可用".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .map_err(|_| INVALID)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    if bytes.len() > limit {
        return Err(INVALID.into());
    }
    ctx.checkpoint()?;
    from_bytes(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes), ctx)
}
impl Gallery {
    pub(super) fn apply_layout(&mut self, import: Incoming) {
        import.apply(self.update());
        self.switch(Mode::Projects);
        self.notice("已导入本机整理记录，工程文件未移动");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_library_choices_and_layout_only_does_not_clear_favorites() {
        let ctx = mousedraw_workset::Context::standalone();
        let bytes=br#"{"md:gallery.layout.1:local":{"stacks":[],"order":["a.mds"],"manual":true},"gallery.layout.1:two":{"stacks":[],"order":[]},"stars:two":["x.mds"],"other":"ignored"}"#;
        let mut options = from_bytes(bytes, &ctx).unwrap();
        assert_eq!(options.len(), 2);
        let mut current = State::default();
        current.stars.insert("keep.mds".into());
        options.remove(0).apply(&mut current);
        assert!(current.stars.contains("keep.mds"));
        options.remove(0).apply(&mut current);
        assert!(current.stars.contains("x.mds"));
        assert!(!current.stars.contains("keep.mds"));
        assert!(from_bytes(b"{}", &ctx).is_err());
    }
}
