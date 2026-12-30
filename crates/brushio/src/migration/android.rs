//! Android's native pen shelf stored one flat SharedPreferences XML map.
//! Files and IDs are joined in memory. A preference cannot open a file.
use super::*;
use mousedraw_ink::{Curve, SequenceMode, TipShape};

const INVALID: &str = "Android 笔刷参数文件格式错误";
const ORDER: [usize; 3] = [0, 2, 1];

struct Android<'a> {
    values: BTreeMap<&'a str, &'a str>,
    prefix: String,
}

impl<'a> Android<'a> {
    fn get(&self, key: &str) -> Option<&'a str> {
        self.values
            .get(format!("{}{key}", self.prefix).as_str())
            .copied()
    }

    fn number(&self, key: &str, default: f32) -> f32 {
        self.get(key)
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(default)
    }

    fn flag(&self, key: &str, default: bool) -> bool {
        self.get(key)
            .and_then(|s| s.parse().ok())
            .unwrap_or(default)
    }

    fn tune(&self, mut b: Brush, budget: &mut Budget) -> Parse<Brush> {
        b.size = self.number("px", b.size).clamp(0.5, 1200.0);
        b.hardness = self.number("h", b.hardness);
        b.opacity = self.number("a", b.opacity);
        b.flow = self.number("f", b.flow);
        b.stabilization = self.number("s", b.stabilization);
        b.angle = self.number("angle", b.angle.to_degrees()).to_radians();
        b.spacing = self.number("d", b.spacing);
        b.pressure_size = self.flag("p", b.pressure_size);
        b.pressure_opacity = self.flag("q", b.pressure_opacity);
        b.ratio = self.number("ratio", b.ratio).clamp(0.05, 1.0);
        b.grain = self.number("grain", b.grain);
        b.scatter = self.number("scatter", b.scatter);
        b.size_jitter = self.number("jitter", b.size_jitter);
        b.angle_jitter = self.number("aj", b.angle_jitter.to_degrees()).to_radians();
        b.smudge_strength = self.number("mix", b.smudge_strength);
        b.set_smudge_flow(self.number("deposit", b.smudge_flow()));
        b.smudge_blur = self.number("blur", b.smudge_blur);
        b.wetness = self.number("wet", b.wetness);
        if b.wetness > 0.0 {
            b.color_pickup = self.number("mix", b.color_pickup);
        }
        b.drag = self.number("pull", b.drag);
        b.sample_lower = self.flag("lower", b.sample_lower);
        b.minimum_size = self.number("min", b.minimum_size);
        b.pressure_curve = self.number("curve", b.pressure_curve).clamp(0.1, 4.0);
        b.follow_direction = self.flag("follow", b.follow_direction);
        b.follow_azimuth = self.flag("penRotation", true);
        if self.get("rect").is_some() && b.tip_at(0).is_none() {
            b.shape = if self.flag("rect", false) {
                TipShape::Rectangle
            } else {
                TipShape::Round
            };
        }
        if let Some(sequence) = &mut b.sequence {
            sequence.repeat = self.number("hold", 1.0).round() as u32;
            sequence.mode = if self.flag("cycle", false) {
                SequenceMode::Cycle
            } else {
                SequenceMode::Random
            };
        }
        let d = &mut b.dynamics;
        let curves = [
            &mut d.size,
            &mut d.flow,
            &mut d.tilt_size,
            &mut d.tilt_flow,
            &mut d.velocity_size,
            &mut d.velocity_flow,
        ];
        for (i, curve) in curves.into_iter().enumerate() {
            let Some(bytes) = self.get(&format!("dyn{i}")) else {
                continue;
            };
            if bytes.len() > 4096 {
                return Err(INVALID.into());
            }
            let nodes = settings::json(bytes.as_bytes(), budget)?;
            if nodes.as_array().is_some_and(Vec::is_empty) {
                *curve = Curve::default();
            } else {
                *curve = settings::profile(&nodes).ok_or(INVALID)?;
            }
        }
        // In the old native shelf, toggling pressure off did not delete
        // its graph. The new engine activates non-empty pressure graphs.
        if !b.pressure_size {
            d.size = Curve::default();
        }
        if !b.pressure_opacity {
            d.flow = Curve::default();
        }
        Ok(b.normalized())
    }
}

impl Builder {
    fn copies(&mut self, raw: &str, budget: &mut Budget) -> Parse<()> {
        let copies = settings::json(raw.as_bytes(), budget)?;
        for entry in copies.as_array().ok_or(INVALID)? {
            let id = settings::text(entry, "id");
            let name = title(settings::text(entry, "name"));
            if !valid_id(id) || self.ids.contains_key(id) {
                continue;
            }
            let Some(index) = self.lookup(settings::text(entry, "base")) else {
                continue;
            };
            budget.candidate()?;
            let mut copy = self.output.presets[index].clone();
            if let Some(name) = name {
                copy.name = name;
            }
            copy.group = Some("自定义".to_owned());
            self.push(id, copy);
        }
        Ok(())
    }

    pub(super) fn android(&mut self, bytes: &[u8], budget: &mut Budget) -> Parse<()> {
        let xml = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
        if xml.contains("<!DOCTYPE") {
            return Err(INVALID.into());
        }
        let options = roxmltree::ParsingOptions {
            nodes_limit: 65_536,
            ..Default::default()
        };
        let doc = roxmltree::Document::parse_with_options(xml, options).map_err(|_| INVALID)?;
        let root = doc.root_element();
        if !root.has_tag_name("map") {
            return Err(INVALID.into());
        }
        let mut values = BTreeMap::new();
        for child in root.children().filter(|n| n.is_element()) {
            let Some(key) = child.attribute("name") else {
                continue;
            };
            if key.len() > 1024
                || !(key.starts_with("brush")
                    || matches!(
                        key,
                        "custom.pens" | "recent.pens" | "last0" | "last1" | "last2"
                    ))
            {
                continue;
            }
            let v = match child.tag_name().name() {
                "float" | "int" | "boolean" => child.attribute("value"),
                "string" => child.text(),
                _ => None,
            };
            if let Some(value) = v {
                debit(&mut budget.metadata, 1, "Android 参数条目过多")?;
                if values.insert(key, value).is_some() {
                    return Err(INVALID.into());
                }
            }
        }
        if let Some(raw) = values.get("custom.pens") {
            let result = self.copies(raw, budget);
            self.recover(result)?;
        }
        let mut prefs = Android {
            values,
            prefix: String::new(),
        };
        let ids: Vec<_> = self
            .ids
            .iter()
            .map(|(id, &index)| (id.clone(), index))
            .collect();
        for (id, index) in ids {
            for (slot, old) in ORDER.into_iter().enumerate() {
                prefs.prefix = format!("brush{old}{id}");
                if prefs.get("px").is_none() {
                    continue;
                }
                let base = self.output.presets[index].for_tool(TOOLS[slot]);
                match prefs.tune(base, budget) {
                    Ok(brush) => {
                        self.output.tuning[slot].insert(index, brush);
                    }
                    Err(reason) => self.recover(Err(reason))?,
                }
            }
        }
        for (slot, old) in ORDER.into_iter().enumerate() {
            if let Some(id) = prefs.values.get(format!("last{old}").as_str())
                && let Some(index) = self.lookup(id)
            {
                self.output.selected[slot] = Some(index);
            }
        }
        if let Some(ids) = prefs.values.get("recent.pens") {
            let recent = self.references(ids.split(','), 5);
            for slot in &mut self.output.recent {
                if slot.is_empty() {
                    slot.clone_from(&recent);
                }
            }
        }
        Ok(())
    }
}
