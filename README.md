<p align="center">
  <img src="docs/public/logo.svg" alt="" width="128" height="128">
</p>

<h1 align="center">Transom</h1>

<p align="center">
  Your desktop as stained glass: a Wayland compositor with a different layout for every workspace,<br>
  and a typed config that's checked before it touches your session.
</p>

<p align="center">
  <a href="docs/guide/install.md">Install</a> ·
  <a href="docs/guide/first-session.md">First session</a> ·
  <a href="docs/configuration/index.md">Configuration</a> ·
  <a href="docs/contributing/index.md">Contributing</a>
</p>

---

> [!NOTE]
> Transom is a preview, with [nightly builds](docs/guide/install.md) and no release yet. It runs on real monitors and has what a working day needs, but few people have used it so far. Keep the desktop that you have beside it.

## Features

- **A layout for each workspace.** Scroll through columns on one, tile the next, show one window at a time or let everything float.
- **A configuration that is checked first.** Every setting has a type. A mistake shows a message with its line, and your session stays as it was. A saved change applies at once.
- **Floating windows that behave.** They snap to edges, halves and quarters, remember their places, and have actions for the keyboard.
- **Windows that are always at hand.** Pin one to every workspace, keep one in a scratchpad, or put a whole workspace behind a key.
- **Virtual outputs.** Stream a second screen to a tablet. Nothing is drawn while nobody looks at it.
- **Privacy.** Choose which programs may record the screen or type for you, and hide a window from recordings.
- **Scripts.** `transom msg` answers in JSON, follows every change and does everything that a key can do.
- **Lean.** Only the changed parts of the screen are drawn again, and an idle desktop draws nothing. The compositor needs no GTK, GNOME or KDE.

## What it looks like in the file

```stav
layout { usual = scroller, gaps = { inner = 8, outer = 8 } }

program bar { command = ["waybar"], protocols = [layer_shell] }
program notes { command = ["foot", "-a", "notes"] }
startup = ["bar"]

scratchpad notes { program = "notes", width = share(0.5), height = share(0.6) }

rules = [
  { windows = [{ app_id = "firefox", title = "Picture-in-Picture" }],
    open = { floating = true, pin = output } },
]

binds {
  "Mod+Return" = spawn(["foot"])
  "Mod+N" = scratchpad("notes")
  "Mod+T" = set_layout(tile)
  "Mod+Shift+Left" = move(left)
}
```

## Try it

You need Rust 1.95 or newer and the development files of a few libraries, which the [install page](docs/guide/install.md) lists for each distribution.

```sh
git clone https://github.com/QaidVoid/transom
cd transom
cargo build --release
target/release/transom
```

In a graphical session this opens a window with Transom inside. The first start writes a configuration with comments and shows its keys. The [first session](docs/guide/first-session.md) also covers how to run it on your monitors.

## Documentation

| | |
| --- | --- |
| [Getting started](docs/guide/introduction.md) | What works today, installing, the first session |
| [Configuration](docs/configuration/index.md) | The file, keys, rules, programs and their permissions |
| [Windows](docs/windows/layouts.md) | Layouts, floating, workspaces, scratchpads, focus |
| [Monitors and input](docs/devices/monitors.md) | Monitors, virtual outputs, keyboards, touchpads, input methods |
| [The session](docs/session/locking.md) | Locking, screenshots, the clipboard, X11 apps |
| [Messages](docs/reference/messages.md) | `transom msg` and the socket |

To read it as a site with search and a list of all settings, run `bun install` and `bun run dev` in `docs`.

## License

Licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE) or the [MIT license](LICENSE-MIT), at your option.
