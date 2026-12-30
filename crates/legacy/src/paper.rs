//! 0.10.19 displays paper as the first pixel layer. Only collapse a constant
//! layer if every field, pixel and reference still agrees with the marker.
use crate::{Document, Result, manifest::STATE};
use mousedraw_canvas::{Color, Depth, rgba8};
use serde_json::{Value, json};

pub(crate) const TITLE: &str = "mousedraw.paper.title";
pub(crate) const HIDDEN: &str = "mousedraw.paper.hidden";
const KEY: &str = "virtualPaperV1";
const UNSUPPORTED: &str = "用纸名称、颜色或显隐记录不一致，请保留 MDS 2 原稿";

fn valid_title(name: &str) -> bool {
    !name.is_empty() && name.len() <= 480 && name.trim() == name
        && name.chars().count() <= 120 && !name.chars().any(char::is_control)
}

pub(crate) struct Sheet {
    pub color: Color,
    pub visible: bool,
    title: Option<String>,
}

impl Sheet {
    pub fn capture(doc: &Document) -> Result<Option<Self>> {
        let title = doc.metadata.get(TITLE);
        let (color, visible) = match (doc.paper, doc.metadata.get(HIDDEN)) {
            (Some(value), None) => (value, true),
            (None, Some(raw)) if raw.len() <= 128 => {
                let value = serde_json::from_str::<Color>(raw).map_err(|_| UNSUPPORTED)?;
                (value, false)
            }
            (None, None) if title.is_none() => return Ok(None),
            _ => return Err(UNSUPPORTED.into()),
        };
        if title.is_some_and(|s| !valid_title(s))
            || (doc.depth == Depth::Eight && color.iter().any(|v| *v % 257 != 0))
        {
            return Err(UNSUPPORTED.into());
        }
        Ok(Some(Self { color, visible, title: title.map(|s| s.to_string()) }))
    }

    pub fn row(&self, id: &str, image: usize) -> Value {
        let mut row = json!({
            "id": id, "image": image, "name": self.title.as_deref().unwrap_or("纸张"),
            "opacity": 1, "locked": true, "visible": self.visible, "background": true,
            "blend": "source-over"
        });
        // Older Rust readers only know the unmodified, visible default.
        if self.visible && self.title.is_none() {
            row[STATE] = json!({"paper": self.color});
        } else {
            row[STATE] = json!({(KEY): {
                "color": self.color, "visible": self.visible, "title": self.title.as_deref()
            }});
        }
        // This is the old application's canvas-expansion hint. The image
        // plane retains both bytes of each component, including alpha.
        if self.color[3] == u16::MAX && self.color != [u16::MAX; 4] {
            let [r, g, b, _] = rgba8(self.color);
            row["paperColor"] = json!(format!("#{r:02x}{g:02x}{b:02x}"));
        }
        row
    }

    pub fn decode(row: &Value, root: &mut Value) -> Option<Self> {
        let id = row["id"].as_str()?;
        if !id.strip_prefix("rust-paper")?.bytes().all(|c| c == b'_') {
            return None;
        }
        let image = usize::try_from(row["image"].as_u64()?).ok()?;
        let marker = &row[STATE][KEY];
        let (channels, visible, title) = if marker.is_null() {
            (&row[STATE]["paper"], true, None)
        } else {
            let title = match &marker["title"] {
                Value::Null => None,
                Value::String(s) if valid_title(s) => Some(s.clone()),
                _ => return None,
            };
            (&marker["color"], marker["visible"].as_bool()?, title)
        };
        let fields = channels.as_array()?;
        if fields.len() != 4 {
            return None;
        }
        let mut color = [0u16; 4];
        for (dst, src) in color.iter_mut().zip(fields) {
            *dst = u16::try_from(src.as_u64()?).ok()?;
        }
        let sheet = Self { color, visible, title };
        let mut expected = sheet.row(id, image);
        // A prior exporter did not supply the optional expansion hint.
        if marker.is_null() && row.get("paperColor").is_none() {
            expected.as_object_mut()?.remove("paperColor");
        }
        if row != &expected || !root["margins"][image.to_string()].is_null()
            || crate::export::references_layer(root, id)
        {
            return None;
        }
        Some(sheet)
    }

    pub fn restore(self, doc: &mut Document) {
        if let Some(title) = self.title {
            doc.metadata.insert(TITLE.into(), title.into());
        }
        if self.visible {
            doc.paper = Some(self.color);
        } else {
            doc.metadata.insert(HIDDEN.into(), json!(self.color).to_string().into());
        }
    }
}

/// Resolve the old name-based fallback once, while the full layer order and
/// old attributes are still available. Never replace a real image by a color.
pub(crate) fn infer_old_role(row: &mut Value) {
    if row["background"].is_null() && row["locked"] == true
        && matches!(row["name"].as_str(), Some("背景" | "纸张"))
        && row["clip"] != true
        && (row["blend"].is_null() || row["blend"] == "source-over")
        && ["opacity", "fillOpacity"].iter().all(|k| row[*k].is_null() || row[*k].as_f64() == Some(1.0))
        && ["group", "mask", "vectorMask", "style", "adjustment", "smart", "filterBase",
            "gradient", "vector", "text", "comic"].iter().all(|k| row[*k].is_null())
    {
        row["background"] = json!(true);
    }
}
