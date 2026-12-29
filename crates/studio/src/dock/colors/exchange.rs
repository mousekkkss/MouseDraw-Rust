//! Only an explicit system chooser result can trigger file I/O. Decode into
//! an isolated object before publishing a new set on the studio thread.
use super::{
    Colors, Desk, Rgb, hex,
    library::{self, Book, Chip, MAX_SET, Result, check},
    parse_hex, swatch_binary as binary,
};
use crate::Request;
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

#[cfg(test)]
#[path = "exchange_checks.rs"]
mod checks;

const LIMIT: usize = 4_000_000;
const INVALID: &str = "无法识别色板内容";
#[derive(Default, Debug, Clone, Copy, Eq, PartialEq)]
pub(super) enum Format {
    #[default]
    Ase,
    Aco,
    Act,
    Gpl,
    Pal,
    Hex,
    Text,
    Json,
}
impl Format {
    pub const ALL: [Self; 8] = [
        Self::Ase,
        Self::Aco,
        Self::Act,
        Self::Gpl,
        Self::Pal,
        Self::Hex,
        Self::Text,
        Self::Json,
    ];
    pub fn ext(self) -> &'static str {
        match self {
            Self::Ase => "ase",
            Self::Aco => "aco",
            Self::Act => "act",
            Self::Gpl => "gpl",
            Self::Pal => "pal",
            Self::Hex => "hex",
            Self::Text => "txt",
            Self::Json => "json",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Ase => "ASE",
            Self::Aco => "ACO",
            Self::Act => "ACT",
            Self::Gpl => "GIMP GPL",
            Self::Pal => "JASC PAL",
            Self::Hex => "HEX",
            Self::Text => "TXT 色值",
            Self::Json => "本机 JSON",
        }
    }
    pub fn detail(self) -> &'static str {
        match self {
            Self::Ase => "分组、名称与专色标记，HSB 转 RGB",
            Self::Aco => "含名称与原始颜色分量，写入 v1、v2",
            Self::Act => "最多 256 色，可带一个透明索引",
            Self::Gpl => "RGB 与颜色名称",
            Self::Json => "保留本套色板的全部颜色信息",
            _ => "仅保留 RGB 色值",
        }
    }
    fn path(path: &Path) -> Result<Self> {
        let ext = path.extension().and_then(|v| v.to_str()).unwrap_or("");
        Self::ALL
            .into_iter()
            .find(|f| ext.eq_ignore_ascii_case(f.ext()))
            .ok_or_else(|| "可导入 ASE、ACO、ACT、GPL、PAL、HEX、TXT 或 JSON 色板".into())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    schema: String,
    version: u16,
    palette: Book,
}
fn open_json(data: &[u8], title: &str) -> Result<Book> {
    let text = std::str::from_utf8(data)
        .map_err(|_| INVALID)?
        .trim_start_matches('\u{feff}')
        .trim();
    if text.starts_with('[') {
        let mut reader = serde_json::Deserializer::from_str(text);
        let values = library::bounded::<_, String, MAX_SET>(&mut reader).map_err(|_| INVALID)?;
        reader.end().map_err(|_| INVALID)?;
        let mut book = Book::plain(title, &[]);
        for entry in values {
            book.colors
                .push(Chip::new(parse_hex(&entry).ok_or(INVALID)?));
        }
        return Ok(book);
    }
    let body: Document = serde_json::from_str(text).map_err(|_| "无效的本机色板 JSON")?;
    check(
        body.schema == "MouseDraw.Palette" && body.version == 1,
        "不支持的本机色板版本",
    )?;
    Ok(body.palette)
}
fn text_book(format: Format, title: &str, data: &[u8]) -> Result<Book> {
    let text = std::str::from_utf8(data)
        .map_err(|_| "文本色板需要 UTF-8 编码")?
        .trim_start_matches('\u{feff}');
    let mut lines = text.lines().map(str::trim);
    let mut book = Book::plain(title, &[]);
    let mut expected = None;
    if format == Format::Gpl {
        check(
            lines.next() == Some("GIMP Palette"),
            "缺少 GIMP Palette 文件头",
        )?;
    } else if format == Format::Pal {
        check(
            lines.next() == Some("JASC-PAL") && lines.next() == Some("0100"),
            "只支持 JASC PAL 0100 格式",
        )?;
        let count = lines
            .next()
            .and_then(|n| n.parse::<usize>().ok())
            .ok_or(INVALID)?;
        check((1..=MAX_SET).contains(&count), "JASC PAL 颜色数量无效")?;
        expected = Some(count);
    }
    for line in lines {
        if line.is_empty() {
            continue;
        }
        check(line.len() <= 1024, "色板记录过长")?;
        if format == Format::Gpl {
            if line.starts_with('#') {
                continue;
            }
            if book.colors.is_empty() {
                if let Some(name) = line.strip_prefix("Name:") {
                    if !name.trim().is_empty() {
                        book.name = name.trim().to_owned();
                    }
                    continue;
                }
                if let Some(cols) = line.strip_prefix("Columns:") {
                    check(cols.trim().parse::<u16>().is_ok(), "GPL 列数无效")?;
                    continue;
                }
            }
        }
        check(book.colors.len() < MAX_SET, "单本色板最多 2048 色")?;
        if matches!(format, Format::Hex | Format::Text) {
            if line.starts_with(';') || line.starts_with("//") {
                continue;
            }
            let value = parse_hex(line).ok_or("每行需要一个六位 HEX 色值")?;
            book.colors.push(Chip::new(value));
            continue;
        }
        let mut rest = line;
        let mut channels = [0u8; 3];
        for dest in &mut channels {
            let s = rest.split_whitespace().next().ok_or(INVALID)?;
            check(
                !s.is_empty() && s.len() <= 3 && s.bytes().all(|b| b.is_ascii_digit()),
                INVALID,
            )?;
            *dest = s.parse::<u8>().map_err(|_| "RGB 分量超出范围")?;
            rest = rest[s.len()..].trim_start();
        }
        check(
            format == Format::Gpl || rest.is_empty(),
            "JASC PAL 行包含额外数据",
        )?;
        book.colors.push(Chip {
            name: rest.to_owned(),
            ..Chip::new(channels)
        });
    }
    check(
        expected.is_none_or(|n| n == book.colors.len()),
        "JASC PAL 颜色数量不符",
    )?;
    Ok(book)
}

