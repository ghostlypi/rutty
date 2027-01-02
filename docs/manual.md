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

An update takes over what is running: windows that are open stay with the old version until you close
them, and come back in the new one.

The package has rutty, rutty-view, the launcher entry and the icon. Raise `version` in `Cargo.toml` for a new one;
for the same version again, use `dnf reinstall`.

## On a Mac

[BUILD.md](../BUILD.md) says how to make the app. What is different there:

- Each window is a program of its own. Cmd+N opens another.
- Closing a window ends what runs in it. Only on Linux does that go on, see [Closing a window](#closing-a-window).
- The shell is started as a login shell, which is what sets `PATH`.
- Option types characters such as `@` or `€`, as the keyboard has them. To make it Alt, for Zellij's keys
  for example: `"window": { "option_as_alt": "Both" }`, or `"OnlyLeft"` or `"OnlyRight"`.
- Without a font in the settings it is Menlo.
- Each frame is drawn whole, since Metal does not keep the last one.
- Videos have no sound, and the processor decodes them. Music does not play yet.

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
      "single_pane": false, // rutty only; true for the most speed, see Panes and tabs
      "restore": "layout", // after the computer was off; or "text" / "off" (rutty only; see below)
      "scrolling": { "history": 10000, "commands": 5 }, // lines, at most 100000; see Memory
      "output": { "mode": "auto", "fps": "vsync" }, // rutty only; see below
      "viewer": { "decode": "auto", "volume": 100, "loop": false }, // for rutty-view
      "terminal": { "shell": { "program": "/bin/bash", "args": ["-i"] } },
      "colors": { "primary": { "background": "#1e1e1e", "foreground": "#26a269" } },
      "keyboard": { "bindings": [{ "key": "Return", "mods": "Shift", "chars": "\u001b\r" }] }
    }

Colours also take `normal`, `bright` and `dim` (black to white) and `cursor.cursor`. Other
Alacritty keys are ignored. Without that file, `rutty.toml` and then
`~/.config/alacritty/alacritty.toml` are used. Changes apply to new windows.

## Keys

See [default keybinds](default-keybinds.md) for the keys and their action names. Change them with Alacritty's `keyboard.bindings`; yours win
over the defaults:

    "keyboard": { "bindings": [
      { "key": "L", "mods": "Alt|Shift", "action": "NextOutputMode" },
      { "key": "M", "mods": "Control|Shift", "action": "ReceiveChar" }, // unbind: programs get it
      { "key": "Return", "mods": "Shift", "chars": "\u001b\r" }        // send text
    ] }

`mods` combines `Control`, `Shift`, `Alt` and `Super` with `|`. `None` makes a key do nothing.

The keys for panes and tabs come in groups: Ctrl+P starts the one for panes, and then N is a new pane. `"keys"` says
which group a key of yours is in. With `"Normal"` it works in all groups, but not while the keys are locked; without `"keys"` it
always works:

    { "key": "V", "keys": "Pane", "action": "NewPaneRight" }, // after Ctrl+P
    { "key": "T", "mods": "Alt", "action": "TabKeys" },       // another key for a group
    { "key": "P", "mods": "Control", "action": "ReceiveChar" } // Ctrl+P is the program's again

Groups are `Normal`, `Locked`, `Pane`, `Tab`, `Resize`, `Move`, `Scroll` and `Session`. To have none of these keys, and
only those of your own:

    "keyboard": { "pane_keys": false }

Ctrl+click opens a link. Where a program uses the mouse, as Zellij does, that is
Ctrl+Shift+click, since Ctrl+click belongs to the program. `"mouse": { "open_link": "Alt" }`
changes the modifier and `"None"` turns it off. Shift+drag always selects text.

## Panes and tabs

Each pane is a shell of its own, with its own history and output mode. A right click opens a menu with everything one
can do with it. Where a program uses the mouse, that is Shift and a right click.

| With the mouse | |
| --- | --- |
| click a pane | type there |
| drag the line between two | make one larger |
| click a tab, or the `+` | go there, or open a new one |
| drag a tab, double-click it, right-click it | move it, rename it, more |
| click a key in the last row | the same as pressing it |
| click a button at the right end of the bar | split right, split down, or open the menu |
| drag a floating pane's upper edge, or its right or lower one | move it, or resize it |

`"tabs"` says what the two bars look like:

    "tabs": { "bar": "always", "shape": "round", "buttons": true, "hints": "always" }

