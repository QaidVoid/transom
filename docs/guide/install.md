# Install

There is no release yet. Take the nightly build, or build Transom from its source.

## The nightly build

It is built from the latest source every night when something changed, for `x86_64` and `aarch64`. It can be unstable.

```sh
curl -LO https://github.com/QaidVoid/transom/releases/download/nightly/transom-$(uname -m)-linux.tar.xz
tar -xf transom-$(uname -m)-linux.tar.xz transom
install -Dm755 transom ~/.local/bin/transom
```

It needs glibc 2.39 or newer, and the libraries libinput, libseat, libudev, libgbm and libxkbcommon. A system with another Wayland desktop has nearly all of them.

## What you need to build it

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

## Build it

```sh
git clone https://github.com/QaidVoid/transom
cd transom
cargo build --release
install -Dm755 target/release/transom ~/.local/bin/transom
```

## Check that it works

`~/.local/bin` has to be in your `PATH`.

```sh
transom --version
```

To run it on monitors, you also need `elogind`, `systemd-logind` or `seatd`. One of them hands out the graphics card and the input devices, and most systems have one already.

## Next

[Start your first session](/guide/first-session). It can run in a window of the desktop that you use now, so nothing has to change for a first look.
