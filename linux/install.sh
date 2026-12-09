#!/usr/bin/env bash
# Installs or updates Yap for Linux (KDE Plasma 6 Wayland & compatible desktops)
# directly from https://github.com/mohiwalla/yap/releases.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/mohiwalla/yap/main/linux/install.sh | bash
#   ./linux/install.sh --local ./linux/target/release/yap
#
# Installs into /usr/local (with udev rule for silent /dev/uinput paste) when run
# with sudo privileges, or falls back to ~/.local when --user is passed.

set -euo pipefail

REPO="mohiwalla/yap"
APP_ID="io.github.mohiwalla.yap"
MODE="system"
LOCAL_BIN=""
TMP_DIR=""

cleanup() {
    [[ -n "$TMP_DIR" ]] && rm -rf "$TMP_DIR"
}
trap cleanup EXIT

while [[ $# -gt 0 ]]; do
    case "$1" in
        --user)
            MODE="user"
            shift
            ;;
        --local)
            LOCAL_BIN="${2:-}"
            shift 2
            ;;
        -h|--help)
            echo "Usage: $0 [--user] [--local /path/to/yap]"
            exit 0
            ;;
        *)
            echo "yap: unknown option: $1" >&2
            exit 2
            ;;
    esac
done

die() {
    printf 'yap: %s\n' "$*" >&2
    exit 1
}

fetch() {
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL "$1" -o "$2"
    elif command -v wget >/dev/null 2>&1; then
        wget -qO "$2" "$1"
    else
        die "curl or wget is required"
    fi
}

check_runtime_deps() {
    local missing=()
    for cmd in pw-record pw-play pactl wl-copy; do
        command -v "$cmd" >/dev/null 2>&1 || missing+=("$cmd")
    done
    if [[ ${#missing[@]} -gt 0 ]]; then
        echo "Warning: missing optional/runtime commands: ${missing[*]}"
        echo "  Arch:   sudo pacman -S pipewire pipewire-pulse wl-clipboard kirigami qqc2-desktop-style"
        echo "  Ubuntu: sudo apt install pipewire-bin pulseaudio-utils wl-clipboard qml6-module-org-kde-kirigami qml6-module-org-kde-desktop"
        echo "  Fedora: sudo dnf install pipewire-utils pulseaudio-utils wl-clipboard kf6-kirigami kf6-qqc2-desktop-style"
    fi
}

main() {
    [[ "$(id -u)" -ne 0 ]] || die "run as your normal user; sudo will be prompted only when needed"

    local arch
    arch="$(uname -m)"
    [[ "$arch" == "x86_64" ]] || die "prebuilt Linux binaries currently target x86_64 (detected: $arch)"

    TMP_DIR="$(mktemp -d)"
    local tmp="$TMP_DIR"

    local bin_src desktop_src icon_src udev_src

    if [[ -n "$LOCAL_BIN" ]]; then
        [[ -x "$LOCAL_BIN" ]] || die "local binary not executable: $LOCAL_BIN"
        local script_dir
        script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
        bin_src="$LOCAL_BIN"
        desktop_src="$script_dir/packaging/${APP_ID}.desktop"
        icon_src="$script_dir/yap-linux/assets/icon.png"
        udev_src="$script_dir/packaging/60-yap-uinput.rules"
    else
        echo "==> Fetching latest Yap release metadata from github.com/${REPO}"
        local api_json="$tmp/release.json"
        fetch "https://api.github.com/repos/${REPO}/releases/latest" "$api_json" \
            || die "failed to query GitHub Releases"

        local asset_url
        asset_url="$(grep -oE 'https://github\.com/[^"]+linux-x86_64\.tar\.gz' "$api_json" | head -n 1 || true)"
        [[ -n "$asset_url" ]] || die "no Linux x86_64 release asset found yet on latest release"

        echo "==> Downloading ${asset_url}"
        fetch "$asset_url" "$tmp/yap-linux.tar.gz" || die "download failed"
        tar -xzf "$tmp/yap-linux.tar.gz" -C "$tmp"

        local extracted
        extracted="$(find "$tmp" -maxdepth 2 -type f -name yap | head -n 1)"
        [[ -n "$extracted" ]] || die "invalid archive: missing yap binary"
        local pkg_root
        pkg_root="$(dirname "$extracted")"
        bin_src="$extracted"
        desktop_src="$pkg_root/${APP_ID}.desktop"
        icon_src="$pkg_root/icon.png"
        udev_src="$pkg_root/60-yap-uinput.rules"
    fi

    # Stop any running Yap daemon gracefully so KGlobalAccel releases shortcuts cleanly.
    if pgrep -x yap >/dev/null 2>&1; then
        echo "==> Stopping running Yap instance"
        pkill -TERM -x yap || true
        for _ in $(seq 1 40); do
            pgrep -x yap >/dev/null 2>&1 || break
            sleep 0.1
        done
    fi

    local installed_bin
    if [[ "$MODE" == "user" ]]; then
        echo "==> Installing Yap into ~/.local"
        install -Dm755 "$bin_src" "$HOME/.local/bin/yap"
        install -Dm644 "$desktop_src" "$HOME/.local/share/applications/${APP_ID}.desktop"
        sed -i "s|^Exec=yap|Exec=$HOME/.local/bin/yap|g" "$HOME/.local/share/applications/${APP_ID}.desktop"
        install -Dm644 "$icon_src" "$HOME/.local/share/icons/hicolor/512x512/apps/${APP_ID}.png"
        installed_bin="$HOME/.local/bin/yap"
    else
        echo "==> Installing Yap into /usr/local (requires sudo)"
        sudo install -Dm755 "$bin_src" /usr/local/bin/yap
        sudo install -Dm644 "$desktop_src" "/usr/local/share/applications/${APP_ID}.desktop"
        sudo install -Dm644 "$icon_src" "/usr/local/share/icons/hicolor/512x512/apps/${APP_ID}.png"
        if [[ -f "$udev_src" ]]; then
            sudo install -Dm644 "$udev_src" /etc/udev/rules.d/60-yap-uinput.rules
            sudo udevadm control --reload-rules >/dev/null 2>&1 || true
            sudo udevadm trigger --name-match=uinput >/dev/null 2>&1 || true
        fi
        installed_bin="/usr/local/bin/yap"
    fi

    command -v update-desktop-database >/dev/null 2>&1 && \
        update-desktop-database "${HOME}/.local/share/applications" >/dev/null 2>&1 || true

    check_runtime_deps

    if command -v systemd-run >/dev/null 2>&1 && \
       systemd-run --user --unit="app-${APP_ID}" --collect "$installed_bin" >/dev/null 2>&1; then
        echo "==> Yap is running! Hold Ctrl+Space or press Ctrl+Shift+Space to dictate."
    else
        echo "==> Installed to ${installed_bin}. Start Yap from your application launcher or run 'yap'."
    fi
}

main "$@"
