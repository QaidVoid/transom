# Working on Transom

## Set it up

You need what the [install page](/guide/install) lists. Then build and run it in a window:

```sh
cargo build
target/debug/transom -- foot
```

[AGENTS.md](https://github.com/QaidVoid/transom/blob/main/AGENTS.md) has the rules for changes, and it also says what each crate is for.

## Run the checks

One script runs the formatter, the linter, the tests, the API documentation and this site.

```sh
tests/gates.sh
```

It prints `GATES_OK` when everything passes. The log of each step is in `target/gates/`. The tests need no display and touch nothing of your session.

## Try displays without your monitors

Another script runs Transom on the monitors of a virtual machine, with two graphics cards, a switch between terminals, a monitor that comes and goes, devices that are plugged in, and a crash.

```sh
cargo build
tests/displays/run.py /boot/vmlinuz
```

It prints `DISPLAYS_OK` when everything passes. It needs QEMU, `virtme-ng`, `strace`, `openvt`, `foot`, `seatd`, `udevd` and a kernel image that you can read, whose modules are installed.

## Run the conformance suite

The public [conformance suite](https://github.com/canonical/wlcs) checks more than a thousand details of the protocols. One command downloads a fixed version of it, builds it and lets it test Transom.

```sh
conformance/run.py
conformance/run.py 'XdgPopup*'
```

It prints `CONFORMANCE_OK` when every test does what is expected. The tests that may fail are in `conformance/expected.toml`, each with its reason. It needs CMake, a C++ compiler, GoogleTest and the headers of Boost, and it opens no window.

## Work on this site

The site is built with [bun](https://bun.sh).

```sh
cd docs
bun install
bun run dev
```

The [settings](/reference/settings) and [actions](/reference/actions) are made from `crates/transom-config/src/prelude.stav` whenever the site is built, so change them there. A test reads every example in these pages as a configuration.
