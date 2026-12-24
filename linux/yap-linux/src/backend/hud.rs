//! Floating Wayland `wlr-layer-shell` HUD driven by `yap_core::hud_render::HudModel`.
//!
//! Renders the exact same Wispr-Flow / Yap visual HUD as macOS and Windows:
//! - Push-to-Talk compact pill (10 live waveform bars)
//! - Hands-Free pill (Cancel `×` + live bars + Stop `■` clickable buttons)
//! - Busy transcribing pill (frozen bars + conic spinner)
//! - Failed / No speech / Cancelled pill with countdown ring + Retry / Close button
//! - Copy Offer card (Liquid Glass Yap icon, wrapped transcript, Copy/Copied + Close)
//! - Notice mini-pill (`Using <Mic>`, `Update available`, etc.)
//!
//! Vector chrome is rendered by `yap_core::hud_render::HudModel` into premultiplied BGRA8
//! (matching Wayland `wl_shm::Format::Argb8888` directly), and `TextDrawOp` descriptors are
//! anti-aliased onto the buffer with `ab_glyph` (`NotoSans-Medium.ttf`).

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, LoopHandle, RegistrationToken,
            channel::{self, Channel, Sender},
            timer::{TimeoutAction, Timer},
        },
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, QueueHandle,
            globals::registry_queue_init,
            protocol::{wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
        },
        protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{
            Shape, WpCursorShapeDeviceV1,
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        pointer::{PointerEvent, PointerEventKind, PointerHandler, cursor_shape::CursorShapeManager},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use tokio::sync::{mpsc::UnboundedSender, watch};
use yap_core::hud_render::{
    HudButton, HudFailure, HudModel, HudRenderCache, NoticeIcon, SHADOW_PAD, TextDrawOp,
};

use crate::Event;
use crate::config;

const FONT_BYTES: &[u8] = include_bytes!("../../assets/NotoSans-Medium.ttf");
const BOTTOM_MARGIN: i32 = 88;
const BUTTON_LEFT: u32 = 0x110;
/// How often a still HUD checks its auto-hide countdown instead of rendering at 60 fps.
const IDLE_TICK: Duration = Duration::from_millis(100);

enum Msg {
    ShowRecording { hands_free: bool },
    Busy,
    Fail(HudFailure),
    Offer(String),
    Notice { text: String, icon: NoticeIcon },
    Hide,
    Level(f32),
}

#[derive(Clone)]
pub struct Hud {
    tx: Sender<Msg>,
    available: Arc<AtomicBool>,
    visible: watch::Receiver<bool>,
}

impl Hud {
    /// Spawns the dedicated Wayland HUD thread. If Wayland or `wlr-layer-shell` isn't available,
    /// `is_available()` becomes `false` and the rest of Yap keeps working seamlessly.
    pub fn spawn(events: UnboundedSender<Event>) -> Self {
        let (tx, rx) = channel::channel();
        let available = Arc::new(AtomicBool::new(true));
        let (visible_tx, visible) = watch::channel(false);
        std::thread::spawn({
            let available = available.clone();
            move || {
                if let Err(e) = run(rx, events, visible_tx) {
                    config::log_line(&format!("HUD disabled: {e:#}"));
                    available.store(false, Ordering::Relaxed);
                }
            }
        });
        Self {
            tx,
            available,
            visible,
        }
    }

    pub fn visibility(&self) -> watch::Receiver<bool> {
        self.visible.clone()
    }

    pub fn is_available(&self) -> bool {
        self.available.load(Ordering::Relaxed)
    }

    pub fn show_recording(&self, hands_free: bool) {
        let _ = self.tx.send(Msg::ShowRecording { hands_free });
    }

    pub fn busy(&self) {
        let _ = self.tx.send(Msg::Busy);
    }

    pub fn fail(&self, why: HudFailure) {
        let _ = self.tx.send(Msg::Fail(why));
    }

    pub fn offer(&self, text: &str) {
        let _ = self.tx.send(Msg::Offer(text.to_owned()));
    }

    pub fn notice(&self, text: impl Into<String>, icon: NoticeIcon) {
        let _ = self.tx.send(Msg::Notice {
            text: text.into(),
            icon,
        });
    }

    pub fn hide(&self) {
        let _ = self.tx.send(Msg::Hide);
    }

    pub fn set_level(&self, level: f32) {
        let _ = self.tx.send(Msg::Level(level));
    }
}

fn run(
    rx: Channel<Msg>,
    events: UnboundedSender<Event>,
    visible: watch::Sender<bool>,
) -> anyhow::Result<()> {
    let conn = Connection::connect_to_env()?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();
    let mut event_loop: EventLoop<'static, HudState> = EventLoop::try_new()?;
    WaylandSource::new(conn.clone(), event_queue)
        .insert(event_loop.handle())
        .map_err(|e| anyhow::anyhow!("{e}"))?;

    event_loop
        .handle()
        .insert_source(rx, |event, _, state| {
            if let channel::Event::Msg(msg) = event {
                state.handle_msg(msg);
            }
        })
        .map_err(|e| anyhow::anyhow!("{e}"))?;

    let font = FontRef::try_from_slice(FONT_BYTES)?;
    let mut state = HudState {
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        seat_state: SeatState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh)?,
        layer_shell: LayerShell::bind(&globals, &qh)?,
        shm: Shm::bind(&globals, &qh)?,
        cursor_shapes: CursorShapeManager::bind(&globals, &qh).ok(),
        qh,
        conn,
        loop_handle: event_loop.handle(),
        events,
        visible,
        pool: None,
        render_cache: HudRenderCache::default(),
        layer: None,
        pointer: None,
        scale: 1,
        configured_size: (0, 0),
        requested_size: (0, 0),
        model: HudModel::new(),
        last_frame: Instant::now(),
        frame_pending: false,
        dirty: false,
        idle_timer: None,
        hovered: false,
        hovered_button: None,
        enter_serial: 0,
        last_interactive: false,
        font,
    };

    loop {
        event_loop.dispatch(None, &mut state)?;
    }
}

