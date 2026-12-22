#!/usr/bin/env bash
set -euo pipefail

binary="${1:?usage: tests/linked-libraries.sh BINARY}"
forbidden='^lib(glib|gobject|gio|pango|pangocairo|cairo|dbus-1|pipewire)[-.0-9]*\.so'

failed=0
while read -r library; do
    path="$(ldd "$binary" | awk -v name="$library" '$1 == name { print $3 }')"
    brought_in="$library"
    if [[ "$library" != libinput.so.* && -n "$path" ]]; then
        brought_in+=$'\n'"$(ldd "$path" | awk '{ print $1 }')"
    fi
    if found="$(grep -E "$forbidden" <<<"$brought_in")"; then
        printf '%s links forbidden libraries. %s brings in:\n%s\n' "$binary" "$library" "$found" >&2
        failed=1
    fi
done < <(objdump -p "$binary" | awk '$1 == "NEEDED" { print $2 }')

exit "$failed"
