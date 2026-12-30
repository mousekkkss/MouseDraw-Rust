//! Reconstruct the two old browser stores without executing any script.
//! Images in the active slots are separately committed. Only a matching
//! token authorizes joining the parameters and the image record.
use super::*;

const SLOTS: [&str; 3] = ["brush", "eraser", "smudge"];
const FAVORITES: &str = "md:favoriteBrushes";
const TOOLS_KEY: &str = "md:tools";

#[derive(Default)]
pub(super) struct Preferences {
    local: BTreeMap<String, Value>,
    tips: BTreeMap<String, Value>,
}

pub(super) fn known_preference(key: &str) -> bool {
    if matches!(key, FAVORITES | TOOLS_KEY) {
        return true;
    }
    ["md:tipState.", "md:recentBrushes."]
        .into_iter()
        .any(|prefix| {
            key.strip_prefix(prefix)
                .is_some_and(|slot| SLOTS.contains(&slot))
        })
}

fn entries(value: Value) -> impl Iterator<Item = (String, Value)> {
    let mut items = Vec::new();
    match value {
        Value::Object(values) => items.extend(values),
        Value::Array(rows) => {
            for mut row in rows {
                if let Some(pair) = row.as_array_mut()
                    && pair.len() == 2
                    && pair[0].is_string()
                {
                    items.push((pair[0].as_str().unwrap_or("").to_owned(), pair[1].take()));
                } else if let Some(key) = row.get("key").and_then(Value::as_str) {
                    let key = key.to_owned();
                    items.push((key, row["value"].take()));
                } else {
                    items.push((String::new(), row));
                }
            }
        }
        _ => {}
    }
    items.into_iter()
}

impl Builder {
    pub(super) fn local(&mut self, key: &str, value: Value, budget: &mut Budget) -> Parse<()> {
        if !known_preference(key) {
            return Ok(());
        }
        let mut decoded = match value {
            Value::String(raw) => settings::json(raw.as_bytes(), budget)?,
            _ => value,
        };
        if let Some(fields) = decoded.as_object_mut() {
            fields.retain(|name, _| {
                if key == TOOLS_KEY {
                    SLOTS.contains(&name.as_str()) || name == "smudgePower"
                } else {
                    matches!(name.as_str(), "params" | "token")
                }
            });
        }
        self.desktop.local.insert(key.to_owned(), decoded);
        Ok(())
    }

    pub(super) fn tips(&mut self, key: &str, mut value: Value) {
        if SLOTS.contains(&key)
            && let Some(fields) = value.as_object_mut()
        {
            fields.retain(|name, _| matches!(name.as_str(), "images" | "token"));
            self.desktop.tips.insert(key.to_owned(), value);
        }
    }

    pub(super) fn record(&mut self, id: &str, value: &Value, budget: &mut Budget) -> Parse<()> {
        let raw = match value.get("format").and_then(Value::as_str) {
            Some("MouseDrawBrush/1") => &value["brush"],
            Some(_) => return Err("未知的旧版笔刷格式".into()),
            None if value["properties"]["head-properties"].is_object() => &value["properties"],
            None => value,
        };
        if !raw.is_object() {
            return Err("旧版笔刷记录格式无效".into());
        }
        let key = [id, settings::text(value, "id"), settings::text(raw, "id")]
            .into_iter()
            .find(|key| valid_id(key))
            .unwrap_or_default();
        budget.candidate()?;
        let mut preset = if raw.get("head-properties").is_some() {
            settings::painter(raw, budget, |_, _, _, _| Ok(None))?
        } else {
            settings::mouse(raw, budget)?
        };
        if preset.group.is_none() {
            preset.group = Some(
                if key.starts_with("prbr-") {
                    "PRBR"
                } else {
                    "导入"
                }
                .to_owned(),
            );
        }
        self.push(key, preset);
        Ok(())
    }

