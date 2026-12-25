# What Transom is

Transom is a Wayland compositor and window manager. It draws the screen, passes input to your apps and decides where their windows go.

::: warning A preview
There are only [nightly builds](/guide/install) and no release yet. Transom runs on real monitors and has what a working day needs, but few people have used it so far. Keep the desktop that you have beside it.
:::

## What is different

**A layout for each workspace.** Scroll through columns on one workspace, tile the next one and let everything float on the third. [Layouts](/windows/layouts) shows what there is.

**A configuration that is checked first.** The file is written in [Stav](https://github.com/laft-linux/stav), a small typed language. A mistake shows a message with its line, and your session stays as it was. [The configuration file](/configuration/) explains how it works.

**Windows that stay where you need them.** Floating windows [snap to edges](/windows/floating) and remember their places. You can [pin](/windows/workspaces#pinned-windows) one to every workspace, or keep one [a key away](/windows/scratchpads).

**A say in what programs see.** You decide which programs may record the screen or type for you, and [hide a window](/session/capture#hide-a-window) from recordings.

**No work when nothing changes.** Only the changed parts of the screen are drawn again, and an idle desktop draws nothing.

## What works today

| | |
| --- | --- |
| Layouts | Scroller, tile, monocle and floating. More are planned. |
| Monitors | Several at different scales, unplugged and plugged in at any time, and virtual ones |
| Input | Keyboards, mice, touchpads and input methods. Pens and touchscreens do nothing yet. |
| Panels | Bars, launchers, wallpapers, notifications and lock screens that use the usual Wayland protocols |
| Capture | Screenshots and recordings of monitors and single windows. Sharing the screen in a browser does not work yet. |
| X11 apps | Through [xwayland-satellite](/session/x11) |

Transom brings no bar, launcher or notifications of its own. You choose them, as in the [first session](/guide/first-session#add-a-bar-and-a-launcher).

## The name

A transom is the crossbar that divides a window from the smaller window above it. The logo shows one, with a set of tiled panes below.
