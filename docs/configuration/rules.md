# Rules for windows and panels

A rule says what happens to some windows without being asked for.

```stav
rules = [
  { windows = [{ app_id = "org\\.gnome\\.Calculator" }], open = { floating = true } },
  { windows = [{ app_id = "firefox", title = "Picture-in-Picture" }],
    open = { floating = true, pin = output, focus = false } },
  { windows = [{ app_id = "thunderbird" }], open = { workspace = number(9) } },
]
```

When several rules say something about the same thing, the last one counts.

## Which windows

`windows` is a list of descriptions, and one of them has to fit. `except` lists windows that a rule is not about. The texts are regular expressions for the whole text, so `.*Chromium` fits a title that ends with it.

`transom msg pick` shows the `app_id`, the title and the tag of the window that you click on.

## What a rule can do

| Part | When it counts | Examples |
| --- | --- | --- |
| `open` | Once, when the window opens | `workspace`, `floating`, `position`, `width`, `maximized`, `focus`, `pin` |
| `live` | As long as the window is there | `hide_from`, `decorations`, `focus_requests`, `keep_clipboard` |

With `when`, the part `live` counts only in some states. This hides a window from recordings while it is on workspace 5:

```stav
rules = [{
  windows = [{ app_id = "notes" }],
  when = { workspace = number(5) },
  live = { hide_from = streams },
}]
```

All fields are in the reference under [WindowRule](/reference/settings#windowrule).

## Title bars

Programs that let the compositor choose draw no title bar. The rule `decorations = client` gives it back to some windows. Programs built with GTK draw one anyway.

## Rules for panels

Everything outside of windows counts as a panel, such as bars, launchers and notifications. `transom msg panels` lists their names.

```stav
panel_rules = [{ panels = [{ name = "notifications" }], live = { hide_from = streams } }]
```

## Try a rule before you use it

```sh
transom msg preview new.stav
```

This says which open windows the rules in that file would treat differently, and changes nothing.