fn decode(format: Format, title: &str, data: &[u8]) -> Result<Book> {
    check(
        !data.is_empty() && data.len() <= LIMIT,
        "色板为空或超过 4 MB",
    )?;
    let mut book = Book::plain(title, &[]);
    match format {
        Format::Ase => book.colors = binary::ase(data)?,
        Format::Aco => book.colors = binary::aco(data)?,
        Format::Act => book.colors = binary::act(data)?,
        Format::Json => book = open_json(data, title)?,
        _ => book = text_book(format, title, data)?,
    }
    book.validate()?;
    check(!book.colors.is_empty(), "没有可导入的颜色")?;
    Ok(book)
}

fn encode(format: Format, book: Book) -> Result<Vec<u8>> {
    book.validate()?;
    check(!book.colors.is_empty(), "请先加入颜色再导出")?;
    let data = match format {
        Format::Ase => binary::write_ase(&book.colors),
        Format::Aco => binary::write_aco(&book.colors)?,
        Format::Act => binary::write_act(&book.colors)?,
        Format::Json => serde_json::to_vec(&Document {
            schema: "MouseDraw.Palette".into(),
            version: 1,
            palette: book,
        })
        .map_err(|e| e.to_string())?,
        _ => {
            use std::fmt::Write as _;
            let mut text = match format {
                Format::Gpl => format!("GIMP Palette\nName: {}\nColumns: 8\n#\n", book.name),
                Format::Pal => format!("JASC-PAL\r\n0100\r\n{}\r\n", book.colors.len()),
                _ => String::new(),
            };
            for c in &book.colors {
                let [r, g, b] = c.rgb;
                match format {
                    Format::Gpl => writeln!(text, "{r:3} {g:3} {b:3}\t{}", c.name).unwrap(),
                    Format::Pal => write!(text, "{r} {g} {b}\r\n").unwrap(),
                    _ => writeln!(text, "{}", hex(c.rgb)).unwrap(),
                }
            }
            text.into_bytes()
        }
    };
    check(data.len() <= LIMIT, "导出色板超过 4 MB，请分成多个文件")?;
    Ok(data)
}
fn read(path: &Path) -> Result<Book> {
    let format = Format::path(path)?;
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(library::safe_title)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "新色板".into());
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    check(
        meta.is_file() && meta.len() <= LIMIT as u64,
        "请选择 4 MB 以内的普通色板文件",
    )?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    decode(format, &title, &bytes)
}
fn save(mut path: PathBuf, format: Format, book: Book) -> Result<PathBuf> {
    if path.extension().is_none() {
        path.set_extension(format.ext());
    }
    if Format::path(&path)? != format {
        return Err(format!("请使用 .{} 扩展名", format.ext()));
    }
    let data = encode(format, book)?;
    let parent = path.parent().ok_or("没有导出目录")?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    tmp.write_all(&data)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    tmp.persist_noclobber(&path)
        .map_err(|e| match e.error.kind() {
            std::io::ErrorKind::AlreadyExists => "目标文件已存在，请另取文件名".to_owned(),
            _ => e.error.to_string(),
        })?;
    Ok(path)
}