    pub(super) fn export(&mut self, kind: Kind, bytes: &[u8], budget: &mut Budget) -> Parse<()> {
        let mut root = settings::json(bytes, budget)?;
        let mut records = Value::Null;
        let mut local = Value::Null;
        let mut slots = Value::Null;
        match kind {
            Kind::Local => local = root,
            Kind::Tips => slots = root,
            _ if root.get("brushes").is_some()
                || root.get("localStorage").is_some()
                || root.get("slots").is_some() =>
            {
                records = root["brushes"].take();
                local = root["localStorage"].take();
                slots = root["slots"].take();
            }
            _ if root.get("tip").is_some()
                || root.get("head-properties").is_some()
                || root.get("format").is_some() =>
            {
                return self.record("", &root, budget);
            }
            _ => records = root,
        }
        for (id, value) in entries(records) {
            let result = self.record(&id, &value, budget);
            self.recover(result)?;
        }
        for (key, value) in entries(local) {
            let result = self.local(&key, value, budget);
            self.recover(result)?;
        }
        for (key, value) in entries(slots) {
            self.tips(&key, value);
        }
        Ok(())
    }

    fn selected(&mut self, slot: usize, raw: &Value, power: f64, budget: &mut Budget) -> Parse<()> {
        if !raw.is_object() {
            return Err("工具记录缺少笔刷参数".into());
        }
        let key = settings::text(raw, "id");
        if !valid_id(key) {
            return Err("已忽略缺少标识的工具记录".into());
        }
        budget.candidate()?;
        let mut preset = settings::mouse(raw, budget)?;
        preset.brush = preset.brush.normalized();
        let mut current = preset.brush.clone();
        if TOOLS[slot] == Tool::Smudge {
            // The active slot already contains the chosen diameter and
            // flow. Do not reapply the original PRBR tool defaults here.
            current.drag = preset.smudge_drag.unwrap_or(current.drag);
            // The preset already owns this slot's smear.flow. Keep it
            // editable independently of the desktop's tool power.
            current.smudge_strength = power.clamp(0., 1.) as f32;
        }
        let index = self.resolve(key).unwrap_or_else(|| self.push(key, preset));
        self.output.tuning[slot].insert(index, current);
        self.output.selected[slot] = Some(index);
        Ok(())
    }

    fn restore_slot(
        &mut self,
        slot: usize,
        label: &str,
        power: f64,
        budget: &mut Budget,
    ) -> Parse<bool> {
        let Some(mut state) = self.desktop.local.remove(&format!("md:tipState.{label}")) else {
            return Ok(false);
        };
        if state.is_null() {
            return Ok(false);
        }
        let Some(mut stored) = self.desktop.tips.remove(label) else {
            return Err("缺少工具笔尖图像，已保留可用的普通笔刷".into());
        };
        let token = settings::text(&state, "token");
        if token.is_empty()
            || token != settings::text(&stored, "token")
            || !state["params"].is_object()
        {
            return Err("工具和图像记录的版本不匹配，已忽略旧图像".into());
        }
        let mut raw = state["params"].take();
        let images = stored["images"]
            .as_array_mut()
            .ok_or("工具图像记录格式无效")?;
        if !(3..=26).contains(&images.len()) {
            return Err("工具图像数量异常".into());
        }
        let mut values = std::mem::take(images).into_iter();
        for key in ["sample", "dualSample", "paperSample"] {
            raw[key] = values.next().unwrap_or_default();
        }
        if raw["sequence"].is_object() {
            raw["sequence"]["images"] = Value::Array(values.collect());
        }
        self.selected(slot, &raw, power, budget)?;
        Ok(true)
    }

    pub(super) fn restore_desktop(&mut self, budget: &mut Budget) -> Parse<()> {
        let tools = self.desktop.local.remove(TOOLS_KEY).unwrap_or_default();
        let power = tools["smudgePower"].as_f64().unwrap_or(settings::SMUDGE_POWER);
        for (i, label) in SLOTS.iter().enumerate() {
            match self.restore_slot(i, label, power, budget) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) => self.recover(Err(error))?,
            }
            if tools[*label].is_object() {
                let result = self.selected(i, &tools[*label], power, budget);
                self.recover(result)?;
            }
        }
        // A slot might be the only surviving copy of a brush, so resolve
        // history after loading all three slots.
        let mut refs = |key: &str, max: usize| {
            let items = self.desktop.local.remove(key).unwrap_or_default();
            let ids = items
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str);
            self.references(ids, max)
        };
        let favorites = refs(FAVORITES, crate::MAX_PRESETS);
        let recent = std::array::from_fn(|i| refs(&format!("md:recentBrushes.{}", SLOTS[i]), 24));
        self.output.favorites = favorites;
        self.output.recent = recent;
        Ok(())
    }
}
