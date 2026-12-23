#!/usr/bin/env bash
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1

failed=0
report() {
    if [[ -n "$2" ]]; then
        printf '%s:\n%s\n' "$1" "$2" >&2
        failed=1
    fi
}

sources=(crates docs fuzz/Cargo.toml fuzz/fuzz_targets tests README.md AGENTS.md Cargo.toml)
skip=(--exclude-dir=node_modules --exclude-dir=cache --exclude-dir=dist --exclude=bun.lock)

report "inline comments in Rust" \
    "$(grep -rnE '(^|[[:space:];{},)])//([^/!]|$)|/\*' crates fuzz/fuzz_targets --include='*.rs')"
report "comments in scripts and manifests" \
    "$(grep -rnE '^[[:space:]]*#([^!]|$)' tests crates fuzz/Cargo.toml Cargo.toml --include='*.sh' --include='*.toml' | grep -vE '\.rs:')"
report "comments in the site's source" \
    "$(grep -rnE '/\*|<!--|(^|[[:space:];{},)])//([^/]|$)' docs "${skip[@]}" --include='*.ts' --include='*.mts' --include='*.vue' --include='*.css' --include='*.svg')"
report "em-dashes" "$(grep -rn $'\u2014' "${sources[@]}" "${skip[@]}")"

exit "$failed"
