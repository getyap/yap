import os

# dmgbuild settings for Yap macOS installer DMG.
# Defines:
#   app        - path to Yap.app
#   background - path to HiDPI background.tiff (or background.png)
#   icon       - optional path to AppIcon.icns for volume badge

app_path = defines.get("app", "dist/Yap.app")
app_name = os.path.basename(app_path)
bg_path = defines.get("background", "assets/dmg/background@2x.png")
icon_path = defines.get("icon", "")

format = "UDZO"

files = [app_path]
symlinks = {"Applications": "/Applications"}

if icon_path and os.path.exists(icon_path):
    icon = icon_path

background = bg_path

# Window geometry: 600x380 content area, chrome-free.
window_rect = ((220, 260), (600, 380))
default_view = "icon-view"
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False

arrange_by = None
grid_offset = (0, 0)
grid_spacing = 100
scroll_position = (0, 0)
label_pos = "bottom"
text_size = 13
icon_size = 112

icon_locations = {
    app_name: (166, 156),
    "Applications": (434, 156),
}
