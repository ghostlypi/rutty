# Default keybinds

- [rutty](#rutty): the terminal itself
- [rutty-view](#rutty-view): pictures, video and music

The keys for panes and tabs are Zellij's. When Zellij runs in rutty, they are for Zellij.

## rutty

| Key | Does | Action name |
| --- | --- | --- |
| Ctrl+Shift+C | copy | `Copy` |
| Ctrl+Shift+V | paste | `Paste` |
| Shift+Insert, middle click | paste the selection | `PasteSelection` |
| Ctrl+Shift+M | next output mode: auto, live, jump, log | `NextOutputMode` |
| Ctrl+= or Ctrl++ | larger text | `IncreaseFontSize` |
| Ctrl+- | smaller text | `DecreaseFontSize` |
| Ctrl+0 | normal text size | `ResetFontSize` |
| Shift+PageUp, Shift+PageDown | scroll a page | `ScrollPageUp`, `ScrollPageDown` |
| Shift+Home, Shift+End | scroll to the top, the bottom | `ScrollToTop`, `ScrollToBottom` |
| Ctrl+Shift+Up, Ctrl+Shift+Down | go to the error before, the next one | `PreviousError`, `NextError` |
| Ctrl+Shift+PageUp, Ctrl+Shift+PageDown | go to the command before, the next one | `PreviousCommand`, `NextCommand` |
| Ctrl+click | open a link | |
| Ctrl+Shift+click | open a link where the program uses the mouse, as Zellij does | |
| Shift+drag | select text, even there | |
| Right click | menu of a pane or a tab | |
| Shift+right click | the same where the program uses the mouse | |
| not bound | go straight to one mode | `OutputAuto`, `OutputLive`, `OutputJump`, `OutputLog` |

### Panes and tabs

The first key starts a group, and then each key does something until Esc, Enter or the first key again. The last row
shows what there is. A key that means nothing there ends it too and goes to the program, as do a click and five seconds
without a key.

**At any time**

| Key | Does | Action name |
| --- | --- | --- |
| Ctrl+P, Ctrl+T, Ctrl+N, Ctrl+H, Ctrl+S, Ctrl+O | keys for panes, tabs, resizing, moving, scrolling, windows | `PaneKeys`, `TabKeys`, `ResizeKeys`, `MoveKeys`, `ScrollKeys`, `SessionKeys` |
| Ctrl+G | all keys go to the program, until Ctrl+G | `LockKeys`, `NormalKeys` |
| Ctrl+Q | close the window; all in it goes on | `CloseWindow` |
| Alt+N | new pane | `NewPane` |
| Alt+F | show or hide floating panes, or open the first | `ShowFloatingPanes` |
| Alt+arrows, Alt+H J K L | go to the pane on that side; left and right also to the next tab | `FocusLeftOrTab`, `FocusRightOrTab`, `FocusUp`, `FocusDown` |
| Alt+=, Alt+- | larger, smaller | `GrowRight`, `ShrinkRight` |
| Alt+I, Alt+O | move the tab left, right | `MoveTabLeft`, `MoveTabRight` |

**Panes: Ctrl+P, then**

| Key | Does | Action name |
| --- | --- | --- |
| N, R, D | new pane where there is room, on the right, below | `NewPane`, `NewPaneRight`, `NewPaneDown` |
| arrows, H J K L | go to the pane on that side | `FocusLeft`, `FocusRight`, `FocusUp`, `FocusDown` |
| P | go to the next pane | `FocusNext` |
| X | close it | `ClosePane` |
| F | give it the whole window, or not any more | `ZoomPane` |
| W | show or hide floating panes | `ShowFloatingPanes` |
| E | let it float, or put it back | `FloatPane` |
| I | keep it on top when the others are hidden | `PinPane` |

**Tabs: Ctrl+T, then**

| Key | Does | Action name |
| --- | --- | --- |
| N, X | new tab, close it | `NewTab`, `CloseTab` |
| R | rename it | `RenameTab` |
| arrows, H J K L | previous, next | `PreviousTab`, `NextTab` |
| 1 to 9 | go to that one | `Tab1` to `Tab9` |
| Tab | the one before | `LastTab` |
| B | move the pane to a tab of its own | `PaneToNewTab` |

**Resizing: Ctrl+N, then** arrows or H J K L to grow on that side (`GrowLeft` and so on), with Shift to shrink
(`ShrinkLeft`), `+` and `-`.

**Moving: Ctrl+H, then** arrows or H J K L (`MovePaneLeft` and so on).

**Scrolling: Ctrl+S, then**

| Key | Does | Action name |
| --- | --- | --- |
| Up, Down, K, J | a line | `ScrollLineUp`, `ScrollLineDown` |
| U, D | half a page | `ScrollHalfPageUp`, `ScrollHalfPageDown` |
| PageUp, PageDown, Left, Right, H, L, Ctrl+B, Ctrl+F | a page | `ScrollPageUp`, `ScrollPageDown` |
| E, Shift+E | error before, next one | `PreviousError`, `NextError` |
| C, Shift+C | command before, next one | `PreviousCommand`, `NextCommand` |
| Ctrl+C | to the end | `ScrollToBottom` |

**Windows: Ctrl+O, then**

| Key | Does | Action name |
| --- | --- | --- |
| D | close the window; all in it goes on | `CloseWindow` |
| N | new window | `NewWindow` |
| M | move the pane to a window of its own | `PaneToNewWindow` |

Not bound: `NewPaneLeft`, `NewPaneUp`, `NewFloatingPane`.

### On a Mac

These work as well:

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

**Video and music**

| Key | Does |
| --- | --- |
| Space | pause |
| Left, Right | back, forward 5 seconds |
| Down, Up | back, forward 1 minute |
| Home | start |
| . | next frame, while paused; video only |
| 9, 0 | quieter, louder |
| M | mute |
| L | repeat |
