#!/usr/bin/env bash
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1

target="${CARGO_TARGET_DIR:-$PWD/target}"
logs="$target/gates"
mkdir -p "$logs"

step() {
    local name="$1"
    shift
    if "$@" >"$logs/$name.log" 2>&1; then
        echo "ok    $name"
    else
        echo "FAIL  $name"
        tail -n 60 "$logs/$name.log"
        return 1
    fi
}

lint() {
    CARGO_TARGET_DIR="$target/lint" \
        cargo clippy --workspace --all-targets --all-features -- -D warnings
}

api_docs() {
    CARGO_TARGET_DIR="$target/api-docs" RUSTDOCFLAGS="-D warnings" \
        cargo doc --workspace --no-deps --all-features
}

tests_and_binary() {
    cargo test --workspace --all-features &&
        cargo build --package transom &&
        tests/linked-libraries.sh "$target/debug/transom"
}

git_sources() {
    ! grep 'source = "git+' Cargo.lock |
        grep -v 'git+https://github.com/Smithay/smithay'
}

site() {
    cd docs && bun install --frozen-lockfile && bun run build
}

jobs=()
step format cargo fmt --all -- --check & jobs+=($!)
step prose-and-comments tests/prose-and-comments.sh & jobs+=($!)
step git-sources git_sources & jobs+=($!)
step tests tests_and_binary & jobs+=($!)
step lint lint & jobs+=($!)
step api-docs api_docs & jobs+=($!)
step site site & jobs+=($!)

failed=0
for job in "${jobs[@]}"; do
    wait "$job" || failed=1
done

if ((failed)); then
    echo "GATES_FAILED"
    exit 1
fi
echo "GATES_OK"
