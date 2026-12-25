//! Wispr-Flow-style floating HUD state machine and vector renderer.
//!
//! Renders all non-text vector chrome (layered drop shadows, pill/card bodies,
//! borders, animated waveform bars, conic spinner, circular action buttons,
//! countdown rings, logo wave badge, and vector icons) into premultiplied BGRA8
//! pixels suitable for Win32 `UpdateLayeredWindow`, alongside crisp [`TextDrawOp`]
//! descriptors for native Segoe UI text rendering.

use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::sync::OnceLock;
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, LineCap, LineJoin, Paint, Path, PathBuilder,
    Pixmap, PixmapMut, PixmapPaint, Stroke, Transform,
};

// ---------------------------------------------------------------------------
// Public API (matches windows/CONTRACTS.md)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudFailure {
    Error,
    NoSpeech,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeIcon {
    Mic,
    Check,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudButton {
    Cancel,
    Stop,
    Retry,
    Close,
    Copy,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn scaled(&self, s: f32) -> Self {
        Self {
            x: self.x * s,
            y: self.y * s,
            w: self.w * s,
            h: self.h * s,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TextDrawOp {
    pub text: String,
    pub rect: RectF,
    pub font_size_pt: f32,
    pub bold: bool,
    pub color_rgba: [u8; 4],
    pub align_center: bool,
}

#[derive(Debug, Clone, Default)]
pub struct HudFrame {
    pub width: u32,
    pub height: u32,
    /// Premultiplied BGRA8 pixel buffer (`width * height * 4` bytes).
    pub pixels_bgra: Vec<u8>,
    /// Native text drawing operations in physical pixel coordinates.
    pub text_ops: Vec<TextDrawOp>,
    /// Active button hit rectangles in physical pixel coordinates.
    pub buttons: Vec<(HudButton, RectF)>,
    /// True when the HUD should capture pointer events rather than pass clicks through.
    pub interactive: bool,
    /// True while the HUD is visible or animating out.
    pub visible: bool,
}

/// Buffers reused by [`HudModel::render_cached`], so a 60 fps loop allocates no pixel memory
/// while the surface size is stable. Keep one per window. Replace it with
/// `HudRenderCache::default()` once the HUD hides to give the memory back.
#[derive(Debug, Default)]
pub struct HudRenderCache {
    frame: HudFrame,
    body: BodyLayer,
}

/// Caches the shadow, fill, border and any static recording controls under the meter.
#[derive(Debug, Default)]
struct BodyLayer {
    drawn: Option<BodyKey>,
    pixels_rgba: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct BodyKey {
    surface: (u32, u32),
    ts: Transform,
    body: PillBody,
    controls: Option<PillControls>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct PillControls {
    radius: f32,
    alpha: f32,
    hovered: Option<HudButton>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct PillBody {
    w: f32,
    h: f32,
    r: f32,
    fill_rgb: [u8; 3],
    border_rgb: [u8; 3],
    shadow_blur: f32,
    shadow_y: f32,
    shadow_alpha: f32,
    opacity: f32,
}

// ---------------------------------------------------------------------------
// Visual constants (Wispr Flow / macOS Yap geometry & palette)
// ---------------------------------------------------------------------------

/// Padding around the pill/card surface reserved for soft drop shadow & entrance lift.
pub const SHADOW_PAD: f32 = 20.0;

const PILL_H: f32 = 30.0;
const PTT_W: f32 = 73.0;
const POPO_W: f32 = 102.5;
const LOADING_W: f32 = 84.0;
const ERROR_BARS_W: f32 = 91.0;
const BTN_SIZE: f32 = 18.0;
const SPINNER_SIZE: f32 = 14.0;
const SPINNER_SLOT_W: f32 = 22.0;

const BARS_COUNT: usize = 10;
const BAR_W: f32 = 2.0;
const BAR_GAP: f32 = 2.0;
const BARS_W: f32 = (BARS_COUNT as f32) * BAR_W + ((BARS_COUNT - 1) as f32) * BAR_GAP; // 38.0
const BAR_MIN_H: f32 = 2.0;
const BAR_MAX_H: f32 = 16.0;
const BAR_RADIUS: f32 = 0.75;
const BAR_DELAYS: [f32; BARS_COUNT] = [0.0, 0.1, 0.2, 0.3, 0.4, -0.5, -0.4, -0.3, -0.2, -0.1];

// Copy card geometry
const CARD_W: f32 = 380.0;
const CARD_PAD: f32 = 16.0;
const CARD_RADIUS: f32 = 24.0;
const CARD_LOGO_SIZE: f32 = 16.0;
const CARD_CLOSE_SIZE: f32 = 24.0;
const CARD_HEADER_H: f32 = 20.0;
const CARD_LINE_H: f32 = 20.0;
const CARD_MAX_LINES: usize = 3;
const CARD_COPY_H: f32 = 32.0;
const CARD_COPY_PAD_X: f32 = 12.0;
const CARD_COPY_ICON: f32 = 13.0;
const CARD_COPY_GAP: f32 = 6.0;
const CARD_HINT_TEXT: &str = "No text field focused \u{2014} copy instead";

// Notice mini-pill geometry
const NOTICE_H: f32 = 44.0;
const NOTICE_RADIUS: f32 = 20.0;
const NOTICE_PAD_X: f32 = 16.0;
const NOTICE_MAX_W: f32 = 440.0;
const NOTICE_ICON_SIZE: f32 = 14.0;
const NOTICE_GAP: f32 = 8.0;

// Timing constants
const ENTER_SECS: f32 = 0.20;
const LEAVE_SECS: f32 = 0.14;
const RETRY_SECS: f32 = 10.0;
const CANCELLED_SECS: f32 = 3.0;
const OFFER_SECS: f32 = 10.0;
const COPIED_SECS: f32 = 0.7;
const NOTICE_SECS: f32 = 2.8;
const MORPH_RATE: f32 = 18.0;
const METER_ATTACK: f32 = 32.0;
const METER_RELEASE: f32 = 9.0;

// Palette (sRGB)
const COL_SHADE_BLACK: [u8; 3] = [0x00, 0x00, 0x00];
const COL_VAST_950: [u8; 3] = [0x1A, 0x1A, 0x1A];
const COL_VAST_900: [u8; 3] = [0x30, 0x30, 0x2F];
const COL_VAST_700: [u8; 3] = [0x5B, 0x5B, 0x59];
const COL_VAST_600: [u8; 3] = [0x71, 0x71, 0x6E];
const COL_VAST_300: [u8; 3] = [0xB3, 0xB2, 0xAD];
const COL_SAND_50: [u8; 3] = [0xFC, 0xFC, 0xFB];
const COL_SAND_600: [u8; 3] = [0xEE, 0xEB, 0xE3];
const COL_SAND_950: [u8; 3] = [0x4D, 0x4A, 0x42];
const COL_DESTRUCTIVE_500: [u8; 3] = [0xEE, 0x6A, 0x6A];

// Typography sizes (pt)
const PILL_LABEL_PT: f32 = 12.0;
const CARD_HINT_PT: f32 = 12.0;
const CARD_BODY_PT: f32 = 14.0;
const CARD_COPY_PT: f32 = 14.0;
const NOTICE_PT: f32 = 14.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Recording,
    Busy,
    Failed,
    Offer,
    Notice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Hidden,
    Entering,
    Shown,
    Leaving,
}

// ---------------------------------------------------------------------------
// HudModel
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct HudModel {
    mode: Mode,
    hands_free: bool,
    phase: Phase,
    failure: HudFailure,
    notice_icon: NoticeIcon,

    elapsed_total: f32,
    phase_elapsed: f32,

    target_level: f32,
    level: f32,
    frozen_bar_heights: Option<[f32; BARS_COUNT]>,

    popo_mix: f32,
    busy_mix: f32,
    failed_mix: f32,
    labelled_mix: f32,
    grow_mix: f32,

    countdown: f32,
    limit: f32,
    copied_at: Option<f32>,
    hovered: bool,
    hovered_button: Option<HudButton>,

    card_lines: Vec<String>,
    card_height: f32,
    notice_text: String,
    notice_width: f32,
}

impl Default for HudModel {
    fn default() -> Self {
        Self::new()
    }
}

impl HudModel {
    pub fn new() -> Self {
        Self {
            mode: Mode::Recording,
            hands_free: false,
            phase: Phase::Hidden,
            failure: HudFailure::Error,
            notice_icon: NoticeIcon::Mic,
            elapsed_total: 0.0,
            phase_elapsed: 0.0,
            target_level: 0.0,
            level: 0.0,
            frozen_bar_heights: None,
            popo_mix: 0.0,
            busy_mix: 0.0,
            failed_mix: 0.0,
            labelled_mix: 0.0,
            grow_mix: 0.0,
            countdown: RETRY_SECS,
            limit: RETRY_SECS,
            copied_at: None,
            hovered: false,
            hovered_button: None,
            card_lines: Vec::new(),
            card_height: 136.0,
            notice_text: String::new(),
            notice_width: 180.0,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.phase != Phase::Hidden
    }

    pub fn is_interactive(&self) -> bool {
        self.phase != Phase::Hidden
            && self.phase != Phase::Leaving
            && (self.mode == Mode::Failed
                || self.mode == Mode::Offer
                || (self.mode == Mode::Recording && self.hands_free))
    }

    /// True when every further frame would look the same until the next state change, so the
    /// caller can skip rendering and presenting.
    ///
    /// Keep calling [`tick`](Self::tick): the notice countdown and the copied-card dismissal
    /// still run on it. Render once after any `set_*`, `show_*` or `mark_copied` call, since
    /// those change the picture without unsettling it. An offer card that isn't hovered is never
    /// static because its countdown ring moves every frame.
    pub fn is_settled_static(&self) -> bool {
        let still = match self.mode {
            Mode::Notice => true,
            Mode::Offer => self.hovered,
            Mode::Recording | Mode::Busy | Mode::Failed => false,
        };
        self.phase == Phase::Shown
            && still
            && self
                .mix_targets()
                .iter()
                .zip([
                    self.popo_mix,
                    self.busy_mix,
                    self.failed_mix,
                    self.labelled_mix,
                    self.grow_mix,
                ])
                .all(|(target, mix)| (target - mix).abs() <= 0.001)
    }

    /// Resting values for the popo, busy, failed, labelled and grow mixes in the current mode.
    fn mix_targets(&self) -> [f32; 5] {
        [
            self.mode == Mode::Recording && self.hands_free,
            self.mode == Mode::Busy,
            self.mode == Mode::Failed,
            self.showing_label(),
            self.mode == Mode::Offer,
        ]
        .map(|on| if on { 1.0 } else { 0.0 })
    }

    fn snap_mixes(&mut self) {
        [
            self.popo_mix,
            self.busy_mix,
            self.failed_mix,
            self.labelled_mix,
            self.grow_mix,
        ] = self.mix_targets();
    }

    pub fn is_copied(&self) -> bool {
        self.copied_at.is_some()
    }

    pub fn show_recording(&mut self, hands_free: bool) {
        self.hands_free = hands_free;
        self.frozen_bar_heights = None;
        self.set_mode(Mode::Recording);
    }

    pub fn set_busy(&mut self) {
        self.set_mode(Mode::Busy);
    }

    pub fn set_failed(&mut self, failure: HudFailure) {
        self.failure = failure;
        self.set_mode(Mode::Failed);
    }

    pub fn set_offer(&mut self, text: impl Into<String>) {
        let text = text.into();
        let max_w = CARD_W - 2.0 * CARD_PAD;
        self.card_lines = wrap_text(&text, CARD_BODY_PT, false, max_w, CARD_MAX_LINES);
        let line_count = self.card_lines.len().max(1) as f32;
        self.card_height =
            CARD_PAD + CARD_HEADER_H + 10.0 + CARD_LINE_H * line_count + 14.0 + CARD_COPY_H + CARD_PAD;
        self.set_mode(Mode::Offer);
    }

    pub fn set_notice(&mut self, text: impl Into<String>, icon: NoticeIcon) {
        let text = text.into();
        self.notice_icon = icon;
        let max_text_w = NOTICE_MAX_W - 2.0 * NOTICE_PAD_X - NOTICE_ICON_SIZE - NOTICE_GAP;
        self.notice_text = truncate_single_line(&text, NOTICE_PT, false, max_text_w);
        let text_w = estimate_text_width(&self.notice_text, NOTICE_PT, false);
        self.notice_width = (2.0 * NOTICE_PAD_X + NOTICE_ICON_SIZE + NOTICE_GAP + text_w)
            .ceil()
            .min(NOTICE_MAX_W);
        self.set_mode(Mode::Notice);
    }

    pub fn begin_hide(&mut self) {
        if self.phase == Phase::Hidden || self.phase == Phase::Leaving {
            return;
        }
        self.phase = Phase::Leaving;
        self.phase_elapsed = 0.0;
        self.hovered = false;
        self.hovered_button = None;
    }

    pub fn set_level(&mut self, level: f32) {
        self.target_level = level.clamp(0.0, 1.0);
    }

    pub fn set_hovered(&mut self, hovered: bool, button: Option<HudButton>) {
        if self.phase == Phase::Leaving || self.phase == Phase::Hidden {
            self.hovered = false;
            self.hovered_button = None;
            return;
        }
        self.hovered = hovered;
        self.hovered_button = button;
    }

    pub fn mark_copied(&mut self) {
        if self.mode == Mode::Offer && self.copied_at.is_none() {
            self.copied_at = Some(self.elapsed_total);
        }
    }

    /// Advances animations, meter smoothing, width morphing, and auto-dismiss countdowns.
    /// Returns `true` while the HUD remains visible/animating, or `false` once completely hidden.
    pub fn tick(&mut self, dt_secs: f32) -> bool {
        if self.phase == Phase::Hidden {
            return false;
        }
        let dt = dt_secs.clamp(0.001, 0.1);
        self.elapsed_total += dt;
        self.phase_elapsed += dt;

        if self.phase == Phase::Entering && self.phase_elapsed >= ENTER_SECS {
            self.phase = Phase::Shown;
        }

        if matches!(self.mode, Mode::Failed | Mode::Offer | Mode::Notice)
            && self.phase != Phase::Leaving
            && !self.hovered
        {
            self.countdown -= dt;
            if self.countdown <= 0.0 {
                self.begin_hide();
            }
        }

        if self.mode == Mode::Offer && self.phase != Phase::Leaving {
            if let Some(copied_at) = self.copied_at {
                if self.elapsed_total - copied_at >= COPIED_SECS {
                    self.begin_hide();
                }
            }
        }

        let eff_target = if self.mode == Mode::Recording {
            self.target_level
        } else {
            0.0
        };
        let rate = if eff_target > self.level {
            METER_ATTACK
        } else {
            METER_RELEASE
        };
        self.level += (eff_target - self.level) * (rate * dt).min(1.0);

        let morph = (MORPH_RATE * dt).min(1.0);
        let [popo, busy, failed, labelled, grow] = self.mix_targets();
        self.popo_mix += (popo - self.popo_mix) * morph;
        self.busy_mix += (busy - self.busy_mix) * morph;
        self.failed_mix += (failed - self.failed_mix) * morph;
        self.labelled_mix += (labelled - self.labelled_mix) * morph;
        self.grow_mix += (grow - self.grow_mix) * morph;

        if self.phase == Phase::Leaving && self.phase_elapsed >= LEAVE_SECS {
            self.phase = Phase::Hidden;
            return false;
        }

        true
    }

    /// Snaps all animations and transitions to a fully settled state for deterministic snapshots.
    pub fn settle_for_snapshot(&mut self) {
        self.phase = Phase::Shown;
        self.phase_elapsed = ENTER_SECS;
        if self.elapsed_total < 0.01 {
            self.elapsed_total = 0.35;
        }
        self.level = self.target_level;
        self.snap_mixes();
        if self.mode == Mode::Busy && self.frozen_bar_heights.is_none() {
            let mut frozen = [BAR_MIN_H; BARS_COUNT];
            for (i, slot) in frozen.iter_mut().enumerate() {
                *slot = current_bar_height(i, 0.35, 0.45);
            }
            self.frozen_bar_heights = Some(frozen);
        }
    }

    /// Returns `(width, height)` in logical pixels for the layered window surface.
    pub fn desired_logical_size(&self) -> (f32, f32) {
        match self.mode {
            Mode::Offer => (
                (CARD_W + 2.0 * SHADOW_PAD).ceil(),
                (self.card_height + 2.0 * SHADOW_PAD).ceil(),
            ),
            Mode::Notice => (
                (self.notice_width + 2.0 * SHADOW_PAD).ceil(),
                (NOTICE_H + 2.0 * SHADOW_PAD).ceil(),
            ),
            Mode::Recording | Mode::Busy | Mode::Failed => {
                let label_w = estimate_text_width("No speech detected", PILL_LABEL_PT, false)
                    .max(estimate_text_width("Cancelled", PILL_LABEL_PT, false));
                let failed_label_pill_w = 14.0 + label_w + 8.0 + BTN_SIZE + 6.0;
                let max_w = POPO_W
                    .max(LOADING_W)
                    .max(ERROR_BARS_W)
                    .max(failed_label_pill_w);
                (
                    (max_w + 2.0 * SHADOW_PAD).ceil(),
                    (PILL_H + 2.0 * SHADOW_PAD).ceil(),
                )
            }
        }
    }

    /// Returns true if `(logical_x, logical_y)` falls inside the visible pill or card body.
    pub fn contains_point(&self, logical_x: f32, logical_y: f32) -> bool {
        if !self.is_interactive() {
            return false;
        }
        let (sw, sh) = self.desired_logical_size();
        match self.mode {
            Mode::Recording if self.hands_free => {
                let left = (sw - POPO_W) * 0.5;
                let top = sh - SHADOW_PAD - PILL_H;
                RectF::new(left, top, POPO_W, PILL_H).contains(logical_x, logical_y)
            }
            Mode::Failed => {
                let (left, pw, _) = self.failed_layout(sw, sh);
                let top = sh - SHADOW_PAD - PILL_H;
                RectF::new(left, top, pw, PILL_H).contains(logical_x, logical_y)
            }
            Mode::Offer => {
                let (ox, oy) = self.card_origin(sw, sh);
                RectF::new(ox, oy, CARD_W, self.card_height).contains(logical_x, logical_y)
            }
            _ => false,
        }
    }

    /// Hit-tests interactive HUD buttons in logical surface coordinates (`0..desired_logical_size()`).
    pub fn hit_test(&self, logical_x: f32, logical_y: f32) -> Option<HudButton> {
        if !self.is_interactive() {
            return None;
        }
        let (sw, sh) = self.desired_logical_size();
        match self.mode {
            Mode::Recording if self.hands_free => {
                let left = (sw - POPO_W) * 0.5;
                let top = sh - SHADOW_PAD - PILL_H;
                let cy = top + PILL_H * 0.5;
                let inset = 6.0 + BTN_SIZE * 0.5;
                let hit_r = BTN_SIZE * 0.5 + 2.0;
                if hypot(logical_x - (left + inset), logical_y - cy) <= hit_r {
                    Some(HudButton::Cancel)
                } else if hypot(logical_x - (left + POPO_W - inset), logical_y - cy) <= hit_r {
                    Some(HudButton::Stop)
                } else {
                    None
                }
            }
            Mode::Failed => {
                let (_, _, (cx, cy)) = self.failed_layout(sw, sh);
                let hit_r = BTN_SIZE * 0.5 + 3.0;
                if hypot(logical_x - cx, logical_y - cy) <= hit_r {
                    Some(self.failed_action_button())
                } else {
                    None
                }
            }
            Mode::Offer => {
                let (ox, oy) = self.card_origin(sw, sh);
                let lx = logical_x - ox;
                let ly = logical_y - oy;
                let close_cx = CARD_W - 12.0 - CARD_CLOSE_SIZE * 0.5;
                let close_cy = 12.0 + CARD_CLOSE_SIZE * 0.5;
                if hypot(lx - close_cx, ly - close_cy) <= CARD_CLOSE_SIZE * 0.5 + 2.0 {
                    Some(HudButton::Close)
                } else if self.copy_button_rect_local().contains(lx, ly) {
                    Some(HudButton::Copy)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Renders the current HUD frame at `dpi_scale` into premultiplied BGRA8 pixels.
    pub fn render(&self, dpi_scale: f32) -> HudFrame {
        let mut frame = HudFrame::default();
        self.render_frame(dpi_scale, &mut frame, None);
        frame
    }

    /// Same output as [`render`](Self::render), reusing the buffers in `cache`.
    ///
    /// The frame is mutable so callers can draw text straight onto its pixels. The next call
    /// overwrites them.
    pub fn render_cached<'a>(
        &self,
        dpi_scale: f32,
        cache: &'a mut HudRenderCache,
    ) -> &'a mut HudFrame {
        self.render_frame(dpi_scale, &mut cache.frame, Some(&mut cache.body));
        &mut cache.frame
    }

    fn render_frame(
        &self,
        dpi_scale: f32,
        frame: &mut HudFrame,
        mut body_layer: Option<&mut BodyLayer>,
    ) {
        let scale_dpi = dpi_scale.clamp(0.5, 4.0);
        let (logical_w, logical_h) = self.desired_logical_size();
        let width = (logical_w * scale_dpi).ceil().max(1.0) as u32;
        let height = (logical_h * scale_dpi).ceil().max(1.0) as u32;

        frame.width = width;
        frame.height = height;
        frame.visible = self.is_visible();
        frame.interactive = self.is_interactive();
        frame.text_ops.clear();
        frame.buttons.clear();
        frame
            .pixels_bgra
            .resize((width as usize) * (height as usize) * 4, 0);

        let (anim_scale, drop, opacity) = self.phase_animation();
        let mut body_drawn = false;
        let mut controls_drawn = false;
        let controls = self.pill_controls(opacity);
        if frame.visible && opacity > 0.002 {
            if let Some((ts, body)) = self.body(logical_w, logical_h, scale_dpi) {
                let key = BodyKey {
                    surface: (width, height),
                    ts,
                    body,
                    controls: controls
                        .filter(|_| self.mode != Mode::Notice && self.grow_mix < 0.001),
                };
                controls_drawn = key.controls.is_some();
                match body_layer.as_deref_mut() {
                    Some(layer) if layer.drawn == Some(key) => {
                        frame.pixels_bgra.copy_from_slice(&layer.pixels_rgba);
                    }
                    layer => {
                        frame.pixels_bgra.fill(0);
                        let mut canvas =
                            PixmapMut::from_bytes(&mut frame.pixels_bgra, width, height)
                                .expect("valid hud pixmap dimensions");
                        draw_pill_body(&mut canvas, ts, &body);
                        if let Some(controls) = key.controls {
                            draw_pill_controls(&mut canvas, ts, body.w, controls);
                        }
                        if let Some(layer) = layer {
                            layer.pixels_rgba.clear();
                            layer.pixels_rgba.extend_from_slice(&frame.pixels_bgra);
                            layer.drawn = Some(key);
                        }
                    }
                }
                body_drawn = true;
            }
        }
        if !body_drawn {
            frame.pixels_bgra.fill(0);
        }
        if !frame.visible {
            return;
        }

        if opacity > 0.002 {
            let pixmap = &mut PixmapMut::from_bytes(&mut frame.pixels_bgra, width, height)
                .expect("valid hud pixmap dimensions");
            let text_ops = &mut frame.text_ops;
            let left_fraction = (self.countdown / self.limit.max(0.01)).clamp(0.0, 1.0);
            if self.mode == Mode::Notice {
                self.draw_notice(
                    pixmap, text_ops, logical_w, logical_h, scale_dpi, anim_scale, drop, opacity,
                );
            } else {
                if self.grow_mix > 0.001 {
                    self.draw_card(
                        pixmap,
                        text_ops,
                        logical_w,
                        logical_h,
                        scale_dpi,
                        anim_scale,
                        drop,
                        opacity,
                        left_fraction,
                    );
                }
                self.draw_pill(
                    pixmap,
                    text_ops,
                    logical_w,
                    logical_h,
                    scale_dpi,
                    anim_scale,
                    drop,
                    opacity,
                    left_fraction,
                    controls.filter(|_| !controls_drawn),
                );
            }
        }

        // Convert tiny-skia's premultiplied RGBA8 into Win32's premultiplied BGRA8.
        for px in frame.pixels_bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
        }

        self.push_logical_buttons(logical_w, logical_h, &mut frame.buttons);
        for (_, rect) in &mut frame.buttons {
            *rect = rect.scaled(scale_dpi);
        }
    }

    /// The notice, card or pill body for this frame, which always sits below everything else.
    fn body(&self, logical_w: f32, logical_h: f32, dpi_scale: f32) -> Option<(Transform, PillBody)> {
        let (anim_scale, drop, opacity) = self.phase_animation();
        let body = if self.mode == Mode::Notice {
            PillBody {
                w: self.notice_width,
                h: NOTICE_H,
                r: NOTICE_RADIUS,
                fill_rgb: COL_SHADE_BLACK,
                border_rgb: COL_VAST_900,
                shadow_blur: 14.0,
                shadow_y: 3.0,
                shadow_alpha: 0.44,
                opacity,
            }
        } else if self.grow_mix > 0.001 {
            let (w, h, r) = self.card_shape();
            PillBody {
                w,
                h,
                r,
                fill_rgb: COL_VAST_950,
                border_rgb: COL_VAST_900,
                shadow_blur: 15.0,
                shadow_y: 3.5,
                shadow_alpha: 0.48,
                opacity,
            }
        } else if self.grow_mix < 0.001 {
            PillBody {
                w: self.current_pill_width(),
                h: PILL_H,
                r: PILL_H * 0.5,
                fill_rgb: COL_SHADE_BLACK,
                border_rgb: if self.failure == HudFailure::Error && self.failed_mix > 0.2 {
                    COL_DESTRUCTIVE_500
                } else {
                    COL_VAST_900
                },
                shadow_blur: 12.0,
                shadow_y: 2.0,
                shadow_alpha: 0.42,
                opacity: opacity * self.pill_fade(),
            }
        } else {
            return None;
        };
        let center_y = logical_h - SHADOW_PAD - body.h * 0.5 + drop;
        let ts = surface_transform(
            logical_w * 0.5,
            center_y,
            body.w,
            body.h,
            anim_scale,
            dpi_scale,
        );
        Some((ts, body))
    }

    /// How much of the pill's content shows while it grows into the card.
    fn pill_fade(&self) -> f32 {
        (1.0 - 4.0 * self.grow_mix).clamp(0.0, 1.0)
    }

    /// `(width, height, corner radius)` of the pill as it grows into the card.
    fn card_shape(&self) -> (f32, f32, f32) {
        let g = self.grow_mix * self.grow_mix * (3.0 - 2.0 * self.grow_mix);
        let lerp = |a: f32, b: f32| a + (b - a) * g;
        (
            lerp(self.current_pill_width(), CARD_W),
            lerp(PILL_H, self.card_height),
            lerp(PILL_H * 0.5, CARD_RADIUS),
        )
    }

    // -----------------------------------------------------------------------
    // Internal state transitions & layout helpers
    // -----------------------------------------------------------------------

    fn set_mode(&mut self, new_mode: Mode) {
        let was_hidden = self.phase == Phase::Hidden;
        let was_offer = self.mode == Mode::Offer;
        let was_notice = self.mode == Mode::Notice;
        let was_recording = self.mode == Mode::Recording;

        if was_recording && new_mode == Mode::Busy {
            let mut frozen = [BAR_MIN_H; BARS_COUNT];
            for (i, slot) in frozen.iter_mut().enumerate() {
                *slot = current_bar_height(i, self.elapsed_total, self.level);
            }
            self.frozen_bar_heights = Some(frozen);
        } else if new_mode != Mode::Busy {
            self.frozen_bar_heights = None;
        }

        self.mode = new_mode;
        self.copied_at = None;

        match new_mode {
            Mode::Failed => {
                self.limit = if self.failure == HudFailure::Error {
                    RETRY_SECS
                } else {
                    CANCELLED_SECS
                };
            }
            Mode::Offer => self.limit = OFFER_SECS,
            Mode::Notice => self.limit = NOTICE_SECS,
            Mode::Recording | Mode::Busy => {}
        }
        self.countdown = self.limit;

        if was_hidden || (was_offer && new_mode != Mode::Offer) || (was_notice != (new_mode == Mode::Notice)) {
            self.phase = Phase::Entering;
            self.phase_elapsed = 0.0;
            self.elapsed_total = 0.0;
            self.hovered = false;
            self.hovered_button = None;
            self.level = 0.0;
            self.target_level = 0.0;
            self.snap_mixes();
        } else if self.phase == Phase::Leaving {
            self.phase = Phase::Entering;
            self.phase_elapsed = 0.0;
        }
    }

    fn showing_label(&self) -> bool {
        self.mode == Mode::Failed && self.failure_label_text().is_some()
    }

    fn failure_label_text(&self) -> Option<&'static str> {
        match self.failure {
            HudFailure::Error => None,
            HudFailure::NoSpeech => Some("No speech detected"),
            HudFailure::Cancelled => Some("Cancelled"),
        }
    }

    fn failed_action_button(&self) -> HudButton {
        match self.failure {
            HudFailure::Error | HudFailure::NoSpeech => HudButton::Retry,
            HudFailure::Cancelled => HudButton::Close,
        }
    }

    fn phase_animation(&self) -> (f32, f32, f32) {
        match self.phase {
            Phase::Entering => {
                let p = (self.phase_elapsed / ENTER_SECS).clamp(0.0, 1.0);
                let e = wispr_ease_out(p);
                let scale = 0.88 + 0.12 * e;
                let drop = 6.0 * (1.0 - e);
                let opacity = (p * 2.5).min(1.0);
                (scale, drop, opacity)
            }
            Phase::Shown => (1.0, 0.0, 1.0),
            Phase::Leaving => {
                let p = (self.phase_elapsed / LEAVE_SECS).clamp(0.0, 1.0);
                let scale = 1.0 - 0.08 * p;
                let drop = 4.0 * p;
                let opacity = 1.0 - p;
                (scale, drop, opacity)
            }
            Phase::Hidden => (1.0, 0.0, 0.0),
        }
    }

    fn current_pill_width(&self) -> f32 {
        let base_rec = PTT_W + (POPO_W - PTT_W) * self.popo_mix;
        let busy_w = LOADING_W;
        let fail_w = if let Some(txt) = self.failure_label_text() {
            14.0 + estimate_text_width(txt, PILL_LABEL_PT, false) + 8.0 + BTN_SIZE + 6.0
        } else {
            ERROR_BARS_W
        };
        let mut w = base_rec;
        w += (busy_w - w) * self.busy_mix;
        w += (fail_w - w) * self.failed_mix;
        w
    }

    fn failed_layout(&self, sw: f32, sh: f32) -> (f32, f32, (f32, f32)) {
        let pw = if let Some(txt) = self.failure_label_text() {
            14.0 + estimate_text_width(txt, PILL_LABEL_PT, false) + 8.0 + BTN_SIZE + 6.0
        } else {
            ERROR_BARS_W
        };
        let left = (sw - pw) * 0.5;
        let cx = left + pw - 6.0 - BTN_SIZE * 0.5;
        let cy = sh - SHADOW_PAD - PILL_H * 0.5;
        (left, pw, (cx, cy))
    }

    fn card_origin(&self, sw: f32, sh: f32) -> (f32, f32) {
        ((sw - CARD_W) * 0.5, sh - SHADOW_PAD - self.card_height)
    }

    fn copy_button_rect_local(&self) -> RectF {
        let text_w = estimate_text_width("Copy", CARD_COPY_PT, true)
            .max(estimate_text_width("Copied", CARD_COPY_PT, true));
        let w = CARD_COPY_ICON + CARD_COPY_GAP + text_w + 2.0 * CARD_COPY_PAD_X;
        RectF::new(
            CARD_W - CARD_PAD - w,
            self.card_height - CARD_PAD - CARD_COPY_H,
            w,
            CARD_COPY_H,
        )
    }

    fn push_logical_buttons(&self, sw: f32, sh: f32, out: &mut Vec<(HudButton, RectF)>) {
        if !self.is_interactive() {
            return;
        }
        match self.mode {
            Mode::Recording if self.hands_free => {
                let left = (sw - POPO_W) * 0.5;
                let top = sh - SHADOW_PAD - PILL_H;
                let cy = top + PILL_H * 0.5;
                let inset = 6.0 + BTN_SIZE * 0.5;
                let r = BTN_SIZE * 0.5 + 2.0;
                out.extend([
                    (
                        HudButton::Cancel,
                        RectF::new(left + inset - r, cy - r, r * 2.0, r * 2.0),
                    ),
                    (
                        HudButton::Stop,
                        RectF::new(left + POPO_W - inset - r, cy - r, r * 2.0, r * 2.0),
                    ),
                ]);
            }
            Mode::Failed => {
                let (_, _, (cx, cy)) = self.failed_layout(sw, sh);
                let r = BTN_SIZE * 0.5 + 3.0;
                out.push((
                    self.failed_action_button(),
                    RectF::new(cx - r, cy - r, r * 2.0, r * 2.0),
                ));
            }
            Mode::Offer => {
                let (ox, oy) = self.card_origin(sw, sh);
                let close_cx = ox + CARD_W - 12.0 - CARD_CLOSE_SIZE * 0.5;
                let close_cy = oy + 12.0 + CARD_CLOSE_SIZE * 0.5;
                let close_r = CARD_CLOSE_SIZE * 0.5 + 2.0;
                let copy_local = self.copy_button_rect_local();
                out.extend([
                    (
                        HudButton::Close,
                        RectF::new(
                            close_cx - close_r,
                            close_cy - close_r,
                            close_r * 2.0,
                            close_r * 2.0,
                        ),
                    ),
                    (
                        HudButton::Copy,
                        RectF::new(
                            ox + copy_local.x,
                            oy + copy_local.y,
                            copy_local.w,
                            copy_local.h,
                        ),
                    ),
                ]);
            }
            _ => {}
        }
    }

    // -----------------------------------------------------------------------
    // Vector Drawing (tiny-skia)
    // -----------------------------------------------------------------------

    fn pill_controls(&self, opacity: f32) -> Option<PillControls> {
        let mix =
            self.popo_mix * (1.0 - self.busy_mix) * (1.0 - self.failed_mix) * self.pill_fade();
        let alpha = mix * opacity;
        (alpha > 0.01).then_some(PillControls {
            radius: (BTN_SIZE * 0.5) * mix,
            alpha,
            hovered: self.hovered_button,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pill(
        &self,
        pixmap: &mut PixmapMut,
        text_ops: &mut Vec<TextDrawOp>,
        logical_w: f32,
        logical_h: f32,
        dpi_scale: f32,
        anim_scale: f32,
        drop: f32,
        opacity: f32,
        left_fraction: f32,
        controls: Option<PillControls>,
    ) {
        let fade = self.pill_fade();
        if fade <= 0.01 {
            return;
        }

        let pw = self.current_pill_width();
        let cy = PILL_H * 0.5;
        let center_x = logical_w * 0.5;
        let center_y = logical_h - SHADOW_PAD - cy + drop;

        let ts = surface_transform(center_x, center_y, pw, PILL_H, anim_scale, dpi_scale);

        if let Some(controls) = controls {
            draw_pill_controls(pixmap, ts, pw, controls);
        }

        // 10 waveform bars (2px wide, 2px gap)
        let bars_alpha = (1.0 - self.labelled_mix) * fade * opacity;
        if bars_alpha > 0.01 {
            let right_slot_offset = (SPINNER_SLOT_W * 0.5) * self.busy_mix.max(self.failed_mix);
            let bars_start_x = (pw - BARS_W) * 0.5 - right_slot_offset;

            let is_mic_active = self.level > 0.06;
            let base_white_alpha = if is_mic_active { 1.0 } else { 0.42 };
            let dimmed_alpha = base_white_alpha + (0.40 - base_white_alpha) * self.busy_mix;

            let r_f = (COL_SAND_50[0] as f32 / 255.0)
                + ((COL_DESTRUCTIVE_500[0] as f32 / 255.0) - (COL_SAND_50[0] as f32 / 255.0))
                    * self.failed_mix;
            let g_f = (COL_SAND_50[1] as f32 / 255.0)
                + ((COL_DESTRUCTIVE_500[1] as f32 / 255.0) - (COL_SAND_50[1] as f32 / 255.0))
                    * self.failed_mix;
            let b_f = (COL_SAND_50[2] as f32 / 255.0)
                + ((COL_DESTRUCTIVE_500[2] as f32 / 255.0) - (COL_SAND_50[2] as f32 / 255.0))
                    * self.failed_mix;
            let a_f = ((dimmed_alpha + (0.90 - dimmed_alpha) * self.failed_mix) * bars_alpha)
                .clamp(0.0, 1.0);
            let bar_color = Color::from_rgba(r_f, g_f, b_f, a_f).unwrap_or(Color::WHITE);

            for i in 0..BARS_COUNT {
                let h = if let (Some(frozen), true) = (self.frozen_bar_heights, self.busy_mix > 0.05) {
                    frozen[i]
                } else if self.failed_mix > 0.5 {
                    BAR_MIN_H + 2.0
                } else {
                    current_bar_height(i, self.elapsed_total, self.level)
                };
                let x = bars_start_x + (i as f32) * (BAR_W + BAR_GAP);
                fill_rounded_rect(
                    pixmap,
                    ts,
                    x,
                    cy - h * 0.5,
                    BAR_W,
                    h,
                    BAR_RADIUS,
                    bar_color,
                );
            }
        }

        // Labelled failure text ("No speech detected" / "Cancelled")
        if self.labelled_mix > 0.01 {
            if let Some(text) = self.failure_label_text() {
                let text_alpha = (0.92 * self.labelled_mix * fade * opacity).clamp(0.0, 1.0);
                let max_text_w = (pw - 14.0 - 8.0 - BTN_SIZE - 6.0).max(20.0);
                let local_rect = RectF::new(14.0, 0.0, max_text_w + 4.0, PILL_H);
                text_ops.push(TextDrawOp {
                    text: text.to_string(),
                    rect: map_rect(local_rect, ts),
                    font_size_pt: PILL_LABEL_PT * anim_scale,
                    bold: false,
                    color_rgba: rgba_u8(COL_SAND_50, text_alpha),
                    align_center: false,
                });
            }
        }

        // Conic sweep spinner on right when busy
        let spin_alpha = self.busy_mix * fade * opacity;
        if spin_alpha > 0.01 {
            let sx = pw - 14.0 - SPINNER_SIZE * 0.5 + 4.0;
            draw_conic_spinner(
                pixmap,
                ts,
                sx,
                cy,
                SPINNER_SIZE * 0.5 - 1.0,
                2.0,
                self.elapsed_total * TAU,
                spin_alpha,
            );
        }

        // Right circular Retry (↻) or Close (×) button with countdown ring when failed
        let fail_alpha = self.failed_mix * fade * opacity;
        if fail_alpha > 0.01 {
            let rx = pw - 6.0 - BTN_SIZE * 0.5;
            let btn_r = BTN_SIZE * 0.5;
            let action = self.failed_action_button();
            let hovered = self.hovered_button == Some(action);

            fill_circle(
                pixmap,
                ts,
                rx,
                cy,
                btn_r,
                rgba(COL_SAND_950, (if hovered { 1.0 } else { 0.85 }) * fail_alpha),
            );

            if left_fraction > 0.005 {
                stroke_arc(
                    pixmap,
                    ts,
                    rx,
                    cy,
                    btn_r - 0.75,
                    -FRAC_PI_2,
                    TAU * left_fraction,
                    1.5,
                    rgba(COL_SAND_50, 0.90 * fail_alpha),
                );
            }

            match action {
                HudButton::Retry => {
                    draw_retry_arrow(pixmap, ts, rx, cy, fail_alpha);
                }
                _ => {
                    stroke_x_icon(pixmap, ts, rx, cy, 3.2, 1.5, rgba(COL_SAND_50, fail_alpha));
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_notice(
        &self,
        pixmap: &mut PixmapMut,
        text_ops: &mut Vec<TextDrawOp>,
        logical_w: f32,
        logical_h: f32,
        dpi_scale: f32,
        anim_scale: f32,
        drop: f32,
        opacity: f32,
    ) {
        let w = self.notice_width;
        let h = NOTICE_H;
        let center_x = logical_w * 0.5;
        let center_y = logical_h - SHADOW_PAD - h * 0.5 + drop;
        let ts = surface_transform(center_x, center_y, w, h, anim_scale, dpi_scale);

        let icon_x = NOTICE_PAD_X;
        let icon_y = (h - NOTICE_ICON_SIZE) * 0.5;
        match self.notice_icon {
            NoticeIcon::Mic => {
                draw_mic_icon(pixmap, ts, icon_x, icon_y, NOTICE_ICON_SIZE, opacity);
            }
            NoticeIcon::Check => {
                draw_check_icon(pixmap, ts, icon_x, icon_y, NOTICE_ICON_SIZE, opacity);
            }
        }

        let text_x = NOTICE_PAD_X + NOTICE_ICON_SIZE + NOTICE_GAP;
        let text_w = (w - text_x - NOTICE_PAD_X + 4.0).max(20.0);
        text_ops.push(TextDrawOp {
            text: self.notice_text.clone(),
            rect: map_rect(RectF::new(text_x, 0.0, text_w, h), ts),
            font_size_pt: NOTICE_PT * anim_scale,
            bold: false,
            color_rgba: rgba_u8(COL_SAND_50, opacity),
            align_center: false,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_card(
        &self,
        pixmap: &mut PixmapMut,
        text_ops: &mut Vec<TextDrawOp>,
        logical_w: f32,
        logical_h: f32,
        dpi_scale: f32,
        anim_scale: f32,
        drop: f32,
        opacity: f32,
        left_fraction: f32,
    ) {
        let (w, h, _) = self.card_shape();
        let center_x = logical_w * 0.5;
        let center_y = logical_h - SHADOW_PAD - h * 0.5 + drop;
        let ts = surface_transform(center_x, center_y, w, h, anim_scale, dpi_scale);

        let content_alpha = ((self.grow_mix - 0.55) / 0.45).clamp(0.0, 1.0) * opacity;
        if content_alpha <= 0.01 {
            return;
        }

        // Header: 16px Yap wave badge + hint + 24px circular Close button with countdown ring
        let header_mid_y = CARD_PAD + CARD_HEADER_H * 0.5;
        draw_yap_wave_badge(
            pixmap,
            ts,
            CARD_PAD,
            header_mid_y - CARD_LOGO_SIZE * 0.5,
            CARD_LOGO_SIZE,
            content_alpha,
        );

        let hint_x = CARD_PAD + CARD_LOGO_SIZE + 8.0;
        let hint_max_w = (CARD_W - hint_x - 12.0 - CARD_CLOSE_SIZE - 8.0).max(40.0);
        text_ops.push(TextDrawOp {
            text: CARD_HINT_TEXT.to_string(),
            rect: map_rect(
                RectF::new(hint_x, CARD_PAD, hint_max_w, CARD_HEADER_H),
                ts,
            ),
            font_size_pt: CARD_HINT_PT * anim_scale,
            bold: false,
            color_rgba: rgba_u8(COL_SAND_50, 0.45 * content_alpha),
            align_center: false,
        });

        // 24px circular close button at top:12, right:12
        let close_cx = CARD_W - 12.0 - CARD_CLOSE_SIZE * 0.5;
        let close_cy = 12.0 + CARD_CLOSE_SIZE * 0.5;
        let close_fill_alpha = if self.hovered_button == Some(HudButton::Close) {
            0.25
        } else {
            0.15
        } * content_alpha;
        fill_circle(
            pixmap,
            ts,
            close_cx,
            close_cy,
            CARD_CLOSE_SIZE * 0.5,
            Color::from_rgba(1.0, 1.0, 1.0, close_fill_alpha).unwrap_or(Color::WHITE),
        );

        if left_fraction > 0.005 {
            stroke_arc(
                pixmap,
                ts,
                close_cx,
                close_cy,
                CARD_CLOSE_SIZE * 0.5 - 0.7,
                -FRAC_PI_2,
                TAU * left_fraction,
                1.4,
                rgba(COL_SAND_50, 0.70 * content_alpha),
            );
        }

        stroke_x_icon(
            pixmap,
            ts,
            close_cx,
            close_cy,
            3.6,
            1.5,
            rgba(COL_SAND_50, content_alpha),
        );

        // Wrapped body lines (up to 3 lines, 14pt regular #B3B2AD)
        let body_w = CARD_W - 2.0 * CARD_PAD;
        for (i, line) in self.card_lines.iter().enumerate() {
            let line_top = CARD_PAD + CARD_HEADER_H + 10.0 + CARD_LINE_H * (i as f32);
            text_ops.push(TextDrawOp {
                text: line.clone(),
                rect: map_rect(RectF::new(CARD_PAD, line_top, body_w, CARD_LINE_H), ts),
                font_size_pt: CARD_BODY_PT * anim_scale,
                bold: false,
                color_rgba: rgba_u8(COL_VAST_300, content_alpha),
                align_center: false,
            });
        }

        // Copy button: rounded rect (radius 8), #4D4A42 (hover #5B5B59), icon + "Copy"/"Copied"
        let copy_rect = self.copy_button_rect_local();
        let is_copied = self.copied_at.is_some();
        let btn_rgb = if self.hovered_button == Some(HudButton::Copy) && !is_copied {
            COL_VAST_700
        } else {
            COL_SAND_950
        };
        fill_rounded_rect(
            pixmap,
            ts,
            copy_rect.x,
            copy_rect.y,
            copy_rect.w,
            copy_rect.h,
            8.0,
            rgba(btn_rgb, content_alpha),
        );
        stroke_rounded_rect(
            pixmap,
            ts,
            copy_rect.x + 0.5,
            copy_rect.y + 0.5,
            copy_rect.w - 1.0,
            copy_rect.h - 1.0,
            7.5,
            1.0,
            rgba(COL_VAST_600, 0.35 * content_alpha),
        );

        let btn_title = if is_copied { "Copied" } else { "Copy" };
        let title_w = estimate_text_width(btn_title, CARD_COPY_PT, true);
        let total_w = CARD_COPY_ICON + CARD_COPY_GAP + title_w;
        let content_left = copy_rect.x + (copy_rect.w - total_w) * 0.5;
        let mid_y = copy_rect.y + copy_rect.h * 0.5;

        if is_copied {
            draw_check_icon(
                pixmap,
                ts,
                content_left,
                mid_y - CARD_COPY_ICON * 0.5,
                CARD_COPY_ICON,
                content_alpha,
            );
        } else {
            draw_copy_icon(
                pixmap,
                ts,
                content_left,
                mid_y - CARD_COPY_ICON * 0.5,
                CARD_COPY_ICON,
                content_alpha,
            );
        }

        let label_x = content_left + CARD_COPY_ICON + CARD_COPY_GAP;
        let label_w = (copy_rect.x + copy_rect.w - label_x - 2.0).max(title_w);
        text_ops.push(TextDrawOp {
            text: btn_title.to_string(),
            rect: map_rect(RectF::new(label_x, copy_rect.y, label_w, copy_rect.h), ts),
            font_size_pt: CARD_COPY_PT * anim_scale,
            bold: true,
            color_rgba: rgba_u8(COL_SAND_600, content_alpha),
            align_center: false,
        });
    }
}

// ---------------------------------------------------------------------------
// Wispr Flow waveform & easing math
// ---------------------------------------------------------------------------

fn current_bar_height(index: usize, time: f32, audio_level: f32) -> f32 {
    let d = (index as f32) - ((BARS_COUNT - 1) as f32) * 0.5;
    let bulge = (1.0 - (d * d) / 48.0).max(0.0);
    let p = (time - BAR_DELAYS[index]).rem_euclid(1.0);
    let wave_mult = wispr_wave_mult(p);
    let scale = 1.0 + audio_level * 5.0;
    (BAR_MIN_H * scale * bulge * wave_mult).clamp(BAR_MIN_H, BAR_MAX_H)
}

fn wispr_wave_mult(p: f32) -> f32 {
    const KEYS: [(f32, f32); 6] = [
        (0.0, 1.0),
        (0.2, 1.2),
        (0.4, 1.5),
        (0.8, 1.1),
        (0.9, 1.3),
        (1.0, 1.0),
    ];
    for i in 0..(KEYS.len() - 1) {
        let (t0, v0) = KEYS[i];
        let (t1, v1) = KEYS[i + 1];
        if p <= t1 {
            let u = ((p - t0) / (t1 - t0).max(0.0001)).clamp(0.0, 1.0);
            let smooth = u * u * (3.0 - 2.0 * u);
            return v0 + (v1 - v0) * smooth;
        }
    }
    1.0
}

fn wispr_ease_out(p: f32) -> f32 {
    1.0 - (1.0 - p.clamp(0.0, 1.0)).powf(3.2)
}

fn hypot(dx: f32, dy: f32) -> f32 {
    (dx * dx + dy * dy).sqrt()
}

// ---------------------------------------------------------------------------
// Transform & color helpers
// ---------------------------------------------------------------------------

fn surface_transform(
    center_x: f32,
    center_y: f32,
    w: f32,
    h: f32,
    anim_scale: f32,
    dpi_scale: f32,
) -> Transform {
    let s = anim_scale * dpi_scale;
    let tx = (center_x - w * 0.5 * anim_scale) * dpi_scale;
    let ty = (center_y - h * 0.5 * anim_scale) * dpi_scale;
    Transform::from_row(s, 0.0, 0.0, s, tx, ty)
}

fn map_rect(r: RectF, ts: Transform) -> RectF {
    let x = r.x * ts.sx + ts.tx;
    let y = r.y * ts.sy + ts.ty;
    let w = r.w * ts.sx;
    let h = r.h * ts.sy;
    RectF::new(x, y, w, h)
}

fn rgba(rgb: [u8; 3], alpha: f32) -> Color {
    Color::from_rgba(
        rgb[0] as f32 / 255.0,
        rgb[1] as f32 / 255.0,
        rgb[2] as f32 / 255.0,
        alpha.clamp(0.0, 1.0),
    )
    .unwrap_or(Color::TRANSPARENT)
}

fn rgba_u8(rgb: [u8; 3], alpha: f32) -> [u8; 4] {
    [
        rgb[0],
        rgb[1],
        rgb[2],
        (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

// ---------------------------------------------------------------------------
// Primitive vector helpers (tiny-skia)
// ---------------------------------------------------------------------------

fn draw_pill_controls(pixmap: &mut PixmapMut, ts: Transform, width: f32, controls: PillControls) {
    let PillControls {
        radius,
        alpha,
        hovered,
    } = controls;
    let y = PILL_H * 0.5;
    let inset = 6.0 + BTN_SIZE * 0.5;

    let cancel_alpha = if hovered == Some(HudButton::Cancel) {
        1.0
    } else {
        0.90
    } * alpha;
    fill_circle(
        pixmap,
        ts,
        inset,
        y,
        radius,
        rgba(COL_SAND_950, cancel_alpha),
    );
    let arm = 3.2 * (radius / (BTN_SIZE * 0.5)).clamp(0.0, 1.0);
    stroke_x_icon(pixmap, ts, inset, y, arm, 1.6, rgba(COL_SAND_50, alpha));

    let x = width - inset;
    let stop_alpha = if hovered == Some(HudButton::Stop) {
        0.88
    } else {
        1.0
    } * alpha;
    fill_circle(pixmap, ts, x, y, radius, rgba(COL_SAND_50, stop_alpha));
    let square = 6.0 * (radius / (BTN_SIZE * 0.5)).clamp(0.0, 1.0);
    if square > 0.2 {
        fill_rounded_rect(
            pixmap,
            ts,
            x - square * 0.5,
            y - square * 0.5,
            square,
            square,
            1.5,
            rgba(COL_VAST_950, alpha),
        );
    }
}

fn draw_pill_body(pixmap: &mut PixmapMut, ts: Transform, body: &PillBody) {
    let PillBody {
        w,
        h,
        r,
        fill_rgb,
        border_rgb,
        shadow_blur,
        shadow_y,
        shadow_alpha,
        opacity,
    } = *body;
    let clamped_r = r.min(w.min(h) * 0.5);

    // Soft layered drop shadow (16 concentric feathered shells clamped inside SHADOW_PAD)
    const LAYERS: usize = 16;
    for k in (0..LAYERS).rev() {
        let t = (k as f32 + 1.0) / (LAYERS as f32);
        let spread = shadow_blur * t * 0.90;
        let dy = shadow_y * (0.35 + 0.65 * t);
        // Smooth Gaussian falloff calibrated so inner shells accumulate to ~shadow_alpha
        let falloff = (-2.8 * t * t).exp();
        let layer_alpha = (shadow_alpha * opacity * falloff * 0.16).clamp(0.0, 1.0);
        if layer_alpha > 0.0015 {
            fill_rounded_rect(
                pixmap,
                ts,
                -spread,
                -spread + dy,
                w + 2.0 * spread,
                h + 2.0 * spread,
                clamped_r + spread,
                rgba(COL_SHADE_BLACK, layer_alpha),
            );
        }
    }

    // Main pill/card body
    fill_rounded_rect(pixmap, ts, 0.0, 0.0, w, h, clamped_r, rgba(fill_rgb, opacity));

    // Crisp 1px inner rim border
    stroke_rounded_rect(
        pixmap,
        ts,
        0.5,
        0.5,
        (w - 1.0).max(1.0),
        (h - 1.0).max(1.0),
        (clamped_r - 0.5).max(0.0),
        1.0,
        rgba(border_rgb, opacity),
    );
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = r.clamp(0.0, (w * 0.5).min(h * 0.5));
    const K: f32 = 0.552_284_8;
    let c = r * K;

    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    if r > 0.0 {
        pb.cubic_to(x + w - r + c, y, x + w, y + r - c, x + w, y + r);
    }
    pb.line_to(x + w, y + h - r);
    if r > 0.0 {
        pb.cubic_to(
            x + w,
            y + h - r + c,
            x + w - r + c,
            y + h,
            x + w - r,
            y + h,
        );
    }
    pb.line_to(x + r, y + h);
    if r > 0.0 {
        pb.cubic_to(x + r - c, y + h, x, y + h - r + c, x, y + h - r);
    }
    pb.line_to(x, y + r);
    if r > 0.0 {
        pb.cubic_to(x, y + r - c, x + r - c, y, x + r, y);
    }
    pb.close();
    pb.finish()
}

#[allow(clippy::too_many_arguments)]
fn fill_rounded_rect(
    pixmap: &mut PixmapMut,
    ts: Transform,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    color: Color,
) {
    let Some(path) = rounded_rect_path(x, y, w, h, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(&path, &paint, FillRule::Winding, ts, None);
}

#[allow(clippy::too_many_arguments)]
fn stroke_rounded_rect(
    pixmap: &mut PixmapMut,
    ts: Transform,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    width: f32,
    color: Color,
) {
    let Some(path) = rounded_rect_path(x, y, w, h, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, ts, None);
}

fn fill_circle(pixmap: &mut PixmapMut, ts: Transform, cx: f32, cy: f32, r: f32, color: Color) {
    if r <= 0.05 {
        return;
    }
    let Some(path) = PathBuilder::from_circle(cx, cy, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(&path, &paint, FillRule::Winding, ts, None);
}

fn arc_path(cx: f32, cy: f32, r: f32, start_angle: f32, sweep_angle: f32) -> Option<Path> {
    if r <= 0.05 || sweep_angle.abs() <= 1e-4 {
        return None;
    }
    let segs = ((sweep_angle.abs() / FRAC_PI_2).ceil() as usize).max(1);
    let step = sweep_angle / (segs as f32);
    let alpha = (4.0 / 3.0) * (step * 0.25).tan();

    let mut pb = PathBuilder::new();
    let x0 = cx + r * start_angle.cos();
    let y0 = cy + r * start_angle.sin();
    pb.move_to(x0, y0);

    for i in 0..segs {
        let a0 = start_angle + (i as f32) * step;
        let a1 = a0 + step;
        let (s0, c0) = a0.sin_cos();
        let (s1, c1) = a1.sin_cos();

        let p0x = cx + r * c0;
        let p0y = cy + r * s0;
        let p3x = cx + r * c1;
        let p3y = cy + r * s1;

        let p1x = p0x - alpha * r * s0;
        let p1y = p0y + alpha * r * c0;
        let p2x = p3x + alpha * r * s1;
        let p2y = p3y - alpha * r * c1;

        pb.cubic_to(p1x, p1y, p2x, p2y, p3x, p3y);
    }

    pb.finish()
}

#[allow(clippy::too_many_arguments)]
fn stroke_arc(
    pixmap: &mut PixmapMut,
    ts: Transform,
    cx: f32,
    cy: f32,
    r: f32,
    start_angle: f32,
    sweep_angle: f32,
    line_width: f32,
    color: Color,
) {
    let Some(path) = arc_path(cx, cy, r, start_angle, sweep_angle) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let stroke = Stroke {
        width: line_width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, ts, None);
}

#[allow(clippy::too_many_arguments)]
fn stroke_x_icon(
    pixmap: &mut PixmapMut,
    ts: Transform,
    cx: f32,
    cy: f32,
    arm: f32,
    line_width: f32,
    color: Color,
) {
    if arm <= 0.1 {
        return;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx - arm, cy - arm);
    pb.line_to(cx + arm, cy + arm);
    pb.move_to(cx + arm, cy - arm);
    pb.line_to(cx - arm, cy + arm);
    let Some(path) = pb.finish() else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let stroke = Stroke {
        width: line_width,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, ts, None);
}

#[allow(clippy::too_many_arguments)]
fn draw_conic_spinner(
    pixmap: &mut PixmapMut,
    ts: Transform,
    cx: f32,
    cy: f32,
    radius: f32,
    line_width: f32,
    angle: f32,
    alpha: f32,
) {
    const SEGMENTS: usize = 24;
    let sweep = PI * 1.5;
    let step = sweep / (SEGMENTS as f32);
    for i in 0..SEGMENTS {
        let t = (i as f32 + 1.0) / (SEGMENTS as f32);
        let a0 = angle + (i as f32) * step;
        let seg_alpha = (t * t * alpha).clamp(0.0, 1.0);
        stroke_arc(
            pixmap,
            ts,
            cx,
            cy,
            radius,
            a0,
            step + 0.04,
            line_width,
            Color::from_rgba(1.0, 1.0, 1.0, seg_alpha).unwrap_or(Color::WHITE),
        );
    }
}

fn draw_retry_arrow(pixmap: &mut PixmapMut, ts: Transform, rx: f32, cy: f32, alpha: f32) {
    let start = -FRAC_PI_2 + 0.85;
    let sweep = TAU - 1.25;
    let arrow_r = 4.0;
    let color = rgba(COL_SAND_50, alpha);

    stroke_arc(pixmap, ts, rx, cy, arrow_r, start, sweep, 1.35, color);

    let end = start + sweep;
    let tip_x = rx + arrow_r * end.cos();
    let tip_y = cy + arrow_r * end.sin();
    let tx = -end.sin();
    let ty = end.cos();
    let nx = end.cos();
    let ny = end.sin();

    let mut pb = PathBuilder::new();
    pb.move_to(tip_x + 2.0 * tx, tip_y + 2.0 * ty);
    pb.line_to(tip_x + 2.1 * nx - 0.65 * tx, tip_y + 2.1 * ny - 0.65 * ty);
    pb.line_to(tip_x - 2.1 * nx - 0.65 * tx, tip_y - 2.1 * ny - 0.65 * ty);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        pixmap.fill_path(&path, &paint, FillRule::Winding, ts, None);
    }
}

/// Cached 64x64 premultiplied RGBA8 cropped Yap icon decoded from `Sources/Yap/Resources/icon.png`.
fn yap_logo_pixmap() -> Option<&'static Pixmap> {
    static LOGO: OnceLock<Option<Pixmap>> = OnceLock::new();
    LOGO.get_or_init(|| {
        const ICON_PNG: &[u8] = include_bytes!("../../../Sources/Yap/Resources/icon.png");
        let mut decoder = png::Decoder::new(ICON_PNG);
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().ok()?;
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).ok()?;
        let src_w = info.width as usize;
        let src_h = info.height as usize;
        let raw = &buf[..info.buffer_size()];

        // Normalize to straight RGBA8 regardless of PNG color type.
        let mut rgba_src = vec![0u8; src_w * src_h * 4];
        match info.color_type {
            png::ColorType::Rgba => {
                rgba_src.copy_from_slice(&raw[..src_w * src_h * 4]);
            }
            png::ColorType::Rgb => {
                for (i, px) in raw.chunks_exact(3).enumerate() {
                    let o = i * 4;
                    rgba_src[o] = px[0];
                    rgba_src[o + 1] = px[1];
                    rgba_src[o + 2] = px[2];
                    rgba_src[o + 3] = 255;
                }
            }
            png::ColorType::GrayscaleAlpha => {
                for (i, px) in raw.chunks_exact(2).enumerate() {
                    let o = i * 4;
                    rgba_src[o] = px[0];
                    rgba_src[o + 1] = px[0];
                    rgba_src[o + 2] = px[0];
                    rgba_src[o + 3] = px[1];
                }
            }
            png::ColorType::Grayscale => {
                for (i, &g) in raw.iter().enumerate() {
                    let o = i * 4;
                    rgba_src[o] = g;
                    rgba_src[o + 1] = g;
                    rgba_src[o + 2] = g;
                    rgba_src[o + 3] = 255;
                }
            }
            _ => return None,
        }

        // Crop transparent outer padding so the squircle fills the 16x16 slot (matching macOS loadCroppedIcon).
        let (mut min_x, mut min_y) = (src_w, src_h);
        let (mut max_x, mut max_y) = (0usize, 0usize);
        for y in 0..src_h {
            for x in 0..src_w {
                if rgba_src[(y * src_w + x) * 4 + 3] > 10 {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
        if max_x < min_x || max_y < min_y {
            return None;
        }
        let crop_w = max_x - min_x + 1;
        let crop_h = max_y - min_y + 1;

        // Area-box downscale into a crisp 64x64 premultiplied RGBA8 Pixmap.
        const DST: usize = 64;
        let mut pixmap = Pixmap::new(DST as u32, DST as u32)?;
        let dst = pixmap.data_mut();
        for dy in 0..DST {
            let sy0 = min_y + (dy * crop_h) / DST;
            let sy1 = (min_y + ((dy + 1) * crop_h) / DST).max(sy0 + 1).min(src_h);
            for dx in 0..DST {
                let sx0 = min_x + (dx * crop_w) / DST;
                let sx1 = (min_x + ((dx + 1) * crop_w) / DST).max(sx0 + 1).min(src_w);

                let (mut r_sum, mut g_sum, mut b_sum, mut a_sum, mut count) =
                    (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
                for sy in sy0..sy1 {
                    for sx in sx0..sx1 {
                        let o = (sy * src_w + sx) * 4;
                        let a = rgba_src[o + 3] as f32 / 255.0;
                        r_sum += rgba_src[o] as f32 * a;
                        g_sum += rgba_src[o + 1] as f32 * a;
                        b_sum += rgba_src[o + 2] as f32 * a;
                        a_sum += a * 255.0;
                        count += 1.0;
                    }
                }
                if count > 0.0 {
                    let a_u8 = (a_sum / count).round().clamp(0.0, 255.0) as u8;
                    let r_u8 = (r_sum / count).round().clamp(0.0, a_u8 as f32) as u8;
                    let g_u8 = (g_sum / count).round().clamp(0.0, a_u8 as f32) as u8;
                    let b_u8 = (b_sum / count).round().clamp(0.0, a_u8 as f32) as u8;
                    let out = (dy * DST + dx) * 4;
                    dst[out] = r_u8;
                    dst[out + 1] = g_u8;
                    dst[out + 2] = b_u8;
                    dst[out + 3] = a_u8;
                }
            }
        }
        Some(pixmap)
    })
    .as_ref()
}

/// 16x16 Yap logo shown in the top-left of the Copy Card (matches macOS HudPanel.swift).
fn draw_yap_wave_badge(
    pixmap: &mut PixmapMut,
    ts: Transform,
    x: f32,
    y: f32,
    size: f32,
    alpha: f32,
) {
    if let Some(logo) = yap_logo_pixmap() {
        let scale_x = size / logo.width() as f32;
        let scale_y = size / logo.height() as f32;
        let local_ts = Transform::from_row(scale_x, 0.0, 0.0, scale_y, x, y);
        let draw_ts = ts.pre_concat(local_ts);
        let paint = PixmapPaint {
            opacity: alpha.clamp(0.0, 1.0),
            blend_mode: BlendMode::SourceOver,
            quality: FilterQuality::Bilinear,
        };
        pixmap.draw_pixmap(0, 0, logo.as_ref(), &paint, draw_ts, None);
        return;
    }

    // Fallback if logo decode ever fails.
    fill_rounded_rect(
        pixmap,
        ts,
        x,
        y,
        size,
        size,
        4.5,
        rgba(COL_VAST_900, alpha),
    );
}

/// Subtle double-page copy icon for the Copy button.
fn draw_copy_icon(pixmap: &mut PixmapMut, ts: Transform, x: f32, y: f32, size: f32, alpha: f32) {
    let color = rgba(COL_SAND_600, alpha);
    let s = size / 13.0;

    // Back page (top-left L-frame)
    let mut pb = PathBuilder::new();
    pb.move_to(x + 2.0 * s, y + 8.5 * s);
    pb.line_to(x + 2.0 * s, y + 2.2 * s);
    pb.line_to(x + 8.2 * s, y + 2.2 * s);
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        let stroke = Stroke {
            width: 1.3 * s,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, ts, None);
    }

    // Front page (bottom-right rounded rect)
    stroke_rounded_rect(
        pixmap,
        ts,
        x + 4.4 * s,
        y + 4.4 * s,
        6.8 * s,
        7.4 * s,
        1.5 * s,
        1.3 * s,
        color,
    );
}

/// Vector microphone icon for `NoticeIcon::Mic`.
fn draw_mic_icon(pixmap: &mut PixmapMut, ts: Transform, x: f32, y: f32, size: f32, alpha: f32) {
    let color = rgba(COL_SAND_50, alpha);
    let s = size / 14.0;
    let cx = x + size * 0.5;

    // Mic capsule
    fill_rounded_rect(
        pixmap,
        ts,
        cx - 2.2 * s,
        y + 1.2 * s,
        4.4 * s,
        7.0 * s,
        2.2 * s,
        color,
    );

    // U-cradle arc around lower half of capsule
    stroke_arc(
        pixmap,
        ts,
        cx,
        y + 6.2 * s,
        4.1 * s,
        0.15,
        PI - 0.30,
        1.35 * s,
        color,
    );

    // Stem + horizontal base
    let mut pb = PathBuilder::new();
    pb.move_to(cx, y + 10.3 * s);
    pb.line_to(cx, y + 12.6 * s);
    pb.move_to(cx - 2.6 * s, y + 12.6 * s);
    pb.line_to(cx + 2.6 * s, y + 12.6 * s);
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        let stroke = Stroke {
            width: 1.35 * s,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, ts, None);
    }
}

/// Vector checkmark icon for `NoticeIcon::Check` and "Copied" button state.
fn draw_check_icon(pixmap: &mut PixmapMut, ts: Transform, x: f32, y: f32, size: f32, alpha: f32) {
    let color = rgba(COL_SAND_50, alpha);
    let s = size / 14.0;

    let mut pb = PathBuilder::new();
    pb.move_to(x + 2.4 * s, y + 7.4 * s);
    pb.line_to(x + 5.6 * s, y + 10.6 * s);
    pb.line_to(x + 11.6 * s, y + 3.6 * s);
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        let stroke = Stroke {
            width: 1.75 * s,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, ts, None);
    }
}

// ---------------------------------------------------------------------------
// Text measurement, truncation & wrapping (calibrated for Segoe UI)
// ---------------------------------------------------------------------------

fn char_advance_em(ch: char) -> f32 {
    match ch {
        ' ' => 0.28,
        'i' | 'l' | 'j' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' | '`' => 0.28,
        'I' | 't' | 'f' | 'r' | '(' | ')' | '[' | ']' | '-' | '/' => 0.36,
        'm' | 'w' | 'M' | 'W' | '@' | '%' | '\u{2014}' => 0.84,
        '\u{2026}' => 0.75,
        c if c.is_ascii_uppercase() => 0.66,
        c if c.is_ascii_digit() => 0.56,
        c if c.is_ascii_lowercase() => 0.52,
        _ => 0.60,
    }
}

fn estimate_text_width(text: &str, font_size_pt: f32, bold: bool) -> f32 {
    let weight_mult = if bold { 1.07 } else { 1.0 };
    let em_sum: f32 = text.chars().map(char_advance_em).sum();
    em_sum * font_size_pt * weight_mult * 1.04
}

fn truncate_single_line(text: &str, font_size_pt: f32, bold: bool, max_width: f32) -> String {
    if estimate_text_width(text, font_size_pt, bold) <= max_width {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let candidate = format!("{}\u{2026}", chars.iter().collect::<String>().trim_end());
        if estimate_text_width(&candidate, font_size_pt, bold) <= max_width {
            return candidate;
        }
    }
    "\u{2026}".to_string()
}

fn wrap_text(
    text: &str,
    font_size_pt: f32,
    bold: bool,
    max_width: f32,
    max_lines: usize,
) -> Vec<String> {
    let fits = |s: &str| estimate_text_width(s, font_size_pt, bold) <= max_width;
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();

    for word in text.split_whitespace() {
        if lines.len() > max_lines {
            break;
        }
        let joined = if line.is_empty() {
            word.to_string()
        } else {
            format!("{line} {word}")
        };
        if fits(&joined) {
            line = joined;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        for ch in word.chars() {
            line.push(ch);
            if !fits(&line) && line.chars().count() > 1 {
                line.pop();
                lines.push(std::mem::take(&mut line));
                line.push(ch);
            }
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        let mut last = lines[max_lines - 1].clone();
        while !last.is_empty() && !fits(&format!("{}\u{2026}", last.trim_end())) {
            last.pop();
        }
        lines[max_lines - 1] = format!("{}\u{2026}", last.trim_end());
    }
    lines
}

// ---------------------------------------------------------------------------
// Tests & visual snapshot generation
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::io::BufWriter;
    use std::path::PathBuf;

    fn snapshot_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("target")
            .join("hud_snapshots")
    }

    fn save_bgra_png(frame: &HudFrame, filename: &str) {
        let dir = snapshot_dir();
        fs::create_dir_all(&dir).expect("create target/hud_snapshots");
        let path = dir.join(filename);
        let file = File::create(&path).expect("create snapshot png");
        let writer = BufWriter::new(file);

        let mut encoder = png::Encoder::new(writer, frame.width, frame.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut png_writer = encoder.write_header().expect("write png header");

        // Un-premultiply BGRA8 -> straight RGBA8 for standard PNG viewers
        let mut rgba = vec![0u8; frame.pixels_bgra.len()];
        for (src, dst) in frame.pixels_bgra.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
            let b = src[0];
            let g = src[1];
            let r = src[2];
            let a = src[3];
            assert!(
                b <= a && g <= a && r <= a,
                "premultiplied BGRA invariant violated: [{b}, {g}, {r}, {a}]"
            );
            if a == 0 {
                dst.copy_from_slice(&[0, 0, 0, 0]);
            } else if a == 255 {
                dst.copy_from_slice(&[r, g, b, 255]);
            } else {
                let af = a as f32 / 255.0;
                dst[0] = ((r as f32 / af).round() as u32).min(255) as u8;
                dst[1] = ((g as f32 / af).round() as u32).min(255) as u8;
                dst[2] = ((b as f32 / af).round() as u32).min(255) as u8;
                dst[3] = a;
            }
        }
        png_writer.write_image_data(&rgba).expect("write png pixels");
    }

    fn has_non_transparent_pixels(frame: &HudFrame) -> bool {
        frame.pixels_bgra.chunks_exact(4).any(|px| px[3] > 0)
    }

    #[test]
    fn renders_all_settled_state_snapshots() {
        let dpi = 2.0;

        // 1. Recording (Hold)
        let mut m = HudModel::new();
        m.show_recording(false);
        m.set_level(0.68);
        m.settle_for_snapshot();
        let frame = m.render(dpi);
        assert!(frame.visible);
        assert!(!frame.interactive);
        assert!(frame.buttons.is_empty());
        assert!(has_non_transparent_pixels(&frame));
        save_bgra_png(&frame, "recording_hold.png");

        // 2. Recording (Hands-Free)
        let mut m = HudModel::new();
        m.show_recording(true);
        m.set_level(0.75);
        m.settle_for_snapshot();
        let frame = m.render(dpi);
        assert!(frame.visible);
        assert!(frame.interactive);
        assert_eq!(frame.buttons.len(), 2);
        assert!(has_non_transparent_pixels(&frame));
        save_bgra_png(&frame, "recording_handsfree.png");

        // 3. Busy (Transcribing)
        let mut m = HudModel::new();
        m.show_recording(false);
        m.set_level(0.55);
        m.settle_for_snapshot();
        m.set_busy();
        m.settle_for_snapshot();
        let frame = m.render(dpi);
        assert!(frame.visible);
        assert!(!frame.interactive);
        assert!(has_non_transparent_pixels(&frame));
        save_bgra_png(&frame, "busy.png");

        // 4. Error (bars + Retry)
        let mut m = HudModel::new();
        m.set_failed(HudFailure::Error);
        m.settle_for_snapshot();
        let frame = m.render(dpi);
        assert!(frame.visible);
        assert!(frame.interactive);
        assert_eq!(frame.buttons.len(), 1);
        assert_eq!(frame.buttons[0].0, HudButton::Retry);
        assert!(has_non_transparent_pixels(&frame));
        save_bgra_png(&frame, "error.png");

        // 5. NoSpeech (label + Retry)
        let mut m = HudModel::new();
        m.set_failed(HudFailure::NoSpeech);
        m.settle_for_snapshot();
        let frame = m.render(dpi);
        assert!(frame.visible);
        assert!(frame.interactive);
        assert_eq!(frame.buttons.len(), 1);
        assert_eq!(frame.buttons[0].0, HudButton::Retry);
        assert_eq!(frame.text_ops.len(), 1);
        assert_eq!(frame.text_ops[0].text, "No speech detected");
        assert!(has_non_transparent_pixels(&frame));
        save_bgra_png(&frame, "no_speech.png");

        // 6. Offer (Copy Card)
        let mut m = HudModel::new();
        m.set_offer(
            "Hey team, let's ship the Windows Yap floating HUD today and verify the waveform animation across high-DPI displays.",
        );
        m.settle_for_snapshot();
        let frame = m.render(dpi);
        assert!(frame.visible);
        assert!(frame.interactive);
        assert_eq!(frame.buttons.len(), 2);
        assert!(frame.text_ops.len() >= 3); // hint + body lines + Copy label
        assert!(has_non_transparent_pixels(&frame));
        save_bgra_png(&frame, "offer.png");

        // 7. Notice (Mini Pill)
        let mut m = HudModel::new();
        m.set_notice("Using HyperX QuadCast S", NoticeIcon::Mic);
        m.settle_for_snapshot();
        let frame = m.render(dpi);
        assert!(frame.visible);
        assert!(!frame.interactive);
        assert_eq!(frame.text_ops.len(), 1);
        assert_eq!(frame.text_ops[0].text, "Using HyperX QuadCast S");
        assert!(has_non_transparent_pixels(&frame));
        save_bgra_png(&frame, "notice.png");
    }

    #[test]
    fn hit_testing_matches_rendered_buttons() {
        // Hands-free Cancel & Stop
        let mut m = HudModel::new();
        m.show_recording(true);
        m.settle_for_snapshot();
        let frame = m.render(1.0);
        for (btn, rect) in &frame.buttons {
            let cx = rect.x + rect.w * 0.5;
            let cy = rect.y + rect.h * 0.5;
            assert_eq!(m.hit_test(cx, cy), Some(*btn));
            assert!(m.contains_point(cx, cy));
        }
        assert_eq!(m.hit_test(1.0, 1.0), None);

        // Cancelled -> Close button
        m.set_failed(HudFailure::Cancelled);
        m.settle_for_snapshot();
        let frame = m.render(1.0);
        assert_eq!(frame.buttons.len(), 1);
        assert_eq!(frame.buttons[0].0, HudButton::Close);
        let r = frame.buttons[0].1;
        assert_eq!(m.hit_test(r.x + r.w * 0.5, r.y + r.h * 0.5), Some(HudButton::Close));

        // Offer -> Close & Copy buttons
        m.set_offer("Copy this dictation text.");
        m.settle_for_snapshot();
        let frame = m.render(1.0);
        assert_eq!(frame.buttons.len(), 2);
        for (btn, rect) in &frame.buttons {
            assert_eq!(
                m.hit_test(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5),
                Some(*btn)
            );
        }
    }

    #[test]
    fn animations_countdown_hover_and_meter_smoothing() {
        let mut m = HudModel::new();
        assert!(!m.is_visible());

        // Enter animation & meter attack/release
        m.show_recording(false);
        assert!(m.is_visible());
        m.set_level(1.0);
        assert!(m.tick(0.016));
        let after_attack = m.level;
        assert!(after_attack > 0.3, "fast meter attack expected: {after_attack}");

        m.set_level(0.0);
        assert!(m.tick(0.016));
        assert!(m.level < after_attack && m.level > 0.1, "smooth release expected");

        // Width morphing from hold -> hands-free
        let w_hold = m.current_pill_width();
        m.show_recording(true);
        m.tick(0.016);
        let w_mid = m.current_pill_width();
        assert!(w_mid > w_hold && w_mid < POPO_W, "expected smooth morph: {w_hold} < {w_mid} < {POPO_W}");

        // Countdown pauses while hovered, resumes when unhovered
        m.set_failed(HudFailure::NoSpeech);
        m.settle_for_snapshot();
        m.set_hovered(true, None);
        for _ in 0..100 {
            assert!(m.tick(0.05));
        }
        assert!(m.is_visible(), "hover should pause countdown");

        m.set_hovered(false, None);
        let mut still_visible = true;
        for _ in 0..80 {
            still_visible = m.tick(0.05);
            if !still_visible {
                break;
            }
        }
        assert!(!still_visible, "countdown + leave should hide HUD");

        // Offer copy -> auto-hide after COPIED_SECS + LEAVE_SECS
        m.set_offer("Hello world");
        m.settle_for_snapshot();
        m.mark_copied();
        assert!(m.is_copied());
        let frame = m.render(1.0);
        assert!(frame.text_ops.iter().any(|op| op.text == "Copied"));
        let mut visible = true;
        for _ in 0..30 {
            visible = m.tick(0.05);
            if !visible {
                break;
            }
        }
        assert!(!visible, "offer card should auto-hide after copy");
    }

    #[test]
    fn wrap_text_caps_at_three_lines_with_ellipsis() {
        let long = "One two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty twenty-one twenty-two twenty-three twenty-four twenty-five twenty-six twenty-seven twenty-eight";
        let lines = wrap_text(long, CARD_BODY_PT, false, CARD_W - 2.0 * CARD_PAD, CARD_MAX_LINES);
        assert_eq!(lines.len(), 3);
        assert!(lines[2].ends_with('\u{2026}'));
    }

    fn assert_same_frame(a: &HudFrame, b: &HudFrame, what: &str) {
        assert_eq!((a.width, a.height), (b.width, b.height), "{what}");
        assert!(a.pixels_bgra == b.pixels_bgra, "{what}: pixels differ");
        assert_eq!(format!("{:?}", a.text_ops), format!("{:?}", b.text_ops), "{what}");
        assert_eq!(a.buttons, b.buttons, "{what}");
        assert_eq!((a.interactive, a.visible), (b.interactive, b.visible), "{what}");
    }

    #[test]
    fn render_cached_matches_render_and_reuses_buffers() {
        let mut cache = HudRenderCache::default();
        let mut m = HudModel::new();
        let steps: [(&str, fn(&mut HudModel)); 7] = [
            ("recording", |m| m.show_recording(false)),
            ("hands-free", |m| m.show_recording(true)),
            ("busy", |m| m.set_busy()),
            ("failed", |m| m.set_failed(HudFailure::Error)),
            ("offer", |m| m.set_offer("Copy this dictation text.")),
            ("notice", |m| m.set_notice("Using a new mic", NoticeIcon::Mic)),
            ("hiding", |m| m.begin_hide()),
        ];
        assert_same_frame(&m.render(1.0), m.render_cached(1.0, &mut cache), "hidden");
        for (name, step) in steps {
            step(&mut m);
            m.set_level(0.6);
            for i in 0..12 {
                m.tick(0.03);
                let frame = m.render_cached(1.0, &mut cache);
                assert_same_frame(&m.render(1.0), frame, &format!("{name} {i}"));
                // Callers draw text onto the pixels; it must not leak into the next frame.
                frame.pixels_bgra.fill(0x7f);
            }
        }
        // Switching DPI redraws at the new size.
        m.set_notice("Using a new mic", NoticeIcon::Mic);
        m.settle_for_snapshot();
        assert_same_frame(&m.render(1.5), m.render_cached(1.5, &mut cache), "dpi");

        let pixels = m.render_cached(1.5, &mut cache).pixels_bgra.as_ptr();
        let body = cache.body.pixels_rgba.as_ptr();
        m.tick(0.016);
        assert_eq!(m.render_cached(1.5, &mut cache).pixels_bgra.as_ptr(), pixels);
        assert_eq!(cache.body.pixels_rgba.as_ptr(), body);
    }

    #[test]
    fn settled_static_only_when_frames_stop_changing() {
        let mut m = HudModel::new();
        assert!(!m.is_settled_static(), "hidden");

        m.set_notice("Using a new mic", NoticeIcon::Mic);
        assert!(!m.is_settled_static(), "entering");
        while m.phase != Phase::Shown {
            m.tick(0.016);
        }
        assert!(m.is_settled_static(), "shown notice");
        let before = m.render(1.0);
        m.tick(0.016);
        assert_same_frame(&before, &m.render(1.0), "static notice");
        m.begin_hide();
        assert!(!m.is_settled_static(), "leaving");

        let mut m = HudModel::new();
        m.show_recording(false);
        m.settle_for_snapshot();
        assert!(!m.is_settled_static(), "recording animates");
        m.set_offer("Copy this dictation text.");
        m.set_hovered(true, Some(HudButton::Copy));
        assert!(!m.is_settled_static(), "card still growing");
        for _ in 0..60 {
            m.tick(0.016);
        }
        assert!(m.is_settled_static(), "hovered card");
        m.set_hovered(false, None);
        assert!(!m.is_settled_static(), "countdown ring moves");

        m.set_busy();
        m.settle_for_snapshot();
        assert!(!m.is_settled_static(), "spinner moves");
        m.set_failed(HudFailure::Cancelled);
        m.settle_for_snapshot();
        assert!(!m.is_settled_static(), "failure countdown moves");
    }
}
