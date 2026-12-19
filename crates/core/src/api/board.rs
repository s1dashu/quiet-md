//! 画板: the Excalidraw engine (`board`) and board files and blocks (`whiteboard`), item by item.

pub mod actions { pub use crate::board::actions::{ActionResult, action_align_bottom, action_align_horizontally_centered, action_align_left, action_align_right, action_align_top, action_align_vertically_centered, action_bring_forward, action_bring_to_front, action_change_background_color, action_change_opacity, action_change_stroke_color, action_distribute_horizontally, action_distribute_vertically, action_duplicate_selection, action_flip_horizontal, action_flip_vertical, action_group, action_send_backward, action_send_to_back, action_set_link, action_ungroup}; }
pub mod app_state { pub use crate::board::app_state::AppState; }
pub mod binding { pub use crate::board::binding::{NO_BINDING_HOOKS, bind_binding_element}; }
pub mod consts { pub use crate::board_model::consts::DEFAULT_ZOOM; }
pub mod fractional_index { pub use crate::board::fractional_index::sync_invalid_indices; }
pub mod groups { pub use crate::board::groups::select_groups_for_selected_elements; }
pub mod history { pub use crate::board::history::CaptureUpdateAction; }
pub mod mutate { pub use crate::board::mutate::mutate_element; }
pub mod transform { pub use crate::board::transform::{TransformOpts, convert_to_excalidraw_elements}; }
pub mod types { pub use crate::board_model::types::{BindMode, Element, FileData, StartOrEnd}; }
pub mod whiteboard { pub use crate::whiteboard::{ApproxMeasure, Board, DEFAULT_HEIGHT, board_of, file_doc}; }
pub mod export_svg { pub use crate::board::export_svg::{SvgExportOpts, export_to_svg}; }
pub mod text_measure { pub use crate::board::text_measure::{Font, Measure, TestMeasure}; }