`"bar": "auto"` shows it only when there are several tabs, `"hints": "auto"` the keys in the last row only after the first
one. `shape` is `"round"`, `"chevron"` as in Zellij, or `"square"`.
The colors of what rutty draws itself follow those of the text, unless `"colors"` has others:

    "colors": { "ui": { "background": "#1e1e1e", "foreground": "#f5e6d3", "accent": "#ff7f50" } }

| In `"ui"` | |
| --- | --- |
| `background`, `foreground` | the bar, the menu and the hints in the last row |
| `tab_background`, `tab_foreground` | a tab |
| `active_tab_background`, `active_tab_foreground` | the tab you are in, and what the mouse is over in the menu |
| `accent` | the tab you are in and the keys in the hints, unless they have their own |
| `line`, `active_line` | lines between panes, and around the one you are in |
| `bell` | the name of a tab that rang |

A tab that rang is yellow. Floating panes lie over the
others. Alt+F hides and shows them, apart from those that you pin.

New panes and tabs start in the folder of the one you are in. A pane closes when its shell ends. Closing one in which
something still runs takes the key twice, and the menu says what would end.

The keys are [Zellij's](default-keybinds.md#panes-and-tabs). The last row says what there is, and after the first key
what the others do. When Zellij itself runs in a pane, these keys go to Zellij. Ctrl+G gives all keys to the program until you press it again.

### One pane only

    "single_pane": true

This is for the most speed: no bars, no panes, no tabs, and a [fixed history](#memory), unless `scrolling.commands` says
otherwise. The keys for panes and tabs go to the program. For another shell, open another window. It is off by default.
Panes that are still there from before stay, with the bar, until they are closed.

## Closing a window

**Closing a window ends nothing.** Everything in it goes on, and when you open rutty again the window is back as it was:
tabs, panes, what was written, and the programs, which did not notice. If several were closed, all of them come back. If
none was, you get a new one. Only the end of its shell ends a pane: type `exit` or Ctrl+D.

`rutty --new-window`, `-e` and `--working-directory` always open a new one.

A pane can also move to another window while its program runs: from the menu, or with Ctrl+O, M into one of its own.

This is the work of a small process, `rutty --keeper`. It does nothing while there are windows, needs about 2 MB, and ends
with the last pane. It also catches what is left when a window crashes. Then the last second of what was written may be
missing.

When the computer is switched off, programs end. What comes back then is up to you:

    "restore": "layout"

| | After the computer was off |
| --- | --- |
| `"layout"`, the default | the same windows, tabs and panes, with new shells in the same folders |
| `"text"` | and what was written in them, which is kept on disk for that, in `~/.local/state/rutty` |
| `"off"` | nothing |

The keeper needs Linux.

## A lot of output at once

    "output": { "mode": "auto", "fps": "vsync" }

or `--output` and `--fps`. `NextOutputMode` (Ctrl+Shift+M) switches the mode of a pane, as does its menu. `fps` is for
all panes together.

| Mode | A big dump | Scrolled back |
| --- | --- | --- |
| `auto`, the default | drawn as it streams, at `fps`; 10 times a second [while the computer is busy](#while-the-computer-is-busy) | text stays put until it leaves the scrollback |
| `live` | drawn as it streams, at `fps` | text stays put until it leaves the scrollback |
| `jump` | skipped, straight to the end (twice a second if it never pauses) | same |
| `log` | drawn as it streams, at `fps` | text stays put for good: when the scrollback is full the program waits, and carries on as you scroll down. Shift+End or typing catches up at once |

`fps` is `"vsync"`, a multiple such as `"2x"`, a number, or `"uncapped"`. Nothing is drawn
when nothing changes, whatever it says. Unfocused windows never outrun the display.

## While the computer is busy

When programs have to wait for a processor, as in a build on all cores, the mode `auto` gets out of their way. It reads
and keeps all output as always, so nothing is lost and no program waits for it, but draws at most 10 times a second, or
`fps` if that is lower. Meanwhile a tire rolls from pothole to pothole in a corner. Typing and scrolling are drawn at
full speed. The other modes do not change what they do. The tire is only drawn over the text, so it never ends up in
what you copy. This moves it or turns it off:

    "output": { "tire": "top-right" } // or "bottom-right", "top-left", "bottom-left", "off"

It goes by Linux's `/proc/pressure/cpu`, or by the number of running threads on systems without that. On a Mac it does
nothing yet.

## Finding errors

| Key | Goes to |
| --- | --- |
| Ctrl+Shift+Up, Ctrl+Shift+Down | the error before, the next one |
| Ctrl+Shift+PageUp, Ctrl+Shift+PageDown | the command before, the next one |
| Shift+End, or typing | the end |

This works while a build is still running: the text stays where it is, and output goes on below. The top right
corner says how many errors the command has, or which one you are at, as in `‹ 2 of 5 ›`. A click on an arrow goes there.

Errors are what compilers, linkers, test runners and crashed programs report as such, and commands that fail, other than
by Ctrl+C. rutty knows the latter only from shells that tell it (`OSC 133`), as bash and zsh do on Fedora. It goes by how
the text looks, so now and then it stops at a line that is none, or misses one.

Lines with errors are red. Only the drawing changes, not the text or what you copy, and text with a color of its own
keeps it. The colors default to your red; all of this is optional:

    "errors": { "highlight": true, "foreground": "#ff5555", "background": "#402020", "arrows": true }

Without `highlight` and `arrows` the keys work all the same.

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

## Images

The Kitty graphics protocol, directly and through Zellij: PNG, RGB and RGBA, sent inline, by
file or through shared memory. Images scroll with the text, and are only redrawn where
something changed.

Sixel images work too, for programs that know nothing better, also through Zellij. They are part of the
text: what is written over one replaces it there. rutty keeps up to 128 MB of them, and forgets the
oldest first.

`rutty-view` shows pictures and plays video and music. It is a separate program, built along with rutty
and on `PATH` inside it when it sits next to the `rutty` binary.

    rutty-view photo.jpg        # printed; stays in the scrollback
    rutty-view -b photo.jpg     # whole window, with zoom
    rutty-view ~/Pictures       # browse a folder
    rutty-view clip.mp4         # Space, arrows, m, 9 0, q
    rutty-view song.flac        # the same keys
    rutty-view ~/Music/Album    # one after the other; n, p
    curl -s ... | rutty-view -

Pictures (PNG, JPEG, GIF, WebP, SVG, TIFF, BMP, TGA, ICO, QOI, HDR, PNM) are decoded in Rust.
Video, music (MP3, FLAC, Ogg, Opus, AAC, WAV and what else ffmpeg knows), and AVIF, HEIC, JPEG XL and PSD, need `ffmpeg` and `ffprobe` installed. Sound goes
through PulseAudio or PipeWire.

With music comes its cover, if the file has one. At the end the next one starts, and after the last rutty-view ends. `l`
repeats the one that plays. It goes on while its tab is hidden.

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
may be used, in MB, by all panes of a window together. Each window has its own, also while it is closed. When it is full, the
oldest lines go even so, which takes millions of lines of ordinary text. They go from the pane that was quiet for longest,
then from other quiet ones, then from those with output, and from the pane you are in last. Every pane keeps its last `history` lines,
what you have scrolled back to, and its share of half of `memory`, at most an eighth of it.
When less than an eighth of the computer's memory is free, commands get 32 MB at most.

A command starts where the shell says so (OSC 133, which fish sends by itself), or else when you
press Enter at the shell. What you do on another computer over SSH is one command, `ssh`, unless the
shell there says where its own start. A pane that runs a program without a shell counts as one command.

A line that scrolls away is stored with 1, 4 or 8 bytes per character, depending on what is in it:
plain ASCII takes 1, colours take 8. It is compressed later (Zstandard), most logs to a tenth or less of their size:

- **While output pours in, or other programs need every processor, it waits.** A thread that only gets idle time
  compresses it in the next gap, a few hundred MB a second.
- **When too much waits it is urgent,** and compressed at once, by several threads. That is at five eighths of `memory`, or
  right away if the computer is short of memory. Output may be a little slower then.
- **Waiting never costs text.** Before the oldest lines go, everything is compressed.

So a flood of text may take up to `memory` for a moment, and a second later what it takes compressed.
Changing the width of a window wraps all of it anew: a third of a second for a few million lines.

| After a flood of text | Memory |
| --- | --- |
| 10,000 lines, `"commands": 0` | 35 to 39 MB |
| 100,000 lines, all coloured, `"commands": 0` | 87 MB |
| one command of 300 MB, random text | about 200 MB |
| one command of 150 MB, a system log | about 70 MB more than idle |

A pane more costs about 0.1 MB, and one in a closed window less, since all of its text is compressed.

(`scrolling.compact` of 0.1.3 is gone; it is ignored if your settings still have it.)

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
