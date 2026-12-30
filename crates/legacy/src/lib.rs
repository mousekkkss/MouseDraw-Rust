//! Read-only access to legacy MouseDraw projects, with explicit MDS 1
//! compatibility export. Call these blocking operations from a workset job.
//! The importer never resolves linked files or runs any embedded actions.

#![forbid(unsafe_code)]

mod assets;
mod codec;
mod cover;
mod directory;
mod export;
mod filters;
mod manifest;
mod media;
mod paper;
pub mod originals;
mod profiles;
mod reader;
mod repair;
mod text;
mod traces;
pub mod transfer;
mod vector;
mod writer;

#[cfg(test)]
mod tests;

pub use cover::{preview,gallery_cover};
pub use reader::{read,from_bytes,read_for_transfer,read_for_preview};
pub use vector::complete_masks;
pub use writer::{write,write_reservation,write_with_limit};

/// Cheap save-completion hint. Never decode a profile on the UI thread.
pub fn compatibility_note(doc:&mousedraw_canvas::Document)->Option<&'static str>{
    use mousedraw_filters::icc;
    let type_layers=doc.layers.iter().any(|l|l.metadata.contains_key(mousedraw_typography::TEXT));
    let color=doc.metadata.contains_key(icc::SETTINGS);
    let filters=doc.layers.iter().any(|l|l.metadata.contains_key(mousedraw_canvas::effect::STACK));
    let log=doc.metadata.contains_key(traces::INDEX)
        ||doc.metadata.get(manifest::ROOT).is_some_and(|s|s.contains("\"coInk\""));
    if log&&(filters||type_layers||color){
        Some("旧版只启用仍与原图层匹配的协作笔迹。其余记录已单独保留。重排文字、滤镜效果或校样可能不同，请保留 MDS 2 原稿。")
    }else if log{
        Some("旧版只启用仍与原图层匹配的协作笔迹。其余记录已单独保留，不能在旧版中撤销。请保留 MDS 2 原稿。")
    }else if filters && (type_layers || color) {
        Some("兼容副本已保留可见像素和滤镜原图。旧版重算滤镜或文字排版可能有差异，原生校样请在 Rust 版查看。请保留 MDS 2 原稿。")
    } else if filters {
        Some("已保存可见像素、原图及可编辑滤镜参数。旧版重算滤镜的效果可能有差异，请保留 MDS 2 原稿。")
    } else if type_layers && color {
        Some("跨版本编辑文字需有相同字体，重排效果可能不同。旧版按原色显示，原生校样和文字辅助线请在 Rust 版查看。请保留 MDS 2 原稿。")
    } else if type_layers {
        Some("已保存可编辑文字和原像素，不含字体文件。旧版重新排版时字体和渲染差异可能改变字形或换行。请保留 MDS 2 原稿。")
    } else if color && !doc.assets.contains_key(icc::TARGET) {
        Some("旧版按原稿色彩显示，原生合成校样设置可在 MouseDraw Rust 重开此副本时恢复。请保留 MDS 2 原稿。")
    } else if color {
        Some("旧版使用嵌入的 ICC。原生校样选项请在 MouseDraw Rust 中查看，并保留 MDS 2 原稿。")
    } else {
        None
    }
}

use mousedraw_canvas::Document;
use serde_json::Value;
use sha2::{Digest, Sha256};

pub struct Imported {
    pub doc: Document,
    pub warnings: Vec<String>,
}

pub const MAGIC: &[u8; 8] = b"MDS\x1a0001";
pub const MDRAW: &[u8; 8] = b"MDRAW001";

type Result<T> = std::result::Result<T, String>;
type Hash = [u8; 32];
const SIDE: usize = 256;
const MAX_BLOCK: usize = SIDE * SIDE * 4 + 1;
const MAX_REFS: usize = 65_536;
const HEADER: usize = 48;
const HEAD_LIMIT: usize = 16 << 20;
const COVER_LIMIT: usize = 1 << 20;
const ASSET_LIMIT: usize = 512 << 20;
const INVALID: &str = "旧工程目录、尺寸或引用无效";
const RANGE: &str = "已超出 MDS 1 兼容范围，请改存 MDS 2";
const BUDGET: &str = "旧工程解码超出当前内存预算，原文件未修改";
const MISSING: &str = "旧工程的扩展面或附件与图层不再匹配，请改存 MDS 2";
const PAYLOAD: &str = "数据块截断、校验不符或解码长度无效";

fn hash(data: &[u8]) -> Hash {
    Sha256::digest(data).into()
}

fn io(e: std::io::Error) -> String {
    format!("工程读写失败，{e}")
}

fn count(n: &Value) -> Result<usize> {
    n.as_u64()
        .and_then(|n| n.try_into().ok())
        .ok_or_else(|| INVALID.into())
}

fn dims(width: usize, height: usize) -> Result<()> {
    if !(1..=16384).contains(&width)
        || !(1..=16384).contains(&height)
        || width * height > 67_108_864
    {
        return Err(RANGE.into());
    }
    Ok(())
}

fn grid(width: usize, height: usize) -> usize {
    width.div_ceil(SIDE) * height.div_ceil(SIDE)
}

fn nonnull<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    v.get(name).filter(|v| !v.is_null())
}

struct Budget(usize);
impl Budget {
    fn need(&self, bytes: usize) -> Result<()> {
        if bytes > self.0 {
            Err(BUDGET.into())
        } else {
            Ok(())
        }
    }
    fn spend(&mut self, bytes: usize) -> Result<()> {
        self.0 = self.0.checked_sub(bytes).ok_or(BUDGET)?;
        Ok(())
    }
}