enum Intent {
    Read,
    Write(Format, Book),
}
enum Done {
    Imported(Book),
    Exported(PathBuf),
}
struct Task {
    handle: Option<thread::JoinHandle<()>>,
    result: mpsc::Receiver<Result<Done>>,
}
impl Drop for Task {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
#[derive(Default)]
pub(super) struct Transfer {
    pub format: Format,
    pub status: String,
    intent: Option<Intent>,
    selected: Option<(Intent, PathBuf)>,
    task: Option<Task>,
}
impl Colors {
    pub fn importing(&self) -> bool {
        matches!(self.transfer.intent, Some(Intent::Read))
    }
    pub fn exporting(&self) -> bool {
        matches!(self.transfer.intent, Some(Intent::Write(..)))
    }
    pub fn busy(&self) -> bool {
        self.transfer.intent.is_some()
            || self.transfer.selected.is_some()
            || self.transfer.task.is_some()
    }
    pub fn file(&mut self, path: Option<PathBuf>) {
        let Some(request) = self.transfer.intent.take() else {
            return;
        };
        if let Some(path) = path {
            self.transfer.selected = Some((request, path));
        } else {
            self.transfer.status = "已取消文件选择".into();
        }
    }
    pub(super) fn request_import(&mut self, desk: &mut Desk) {
        if self.busy() || self.library.loading {
            return;
        }
        self.transfer.intent = Some(Intent::Read);
        self.transfer.status = "请选择色板文件".into();
        desk.requests.push(Request::Open);
    }
    pub(super) fn request_export(&mut self, desk: &mut Desk, swatches: &[Rgb]) {
        if self.busy() || self.library.loading {
            return;
        }
        let book = self
            .library
            .current()
            .cloned()
            .unwrap_or_else(|| Book::plain("自定义色板", swatches));
        if book.colors.is_empty() {
            self.transfer.status = "请先加入颜色再导出".into();
            return;
        }
        let format = self.transfer.format;
        let name = format!(
            "MouseDraw-{}.{}",
            library::safe_title(&book.name),
            format.ext()
        );
        self.transfer.intent = Some(Intent::Write(format, book));
        self.transfer.status = "请选择新的文件名".into();
        desk.requests.push(Request::SaveAs { name });
    }
    pub fn tick_files(&mut self, desk: &mut Desk, _swatches: &mut Vec<Rgb>) {
        self.poll_storage(desk);
        self.flush_library(desk);
        if let Some((request, path)) = self.transfer.selected.take() {
            let wake = desk.wake.clone();
            let (tx, result) = mpsc::channel();
            let worker = thread::Builder::new()
                .name("swatch-exchange".into())
                .spawn(move || {
                    let reply = match request {
                        Intent::Read => read(&path).map(Done::Imported),
                        Intent::Write(kind, book) => save(path, kind, book).map(Done::Exported),
                    };
                    let _ = tx.send(reply);
                    wake.notify();
                });
            match worker {
                Ok(handle) => {
                    self.transfer.task = Some(Task {
                        handle: Some(handle),
                        result,
                    });
                    self.transfer.status = "正在处理色板…".into();
                }
                Err(e) => {
                    self.transfer.status = e.to_string();
                    desk.message = self.transfer.status.clone();
                }
            }
        }
        let Some(task) = &self.transfer.task else {
            return;
        };
        let response = match task.result.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => {
                if !desk.wake.active() {
                    desk.context
                        .request_repaint_after(Duration::from_millis(75));
                }
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err("色板任务意外中止".into()),
        };
        self.transfer.task = None;
        self.transfer.status = match response {
            Ok(Done::Imported(book)) => {
                let count = book.colors.len();
                match self.library.append(book) {
                    Ok(()) => {
                        self.books.reset();
                        self.custom_only = false;
                        self.page(375);
                        format!("已新增色板 · {count} 色")
                    }
                    Err(e) => e,
                }
            }
            Ok(Done::Exported(path)) => {
                if desk.android {
                    desk.requests.push(Request::Share(path));
                    "已生成色板，请选择保存位置".into()
                } else {
                    "色板已导出".into()
                }
            }
            Err(e) => format!("色板操作失败 · {e}"),
        };
        desk.message = self.transfer.status.clone();
        self.flush_library(desk);
    }
}
