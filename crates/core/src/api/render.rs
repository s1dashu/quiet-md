//! What drawing needs from the core: the palettes text and cells are coloured from.

pub mod palette { pub use crate::palette::{BG_COLORS, CALLOUT_BG_COLORS, CELL_BG_COLORS, FONT_COLORS, HUES, custom_from_input}; }
pub mod highlight { pub use crate::highlight::spans; }
