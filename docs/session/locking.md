# Locking and idling

## Lock the session

Any lock screen that uses the `ext-session-lock-v1` protocol works, such as swaylock.

```stav
program locker { command = ["swaylock"], protocols = [session_lock] }
locker = "locker"

bind "Mod+Alt+L" { run = [start_program("locker")], title = "Lock the session" }
```

From the moment it asks, windows get no keys and no clicks. A monitor that you plug in later starts covered.

::: tip Set `locker`
When the lock screen crashes, the session stays locked. Transom then starts the program that `locker` names, at most every five seconds. Without it, you have to start one from another terminal.
:::

A bind works on the lock screen only with `when_locked = true`, which is useful for the volume keys.

## Do something when you are idle

Programs such as swayidle learn when you have done nothing for a while:

```stav
program idle {
  command = [
    "swayidle", "-w",
    "timeout", "300", "swaylock -f",
    "timeout", "600", "transom msg do turn_monitors_off",
    "before-sleep", "swaylock -f",
  ]
}
startup = ["idle"]
```

A video player can prevent that, but only while its window is visible. One that is minimized, on another workspace, behind other windows or behind the lock screen prevents nothing.

## Lock before the machine sleeps

Use a lock screen that returns once the session is locked:

```sh
swaylock -f && loginctl suspend
```

This needs no systemd, because elogind has the same command.
