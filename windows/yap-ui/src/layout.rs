//! Pure-Rust DIP layout engine for Onboarding and Main (History, Models, Settings, About).
//!
//! One layout pass drives rendering, hit-testing, scrolling, and the COM UI Automation tree so
//! bounding rectangles, AutomationIds, names, and tab visibility can never drift apart.

use std::ops::Range;

use crate::proto::{model_status, IpcModel, ShortcutBinding, CLOUD_MODEL_ID};
use crate::state::{AppState, ConfirmAction, HistoryRow, ShortcutSlot, Tab};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn intersect(&self, other: &Rect) -> Option<Rect> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = (self.x + self.w).min(other.x + other.w);
        let y1 = (self.y + self.h).min(other.y + other.h);
        if x1 > x0 && y1 > y0 {
            Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Mic,
    MicOk,
    Warning,
    Search,
    Close,
    Copy,
    Check,
    Play,
    Stop,
    More,
    Refresh,
    ChevronDown,
    Reset,
    Disable,
    Spinner,
    External,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    SelectTab(Tab),
    ClearSearch,
    SelectHistory(String),
    CopyHistory(String),
    TogglePlay { entry_id: String, path: String, is_playing: bool },
    OpenHistoryMenu(String),
    SelectModel(String),
    DownloadModel { id: String, select_when_ready: bool },
    CancelModel(String),
    OpenModelMenu(String),
    ToggleCleanup,
    CancelCleanup,
    DeleteCleanupPrompt,
    OpenFallbackMenu,
    CaptureShortcut(ShortcutSlot),
    ResetShortcut(ShortcutSlot),
    ClearShortcut(ShortcutSlot),
    OpenMicMenu,
    RefreshDevices,
    ToggleMute,
    ToggleSounds,
    ToggleSmartContext,
    ToggleAutostart,
    ToggleConfirmDelete,
    CheckUpdates,
    InstallUpdate,
    OpenUrl(String),
    OnboardingOpenSettings,
    OnboardingGetStarted,
    ConfirmCancel,
    ConfirmPrimary,
    ConfirmToggleDontAsk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKind {
    Group,
    Text,
    TabItem,
    Button,
    Toggle,
    ComboBox,
    List,
    ListItem,
    Edit,
    ProgressBar,
}

#[derive(Debug, Clone)]
pub enum DrawKind {
    None,
    Logo { size: f32 },
    Card { radius: f32, accented: bool },
    Divider,
    TabButton { label: String, selected: bool },
    Text {
        text: String,
        size: f32,
        bold: bool,
        tone: TextTone,
        center: bool,
    },
    Keycap { text: String },
    Button {
        label: String,
        style: ButtonStyle,
        icon: Option<Icon>,
    },
    IconButton {
        icon: Icon,
        tone: TextTone,
    },
    ToggleSwitch {
        on: bool,
    },
    ComboBox {
        label: String,
    },
    ProgressBar {
        fraction: f32,
        preparing: bool,
    },
    Badge {
        text: String,
    },
    StatusIcon {
        icon: Icon,
        tone: TextTone,
    },
    HistoryEntryCard {
        time: String,
        text: String,
        byte_ranges: Vec<Range<usize>>,
        selected: bool,
        has_audio: bool,
        is_playing: bool,
        is_copied: bool,
    },
    EditFrame {
        multiline: bool,
        placeholder: String,
        show_clear: bool,
    },
    ModalScrim,
    ModalCard,
    Checkbox {
        checked: bool,
        label: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextTone {
    Primary,
    Secondary,
    Tertiary,
    Accent,
    Success,
    Warning,
    Danger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    Default,
    Accent,
    Danger,
    Subtle,
    Link,
}

#[derive(Debug, Clone)]
pub struct UiNode {
    pub id: String,
    pub kind: ControlKind,
    pub automation_id: Option<String>,
    pub automation_name: Option<String>,
    pub rect: Rect,
    pub clip: Option<Rect>,
    pub enabled: bool,
    pub selected: bool,
    pub toggle_on: Option<bool>,
    pub action: Option<Action>,
    pub draw: DrawKind,
    pub focusable: bool,
    pub parent_index: Option<usize>,
}

impl UiNode {
    fn plain(id: impl Into<String>, rect: Rect, draw: DrawKind) -> Self {
        Self {
            id: id.into(),
            kind: ControlKind::Group,
            automation_id: None,
            automation_name: None,
            rect,
            clip: None,
            enabled: true,
            selected: false,
            toggle_on: None,
            action: None,
            draw,
            focusable: false,
            parent_index: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Scene {
    pub width: f32,
    pub height: f32,
    pub nodes: Vec<UiNode>,
    pub scroll_viewport: Option<Rect>,
    pub content_height: f32,
    pub max_scroll_y: f32,
    pub edit_rect: Option<Rect>,
    pub edit_multiline: bool,
    pub scrollbar_track: Option<Rect>,
    pub scrollbar_thumb: Option<Rect>,
}

impl Scene {
    /// Returns the topmost interactive node at `(x, y)` respecting scroll clipping and modals.
    pub fn hit_test(&self, x: f32, y: f32, modal_open: bool) -> Option<&UiNode> {
        self.nodes.iter().rev().find(|n| {
            if !n.enabled || n.action.is_none() {
                return false;
            }
            if modal_open && !n.id.starts_with("modal:") {
                return false;
            }
            if let Some(clip) = &n.clip {
                if !clip.contains(x, y) {
                    return false;
                }
            }
            n.rect.contains(x, y)
        })
    }

    pub fn node_by_id(&self, id: &str) -> Option<&UiNode> {
        self.nodes.iter().find(|n| n.id == id)
    }
}

/// Rough single-line wrapped height estimate in DIPs for History transcript rows.
pub fn estimate_text_height(text: &str, width_dip: f32, line_height: f32) -> f32 {
    let chars_per_line = (width_dip / 6.9).floor().max(12.0) as usize;
    let mut lines = 0usize;
    for paragraph in text.split('\n') {
        let len = paragraph.chars().count().max(1);
        lines += len.div_ceil(chars_per_line);
    }
    (lines.max(1) as f32) * line_height
}

pub fn build_onboarding(state: &AppState, width: f32, height: f32) -> Scene {
    let mut s = Scene {
        width,
        height,
        ..Default::default()
    };
    let pad = 28.0;
    let inner_w = (width - pad * 2.0).max(200.0);
    let mut y = 20.0;

    let logo_size = 64.0;
    s.nodes.push(UiNode::plain(
        "ob:logo",
        Rect::new((width - logo_size) * 0.5, y, logo_size, logo_size),
        DrawKind::Logo { size: logo_size },
    ));
    y += logo_size + 12.0;

    s.nodes.push(text_node(
        "ob:title",
        Rect::new(pad, y, inner_w, 30.0),
        "Welcome to Yap",
        22.0,
        true,
        TextTone::Primary,
        true,
        None,
    ));
    y += 34.0;

    let ptt_label = state
        .snapshot
        .config
        .push_to_talk
        .as_ref()
        .map(ShortcutBinding::display_string)
        .unwrap_or_else(|| "Disabled".into());
    let hf_label = state
        .snapshot
        .config
        .hands_free
        .as_ref()
        .map(ShortcutBinding::display_string)
        .unwrap_or_else(|| "Disabled".into());

    let subtitle = format!("Hold {ptt_label} anywhere to dictate, release to paste.");
    s.nodes.push(text_node(
        "ob:subtitle",
        Rect::new(pad, y, inner_w, 24.0),
        &subtitle,
        13.5,
        false,
        TextTone::Secondary,
        true,
        None,
    ));
    y += 38.0;

    // Two shortcut cards side-by-side.
    let gap = 10.0;
    let card_w = (inner_w - gap) * 0.5;
    let card_h = 88.0;
    for (idx, (title, key, hint)) in [
        ("Push to talk", ptt_label.as_str(), "Hold while speaking"),
        ("Hands-free", hf_label.as_str(), "Tap to toggle or lock in"),
    ]
    .into_iter()
    .enumerate()
    {
        let cx = pad + idx as f32 * (card_w + gap);
        s.nodes.push(UiNode::plain(
            format!("ob:sc_card_{idx}"),
            Rect::new(cx, y, card_w, card_h),
            DrawKind::Card {
                radius: 10.0,
                accented: false,
            },
        ));
        s.nodes.push(text_node(
            format!("ob:sc_t_{idx}"),
            Rect::new(cx + 14.0, y + 10.0, card_w - 28.0, 18.0),
            title,
            12.0,
            false,
            TextTone::Secondary,
            false,
            None,
        ));
        s.nodes.push(UiNode::plain(
            format!("ob:sc_k_{idx}"),
            Rect::new(cx + 14.0, y + 32.0, (card_w - 28.0).min(126.0), 26.0),
            DrawKind::Keycap {
                text: key.to_string(),
            },
        ));
        s.nodes.push(text_node(
            format!("ob:sc_h_{idx}"),
            Rect::new(cx + 14.0, y + 63.0, card_w - 28.0, 16.0),
            hint,
            11.5,
            false,
            TextTone::Tertiary,
            false,
            None,
        ));
    }
    y += card_h + 14.0;

    // Microphone card.
    let mic_h = 62.0;
    s.nodes.push(UiNode::plain(
        "ob:mic_card",
        Rect::new(pad, y, inner_w, mic_h),
        DrawKind::Card {
            radius: 10.0,
            accented: false,
        },
    ));
    let devices = &state.snapshot.devices;
    let (mic_icon, mic_tone, mic_label) = if !state.has_state {
        (Icon::Mic, TextTone::Secondary, "Looking for a microphone…".to_string())
    } else if devices.is_empty() {
        (Icon::Warning, TextTone::Warning, "No microphone found".to_string())
    } else {
        let active = state
            .snapshot
            .config
            .selected_mic_id
            .as_deref()
            .and_then(|id| devices.iter().find(|d| d.id == id))
            .or_else(|| devices.iter().find(|d| d.is_default))
            .or_else(|| devices.first())
            .unwrap();
        (Icon::MicOk, TextTone::Success, active.name.clone())
    };
    s.nodes.push(UiNode::plain(
        "ob:mic_icon",
        Rect::new(pad + 14.0, y + 21.0, 20.0, 20.0),
        DrawKind::StatusIcon {
            icon: mic_icon,
            tone: mic_tone,
        },
    ));
    s.nodes.push(text_node(
        "ob:mic_name",
        Rect::new(pad + 42.0, y + 12.0, inner_w - 92.0, 20.0),
        &mic_label,
        13.0,
        false,
        TextTone::Primary,
        false,
        None,
    ));
    s.nodes.push(button_node(
        "ob:mic_privacy",
        "ob:mic_privacy",
        "Microphone Privacy…",
        Rect::new(pad + 42.0, y + 34.0, 148.0, 20.0),
        "Microphone Privacy…",
        ButtonStyle::Link,
        None,
        Action::OpenUrl("ms-settings:privacy-microphone".into()),
    ));
    s.nodes.push(icon_button_node(
        "ob:mic_refresh",
        "Refresh microphones",
        Rect::new(pad + inner_w - 44.0, y + 15.0, 32.0, 32.0),
        Icon::Refresh,
        TextTone::Secondary,
        Action::RefreshDevices,
    ));
    y += mic_h + 16.0;

    // Dictation sandbox.
    s.nodes.push(text_node(
        "ob:sandbox_label",
        Rect::new(pad, y, inner_w, 22.0),
        "Try dictating right here",
        13.5,
        true,
        TextTone::Primary,
        false,
        None,
    ));
    y += 28.0;

    let footer_h = 66.0;
    let sandbox_h = (height - footer_h - y - 16.0).clamp(96.0, 160.0);
    let sandbox_rect = Rect::new(pad, y, inner_w, sandbox_h);
    s.nodes.push(UiNode {
        id: "ob:sandbox".into(),
        kind: ControlKind::Edit,
        automation_id: Some("OnboardingSandbox".into()),
        automation_name: Some("Try dictating right here".into()),
        rect: sandbox_rect,
        clip: None,
        enabled: true,
        selected: false,
        toggle_on: None,
        action: None,
        draw: DrawKind::EditFrame {
            multiline: true,
            placeholder: format!("Click here, hold {ptt_label}, speak, and release to test Yap…"),
            show_clear: false,
        },
        focusable: true,
        parent_index: None,
    });
    s.edit_rect = Some(Rect::new(
        sandbox_rect.x + 10.0,
        sandbox_rect.y + 8.0,
        sandbox_rect.w - 20.0,
        sandbox_rect.h - 16.0,
    ));
    s.edit_multiline = true;

    // Footer bar.
    let fy = height - footer_h;
    s.nodes.push(UiNode::plain(
        "ob:divider",
        Rect::new(0.0, fy, width, 1.0),
        DrawKind::Divider,
    ));
    s.nodes.push(button_node(
        "ob:open_settings",
        "OnboardingOpenSettings",
        "Open Settings",
        Rect::new(pad, fy + 16.0, 128.0, 34.0),
        "Open Settings",
        ButtonStyle::Default,
        None,
        Action::OnboardingOpenSettings,
    ));
    s.nodes.push(button_node(
        "ob:get_started",
        "OnboardingGetStarted",
        "Get Started",
        Rect::new(width - pad - 122.0, fy + 16.0, 122.0, 34.0),
        "Get Started",
        ButtonStyle::Accent,
        None,
        Action::OnboardingGetStarted,
    ));
    s
}

pub fn build_main(state: &AppState, width: f32, height: f32) -> Scene {
    let mut s = Scene {
        width,
        height,
        ..Default::default()
    };
    let pad = 20.0;
    let inner_w = (width - pad * 2.0).max(220.0);

    // Top segmented navigation bar.
    let nav_y = 12.0;
    let nav_h = 34.0;
    let tabs = [
        (Tab::History, "NavHistory", "History"),
        (Tab::Models, "NavModels", "Models"),
        (Tab::Settings, "NavSettings", "Settings"),
        (Tab::About, "NavAbout", "About"),
    ];
    let mut tx = pad;
    for (tab, aid, label) in tabs {
        let tw = (label.len() as f32 * 8.2 + 26.0).max(68.0);
        s.nodes.push(UiNode {
            id: format!("nav:{}", tab.name()),
            kind: ControlKind::TabItem,
            automation_id: Some(aid.into()),
            automation_name: Some(label.into()),
            rect: Rect::new(tx, nav_y, tw, nav_h),
            clip: None,
            enabled: true,
            selected: state.active_tab == tab,
            toggle_on: None,
            action: Some(Action::SelectTab(tab)),
            draw: DrawKind::TabButton {
                label: label.into(),
                selected: state.active_tab == tab,
            },
            focusable: true,
            parent_index: None,
        });
        tx += tw + 6.0;
    }

    let body_top = nav_y + nav_h + 10.0;
    s.nodes.push(UiNode::plain(
        "nav:divider",
        Rect::new(0.0, body_top - 4.0, width, 1.0),
        DrawKind::Divider,
    ));

    match state.active_tab {
        Tab::History => build_history_tab(&mut s, state, pad, inner_w, body_top + 8.0, height - 16.0),
        Tab::Models => build_models_tab(&mut s, state, pad, inner_w, body_top + 10.0, height - 14.0),
        Tab::Settings => build_settings_tab(&mut s, state, pad, inner_w, body_top + 10.0, height - 14.0),
        Tab::About => build_about_tab(&mut s, state, pad, inner_w, body_top + 12.0, height - 16.0),
    }

    if let Some(confirm) = &state.confirm {
        build_confirm_modal(&mut s, state, confirm, width, height);
    }

    s
}

fn build_history_tab(
    s: &mut Scene,
    state: &AppState,
    pad: f32,
    inner_w: f32,
    top: f32,
    bottom: f32,
) {
    // Search box (real child EDIT overlaid inside Fluent rounded frame).
    let search_h = 36.0;
    let search_rect = Rect::new(pad, top, inner_w, search_h);
    let has_query = !state.search_query.is_empty();
    s.nodes.push(UiNode {
        id: "history:search".into(),
        kind: ControlKind::Edit,
        automation_id: Some("HistorySearchBox".into()),
        automation_name: Some("Search transcriptions".into()),
        rect: search_rect,
        clip: None,
        enabled: true,
        selected: false,
        toggle_on: None,
        action: None,
        draw: DrawKind::EditFrame {
            multiline: false,
            placeholder: "Search transcriptions".into(),
            show_clear: has_query,
        },
        focusable: true,
        parent_index: None,
    });
    if has_query {
        s.nodes.push(icon_button_node(
            "history:clear_search",
            "Clear search",
            Rect::new(search_rect.x + search_rect.w - 30.0, search_rect.y + 5.0, 24.0, 26.0),
            Icon::Close,
            TextTone::Secondary,
            Action::ClearSearch,
        ));
    }
    let right_pad = if has_query { 34.0 } else { 10.0 };
    s.edit_rect = Some(Rect::new(
        search_rect.x + 34.0,
        search_rect.y + 8.0,
        (search_rect.w - 34.0 - right_pad).max(60.0),
        20.0,
    ));
    s.edit_multiline = false;

    let list_top = top + search_h + 12.0;
    let viewport = Rect::new(pad, list_top, inner_w, (bottom - list_top).max(60.0));
    s.scroll_viewport = Some(viewport);

    let list_idx = s.nodes.len();
    s.nodes.push(UiNode {
        id: "history:list".into(),
        kind: ControlKind::List,
        automation_id: Some("HistoryList".into()),
        automation_name: Some("Transcriptions".into()),
        rect: viewport,
        clip: Some(viewport),
        enabled: true,
        selected: false,
        toggle_on: None,
        action: None,
        draw: DrawKind::None,
        focusable: false,
        parent_index: None,
    });

    if state.rows.is_empty() {
        let cy = viewport.y + (viewport.h * 0.36).max(24.0);
        s.nodes.push(text_node(
            "history:empty_title",
            Rect::new(viewport.x + 20.0, cy, viewport.w - 40.0, 26.0),
            state.empty_title(),
            16.0,
            true,
            TextTone::Primary,
            true,
            Some("HistoryEmptyTitle"),
        ));
        s.nodes.push(text_node(
            "history:empty_hint",
            Rect::new(viewport.x + 24.0, cy + 30.0, viewport.w - 48.0, 22.0),
            &state.empty_hint(),
            13.0,
            false,
            TextTone::Secondary,
            true,
            None,
        ));
        return;
    }

    let scrollbar_gutter = 10.0;
    let row_w = (viewport.w - scrollbar_gutter).max(160.0);
    let mut y = 0.0;
    let text_w = (row_w - 178.0).max(100.0);

    for (row_i, row) in state.rows.iter().enumerate() {
        match row {
            HistoryRow::Header { title, is_first } => {
                if !is_first {
                    y += 10.0;
                }
                let h = 24.0;
                let ry = viewport.y + y - state.scroll_y;
                if ry + h >= viewport.y - 20.0 && ry <= viewport.y + viewport.h + 20.0 {
                    let mut n = text_node(
                        format!("history:hdr:{row_i}"),
                        Rect::new(viewport.x + 4.0, ry, row_w - 8.0, h),
                        title,
                        12.0,
                        true,
                        TextTone::Secondary,
                        false,
                        None,
                    );
                    n.clip = Some(viewport);
                    n.parent_index = Some(list_idx);
                    s.nodes.push(n);
                }
                y += h + 4.0;
            }
            HistoryRow::Entry {
                entry_id,
                time_string,
                text,
                has_audio,
                audio_path,
                byte_ranges,
                is_playing,
                is_copied,
                ..
            } => {
                let text_h = estimate_text_height(text, text_w, 19.0);
                let h = (text_h + 20.0).max(46.0);
                let ry = viewport.y + y - state.scroll_y;
                let selected = state.selected_history_id.as_deref() == Some(entry_id.as_str());
                let card_rect = Rect::new(viewport.x, ry, row_w, h);
                // Keep all transcript rows in the UIA/layout tree only when reasonably sized,
                // or always for small histories so off-screen items stay discoverable by UIA.
                let emit_node = state.rows.len() <= 120
                    || (ry + h >= viewport.y - 80.0 && ry <= viewport.y + viewport.h + 80.0);
                if emit_node {
                    let item_node = UiNode {
                        id: format!("history:row:{entry_id}"),
                        kind: ControlKind::ListItem,
                        automation_id: None,
                        automation_name: Some(row.uia_name()),
                        rect: card_rect,
                        clip: Some(viewport),
                        enabled: true,
                        selected,
                        toggle_on: None,
                        action: Some(Action::SelectHistory(entry_id.clone())),
                        draw: DrawKind::HistoryEntryCard {
                            time: time_string.clone(),
                            text: text.clone(),
                            byte_ranges: byte_ranges.clone(),
                            selected,
                            has_audio: *has_audio,
                            is_playing: *is_playing,
                            is_copied: *is_copied,
                        },
                        focusable: true,
                        parent_index: Some(list_idx),
                    };
                    s.nodes.push(item_node);

                    // Action buttons on right side (only when visible inside viewport).
                    if ry + h >= viewport.y && ry <= viewport.y + viewport.h {
                        let by = ry + (h - 28.0) * 0.5;
                        let mut bx = card_rect.x + card_rect.w - 34.0;
                        let mut more = icon_button_node(
                            format!("history:more:{entry_id}"),
                            "More options",
                            Rect::new(bx, by, 28.0, 28.0),
                            Icon::More,
                            TextTone::Secondary,
                            Action::OpenHistoryMenu(entry_id.clone()),
                        );
                        more.clip = Some(viewport);
                        s.nodes.push(more);
                        bx -= 30.0;

                        let mut copy = icon_button_node(
                            format!("history:copy:{entry_id}"),
                            if *is_copied { "Copied" } else { "Copy" },
                            Rect::new(bx, by, 28.0, 28.0),
                            if *is_copied { Icon::Check } else { Icon::Copy },
                            if *is_copied {
                                TextTone::Success
                            } else {
                                TextTone::Secondary
                            },
                            Action::CopyHistory(entry_id.clone()),
                        );
                        copy.clip = Some(viewport);
                        s.nodes.push(copy);

                        if *has_audio {
                            bx -= 30.0;
                            let mut play = icon_button_node(
                                format!("history:play:{entry_id}"),
                                if *is_playing {
                                    "Stop playback"
                                } else {
                                    "Play recording"
                                },
                                Rect::new(bx, by, 28.0, 28.0),
                                if *is_playing { Icon::Stop } else { Icon::Play },
                                if *is_playing {
                                    TextTone::Accent
                                } else {
                                    TextTone::Secondary
                                },
                                Action::TogglePlay {
                                    entry_id: entry_id.clone(),
                                    path: audio_path.clone(),
                                    is_playing: *is_playing,
                                },
                            );
                            play.clip = Some(viewport);
                            s.nodes.push(play);
                        }
                    }
                }
                y += h + 6.0;
            }
        }
    }

    finalize_scroll(s, viewport, y + 6.0, state.scroll_y);
}

fn build_models_tab(
    s: &mut Scene,
    state: &AppState,
    pad: f32,
    inner_w: f32,
    top: f32,
    bottom: f32,
) {
    let viewport = Rect::new(pad, top, inner_w, (bottom - top).max(80.0));
    s.scroll_viewport = Some(viewport);
    let row_w = (viewport.w - 10.0).max(200.0);
    let mut y = 0.0;

    let section = |s: &mut Scene, id: &str, text: &str, y: &mut f32, scroll_y: f32| {
        let mut n = text_node(
            id,
            Rect::new(viewport.x + 2.0, viewport.y + *y - scroll_y, row_w - 4.0, 22.0),
            text,
            13.0,
            true,
            TextTone::Secondary,
            false,
            None,
        );
        n.clip = Some(viewport);
        s.nodes.push(n);
        *y += 26.0;
    };

    section(s, "models:hdr_asr", "Transcription model", &mut y, state.scroll_y);

    // Yap Cloud + all on-device models.
    let cloud_selected = state.snapshot.config.uses_cloud();
    push_model_row(s, viewport, row_w, &mut y, state.scroll_y, CLOUD_MODEL_ID, None, cloud_selected);
    for model in &state.snapshot.models {
        let selected = state.snapshot.config.transcription_model == model.id;
        push_model_row(s, viewport, row_w, &mut y, state.scroll_y, &model.id, Some(model), selected);
    }

    y += 10.0;
    section(s, "models:hdr_cleanup", "Transcript cleanup", &mut y, state.scroll_y);
    let downloading = state.snapshot.cleanup_state == model_status::DOWNLOADING;
    let downloaded = state.snapshot.cleanup_state == model_status::DOWNLOADED;
    let has_error = state.snapshot.cleanup_state == model_status::FAILED
        || (!downloading && state.snapshot.cleanup_error.as_deref().is_some_and(|e| !e.is_empty()));
    let pct = state.snapshot.cleanup_progress.clamp(0.0, 1.0) as f32;
    let cleanup_desc = if downloading {
        format!("Downloading… {:.0}%", (pct * 100.0).floor())
    } else if has_error {
        state
            .snapshot
            .cleanup_error
            .clone()
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| "Download failed. Turn it on to try again.".into())
    } else if downloaded {
        "Removes English fillers and applies spoken corrections on this PC.".into()
    } else {
        "Removes English fillers and applies spoken corrections on this PC. One-time 27 MB download.".into()
    };

    let ch = if downloading { 100.0 } else { 76.0 };
    let cy = viewport.y + y - state.scroll_y;
    let mut card = UiNode::plain(
        "models:cleanup_card",
        Rect::new(viewport.x, cy, row_w, ch),
        DrawKind::Card {
            radius: 10.0,
            accented: false,
        },
    );
    card.clip = Some(viewport);
    s.nodes.push(card);

    let mut title = text_node(
        "models:cleanup_title",
        Rect::new(viewport.x + 14.0, cy + 11.0, row_w - 110.0, 20.0),
        "Clean up dictation",
        13.5,
        true,
        TextTone::Primary,
        false,
        None,
    );
    title.clip = Some(viewport);
    s.nodes.push(title);

    let mut desc = text_node(
        "models:cleanup_desc",
        Rect::new(viewport.x + 14.0, cy + 33.0, row_w - 130.0, 34.0),
        &cleanup_desc,
        12.0,
        false,
        if has_error {
            TextTone::Danger
        } else {
            TextTone::Secondary
        },
        false,
        None,
    );
    desc.clip = Some(viewport);
    s.nodes.push(desc);

    let is_on = state.snapshot.config.cleanup_enabled || downloading;
    let mut toggle = toggle_node(
        "models:cleanup_toggle",
        "ModelsCleanupToggle",
        "Clean up dictation",
        Rect::new(viewport.x + row_w - 58.0, cy + 16.0, 44.0, 24.0),
        is_on,
        !downloading,
        Action::ToggleCleanup,
    );
    toggle.clip = Some(viewport);
    s.nodes.push(toggle);

    if downloading {
        let mut bar = UiNode::plain(
            "models:cleanup_bar",
            Rect::new(viewport.x + 14.0, cy + 68.0, row_w - 110.0, 6.0),
            DrawKind::ProgressBar {
                fraction: pct,
                preparing: false,
            },
        );
        bar.clip = Some(viewport);
        s.nodes.push(bar);
        let mut cancel = button_node(
            "models:cleanup_cancel",
            "models:cleanup_cancel",
            "Cancel",
            Rect::new(viewport.x + row_w - 82.0, cy + 58.0, 68.0, 26.0),
            "Cancel cleanup download",
            ButtonStyle::Subtle,
            None,
            Action::CancelCleanup,
        );
        cancel.clip = Some(viewport);
        s.nodes.push(cancel);
    } else if downloaded {
        let mut del = icon_button_node(
            "models:cleanup_delete",
            "Delete cleanup model",
            Rect::new(viewport.x + row_w - 94.0, cy + 14.0, 28.0, 28.0),
            Icon::Close,
            TextTone::Secondary,
            Action::DeleteCleanupPrompt,
        );
        del.clip = Some(viewport);
        s.nodes.push(del);
    }
    y += ch + 14.0;

    // Offline fallback card.
    section(s, "models:hdr_fallback", "Offline fallback", &mut y, state.scroll_y);
    let fy = viewport.y + y - state.scroll_y;
    let fh = 68.0;
    let mut fcard = UiNode::plain(
        "models:fallback_card",
        Rect::new(viewport.x, fy, row_w, fh),
        DrawKind::Card {
            radius: 10.0,
            accented: false,
        },
    );
    fcard.clip = Some(viewport);
    s.nodes.push(fcard);

    let fallback_label = fallback_display(state);
    let fallback_desc = if !state.snapshot.config.uses_cloud() {
        "Only applies to Yap Cloud. On-device models already work offline."
    } else if state.snapshot.models.iter().any(IpcModel::is_downloaded) {
        "Used when Yap Cloud can’t be reached."
    } else {
        "Download a model above to keep dictating offline."
    };

    let mut ft = text_node(
        "models:fallback_title",
        Rect::new(viewport.x + 14.0, fy + 11.0, row_w - 220.0, 20.0),
        "When offline, use",
        13.5,
        true,
        TextTone::Primary,
        false,
        None,
    );
    ft.clip = Some(viewport);
    s.nodes.push(ft);
    let mut fd = text_node(
        "models:fallback_desc",
        Rect::new(viewport.x + 14.0, fy + 34.0, row_w - 230.0, 22.0),
        fallback_desc,
        12.0,
        false,
        TextTone::Secondary,
        false,
        None,
    );
    fd.clip = Some(viewport);
    s.nodes.push(fd);
    let mut combo = UiNode {
        id: "models:fallback_combo".into(),
        kind: ControlKind::ComboBox,
        automation_id: Some("OfflineFallbackCombo".into()),
        automation_name: Some("When offline, use".into()),
        rect: Rect::new(viewport.x + row_w - 208.0, fy + 18.0, 194.0, 32.0),
        clip: Some(viewport),
        enabled: state.snapshot.config.uses_cloud(),
        selected: false,
        toggle_on: None,
        action: Some(Action::OpenFallbackMenu),
        draw: DrawKind::ComboBox {
            label: fallback_label,
        },
        focusable: true,
        parent_index: None,
    };
    combo.clip = Some(viewport);
    s.nodes.push(combo);
    y += fh + 28.0;

    finalize_scroll(s, viewport, y, state.scroll_y);
}

#[allow(clippy::too_many_arguments)]
fn push_model_row(
    s: &mut Scene,
    viewport: Rect,
    row_w: f32,
    y: &mut f32,
    scroll_y: f32,
    id: &str,
    model: Option<&IpcModel>,
    selected: bool,
) {
    let is_busy = model.is_some_and(IpcModel::is_busy);
    let is_preparing = model.is_some_and(|m| m.status == model_status::PREPARING);
    let is_ready = model.is_none_or(IpcModel::is_downloaded);
    let has_err = model.is_some_and(|m| {
        m.status == model_status::FAILED
            || (!m.is_busy() && m.error.as_deref().is_some_and(|e| !e.is_empty()))
    });
    let h = if is_busy || has_err { 90.0 } else { 68.0 };
    let ry = viewport.y + *y - scroll_y;
    let name = model.map_or("Yap Cloud", |m| m.name.as_str());
    let tagline = model.map_or("Fast · Free · Needs internet", |m| m.tagline.as_str());
    let accessible = if selected {
        format!("{name}, in use")
    } else if is_ready {
        format!("Use {name}")
    } else {
        format!("Download and use {name}")
    };
    let row_action = if is_ready {
        Action::SelectModel(id.to_string())
    } else if is_busy {
        Action::CancelModel(id.to_string())
    } else {
        Action::DownloadModel {
            id: id.to_string(),
            select_when_ready: true,
        }
    };

    let mut card = UiNode {
        id: format!("model:{id}"),
        kind: ControlKind::Button,
        automation_id: Some(id.to_string()),
        automation_name: Some(accessible),
        rect: Rect::new(viewport.x, ry, row_w, h),
        clip: Some(viewport),
        enabled: true,
        selected,
        toggle_on: None,
        action: Some(row_action),
        draw: DrawKind::Card {
            radius: 10.0,
            accented: selected,
        },
        focusable: true,
        parent_index: None,
    };
    card.clip = Some(viewport);
    s.nodes.push(card);

    let mut nt = text_node(
        format!("model:name:{id}"),
        Rect::new(viewport.x + 14.0, ry + 10.0, 220.0, 20.0),
        name,
        13.5,
        true,
        TextTone::Primary,
        false,
        None,
    );
    nt.clip = Some(viewport);
    s.nodes.push(nt);

    if model.is_some_and(|m| m.recommended) {
        let mut badge = UiNode::plain(
            format!("model:badge:{id}"),
            Rect::new(viewport.x + 14.0 + name.len() as f32 * 7.6 + 8.0, ry + 11.0, 88.0, 18.0),
            DrawKind::Badge {
                text: "Recommended".into(),
            },
        );
        badge.clip = Some(viewport);
        s.nodes.push(badge);
    }

    let mut tg = text_node(
        format!("model:tag:{id}"),
        Rect::new(viewport.x + 14.0, ry + 32.0, row_w - 160.0, 18.0),
        tagline,
        12.0,
        false,
        TextTone::Secondary,
        false,
        None,
    );
    tg.clip = Some(viewport);
    s.nodes.push(tg);

    if let Some(m) = model {
        let details = [m.size_label.as_str(), m.languages.as_str(), m.license.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        if !is_busy && !has_err {
            let mut dt = text_node(
                format!("model:det:{id}"),
                Rect::new(viewport.x + 14.0, ry + 48.0, row_w - 160.0, 16.0),
                &details,
                11.0,
                false,
                TextTone::Tertiary,
                false,
                None,
            );
            dt.clip = Some(viewport);
            s.nodes.push(dt);
        }
        if is_busy {
            let frac = m.progress.clamp(0.0, 1.0) as f32;
            let ptxt = if is_preparing {
                "Preparing…".into()
            } else {
                format!("Downloading… {:.0}%", (frac * 100.0).floor())
            };
            let mut pt = text_node(
                format!("model:pt:{id}"),
                Rect::new(viewport.x + 14.0, ry + 51.0, 140.0, 16.0),
                &ptxt,
                11.5,
                false,
                TextTone::Secondary,
                false,
                None,
            );
            pt.clip = Some(viewport);
            s.nodes.push(pt);
            let mut bar = UiNode::plain(
                format!("model:bar:{id}"),
                Rect::new(viewport.x + 14.0, ry + 71.0, row_w - 120.0, 6.0),
                DrawKind::ProgressBar {
                    fraction: frac,
                    preparing: is_preparing,
                },
            );
            bar.clip = Some(viewport);
            s.nodes.push(bar);
            let mut cancel = button_node(
                format!("model:cancel:{id}"),
                format!("model:cancel:{id}"),
                "Cancel",
                Rect::new(viewport.x + row_w - 86.0, ry + 52.0, 72.0, 26.0),
                format!("Cancel {name} download"),
                ButtonStyle::Subtle,
                None,
                Action::CancelModel(id.to_string()),
            );
            cancel.clip = Some(viewport);
            s.nodes.push(cancel);
        } else if has_err {
            let err_txt = m
                .error
                .as_deref()
                .filter(|e| !e.is_empty())
                .unwrap_or("Download failed.");
            let mut et = text_node(
                format!("model:err:{id}"),
                Rect::new(viewport.x + 14.0, ry + 54.0, row_w - 130.0, 22.0),
                err_txt,
                11.5,
                false,
                TextTone::Danger,
                false,
                None,
            );
            et.clip = Some(viewport);
            s.nodes.push(et);
        }
    }

    if selected {
        let mut pill = UiNode::plain(
            format!("model:active:{id}"),
            Rect::new(viewport.x + row_w - (if model.is_some() { 112.0 } else { 78.0 }), ry + 18.0, 64.0, 24.0),
            DrawKind::Badge {
                text: "In use".into(),
            },
        );
        pill.clip = Some(viewport);
        s.nodes.push(pill);
    }

    if let Some(m) = model {
        if m.is_downloaded() {
            let mut more = icon_button_node(
                format!("model:more:{id}"),
                format!("Manage {name}"),
                Rect::new(viewport.x + row_w - 42.0, ry + 16.0, 28.0, 28.0),
                Icon::More,
                TextTone::Secondary,
                Action::OpenModelMenu(id.to_string()),
            );
            more.clip = Some(viewport);
            s.nodes.push(more);
        } else if !is_busy {
            let label = if m.status == model_status::FAILED {
                "Retry"
            } else {
                "Download"
            };
            let mut dl = button_node(
                format!("model:dl:{id}"),
                format!("model:dl:{id}"),
                label,
                Rect::new(viewport.x + row_w - 100.0, ry + 18.0, 86.0, 28.0),
                label,
                ButtonStyle::Default,
                None,
                Action::DownloadModel {
                    id: id.to_string(),
                    select_when_ready: false,
                },
            );
            dl.clip = Some(viewport);
            s.nodes.push(dl);
        }
    }
    *y += h + 8.0;
}

fn build_settings_tab(
    s: &mut Scene,
    state: &AppState,
    pad: f32,
    inner_w: f32,
    top: f32,
    bottom: f32,
) {
    let viewport = Rect::new(pad, top, inner_w, (bottom - top).max(80.0));
    s.scroll_viewport = Some(viewport);
    let row_w = (viewport.w - 10.0).max(200.0);
    let mut y = 0.0;

    let add_hdr = |s: &mut Scene, id: &str, title: &str, y: &mut f32| {
        let mut n = text_node(
            id,
            Rect::new(viewport.x + 2.0, viewport.y + *y - state.scroll_y, row_w, 22.0),
            title,
            13.0,
            true,
            TextTone::Secondary,
            false,
            None,
        );
        n.clip = Some(viewport);
        s.nodes.push(n);
        *y += 26.0;
    };

    add_hdr(s, "set:hdr_sc", "Shortcuts", &mut y);
    let cfg = &state.snapshot.config;
    let shortcuts = [
        (
            ShortcutSlot::PushToTalk,
            "Push to talk",
            "Hold while speaking",
            cfg.push_to_talk.as_ref().map(ShortcutBinding::display_string).unwrap_or_else(|| "Disabled".into()),
            "PttShortcutBtn",
            "PttResetBtn",
            Some("PttClearBtn"),
            "Right Ctrl",
        ),
        (
            ShortcutSlot::HandsFree,
            "Hands-free",
            "Tap to toggle or lock in",
            cfg.hands_free.as_ref().map(ShortcutBinding::display_string).unwrap_or_else(|| "Disabled".into()),
            "HfShortcutBtn",
            "HfResetBtn",
            Some("HfClearBtn"),
            "Ctrl+Space",
        ),
        (
            ShortcutSlot::PasteLast,
            "Paste last",
            "Paste the most recent transcript",
            cfg.paste_last.display_string(),
            "PasteShortcutBtn",
            "PasteResetBtn",
            None,
            "Ctrl+Alt+V",
        ),
    ];

    for (slot, title, desc, label, btn_id, reset_id, clear_id, default_label) in shortcuts {
        let capturing = state.capturing_slot == Some(slot);
        let display = if capturing {
            if state.capture_preview.is_empty() {
                "Press shortcut…".into()
            } else {
                state.capture_preview.clone()
            }
        } else {
            label
        };
        let ry = viewport.y + y - state.scroll_y;
        let h = 56.0;
        let mut card = UiNode::plain(
            format!("set:sc_card:{btn_id}"),
            Rect::new(viewport.x, ry, row_w, h),
            DrawKind::Card {
                radius: 10.0,
                accented: capturing,
            },
        );
        card.clip = Some(viewport);
        s.nodes.push(card);

        let mut t = text_node(
            format!("set:sc_t:{btn_id}"),
            Rect::new(viewport.x + 14.0, ry + 9.0, row_w - 240.0, 19.0),
            title,
            13.5,
            true,
            TextTone::Primary,
            false,
            None,
        );
        t.clip = Some(viewport);
        s.nodes.push(t);
        let mut d = text_node(
            format!("set:sc_d:{btn_id}"),
            Rect::new(viewport.x + 14.0, ry + 29.0, row_w - 240.0, 17.0),
            desc,
            11.5,
            false,
            TextTone::Secondary,
            false,
            None,
        );
        d.clip = Some(viewport);
        s.nodes.push(d);

        let mut rx = viewport.x + row_w - 40.0;
        if let Some(cid) = clear_id {
            let mut clr = icon_button_node(
                format!("set:clr:{cid}"),
                format!("Disable {title}"),
                Rect::new(rx, ry + 14.0, 28.0, 28.0),
                Icon::Disable,
                TextTone::Secondary,
                Action::ClearShortcut(slot),
            );
            clr.automation_id = Some(cid.into());
            clr.clip = Some(viewport);
            s.nodes.push(clr);
            rx -= 30.0;
        }
        let mut rst = icon_button_node(
            format!("set:rst:{reset_id}"),
            format!("Reset {title} to {default_label}"),
            Rect::new(rx, ry + 14.0, 28.0, 28.0),
            Icon::Reset,
            TextTone::Secondary,
            Action::ResetShortcut(slot),
        );
        rst.automation_id = Some(reset_id.into());
        rst.clip = Some(viewport);
        s.nodes.push(rst);

        let mut btn = button_node(
            format!("set:btn:{btn_id}"),
            btn_id,
            &display,
            Rect::new(rx - 122.0, ry + 13.0, 114.0, 30.0),
            format!("{title}: {display}"),
            if capturing {
                ButtonStyle::Accent
            } else {
                ButtonStyle::Default
            },
            None,
            Action::CaptureShortcut(slot),
        );
        btn.clip = Some(viewport);
        s.nodes.push(btn);
        y += h + 6.0;
    }

    if state.capturing_slot.is_some() {
        let mut hint = text_node(
            "set:capture_hint",
            Rect::new(viewport.x + 4.0, viewport.y + y - state.scroll_y, row_w - 8.0, 20.0),
            "Press any modifier key or combo now — press Esc to cancel.",
            12.0,
            false,
            TextTone::Accent,
            false,
            None,
        );
        hint.clip = Some(viewport);
        s.nodes.push(hint);
        y += 24.0;
    }

    y += 10.0;
    add_hdr(s, "set:hdr_audio", "Audio", &mut y);
    let my = viewport.y + y - state.scroll_y;
    let mh = 58.0;
    let mut mcard = UiNode::plain(
        "set:mic_card",
        Rect::new(viewport.x, my, row_w, mh),
        DrawKind::Card {
            radius: 10.0,
            accented: false,
        },
    );
    mcard.clip = Some(viewport);
    s.nodes.push(mcard);
    let mut mt = text_node(
        "set:mic_t",
        Rect::new(viewport.x + 14.0, my + 19.0, 120.0, 20.0),
        "Microphone",
        13.5,
        true,
        TextTone::Primary,
        false,
        None,
    );
    mt.clip = Some(viewport);
    s.nodes.push(mt);
    let mut mref = icon_button_node(
        "set:mic_refresh",
        "Refresh microphones",
        Rect::new(viewport.x + row_w - 40.0, my + 15.0, 28.0, 28.0),
        Icon::Refresh,
        TextTone::Secondary,
        Action::RefreshDevices,
    );
    mref.clip = Some(viewport);
    s.nodes.push(mref);
    let mic_label = selected_mic_display(state);
    let mut mcombo = UiNode {
        id: "set:mic_combo".into(),
        kind: ControlKind::ComboBox,
        automation_id: Some("MicrophoneCombo".into()),
        automation_name: Some("Microphone".into()),
        rect: Rect::new(viewport.x + row_w - 270.0, my + 13.0, 222.0, 32.0),
        clip: Some(viewport),
        enabled: true,
        selected: false,
        toggle_on: None,
        action: Some(Action::OpenMicMenu),
        draw: DrawKind::ComboBox { label: mic_label },
        focusable: true,
        parent_index: None,
    };
    mcombo.clip = Some(viewport);
    s.nodes.push(mcombo);
    y += mh + 6.0;

    let toggles: [(&str, &str, &str, bool, bool, Action); 6] = [
        ("MuteToggle", "Auto-mute media while dictating", "Temporarily lowers other apps while recording.", cfg.mute_media_while_dictating, true, Action::ToggleMute),
        ("SoundsToggle", "Sound effects", "Plays subtle start and stop chimes.", cfg.sound_effects_enabled, true, Action::ToggleSounds),
        ("CleanupToggle", "Clean up dictation", "Removes English fillers and applies spoken corrections on this PC.", cfg.cleanup_enabled || state.snapshot.cleanup_state == model_status::DOWNLOADING, state.snapshot.cleanup_state != model_status::DOWNLOADING, Action::ToggleCleanup),
        ("SmartContextToggle", "Smart cursor spacing & casing", "Adjusts leading space and capitalization to fit surrounding text.", cfg.smart_context_formatting, true, Action::ToggleSmartContext),
        ("AutostartToggle", "Launch at Windows login", "Start Yap automatically in the tray when you sign in.", state.snapshot.launch_at_login, true, Action::ToggleAutostart),
        ("ConfirmDeleteToggle", "Confirm before deleting history", "Ask before removing a transcription and its recording.", cfg.confirm_delete, true, Action::ToggleConfirmDelete),
    ];

    y += 10.0;
    add_hdr(s, "set:hdr_beh", "Behavior", &mut y);
    for (aid, title, desc, on, enabled, action) in toggles {
        let ry = viewport.y + y - state.scroll_y;
        let h = 58.0;
        let mut card = UiNode::plain(
            format!("set:card:{aid}"),
            Rect::new(viewport.x, ry, row_w, h),
            DrawKind::Card {
                radius: 10.0,
                accented: false,
            },
        );
        card.clip = Some(viewport);
        s.nodes.push(card);
        let mut t = text_node(
            format!("set:t:{aid}"),
            Rect::new(viewport.x + 14.0, ry + 10.0, row_w - 80.0, 19.0),
            title,
            13.5,
            true,
            TextTone::Primary,
            false,
            None,
        );
        t.clip = Some(viewport);
        s.nodes.push(t);
        let mut d = text_node(
            format!("set:d:{aid}"),
            Rect::new(viewport.x + 14.0, ry + 31.0, row_w - 80.0, 18.0),
            desc,
            11.5,
            false,
            TextTone::Secondary,
            false,
            None,
        );
        d.clip = Some(viewport);
        s.nodes.push(d);
        let mut sw = toggle_node(
            format!("set:sw:{aid}"),
            aid,
            title,
            Rect::new(viewport.x + row_w - 58.0, ry + 17.0, 44.0, 24.0),
            on,
            enabled,
            action,
        );
        sw.clip = Some(viewport);
        s.nodes.push(sw);
        y += h + 6.0;
    }

    finalize_scroll(s, viewport, y + 10.0, state.scroll_y);
}

fn build_about_tab(
    s: &mut Scene,
    state: &AppState,
    pad: f32,
    inner_w: f32,
    top: f32,
    _bottom: f32,
) {
    let mut y = top + 20.0;
    let logo_size = 64.0;
    s.nodes.push(UiNode::plain(
        "about:logo",
        Rect::new(pad + (inner_w - logo_size) * 0.5, y, logo_size, logo_size),
        DrawKind::Logo { size: logo_size },
    ));
    y += logo_size + 12.0;

    s.nodes.push(text_node(
        "about:name",
        Rect::new(pad, y, inner_w, 28.0),
        "Yap",
        22.0,
        true,
        TextTone::Primary,
        true,
        None,
    ));
    y += 30.0;

    let version_label = if state.snapshot.version.is_empty() {
        "Version".to_string()
    } else {
        format!("Version {}", state.snapshot.version)
    };
    s.nodes.push(text_node(
        "about:version",
        Rect::new(pad, y, inner_w, 22.0),
        &version_label,
        13.0,
        false,
        TextTone::Secondary,
        true,
        Some("AboutVersion"),
    ));
    y += 34.0;

    // Update status card.
    let card_w = inner_w.min(480.0);
    let cx = pad + (inner_w - card_w) * 0.5;
    let upd = &state.snapshot.update_state;
    let ch = if upd.kind == "available" { 108.0 } else { 70.0 };
    s.nodes.push(UiNode::plain(
        "about:upd_card",
        Rect::new(cx, y, card_w, ch),
        DrawKind::Card {
            radius: 10.0,
            accented: upd.kind == "available",
        },
    ));

    let (status_text, status_tone, icon) = match upd.kind.as_str() {
        "checking" => ("Checking for updates…".into(), TextTone::Secondary, Some(Icon::Spinner)),
        "up_to_date" => (
            format!("You’re up to date (v{}).", upd.version.as_deref().unwrap_or(&state.snapshot.version)),
            TextTone::Success,
            Some(Icon::Check),
        ),
        "available" => (
            format!("Update v{} is available", upd.version.as_deref().unwrap_or("")),
            TextTone::Primary,
            None,
        ),
        "installing" => (
            upd.message.clone().unwrap_or_else(|| "Installing update…".into()),
            TextTone::Secondary,
            Some(Icon::Spinner),
        ),
        "failed" => (
            upd.message.clone().unwrap_or_else(|| "Update check failed.".into()),
            TextTone::Danger,
            Some(Icon::Warning),
        ),
        _ => ("Check GitHub Releases for newer versions.".into(), TextTone::Secondary, None),
    };

    let text_x = if icon.is_some() { cx + 40.0 } else { cx + 16.0 };
    if let Some(ic) = icon {
        s.nodes.push(UiNode::plain(
            "about:upd_icon",
            Rect::new(cx + 16.0, y + 25.0, 18.0, 18.0),
            DrawKind::StatusIcon {
                icon: ic,
                tone: status_tone,
            },
        ));
    }
    s.nodes.push(text_node(
        "about:upd_text",
        Rect::new(text_x, y + 24.0, card_w - (text_x - cx) - 148.0, 24.0),
        &status_text,
        13.0,
        upd.kind == "available",
        status_tone,
        false,
        None,
    ));

    match upd.kind.as_str() {
        "available" => {
            s.nodes.push(button_node(
                "about:install_update",
                "InstallUpdateBtn",
                "Update",
                Rect::new(cx + card_w - 104.0, y + 18.0, 88.0, 32.0),
                "Update",
                ButtonStyle::Accent,
                None,
                Action::InstallUpdate,
            ));
            if let Some(notes) = upd.notes.as_deref().filter(|n| !n.is_empty()) {
                s.nodes.push(text_node(
                    "about:upd_notes",
                    Rect::new(cx + 16.0, y + 54.0, card_w - 32.0, 42.0),
                    notes,
                    11.5,
                    false,
                    TextTone::Secondary,
                    false,
                    None,
                ));
            }
        }
        "checking" | "installing" => {}
        _ => {
            s.nodes.push(button_node(
                "about:check_updates",
                "CheckUpdatesBtn",
                "Check for Updates",
                Rect::new(cx + card_w - 150.0, y + 19.0, 134.0, 32.0),
                "Check for Updates",
                ButtonStyle::Default,
                None,
                Action::CheckUpdates,
            ));
        }
    }
    y += ch + 22.0;

    let link_w = 112.0;
    let total_links = link_w * 2.0 + 16.0;
    let lx = pad + (inner_w - total_links) * 0.5;
    s.nodes.push(button_node(
        "about:github",
        "about:github",
        "GitHub",
        Rect::new(lx, y, link_w, 28.0),
        "GitHub",
        ButtonStyle::Link,
        Some(Icon::External),
        Action::OpenUrl("https://github.com/getyap/yap".into()),
    ));
    s.nodes.push(button_node(
        "about:issues",
        "about:issues",
        "Report an Issue",
        Rect::new(lx + link_w + 16.0, y, link_w + 18.0, 28.0),
        "Report an Issue",
        ButtonStyle::Link,
        Some(Icon::External),
        Action::OpenUrl("https://github.com/getyap/yap/issues".into()),
    ));
}

fn build_confirm_modal(
    s: &mut Scene,
    state: &AppState,
    confirm: &ConfirmAction,
    width: f32,
    height: f32,
) {
    s.nodes.push(UiNode::plain(
        "modal:scrim",
        Rect::new(0.0, 0.0, width, height),
        DrawKind::ModalScrim,
    ));

    let mw = 390.0f32.min(width - 40.0);
    let mh = if confirm.show_dont_ask_again() { 196.0 } else { 164.0 };
    let mx = (width - mw) * 0.5;
    let my = (height - mh) * 0.5;
    s.nodes.push(UiNode::plain(
        "modal:card",
        Rect::new(mx, my, mw, mh),
        DrawKind::ModalCard,
    ));
    s.nodes.push(text_node(
        "modal:title",
        Rect::new(mx + 22.0, my + 20.0, mw - 44.0, 26.0),
        &confirm.title(),
        16.5,
        true,
        TextTone::Primary,
        false,
        None,
    ));
    s.nodes.push(text_node(
        "modal:body",
        Rect::new(mx + 22.0, my + 52.0, mw - 44.0, 42.0),
        &confirm.body(),
        13.0,
        false,
        TextTone::Secondary,
        false,
        None,
    ));

    if confirm.show_dont_ask_again() {
        s.nodes.push(UiNode {
            id: "modal:dont_ask".into(),
            kind: ControlKind::Toggle,
            automation_id: None,
            automation_name: Some("Don’t ask again".into()),
            rect: Rect::new(mx + 22.0, my + 98.0, 180.0, 24.0),
            clip: None,
            enabled: true,
            selected: false,
            toggle_on: Some(state.confirm_dont_ask),
            action: Some(Action::ConfirmToggleDontAsk),
            draw: DrawKind::Checkbox {
                checked: state.confirm_dont_ask,
                label: "Don’t ask again".into(),
            },
            focusable: true,
            parent_index: None,
        });
    }

    let by = my + mh - 50.0;
    s.nodes.push(button_node(
        "modal:close",
        "CloseButton",
        "Cancel",
        Rect::new(mx + mw - 196.0, by, 84.0, 32.0),
        "Cancel",
        ButtonStyle::Default,
        None,
        Action::ConfirmCancel,
    ));
    s.nodes.push(button_node(
        "modal:primary",
        "PrimaryButton",
        confirm.primary_label(),
        Rect::new(mx + mw - 104.0, by, 84.0, 32.0),
        confirm.primary_label(),
        ButtonStyle::Danger,
        None,
        Action::ConfirmPrimary,
    ));
}

fn finalize_scroll(s: &mut Scene, viewport: Rect, content_height: f32, scroll_y: f32) {
    s.content_height = content_height;
    let max = (content_height - viewport.h).max(0.0);
    s.max_scroll_y = max;
    if max > 0.5 {
        let track = Rect::new(viewport.x + viewport.w - 6.0, viewport.y + 2.0, 4.0, viewport.h - 4.0);
        let ratio = (viewport.h / content_height).clamp(0.08, 1.0);
        let thumb_h = (track.h * ratio).max(28.0);
        let t = (scroll_y / max).clamp(0.0, 1.0);
        let thumb_y = track.y + (track.h - thumb_h) * t;
        s.scrollbar_track = Some(track);
        s.scrollbar_thumb = Some(Rect::new(track.x, thumb_y, track.w, thumb_h));
    }
}

pub fn selected_mic_display(state: &AppState) -> String {
    match state.snapshot.config.selected_mic_id.as_deref() {
        None => "System Default (Auto)".into(),
        Some(id) => state
            .snapshot
            .devices
            .iter()
            .find(|d| d.id == id)
            .map(|d| d.name.clone())
            .unwrap_or_else(|| "System Default (Auto)".into()),
    }
}

pub fn fallback_display(state: &AppState) -> String {
    if !state.snapshot.config.offline_fallback_enabled {
        return "Nothing (show an error)".into();
    }
    match state.snapshot.config.fallback_model.as_deref() {
        Some(id) => state
            .snapshot
            .models
            .iter()
            .find(|m| m.id == id)
            .map(|m| {
                if m.is_downloaded() {
                    m.name.clone()
                } else {
                    format!("{} (not downloaded)", m.name)
                }
            })
            .unwrap_or_else(|| "Nothing (show an error)".into()),
        None => "Nothing (show an error)".into(),
    }
}

#[allow(clippy::too_many_arguments)]
fn text_node(
    id: impl Into<String>,
    rect: Rect,
    text: &str,
    size: f32,
    bold: bool,
    tone: TextTone,
    center: bool,
    automation_id: Option<&str>,
) -> UiNode {
    UiNode {
        id: id.into(),
        kind: ControlKind::Text,
        automation_id: automation_id.map(str::to_string),
        automation_name: Some(text.to_string()),
        rect,
        clip: None,
        enabled: true,
        selected: false,
        toggle_on: None,
        action: None,
        draw: DrawKind::Text {
            text: text.to_string(),
            size,
            bold,
            tone,
            center,
        },
        focusable: false,
        parent_index: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn button_node(
    id: impl Into<String>,
    automation_id: impl Into<String>,
    label: &str,
    rect: Rect,
    automation_name: impl Into<String>,
    style: ButtonStyle,
    icon: Option<Icon>,
    action: Action,
) -> UiNode {
    UiNode {
        id: id.into(),
        kind: ControlKind::Button,
        automation_id: Some(automation_id.into()),
        automation_name: Some(automation_name.into()),
        rect,
        clip: None,
        enabled: true,
        selected: false,
        toggle_on: None,
        action: Some(action),
        draw: DrawKind::Button {
            label: label.to_string(),
            style,
            icon,
        },
        focusable: true,
        parent_index: None,
    }
}

fn icon_button_node(
    id: impl Into<String>,
    name: impl Into<String>,
    rect: Rect,
    icon: Icon,
    tone: TextTone,
    action: Action,
) -> UiNode {
    UiNode {
        id: id.into(),
        kind: ControlKind::Button,
        automation_id: None,
        automation_name: Some(name.into()),
        rect,
        clip: None,
        enabled: true,
        selected: false,
        toggle_on: None,
        action: Some(action),
        draw: DrawKind::IconButton { icon, tone },
        focusable: true,
        parent_index: None,
    }
}

fn toggle_node(
    id: impl Into<String>,
    automation_id: impl Into<String>,
    name: impl Into<String>,
    rect: Rect,
    on: bool,
    enabled: bool,
    action: Action,
) -> UiNode {
    UiNode {
        id: id.into(),
        kind: ControlKind::Toggle,
        automation_id: Some(automation_id.into()),
        automation_name: Some(name.into()),
        rect,
        clip: None,
        enabled,
        selected: false,
        toggle_on: Some(on),
        action: Some(action),
        draw: DrawKind::ToggleSwitch { on },
        focusable: true,
        parent_index: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{IpcHistoryEntry, IpcModel, StateSnapshot};

    fn has_aid(scene: &Scene, aid: &str) -> bool {
        scene
            .nodes
            .iter()
            .any(|n| n.automation_id.as_deref() == Some(aid))
    }

    fn node_by_aid<'a>(scene: &'a Scene, aid: &str) -> &'a UiNode {
        scene
            .nodes
            .iter()
            .find(|n| n.automation_id.as_deref() == Some(aid))
            .unwrap_or_else(|| panic!("missing AutomationId {aid}"))
    }

    #[test]
    fn onboarding_exposes_all_harness_controls() {
        let state = AppState::new(Tab::History);
        let scene = build_onboarding(&state, 480.0, 660.0);
        for aid in [
            "OnboardingSandbox",
            "OnboardingOpenSettings",
            "OnboardingGetStarted",
        ] {
            assert!(has_aid(&scene, aid), "missing {aid}");
        }
        assert_eq!(node_by_aid(&scene, "OnboardingSandbox").kind, ControlKind::Edit);
    }

    #[test]
    fn main_tabs_isolate_controls_and_match_uia_contract() {
        let mut state = AppState::new(Tab::History);
        let mut snap = StateSnapshot::default();
        snap.version = "0.9.0".into();
        snap.history = Some(vec![IpcHistoryEntry {
            id: "1".into(),
            text: "And then deploy it.".into(),
            date_key: "2026-10-06".into(),
            time_string: "10:00".into(),
            day_name: "Today".into(),
            has_audio: true,
            ..Default::default()
        }]);
        snap.models = vec![IpcModel {
            id: "parakeet-v3".into(),
            name: "Parakeet v3".into(),
            ..Default::default()
        }];
        state.apply_snapshot(snap);

        // History tab.
        let h = build_main(&state, 760.0, 620.0);
        for aid in ["NavHistory", "NavModels", "NavSettings", "NavAbout", "HistorySearchBox", "HistoryList"] {
            assert!(has_aid(&h, aid), "missing {aid}");
        }
        assert!(!has_aid(&h, "OfflineFallbackCombo"));
        assert!(!has_aid(&h, "ConfirmDeleteToggle"));
        assert!(!has_aid(&h, "AboutVersion"));
        let item = h.nodes.iter().find(|n| n.kind == ControlKind::ListItem).unwrap();
        assert_eq!(item.automation_name.as_deref(), Some("10:00 And then deploy it."));

        // Search empty state.
        state.set_search_query("zzzz".into());
        let empty = build_main(&state, 760.0, 620.0);
        assert_eq!(
            node_by_aid(&empty, "HistoryEmptyTitle").automation_name.as_deref(),
            Some("No matching transcriptions")
        );

        // Models tab.
        state.set_tab(Tab::Models);
        let m = build_main(&state, 760.0, 620.0);
        assert!(!has_aid(&m, "HistorySearchBox"));
        for aid in ["OfflineFallbackCombo", "cloud", "parakeet-v3", "ModelsCleanupToggle"] {
            assert!(has_aid(&m, aid), "missing {aid}");
        }

        // Settings tab.
        state.set_tab(Tab::Settings);
        let st = build_main(&state, 760.0, 620.0);
        assert!(!has_aid(&st, "OfflineFallbackCombo"));
        for aid in [
            "ConfirmDeleteToggle",
            "CleanupToggle",
            "SmartContextToggle",
            "MuteToggle",
            "SoundsToggle",
            "AutostartToggle",
            "MicrophoneCombo",
        ] {
            let n = node_by_aid(&st, aid);
            assert!(n.automation_name.as_deref().is_some_and(|s| !s.is_empty()), "empty name for {aid}");
        }

        // About tab.
        state.set_tab(Tab::About);
        let ab = build_main(&state, 760.0, 620.0);
        assert!(!has_aid(&ab, "ConfirmDeleteToggle"));
        assert_eq!(node_by_aid(&ab, "AboutVersion").automation_name.as_deref(), Some("Version 0.9.0"));

        // Confirm modal exposes CloseButton and PrimaryButton.
        state.set_tab(Tab::History);
        state.confirm = Some(ConfirmAction::DeleteHistory { id: "1".into() });
        let mod_s = build_main(&state, 760.0, 620.0);
        assert!(has_aid(&mod_s, "CloseButton"));
        assert!(has_aid(&mod_s, "PrimaryButton"));
    }
}
