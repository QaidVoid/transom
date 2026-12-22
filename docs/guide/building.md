# Building from source

There is no release yet, and the binary does not do anything useful so far. Build it only if you want to work on Transom.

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
