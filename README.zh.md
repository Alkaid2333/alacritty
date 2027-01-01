# Alacritty Lunaire

[English](README.md) · [下载稳定版](https://github.com/Alkaid2333/alacritty/releases)

Alacritty Lunaire 是基于 Alacritty 的 GPU 加速终端模拟器分支。它支持 Linux 和 Windows 无边框窗口、壁纸和背景遮罩、TOML 与 Lua 5.4 模块化配置，以及带注释的配置模板。

## 安装

发行页提供 Windows x64 与 ARM64 安装包和便携版、macOS 通用 DMG，以及 Linux 的手册、补全和终端描述文件。Linux 和 BSD 可按 [INSTALL.md](INSTALL.md) 从源码构建。Windows 需要支持 ConPTY 的 Windows 10 1809 或更新版本。

## 生成配置

```sh
alacritty config generate
alacritty config generate --stdout
alacritty config reset
```

`generate` 遇到已有文件会保留原文件。`reset` 会在同一目录备份主 TOML 后写入模板，导入的模块会保留。两个命令都接受 `--config-file <路径>`。`--stdout` 可将模板写到标准输出。

Windows 依次查找绝对路径 `$XDG_CONFIG_HOME/alacritty/alacritty.toml`、`$HOME/.config/alacritty/alacritty.toml` 和 `%APPDATA%\alacritty\alacritty.toml`。未设置 `HOME` 时使用 Windows 用户目录。其他平台的查找顺序见[英文配置说明](README.md#configuration)。

## 模块、壁纸和热更新

在主配置中列出模块，靠后的导入覆盖靠前的设置，主配置覆盖导入。键盘绑定等列表按导入顺序追加。相对路径以声明该路径的文件所在目录为基准。

```toml
[general]
import = ["colors/theme.toml", "keybindings.toml", "appearance.toml"]
live_config_reload = true
# lua_hooks = ["title-bar.lua"]
```

在 `appearance.toml` 中添加壁纸设置。

```toml
[window.background]
path = "images/wallpaper.png"
fit = "Cover"
opacity = 0.6

[window.background.mask]
effect = "FrostedGlass"
dim = 0.35
blur_radius = 8.0
```

可用的壁纸布局包括 `Stretch`、`Cover`、`Contain`、`Custom`、`FitWidth`、`FitHeight` 和 `Center`。普通 Lua 配置模块返回配置表。Lua 钩子在导入合并后执行，接收当前配置并返回要覆盖的设置。修改主配置、导入模块或钩子会触发热更新。

## Linux 和 Windows 无边框窗口

把以下设置加入外观模块。尺寸以逻辑像素计，随显示缩放调整。Linux 下可以拖动边缘或角落调整大小。Wayland 和 X11 会把窗口操作交给合成器或窗口管理器，niri 等平铺桌面对最大化和最小化的处理可能不同。X11 下透明圆角需要启用桌面合成。

```toml
[window.borderless]
enabled = true
corner_radius = 12
border = true
border_width = 1
border_opacity = 0.95
border_gradient = true
gradient_mode = "Palette"
# border_color = "#8faeca"

[window.borderless.title_bar]
height = 32
button_width = 46
show_buttons = true
show_title = true
opacity = 0.28
gradient = true
button_hover_opacity = 0.13
close_hover_color = "#bc2935"
# color = "#263645"
# foreground = "#f5f5f5"
```

省略 `corner_radius` 可使用 `corners` 的 `Round`、`Small` 或 `Square` 预设，设为 `0` 则使用直角。拖动标题栏可移动窗口，双击可最大化或还原。最大化和全屏时使用直角并隐藏描边，全屏时也隐藏标题栏。

Windows 下，描边向网格外扩展，默认空间模式对可见背景做 HSV 聚类以保持渐变连续。

标题栏和描边共用 `gradient_mode`。默认的 `"Spatial"` 随壁纸位置与遮罩取色，留白处沿用最近的壁纸边缘颜色。`"Palette"` 从遮罩前的整张壁纸中选取最多 12 种强调色，按色相排序后缓存。四条边的渐变在圆角处衔接，标题栏沿用上边框的配色并降低亮度。可用色相不足两种时自动回退到 `"Spatial"`。

关闭对应的渐变选项可改用均匀采样色，也可以填入显式色值。壁纸不可见时使用终端背景色。采样缓存放在绝对路径 `$XDG_CACHE_HOME/alacritty/wallpaper-samples` 或默认的 `$HOME/.cache/alacritty/wallpaper-samples`，未设置 `HOME` 时使用 Windows 用户目录。启用热更新后，保存配置即可调整已打开的窗口。

更多选项见 `man 5 alacritty` 和命令生成的模板。Alacritty 按 [Apache 2.0](LICENSE-APACHE) 许可证分发。
