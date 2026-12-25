# Virtual outputs

A virtual output is one without a monitor. Use it to stream a second screen to a tablet, or to keep a program out of sight.

```stav
output tablet {
  virtual = true
  mode = { width = 1280, height = 800 }
  position = { x = 4000, y = 0 }
}
```

It has workspaces, panels and layouts like every other output, and `change_output` changes it. An action creates one until the session ends:

```stav
binds {
  "Mod+F9" = create_virtual_output("tablet", 1280, 800)
  "Mod+F10" = remove_virtual_output("tablet")
  "Mod+Ctrl+Escape" = return_pointer
}
```

## Look at it from elsewhere

Transom does not send the picture anywhere itself. A VNC server can do that:

```sh
wayvnc -o tablet
```

Nothing is drawn while nobody looks at it, and its programs draw about once a second. As soon as a program takes pictures of it, they run at its full rate.

## Windows and the pointer

- Windows go there only when you or a rule send them, and never because a monitor was unplugged.
- When you remove it, its windows go to a monitor. They return when you create it again.
- The pointer can go there as well. Leave a gap to the monitors with `position`, as above, if you do not want that.
- `return_pointer` brings the pointer and the focus back.
