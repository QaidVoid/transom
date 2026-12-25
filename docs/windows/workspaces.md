# Workspaces and pinned windows

Every monitor has its own row of workspaces. They come when you need them and go when they are empty.

```stav
binds {
  "Mod+1" = show_workspace(number(1))
  "Mod+Shift+1" = send_to_workspace(number(1))
  "Mod+Page_Down" = show_workspace(next)
  "Mod+Tab" = show_workspace(last)
  "Mod+N" = show_workspace(on(next))
}
```

`on(next)` is the workspace of the next monitor. With `show_again_goes_back = true`, a second press on the same key returns to the workspace before.

## Workspaces that always exist

A `workspace` in the configuration keeps its number, so `show_workspace(number(3))` always goes to the same place.

```stav
program mail { command = ["thunderbird"] }

workspace mail { number = 3, output = "DP-1", layout = monocle, startup = ["mail"] }
```

The programs in its `startup` start when you go there for the first time. Their windows open there even if you are somewhere else by then, and they do not take you back.

With `dynamic_workspaces = false`, there are only these.

## Pinned windows

A pinned window stays in view on every workspace of its monitor, for example a video in a corner.

```stav
binds {
  "Mod+P" = toggle_pin()
  "Mod+Shift+P" = toggle_pin(everywhere)
  "Mod+Ctrl+P" = pin(workspaces([number(1), number(3)]))
}
```

| Where | What it means |
| --- | --- |
| `output` | Every workspace of its monitor |
| `everywhere` | It also goes to the monitor that you use |
| `workspaces([…])` | Only these |

The [rule](/configuration/rules) `pin = output` does this from the start. A pinned window has a border of its own color and stays above the others, also above a fullscreen one unless `layout.floating.pins_over_fullscreen` is `false`.
