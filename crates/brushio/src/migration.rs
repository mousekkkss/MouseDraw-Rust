//! Opt-in, read-only migration into a detached in-memory catalogue.
//!
//! Call only from a worker after the user selects a folder or a backup. No
//! profile discovery, live database opens, writes, temporary copies, network
//! access, or path expansion from a brush record. Callers can preview the
//! result before merging it into their own catalogue. Indices in every field
//! refer to the same order as `presets`. Tool order is brush, eraser, smudge.
//!
//! A portable JSON export may contain:
//! - `brushes`: an array or an ID-to-record object from MouseDraw.brushes
//! - `localStorage`: tools, three tipState keys, favorites and recent lists
//! - `slots`: brush/eraser/smudge entries from MouseDraw-ToolTips.slots
//!
//! Values in localStorage may be either decoded or JSON strings. A ZIP may
//! instead contain brushes.json, localStorage.json, MouseDraw-ToolTips.slots.json,
//! an Android studio.pen.xml backup, and the selected original brush files.
//! A bare array or single MouseDrawBrush/1 object also works.
mod android;
mod desktop;
mod electron;
mod level;
mod source;
#[cfg(test)]
mod tests;
mod v8;

use crate::{Budget, MAX_FILE_BYTES, MIB, Parse, Preset, Problem, debit, settings, title};
use mousedraw_ink::{Brush, Tool};
use serde_json::Value;
use source::{Kind, Source, leaf};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

const TOOLS: [Tool; 3] = [Tool::Brush, Tool::Eraser, Tool::Smudge];

#[derive(Debug, Default)]
pub struct Migration {
    pub presets: Vec<Preset>,
    /// Preset indices in the old favorites order.
    pub favorites: Vec<usize>,
    /// Most recent first in each tool slot.
    pub recent: [Vec<usize>; 3],
    pub selected: [Option<usize>; 3],
    /// Complete per-tool overrides. Call Brush::style_only before writing to
    /// a separate preferences file if resources already live in the catalogue.
    pub tuning: [BTreeMap<usize, Brush>; 3],
    pub warnings: Vec<String>,
}

#[derive(Default)]
struct Builder {
    output: Migration,
    ids: BTreeMap<String, usize>,
    shelves: BTreeMap<String, Option<usize>>,
    missing: BTreeSet<String>,
    desktop: desktop::Preferences,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 768 && !id.chars().any(char::is_control)
}

impl Builder {
    fn warn(&mut self, s: &str) {
        let warnings = &mut self.output.warnings;
        if warnings.len() < 24 && !warnings.iter().any(|e| e == s) {
            warnings.push(s.to_owned());
        }
    }

    fn recover(&mut self, result: Parse<()>) -> Parse<()> {
        match result {
            Ok(()) => Ok(()),
            Err(Problem::Invalid(reason)) => {
                self.warn(reason);
                Ok(())
            }
            Err(limit) => Err(limit),
        }
    }

    fn push(&mut self, id: &str, mut preset: Preset) -> usize {
        preset.brush = preset.brush.normalized();
        if valid_id(id)
            && let Some(&index) = self.ids.get(id)
        {
            self.output.presets[index] = preset;
            return index;
        }
        let index = self.output.presets.len();
        self.output.presets.push(preset);
        if valid_id(id) {
            self.ids.insert(id.to_owned(), index);
        }
        index
    }

    fn resolve(&self, id: &str) -> Option<usize> {
        if !valid_id(id) {
            return None;
        }
        if let Some(&i) = self.ids.get(id) {
            return Some(i);
        }
        // Shelf references carry the old library ID. Match only a unique
        // relative shelf path. Never turn the string into a filesystem path.
        let (_, path) = id.strip_prefix("shelf:")?.split_once('/')?;
        self.shelves.get(path).copied().flatten()
    }

    fn lookup(&mut self, id: &str) -> Option<usize> {
        let index = self.resolve(id);
        if index.is_none() && valid_id(id) && self.missing.len() < 1024 {
            self.missing.insert(id.to_owned());
        }
        index
    }