struct HudState {
    registry_state: RegistryState,
    output_state: OutputState,
    seat_state: SeatState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    cursor_shapes: Option<CursorShapeManager>,
    qh: QueueHandle<Self>,
    conn: Connection,
    loop_handle: LoopHandle<'static, Self>,
    events: UnboundedSender<Event>,
    visible: watch::Sender<bool>,
    pool: Option<SlotPool>,
    render_cache: HudRenderCache,
    layer: Option<LayerSurface>,
    pointer: Option<(wl_pointer::WlPointer, Option<WpCursorShapeDeviceV1>)>,
    scale: i32,
    configured_size: (u32, u32),
    requested_size: (u32, u32),
    model: HudModel,
    last_frame: Instant,
    frame_pending: bool,
    /// The picture may differ from the last committed frame.
    dirty: bool,
    /// Runs in place of frame callbacks while the picture is still.
    idle_timer: Option<RegistrationToken>,
    hovered: bool,
    hovered_button: Option<HudButton>,
    enter_serial: u32,
    last_interactive: bool,
    font: FontRef<'static>,
}

impl HudState {
    fn handle_msg(&mut self, msg: Msg) {
        // Levels only move the bars of a recording, which is always animating.
        if let Msg::Level(level) = msg {
            self.model.set_level(level);
            return;
        }
        self.leave_idle();
        match msg {
            Msg::ShowRecording { hands_free } => {
                self.model.show_recording(hands_free);
                self.ensure_surface();
            }
            Msg::Busy => {
                self.model.set_busy();
                self.ensure_surface();
            }
            Msg::Fail(why) => {
                self.model.set_failed(why);
                self.ensure_surface();
            }
            Msg::Offer(text) => {
                self.model.set_offer(text);
                self.ensure_surface();
            }
            Msg::Notice { text, icon } => {
                self.model.set_notice(text, icon);
                self.ensure_surface();
            }
            Msg::Hide => {
                self.model.begin_hide();
                self.update_input_region();
                self.report_visible(false);
            }
            Msg::Level(_) => {}
        }
        self.redraw();
    }

