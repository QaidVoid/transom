# Scratchpads

Something that you need for a moment and then want out of the way.

| | |
| --- | --- |
| [A scratchpad](#one-window) | One window that a key shows and hides |
| [A scratch workspace](#a-whole-workspace) | A whole workspace that covers the present one |

## One window

```stav
program notes { command = ["foot", "-a", "notes"] }
scratchpad notes { program = "notes", width = share(0.5), height = share(0.6) }

binds { "Mod+N" = scratchpad("notes") }
```

The first press starts the program, and every other one hides its window or brings it to you. The program goes on while its window is hidden. The window floats in the center, or where `position` says, and stays where you move it on each monitor.

| Setting | What it does |
| --- | --- |
| `hide_without_focus = true` | Hides it as soon as you go to another window |
| `everywhere = true` | Keeps it in view when you change the workspace |
| `group = "tools"` | Keeps only one of the same group open |
| `windows = [{ app_id = "…" }]` | Says which windows belong to it, for a program that hands over to one that runs already, such as a browser |

Any window can go into one. `put_in_scratchpad("notes")` puts the focused window there, and `take_from_scratchpad` returns it to its place.

## A whole workspace

```stav
program player { command = ["foot", "-a", "player", "cmus"] }
scratch_workspace music { startup = ["player"], layout = tile }

binds {
  "Mod+M" = scratch_workspace("music")
  "Mod+Shift+M" = send_to_workspace(named("music"))
}
```

One key shows it on the monitor that you use, and the same key hides it and gives the focus back. The workspace below stays as it is and looks darker.

It also hides when you go to another workspace or click on a window below. It has no number, so the next and the previous workspace never lead to it. A pinned window that floats comes along, and one that is tiled stays below.
