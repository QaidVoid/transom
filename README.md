<p align="center">
  <img src="docs/public/logo.svg" alt="" width="128" height="128">
</p>

<h1 align="center">Transom</h1>

<p align="center">
  Your desktop as stained glass: a Wayland compositor with a different layout for every workspace, and a typed config that's checked before it touches your session.
</p>

---

Transom is in early development. It runs only in a window of another session so far, without menus and a clipboard, and there is nothing to install.

It is being built around a few ideas:

- **Every way of arranging windows.** Scrolling, tiling, manual splits, grids, tabs and stacking, chosen for each workspace.
- **A configuration that is checked before it applies.** A typing mistake shows up as a message with a line number and never as a broken session.
- **Failures that stay small.** The shell runs in its own process, so a problem in a panel does not close any app.
- **Quiet when idle.** Nothing is drawn when nothing changes.

## Building

The compositor needs a stable Rust toolchain, version 1.89 or newer, and the development files of a few system libraries. The [build guide](docs/guide/building.md) lists them.

```sh
cargo build --release
```

The documentation site needs [bun](https://bun.sh).

```sh
cd docs
bun install
bun run dev
```

## License

Licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE) or the [MIT license](LICENSE-MIT), at your option.
