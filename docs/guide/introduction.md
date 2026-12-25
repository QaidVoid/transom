# Introduction

Your desktop as stained glass: Transom is a Wayland compositor with a different layout for every workspace, and a typed config that's checked before it touches your session.

The compositor draws the screen, passes input to your apps and decides where their windows go.

::: warning Not ready to use
Transom is in early development. It can run in a window of another session or on your monitors, where it arranges windows, follows window rules and runs what your keys are bound to. Running it on monitors is new, and monitors cannot come and go yet. These pages describe only what works today, and they grow with the project.
:::

## The name

A transom is the crossbar that divides a window from the smaller window above it. The logo shows one, with a set of tiled panes below.

## What it is being built to do

- **Offer every common way of arranging windows.** Each workspace picks its own layout: scrolling, tiling, manual splits, grids, tabs or stacking.
- **Be configured in a typed language.** The configuration is written in [Stav](https://github.com/laft-linux/stav), which checks the whole file before any of it applies. Hooks and custom layouts are functions in the same file.
- **Keep failures small.** The desktop shell is a separate, optional program. A crash there does not close any app.
- **Do no work when nothing changes.** Only the changed parts of the screen are drawn again.

X11 apps will run through Xwayland. Transom itself is a Wayland compositor only.
