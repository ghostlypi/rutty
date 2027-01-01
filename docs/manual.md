# rutty manual

A small, fast terminal for Wayland, written in Rust on raw Vulkan 1.3.

    cargo build --release
    ./target/release/rutty

## How it stays fast

- **One triangle per frame.** The fragment shader finds its cell, reads 16 bytes and at most
  one glyph texel. There is no vertex data and no blending.
- **Only changed cells are redrawn.** Each swapchain image remembers what it is missing, so
  typing shades one row or less. Unchanged frames are not drawn, and idle costs no CPU.
- **At most one frame per display refresh**, however fast output arrives, using mailbox
  presentation so drawing never blocks.
- **Only one GPU driver is loaded**, in parallel with fonts and the shell. A sleeping
  discrete GPU is left asleep.

Terminal emulation is our own, in `term/`.

## Installing

    ./package.sh amd64                      # builds the .rpm, .deb and .tar.gz into dist/
    sudo dnf install ./dist/rutty-<version>-1.x86_64.rpm
    sudo dnf remove rutty

`./package.sh` alone builds for `arm64` and `riscv64` as well. It needs `podman`, and runs
`packaging/build.sh` in a system old enough for the result to run on others. On JitHub, pushing the tag
`v<version>` builds all of it and makes a release (`.forgejo/workflows/release.yml`).

The package has rutty, rutty-view, the bundled Zellij (in `/usr/lib/rutty`, so it does not
replace your own), the launcher entry and the icon. Raise `version` in `Cargo.toml` for a new one;
for the same version again, use `dnf reinstall`.

## On a Mac

[BUILD.md](../BUILD.md) says how to make the app. What is different there:

- Each window is a program of its own. Cmd+N opens another.
- The shell is started as a login shell, which is what sets `PATH`.
- Option types characters such as `@` or `€`, as the keyboard has them. To make it Alt, for Zellij's keys
  for example: `"window": { "option_as_alt": "Both" }`, or `"OnlyLeft"` or `"OnlyRight"`.
- `zellij` is the one in the app, unless the shell's start-up files put another first in `PATH`, as Homebrew's do.
- Without a font in the settings it is Menlo.
- Each frame is drawn whole, since Metal does not keep the last one.
- Videos have no sound, and the processor decodes them.
- There is no farewell at shutdown.

## Configuration

`~/.config/rutty/rutty.json`, with comments and trailing commas allowed. The keys are the same as
Alacritty's. To start from the settings you have now:

    mkdir -p ~/.config/rutty
    rutty --print-config > /tmp/rutty.json && mv /tmp/rutty.json ~/.config/rutty/rutty.json

Example:

    {
      "gpu": "auto", // the display's GPU; or "integrated" / "discrete" (rutty only)
      "font": { "size": 12, "normal": { "family": "JetBrains Mono" } },
      "window": { "padding": { "x": 6 }, "dimensions": { "columns": 200, "lines": 50 } },
      "scrolling": { "history": 10000, "commands": 5 }, // lines, at most 100000; see Memory
      "output": { "mode": "live", "fps": "vsync" }, // rutty only; see below
      "viewer": { "decode": "auto", "volume": 100, "loop": false }, // for rutty-view
      "terminal": { "shell": { "program": "/bin/bash", "args": ["-i", "-c", "zellij"] } },
      "colors": { "primary": { "background": "#1e1e1e", "foreground": "#26a269" } },
      "keyboard": { "bindings": [{ "key": "Return", "mods": "Shift", "chars": "\u001b\r" }] }
    }

Colours also take `normal`, `bright` and `dim` (black to white) and `cursor.cursor`. Other
Alacritty keys are ignored. Without that file, `rutty.toml` and then
`~/.config/alacritty/alacritty.toml` are used. Changes apply to new windows.

## Keys

See [default keybinds](default-keybinds.md) for the keys and their action names.