    /// Hands time back to `draw`. Call before changing the model, so that time spent idle counts
    /// towards the old state and not, say, the fade-out that is about to start.
    fn leave_idle(&mut self) {
        if let Some(timer) = self.idle_timer.take() {
            self.loop_handle.remove(timer);
            let now = Instant::now();
            advance(&mut self.model, now - self.last_frame);
            self.last_frame = now;
        }
    }

    /// Shows a change now if no frame callback is due to pick it up.
    fn redraw(&mut self) {
        self.dirty = true;
        if !self.frame_pending {
            self.draw();
        }
    }

    /// Keeps the auto-hide countdown running without rendering or committing anything.
    fn enter_idle(&mut self) {
        if self.idle_timer.is_some() {
            return;
        }
        self.idle_timer = self
            .loop_handle
            .insert_source(Timer::from_duration(IDLE_TICK), |_, _, state| {
                let now = Instant::now();
                advance(&mut state.model, now - state.last_frame);
                state.last_frame = now;
                if state.model.is_settled_static() {
                    return TimeoutAction::ToDuration(IDLE_TICK);
                }
                state.idle_timer = None;
                state.redraw();
                TimeoutAction::Drop
            })
            .ok();
    }

    /// Returns the shared memory and pixel buffers, which are only needed while showing.
    fn release_buffers(&mut self) {
        self.pool = None;
        self.render_cache = HudRenderCache::default();
    }

    fn desired_u32_size(&self) -> (u32, u32) {
        let (w, h) = self.model.desired_logical_size();
        (w.ceil().max(1.0) as u32, h.ceil().max(1.0) as u32)
    }

    fn ensure_surface(&mut self) {
        let desired = self.desired_u32_size();
        if self.layer.is_none() {
            let surface = self.compositor.create_surface(&self.qh);
            let layer = self.layer_shell.create_layer_surface(
                &self.qh,
                surface,
                Layer::Overlay,
                Some("yap-hud"),
                None,
            );
            layer.set_anchor(Anchor::BOTTOM);
            layer.set_margin(0, 0, (BOTTOM_MARGIN - SHADOW_PAD as i32).max(0), 0);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.set_exclusive_zone(-1);
            layer.set_size(desired.0, desired.1);
            self.requested_size = desired;
            self.configured_size = (0, 0);
            self.last_frame = Instant::now();
            self.frame_pending = false;
            self.hovered = false;
            self.hovered_button = None;
            self.last_interactive = false;
            layer.commit();
            self.layer = Some(layer);
            let _ = self.conn.flush();
        } else if desired != self.requested_size {
            if let Some(layer) = &self.layer {
                layer.set_size(desired.0, desired.1);
                layer.commit();
                self.requested_size = desired;
                let _ = self.conn.flush();
            }
        }
        self.update_input_region();
        self.report_visible(true);
    }

    fn report_visible(&self, shown: bool) {
        self.visible
            .send_if_modified(|v| std::mem::replace(v, shown) != shown);
    }

    fn update_input_region(&mut self) {
        let Some(layer) = &self.layer else {
            return;
        };
        let Ok(region) = Region::new(&self.compositor) else {
            return;
        };
        let interactive = self.model.is_interactive();
        if interactive {
            let (w, h) = if self.configured_size.0 > 0 {
                self.configured_size
            } else {
                self.desired_u32_size()
            };
            // Restrict clickable area inside the shadow margin so clicks outside the pill/card pass through.
            let pad = SHADOW_PAD as i32;
            let rw = (w as i32 - 2 * pad).max(1);
            let rh = (h as i32 - 2 * pad).max(1);
            region.add(pad, pad, rw, rh);
        } else {
            self.hovered = false;
            self.hovered_button = None;
            self.model.set_hovered(false, None);
        }
        self.last_interactive = interactive;
        layer
            .wl_surface()
            .set_input_region(Some(region.wl_region()));
    }

    fn point_at(&mut self, (x, y): (f64, f64)) {
        let (lx, ly) = (x as f32, y as f32);
        let inside = self.model.contains_point(lx, ly);
        let button = if inside {
            self.model.hit_test(lx, ly)
        } else {
            None
        };
        if button.is_some() != self.hovered_button.is_some() || !self.hovered {
            if let Some((_, Some(shape))) = &self.pointer {
                shape.set_shape(
                    self.enter_serial,
                    if button.is_some() {
                        Shape::Pointer
                    } else {
                        Shape::Default
                    },
                );
            }
        }
        self.set_hovered(inside, button);
    }

