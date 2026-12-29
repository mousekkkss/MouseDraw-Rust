//! Non-executing decoder for the JSON-shaped subset of V8 structured clone
//! used by the old brush stores. Unknown host objects and cycles are refused.
//! See https://chromium.googlesource.com/v8/v8/+/main/src/objects/value-serializer.cc
use super::{Budget, Parse, Problem, Value, debit, level::Bytes};

const BAD: &str = "旧版笔刷的结构化记录损坏或需要不支持的对象类型";
const LIMIT: &str = "旧版结构化记录过于复杂";

pub(super) fn utf16(data: &[u8], big: bool) -> Parse<String> {
    if !data.len().is_multiple_of(2) {
        return Err(BAD.into());
    }
    let units = data.chunks_exact(2).map(|v| {
        if big {
            u16::from_be_bytes([v[0], v[1]])
        } else {
            u16::from_le_bytes([v[0], v[1]])
        }
    });
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .map_err(|_| BAD.into())
}

fn string(tag: u8, bytes: &[u8]) -> Parse<String> {
    match tag {
        b'"' => Ok(bytes.iter().map(|&b| char::from(b)).collect()),
        b'S' => std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| BAD.into()),
        b'c' => utf16(bytes, false),
        _ => Err(BAD.into()),
    }
}

enum Node<'a> {
    Scalar(Value),
    Text(u8, &'a [u8]),
    Object(Vec<(String, usize)>),
    Array(Vec<usize>),
}

struct Reader<'a> {
    wire: Bytes<'a>,
    nodes: Vec<Node<'a>>,
    // A None entry is under construction. A reference to it would be cyclic.
    references: Vec<Option<usize>>,
}

impl<'a> Reader<'a> {
    fn tag(&mut self) -> Parse<u8> {
        loop {
            let tag = self.wire.byte()?;
            if tag != 0 {
                return Ok(tag);
            }
        }
    }

    fn integer(&mut self, signed: bool) -> Parse<i64> {
        let n = u32::try_from(self.wire.var()?).map_err(|_| BAD)?;
        Ok(if signed {
            i64::from(n >> 1) ^ -i64::from(n & 1)
        } else {
            i64::from(n)
        })
    }

