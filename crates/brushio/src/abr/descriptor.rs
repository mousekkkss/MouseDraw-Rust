//! Bounds checked readers for the big-endian Photoshop brush sections.
use super::super::{Budget, Parse, debit};
use serde_json::{Map, Value};

const SHORT: &str = "ABR 区段被截断";
const LARGE: &str = "ABR 描述符参数过多";

pub(super) struct Reader<'a>(pub(super) &'a [u8]);

impl<'a> Reader<'a> {
    pub(super) fn take(&mut self, n: usize) -> Parse<&'a [u8]> {
        let bytes = self.0.get(..n).ok_or(SHORT)?;
        self.0 = &self.0[n..];
        Ok(bytes)
    }

    pub(super) fn fixed<const N: usize>(&mut self) -> Parse<[u8; N]> {
        self.take(N)?.try_into().map_err(|_| SHORT.into())
    }

    pub(super) fn byte(&mut self) -> Parse<u8> {
        Ok(self.fixed::<1>()?[0])
    }
    pub(super) fn word(&mut self) -> Parse<u16> {
        Ok(u16::from_be_bytes(self.fixed()?))
    }
    pub(super) fn len(&mut self) -> Parse<usize> {
        Ok(u32::from_be_bytes(self.fixed()?) as usize)
    }

    pub(super) fn block(&mut self, aligned: bool) -> Parse<Self> {
        let len = self.len()?;
        let inside = self.take(len)?;
        if aligned && !self.0.is_empty() {
            self.take((4 - (len & 3)) & 3)?;
        }
        Ok(Self(inside))
    }

    pub(super) fn ascii(&mut self) -> Parse<String> {
        let n = self.byte()? as usize;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }

    pub(super) fn unicode(&mut self) -> Parse<String> {
        let n = self.len()?;
        if n > 32_768 {
            return Err("ABR 字符串过长".into());
        }
        let codes = self
            .take(n * 2)?
            .chunks_exact(2)
            .map(|s| u16::from_be_bytes([s[0], s[1]]));
        Ok(char::decode_utf16(codes)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .filter(|c| *c != '\0')
            .collect())
    }

    fn key(&mut self) -> Parse<String> {
        let n = self.len()?;
        if n > 512 {
            return Err("ABR 字段名过长".into());
        }
        let bytes = self.take(if n == 0 { 4 } else { n })?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    pub(super) fn rect(&mut self) -> Parse<(i32, i32, u32, u32)> {
        let top = i32::from_be_bytes(self.fixed()?);
        let left = i32::from_be_bytes(self.fixed()?);
        let bottom = i32::from_be_bytes(self.fixed()?);
        let right = i32::from_be_bytes(self.fixed()?);
        let width = right
            .checked_sub(left)
            .filter(|n| *n > 0)
            .ok_or("ABR 区域宽度无效")?;
        let height = bottom
            .checked_sub(top)
            .filter(|n| *n > 0)
            .ok_or("ABR 区域高度无效")?;
        Ok((left, top, width as u32, height as u32))
    }

    fn record(
        &mut self,
        budget: &mut Budget,
        blobs: &mut Vec<&'a [u8]>,
        depth: u8,
    ) -> Parse<Value> {
        self.unicode()?;
        let mut fields = Map::new();
        fields.insert("$class".into(), Value::String(self.key()?));
        let count = self.len()?;
        debit(&mut budget.metadata, count, LARGE)?;
        for _ in 0..count {
            let name = self.key()?;
            // These controls have the same 0..100 domain for both integer
            // and percentage-unit descriptors. Other #Prc values become
            // 0..1 factors before reaching the brush importer.
            let percent = matches!(name.as_str(), "Opct" | "flow" | "mix" | "wetness" | "dryness"
                | "Prs " | "smoothingValue" | "textureBrightness" | "textureContrast");
            let value = self.field(budget, blobs, depth + 1, percent)?;
            if fields.insert(name, value).is_some() {
                return Err("ABR 描述符字段重复".into());
            }
        }
        Ok(Value::Object(fields))
    }

    fn field(&mut self, budget: &mut Budget, blobs: &mut Vec<&'a [u8]>, depth: u8, percent: bool) -> Parse<Value> {
        if depth > 24 {
            return Err("ABR 描述符嵌套过深".into());
        }
        let tag = self.fixed::<4>()?;
        match &tag {
            b"Objc" | b"GlbO" => self.record(budget, blobs, depth),
            b"VlLs" => {
                let n = self.len()?;
                debit(&mut budget.metadata, n, LARGE)?;
                let mut items = Vec::with_capacity(n.min(256));
                for _ in 0..n {
                    items.push(self.field(budget, blobs, depth + 1, false)?);
                }
                Ok(Value::Array(items))
            }
            b"TEXT" => {
                let s = self.unicode()?;
                debit(&mut budget.metadata, s.len().div_ceil(16), LARGE)?;
                Ok(Value::String(s))
            }
            b"enum" => {
                self.key()?;
                Ok(Value::String(self.key()?))
            }
            b"bool" => Ok(Value::Bool(self.byte()? != 0)),
            b"long" => Ok(Value::from(i32::from_be_bytes(self.fixed()?))),
            b"comp" => Ok(Value::from(i64::from_be_bytes(self.fixed()?))),
            b"doub" => Ok(Value::from(f64::from_be_bytes(self.fixed()?))),
            b"UntF" | b"UnFl" => {
                let unit = self.fixed::<4>()?;
                let value = if &tag == b"UntF" {
                    f64::from_be_bytes(self.fixed()?)
                } else {
                    f32::from_be_bytes(self.fixed()?) as f64
                };
                if !value.is_finite() {
                    return Err("ABR 参数不是有效数字".into());
                }
                Ok(Value::from(if &unit == b"#Prc" && !percent {
                    value / 100.0
                } else {
                    value
                }))
            }
            b"type" | b"GlbC" => {
                self.unicode()?;
                Ok(Value::String(self.key()?))
            }
            b"tdta" => {
                let data = self.block(false)?;
                let index = blobs.len();
                blobs.push(data.0);
                Ok(Value::from(index))
            }
            b"alis" | b"Pth " => {
                self.block(false)?;
                Ok(Value::Null)
            }
            b"ObAr" => {
                self.take(4)?;
                self.unicode()?;
                self.key()?;
                let count = self.len()?;
                debit(&mut budget.metadata, count, LARGE)?;
                for _ in 0..count {
                    self.key()?;
                    self.take(8)?;
                    let values = self.len()?;
                    debit(&mut budget.metadata, values, LARGE)?;
                    self.take(8 * values)?;
                }
                Ok(Value::Null)
            }
            _ => Err("ABR 参数包含未支持的描述符".into()),
        }
    }

    pub(super) fn descriptor(
        &mut self,
        budget: &mut Budget,
        blobs: &mut Vec<&'a [u8]>,
    ) -> Parse<Value> {
        if self.len()? != 16 {
            return Err("ABR 描述符版本不受支持".into());
        }
        self.record(budget, blobs, 0)
    }
}
