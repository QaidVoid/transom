#!/usr/bin/env bash
set -u

files_opened_by() {
    local trace="$1"
    shift
    strace -f -e trace=open,openat,openat2 -o "$shared/$trace.trace" "$@"
}

if [[ "$1" == --session ]]; then
    transom="$2" shared="$3" name="$4"
    shift 4
    files_opened_by "$name" "$transom" -c /tmp/transom.stav "$@" -- \
        foot sh -c "touch '$shared/$name.ready'; exec cat >'$shared/$name.typed'" \
        >"$shared/$name.output" 2>&1
    echo $? >"$shared/$name.code"
    exit
fi

transom="${1:?usage: guest.sh TRANSOM DIRECTORY SEATD}"
shared="${2:?usage: guest.sh TRANSOM DIRECTORY SEATD}"
seatd="${3:?usage: guest.sh TRANSOM DIRECTORY SEATD}"
ignored=/dev/dri/by-path/pci-0000:00:10.0-card

export HOME=/tmp/home XDG_RUNTIME_DIR=/tmp/run SHELL=/bin/sh LANG=C.UTF-8
export LIBSEAT_BACKEND=seatd TRANSOM_LOG=debug
unset DISPLAY WAYLAND_DISPLAY
mkdir -p "$HOME" "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"
configure() {
    cat >/tmp/transom.stav.new <<END
gpu { ignored = ["$ignored"] }
binds."Mod+R" = change_output(current, mode(800, 600), confirm = true)
binds."Mod+B" = restore_outputs
binds."Mod+M" = turn_monitors_off
binds."Mod+T" = send_workspace_to_output(named("Virtual-3"))
binds."Mod+F" = show_workspace(on(named("Virtual-2")))
binds."Mod+Q" = quit(ask = false)
binds."ScrollUp" = change_output(current, mode(640, 480), confirm = true)
binds."ScrollDown" = restore_outputs
device "QEMU QEMU USB Tablet" { output = "Virtual-3" }
output unseen { virtual = true, position = { x = 0, y = 5000 } }
$1
END
    mv /tmp/transom.stav.new /tmp/transom.stav
}

configure 'input { mouse { natural_scroll = true } }'

on_terminal() {
    local number="$1"
    shift
    openvt -f -c "$number" -- "$@"
}

session() {
    local name="$1"
    shift
    openvt -f -c 1 -s -w -- bash "$0" --session "$transom" "$shared" "$name" "$@"
}

plug_when_asked() {
    local state
    for state in on off; do
        until [[ -e "$shared/$state" ]]; do sleep 0.05; done
        echo "$state" >/sys/class/drm/card1-Virtual-3/status
        udevadm trigger --action=change --subsystem-match=drm --sysname-match=card1
    done
}

configure_when_asked() {
    until [[ -e "$shared/usual" ]]; do sleep 0.05; done
    configure ""
}

show_lights() {
    while sleep 0.05; do
        cat /sys/class/leds/*::capslock/brightness >"$shared/lights"
    done
}

udevd --daemon
plug_when_asked &
configure_when_asked &
show_lights &
files_opened_by seat "$seatd" &
while [[ ! -S /run/seatd.sock ]]; do sleep 0.05; done

on_terminal 2 sh -c "exec cat >'$shared/other.typed'"
session switch --timeout 20
session change --timeout 60
session crash --panic 5
sleep 0.5
on_terminal 1 sh -c "touch '$shared/after.ready'; exec cat >'$shared/after.typed'"
cp "$HOME"/.local/state/transom/* "$shared"
while [[ ! -e "$shared/done" ]]; do sleep 0.05; done
