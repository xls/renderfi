# Screen reader tests by hand

The automatic tests drive each bridge the way a screen reader would
(`crates/rf-access/tests`, the `*_map` unit tests, `web/tests/access.mjs`).
They cannot tell whether a real screen reader *says* the right thing. This
list is for a person with a real screen reader. Do it before a release, and
after a change to `rf-access`, `rf-widgets` roles, or the window code.

## What to run

Use the showcase (`cargo run --release -p showcase`): it has buttons,
checkboxes, fields, sliders, a tree-view, a data grid, dialogs, menus and
toasts. On the web, build it with `scripts/build_web.sh showcase` and open
the page.

| OS | Screen reader | Start it | Notes |
|---|---|---|---|
| Linux | Orca | `orca`, or Super+Alt+S (GNOME) | Start Orca first or after the app; the bridge turns on by itself. `RF_ACCESSIBILITY=1` forces it on (Accerciser). |
| Windows | Narrator | Ctrl+Win+Enter | Also try NVDA (free). Accessibility Insights for Windows shows the UIA tree. |
| Windows | NVDA | Ctrl+Alt+N | Browse mode off (NVDA+Space) in the app. |
| macOS | VoiceOver | Cmd+F5 | VO = Ctrl+Option. Accessibility Inspector (Xcode) shows the tree. |
| Web | NVDA + Firefox/Chrome, VoiceOver + Safari | | First press the hidden "Turn on screen reader support" button (Tab to it), or load the page with accessibility on. |

## Checks

For each item: what to do, then what you should hear. "Hear" means the
screen reader says it (or shows it in its speech viewer).

### 1. Start and window

- Start the app with the screen reader on. You hear the window title.
- Switch to another app and back. You hear the window title again and the
  focused control.
- (Linux) Start the screen reader after the app. The app is still found
  (Orca: Insert+H, then list the apps; or Alt+Tab to it).

### 2. Buttons

- Tab to a button. You hear its name and "button".
- Press it with the screen reader's own command (Orca: Enter or Space;
  Narrator: Caps+Enter; NVDA: Enter; VoiceOver: VO+Space). The button acts
  (the same as a click).
- A disabled button says "dimmed" or "unavailable".

### 3. Checkbox and switch

- Tab to a checkbox. You hear its name, "check box" and "checked" or "not
  checked".
- Toggle it with the screen reader command. You hear the new state at once.
- Toggle it with Space (keyboard). You hear the new state too.

### 4. Text field: typing and caret

- Tab to a field. You hear its label (not the placeholder, when a label is
  there), "edit" or "text field", and its text.
- Type "hello". You hear each letter (key echo).
- Press Left twice. You hear "l", then "l" (the letter at the caret).
- Ctrl+Left / Ctrl+Right (Option+Left/Right on macOS): you hear words.
- Shift+Home: you hear the selected text ("selected").
- Backspace: you hear the deleted letter.
- Read the whole line (Orca: KP8 / Insert+Up; NVDA: NVDA+Up; VoiceOver:
  VO+L). You hear the whole text.
- A field with an error message (a form with a broken rule): after the name
  you hear the error text.
- A password field says "password" or "secure text field" and never the
  letters.

### 5. Slider and number field

- Tab to a slider. You hear its name, "slider" and its value.
- Arrow Up/Right: you hear the new value.
- Screen reader increase/decrease (VoiceOver: VO+Up/Down... Narrator and
  NVDA: arrows): the value changes by one step and you hear it.
- Set a value directly where the screen reader allows it (Orca: no; NVDA
  object navigation: no; Accessibility Insights / Accerciser: yes). The
  slider moves.

### 6. Tree view: expand and collapse

- Tab into the tree. You hear "tree", the focused item, "collapsed" or
  "expanded", and its level.
- Right arrow on a closed folder: you hear "expanded"; the children show.
- Left arrow: you hear "collapsed".
- Use the screen reader's expand command (Narrator: Caps+Enter on the item
  toggles; VoiceOver: VO+\ opens/closes a row; Orca: the "expand" action
  in the actions list, Insert+Shift+A). The item opens and you hear it.
- Down arrow through items: each is said with its position ("3 of 10" where
  the screen reader says it).

### 7. Data grid: cell navigation

- Tab into the grid. You hear "table" or "grid", the number of rows and
  columns.
- Move with the arrow keys. You hear the cell text, and when the column
  changes the column header ("Qty").
- Table navigation commands (NVDA: Ctrl+Alt+arrows; VoiceOver: VO+arrows;
  Orca: Alt+Shift+arrows) move one cell and say row and column.
- Scroll far down with Page Down. The new rows are read; the row number is
  the real one (row 400, not row 4).

### 8. Dialogs

- Open a dialog. You hear "dialog" and its title, then the focused control
  inside it.
- Tab cycles inside the dialog only. The screen reader's review commands do
  not reach what is behind a modal dialog.
- Escape closes it. The focus goes back to the control that opened it and
  you hear that control.
- An alert dialog ("Delete file?") says "alert" and its message.

### 9. Menus

- Open the menu bar (Alt or F10) or a context menu (Shift+F10 or the Menu
  key). You hear "menu" and the first item.
- Up/Down: you hear each item; a checkable item says checked/not checked;
  an item with a submenu says "submenu".
- Right opens a submenu; Escape closes it and you hear the parent item.
- Enter runs the item.

### 10. Toasts (live announcements)

- Do something that shows an info toast ("File saved"). You hear the text
  after what is being said now, without the focus moving.
- An error toast is an alert: you hear it at once, cutting in.
- A toast's close button is not read as part of the message.

### 11. Pointer and review

- Move the mouse over controls (Orca: mouse review on; Narrator: mouse
  mode; VoiceOver: "speak under mouse"). You hear the control under the
  pointer. On Wayland, Orca's positions are relative to the window, so this
  can be off; X11, Windows and macOS give screen positions.
- The screen reader's focus rectangle (VoiceOver cursor, Narrator box) is
  drawn around the right control, also after scrolling.

### 12. Cost when off

- Without a screen reader, the app's CPU use at idle and during an
  animation is the same as with `RF_ACCESSIBILITY=0`.
- Turn the screen reader off while the app runs (Linux, macOS): the app
  stops building trees (the profiler's `ui.accessibility` zone goes quiet).

## What to write down

For each failure: the OS and version, the screen reader and version, the
step, what you heard, and what you expected. The tree as the app sees it
helps: run the app with the inspector panel open (`RF_INSPECTOR=open`) and use its
accessibility panel, or call `ui.dump_accessibility()`.