    fn object(&mut self, depth: usize, budget: &mut Budget) -> Parse<Node<'a>> {
        let mut fields = Vec::new();
        loop {
            let tag = self.tag()?;
            if tag == b'{' {
                break;
            }
            let raw = self.wire.span()?;
            if raw.len() > 512 {
                return Err(BAD.into());
            }
            let key = string(tag, raw)?;
            let i = self.parse(depth + 1, budget)?;
            fields.push((key, i));
        }
        if self.wire.size()? != fields.len() {
            return Err(BAD.into());
        }
        Ok(Node::Object(fields))
    }

    fn array(&mut self, dense: bool, depth: usize, budget: &mut Budget) -> Parse<Node<'a>> {
        let n = self.wire.size()?;
        if n > 8192 {
            return Err(Problem::Limit(LIMIT));
        }
        debit(&mut budget.metadata, n, LIMIT)?;
        let mut children = Vec::with_capacity(n);
        let mut properties = 0;
        if dense {
            for _ in 0..n {
                children.push(self.parse(depth + 1, budget)?);
            }
            if self.tag()? != b'$' {
                return Err(BAD.into());
            }
        } else {
            // Index zero is a null placeholder for sparse entries.
            children.resize(n, 0);
            loop {
                let tag = self.tag()?;
                if tag == b'@' {
                    break;
                }
                if !matches!(tag, b'I' | b'U') {
                    return Err(BAD.into());
                }
                let i = usize::try_from(self.integer(tag == b'I')?).map_err(|_| BAD)?;
                if i >= n || children[i] != 0 {
                    return Err(BAD.into());
                }
                children[i] = self.parse(depth + 1, budget)?;
                properties += 1;
            }
        }
        if self.wire.size()? != properties || self.wire.size()? != n {
            return Err(BAD.into());
        }
        Ok(Node::Array(children))
    }

    fn parse(&mut self, depth: usize, budget: &mut Budget) -> Parse<usize> {
        if depth > 40 {
            return Err(BAD.into());
        }
        debit(&mut budget.metadata, 1, LIMIT)?;
        let tag = self.tag()?;
        let mut slot = None;
        let node = match tag {
            b'0' | b'_' | b'-' => Node::Scalar(Value::Null),
            b'T' | b'F' => Node::Scalar(Value::Bool(tag == b'T')),
            b'I' | b'U' => Node::Scalar(self.integer(tag == b'I')?.into()),
            b'N' => {
                let number = f64::from_bits(self.wire.u64()?);
                if !number.is_finite() {
                    return Err(BAD.into());
                }
                Node::Scalar(number.into())
            }
            b'S' | b'"' | b'c' => Node::Text(tag, self.wire.span()?),
            b'^' => {
                let index = self.wire.size()?;
                return self
                    .references
                    .get(index)
                    .copied()
                    .flatten()
                    .ok_or(BAD.into());
            }
            b'o' | b'A' | b'a' => {
                slot = Some(self.references.len());
                self.references.push(None);
                if tag == b'o' {
                    self.object(depth, budget)?
                } else {
                    self.array(tag == b'A', depth, budget)?
                }
            }
            _ => return Err(BAD.into()),
        };
        let index = self.nodes.len();
        self.nodes.push(node);
        if let Some(id) = slot {
            self.references[id] = Some(index);
        }
        Ok(index)
    }

    // Shared subobjects can expand exponentially when represented as JSON.
    // Account every expanded node and string separately before allocating it.
    fn expand(&self, index: usize, depth: usize, budget: &mut Budget) -> Parse<Value> {
        if depth > 40 {
            return Err(BAD.into());
        }
        debit(&mut budget.metadata, 1, LIMIT)?;
        match self.nodes.get(index).ok_or(BAD)? {
            Node::Scalar(value) => Ok(value.clone()),
            Node::Text(tag, raw) => {
                debit(&mut budget.records, raw.len() * 2, LIMIT)?;
                Ok(Value::String(string(*tag, raw)?))
            }
            Node::Object(fields) => {
                let mut out = serde_json::Map::new();
                for (key, i) in fields {
                    debit(&mut budget.records, key.len() + 32, LIMIT)?;
                    if out
                        .insert(key.clone(), self.expand(*i, depth + 1, budget)?)
                        .is_some()
                    {
                        return Err(BAD.into());
                    }
                }
                Ok(Value::Object(out))
            }
            Node::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for i in items {
                    out.push(self.expand(*i, depth + 1, budget)?);
                }
                Ok(Value::Array(out))
            }
        }
    }
}

pub(super) fn value(input: &[u8], budget: &mut Budget) -> Parse<Value> {
    let mut wire = Bytes(input);
    if wire.byte()? != 0xff {
        return Err(BAD.into());
    }
    let blink = wire.var()?;
    if !(16..=24).contains(&blink) {
        return Err(BAD.into());
    }
    if blink >= 21 && (wire.byte()? != 0xfe || wire.take(12)?.iter().any(|&v| v != 0)) {
        return Err(BAD.into());
    }
    if wire.byte()? != 0xff || !(13..=16).contains(&wire.var()?) {
        return Err(BAD.into());
    }
    let mut doc = Reader {
        wire,
        nodes: vec![Node::Scalar(Value::Null)],
        references: Vec::new(),
    };
    let index = doc.parse(0, budget)?;
    if doc.wire.0.iter().any(|&b| b != 0) {
        return Err(BAD.into());
    }
    let value = doc.expand(index, 0, budget)?;
    if !value.is_object() {
        return Err(BAD.into());
    }
    Ok(value)
}