None of these are Zellij keys. Change them with Alacritty's `keyboard.bindings`; yours win
over the defaults:

    "keyboard": { "bindings": [
      { "key": "L", "mods": "Alt|Shift", "action": "NextOutputMode" },
      { "key": "M", "mods": "Control|Shift", "action": "ReceiveChar" }, // unbind: programs get it
      { "key": "Return", "mods": "Shift", "chars": "\u001b\r" }        // send text
    ] }

`mods` combines `Control`, `Shift`, `Alt` and `Super` with `|`. `None` makes a key do nothing.

Ctrl+click opens a link. Where a program uses the mouse, as Zellij does, that is
Ctrl+Shift+click, since Ctrl+click belongs to the program. `"mouse": { "open_link": "Alt" }`
changes the modifier and `"None"` turns it off. Shift+drag always selects text.

## A lot of output at once

    "output": { "mode": "live", "fps": "vsync" }

or `--output` and `--fps`. `NextOutputMode` (Ctrl+Shift+M) switches the mode in a running window; the title shows it.

| Mode | A big dump | Scrolled back |
| --- | --- | --- |
| `live` | drawn as it streams, at `fps` | text stays put until it leaves the scrollback |
| `jump` | skipped, straight to the end (twice a second if it never pauses) | same |
| `log` | drawn as it streams, at `fps` | text stays put for good: when the scrollback is full the program waits, and carries on as you scroll down. Shift+End or typing catches up at once |

`fps` is `"vsync"`, a multiple such as `"2x"`, a number, or `"uncapped"`. Nothing is drawn
when nothing changes, whatever it says. Unfocused windows never outrun the display.

In Zellij the scrollback is Zellij's, so there each pane has its own mode. The same keys switch
the pane in focus, and its frame and the window title say `[jump]` or `[log]`. New panes start
in the `output.mode` that was configured when the session was started. This needs the Zellij
that ships with rutty, in the session as well as in the window. It also
follows the window's `fps`, up to 1000. With several windows on one session, the fastest counts.

## Ligatures

With a font that has them, such as Fira Code, JetBrains Mono or Cascadia Code, symbols like `=>` and `!=` are
drawn as one. At the cursor you see the characters themselves. Letters are never joined, nor are
symbols that differ in color or style. This turns it off:

    "font": { "ligatures": false }

## Emoji and accents

What belongs together is one character: families, flags, skin tones, keycaps, and the syllables of
scripts such as Devanagari. Programs that count them differently, bash among them, can misplace the cursor while
you edit a line with such a character in it. This turns it off:

    "terminal": { "grapheme_clusters": false }

Programs can switch it themselves (mode 2027), as Zellij does.

## Chinese, Japanese and Korean

Text shows at the cursor while an input method (ibus, fcitx5) composes it, with its suggestions next to
it. The program gets it once you confirm.

## The clipboard

Programs can put text into the clipboard, and read what is in it (OSC 52), which lets `vim` on another
computer paste what you copied on this one. **Any program you run can read it then**, over SSH too, and
that may be a password. To refuse:

    "terminal": { "clipboard_read": false }

Zellij has its own switch, which is off: `dangerously_enable_paste_buffer_read true` in its settings.

## Images

The Kitty graphics protocol, directly and through Zellij: PNG, RGB and RGBA, sent inline, by
file or through shared memory. Images scroll with the text, and are only redrawn where
something changed.

Sixel images work too, for programs that know nothing better, also through Zellij. They are part of the
text: what is written over one replaces it there. rutty keeps up to 128 MB of them, and forgets the
oldest first.

`rutty-view` shows pictures and plays video. It is a separate program, built along with rutty
and on `PATH` inside it when it sits next to the `rutty` binary.

    rutty-view photo.jpg        # printed; stays in the scrollback
    rutty-view -b photo.jpg     # whole window, with zoom
    rutty-view ~/Pictures       # browse a folder
    rutty-view clip.mp4         # Space, arrows, m, 9 0, q
    curl -s ... | rutty-view -

