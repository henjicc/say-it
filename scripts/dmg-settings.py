import os

app_path = defines.get("app_path")
if not app_path or not os.path.isdir(app_path):
    raise RuntimeError(f"macOS 应用包不存在：{app_path}")

app_name = os.path.basename(app_path.rstrip("/"))
background_path = defines.get("background", "src-tauri/icons/dmg-background.png")
volume_icon = defines.get("volume_icon", "src-tauri/icons/icon.icns")

format = "UDZO"
compression_level = 9

files = [(app_path, app_name)]
symlinks = {"Applications": "/Applications"}
# 不对 .app 使用 hide_extensions：dmgbuild 会调用 SetFile -a E 写入 com.apple.FinderInfo，
# 导致 codesign --verify --deep --strict 报 "Finder information, or similar detritus not allowed"。
# macOS 访达默认会自动隐藏 .app 扩展名。

icon = volume_icon
background = background_path

default_view = "icon-view"
show_icon_preview = False
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
sidebar_width = 0

# 内容区 660 x 372 pt（匹配 1x/2x 背景图）+ 访达无工具栏标题栏 28 pt = 660 x 400 pt。
window_rect = ((200, 140), (660, 400))
icon_size = 112
text_size = 13
label_pos = "bottom"
arrange_by = None

# 图标垂直中心与背景居中箭头胶囊（y = 172）对齐，左右对称留足拖拽间距。
icon_locations = {
    app_name: (190, 172),
    "Applications": (470, 172),
}
