# dmgbuild settings for the 3CS Audit installer (see dmg.sh). Paths are relative to the repo.
# The window is 640x400; icon positions are icon centres and match the arrow in background.png.
import os

app = defines.get("app", "dist/3CS Audit.app")  # noqa: F821 (dmgbuild provides `defines`)
app_name = os.path.basename(app)

format = "UDZO"
compression_level = 9
filesystem = "HFS+"

files = [app]
symlinks = {"Applications": "/Applications"}
icon = os.path.join(app, "Contents/Resources/AppIcon.icns")  # volume icon

background = "assets/dmg/background.png"  # background@2x.png is picked up for Retina
window_rect = ((200, 120), (640, 432))  # 400 of picture + the title bar
default_view = "icon-view"
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
arrange_by = None
icon_size = 112
text_size = 13
icon_locations = {
    app_name: (160, 210),
    "Applications": (480, 210),
    # The image's own files, out of sight (still on paper) for people whose Finder shows
    # hidden files.
    ".background.tiff": (2300, 1450),
    ".VolumeIcon.icns": (2450, 1450),
}