    fn set_hovered(&mut self, hovered: bool, button: Option<HudButton>) {
        if (hovered, button) == (self.hovered, self.hovered_button) {
            // Still pass it on: the model forgets the pointer when it switches views.
            self.model.set_hovered(hovered, button);
            return;
        }
        self.leave_idle();
        self.hovered = hovered;
        self.hovered_button = button;
        self.model.set_hovered(hovered, button);
        self.redraw();
    }

    fn click(&mut self) {
        let Some(btn) = self.hovered_button else {
            return;
        };
        self.leave_idle();
        match btn {
            HudButton::Cancel => {
                let _ = self.events.send(Event::Dismiss);
            }
            HudButton::Stop => {
                let _ = self.events.send(Event::StopHud);
            }
            HudButton::Retry => {
                let _ = self.events.send(Event::Retry);
                self.model.set_busy();
            }
            HudButton::Close => {
                self.model.begin_hide();
                self.update_input_region();
                self.report_visible(false);
            }
            HudButton::Copy if !self.model.is_copied() => {
                let _ = self.events.send(Event::CopyLast);
                self.model.mark_copied();
            }
            HudButton::Copy => {}
        }
        self.redraw();
    }

    fn draw(&mut self) {
        if self.layer.is_none() || self.configured_size.0 == 0 || self.configured_size.1 == 0 {
            return;
        }
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.001, 0.1);
        self.last_frame = now;

        let alive = self.model.tick(dt);
        if !alive {
            self.layer = None;
            self.frame_pending = false;
            self.dirty = false;
            self.configured_size = (0, 0);
            self.requested_size = (0, 0);
            self.release_buffers();
            self.report_visible(false);
            let _ = self.conn.flush();
            return;
        }

        let desired = self.desired_u32_size();
        if desired != self.requested_size {
            if let Some(layer) = &self.layer {
                layer.set_size(desired.0, desired.1);
                self.requested_size = desired;
            }
        }

        if self.model.is_interactive() != self.last_interactive {
            self.update_input_region();
        }

        let scale = self.scale.max(1) as u32;
        // Once this frame is up, nothing moves until the next change.
        let still = self.model.is_settled_static();
        let frame = self
            .model
            .render_cached(scale as f32, &mut self.render_cache);

        // Composite crisp anti-aliased text ops directly onto the premultiplied BGRA8 buffer.
        for op in &frame.text_ops {
            draw_text_op(
                &mut frame.pixels_bgra,
                frame.width,
                frame.height,
                &self.font,
                op,
                scale as f32,
            );
        }

        let Some(layer) = &self.layer else {
            return;
        };
        let byte_len = (frame.width * frame.height * 4) as usize;
        let pool = match &mut self.pool {
            Some(pool) => pool,
            None => match SlotPool::new(byte_len.max(4096), &self.shm) {
                Ok(pool) => self.pool.insert(pool),
                Err(_) => return,
            },
        };
        let stride = (frame.width * 4) as i32;
        let Ok((buffer, canvas)) = pool.create_buffer(
            frame.width as i32,
            frame.height as i32,
            stride,
            wl_shm::Format::Argb8888,
        ) else {
            return;
        };

        if canvas.len() >= frame.pixels_bgra.len() {
            canvas[..frame.pixels_bgra.len()].copy_from_slice(&frame.pixels_bgra);
        }

        let surface = layer.wl_surface();
        surface.set_buffer_scale(scale as i32);
        surface.damage_buffer(0, 0, frame.width as i32, frame.height as i32);
        if !still && !self.frame_pending {
            surface.frame(&self.qh, FrameCallbackData(surface.clone()));
            self.frame_pending = true;
        }
        if buffer.attach_to(surface).is_ok() {
            layer.commit();
            self.dirty = false;
        }
        let _ = self.conn.flush();
        if still {
            self.enter_idle();
        }
    }
}

