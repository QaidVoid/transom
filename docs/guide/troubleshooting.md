# When something goes wrong

## Find out what happened

| What you want to know | Where it is |
| --- | --- |
| What Transom did | The log in `~/.local/state/transom/`, in a file with the name of the session's socket |
| Why it crashed | A file next to the log, with `.panic` at the end of its name |
| What is wrong with the configuration | `transom check` |
| What the session knows about a window | `transom msg pick`, and then a click on it |

`TRANSOM_LOG=debug transom` writes more into the log.

## Common questions

### A monitor stays dark or a wrong graphics card is used

Transom uses the monitors of one graphics card. It takes the one with a monitor, and when several have one, the one that the firmware used. Name another one in [`gpu.render`](/devices/monitors#choose-the-graphics-card).

### My keys do nothing in a window

Some windows, such as remote desktops and games, may take all keys or the pointer. `Mod+Shift+Escape` takes the keys back, and `Mod+Escape` takes the pointer back. These are binds to `toggle_inhibit` and `free_pointer`.

### The pointer is gone

It may be on a virtual output that no monitor shows. `Mod+Ctrl+Escape` brings it back, which is a bind to `return_pointer`.

### My configuration was changed and nothing happened

There is a mistake in it. A message on the screen says where, unless `notices.mistakes` is `false`. When the mistake is there from the start, Transom uses the configuration of the first start instead. Until you correct it, programs that this one does not list may use none of the [protocols](/configuration/programs#protocols) that need permission.

### A panel or a screenshot tool does not work

With `strict_protocols`, a program needs permission for what it does. See [which protocol it needs](/configuration/programs#protocols).

### An X11 app does not start

X11 apps need [xwayland-satellite](/session/x11).

### Copied text is gone

What you copy outlives its program up to 16 MB. Passwords that their program marks as such are never kept. See [copy and paste](/session/clipboard).

## Report a mistake

Open an [issue](https://github.com/QaidVoid/transom/issues) with what you did, what happened, and the log. Read the log first, since it can contain the titles of your windows.
