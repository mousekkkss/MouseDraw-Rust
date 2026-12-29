//! Cross-platform workbench. All shell coordinates enter via the platform boundary.
mod platform;
mod view;
pub use platform::{Pointer,Phase,Source,Event,Request};
pub use view::View;
