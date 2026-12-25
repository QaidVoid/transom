# The configuration file

Transom reads `~/.config/transom/transom.stav`. The first start writes one with comments and never touches it again. `transom --config FILE` reads another file.

```stav
layout { usual = tile, border = 2, gaps = { inner = 8, outer = 8 } }
keyboard { layouts = ["us", "de"], options = ["ctrl:nocaps"] }
focus_follows_pointer = true

binds { "Mod+Return" = spawn(["foot"]) }
```

## Changes apply when you save

You never have to restart. A saved change applies at once, in the main file and in every file that it includes.

When there is a mistake, nothing changes. A message on the screen says what is wrong and where, and it goes away when you correct the mistake or click on it.

```sh
transom check                    # looks for mistakes without a session
transom msg preview new.stav     # says what another file would change
```

::: tip For programs that write these files
Write a new file beside the old one and rename it. Transom reads a file that is open for writing only once it is closed, and it cannot tell whether the program was finished.
:::

## Split it into several files

```stav
include "./binds.stav"
include "./rules.stav"
```

## The language in short

The file is written in [Stav](https://github.com/laft-linux/stav). You need only a few things for most of it:

| | |
| --- | --- |
| A setting | `focus_follows_pointer = true` |
| Settings that belong together | `layout { border = 2 }` |
| Something with a name of your choice | `program bar { command = ["waybar"] }` |
| A choice | `layout { usual = scroller }` |
| A choice with details | `width(by_share(0.1))` |
| A list | `startup = ["bar"]` |
| A comment | `# Everything after the sign` |

A name for a value and a loop save repetition:

```stav
let terminal = ["foot"]

binds = { "Mod+Return" = spawn(terminal) }
binds = {for n in [1, 2, 3, 4] -> "Mod+#{n}" = show_workspace(number(n))}
```

## Help from your editor

An editor with the language server of Stav completes and explains every setting, and marks mistakes while you type. Tell it what Transom offers:

```sh
mkdir -p ~/.local/share/stav/hosts
transom interface > ~/.local/share/stav/hosts/transom.stav
```

The first line of your file connects both. The file of the first start has it already.

```stav
#! host transom
```

## All settings

The [settings](/reference/settings) and the [actions](/reference/actions) are listed in the reference.
