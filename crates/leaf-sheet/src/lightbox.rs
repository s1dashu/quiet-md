//! The lightbox over the grid: a full-window dark viewer for a cell's picture, fitted to the
//! window, zoomed about the pointer, panned when larger than the window and turned in quarter
//! turns — the same viewer Quiet.md opens a picture in.
//!
//! A single click without a drag closes it, as does Escape. The controls float over the dark
//! backdrop: a round close button at the top right and a glass pill at the bottom with zoom out,
//! the percentage, zoom in, fit/actual size and rotate. They fade away after five still seconds
//! and come back on the next pointer move.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::*;

use crate::sheet::SheetState;
use crate::theme::{FontExt as _, Icon, Theme, font, icons};

const FADE: f32 = 0.2;
/// A picture whose pixels can't be measured opens at this shape.
const FALLBACK: (f32, f32) = (480.0, 270.0);
const MIN_SCALE: f32 = 0.1;
const MAX_SCALE: f32 = 5.0;
/// How long still the pointer leaves the controls up before they fade.
const IDLE: Duration = Duration::from_secs(5);

static NEXT: AtomicU64 = AtomicU64::new(1);

pub struct Lightbox {
    pub key: String,
    /// The picture's own pixel size, as shown (a photo's EXIF orientation applied).
    pub size: (f32, f32),
    /// Screen pixels per picture pixel.
    pub scale: f32,
    /// The scale the picture first fitted the window at.
    pub fit: f32,
    pub tx: f32,
    pub ty: f32,
    /// Quarter turns counter-clockwise.
    pub rot: u8,
    /// Showing the picture at 100%, not fitted.
    pub orig: bool,
    /// The window's size in pixels.
    pub vp: (f32, f32),
    pub need_fit: bool,
    pub opened: Instant,
    pub closing: Option<Instant>,
    /// Whether the controls are shown, and since when they fade in or out.
    pub chrome: bool,
    pub chrome_t: Instant,
    pub last_move: Instant,
    /// Where a press on the picture began, and the pan it began from.
    pub press: Option<(Point<Pixels>, f32, f32)>,
    pub moved: bool,
    /// The turned pixels, while one of the quarter turns is shown.
    pub rotated: Option<Arc<RenderImage>>,
    /// The picture decoded once (EXIF orientation applied), so turning it doesn't decode the
    /// file again.
    base: Option<Arc<image::DynamicImage>>,
    generation: u64,
}

/// `cubic-bezier(.34,.69,.1,1)`, roughly.
fn ease_out(k: f32) -> f32 {
    1.0 - (1.0 - k).powi(3)
}

/// The viewer's first zoom of a `w`×`h` picture in a `vw`×`vh` window: a tall strip at a column's
/// width from its top, anything else whole, small ones enlarged up to a cap.
fn fit_scale(w: f32, h: f32, vw: f32, vh: f32) -> f32 {
    if h / w > 2.4 && h >= vh && w > 400.0 {
        return 520f32.min(0.95 * vw) / w;
    }
    let cap: f32 = if w < 400.0 || h < 400.0 {
        2.55
    } else if w < 800.0 || h < 800.0 {
        2.0
    } else {
        1.0
    };
    cap.min(0.95 * vw / w).min(0.9 * vh / h)
}

/// The picture's pixel size from its header, with a photo's EXIF orientation applied, as gpui
/// turns the pixels when it decodes them.
fn natural_size(bytes: &[u8]) -> Option<(f32, f32)> {
    use image::ImageDecoder as _;
    use image::metadata::Orientation;
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    let turn = matches!(
        decoder.orientation().unwrap_or(Orientation::NoTransforms),
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    let (w, h) = if turn { (h, w) } else { (w, h) };
    Some((w.max(1) as f32, h.max(1) as f32))
}

/// The picture's pixels as decoded, with a photo's EXIF orientation applied. Kept so turning
/// it later is a pixel copy instead of another decode of the file.
fn decode_base(bytes: &[u8]) -> Option<Arc<image::DynamicImage>> {
    use image::ImageDecoder as _;
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok()?;
    let mut im = image::DynamicImage::from_decoder(decoder).ok()?;
    im.apply_orientation(orientation);
    Some(Arc::new(im))
}

/// The decoded picture turned by `rot` quarter turns, in the BGRA bytes gpui draws.
fn turn_pixels(base: &image::DynamicImage, rot: u8) -> Arc<RenderImage> {
    let im = match rot {
        1 => base.rotate270(),
        2 => base.rotate180(),
        3 => base.rotate90(),
        _ => base.clone(),
    };
    let mut buf = im.into_rgba8();
    for px in buf.pixels_mut() {
        px.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(buf)]))
}

