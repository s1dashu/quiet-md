//! 设置 › 通用 › 你的资料: the picture and the name (`profile`), and the dialog a picked picture
//! is cut round in — dragged to place, zoomed by the slider or the wheel, the circle what is kept.

 
use gpui::*;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

/// The cutting box and the circle in it.
pub(crate) const VIEW: f32 = 280.;
pub(crate) const CIRCLE: f32 = 232.;
/// How far in the slider zooms (from the picture just covering the circle).
pub(crate) const ZOOM_MAX: f32 = 4.;

/// A picture being cut: its size in pixels, the zoom (1: it just covers the circle), the point of
/// it under the circle's centre (pixels), and a drag's start (pointer, centre then).
pub struct AvatarCrop { pub path: PathBuf, pub(crate) w: f32, pub(crate) h: f32, pub(crate) zoom: f32, pub(crate) cx: f32, pub(crate) cy: f32, pub(crate) drag: Option<(Point<Pixels>, f32, f32)>, pub(crate) slide: bool, pub(crate) slider: Rc<Cell<Bounds<Pixels>>> }

impl AvatarCrop {
    #[cfg(not(target_family = "wasm"))]
    pub fn new(path: PathBuf, w: f32, h: f32) -> Self { AvatarCrop { path, w, h, zoom: 1., cx: w / 2., cy: h / 2., drag: None, slide: false, slider: Rc::default() } }
    /// Points on screen a pixel of the picture takes.
    pub(crate) fn scale(&self) -> f32 { CIRCLE / self.w.min(self.h) * self.zoom }
    /// The circle stays on the picture.
    pub(crate) fn clamp(&mut self) {
        let half = CIRCLE / 2. / self.scale();
        self.cx = self.cx.clamp(half, (self.w - half).max(half));
        self.cy = self.cy.clamp(half, (self.h - half).max(half));
    }
    pub(crate) fn set_zoom(&mut self, z: f32) { self.zoom = z.clamp(1., ZOOM_MAX); self.clamp() }
    /// The square kept: its corner and side, in the picture's pixels.
    #[cfg(not(target_family = "wasm"))]
    pub fn square(&self) -> (f32, f32, f32) { let side = CIRCLE / self.scale(); (self.cx - side / 2., self.cy - side / 2., side) }
}
