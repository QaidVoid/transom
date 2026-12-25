# Keyboard, mouse and touchpad

What you do not set stays as is usual for the device.

## Keyboard

```stav
keyboard {
  layouts = ["us", "de(nodeadkeys)"]
  options = ["ctrl:nocaps", "compose:ralt"]
  repeat_delay_ms = 300
  repeat_rate = 40
}

binds { "Mod+Alt+Space" = use_keyboard_layout(next) }
```

The names are those of XKB, with a variant in parentheses.

## Mouse and touchpad

`input` has the settings for each kind of device, and `device` those of a single one:

```stav
input {
  mouse { acceleration = flat, speed = 0.2 }
  touchpad { tap = true, natural_scroll = true, off_while_typing = true }
}

device "ABC Trackball" { scroll_method = button, scroll_button = back }
device "ABC Pen Display" { output = "DP-1" }
```

`transom msg devices` prints the names and the kinds of your devices. All settings are in the reference under [DeviceSettings](/reference/settings#devicesettings).

Tablets move the pointer only when they report places like a mouse. Pens and touchscreens do nothing yet.

## The pointer

```stav
cursor { theme = "Adwaita", size = 24, hide_when_typing = true, hide_after_ms = 3000 }
```

A game can lock the pointer while its window has the focus. The action `free_pointer` takes it back until you click into the window again, so give it a bind before you play.

## Programs that type for you

Programs such as `wtype` or a server for remote control can type and move the pointer. They have a keymap of their own, and your binds work for them too. With `strict_protocols`, they need [`virtual_input`](/configuration/programs#protocols).
