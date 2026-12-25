# Install

There are no packages yet, so you build Transom from its source.

## What you need

- A stable [Rust](https://rustup.rs) toolchain, version 1.95 or newer
- A C compiler and `pkg-config`
- The development files of libinput, libseat, libudev, libgbm, libwayland 1.23 or newer, and libxkbcommon

::: code-group

```sh [Debian, Ubuntu]
sudo apt install build-essential pkg-config libinput-dev libseat-dev \
  libudev-dev libgbm-dev libwayland-dev libxkbcommon-dev
```

```sh [Fedora]
sudo dnf install gcc pkgconf-pkg-config libinput-devel libseat-devel \
  systemd-devel mesa-libgbm-devel wayland-devel libxkbcommon-devel
```

```sh [Arch]
sudo pacman -S --needed base-devel libinput seatd systemd-libs mesa \
  wayland libxkbcommon
```

```sh [Void]
sudo xbps-install base-devel pkg-config libinput-devel libseat-devel \
  eudev-libudev-devel libgbm-devel wayland-devel libxkbcommon-devel
```

:::

To run it on monitors, you also need `elogind`, `systemd-logind` or `seatd`. One of them hands out the graphics card and the input devices, and most systems have one already.

## Build it

```sh
git clone https://github.com/QaidVoid/transom
cd transom
cargo build --release
install -Dm755 target/release/transom ~/.local/bin/transom
```

`~/.local/bin` has to be in your `PATH`. Check that it works:

```sh
transom --version
```

## Next

[Start your first session](/guide/first-session). It can run in a window of the desktop that you use now, so nothing has to change for a first look.
