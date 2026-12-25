# Building from source

There is no release yet. Transom can run on your monitors or in a window of your present session. It arranges windows, shows panels and wallpapers, and follows the keyboard and the mouse. Copying, pasting and dragging things from one window to another works. Build it only if you want to work on it.

## The compositor

You need a stable Rust toolchain, version 1.95 or newer, together with a C compiler and `pkg-config`. You also need the development files of these libraries:

- libinput
- libseat
- libudev
- libgbm, which is part of Mesa
- libwayland, version 1.23 or newer
- libxkbcommon

Most distributions ship them in packages whose names end in `-dev` or `-devel`.

```sh
cargo build --release
```

## Run it in a window

```sh
target/release/transom -- weston-simple-egl
```

In a graphical session, this opens a window and starts the program inside it. The windows of programs are arranged by the layout of your configuration, with a line around each. Close the window to end the session. Without a program after `--`, only the programs of the configuration start.

- The configuration is read from `~/.config/transom/transom.stav`, or from another file with `--config FILE`. When there is none, the first start writes one with comments and shows its binds. It uses a terminal and a launcher that you have. Transom never changes that file afterwards.
- `transom check` looks for mistakes in the configuration, or in another file, without a session.
- `transom interface` tells an editor what Transom offers. An editor with the [language server of Stav](https://github.com/laft-linux/stav) then completes and explains the settings, and marks mistakes while you type. The first line of the configuration, `#! host transom`, connects both.

  ```sh
  mkdir -p ~/.local/share/stav/hosts
  target/release/transom interface > ~/.local/share/stav/hosts/transom.stav
  ```

- A saved change is used at once, in the main file and in every file that it includes. When there is a mistake in it, the session stays as it is. A message on the screen and the log say what is wrong and where. The message goes away when you correct the mistake or click on it, and `notices.mistakes = false` leaves it to the log. When the mistake is there from the start, the configuration of the first start is used, and privileged protocols are closed for every program that it does not list.
- A program that writes one of these files should write a new file beside it and rename it. A file that is open for writing is not read until it is closed, but nobody can tell whether a program that closed it was finished.
- `show_binds()` shows a list of all your binds with their keys. The next key hides it. A `title` in a `bind` replaces the description that Transom has for it.
- `quit()` ends the session after a question, and `quit(ask = false)` ends it at once.
- When a change takes a privileged protocol away from a program that uses it, that program is disconnected.
- The session around the window keeps the Super key for itself. Inside of the window, Alt and Super therefore change places for binds, and `Mod+Return` is Alt and Return.
- What you copy can still be pasted after its program ended, up to 16 MB of it. That does not apply to passwords that their program marks as such, nor to windows with the rule `keep_clipboard = false`. A clipboard manager does not learn about that rule, so it needs a setting of its own. Turn `clipboard.keep` off when a clipboard manager keeps the content.
- Programs that let the compositor choose draw no title bar. The rule `decorations = client` gives it back to some windows. Programs built with GTK draw one anyway.
- Programs learn the exact scale of the output that shows their window, also when it is a fraction such as 1.5. A program that supports this stays sharp at any scale. The picture of any other program is scaled. A window on two outputs uses the larger scale.
- A new window gets the focus, unless you typed into another program after you started this one. The rule `focus` decides otherwise for some windows.
- A program that is open already can ask for the focus. It gets it when you just pressed a key or a button in the program that sent you there. Otherwise its window is only marked as urgent. The rule `focus_requests` decides otherwise for some windows.
- A file chooser or another dialog that a different program shows opens above the window that it is for, and gets the focus. A modal dialog keeps the focus until you close it.
- When a program rings the bell, as a terminal does, its window is marked as urgent. `focus_window(urgent)` goes there. The rule `focus_requests = ignore` keeps a window quiet.
- Rules can pick a window by its `tag`, which some programs give to their kinds of windows. Programs can also make their windows transparent, for example to fade a video.
- A game can lock the pointer while its window has the focus. The action `free_pointer` takes the pointer back until you click into the window again. Give it a bind before you play, for example `binds."Mod+Escape" = free_pointer`.
- Programs can type and move the pointer for you, for example `wtype` or a server for remote control. They have a keymap of their own, and your binds work for them too. With `strict_protocols`, a program needs `virtual_input` in its list of protocols.
- Input methods such as fcitx5 write Chinese, Japanese, Korean and other text at the caret, and show their suggestions next to it. They learn nothing about a field that its program marks as one for passwords. Some older programs do not mark theirs, so switch the input method off there. Start the input method after the compositor and leave `GTK_IM_MODULE` unset. Qt needs no setting from version 6.8.2 on, and `QT_IM_MODULE=fcitx` before that. Older versions of Chromium and Electron may need `--enable-wayland-ime --wayland-text-input-version=3`. With `strict_protocols`, the input method needs both `input_method` and `virtual_input`.
- While you drag something out of a window, such as a file, the left and right edge of the output move the view of a scroller. The upper and lower edge show the previous and the next workspace. Escape cancels the drag, and then you see again what you saw before it. The settings are in `dragging`. With `dragging.raise_after_ms`, a window comes to the front when you hold something over it.
- A `workspace` in the configuration always exists and keeps its number, so `show_workspace(number(3))` always goes to the same place. The programs in its `startup` start when you go there for the first time. Their windows open there, even if you are somewhere else by then, and they do not take you back. With `show_again_goes_back = true`, a second press on the same key returns to the workspace before.
- A floating window opens where it covers the others the least, and a dialog above its parent. When you moved or resized one, the next window of the same program on that monitor opens there again, until the session ends. A rule with a place or a size wins over that. The settings are in `layout.floating`: `place` can also be `center` or `pointer`, `remember = false` turns the memory off, and `raise` says whether a window comes to the front on a click, with every focus or never.
- A floating window that you move with the mouse sticks to the edges of the monitor and of other floating windows. Drop it at the left or right edge of the monitor and it gets that half, or a quarter near a corner. At the upper edge it is maximized, and at the lower one it gets the lower half. A frame shows this before you let go. Shift turns all of it off while you hold it. With Ctrl, a floating window becomes a tile when you drop it, and a tile floats. Press these keys after the button. The settings are `snap` and `drag_out` in `layout.floating`. On the keyboard, `snap(left)` and `snap(upper_right)` do the same, and a second press brings the window back to its earlier place. `push(left)` moves a window to the next edge, `stretch(right, 40)` moves one of its edges, and `stretch_to_edge(right)` moves that one to the next edge.
- `toggle_pin()` keeps a window in view on every workspace of its monitor, for example a video in a corner. With `toggle_pin(everywhere)`, it also goes to the monitor that you use, and `pin(workspaces([number(1), number(3)]))` keeps it on some workspaces. The rule `pin = output` does this from the start. A pinned window has a border of its own color and stays above the others, also above a fullscreen one unless `layout.floating.pins_over_fullscreen` is `false`.
- A scratchpad is a window that is one key away. With `scratchpad notes { program = "notes" }` and `binds."Mod+N" = scratchpad("notes")`, the first press starts the program, and every other one hides its window or brings it to you. The program goes on while its window is hidden. The window floats in the center, or where `position`, `width` and `height` say, and stays where you move it on each monitor. A program that hands over to one that runs already, such as a browser, needs `windows` to say which of its windows fit. `hide_without_focus = true` hides it as soon as you go to another window, `everywhere = true` keeps it in view when you change the workspace, and of those with the same `group` only one is open. `put_in_scratchpad("notes")` puts the focused window into one, and `take_from_scratchpad` lets it return to its place.
- A scratch workspace covers the workspace that you are on, which stays as it is and looks darker. With `scratch_workspace music { startup = ["player"] }` and `binds."Mod+M" = scratch_workspace("music")`, one key shows it on the monitor that you use, and the same key hides it and gives the focus back. The programs in its `startup` start when you show it for the first time, and `layout` gives it a layout of its own. It has no number, so the next and the previous workspace never lead to it. It also hides when you go to another workspace or click on a window below. To send a window there, use `send_to_workspace(named("music"))`. A pinned window that floats comes along, and one that is tiled stays below.
- A virtual output is one without a monitor, for example to stream it to a tablet or to keep a program out of sight. `create_virtual_output("tablet", 1280, 800)` creates one until the session ends, and `remove_virtual_output("tablet")` removes it. Its windows go to a monitor then, and return when you create it again. In the configuration, `output tablet { virtual = true, mode = { width = 1280, height = 800 } }` creates one that is always there. It has workspaces, panels and layouts like every other output, and `change_output` and display settings change it, with any size. Nothing is drawn while nobody looks at it, and its programs draw about once a second. As soon as a program takes pictures of it, they run at its full rate. Transom does not send the picture anywhere itself. A VNC server such as `wayvnc -o tablet` can do that. Windows go there only when you or a rule send them, and never because a monitor was unplugged. The pointer can go there as well, unless you leave a gap to the monitors with `position`. The action `return_pointer` brings the pointer and the focus back.
- Taskbars and workspace switchers of other projects can list and change windows and workspaces. With `strict_protocols`, they need `foreign_windows` in their list of protocols.
- Programs such as swayidle learn when you have done nothing for a while, so they can lock the session or turn the monitors off. A video player can prevent that, but only while its window is visible. One that is minimized, on another workspace, behind other windows or behind the lock screen prevents nothing. With `strict_protocols`, a program that waits for you to be idle needs `idle_notify` in its list of protocols.
- `turn_monitors_off` lets all monitors sleep. Programs such as wlopm can do that with a single one, and you can go on with the others. When all of them sleep, any key, button or movement wakes them. With `strict_protocols`, such a program needs `output_management` in its list of protocols.
- Display settings of other projects, such as wlr-randr and kanshi, can see and arrange your monitors. An arrangement is used as a whole or not at all. It counts like a change by hand, so it is not written into your configuration. A window of another session has no monitors to arrange, and the list has only virtual outputs there. Pictures cannot be mirrored, and refresh rates that vary cannot be set yet. With `strict_protocols`, such a program needs `output_management` in its list of protocols.
- Night lights such as gammastep and wlsunset can change the colors of your monitors. The colors are normal again when the program ends, also when it crashes. This does not work in a window of another session. With `strict_protocols`, a night light needs `gamma` in its list of protocols.
- Screenshot tools and recorders that use `wlr-screencopy` or `ext-image-copy-capture`, such as grim, can take pictures of your monitors. They see each change once and never more pictures than the monitor shows. With the second protocol they can also record a single window, even one that is covered or on another workspace, and follow the cursor. While the session is locked, they see only the lock screen and no windows. Sharing the screen in a browser does not work yet. With `strict_protocols`, such a program needs `capture` in its list of protocols, and `foreign_windows` to choose a window.
- The rule `hide_from = streams` hides a window from all of these programs, and `panel_rules` do the same for panels such as notifications. They see a plain area instead, or nothing with `hide_as = nothing`. Pick the window by its `app_id`, because a title can change after the window is seen. This cannot stop a program that may read the screen from the kernel, as some recorders do with extra rights.
- The log is in `~/.local/state/transom/`, in a file with the name of the session's socket. `TRANSOM_LOG=debug` writes more.
- With `--headless`, there is no window and nothing is shown. That is meant for tests.

## Run it on your monitors

Without a graphical session, Transom uses the monitors itself. This is new, so give your first tries a time limit. Log in on a second terminal, for example with `Ctrl+Alt+F2`, and start it there.

```sh
target/release/transom --timeout 60 -- foot
```

- You need `elogind`, `systemd-logind` or `seatd`, which hand out the graphics card and the input devices.
- `Ctrl+Alt+F1` to `Ctrl+Alt+F12` switch to another terminal and back. The windows stay open.
- After the time limit the session ends. When it does not react within five more seconds, it is killed, and you get your terminal back.
- The graphics card is the one with a monitor. When several have one, it is the one that the firmware used. `gpu.render` chooses another one, and cards in `gpu.ignored` are never opened. Use the names in `/dev/dri/by-path`, because the numbers in `/dev/dri` can change.
- Each monitor shows the size that it prefers, as often as it can, at a scale of 1. They stand beside each other from the left to the right. An `output` in the configuration chooses something else.
- You can plug monitors in and unplug them at any time. The windows of one that is gone move to another one, and return with it.
- Only the monitors of one graphics card are used.
- When Transom crashes, a report is written next to the log, with `.panic` at the end of its name.

```stav
gpu { ignored = ["/dev/dri/by-path/pci-0000:01:00.0-card"] }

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

binds {
  "Mod+Shift+M" = turn_monitors_off
  "Mod+Shift+S" = change_output(named("side"), enabled(toggle))
  "Mod+Shift+B" = change_output(current, scale(1.5), confirm = true)
  "Mod+Shift+Y" = keep_outputs
}
```

When a monitor cannot be as the settings say, it keeps what it shows, and a message tells you why.

`input` has the settings of mice, touchpads and other devices, for each kind of them. `device` has those of a single one, by the name that it reports. The log says `an input device is connected` with the name and the kind of each device. What you do not set stays as is usual for the device.

```stav
input {
  mouse { acceleration = flat, speed = 0.2 }
  touchpad { tap = true, natural_scroll = true, off_while_typing = true }
}

device "ABC Trackball" { scroll_method = button, scroll_button = back }
device "ABC Pen Display" { output = "DP-1" }
```

Tablets move the pointer only when they report places like a mouse. Pens and touchscreens do nothing yet.

A change with `confirm` goes away after 15 seconds unless `keep_outputs` follows. This also happens when you turn off the last monitor, so you cannot lock yourself out.

## X11 programs

Transom has no X11 support of its own yet. Until then, `xwayland-satellite` can run beside it and show the windows of X11 programs. Choose a number that no other X server uses.

```stav
program x11 { command = ["xwayland-satellite", ":7"] }
startup = ["x11"]
env { DISPLAY = ":7" }
```

## Locking the session

Any lock screen that uses the `ext-session-lock-v1` protocol works. Start it with a bind:

```stav
program locker { command = ["swaylock"] }
locker = "locker"
bind "Mod+Escape" { run = [start_program("locker")] }
```

From the moment it asks, windows get no keys and no clicks. It learns that the session is locked when every monitor that you can see shows the lock screen or a plain color. A monitor that you plug in later starts covered.

- When the lock screen crashes, the session stays locked. Transom starts the program that `locker` names again, at most every five seconds. Without `locker`, you have to start one from another terminal.
- A bind works on the lock screen only with `when_locked = true`. That is useful for the volume keys.
- To lock before the machine sleeps, use a lock screen that returns once the session is locked: `swaylock -f && loginctl suspend`. This needs no systemd, because elogind has the same command.
- Start Transom with `exec transom` when you log in on a terminal. Otherwise your shell is open there if Transom ever ends while the session is locked.
- With `strict_protocols`, the lock screen needs `session_lock` in its list of protocols.

## The checks

One script runs the formatter, the linter, the tests, the API documentation and this site.

```sh
tests/gates.sh
```

It prints `GATES_OK` when everything passes. The log of each step is in `target/gates/`.

Another script runs Transom on the monitors of a virtual machine, with two graphics cards, a switch between terminals, a monitor that comes and goes, a mouse and a tablet that are plugged in, and a crash. Your own monitors and session are not touched. It needs QEMU, `virtme-ng`, `strace`, `openvt`, `foot`, `seatd`, `udevd` and a kernel image that you can read, whose modules are installed.

```sh
cargo build
tests/displays/run.py /boot/vmlinuz
```

It prints `DISPLAYS_OK` when everything passes.

## This site

The site is built with [bun](https://bun.sh).

```sh
cd docs
bun install
bun run dev
```
