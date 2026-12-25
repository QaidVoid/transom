# Copy, paste and drag

## Copy and paste

What you copy can still be pasted after its program ended, up to 16 MB of it. That does not apply to passwords that their program marks as such.

```stav
clipboard { keep = true, primary = true }
```

| Setting | What it does |
| --- | --- |
| `keep` | Keeps what you copied. Turn it off when a clipboard manager does that. |
| `primary` | Lets the middle button paste what is selected |

The rule `keep_clipboard = false` keeps nothing from some windows. A clipboard manager does not learn about that rule, so it needs a setting of its own.

## Drag things between windows

While you drag something out of a window, such as a file, the edges of the monitor help you to get to the target:

| Edge | What it does |
| --- | --- |
| Left and right | Move the view of a scroller |
| Upper and lower | Show the previous and the next workspace |

Escape cancels the drag, and then you see again what you saw before it. With `raise_after_ms`, a window comes to the front when you hold something over it:

```stav
dragging { edge = 40, raise_after_ms = 600 }
```
