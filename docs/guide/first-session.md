# Your first session

## Look at it in a window

In a graphical session, `transom` opens a window and runs in it.

```sh
transom
```

The first start writes `~/.config/transom/transom.stav`, with a terminal and a launcher that you have, and shows a list of all binds. Transom never changes that file afterwards.

::: tip Alt instead of Super
The desktop around the window keeps the Super key for itself. Inside of the window, Alt and Super therefore change places. `Mod+Return` is Alt and Return there, and Super and Return on a monitor.
:::

## The most important keys

| Keys | What they do |
| --- | --- |
| `Mod+Shift+/` | Show all binds |
| `Mod+Return` | Open a terminal |
| `Mod+D` | Start a program |
| `Mod+Q` | Close the window |
| `Mod+Left`, `Mod+Right` or `Mod+H`, `Mod+L` | Go to another window |
| `Mod+Shift` with these | Move the window |
| `Mod+1` to `Mod+9` | Go to a workspace |
| `Mod+Shift+1` to `Mod+Shift+9` | Send the window there |
| `Mod+S`, `Mod+T`, `Mod+O` | Scroll, tile, or show one window at a time |
| `Mod+V` | Let the window float |
| `Mod+F` | Fullscreen |
| `Mod+Shift+E` | End the session |

Hold `Mod` and drag a window with the left button to move it, or with the right one to change its size.

## Run it on your monitors

Log in on another terminal, for example with `Ctrl+Alt+F2`, and give the first try a time limit:

```sh
dbus-run-session transom --timeout 120
```

After the time limit the session ends by itself. When it does not react within five more seconds, it is killed, and you get your terminal back. `Ctrl+Alt+F1` to `Ctrl+Alt+F12` switch between terminals at any time, and your windows stay open.

Start it without the limit once you are happy:

```sh
exec dbus-run-session transom
```

::: tip Why `exec`
With `exec`, the session replaces your shell. Otherwise that shell would be open on the terminal if Transom ever ended while the session is locked.
:::

Something is wrong with a monitor? See [Monitors](/devices/monitors) and [When something goes wrong](/guide/troubleshooting).

## Add a bar and a launcher

Any program that uses the layer shell protocol fits. This starts a bar with the session and names the launcher that `Mod+D` opens:

```stav
program bar { command = ["waybar"], protocols = [layer_shell] }
program launcher { command = ["fuzzel"], protocols = [layer_shell] }

startup = ["bar"]
bind "Mod+D" { run = [start_program("launcher")], title = "Start a program" }
```

A saved change applies at once. [The configuration file](/configuration/) says what else there is.
