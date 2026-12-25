# Monitors

Each monitor shows the size that it prefers, as often as it can, at a scale of 1. They stand beside each other from the left to the right.

You can plug monitors in and unplug them at any time. The windows of one that is gone move to another one and return with it.

## Set one up

```stav
output desk {
  connector = "DP-1"
  mode = { width = 2560, height = 1440, refresh = 144 }
  scale = 1.25
}

output side {
  make = "ABC"
  serial = "SAMPLE000001"
  turn = right
  position = { x = 2048, y = 0 }
}
```

`transom msg outputs` prints the connector, the maker, the model and the serial number of every monitor. When a monitor cannot be as the settings say, it keeps what it shows, and a message tells you why.

Programs learn the exact scale, also when it is a fraction such as 1.5. A program that supports this stays sharp. The picture of any other program is scaled.

## Change one with a key

```stav
binds {
  "Mod+Shift+S" = change_output(named("DP-2"), enabled(toggle))
  "Mod+Shift+B" = change_output(current, scale(1.5), confirm = true)
  "Mod+Shift+Y" = keep_outputs
}
```

A change with `confirm` goes away after 15 seconds unless `keep_outputs` follows. This also happens when you turn off the last monitor, so you cannot lock yourself out.

## Turn them off

`turn_monitors_off` lets all monitors sleep, and any key, button or movement wakes them. Programs such as wlopm can do that with a single one, and you go on with the others.

## Other programs

| Kind | Examples | What to know |
| --- | --- | --- |
| Display settings | wlr-randr, kanshi | An arrangement is used as a whole or not at all, and it is not written into your configuration. |
| Night lights | gammastep, wlsunset | The colors are normal again when the program ends, also when it crashes. |

## Choose the graphics card

Transom uses the monitors of one card. That is the one with a monitor, and when several have one, the one that the firmware used.

```stav
gpu {
  render = "/dev/dri/by-path/pci-0000:11:00.0-card"
  ignored = ["/dev/dri/by-path/pci-0000:01:00.0-card"]
}
```

Use the names in `/dev/dri/by-path`, because the numbers in `/dev/dri` can change. Transom reads these settings only when it starts.

## What does not work yet

- Mirrored pictures
- Refresh rates that vary
- Monitors of several graphics cards at once
