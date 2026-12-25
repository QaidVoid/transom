# Floating windows

`float()` lets a window float above the others, or puts it back among them. Dialogs float by themselves.

## With the mouse

Hold `Mod` and drag with the left button to move a window, or with the right one to change its size.

| Drop it at | What it gets |
| --- | --- |
| The left or right edge | That half |
| Near a corner | That quarter |
| The upper edge | The whole space |
| The lower edge | The lower half |

A frame shows the result before you let go. On the way, the window sticks to the edges of the monitor and of other floating windows.

| While you drag | What it does |
| --- | --- |
| Hold `Shift` | Turns all of this off |
| Hold `Ctrl` | A floating window becomes a tile when you drop it, and a tile floats |

Press these keys after the button.

## With the keyboard

| Action | What it does |
| --- | --- |
| `snap(left)`, `snap(upper_right)` | Take a half or a quarter. A second press goes back. |
| `push(left)` | Move to the next edge |
| `stretch(right, 40)` | Move one edge of the window |
| `stretch_to_edge(right)` | Move one edge of the window to the next edge |
| `place(center(), center())` | Go to a place |
| `raise`, `lower` | Go above or below the other floating windows |

## Where a window opens

A floating window opens where it covers the others the least, and a dialog above its parent. When you moved or resized one, the next window of the same program on that monitor opens there again, until the session ends. A [rule](/configuration/rules) with a place or a size wins over that.

```stav
layout {
  floating {
    place = center
    remember = false
    raise = on_focus
    snap = 20
  }
}
```

All settings are in the reference under [Floating](/reference/settings#floating).
