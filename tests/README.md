# Tests

`./ci.sh` in the project's folder runs all of them, `term/ci.sh` those of the emulator alone. `MEASURE=1 ./ci.sh` also measures.
JitHub runs `./ci.sh` for every push (`.forgejo/workflows/ci.yml`).

| | What | Where |
| --- | --- | --- |
| emulator | cases of rutty's own and from Ghostty, libvterm and Alacritty | `term/tests/` |
| compare | random output, against Alacritty's emulator | `term/compare/` |
| window | rutty itself: real keys and mouse, exact pixels | `tests/window/run.py` |
| measure | speed, memory, start, idling, 4K video | `tests/window/run.py --measure` |

The window tests open rutty on a hidden GNOME screen of their own, with their own settings and home;
nothing shows up and no running rutty is touched. They need `mutter`,
`pipewire`, `python3-gobject` and, for one of them, `vulkan-validation-layers`. A graphics card is
not needed.

To rutty the computer never seems busy there, unless a test sets `s.busy`: `RUTTY_PRESSURE` names a file to
read instead of `/proc/pressure/cpu`.

They have no keeper, so that closing a window ends what is in it, unless a test passes `env=s.keep()`: that is one of the
test's own, which ends with it. `RUTTY_KEEPER` says where its socket is, or `off`, and `RUTTY_VERSION` lets a rutty
pass for another version, for testing updates.

    tests/window/run.py log_mode_waits_for_the_reader     # one of them
    KEEP=/tmp/a.ppm tests/window/run.py pictures_in_text  # and keep its picture
    RUTTY=/usr/bin/rutty tests/window/run.py              # another build

**Every bug that is fixed gets a test**: a case in `term/tests/cases/rutty.case` if it is about what
the terminal contains, a function in `run.py` if it is about the window.

Measuring keeps this computer's best results in `target/ci/best.json` and fails when one gets 15 %
worse. Delete that file after a change that is meant to cost something. The limits on memory (14 MB
idle without the graphics libraries, 64 in a flood with them, 95 with 100,000 lines of history, 256 for a command of 300 MB that is kept whole) and on
idling (no frames, no processor time) are fixed.

`tests/fonts` has the ASCII part of [Fira Code](https://github.com/tonsky/FiraCode) (`OFL.txt` is its license), for
the tests of ligatures. It is not part of rutty.

`tests/composing/run.sh` types Chinese, Korean and Japanese with a real input method, in a container.
