//! Local materials. No network, remote catalogues, system settings or executable payloads.
//! All file operations and pixel processing are intended for a workset scheduler.
#![forbid(unsafe_code)]

mod catalog;
mod codec;
mod imaging;
mod legacy;
mod placement;
mod source_preview;
mod stock;
mod store;

pub use catalog::{
    Book, Card, Folder, Kind, Mark, Meta, Origin, Query, Scope, Sort, Usage, clean, tags,
};
pub use codec::Material;
pub use imaging::{Capture, Preview, Tone, brush_preview, capture, texture_image};
pub use mousedraw_workset::Context;
pub use placement::{Arrange, Fit, Placement, Repeat, Tint, insert, new_document};
pub use source_preview::{PreparedPreview, save_legacy_preview};
pub use store::{Collection, Export, Library, Report};

type Result<T> = std::result::Result<T, String>;
const MIB: usize = 1024 * 1024;
const LIMIT: usize = 64 * MIB;
const PIXELS: u64 = 32 * MIB as u64;
const SIDE: u32 = 16_384;
const MAX_CARD: usize = 30_000;
const MAX_BOOK: usize = 4 * MIB;

fn new_id() -> Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| "无法生成素材编号")?;
    Ok(format!("mat-{:032x}", u128::from_be_bytes(bytes)))
}

fn dimensions(w: u32, h: u32) -> Result<usize> {
    let area = u64::from(w) * u64::from(h);
    if w > SIDE || h > SIDE || area == 0 || area > PIXELS {
        return Err("素材单边上限 16384 像素，总面积上限 32 Mi 像素".into());
    }
    Ok(area as usize)
}

fn guard(bytes: usize, budget: usize) -> Result<()> {
    if bytes > budget {
        return Err("素材超出本次可用内存，请缩小图像或减少选择数量".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
