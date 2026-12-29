//! Big-endian, length-delimited palette codecs. All lengths are checked
//! against the caller's bounded slice before consuming or reserving data.
use super::library::{Chip, Kind, MAX_SET, Native, Result, check};
const BAD: &str = "色板文件不完整或长度不符";
struct Read<'a>(&'a [u8]);
impl<'a> Read<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n).ok_or(BAD)?;
        self.0 = rest;
        Ok(head)
    }
    fn word(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn long(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn real(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.long()?))
    }
    fn title(&mut self, wide: bool) -> Result<String> {
        let count = if wide {
            self.long()? as usize
        } else {
            usize::from(self.word()?)
        };
        if count == 0 {
            return Ok(String::new());
        }
        check(count <= 193, "色块名称过长")?;
        let words = self
            .take(count * 2)?
            .chunks_exact(2)
            .map(|w| u16::from_be_bytes([w[0], w[1]]))
            .collect::<Vec<_>>();
        check(words.last() == Some(&0), "色块名称缺少终止符")?;
        let name =
            String::from_utf16(&words[..count - 1]).map_err(|_| "色块名称不是有效 UTF-16")?;
        check(
            name.chars().count() <= 96 && !name.chars().any(char::is_control),
            "色块名称不正确",
        )?;
        Ok(name)
    }
    fn end(self) -> Result<()> {
        check(self.0.is_empty(), BAD)
    }
}
#[derive(Default)]
struct Write(Vec<u8>);
impl Write {
    fn raw(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }
    fn word(&mut self, n: u16) {
        self.raw(&n.to_be_bytes());
    }
    fn long(&mut self, n: u32) {
        self.raw(&n.to_be_bytes());
    }
    fn title(&mut self, text: &str, wide: bool) {
        let count = text.encode_utf16().count() + 1;
        if wide {
            self.long(count as u32);
        } else {
            self.word(count as u16);
        }
        for word in text.encode_utf16() {
            self.word(word);
        }
        self.word(0);
    }
    fn mode(&mut self, key: &[u8; 4], values: &[f32]) {
        self.raw(key);
        for v in values {
            self.long(v.to_bits());
        }
    }
}

pub(super) fn act(data: &[u8]) -> Result<Vec<Chip>> {
    check(
        matches!(data.len(), 768 | 772),
        "ACT 色表需要 768 或 772 字节",
    )?;
    let (n, clear) = if data.len() == 772 {
        let mut footer = Read(&data[768..]);
        let count = footer.word()?;
        let n = if count == 0 { 256 } else { usize::from(count) };
        (n, usize::from(footer.word()?))
    } else {
        (256, 65535)
    };
    check(
        n <= 256 && (clear < n || clear == 65535),
        "ACT 数量或透明索引无效",
    )?;
    Ok(data[..3 * n]
        .chunks_exact(3)
        .enumerate()
        .map(|(i, q)| Chip {
            transparent: clear == i,
            ..Chip::new([q[0], q[1], q[2]])
        })
        .collect())
}
pub(super) fn write_act(chips: &[Chip]) -> Result<Vec<u8>> {
    check(chips.len() <= 256, "ACT 最多支持 256 色")?;
    let mut out = vec![0u8; 772];
    let mut clear = u16::MAX;
    for (i, c) in chips.iter().enumerate() {
        if c.transparent {
            check(clear == u16::MAX, "ACT 只能有一个透明索引")?;
            clear = i as u16;
        }
        out[3 * i..3 * i + 3].copy_from_slice(&c.rgb);
    }
    out[768..770].copy_from_slice(&(chips.len() as u16).to_be_bytes());
    out[770..].copy_from_slice(&clear.to_be_bytes());
    Ok(out)
}

fn table(reader: &mut Read<'_>, version: u16) -> Result<Vec<Chip>> {
    let n = usize::from(reader.word()?);
    check(
        (1..=MAX_SET).contains(&n) && reader.0.len() >= n * 10,
        "ACO 颜色数量无效",
    )?;
    let mut colors = Vec::with_capacity(n);
    for _ in 0..n {
        let mode = reader.word()?;
        let q = [
            reader.word()?,
            reader.word()?,
            reader.word()?,
            reader.word()?,
        ];
        let short = |v: u16| f32::from(v) / 65535.;
        let [a, b, c, _] = q;
        let ink = match mode {
            0 => Native::Rgb([a, b, c].map(short)),
            1 => Native::Hsb([a, b, c].map(short)),
            2 => Native::Cmyk(q.map(|v| 1. - short(v))),
            7 => Native::Lab([
                f32::from(a) / 10000.,
                f32::from(b as i16) / 100.,
                f32::from(c as i16) / 100.,
            ]),
            8 => Native::Gray(f32::from(a) / 10000.),
            9 => Native::WideCmyk(q.map(|v| f32::from(v) / 10000.)),
            _ => return Err(format!("不支持的 ACO 色彩空间 {mode}")),
        };
        let name = if version == 2 {
            reader.title(true)?
        } else {
            String::new()
        };
        colors.push(Chip::pigment(ink, name)?);
    }
    Ok(colors)
}
pub(super) fn aco(data: &[u8]) -> Result<Vec<Chip>> {
    let mut r = Read(data);
    let v = r.word()?;
    check(matches!(v, 1 | 2), "不支持的 ACO 版本")?;
    let mut entries = table(&mut r, v)?;
    if v == 1 && !r.0.is_empty() {
        check(r.word()? == 2, "ACO 缺少第二版数据段")?;
        let named = table(&mut r, 2)?;
        check(entries.len() == named.len(), "ACO 两段色块数量不同")?;
        entries = named;
    }
    r.end()?;
    Ok(entries)
}
pub(super) fn write_aco(chips: &[Chip]) -> Result<Vec<u8>> {
    let mut out = Write::default();
    let word = |v: f32| (v * 65535.).round() as u16;
    let percent = |v: f32| (v * 10000.).round() as u16;
    for v in [1, 2] {
        out.word(v);
        out.word(chips.len() as u16);
        for item in chips {
            let (space, channels) = match item.color_space() {
                Native::Rgb([r, g, b]) => (0, [word(r), word(g), word(b), 0]),
                Native::Hsb([h, s, b]) => (1, [word(h), word(s), word(b), 0]),
                Native::Cmyk(q) => (2, q.map(|x| word(1. - x))),
                Native::Lab([l, a, b]) => {
                    let signed = |v: f32| (v * 100.).round() as i16 as u16;
                    (7, [percent(l), signed(a), signed(b), 0])
                }
                Native::Gray(g) => (8, [percent(g), 0, 0, 0]),
                Native::WideCmyk(q) => (9, q.map(percent)),
            };
            out.word(space);
            for n in channels {
                out.word(n);
            }
            if v == 2 {
                out.title(&item.name, true);
            }
        }
    }
    Ok(out.0)
}