    fn references<'a>(&mut self, ids: impl Iterator<Item = &'a str>, limit: usize) -> Vec<usize> {
        let mut seen = BTreeSet::new();
        ids.take(2048)
            .filter_map(|id| self.lookup(id))
            .filter(|i| seen.insert(*i))
            .take(limit)
            .collect()
    }

    fn file(&mut self, name: &str, bytes: &[u8], budget: &mut Budget) -> Parse<()> {
        let items = crate::decode(name, bytes, budget)?;
        let (stem, extension) = leaf(name).rsplit_once('.').ok_or("错误的笔刷文件名")?;
        let native = stem.starts_with("custom-") || stem.starts_with("material-");
        let library = extension.eq_ignore_ascii_case("mdbrush") && !native;
        let builtin = stem.strip_prefix("prbr-").is_some_and(|n| {
            !n.is_empty() && n.len() <= 6 && n.bytes().all(|b| b.is_ascii_digit())
        });
        let id = if items.len() == 1 && (native || builtin) {
            stem
        } else {
            ""
        };
        for mut preset in items {
            if native || builtin || library || preset.group.is_none() {
                let group = if native {
                    "自定义"
                } else if builtin {
                    "PRBR"
                } else if library {
                    "工程库"
                } else {
                    "导入"
                };
                preset.group = Some(group.to_owned());
            }
            let index = self.push(id, preset);
            if library {
                let shelf = name.rfind("笔刷/").map_or(name, |pos| &name[pos..]);
                self.shelves
                    .entry(shelf.to_owned())
                    .and_modify(|i| *i = None)
                    .or_insert(Some(index));
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Parse<Migration> {
        if self.output.presets.is_empty() {
            return Err(
                "没有找到可恢复的旧版笔刷，请提供笔刷文件、完整的导出记录或离线备份".into(),
            );
        }
        if !self.missing.is_empty() {
            self.warn("部分历史引用缺少相应的旧版原件，未按名称猜测或替换笔刷");
        }
        Ok(self.output)
    }

    fn load(mut self, mut source: Source<'_>, budget: &mut Budget) -> Parse<Migration> {
        // First the original files, then saved records (which can override
        // bundled IDs), finally per-tool preferences and user-created copies.
        for kind in [Kind::Brush, Kind::Record, Kind::Local, Kind::Tips] {
            for name in source.names(kind) {
                let result = source
                    .read(&name, MAX_FILE_BYTES)
                    .and_then(|bytes| match kind {
                        Kind::Brush => self.file(&name, &bytes, budget),
                        _ => self.export(kind, &bytes, budget),
                    });
                self.recover(result)?;
            }
        }
        let result = self.electron(&mut source, budget);
        self.recover(result)?;
        let result = self.restore_desktop(budget);
        self.recover(result)?;
        let settings = source.names(Kind::Native);
        if settings.len() > 1 {
            self.warn("发现多个 Android 参数文件，请分别选择每份备份");
        } else if let Some(name) = settings.first() {
            let result = source
                .read(name, 4 * MIB)
                .and_then(|bytes| self.android(&bytes, budget));
            self.recover(result)?;
        }
        self.finish()
    }
}

/// Read only the user's explicitly selected local legacy folder. Pass an
/// absolute path to the folder itself. No disk roots, symlinks or UNC paths.
pub fn directory(path: &Path) -> Result<Migration, String> {
    let mut budget = Budget::default();
    Source::directory(path, &mut budget)
        .and_then(|source| Builder::default().load(source, &mut budget))
        .map_err(|e| e.message().to_owned())
}

/// Decode a ZIP or portable JSON backup entirely in memory.
pub fn backup(bytes: &[u8]) -> Result<Migration, String> {
    fn parse(bytes: &[u8]) -> Parse<Migration> {
        if bytes.is_empty() || bytes.len() > MAX_FILE_BYTES {
            return Err("备份为空或超过单次读取上限".into());
        }
        let mut budget = Budget::default();
        let mut builder = Builder::default();
        if bytes.starts_with(b"PK") {
            return builder.load(Source::zip(bytes, &mut budget)?, &mut budget);
        }
        builder.export(Kind::Record, bytes, &mut budget)?;
        builder.restore_desktop(&mut budget)?;
        builder.finish()
    }
    parse(bytes).map_err(|e| e.message().to_owned())
}
