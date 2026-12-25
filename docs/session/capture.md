# Screenshots and recordings

Tools that use `wlr-screencopy` or `ext-image-copy-capture` work, such as grim and wf-recorder.

```stav
bind "Print" {
  run = [spawn_shell("grim ~/screenshot.png")]
  title = "Take a picture of the screen"
}
```

With the second protocol, a program can also record a single window, even one that is covered or on another workspace. While the session is locked, all of them see only the lock screen.

Sharing the screen in a browser does not work yet.

## Hide a window

```stav
rules = [{
  windows = [{ app_id = "org\\.keepassxc\\.KeePassXC" }],
  live = { hide_from = streams },
}]
```

Recorders see a plain area instead, or whatever lies below with `hide_as = nothing`. Its popups and dialogs are hidden too. `panel_rules` do the same for panels such as notifications.

Pick the window by its `app_id`, because a title can change after the window is seen.

::: warning What this cannot do
A program that may read the screen from the kernel sees everything, as some recorders do with extra rights.
:::

## Who may do it

With `strict_protocols`, such a program needs `capture`, and `foreign_windows` to choose a window. See [Programs](/configuration/programs#protocols).