pub(super) fn ase(data: &[u8]) -> Result<Vec<Chip>> {
    let mut r = Read(data);
    check(
        r.take(4)? == b"ASEF" && r.word()? == 1 && r.word()? == 0,
        "不支持的 ASE 文件版本",
    )?;
    let blocks = r.long()? as usize;
    check(
        blocks <= r.0.len() / 6 && blocks <= MAX_SET * 65,
        "ASE 数据块计数无效",
    )?;
    let mut groups: Vec<String> = Vec::new();
    let mut chips = Vec::new();
    for _ in 0..blocks {
        let kind = r.word()?;
        let len = r.long()? as usize;
        let mut b = Read(r.take(len)?);
        match kind {
            0xc001 => {
                let name = b.title(false)?;
                check(
                    !name.trim().is_empty() && groups.len() < 32,
                    "ASE 分组名称为空或嵌套过深",
                )?;
                groups.push(name);
                check(
                    groups.iter().map(|g| g.chars().count()).sum::<usize>() <= 192,
                    "ASE 分组路径过长",
                )?;
            }
            0xc002 => {
                groups.pop().ok_or("ASE 分组不匹配")?;
            }
            1 => {
                check(chips.len() < MAX_SET, "单本色板最多 2048 色")?;
                let name = b.title(false)?;
                let native = match b.take(4)? {
                    b"RGB " => Native::Rgb([b.real()?, b.real()?, b.real()?]),
                    b"CMYK" => Native::Cmyk([b.real()?, b.real()?, b.real()?, b.real()?]),
                    b"Gray" => Native::Gray(b.real()?),
                    b"LAB " => Native::Lab([b.real()?, b.real()?, b.real()?]),
                    _ => return Err("不支持的 ASE 色彩空间".into()),
                };
                let kind = match b.word()? {
                    0 => Kind::Global,
                    1 => Kind::Spot,
                    2 => Kind::Normal,
                    _ => return Err("ASE 色块类型不正确".into()),
                };
                chips.push(Chip {
                    groups: groups.clone(),
                    kind,
                    ..Chip::pigment(native, name)?
                });
            }
            _ => return Err("无法识别 ASE 数据块".into()),
        }
        b.end()?;
    }
    r.end()?;
    check(groups.is_empty(), "ASE 分组未结束")?;
    Ok(chips)
}

struct Sections {
    data: Write,
    count: u32,
}
impl Sections {
    fn add(&mut self, tag: u16, encode: impl FnOnce(&mut Write)) {
        self.data.word(tag);
        let cursor = self.data.0.len();
        self.data.long(0);
        encode(&mut self.data);
        let n = (self.data.0.len() - cursor - 4) as u32;
        self.data.0[cursor..cursor + 4].copy_from_slice(&n.to_be_bytes());
        self.count += 1;
    }
    fn switch(&mut self, old: &[String], new: &[String]) {
        let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        for _ in prefix..old.len() {
            self.add(0xc002, |_| {});
        }
        for group in &new[prefix..] {
            self.add(0xc001, |w| w.title(group, false));
        }
    }
}
pub(super) fn write_ase(chips: &[Chip]) -> Vec<u8> {
    let mut sections = Sections {
        data: Write(b"ASEF\0\x01\0\0\0\0\0\0".to_vec()),
        count: 0,
    };
    let mut path: &[String] = &[];
    for c in chips {
        sections.switch(path, &c.groups);
        path = &c.groups;
        sections.add(1, |w| {
            w.title(&c.name, false);
            match c.color_space() {
                Native::Rgb(ch) => w.mode(b"RGB ", &ch),
                Native::Hsb(_) => w.mode(b"RGB ", &c.rgb.map(|n| f32::from(n) / 255.)),
                Native::Lab(ch) => w.mode(b"LAB ", &ch),
                Native::Cmyk(ch) | Native::WideCmyk(ch) => w.mode(b"CMYK", &ch),
                Native::Gray(v) => w.mode(b"Gray", &[v]),
            }
            w.word(match c.kind {
                Kind::Global => 0,
                Kind::Spot => 1,
                Kind::Normal => 2,
            });
        });
    }
    sections.switch(path, &[]);
    sections.data.0[8..12].copy_from_slice(&sections.count.to_be_bytes());
    sections.data.0
}
