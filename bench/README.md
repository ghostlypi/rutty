# Benchmarks

## The standard suite

    RUTTY=target/release/rutty bench/suite.py

Three benchmarks, each next to other terminals, one terminal at a time on a hidden screen:

| | rutty | next to |
| --- | --- | --- |
| **1 pane**, the table of the main README | one window | Alacritty, Ghostty |
| **2 panes**, side by side | its own panes | Alacritty + Zellij, Ghostty's splits |
| **4 panes**, two by two | its own panes | Alacritty + Zellij, Ghostty's splits |

All of them measure the same:

- **Text speed**: every pane prints 150 MB of coloured and then of plain text, all at once. The result is what all panes
  took in together, in MB/s, until the last one is done: each program asks the terminal a question after its text, which
  is answered once everything before it is read. Once with all cores free, and once with the terminal and its programs on
  two fast cores with at most 1 GB, and the screen on others.
- **Memory**: idle, and at most while 400 MB of text are printed, divided among the panes. It counts everything that
  belongs to the terminal: rutty's keeper and Zellij's server too, but not the programs in the panes. Shared libraries
  count in part (PSS).
- **Window appears**: until the first picture is on its way to the screen. Only with 1 pane: rutty and Ghostty have no
  option to start with more.

The window is 100x30 at 165 Hz and all settings are the defaults, except that Zellij does not show its tips and its
setup screen. Zellij is the official build 0.46.2, fetched once and checked, whatever is installed. The order is mixed
anew in each round. Results are medians of 5 rounds (3 for memory) with the lowest and highest, saved in `target/bench/`
as a table and as JSON, with the versions and the state of the computer.

It needs mutter, python3-gobject, systemd, Alacritty and Ghostty, and takes about 20 minutes. Leave the computer alone
meanwhile, and plugged in. `--panes 1` makes only one of the tables, `--quick` one round of each, and
`--also OLD=path/to/rutty` measures another build of rutty with the rest, and `--fixed` rutty with a fixed buffer too. On another processor than a Ryzen AI 9 HX 370,
set `--fast` to two fast cores and `--spare` to some others.

## Others

`readme/` has the scripts that made the README's table for 0.1.5, and `claims.sh` for its claims about output modes,
pictures in text and 4K video.

`term/compare/` times the emulator without a window, against Alacritty's.

The rest is raw material, saved from a temporary folder: it expects that folder in `$S`.

- `pty/`: how fast Linux hands over output, whatever the terminal does.
- `scripts/`: hidden-display runs. `env.sh` starts one; `cmpx.sh` and `eq.sh` compare terminals.