Pictures (PNG, JPEG, GIF, WebP, SVG, TIFF, BMP, TGA, ICO, QOI, HDR, PNM) are decoded in Rust.
Video, and AVIF, HEIC, JPEG XL and PSD, need `ffmpeg` and `ffprobe` installed. Sound goes
through PulseAudio or PipeWire.

`viewer.decode` says which chip decodes video: `"auto"` (the AMD or Intel graphics card, never
waking an NVIDIA one), `"cpu"`, `"amd"`, `"intel"`, `"nvidia"`, or a device such as
`"/dev/dri/renderD128"`. Files the card cannot decode go to the processor. `--decode`,
`--volume` and `--loop` do the same for one run, and `--stats` says what was used.

`rutty-view --help` lists all keys. It works in other terminals
with Kitty graphics too.

## Memory

The history grows with what you run. It keeps the last 10,000 lines, and beyond that **all of the output
of the last 5 commands**, however long. Once a long command is no longer among those, its memory is given back.

    "scrolling": { "history": 10000, "commands": 5, "memory": 256 }

`history` is the number of lines to keep in any case. `"commands": 0` keeps only those, uncompressed. `memory` is the most that
may be used, in MB; when it is full, the oldest lines go even so, which takes millions of lines of ordinary text.

A command starts where the shell says so (OSC 133, which fish sends by itself), or else when you
press Enter at the shell. What you do on another computer over SSH is one command, `ssh`, unless the
shell there says where its own start. A window that runs a program without a shell counts as one command.

A line that scrolls away is stored with 1, 4 or 8 bytes per character, depending on what is in it:
plain ASCII takes 1, colours take 8. What is further back than the newest 1 MB is compressed (LZ4) by another thread,
most logs to a tenth or less of their size. Nothing is lost, and a long history does not slow output down.
Changing the width of a window wraps all of it anew: a third of a second for a few million lines.

| After a flood of text | Memory |
| --- | --- |
| 10,000 lines, `"commands": 0` | 35 to 39 MB |
| 100,000 lines, all coloured, `"commands": 0` | 87 MB |
| one command of 300 MB, random text | about 200 MB |
| one command of 150 MB, a system log | about 70 MB more than idle |

The bundled Zellij does the same for each of its panes, and takes these settings from the window that started
the session. There, `memory` is for all panes together, and `scroll_buffer_size` in Zellij's own settings wins over
`history`. Inside Zellij only its history is in use; rutty's stays empty. (`scrolling.compact` of 0.1.3 is
gone; it is ignored if your settings still have it.)

## Bundled Zellij

Inside rutty, `zellij` runs a copy that ships with it: 0.46.2 plus the output modes, frame rate and history above and a fix for floating panes
drifting away from the mouse when dragged into a window edge (the branch `rutty` in `zellij/`). This is temporary,
until a Zellij release has the fix. Outside rutty nothing changes.

    ./bundle-zellij.sh   # builds it into bundle/

rutty looks for it in `../lib/rutty/` next to its own `bin/`, then in this source tree. Without
one, or once `bundle/` is deleted, your own `zellij` is used. Sessions already running keep the
version they were started with.

## Shutdown

On reboot or power-off, rutty holds the machine for 1.5 s (a logind delay lock), asks Zellij to
detach if it is in the foreground, and leaves its goodbye on screen.

## Terminal emulation

`term/` is rutty's own emulator: reading what programs print, the screen, history and selection.
`term/compare/` runs random output through it and through Alacritty's emulator, and stops at the
first difference: `cargo run --release -- 1 10000` there compares 10,000 sessions.
`term/tests/` has cases from the tests of Ghostty, libvterm and Alacritty, and a list of what rutty
does differently. `tests/window/` tests
the window itself. `./ci.sh` runs all of it; see `tests/README.md`.

## Measuring

`--stats` prints GPU busy time and frame pacing on exit. `--bench` draws uncapped, whole
window then one row, and reports GPU busy time and FPS.

## Not supported

X11, animated images, and images behind text (they are drawn on top).
