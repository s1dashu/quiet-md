mod agent_note;
mod board;
mod mindmap;
mod datatable;
mod button;
mod caption;
pub use caption::code_name;
pub(crate) mod catalogue;
pub mod conflict_bar;
mod countdown;
mod cover;
pub mod comments;
mod comment_peek;
pub use comments::when as comment_when;
mod ctxmenu;
pub use fdl_core::editor::core;
mod drag;
pub mod emoji;
mod embed;
mod emoji_picker;
mod file;
mod find;
mod gap;
mod grid;
pub mod image;
pub mod keymap;
mod link;
pub(crate) mod linked;
pub mod links;
pub mod menus;
pub(crate) mod overlays;
mod numbering;
mod painter;
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
mod pdf;
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
pub(crate) use pdf::{first_page as pdf_first_page, flush_all as flush_pdfs};
#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
pub(crate) fn flush_pdfs(_: &mut gpui::App) {}
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
mod code;
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
pub(crate) use code::look as code_look;
mod place;
#[cfg(not(any(mobile, target_family = "wasm")))]
pub(crate) mod picgo;
mod proof;
pub(crate) mod props;
mod reading;
pub(crate) mod card;
mod scrollbar;
pub mod reminder;
mod html_preview;
pub(crate) mod render;
pub(crate) use render::equation_numbers;
mod subpages;
pub mod vim;
pub mod table;
mod table_rows;
pub use fdl_core::editor::table_ops;
mod toc;
pub(crate) mod touch;
pub mod view;

/// What an editor asks of the window it is in, which it doesn't hold (`app::editor_host`, given
/// at the start): a board's link out followed there, and the document the window shows.
pub struct Host {
    /// `quietmd://`, or relative to the window's document.
    pub open_link: fn(gpui::AnyWindowHandle, String, &mut gpui::App),
    pub current: fn(gpui::AnyWindowHandle, &gpui::App) -> Option<String>,
}
pub static HOST: std::sync::OnceLock<Host> = std::sync::OnceLock::new();
