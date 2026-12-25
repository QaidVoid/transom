# Layouts

Every workspace has a layout of its own. `layout.usual` names the one that new workspaces get.

```stav
layout {
  usual = scroller
  border = 2
  gaps = { inner = 8, outer = 8, none_when_alone = true }
}

binds {
  "Mod+S" = set_layout(scroller)
  "Mod+T" = set_layout(tile)
  "Mod+O" = set_layout(monocle)
}
```

| Layout | How it arranges windows |
| --- | --- |
| `scroller` | Columns on an endless strip. A new window never makes the others smaller. |
| `tile` | One large area for the main window, and a stack beside it |
| `monocle` | One window at a time, as large as possible |
| `floating` | Every window [floats](/windows/floating) |

## Scroller

A column can contain several windows. The view moves so that you always see the focused one.

| Action | What it does |
| --- | --- |
| `take_next_in`, `put_last_out` | Take the next window into this column, or put the last one out of it |
| `cycle_width()` | Go to the next of the preset widths |
| `toggle_full_width` | Fill the whole width, or go back |
| `toggle_tabbed` | Show one window of the column at a time |
| `center` | Move the view so that the column is in the center |

```stav
layout {
  scroller {
    default_width = share(0.5)
    preset_widths = [share(0.33), share(0.5), share(0.67), px(1200)]
    centering = on_overflow
  }
}
```

## Tile

The main area is on the left unless you set another `side`. `promote` swaps the focused window into it, and `add_masters(1)` lets it have more than one window.

```stav
layout { tile { side = left, share = 0.6, masters = 1 } }
```

## Sizes

A length is a part of the space, such as `share(0.5)`, or a number of logical pixels, such as `px(800)`. A bind can change a size by a part or by pixels:

```stav
binds {
  "Mod+Equal" = width(by_share(0.1))
  "Mod+Minus" = width(by_share(-0.1))
  "Mod+Shift+Equal" = height(by_px(40))
}
```
