# Alacritty Lunaire

[English](README.md) · [下载稳定版](https://github.com/Alkaid2333/alacritty/releases)

Alacritty Lunaire 是基于 Alacritty 的 GPU 加速终端模拟器分支。它支持 Windows 无边框窗口、壁纸和背景遮罩、TOML 与 Lua 5.4 模块化配置，以及带注释的配置模板。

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

## Windows 无边框窗口

把以下设置加入外观模块。尺寸以逻辑像素计，随 Windows 显示缩放调整。

```toml
[window.borderless]
enabled = true
corner_radius = 12
border = true
border_width = 1
border_opacity = 0.95
border_gradient = true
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

拖动任意边缘或圆角都能调整窗口大小。描边沿标题栏和终端内容向外扩展，保留指定的行列数。外圆角半径为内半径加线宽，最大不超过窗口短边的一半。

标题栏和描边共用连续渐变。Alacritty 根据壁纸位置和遮罩对可见背景采样，按色相、饱和度和明度聚类，沿色相环排序，为差异较大的颜色留出更长的过渡区间。纯色背景也会生成渐变。关闭对应的渐变选项可改用均匀采样色，也可以填入显式色值。壁纸不可用时使用终端背景色。采样缓存放在绝对路径 `$XDG_CACHE_HOME/alacritty/wallpaper-samples` 或默认的 `$HOME/.cache/alacritty/wallpaper-samples`，未设置 `HOME` 时使用 Windows 用户目录。启用热更新后，保存配置即可调整已打开的窗口。

更多选项见 `man 5 alacritty` 和命令生成的模板。Alacritty 按 [Apache 2.0](LICENSE-APACHE) 许可证分发。
