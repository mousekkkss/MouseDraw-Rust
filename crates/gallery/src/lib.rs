//! Native gallery model and local disk operations. All blocking functions
//! take immutable input and run in the workbench's bounded worker pool.
mod catalog;
mod files;
mod layout;
mod preview;
mod studies;
#[cfg(test)]
mod tests;

pub use catalog::{
    Bank, Card, Kind, Stamp, extension, image_file, leaf, parent, project_file, scan,
};
pub use files::{Change, Job, Outcome, apply, apply_with_progress, export, export_with_progress};
pub use layout::{
    Arrangement, Metrics, Mode, Page, Place, Query, Sort, Stack, State, View, select,
};
pub use preview::{Info, Picture, history, image_document, thumbnail};
pub use studies::{STUDIES, study_document};

type Result<T> = std::result::Result<T, String>;
const INVALID: &str = "文件名或工程库路径无效";
const CHANGED: &str = "文件已变更或正在保存，请刷新工程库后重试";
const BUDGET: &str = "预览超出当前内存预算";
const TOO_MANY: &str = "工程库项目过多，请按目录拆分后浏览";
const DATA_LIMIT: u64 = 16 << 20;
const MAX: usize = 100_000;
fn io(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::AlreadyExists => "已有同名项目，原文件已保留".into(),
        std::io::ErrorKind::NotFound => "文件不存在，请刷新工程库".into(),
        std::io::ErrorKind::PermissionDenied => "目录不可写或正在使用，请检查访问权限".into(),
        _ => format!("工程库读写失败，{e}"),
    }
}
