# Default keybinds

- [rutty](#rutty): the terminal itself
- [rutty-view](#rutty-view): pictures and video

None of rutty's keys clash with Zellij's own.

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

[The manual](manual.md#keys) says how
to change these keys.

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