/// Ticks `model` through all of `elapsed`, since a single tick covers at most 100 ms.
/// Stops when the picture starts moving again, so the animation plays from its beginning.
fn advance(model: &mut HudModel, elapsed: Duration) {
    let mut left = elapsed.as_secs_f32();
    while left > 0.0 && model.is_settled_static() {
        let step = left.min(0.1);
        model.tick(step);
        left -= step;
    }
}

/// Anti-aliased text rasterizer for `TextDrawOp` onto a premultiplied BGRA8 pixel buffer.
fn draw_text_op(
    pixels_bgra: &mut [u8],
    buf_w: u32,
    buf_h: u32,
    font: &FontRef<'_>,
    op: &TextDrawOp,
    dpi_scale: f32,
) {
    if op.text.is_empty() || op.color_rgba[3] == 0 {
        return;
    }

    // Match GDI/CoreText visual cap-height for the point size.
    let px_size = (op.font_size_pt * dpi_scale * 1.15).max(6.0);
    let scale = PxScale::from(px_size);
    let scaled = font.as_scaled(scale);

    // Measure line width for horizontal centering.
    let mut total_w = 0.0_f32;
    let mut prev = None;
    for ch in op.text.chars() {
        let gid = font.glyph_id(ch);
        if let Some(p) = prev {
            total_w += scaled.kern(p, gid);
        }
        total_w += scaled.h_advance(gid);
        prev = Some(gid);
    }

    let start_x = if op.align_center {
        op.rect.x + (op.rect.w - total_w) * 0.5
    } else {
        op.rect.x
    };
    let baseline_y =
        op.rect.y + op.rect.h * 0.5 + (scaled.ascent() + scaled.descent()) * 0.5;

    let clip_x0 = (op.rect.x.floor() as i32).clamp(0, buf_w as i32);
    let clip_y0 = (op.rect.y.floor() as i32).clamp(0, buf_h as i32);
    let clip_x1 = ((op.rect.x + op.rect.w).ceil() as i32).clamp(0, buf_w as i32);
    let clip_y1 = ((op.rect.y + op.rect.h).ceil() as i32).clamp(0, buf_h as i32);

    let src_r = op.color_rgba[0] as f32 / 255.0;
    let src_g = op.color_rgba[1] as f32 / 255.0;
    let src_b = op.color_rgba[2] as f32 / 255.0;
    let src_a = op.color_rgba[3] as f32 / 255.0;

    let mut caret = start_x;
    let mut prev = None;
    for ch in op.text.chars() {
        let gid = font.glyph_id(ch);
        if let Some(p) = prev {
            caret += scaled.kern(p, gid);
        }
        let glyph = gid.with_scale_and_position(scale, point(caret, baseline_y));
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            let ox = bounds.min.x.floor() as i32;
            let oy = bounds.min.y.floor() as i32;
            outlined.draw(|gx, gy, cov| {
                let px = ox + gx as i32;
                let py = oy + gy as i32;
                if px < clip_x0 || px >= clip_x1 || py < clip_y0 || py >= clip_y1 {
                    return;
                }
                let eff_a = (cov.clamp(0.0, 1.0) * src_a).clamp(0.0, 1.0);
                if eff_a <= 0.001 {
                    return;
                }
                let off = ((py as usize) * (buf_w as usize) + (px as usize)) * 4;
                let inv_a = 1.0 - eff_a;
                // Premultiplied BGRA8 source-over blend.
                let dst_b = pixels_bgra[off] as f32 / 255.0;
                let dst_g = pixels_bgra[off + 1] as f32 / 255.0;
                let dst_r = pixels_bgra[off + 2] as f32 / 255.0;
                let dst_a = pixels_bgra[off + 3] as f32 / 255.0;

                let out_b = (src_b * eff_a + dst_b * inv_a).clamp(0.0, 1.0);
                let out_g = (src_g * eff_a + dst_g * inv_a).clamp(0.0, 1.0);
                let out_r = (src_r * eff_a + dst_r * inv_a).clamp(0.0, 1.0);
                let out_a = (eff_a + dst_a * inv_a).clamp(0.0, 1.0);

                pixels_bgra[off] = (out_b * 255.0 + 0.5) as u8;
                pixels_bgra[off + 1] = (out_g * 255.0 + 0.5) as u8;
                pixels_bgra[off + 2] = (out_r * 255.0 + 0.5) as u8;
                pixels_bgra[off + 3] = (out_a * 255.0 + 0.5) as u8;
            });
        }
        caret += scaled.h_advance(gid);
        prev = Some(gid);
    }
}

