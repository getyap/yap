//! Direct2D + DirectWrite renderer for Yap's native Windows 11 companion window.

#![cfg(windows)]

use std::collections::HashMap;
use std::ops::Range;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
    D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1PathGeometry,
    ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_CAP_STYLE_ROUND,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_LINE_JOIN_ROUND,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_HIT_TEST_METRICS,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_RANGE,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

use crate::layout::{ButtonStyle, DrawKind, Icon, Rect, Scene, TextTone};
use crate::theme::{Palette, Rgba};

pub struct Renderer {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    rt: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    formats: HashMap<(u32, bool), IDWriteTextFormat>,
    font_family: &'static str,
}

impl Renderer {
    pub fn new() -> Result<Self, String> {
        let d2d: ID2D1Factory = unsafe {
            D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                .map_err(|e| format!("D2D1CreateFactory: {e}"))?
        };
        let dwrite: IDWriteFactory = unsafe {
            DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory: {e}"))?
        };
        let font_family = pick_font_family(&dwrite);
        Ok(Self {
            d2d,
            dwrite,
            rt: None,
            brush: None,
            formats: HashMap::new(),
            font_family,
        })
    }

    pub fn ensure_target(&mut self, hwnd: HWND, width_px: u32, height_px: u32) -> Result<(), String> {
        if let Some(rt) = &self.rt {
            let size = D2D_SIZE_U {
                width: width_px.max(1),
                height: height_px.max(1),
            };
            unsafe {
                let _ = rt.Resize(&size);
            }
            return Ok(());
        }

        let make_rt = |rt_type| unsafe {
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: rt_type,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: D2D_SIZE_U {
                    width: width_px.max(1),
                    height: height_px.max(1),
                },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let mut rt_props = props;
            rt_props.minLevel = D2D1_FEATURE_LEVEL_DEFAULT;
            self.d2d.CreateHwndRenderTarget(&rt_props, &hwnd_props)
        };

        let rt = make_rt(D2D1_RENDER_TARGET_TYPE_DEFAULT)
            .or_else(|_| make_rt(D2D1_RENDER_TARGET_TYPE_SOFTWARE))
            .map_err(|e| format!("CreateHwndRenderTarget: {e}"))?;
        let brush = unsafe {
            rt.CreateSolidColorBrush(&color(Rgba::rgb(0xFFFFFF)), None)
                .map_err(|e| format!("CreateSolidColorBrush: {e}"))?
        };
        unsafe {
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        self.rt = Some(rt);
        self.brush = Some(brush);
        Ok(())
    }

    pub fn discard_target(&mut self) {
        self.brush = None;
        self.rt = None;
    }

    pub fn draw_scene(
        &mut self,
        hwnd: HWND,
        rect: RECT,
        dpi: u32,
        mica_active: bool,
        palette: &Palette,
        scene: &Scene,
        hovered_id: Option<&str>,
        pressed_id: Option<&str>,
        spinner_angle: f32,
    ) {
        let w_px = (rect.right - rect.left).max(1) as u32;
        let h_px = (rect.bottom - rect.top).max(1) as u32;
        if self.ensure_target(hwnd, w_px, h_px).is_err() {
            return;
        }
        let scale = dpi.max(96) as f32 / 96.0;
        let rt_ref = self.rt.clone().unwrap();
        let brush = self.brush.clone().unwrap();

        unsafe {
            rt_ref.SetDpi(dpi.max(96) as f32, dpi.max(96) as f32);
            rt_ref.BeginDraw();
            let clear = if mica_active {
                color(palette.bg_mica_tint)
            } else {
                color(palette.bg)
            };
            rt_ref.Clear(Some(&clear));
        }

        let mut clip_active: Option<Rect> = None;

        for node in &scene.nodes {
            if node.clip != clip_active {
                unsafe {
                    if clip_active.is_some() {
                        rt_ref.PopAxisAlignedClip();
                    }
                    if let Some(c) = node.clip {
                        let cr = d2d_rect(c);
                        rt_ref.PushAxisAlignedClip(&cr, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    }
                }
                clip_active = node.clip;
            }

            let hovered = hovered_id == Some(node.id.as_str()) && node.enabled;
            let pressed = pressed_id == Some(node.id.as_str()) && node.enabled;
            let alpha = if node.enabled { 1.0 } else { 0.45 };

            match &node.draw {
                DrawKind::None => {}
                DrawKind::Logo { size } => draw_logo(&rt_ref, &brush, node.rect, *size, palette),
                DrawKind::Card { radius, accented } => {
                    let fill = if node.selected {
                        palette.card_selected
                    } else if hovered && node.action.is_some() {
                        palette.card_hover
                    } else {
                        palette.card
                    };
                    let stroke = if *accented {
                        palette.card_border_accent
                    } else {
                        palette.card_border
                    };
                    fill_rrect(&rt_ref, &brush, node.rect, *radius, fill);
                    stroke_rrect(
                        &rt_ref,
                        &brush,
                        node.rect,
                        *radius,
                        stroke,
                        if *accented { 1.5 } else { 1.0 },
                    );
                }
                DrawKind::Divider => {
                    fill_rect(&rt_ref, &brush, node.rect, palette.divider);
                }
                DrawKind::TabButton { label, selected } => {
                    if *selected {
                        fill_rrect(&rt_ref, &brush, node.rect, 7.0, palette.control);
                    } else if hovered {
                        fill_rrect(&rt_ref, &brush, node.rect, 7.0, palette.card_hover);
                    }
                    if let Some(fmt) = self.text_format(13.5, *selected) {
                        let tc = if *selected {
                            palette.text_primary
                        } else {
                            palette.text_secondary
                        };
                        draw_text_aligned(&rt_ref, &brush, &fmt, label, node.rect, tc, true, true);
                    }
                    if *selected {
                        let ind = Rect::new(
                            node.rect.x + node.rect.w * 0.25,
                            node.rect.y + node.rect.h - 3.0,
                            node.rect.w * 0.5,
                            2.5,
                        );
                        fill_rrect(&rt_ref, &brush, ind, 1.25, palette.accent);
                    }
                }
                DrawKind::Text {
                    text,
                    size,
                    bold,
                    tone,
                    center,
                } => {
                    if let Some(fmt) = self.text_format(*size, *bold) {
                        let tc = fade(tone_color(palette, *tone), alpha);
                        draw_text_aligned(&rt_ref, &brush, &fmt, text, node.rect, tc, *center, false);
                    }
                }
                DrawKind::Keycap { text } => {
                    fill_rrect(&rt_ref, &brush, node.rect, 6.0, palette.control);
                    stroke_rrect(&rt_ref, &brush, node.rect, 6.0, palette.control_border, 1.0);
                    if let Some(fmt) = self.text_format(12.5, true) {
                        draw_text_aligned(
                            &rt_ref,
                            &brush,
                            &fmt,
                            text,
                            node.rect,
                            palette.text_primary,
                            true,
                            true,
                        );
                    }
                }
                DrawKind::Button { label, style, icon } => {
                    let (bg, border, fg) = match style {
                        ButtonStyle::Accent => (
                            if pressed || hovered {
                                palette.accent_hover
                            } else {
                                palette.accent
                            },
                            None,
                            palette.accent_text,
                        ),
                        ButtonStyle::Danger => (
                            if pressed || hovered {
                                palette.danger_hover
                            } else {
                                palette.danger
                            },
                            None,
                            Rgba::rgb(0xFFFFFF),
                        ),
                        ButtonStyle::Default => (
                            if pressed || hovered {
                                palette.control_hover
                            } else {
                                palette.control
                            },
                            Some(palette.control_border),
                            palette.text_primary,
                        ),
                        ButtonStyle::Subtle => (
                            if hovered {
                                palette.control_hover
                            } else {
                                Rgba::hex(0, 0.0)
                            },
                            None,
                            palette.text_secondary,
                        ),
                        ButtonStyle::Link => (
                            Rgba::hex(0, 0.0),
                            None,
                            if hovered {
                                palette.accent_hover
                            } else {
                                palette.accent
                            },
                        ),
                    };
                    if bg.a > 0.01 {
                        fill_rrect(&rt_ref, &brush, node.rect, 6.0, fade(bg, alpha));
                    }
                    if let Some(bc) = border {
                        stroke_rrect(&rt_ref, &brush, node.rect, 6.0, fade(bc, alpha), 1.0);
                    }
                    if let Some(ic) = icon {
                        let ix = node.rect.x + node.rect.w - 16.0;
                        let iy = node.rect.y + (node.rect.h - 12.0) * 0.5;
                        draw_icon(&rt_ref, &brush, &self.d2d, *ic, Rect::new(ix, iy, 12.0, 12.0), fade(fg, alpha), spinner_angle);
                    }
                    if let Some(fmt) = self.text_format(12.5, matches!(style, ButtonStyle::Accent | ButtonStyle::Danger)) {
                        let text_rect = if icon.is_some() {
                            Rect::new(node.rect.x, node.rect.y, node.rect.w - 14.0, node.rect.h)
                        } else {
                            node.rect
                        };
                        let center = !matches!(style, ButtonStyle::Link);
                        draw_text_aligned(&rt_ref, &brush, &fmt, label, text_rect, fade(fg, alpha), center, true);
                    }
                }
                DrawKind::IconButton { icon, tone } => {
                    if hovered || pressed {
                        fill_rrect(&rt_ref, &brush, node.rect, 6.0, palette.control_hover);
                    }
                    let ir = Rect::new(
                        node.rect.x + (node.rect.w - 14.0) * 0.5,
                        node.rect.y + (node.rect.h - 14.0) * 0.5,
                        14.0,
                        14.0,
                    );
                    draw_icon(&rt_ref, &brush, &self.d2d, *icon, ir, fade(tone_color(palette, *tone), alpha), spinner_angle);
                }
                DrawKind::ToggleSwitch { on } => {
                    let bg = if *on {
                        palette.accent
                    } else if hovered {
                        palette.control_hover
                    } else {
                        Rgba::hex(0, 0.0)
                    };
                    fill_rrect(&rt_ref, &brush, node.rect, node.rect.h * 0.5, fade(bg, alpha));
                    if !*on {
                        stroke_rrect(
                            &rt_ref,
                            &brush,
                            node.rect,
                            node.rect.h * 0.5,
                            fade(palette.text_secondary, alpha),
                            1.2,
                        );
                    }
                    let thumb_d = node.rect.h - 8.0;
                    let thumb_x = if *on {
                        node.rect.x + node.rect.w - thumb_d - 4.0
                    } else {
                        node.rect.x + 4.0
                    };
                    let tc = if *on {
                        palette.accent_text
                    } else {
                        palette.text_secondary
                    };
                    fill_circle(
                        &rt_ref,
                        &brush,
                        thumb_x + thumb_d * 0.5,
                        node.rect.y + node.rect.h * 0.5,
                        thumb_d * 0.5,
                        fade(tc, alpha),
                    );
                }
                DrawKind::ComboBox { label } => {
                    fill_rrect(
                        &rt_ref,
                        &brush,
                        node.rect,
                        6.0,
                        fade(if hovered { palette.control_hover } else { palette.control }, alpha),
                    );
                    stroke_rrect(&rt_ref, &brush, node.rect, 6.0, fade(palette.control_border, alpha), 1.0);
                    if let Some(fmt) = self.text_format(12.5, false) {
                        let tr = Rect::new(node.rect.x + 10.0, node.rect.y, (node.rect.w - 34.0).max(10.0), node.rect.h);
                        draw_text_ellipsis(&rt_ref, &brush, &fmt, label, tr, fade(palette.text_primary, alpha));
                    }
                    draw_icon(
                        &rt_ref,
                        &brush,
                        &self.d2d,
                        Icon::ChevronDown,
                        Rect::new(node.rect.x + node.rect.w - 22.0, node.rect.y + 10.0, 12.0, 12.0),
                        fade(palette.text_secondary, alpha),
                        spinner_angle,
                    );
                }
                DrawKind::ProgressBar { fraction, preparing } => {
                    fill_rrect(&rt_ref, &brush, node.rect, 3.0, palette.control_hover);
                    let frac = if *preparing {
                        0.4
                    } else {
                        fraction.clamp(0.0, 1.0)
                    };
                    let ox = if *preparing {
                        ((spinner_angle * 0.35).sin() * 0.5 + 0.5) * (node.rect.w * 0.6)
                    } else {
                        0.0
                    };
                    let bar = Rect::new(node.rect.x + ox, node.rect.y, (node.rect.w * frac).max(6.0), node.rect.h);
                    fill_rrect(&rt_ref, &brush, bar, 3.0, palette.accent);
                }
                DrawKind::Badge { text } => {
                    fill_rrect(&rt_ref, &brush, node.rect, 5.0, palette.badge_bg);
                    if let Some(fmt) = self.text_format(11.0, true) {
                        draw_text_aligned(&rt_ref, &brush, &fmt, text, node.rect, palette.accent, true, true);
                    }
                }
                DrawKind::StatusIcon { icon, tone } => {
                    draw_icon(&rt_ref, &brush, &self.d2d, *icon, node.rect, tone_color(palette, *tone), spinner_angle);
                }
                DrawKind::HistoryEntryCard {
                    time,
                    text,
                    byte_ranges,
                    selected,
                    has_audio,
                    ..
                } => {
                    let fill = if *selected {
                        palette.card_selected
                    } else if hovered {
                        palette.card_hover
                    } else {
                        palette.card
                    };
                    let border = if *selected {
                        palette.card_border_accent
                    } else {
                        palette.card_border
                    };
                    fill_rrect(&rt_ref, &brush, node.rect, 9.0, fill);
                    stroke_rrect(&rt_ref, &brush, node.rect, 9.0, border, if *selected { 1.3 } else { 1.0 });

                    if let Some(fmt) = self.text_format(12.0, false) {
                        draw_text_aligned(
                            &rt_ref,
                            &brush,
                            &fmt,
                            time,
                            Rect::new(node.rect.x + 12.0, node.rect.y + 10.0, 48.0, 20.0),
                            palette.text_tertiary,
                            false,
                            false,
                        );
                    }
                    let btn_space = if *has_audio { 104.0 } else { 74.0 };
                    let text_rect = Rect::new(
                        node.rect.x + 62.0,
                        node.rect.y + 10.0,
                        (node.rect.w - 62.0 - btn_space).max(80.0),
                        (node.rect.h - 18.0).max(20.0),
                    );
                    if let Some(fmt) = self.text_format(13.0, false) {
                        self.draw_highlighted_text(
                            &rt_ref,
                            &brush,
                            &fmt,
                            text,
                            byte_ranges,
                            text_rect,
                            palette,
                        );
                    }
                }
                DrawKind::EditFrame {
                    multiline,
                    placeholder: _,
                    show_clear: _,
                } => {
                    fill_rrect(&rt_ref, &brush, node.rect, 7.0, Rgba::rgb(palette.edit_bg_rgb));
                    stroke_rrect(&rt_ref, &brush, node.rect, 7.0, palette.control_border, 1.0);
                    if !multiline {
                        draw_icon(
                            &rt_ref,
                            &brush,
                            &self.d2d,
                            Icon::Search,
                            Rect::new(node.rect.x + 11.0, node.rect.y + 11.0, 14.0, 14.0),
                            palette.text_tertiary,
                            spinner_angle,
                        );
                    }
                }
                DrawKind::ModalScrim => {
                    fill_rect(&rt_ref, &brush, node.rect, palette.modal_scrim);
                }
                DrawKind::ModalCard => {
                    fill_rrect(&rt_ref, &brush, node.rect, 12.0, palette.modal_bg);
                    stroke_rrect(&rt_ref, &brush, node.rect, 12.0, palette.card_border, 1.0);
                }
                DrawKind::Checkbox { checked, label } => {
                    let box_r = Rect::new(node.rect.x, node.rect.y + 3.0, 18.0, 18.0);
                    fill_rrect(
                        &rt_ref,
                        &brush,
                        box_r,
                        4.0,
                        if *checked { palette.accent } else { palette.control },
                    );
                    stroke_rrect(
                        &rt_ref,
                        &brush,
                        box_r,
                        4.0,
                        if *checked {
                            palette.accent
                        } else {
                            palette.control_border
                        },
                        1.2,
                    );
                    if *checked {
                        draw_icon(
                            &rt_ref,
                            &brush,
                            &self.d2d,
                            Icon::Check,
                            Rect::new(box_r.x + 3.0, box_r.y + 3.0, 12.0, 12.0),
                            palette.accent_text,
                            spinner_angle,
                        );
                    }
                    if let Some(fmt) = self.text_format(12.5, false) {
                        draw_text_aligned(
                            &rt_ref,
                            &brush,
                            &fmt,
                            label,
                            Rect::new(node.rect.x + 26.0, node.rect.y, node.rect.w - 26.0, node.rect.h),
                            palette.text_primary,
                            false,
                            true,
                        );
                    }
                }
            }
        }

        unsafe {
            if clip_active.is_some() {
                rt_ref.PopAxisAlignedClip();
            }
            if let Some(thumb) = scene.scrollbar_thumb {
                fill_rrect(&rt_ref, &brush, thumb, 2.0, palette.scrollbar_thumb);
            }
            let _ = scale;
            if rt_ref.EndDraw(None, None).is_err() {
                self.discard_target();
            }
        }
    }

    fn text_format(&mut self, size: f32, bold: bool) -> Option<IDWriteTextFormat> {
        let key = ((size * 10.0).round() as u32, bold);
        if let Some(fmt) = self.formats.get(&key) {
            return Some(fmt.clone());
        }
        let family = HSTRING::from(self.font_family);
        let weight = if bold {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        };
        let fmt = unsafe {
            self.dwrite
                .CreateTextFormat(
                    &family,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("en-US"),
                )
                .ok()?
        };
        self.formats.insert(key, fmt.clone());
        Some(fmt)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_highlighted_text(
        &self,
        rt: &ID2D1HwndRenderTarget,
        brush: &ID2D1SolidColorBrush,
        fmt: &IDWriteTextFormat,
        text: &str,
        byte_ranges: &[Range<usize>],
        rect: Rect,
        palette: &Palette,
    ) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout: IDWriteTextLayout = unsafe {
            let Ok(l) = self.dwrite.CreateTextLayout(&wide, fmt, rect.w.max(10.0), rect.h.max(10.0)) else {
                return;
            };
            let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            l
        };

        if !byte_ranges.is_empty() {
            unsafe {
                brush.SetColor(&color(palette.highlight_bg));
                for range in byte_ranges {
                    if range.start >= range.end || range.end > text.len() {
                        continue;
                    }
                    let start_u16 = text[..range.start].encode_utf16().count() as u32;
                    let len_u16 = text[range.start..range.end].encode_utf16().count() as u32;
                    let mut count = 0u32;
                    let _ = layout.HitTestTextRange(start_u16, len_u16, rect.x, rect.y, None, &mut count);
                    if count > 0 {
                        let mut metrics = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
                        if layout
                            .HitTestTextRange(
                                start_u16,
                                len_u16,
                                rect.x,
                                rect.y,
                                Some(&mut metrics),
                                &mut count,
                            )
                            .is_ok()
                        {
                            for m in &metrics[..count as usize] {
                                let hr = D2D1_ROUNDED_RECT {
                                    rect: D2D_RECT_F {
                                        left: m.left - 1.0,
                                        top: m.top,
                                        right: m.left + m.width + 1.0,
                                        bottom: m.top + m.height,
                                    },
                                    radiusX: 2.0,
                                    radiusY: 2.0,
                                };
                                rt.FillRoundedRectangle(&hr, brush);
                            }
                        }
                    }
                    let _ = layout.SetFontWeight(
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        DWRITE_TEXT_RANGE {
                            startPosition: start_u16,
                            length: len_u16,
                        },
                    );
                }
            }
        }

        unsafe {
            brush.SetColor(&color(palette.text_primary));
            rt.DrawTextLayout(
                D2D_POINT_2F { x: rect.x, y: rect.y },
                &layout,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }
}

fn pick_font_family(dwrite: &IDWriteFactory) -> &'static str {
    unsafe {
        let mut collection = None;
        if dwrite.GetSystemFontCollection(&mut collection, false).is_ok() {
            if let Some(col) = collection {
                let mut index = 0u32;
                let mut exists = false.into();
                if col
                    .FindFamilyName(w!("Segoe UI Variable Text"), &mut index, &mut exists)
                    .is_ok()
                    && exists.as_bool()
                {
                    return "Segoe UI Variable Text";
                }
            }
        }
    }
    "Segoe UI"
}

fn color(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

fn fade(mut c: Rgba, alpha: f32) -> Rgba {
    c.a *= alpha;
    c
}

fn tone_color(palette: &Palette, tone: TextTone) -> Rgba {
    match tone {
        TextTone::Primary => palette.text_primary,
        TextTone::Secondary => palette.text_secondary,
        TextTone::Tertiary => palette.text_tertiary,
        TextTone::Accent => palette.accent,
        TextTone::Success => palette.success,
        TextTone::Warning => palette.warning,
        TextTone::Danger => palette.danger,
    }
}

fn d2d_rect(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}

fn fill_rect(rt: &ID2D1HwndRenderTarget, brush: &ID2D1SolidColorBrush, r: Rect, c: Rgba) {
    unsafe {
        brush.SetColor(&color(c));
        rt.FillRectangle(&d2d_rect(r), brush);
    }
}

fn fill_rrect(rt: &ID2D1HwndRenderTarget, brush: &ID2D1SolidColorBrush, r: Rect, rad: f32, c: Rgba) {
    unsafe {
        brush.SetColor(&color(c));
        let rr = D2D1_ROUNDED_RECT {
            rect: d2d_rect(r),
            radiusX: rad,
            radiusY: rad,
        };
        rt.FillRoundedRectangle(&rr, brush);
    }
}

fn stroke_rrect(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    r: Rect,
    rad: f32,
    c: Rgba,
    width: f32,
) {
    unsafe {
        brush.SetColor(&color(c));
        let rr = D2D1_ROUNDED_RECT {
            rect: d2d_rect(Rect::new(r.x + 0.5, r.y + 0.5, (r.w - 1.0).max(0.0), (r.h - 1.0).max(0.0))),
            radiusX: rad,
            radiusY: rad,
        };
        rt.DrawRoundedRectangle(&rr, brush, width, None);
    }
}

fn fill_circle(rt: &ID2D1HwndRenderTarget, brush: &ID2D1SolidColorBrush, cx: f32, cy: f32, r: f32, c: Rgba) {
    unsafe {
        brush.SetColor(&color(c));
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: r,
                radiusY: r,
            },
            brush,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text_aligned(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    fmt: &IDWriteTextFormat,
    text: &str,
    r: Rect,
    c: Rgba,
    center_h: bool,
    center_v: bool,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let _ = fmt.SetTextAlignment(if center_h {
            DWRITE_TEXT_ALIGNMENT_CENTER
        } else {
            DWRITE_TEXT_ALIGNMENT_LEADING
        });
        let _ = fmt.SetParagraphAlignment(if center_v {
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER
        } else {
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR
        });
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        brush.SetColor(&color(c));
        rt.DrawText(&wide, fmt, &d2d_rect(r), brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, Default::default());
    }
}

fn draw_text_ellipsis(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    fmt: &IDWriteTextFormat,
    text: &str,
    r: Rect,
    c: Rgba,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        let _ = fmt.SetTrimming(&trimming, None);
        brush.SetColor(&color(c));
        rt.DrawText(&wide, fmt, &d2d_rect(r), brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, Default::default());
    }
}

fn draw_logo(rt: &ID2D1HwndRenderTarget, brush: &ID2D1SolidColorBrush, rect: Rect, size: f32, palette: &Palette) {
    let bg = if palette.dark {
        Rgba::rgb(0x1E1E1D)
    } else {
        Rgba::rgb(0x181818)
    };
    fill_rrect(rt, brush, rect, size * 0.24, bg);
    stroke_rrect(rt, brush, rect, size * 0.24, Rgba::hex(0xFFFFFF, 0.14), 1.0);
    // Crisp 5-bar Yap sound-wave badge.
    let heights = [0.22f32, 0.44, 0.62, 0.44, 0.22];
    let bar_w = size * 0.08;
    let gap = size * 0.065;
    let total_w = heights.len() as f32 * bar_w + (heights.len() - 1) as f32 * gap;
    let start_x = rect.x + (size - total_w) * 0.5;
    let cy = rect.y + size * 0.5;
    for (i, hf) in heights.iter().enumerate() {
        let bh = size * *hf;
        let bx = start_x + i as f32 * (bar_w + gap);
        fill_rrect(rt, brush, Rect::new(bx, cy - bh * 0.5, bar_w, bh), bar_w * 0.5, Rgba::rgb(0xFCFCFB));
    }
}

fn draw_icon(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    factory: &ID2D1Factory,
    icon: Icon,
    r: Rect,
    c: Rgba,
    spinner_angle: f32,
) {
    let stroke_style = unsafe {
        factory
            .CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    ..Default::default()
                },
                None,
            )
            .ok()
    };
    let line = |x0: f32, y0: f32, x1: f32, y1: f32, w: f32| unsafe {
        brush.SetColor(&color(c));
        rt.DrawLine(
            D2D_POINT_2F { x: r.x + r.w * x0, y: r.y + r.h * y0 },
            D2D_POINT_2F { x: r.x + r.w * x1, y: r.y + r.h * y1 },
            brush,
            w,
            stroke_style.as_ref(),
        );
    };
    let draw_poly = |pts: &[(f32, f32)], closed: bool, fill: bool, w: f32| unsafe {
        let Ok(geo): windows::core::Result<ID2D1PathGeometry> = factory.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = geo.Open() else {
            return;
        };
        if let Some(&(fx, fy)) = pts.first() {
            sink.BeginFigure(
                D2D_POINT_2F { x: r.x + r.w * fx, y: r.y + r.h * fy },
                if fill {
                    windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_FILLED
                } else {
                    D2D1_FIGURE_BEGIN_HOLLOW
                },
            );
            for &(px, py) in &pts[1..] {
                sink.AddLine(D2D_POINT_2F { x: r.x + r.w * px, y: r.y + r.h * py });
            }
            sink.EndFigure(if closed {
                windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
        }
        let _ = sink.Close();
        brush.SetColor(&color(c));
        if fill {
            rt.FillGeometry(&geo, brush, None);
        } else {
            rt.DrawGeometry(&geo, brush, w, stroke_style.as_ref());
        }
    };

    match icon {
        Icon::Search => {
            unsafe {
                brush.SetColor(&color(c));
                rt.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: r.x + r.w * 0.42, y: r.y + r.h * 0.42 },
                        radiusX: r.w * 0.28,
                        radiusY: r.h * 0.28,
                    },
                    brush,
                    1.4,
                    stroke_style.as_ref(),
                );
            }
            line(0.64, 0.64, 0.90, 0.90, 1.5);
        }
        Icon::Close | Icon::Disable => {
            line(0.22, 0.22, 0.78, 0.78, 1.5);
            line(0.78, 0.22, 0.22, 0.78, 1.5);
        }
        Icon::Check => {
            draw_poly(&[(0.18, 0.54), (0.42, 0.78), (0.84, 0.26)], false, false, 1.7);
        }
        Icon::Copy => {
            stroke_rrect(rt, brush, Rect::new(r.x + r.w * 0.34, r.y + r.h * 0.16, r.w * 0.48, r.h * 0.56), 1.5, c, 1.3);
            fill_rrect(rt, brush, Rect::new(r.x + r.w * 0.16, r.y + r.h * 0.34, r.w * 0.48, r.h * 0.52), 1.5, Rgba::hex(0, 0.0));
            stroke_rrect(rt, brush, Rect::new(r.x + r.w * 0.16, r.y + r.h * 0.34, r.w * 0.48, r.h * 0.52), 1.5, c, 1.3);
        }
        Icon::Play => {
            draw_poly(&[(0.28, 0.18), (0.82, 0.50), (0.28, 0.82)], true, true, 1.0);
        }
        Icon::Stop => {
            fill_rrect(rt, brush, Rect::new(r.x + r.w * 0.22, r.y + r.h * 0.22, r.w * 0.56, r.h * 0.56), 1.5, c);
        }
        Icon::More => {
            for fx in [0.20, 0.50, 0.80] {
                fill_circle(rt, brush, r.x + r.w * fx, r.y + r.h * 0.5, 1.4, c);
            }
        }
        Icon::ChevronDown => {
            draw_poly(&[(0.20, 0.36), (0.50, 0.68), (0.80, 0.36)], false, false, 1.5);
        }
        Icon::Refresh | Icon::Reset => {
            draw_arc(rt, brush, factory, r, 0.4, 5.2, c, 1.5, stroke_style.as_ref());
            draw_poly(&[(0.72, 0.14), (0.86, 0.34), (0.62, 0.36)], false, false, 1.4);
        }
        Icon::Spinner => {
            draw_arc(rt, brush, factory, r, spinner_angle, 4.3, c, 2.0, stroke_style.as_ref());
        }
        Icon::Mic => {
            stroke_rrect(rt, brush, Rect::new(r.x + r.w * 0.34, r.y + r.h * 0.10, r.w * 0.32, r.h * 0.50), 3.0, c, 1.4);
            line(0.50, 0.72, 0.50, 0.90, 1.4);
            line(0.32, 0.90, 0.68, 0.90, 1.4);
        }
        Icon::MicOk => {
            fill_circle(rt, brush, r.x + r.w * 0.5, r.y + r.h * 0.5, r.w * 0.44, Rgba::hex(0x6CCB5F, 0.18));
            draw_poly(&[(0.26, 0.52), (0.45, 0.70), (0.76, 0.34)], false, false, 1.7);
        }
        Icon::Warning => {
            draw_poly(&[(0.50, 0.14), (0.88, 0.84), (0.12, 0.84)], true, false, 1.5);
            line(0.50, 0.38, 0.50, 0.60, 1.5);
            fill_circle(rt, brush, r.x + r.w * 0.50, r.y + r.h * 0.72, 1.1, c);
        }
        Icon::External => {
            line(0.28, 0.72, 0.74, 0.26, 1.4);
            draw_poly(&[(0.42, 0.24), (0.76, 0.24), (0.76, 0.58)], false, false, 1.4);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_arc(
    rt: &ID2D1HwndRenderTarget,
    brush: &ID2D1SolidColorBrush,
    factory: &ID2D1Factory,
    r: Rect,
    start: f32,
    sweep: f32,
    c: Rgba,
    width: f32,
    style: Option<&windows::Win32::Graphics::Direct2D::ID2D1StrokeStyle>,
) {
    let cx = r.x + r.w * 0.5;
    let cy = r.y + r.h * 0.5;
    let rad = r.w.min(r.h) * 0.38;
    let steps = 16;
    unsafe {
        let Ok(geo): windows::core::Result<ID2D1PathGeometry> = factory.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = geo.Open() else {
            return;
        };
        for i in 0..=steps {
            let a = start + sweep * (i as f32 / steps as f32);
            let pt = D2D_POINT_2F {
                x: cx + a.cos() * rad,
                y: cy + a.sin() * rad,
            };
            if i == 0 {
                sink.BeginFigure(pt, D2D1_FIGURE_BEGIN_HOLLOW);
            } else {
                sink.AddLine(pt);
            }
        }
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        let _ = sink.Close();
        brush.SetColor(&color(c));
        rt.DrawGeometry(&geo, brush, width, style);
    }
}

// Keep unused imports quiet if API flags vary.
#[allow(dead_code)]
fn _unused_check(_: PCWSTR, _: &dyn AsRef<str>) {}
