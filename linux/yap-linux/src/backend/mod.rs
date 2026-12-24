//! Modular Linux platform backends.
//!
//! Keeps desktop-environment and compositor-specific integrations cleanly isolated so
//! KDE Plasma 6 Wayland works natively out of the box while GNOME, wlroots (Hyprland/Sway),
//! and X11 desktops can plug in without touching core dictation or UI logic.

pub mod atspi;
pub mod audio;
pub mod clipboard;
pub mod desktop;
pub mod hud;
pub mod paste;
pub mod shortcut;

/// Detected Linux desktop/compositor family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopEnv {
    KdePlasma,
    Gnome,
    Wlroots,
    X11,
    Unknown,
}

impl DesktopEnv {
    /// Detects the active desktop environment from standard XDG/Wayland env vars.
    pub fn detect() -> Self {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        let lower = desktop.to_ascii_lowercase();
        let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();

        if lower.split(':').any(|part| part == "kde") {
            return Self::KdePlasma;
        }
        if lower.split(':').any(|part| part == "gnome") {
            return Self::Gnome;
        }
        if lower
            .split(':')
            .any(|part| matches!(part, "hyprland" | "sway" | "river" | "niri" | "wayfire"))
        {
            return Self::Wlroots;
        }
        if !is_wayland && std::env::var_os("DISPLAY").is_some() {
            return Self::X11;
        }
        Self::Unknown
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::KdePlasma => "KDE Plasma",
            Self::Gnome => "GNOME",
            Self::Wlroots => "Wayland (wlroots)",
            Self::X11 => "X11",
            Self::Unknown => "Linux",
        }
    }
}
