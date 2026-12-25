# Keys and buttons

## Simple binds

```stav
binds {
  "Mod+Q" = close_window
  "Mod+Left" = focus(left)
  "Mod+Shift+Left" = move(left)
  "Mod+Equal" = width(by_share(0.1))
  "Mod+MouseLeft" = drag_to_move
  "Mod+ScrollDown" = show_workspace(next)
}
```

A bind is modifiers and a key, joined by `+`. The modifiers are `Mod`, `Super`, `Alt`, `AltGr`, `Ctrl` and `Shift`. `Mod` is the Super key unless you set `mod_key = alt`.

| To name | Write |
| --- | --- |
| A key | What it gives without modifiers, so `Mod+Shift+1` and not `Mod+Shift+exclam` |
| A key by its place | `Mod+code:24` |
| A button of the mouse | `MouseLeft`, `MouseRight`, `MouseMiddle`, `MouseBack`, `MouseForward` or `button:277` |
| The wheel | `ScrollUp`, `ScrollDown`, `ScrollLeft`, `ScrollRight` |
| Keys after each other | `Mod+K, Mod+C` |

`show_binds()` shows a list of all binds, and the next key hides it. Every [action](/reference/actions) is in the reference.

## Binds with options

Use a `bind` block for several actions, or for one that needs an option:

```stav
bind "XF86AudioRaiseVolume" {
  run = [spawn(["wpctl", "set-volume", "@DEFAULT_AUDIO_SINK@", "5%+"])]
  title = "Louder"
  repeat = true
  when_locked = true
}
```

| Option | What it does |
| --- | --- |
| `title` | The description in the list of binds |
| `repeat` | Runs it again and again while the key is held |
| `when_locked` | Lets it work on the lock screen |
| `cooldown_ms` | Ignores the key for a while after it ran |
| `inhibitable = false` | Keeps the key even from windows that take all keys |

## Modes

A mode replaces all other binds until you leave it:

```stav
binds { "Mod+R" = enter_mode("resize") }

mode resize {
  binds = {
    "Left" = width(by_px(-40)),
    "Right" = width(by_px(40)),
    "Escape" = leave_mode,
  }
  timeout_ms = 5000
}
```
