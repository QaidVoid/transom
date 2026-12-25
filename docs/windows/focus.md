# Focus and attention

A click gives the focus to a window. With `focus_follows_pointer = true`, the pointer does that without a click.

```stav
binds {
  "Mod+Left" = focus(left)
  "Mod+Tab" = focus_window(last)
  "Mod+U" = focus_window(urgent)
  "Mod+Space" = focus_other_layer
}
```

`focus_other_layer` goes from the tiled windows to the floating ones and back.

## Who gets it by itself

| What happens | What Transom does |
| --- | --- |
| A new window opens | It gets the focus, unless you typed into another program after you started this one |
| An open program asks for it, such as a browser with a new link | It gets the focus when you just pressed a key or a button in the program that sent you there. Otherwise it is marked as urgent. |
| A program rings the bell, as a terminal does | Its window is marked as urgent |
| A dialog of another program opens, such as a file chooser | It opens above the window that it is for, and gets the focus |
| A modal dialog is open | It keeps the focus until you close it |

## Change it for some windows

```stav
rules = [
  { windows = [{ app_id = "chat" }], open = { focus = false }, live = { focus_requests = urgent } },
  { windows = [{ app_id = "noisy" }], live = { focus_requests = ignore } },
]
```

`focus` in `open` decides about new windows, and `focus_requests` about windows that ask later and about the bell.
