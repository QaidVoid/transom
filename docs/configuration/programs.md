# Programs and protocols

## Start programs

```stav
program bar { command = ["waybar"], protocols = [layer_shell] }
program notes { command = ["foot", "-a", "notes"] }

startup = ["bar"]
env { EDITOR = "vi" }

binds { "Mod+N" = start_program("notes") }
```

- `startup` names the programs that start with the session, in this order. A [workspace](/windows/workspaces#workspaces-that-always-exist) can have a list of its own.
- `env` sets variables for every program that Transom starts.
- `spawn(["foot"])` in a bind runs a program without an entry in `program`, and `spawn_shell` runs a line in the shell.

## Protocols

Some protocols let a program see or control more than its own windows. A program with a list of `protocols` gets those and no others. When you take one away, a program that uses it is disconnected.

| Protocol | Who needs it |
| --- | --- |
| `layer_shell` | Bars, launchers, wallpapers and notifications |
| `foreign_windows` | Taskbars, workspace switchers, and recorders that let you choose a window |
| `capture` | Screenshots and recorders |
| `data_control` | Clipboard managers |
| `virtual_input` | Programs that type or move the pointer for you, such as `wtype`, and input methods |
| `input_method` | Input methods such as fcitx5 |
| `session_lock` | Lock screens |
| `idle_notify` | Programs that wait for you to be idle, such as swayidle |
| `gamma` | Night lights |
| `output_management` | Display settings such as kanshi, wlr-randr and wlopm |
| `security_context` | Sandboxes that make connections for the programs in them |

## Be strict

Without more settings, every program outside of a sandbox may use all of them. With `strict_protocols`, only programs that list a protocol get it:

```stav
strict_protocols = true

program locker { command = ["swaylock"], protocols = [session_lock] }
program idle { command = ["swayidle", "-w"], protocols = [idle_notify] }
```

::: warning
This stops mistakes and curious programs. It does not stop a hostile program that runs outside of a sandbox.
:::

## Sandboxes

A program in a sandbox such as Flatpak may use none of them until you allow it:

```stav
sandbox_grants = [
  { engine = "org.flatpak", app_id = "com.obsproject.Studio", protocols = [capture] },
]
```
