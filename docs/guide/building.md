# Building from source

There is no release yet. Transom can run in a window of your present session, where it arranges windows, shows panels and wallpapers, and follows the keyboard and the mouse. Copying and pasting works, but dragging things from one window to another does not yet. Build it only if you want to work on it.

## The compositor

You need a stable Rust toolchain, version 1.89 or newer, together with a C compiler and `pkg-config`. You also need the development files of these libraries:

- libinput
- libseat
- libudev
- libgbm, which is part of Mesa
- libwayland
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

- The configuration is read from `~/.config/transom/transom.stav`, or from another file with `--config FILE`. So far, a session uses its workspaces, `layout`, `keyboard`, `cursor`, `clipboard`, `focus_follows_pointer`, `binds`, `modes`, `rules`, `programs`, `startup` and `env`. There are no binds without a configuration. A file with a mistake is not used at all, and the log says what is wrong.
- The session around the window keeps the Super key for itself. Inside of the window, Alt and Super therefore change places for binds, and `Mod+Return` is Alt and Return.
- What you copy can still be pasted after its program ended, up to 16 MB of it. That does not apply to passwords that their program marks as such, nor to windows with the rule `keep_clipboard = false`. A clipboard manager does not learn about that rule, so it needs a setting of its own. Turn `clipboard.keep` off when a clipboard manager keeps the content.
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