// ---------------------------------------------------------------------------
// smithay-client-toolkit handlers
// ---------------------------------------------------------------------------

impl CompositorHandler for HudState {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        self.scale = new_factor.max(1);
        self.leave_idle();
        self.redraw();
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
        self.frame_pending = false;
        if self.dirty || self.idle_timer.is_none() {
            self.leave_idle();
            self.draw();
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for HudState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for HudState {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.leave_idle();
        self.layer = None;
        self.frame_pending = false;
        self.release_buffers();
        self.report_visible(false);
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let (dw, dh) = self.desired_u32_size();
        self.configured_size = (
            if configure.new_size.0 > 0 {
                configure.new_size.0
            } else {
                dw
            },
            if configure.new_size.1 > 0 {
                configure.new_size.1
            } else {
                dh
            },
        );
        self.leave_idle();
        self.update_input_region();
        self.dirty = true;
        self.draw();
    }
}

impl SeatHandler for HudState {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer && self.pointer.is_none() {
            if let Ok(pointer) = self.seat_state.get_pointer(qh, &seat) {
                let shape = self
                    .cursor_shapes
                    .as_ref()
                    .map(|m| m.get_shape_device(&pointer, qh));
                self.pointer = Some((pointer, shape));
            }
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            if let Some((pointer, shape)) = self.pointer.take() {
                if let Some(shape) = shape {
                    shape.destroy();
                }
                pointer.release();
            }
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for HudState {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            match event.kind {
                PointerEventKind::Enter { serial } => {
                    self.enter_serial = serial;
                    self.point_at(event.position);
                }
                PointerEventKind::Motion { .. } => self.point_at(event.position),
                PointerEventKind::Leave { .. } => self.set_hovered(false, None),
                PointerEventKind::Press {
                    button: BUTTON_LEFT,
                    ..
                } => self.click(),
                _ => {}
            }
        }
    }
}

impl ShmHandler for HudState {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for HudState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_registry!(HudState);
smithay_client_toolkit::delegate_dispatch2!(HudState);

#[cfg(test)]
mod tests {
    use super::*;

    fn settled(mut model: HudModel) -> HudModel {
        for _ in 0..200 {
            if model.is_settled_static() {
                return model;
            }
            assert!(model.tick(1.0 / 60.0));
        }
        panic!("never settled");
    }

    fn notice() -> HudModel {
        let mut model = HudModel::new();
        model.set_notice("Using Mic", NoticeIcon::Mic);
        settled(model)
    }

    #[test]
    fn idle_time_counts_down_a_notice_and_starts_its_fade_out_from_the_top() {
        let mut model = notice();
        advance(&mut model, Duration::from_millis(500));
        assert!(model.is_settled_static());

        // Far longer than the countdown: it leaves, but the fade-out hasn't been skipped.
        advance(&mut model, Duration::from_secs(60));
        assert!(!model.is_settled_static());
        assert!(model.is_visible());
        assert!(model.tick(0.1));
        assert!(!model.tick(0.1));
    }

    #[test]
    fn hiding_a_still_card_animates_out() {
        let mut model = HudModel::new();
        model.set_offer("Hello");
        model.set_hovered(true, None);
        let mut model = settled(model);

        // Hovering pauses the countdown however long the pointer rests.
        advance(&mut model, Duration::from_secs(60));
        assert!(model.is_settled_static());

        model.begin_hide();
        assert!(!model.is_settled_static());
        assert!(model.tick(0.1));
        assert!(!model.tick(0.1));
    }

    #[test]
    fn a_copied_card_closes_while_hovered() {
        let mut model = HudModel::new();
        model.set_offer("Hello");
        model.set_hovered(true, Some(HudButton::Copy));
        let mut model = settled(model);
        model.mark_copied();
        advance(&mut model, Duration::from_millis(600));
        assert!(model.is_settled_static());
        advance(&mut model, Duration::from_millis(200));
        assert!(!model.is_settled_static());
    }
}
