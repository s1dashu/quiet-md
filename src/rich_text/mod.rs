//! Rich text as the editor and every text field draw it, below them both: `RichTextElement`
//! (shaping, wrapping, bidi, the caret), the equations in it (KaTeX), and the looks of the
//! inline objects it paints (按钮, 文件, 提醒). What edits it lives above: `editor`, `input`.

pub mod button;
pub mod caret_glide;
pub mod edit_menu;
pub mod file_kind;
pub mod math;
pub mod reminder_time;
pub mod text;
