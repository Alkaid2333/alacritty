<p align="center">
    <img width="200" alt="Alacritty Logo" src="https://raw.githubusercontent.com/alacritty/alacritty/master/extra/logo/compat/alacritty-term%2Bscanlines.png">
</p>

<h1 align="center">Alacritty - A fast, cross-platform, OpenGL terminal emulator</h1>

<p align="center">
  <img alt="Alacritty - A fast, cross-platform, OpenGL terminal emulator"
       src="https://raw.githubusercontent.com/alacritty/alacritty/master/extra/promo/alacritty-readme.png">
</p>

## About

Alacritty is a modern terminal emulator that comes with sensible defaults, but
allows for extensive [configuration](#configuration). By integrating with other
applications, rather than reimplementing their functionality, it manages to
provide a flexible set of [features](./docs/features.md) with high performance.
The supported platforms currently consist of BSD, Linux, macOS and Windows.

The software is considered to be at a **beta** level of readiness; there are
a few missing features and bugs to be fixed, but it is already used by many as
a daily driver.

Precompiled binaries are available from the [GitHub releases page](https://github.com/alacritty/alacritty/releases).

Join [`#alacritty`] on libera.chat if you have questions or looking for a quick help.

[`#alacritty`]: https://web.libera.chat/gamja/?channels=#alacritty

## Features

You can find an overview over the features available in Alacritty [here](./docs/features.md).

## Further information

- [Announcing Alacritty, a GPU-Accelerated Terminal Emulator](https://jwilm.io/blog/announcing-alacritty/) January 6, 2017
- [A talk about Alacritty at the Rust Meetup January 2017](https://www.youtube.com/watch?v=qHOdYO3WUTk) January 19, 2017
- [Alacritty Lands Scrollback, Publishes Benchmarks](https://jwilm.io/blog/alacritty-lands-scrollback/) September 17, 2018

## Installation

Alacritty can be installed by using various package managers on Linux, BSD,
macOS and Windows.

Prebuilt binaries for macOS and Windows can also be downloaded from the
[GitHub releases page](https://github.com/alacritty/alacritty/releases).

For everyone else, the detailed instructions to install Alacritty can be found
[here](INSTALL.md).

### Requirements

- At least OpenGL ES 2.0
- [Windows] ConPTY support (Windows 10 version 1809 or higher)

## Configuration

You can find the documentation for Alacritty's configuration in `man 5
alacritty`, or by looking at [the website] if you do not have the manpages
installed.

[the website]: https://alacritty.org/config-alacritty.html

Alacritty doesn't create the config file for you, but it looks for one in the
following locations:

1. `$XDG_CONFIG_HOME/alacritty/alacritty.toml`
2. `$XDG_CONFIG_HOME/alacritty.toml`
3. `$HOME/.config/alacritty/alacritty.toml`
4. `$HOME/.alacritty.toml`
5. `/etc/alacritty/alacritty.toml`

On Windows, Alacritty looks in these locations, in order:

1. `$XDG_CONFIG_HOME/alacritty/alacritty.toml` when `XDG_CONFIG_HOME` is absolute.
2. `$HOME/.config/alacritty/alacritty.toml`, using the Windows user profile if `HOME` is unset.
3. `%APPDATA%\alacritty\alacritty.toml`.

Use the main TOML file to organize additional TOML and Lua 5.4 files. Later
imports override earlier settings, and the main file takes precedence. Lists
such as keyboard bindings are appended in import order. Each file can be
live-reloaded when `general.live_config_reload` is enabled.

List the modules in `alacritty.toml`.

```toml
[general]
import = ["colors/theme.toml", "keybindings.toml", "appearance.toml", "local.lua"]
```

Define keyboard shortcuts in `keybindings.toml`.

```toml
[[keyboard.bindings]]
shortcut = "Ctrl+Shift+C"
action = "Copy"

[[keyboard.bindings]]
shortcut = "Ctrl+Shift+V"
action = "Paste"
```

Use `Plus` for the plus key, as in `Ctrl+Plus`. The existing `key` and
`mods` fields also work, including numeric scancodes.

Set the wallpaper in `appearance.toml`.

```toml
[window.background]
path = "images/wallpaper.png"
fit = "Cover"
offset = { x = 0, y = 0 }
opacity = 0.6

[window.background.mask]
effect = "FrostedGlass"
dim = 0.35
blur_radius = 8.0
```

Choose `Stretch`, `Cover`, `Contain`, or `Custom` to position the wallpaper from
the top-left of the terminal content area. In `Custom` mode,
`stretch = { x = 1.2, y = 0.8 }` and `scale = 1.0` multiply the image's original
size. `FitWidth` and `FitHeight` match the window's width or height while keeping
the image centered and preserving its aspect ratio. Use `scale` to zoom around
the center and `offset` to shift the result in physical pixels. Wallpaper
placement updates on resize. `opacity` controls how strongly the wallpaper is
drawn.

Paths are relative to the config that declares them. Lua files return a table with
the same keys as TOML. For example, `local.lua` could contain
`return { font = { size = 10 + 2 }, window = { opacity = 0.9 } }`.

## Contributing

A guideline about contributing to Alacritty can be found in the
[`CONTRIBUTING.md`](CONTRIBUTING.md) file.

## FAQ

**_Is it really the fastest terminal emulator?_**

Benchmarking terminal emulators is complicated. Alacritty uses
[vtebench](https://github.com/alacritty/vtebench) to quantify terminal emulator
throughput and manages to consistently score better than the competition using
it. If you have found an example where this is not the case, please report a
bug.

Other aspects like latency or framerate and frame consistency are more difficult
to quantify. Some terminal emulators also intentionally slow down to save
resources, which might be preferred by some users.

If you have doubts about Alacritty's performance or usability, the best way to
quantify terminal emulators is always to test them with **your** specific
usecases.

**_Why isn't feature X implemented?_**

Alacritty has many great features, but not every feature from every other
terminal. This could be for a number of reasons, but sometimes it's just not a
good fit for Alacritty. This means you won't find things like tabs or splits
(which are best left to a window manager or [terminal multiplexer][tmux]) nor
niceties like a GUI config editor.

[tmux]: https://github.com/tmux/tmux

## License

Alacritty is released under the [Apache License, Version 2.0].

[Apache License, Version 2.0]: https://github.com/alacritty/alacritty/blob/master/LICENSE-APACHE
