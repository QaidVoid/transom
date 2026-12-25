# Building from source

There is no release yet. Transom can run in a window of your present session, where it arranges windows, shows panels and wallpapers, and follows the keyboard and the mouse. Copying, pasting and dragging things from one window to another works. Build it only if you want to work on it.

## The compositor

You need a stable Rust toolchain, version 1.89 or newer, together with a C compiler and `pkg-config`. You also need the development files of these libraries:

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

This opens a window and starts the program inside it. The windows of programs are arranged by the layout of your configuration, with a line around each. Close the window to end the session. Without a program after `--`, only the programs of the configuration start.

- The configuration is read from `~/.config/transom/transom.stav`, or from another file with `--config FILE`. So far, a session uses its workspaces, `layout`, `keyboard`, `cursor`, `clipboard`, `dragging`, `focus_follows_pointer`, `binds`, `modes`, `rules`, `programs`, `startup` and `env`. There are no binds without a configuration. A file with a mistake is not used at all, and the log says what is wrong.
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
- The log is in `~/.local/state/transom/`, in a file with the name of the session's socket. `TRANSOM_LOG=debug` writes more.
- With `--headless`, there is no window and nothing is shown. That is meant for tests.

## The checks

One script runs the formatter, the linter, the tests, the API documentation and this site.

```sh
tests/gates.sh
```

It prints `GATES_OK` when everything passes. The log of each step is in `target/gates/`.

## This site

The site is built with [bun](https://bun.sh).

```sh
cd docs
bun install
bun run dev
```
