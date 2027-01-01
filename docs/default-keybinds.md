# Default keybinds

- [rutty](#rutty): the terminal itself
- [Zellij](#zellij): panes, tabs and sessions, when you run the bundled Zellij
- [rutty-view](#rutty-view): pictures and video

None of rutty's keys clash with Zellij's.

## rutty

| Key | Does | Action name |
| --- | --- | --- |
| Ctrl+Shift+C | copy | `Copy` |
| Ctrl+Shift+V | paste | `Paste` |
| Shift+Insert, middle click | paste the selection | `PasteSelection` |
| Ctrl+Shift+M | next output mode: live, jump, log | `NextOutputMode` |
| Ctrl+= or Ctrl++ | larger text | `IncreaseFontSize` |
| Ctrl+- | smaller text | `DecreaseFontSize` |
| Ctrl+0 | normal text size | `ResetFontSize` |
| Shift+PageUp, Shift+PageDown | scroll a page | `ScrollPageUp`, `ScrollPageDown` |
| Shift+Home, Shift+End | scroll to the top, the bottom | `ScrollToTop`, `ScrollToBottom` |
| Ctrl+click | open a link | |
| Ctrl+Shift+click | open a link where the program uses the mouse, as Zellij does | |
| Shift+drag | select text, even there | |
| not bound | go straight to one mode | `OutputLive`, `OutputJump`, `OutputLog` |

On a Mac these work as well:

| Key | Does |
| --- | --- |
| Cmd+C, Cmd+V | copy, paste |
| Cmd+=, Cmd+-, Cmd+0 | larger, smaller, normal text |
| Cmd+N, Cmd+W, Cmd+Q | new window, close, quit |
| Cmd+click | open a link, instead of Ctrl+click |

In Zellij, Ctrl+Shift+M changes the mode of the pane in focus. [The manual](manual.md#keys) says how
to change these keys.

## Zellij

These are Zellij's own defaults, with its settings untouched. Most start with a key that opens a
mode; the next key then acts. Esc or Enter leaves a mode.

| Key | Opens |
| --- | --- |
| Ctrl+P | pane mode |
| Ctrl+T | tab mode |
| Ctrl+N | resize mode |
| Ctrl+H | move mode |
| Ctrl+S | scroll and search mode |
| Ctrl+O | session mode |
| Ctrl+B | tmux mode, with tmux's keys |
| Ctrl+G | lock: every other key goes to the program, until Ctrl+G again |

**At any time**

| Key | Does |
| --- | --- |
| Alt+N | new pane |
| Alt+F | show or hide floating panes |
| Alt+arrows, Alt+H J K L | move between panes; left and right carry on to the next tab |
| Alt+=, Alt+- | larger, smaller pane |
| Alt+[, Alt+] | previous, next layout |
| Alt+I, Alt+O | move the tab left, right |
| Ctrl+Q | quit Zellij, ending everything in the session |

**Pane mode (Ctrl+P)**

| Key | Does |
| --- | --- |
| arrows, H J K L | move between panes |
| N, D, R | new pane: anywhere, below, to the right |
| A, S | new floating, stacked pane |
| X | close the pane |
| F | full screen |
| W | show or hide floating panes |
| E | float the pane, or put it back |
| C | rename |
| Z | show or hide frames |

**Tab mode (Ctrl+T)**

| Key | Does |
| --- | --- |
| arrows, H J K L | previous, next tab |
| 1 to 9 | go to that tab |
| Tab | the tab before this one |
| N, X, R | new, close, rename |
| B | move the pane to a tab of its own |
| S | type in all panes of the tab at once |

**Resize mode (Ctrl+N):** arrows or H J K L grow the pane that way, Shift+H J K L shrink it, = and - do both
for all sides. **Move mode (Ctrl+H):** arrows or H J K L move the pane.

**Scroll mode (Ctrl+S)**

| Key | Does |
| --- | --- |
| Up, Down, J, K | a line |
| PageUp, PageDown | a page |
| U, D | half a page |
| S | search; then N and P for the next and previous match |
| E | open the scrollback in your editor |
| Ctrl+C | back to the bottom |

**Session mode (Ctrl+O)**

| Key | Does |
| --- | --- |
| D | detach: close Zellij, but keep everything running |
| W | session manager |
| C | settings |

This is the everyday part. For all of them: `zellij setup --dump-keybinds default`.

## rutty-view

| Key | Does |
| --- | --- |
| Q, Esc | quit |
| N, P | next, previous file |

**Pictures**

| Key | Does |
| --- | --- |
| Left, Right | previous, next file; when zoomed in, move |
| Up, Down | move |
| +, - | zoom in, out |
| 0, 1 | fit the window, actual size |

**Video**

| Key | Does |
| --- | --- |
| Space | pause |
| Left, Right | back, forward 5 seconds |
| Down, Up | back, forward 1 minute |
| Home | start |
| . | next frame, while paused |
| 9, 0 | quieter, louder |
| M | mute |
| L | repeat |