impl Lightbox {
    pub fn new(key: String, bytes: Option<&[u8]>) -> Self {
        let now = Instant::now();
        Self {
            key,
            size: bytes.and_then(natural_size).unwrap_or(FALLBACK),
            scale: 1.0,
            fit: 0.0,
            tx: 0.0,
            ty: 0.0,
            rot: 0,
            orig: false,
            vp: (0.0, 0.0),
            need_fit: true,
            opened: now,
            closing: None,
            chrome: true,
            chrome_t: now,
            last_move: now,
            press: None,
            moved: false,
            rotated: None,
            base: None,
            generation: NEXT.fetch_add(1, Ordering::SeqCst),
        }
    }

    /// The shown picture's size in its current turn.
    pub fn turned_size(&self) -> (f32, f32) {
        let (w, h) = self.size;
        if self.rot % 2 == 1 { (h, w) } else { (w, h) }
    }

    /// Fits the picture to the window, as it first opens.
    pub fn fit(&mut self) {
        let (w, h) = self.turned_size();
        let (vw, vh) = self.vp;
        self.scale = fit_scale(w, h, vw, vh);
        self.tx = 0.0;
        let tall = h / w > 2.4 && h >= vh && w > 400.0;
        self.ty = if tall && self.rot == 0 {
            (h * self.scale - vh) / 2.0
        } else {
            0.0
        };
        self.need_fit = false;
    }

    /// Keeps the picture's edges outside the window; what fits is centred.
    pub fn clamp(&mut self) {
        let (w, h) = self.turned_size();
        let (vw, vh) = self.vp;
        let fix = |t: f32, size: f32, vp: f32| {
            if size <= vp {
                0.0
            } else {
                t.clamp(-(size - vp) / 2.0, (size - vp) / 2.0)
            }
        };
        self.tx = fix(self.tx, w * self.scale, vw);
        self.ty = fix(self.ty, h * self.scale, vh);
    }

    pub fn zoom(&mut self, factor: f32) {
        let s = (self.scale * factor).clamp(MIN_SCALE, MAX_SCALE);
        let k = s / self.scale;
        self.scale = s;
        self.tx *= k;
        self.ty *= k;
        self.orig = false;
        self.clamp();
    }

    /// Zooms keeping the picture's point under `at` (window coordinates) where it is.
    pub fn zoom_at(&mut self, factor: f32, at: Point<Pixels>) {
        let (old, tx, ty) = (self.scale, self.tx, self.ty);
        let (px_, py_) = (
            f32::from(at.x) - self.vp.0 / 2.0,
            f32::from(at.y) - self.vp.1 / 2.0,
        );
        self.zoom(factor);
        let k = self.scale / old;
        self.tx = px_ - (px_ - tx) * k;
        self.ty = py_ - (py_ - ty) * k;
        self.clamp();
    }

    /// Switches between 100% and fitting the window.
    pub fn toggle(&mut self) {
        if self.orig && (self.scale - 1.0).abs() < 0.01 {
            self.fit();
        } else {
            self.scale = 1.0;
            self.tx = 0.0;
            self.ty = 0.0;
            self.orig = true;
            self.clamp();
        }
    }

    pub fn can_drag(&self) -> bool {
        let (w, h) = self.turned_size();
        w * self.scale > self.vp.0 + 0.5 || h * self.scale > self.vp.1 + 0.5
    }
}

