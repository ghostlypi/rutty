# rutty -- In Speed we Trust
## वेगेन वयं विश्वसामः

rutty is a GPU-drawn terminal for Linux on Wayland and for macOS, built with Rust and Vulkan. See the [manual](docs/manual.md) for settings and the [default keybinds](docs/default-keybinds.md) for keys.

### How fast is fast?

| | rutty | Alacritty | Ghostty |
| --- | --- | --- | --- |
| **Coloured text**, same two fast cores each | **256 MB/s** | 169 MB/s | 99 MB/s |
| **Plain text**, same two fast cores each | **180 MB/s** | 119 MB/s | 137 MB/s |
| Coloured text, all cores free | **241 MB/s** | 160 MB/s | 114 MB/s |
| Plain text, all cores free | **194 MB/s** | 120 MB/s | 188 MB/s |
| Window appears | **34 ms** | 65 ms | 233 ms |
| Memory, idle | **28 MB** | 76 MB | 135 MB |
| Memory, at most during 400 MB of text | **35 MB** | 100 MB | 207 MB |

With every core free, plain text is close: single runs of rutty and Ghostty overlap.

Memory counts each terminal's share of the graphics libraries, which all programs using them split. The fewer of those are running, the larger the share: all three measured 6 to 12 MB lower earlier the same day. About 12 MB of rutty's 28 is its own.

Why can two cores beat all of them on coloured text? This processor has 4 fast cores and 8 slower ones, and the two are fast ones. With all cores free, Linux also puts some of the work on slow cores.

> **How we measured:** medians of 3 to 10 runs, one terminal at a time, 31 December 2026. rutty 0.1.5, Alacritty 0.17.0 and Ghostty 1.4.0 with default settings, so each keeps its own default amount of history. Window of about 100×30 on a simulated 165 Hz display; Ryzen AI 9 HX 370, Fedora 45, GNOME on Wayland. "Same two fast cores" also caps each at 1 GB of memory. The [scripts](bench/README.md) are in `bench/readme/`.

## How we break the speed limit

Using modern graphics apis and drawing only what we need, we can save power, memory, and still offer the raw sprint performance of streaming your system logs, all without dropping a single line[^1].

We use a combination of Rust + Vulkan to help squeeze graphics and cpu performance out of our terminal. With the addition of lazy rendering and variable refresh rate, we are able to save energy when things are slow, and burst performance when you decide to stream your system logs at 3 in the morning for fun.

## QoL -- Quality of Life

#### If a terminal is a graphics application why no pictures?

Why not? rutty comes with a built-in viewer which supports pictures and also motion pictures! It's so fast even pictures can't slow us down: rutty with pictures still outruns Alacritty without them (174 vs 120 MB/s of plain text).

#### Where are my tabs and panes?
Built in, with the mouse or with Zellij's keys: split, drag, zoom, float. Close the window and nothing ends. Open rutty again and everything is back, your build still running.

#### What if my build needs every core?
Then it gets them. While programs wait for a processor, rutty keeps reading everything but draws only 10 times a second, and a tire rolls from pothole to pothole in the corner. Typing and scrolling stay quick.

#### Where did my build go wrong?
Ctrl+Shift+Up takes you there, even while it is still running. Errors are red, and the corner says how many there are.

#### What if I just have to deal with verbose processes?
rutty can jump ahead to the end of a dump and let you scroll back to investigate your logs after the fact, rather than drawing every line on the way. Ctrl+Shift+M switches between the `auto`, `live`, `jump` and `log` modes.

## Installing

You need Linux with Wayland and a graphics driver with Vulkan 1.3. Playing video also needs `ffmpeg`.

Packages are on the [releases page](https://jit.ghostlypi.com/ghostlypi/rutty/releases), for `amd64` (`x86_64`), `arm64` (`aarch64`) and `riscv64`:

| For | Install |
| --- | --- |
| Fedora | `sudo dnf install ./rutty-<version>-1.<processor>.rpm` |
| Debian 12, Ubuntu 22.04 and later | `sudo apt install ./rutty_<version>-1_<processor>.deb` |
| Other Linux with glibc 2.35 or later | unpack the `.tar.gz` anywhere and start `bin/rutty` |

To build them yourself you need `podman`. rutty comes in three repositories, and this one fetches the others:

```sh
git submodule update --init   # the emulator and the viewer
./package.sh amd64            # or arm64, riscv64, or nothing for all three; into dist/
```

Anywhere else, or just to try it:

```sh
git submodule update --init term view
cargo build --release
./target/release/rutty
```

### macOS

`./package-mac.sh` makes an app for Apple silicon with macOS 26 or later, and one for older Macs; see
[BUILD.md](BUILD.md).

Not supported: X11.

## The parts

| Repository | What | Here |
| --- | --- | --- |
| rutty | the terminal's window: drawing, keys, settings, packages | |
| [rutty-terminal](https://jit.ghostlypi.com/ghostlypi/rutty-terminal) | the emulator: what programs print, the screen, history | `term/` |
| [rutty-viewer](https://jit.ghostlypi.com/ghostlypi/rutty-viewer) | `rutty-view`, for pictures and video | `view/` |

## Honorable Mentions
aehmttw -- Graphics Guru\
tap -- For his work on GPU Busy which was instrumental in benchmarking\
ghostty team -- For setting a competitive benchmark, and for tests that rutty learns from\
alacritty team -- for a 5 star cross platform terminal emulator, whose terminal code rutty was built on until 0.1.4, and is still tested against\
zellij team -- for the multiplexer that shipped with rutty until 0.1.7

## Acknowledgments

rutty stands on other people's work:

**Drawing:** [ash](https://github.com/ash-rs/ash) for Vulkan, [naga](https://github.com/gfx-rs/wgpu) for compiling the shaders, [winit](https://github.com/rust-windowing/winit) for the window, and [Mesa](https://mesa3d.org), whose drivers we measure on and whose lavapipe lets the tests run without a graphics card.\
**Text:** [skrifa](https://github.com/googlefonts/fontations), [swash](https://github.com/dfrg/swash) and [tiny-skia](https://github.com/linebender/tiny-skia) turn fonts into pixels.\
**Pictures and video:** [image](https://github.com/image-rs/image), [resvg](https://github.com/linebender/resvg), [fast_image_resize](https://github.com/Cykooz/fast_image_resize) and [FFmpeg](https://ffmpeg.org).\
**Everything in between:** [smithay-clipboard](https://github.com/Smithay/smithay-clipboard), [polling](https://github.com/smol-rs/polling), [memchr](https://github.com/BurntSushi/memchr), [serde_json](https://github.com/serde-rs/json), [toml](https://github.com/toml-rs/toml), [miniz_oxide](https://github.com/Frommi/miniz_oxide), and the [Rust](https://www.rust-lang.org) project itself.\
**Protocols:** [Kitty](https://sw.kovidgoyal.net/kitty/), for the graphics and keyboard protocols that rutty speaks.\
**Tests:** cases from [Ghostty](https://github.com/ghostty-org/ghostty) (MIT), [libvterm](https://github.com/neovim/libvterm) (MIT, by Paul Evans) and [Alacritty](https://github.com/alacritty/alacritty) (Apache 2.0) keep the emulator honest; their licences are in `term/tests/LICENSES`. The window tests run on GNOME's [Mutter](https://gitlab.gnome.org/GNOME/mutter).

## License

[BSD 3-Clause](LICENSE), and so are the emulator and the viewer.

[^1]: In `log` mode, once you scroll back to read: when the scrollback is full, the program waits for you instead of pushing lines out. Otherwise rutty keeps as many lines as your history setting allows.