impl SheetState {
    /// Opens the active cell's picture in the lightbox, if it holds one.
    pub fn open_image_preview(&mut self, cx: &mut Context<Self>) -> bool {
        if !(self.features.lightbox && self.features.images) {
            return false;
        }
        let Some((key, _)) = self.active_image() else {
            return false;
        };
        let pic = self.picture(&key);
        self.preview = Some(Lightbox::new(
            key,
            pic.as_ref().map(|p| p.bytes.as_slice()),
        ));
        // The controls fade away after a while unless the pointer moves.
        self.watch_chrome(cx);
        cx.notify();
        // Decode the pixels in the background now, so a later turn is ready at once.
        if let (Some(lb), Some(pic)) = (&self.preview, pic) {
            let generation = lb.generation;
            let bytes = pic.bytes.clone();
            let task = cx.background_executor().spawn(async move { decode_base(&bytes) });
            cx.spawn(async move |this, cx| {
                let base = task.await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(lb) = &mut this.preview
                        && lb.generation == generation
                        && lb.base.is_none()
                        && let Some(base) = base
                    {
                        lb.base = Some(base);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        true
    }

    /// Starts closing the viewer, fading it out.
    pub fn close_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(lb) = &mut self.preview
            && lb.closing.is_none()
        {
            lb.closing = Some(Instant::now());
            cx.notify();
        }
    }

    pub fn zoom_preview(&mut self, factor: f32, cx: &mut Context<Self>) {
        if let Some(lb) = &mut self.preview {
            lb.zoom(factor);
            cx.notify();
        }
    }

    pub fn zoom_preview_at(&mut self, factor: f32, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(lb) = &mut self.preview {
            lb.zoom_at(factor, at);
            cx.notify();
        }
    }

    pub fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(lb) = &mut self.preview {
            lb.toggle();
            cx.notify();
        }
    }

    /// Turns the picture a quarter turn, turning the kept pixels off the main thread (decoding
    /// the file only if that hasn't finished yet).
    pub fn rotate_preview(&mut self, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.preview else { return };
        lb.rot = (lb.rot + 1) % 4;
        lb.tx = 0.0;
        lb.ty = 0.0;
        lb.rotated = None;
        lb.clamp();
        let rot = lb.rot;
        let generation = lb.generation;
        let key = lb.key.clone();
        let base = lb.base.clone();
        cx.notify();
        let Some(pic) = self.picture(&key) else { return };
        let bytes = pic.bytes.clone();
        let task = cx.background_executor().spawn(async move {
            let base = match base {
                Some(base) => base,
                None => decode_base(&bytes)?,
            };
            let im = turn_pixels(&base, rot);
            Some((base, im))
        });
        cx.spawn(async move |this, cx| {
            let turned = task.await;
            let _ = this.update(cx, |this, cx| {
                let Some(lb) = &mut this.preview else { return };
                if lb.generation != generation || lb.rot != rot {
                    return;
                }
                match turned {
                    Some((base, im)) => {
                        lb.base = Some(base);
                        lb.rotated = Some(im);
                    }
                    None => {
                        // What couldn't be turned stays as it was, fitted whole again.
                        lb.rot = 0;
                        lb.need_fit = true;
                    }
                }
                lb.clamp();
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows the viewer's controls, and starts the countdown that fades them.
    pub fn show_chrome(&mut self, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.preview else { return };
        lb.last_move = Instant::now();
        if lb.chrome {
            return;
        }
        lb.chrome = true;
        lb.chrome_t = Instant::now();
        cx.notify();
        self.watch_chrome(cx);
    }

    /// After five still seconds, fades the controls out.
    fn watch_chrome(&mut self, cx: &mut Context<Self>) {
        let Some(lb) = &self.preview else { return };
        if !lb.chrome {
            return;
        }
        let generation = lb.generation;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let done = this.update(cx, |this, cx| {
                    let Some(lb) = &mut this.preview else { return true };
                    if lb.generation != generation || !lb.chrome {
                        return true;
                    }
                    if lb.last_move.elapsed() < IDLE {
                        return false;
                    }
                    lb.chrome = false;
                    lb.chrome_t = Instant::now();
                    cx.notify();
                    true
                });
                if !matches!(done, Ok(false)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Keys while the viewer is open.
    pub fn preview_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) {
        let cmd = ks.modifiers.platform;
        match ks.key.as_str() {
            "escape" => self.close_preview(cx),
            "up" => self.zoom_preview(1.15, cx),
            "down" => self.zoom_preview(1.0 / 1.15, cx),
            "=" | "+" if cmd => self.zoom_preview(1.15, cx),
            "-" if cmd => self.zoom_preview(1.0 / 1.15, cx),
            "0" | "1" if cmd => self.toggle_preview(cx),
            "space" | " " => {
                if let Some(lb) = &mut self.preview {
                    lb.fit();
                    lb.orig = false;
                    cx.notify();
                }
            }
            "r" if !cmd => self.rotate_preview(cx),
            _ => {}
        }
    }

    /// Fits the viewer on its first frame (and when the window resizes), runs its fades and
    /// clears it once the closing fade has finished.
    pub fn tick_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.preview else { return };
        let size = window.viewport_size();
        let vp = (f32::from(size.width), f32::from(size.height));
        if lb.vp != vp {
            lb.vp = vp;
            lb.need_fit = true;
        }
        if lb.closing.is_some_and(|t| t.elapsed().as_secs_f32() >= FADE) {
            self.preview = None;
            return;
        }
        if lb.need_fit {
            lb.fit();
            lb.fit = lb.scale;
        }
        let animating = lb.opened.elapsed().as_secs_f32() < FADE
            || lb.closing.is_some()
            || lb.chrome_t.elapsed().as_secs_f32() < FADE;
        if animating {
            window.request_animation_frame();
        }
        let _ = cx;
    }
}

/// The turning spinner shown on the dark backdrop for the moment a quarter turn decodes.
fn spinner() -> impl IntoElement {
    svg()
        .data(icons::SPINNER.svg.as_bytes())
        .flex_none()
        .w(px(36.0))
        .h(px(36.0))
        .text_color(rgba(0xFFFFFF99))
        .with_animation(
            "lb-spin",
            Animation::new(Duration::from_millis(900)).repeat(),
            |s, t| s.with_transformation(Transformation::rotate(percentage(t))),
        )
}

fn glyph(glyph: &'static Icon, size: f32, color: Hsla) -> impl IntoElement {
    svg()
        .data(glyph.svg.as_bytes())
        .flex_none()
        .w(px(size))
        .h(px(size))
        .text_color(color)
}

/// One of the pill's buttons: a glyph that runs `f` on press, or dims when it has nothing to do.
fn tool<F>(
    key: &'static str,
    ic: &'static Icon,
    enabled: bool,
    white: Hsla,
    f: F,
    cx: &mut Context<SheetState>,
) -> Stateful<Div>
where
    F: Fn(&mut SheetState, &mut Context<SheetState>) + 'static,
{
    let d = div()
        .id(key)
        .size(px(28.0))
        .mx(px(4.0))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .child(glyph(ic, 18.0, white));
    if enabled {
        d.cursor_pointer()
            .hover(|s| s.bg(rgba(0xFFFFFF29)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _ev: &MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    f(this, cx);
                }),
            )
    } else {
        d.opacity(0.4)
    }
}

/// The lightbox layer, when a picture is open over the grid.
pub fn view(
    this: &SheetState,
    _t: &Theme,
    window: &mut Window,
    cx: &mut Context<SheetState>,
) -> Option<AnyElement> {
    if !this.features.lightbox {
        return None;
    }
    let lb = this.preview.as_ref()?;
    let vp = window.viewport_size();
    let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
    let (bw, bh) = lb.turned_size();
    let (sw, sh) = (bw * lb.scale, bh * lb.scale);
    let (left, top) = (vw / 2.0 + lb.tx - sw / 2.0, vh / 2.0 + lb.ty - sh / 2.0);
    let fade = match lb.closing {
        Some(at) => 1.0 - (at.elapsed().as_secs_f32() / FADE).min(1.0),
        None => ease_out((lb.opened.elapsed().as_secs_f32() / FADE).min(1.0)),
    };
    let k = ease_out((lb.chrome_t.elapsed().as_secs_f32() / FADE).min(1.0));
    let chrome = if lb.chrome { k } else { 1.0 - k };

    let white = white();
    let pic = this.picture(&lb.key);
    let picture: AnyElement = if let Some(pic) = pic {
        // Only a decoded picture gets a box: while a quarter turn decodes there is no white
        // sheet to flash up, just the dark backdrop and a quiet word.
        let shown: Option<AnyElement> = match (lb.rot, &lb.rotated) {
            (0, _) => Some(
                img(pic)
                    .size_full()
                    .object_fit(ObjectFit::Fill)
                    .into_any_element(),
            ),
            (_, Some(im)) => Some(
                img(ImageSource::Render(im.clone()))
                    .size_full()
                    .object_fit(ObjectFit::Fill)
                    .into_any_element(),
            ),
            (_, None) => None,
        };
        match shown {
            Some(content) => div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(sw))
                .h(px(sh))
                .overflow_hidden()
                // The picture covers its box; a faint tint behind it keeps a just-opened one
                // from flashing the window's white while it decodes.
                .bg(rgba(0xFFFFFF0F))
                .child(content)
                .into_any_element(),
            None => div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(sw))
                .h(px(sh))
                .flex()
                .items_center()
                .justify_center()
                .child(spinner())
                .into_any_element(),
        }
    } else {
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .font_spec(font(14.0, 400.0))
            .text_color(rgba(0xFFFFFFB3))
            .child("The image file is missing.")
            .into_any_element()
    };

    let close = div()
        .id("lb-close")
        .absolute()
        .top(px(20.0))
        .right(px(20.0))
        .size(px(40.0))
        .rounded_full()
        .bg(rgba(0x14151799))
        .hover(|s| s.bg(rgba(0x303335BF)))
        .border_1()
        .border_color(rgba(0xFFFFFF1A))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .opacity(chrome)
        .child(glyph(&icons::CLOSE, 20.0, white))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _ev: &MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                this.close_preview(cx);
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|_this, _ev: &MouseUpEvent, _window, cx| {
                cx.stop_propagation();
            }),
        );

    let fitted = lb.orig && (lb.scale - 1.0).abs() < 0.01;
    let label = |s: String| {
        div()
            .min_w(px(40.0))
            .flex()
            .justify_center()
            .font_spec(font(13.0, 400.0))
            .text_color(white)
            .child(s)
    };
    let sep = div()
        .w(px(1.0))
        .h(px(18.0))
        .mx(px(8.0))
        .my(px(2.0))
        .bg(rgba(0xFFFFFF33));
    let zoomed_in = lb.scale < MAX_SCALE - 1e-4;
    let zoomed_out = lb.scale > MIN_SCALE + 1e-4;
    let pill = div()
        .id("lb-pill")
        .h(px(44.0))
        .px(px(10.0))
        .rounded(px(12.0))
        .bg(rgba(0x141517C7))
        .border_1()
        .border_color(rgba(0xFFFFFF1A))
        .shadow_md()
        .flex()
        .items_center()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_this, _ev: &MouseDownEvent, _window, cx| cx.stop_propagation()),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|_this, _ev: &MouseUpEvent, _window, cx| cx.stop_propagation()),
        )
        .child(tool(
            "lb-out",
            &icons::ZOOM_OUT,
            zoomed_out,
            white,
            |this, cx| this.zoom_preview(1.0 / 1.15, cx),
            cx,
        ))
        .child(label(format!("{}%", (lb.scale * 100.0).round() as i32)))
        .child(tool(
            "lb-in",
            &icons::ZOOM_IN,
            zoomed_in,
            white,
            |this, cx| this.zoom_preview(1.15, cx),
            cx,
        ))
        .child(tool(
            "lb-size",
            if fitted { &icons::FIT_PAGE } else { &icons::ONE_TO_ONE },
            true,
            white,
            |this, cx| this.toggle_preview(cx),
            cx,
        ))
        .child(sep)
        .child(tool(
            "lb-rotate",
            &icons::ROTATE,
            true,
            white,
            |this, cx| this.rotate_preview(cx),
            cx,
        ));
    let pill_wrap = div()
        .absolute()
        .bottom(px(20.0))
        .left_0()
        .w(px(vw))
        .flex()
        .justify_center()
        .opacity(chrome)
        .child(crate::ui::observed(pill));

    let layer = div()
        .id("lightbox")
        .key_context("Lightbox")
        .occlude()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .w(px(vw))
        .h(px(vh))
        .bg(rgba(0x000000CC))
        .opacity(fade)
        .on_pinch(cx.listener(|this, ev: &PinchEvent, _window, cx| {
            cx.stop_propagation();
            if ev.delta != 0.0 {
                this.zoom_preview_at(1.0 + ev.delta, ev.position, cx);
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                // The second click of the double click that opened the viewer leaves it open.
                if ev.click_count >= 2 {
                    return;
                }
                if let Some(lb) = &mut this.preview {
                    lb.press = Some((ev.position, lb.tx, lb.ty));
                    lb.moved = false;
                    cx.notify();
                }
            }),
        )
        .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _window, cx| {
            this.show_chrome(cx);
            let Some(lb) = &mut this.preview else { return };
            let Some((from, tx, ty)) = lb.press else { return };
            if ev.pressed_button != Some(MouseButton::Left) {
                lb.press = None;
                return;
            }
            let d = ev.position - from;
            if f32::from(d.x).hypot(f32::from(d.y)) > 5.0 {
                lb.moved = true;
            }
            if lb.can_drag() {
                lb.tx = tx + f32::from(d.x);
                lb.ty = ty + f32::from(d.y);
                lb.clamp();
                cx.notify();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _ev: &MouseUpEvent, _window, cx| {
                cx.stop_propagation();
                // A click without a drag, on the picture or around it, closes.
                let clicked = this
                    .preview
                    .as_mut()
                    .and_then(|lb| lb.press.take().map(|_| !lb.moved))
                    .unwrap_or(false);
                if clicked {
                    this.close_preview(cx);
                }
            }),
        )
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _window, cx| {
            cx.stop_propagation();
            let (dx, dy, lines) = match ev.delta {
                ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y), false),
                ScrollDelta::Lines(l) => (l.x, l.y, true),
            };
            // A mouse wheel turns in lines and zooms about the pointer; a trackpad's two fingers
            // move a zoomed picture.
            if lines && !ev.modifiers.shift && dy != 0.0 {
                let factor = 1.15f32.powf(dy.clamp(-4.0, 4.0));
                this.zoom_preview_at(factor, ev.position, cx);
                return;
            }
            let (dx, dy) = if lines {
                (dx * 150.0, dy * 150.0)
            } else {
                (dx, dy)
            };
            if ev.modifiers.control || ev.modifiers.platform {
                let f = 1.0 + dy.abs() / if ev.modifiers.control { 100.0 } else { 400.0 };
                this.zoom_preview(if dy > 0.0 { f } else { 1.0 / f }, cx);
            } else if let Some(lb) = &mut this.preview {
                lb.tx += 3.0 * dx;
                lb.ty += 3.0 * dy;
                lb.clamp();
                cx.notify();
            }
        }))
        .child(picture)
        .child(close)
        .child(pill_wrap);

    // Anchored to the window itself, so the viewer covers the whole app even when the sheet is
    // embedded as a plugin beside a host's sidebar and bars.
    Some(
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Window)
                .position(point(px(0.0), px(0.0)))
                .child(crate::ui::observed(layer)),
        )
        .with_priority(gpui_kit::base::POPUP_PRIORITY)
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::Lightbox;
    use gpui_kit::{point, px};

    /// A 1x1 transparent PNG.
    const PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4, 0,
        0, 0, 181, 28, 12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15, 0, 1, 5, 1,
        1, 39, 24, 227, 102, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];

    fn fitted(w: f32, h: f32, vw: f32, vh: f32) -> Lightbox {
        let mut lb = Lightbox::new("k".into(), None);
        lb.size = (w, h);
        lb.vp = (vw, vh);
        lb.fit();
        lb.fit = lb.scale;
        lb
    }

    #[test]
    fn the_viewer_fits_whole_pictures_and_caps_small_ones() {
        // A large picture fits inside 95% of the width and 90% of the height.
        let big = fitted(2000.0, 1000.0, 1000.0, 800.0);
        assert!((big.scale - 0.475).abs() < 1e-4, "{}", big.scale);
        // A small one is enlarged, only up to the cap.
        let small = fitted(100.0, 50.0, 1000.0, 800.0);
        assert!((small.scale - 2.55).abs() < 1e-4, "{}", small.scale);
        let medium = fitted(600.0, 400.0, 1000.0, 800.0);
        assert!((medium.scale - 0.95 * 1000.0 / 600.0).abs() < 1e-4, "{}", medium.scale);
        // A tall strip opens at a column's width from its top.
        let strip = fitted(420.0, 4000.0, 1000.0, 800.0);
        assert!((strip.scale - 520.0 / 420.0).abs() < 1e-4);
        let ty = strip.ty;
        let top = 400.0 + ty - 4000.0 * strip.scale / 2.0;
        assert!(top.abs() < 1e-3, "top edge at {top}");
        // The tiny test picture opens at its own 1x1 pixels, enlarged by the cap.
        let one = Lightbox::new("k".into(), Some(PNG));
        assert_eq!(one.size, (1.0, 1.0));
    }

    #[test]
    fn turning_turns_the_kept_pixels_into_a_texture() {
        let base = super::decode_base(PNG).expect("the test picture decodes");
        let im = super::turn_pixels(&base, 1);
        assert_eq!(im.frame_count(), 1);
        assert_eq!(im.size(0).width.0, 1);
        assert!(super::decode_base(b"not an image").is_none());
    }

    #[test]
    fn zooming_about_the_pointer_keeps_what_is_under_it() {
        let mut lb = fitted(2000.0, 1000.0, 1000.0, 800.0);
        let at = point(px(550.0), px(420.0));
        let (px_, py_) = (50.0f32, 20.0f32);
        // Where on the picture the pointer is, in picture pixels from its centre.
        let u_before = ((px_ - lb.tx) / lb.scale, (py_ - lb.ty) / lb.scale);
        lb.zoom_at(2.0, at);
        let u_after = ((px_ - lb.tx) / lb.scale, (py_ - lb.ty) / lb.scale);
        assert!((u_before.0 - u_after.0).abs() < 1e-3);
        assert!((u_before.1 - u_after.1).abs() < 1e-3);
    }

    #[test]
    fn panning_stops_at_the_edges_and_centers_what_fits() {
        let mut lb = fitted(2000.0, 1000.0, 1000.0, 800.0);
        lb.zoom(4.0);
        let (w, h) = lb.turned_size();
        let (sw, sh) = (w * lb.scale, h * lb.scale);
        lb.tx = 10_000.0;
        lb.ty = -10_000.0;
        lb.clamp();
        assert!((lb.tx - (sw - 1000.0) / 2.0).abs() < 1e-3);
        assert!((lb.ty + (sh - 800.0) / 2.0).abs() < 1e-3);
        let mut small = fitted(100.0, 50.0, 1000.0, 800.0);
        small.tx = 50.0;
        small.ty = 50.0;
        small.clamp();
        assert_eq!((small.tx, small.ty), (0.0, 0.0));
    }

    #[test]
    fn toggling_switches_between_fit_and_actual_size() {
        let mut lb = fitted(100.0, 50.0, 1000.0, 800.0);
        assert!((lb.scale - 2.55).abs() < 1e-4);
        lb.toggle();
        assert_eq!(lb.scale, 1.0);
        assert!(lb.orig);
        lb.toggle();
        assert!((lb.scale - 2.55).abs() < 1e-4);
        // A quarter turn swaps the picture's sides and pans back to the centre.
        lb.tx = 12.0;
        lb.rot = 1;
        assert_eq!(lb.turned_size(), (50.0, 100.0));
        lb.clamp();
        assert_eq!(lb.tx, 0.0);
    }
}
