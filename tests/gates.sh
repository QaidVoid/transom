#!/usr/bin/env bash
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1

target="${CARGO_TARGET_DIR:-$PWD/target}"
logs="$target/gates"
mkdir -p "$logs"

mesa=/usr/share/glvnd/egl_vendor.d/50_mesa.json
if [[ -f "$mesa" ]]; then
    export __EGL_VENDOR_LIBRARY_FILENAMES="$mesa"
fi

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

other_crates() {
    local crate
    for crate in fuzz conformance; do
        cargo fmt --manifest-path "$crate/Cargo.toml" -- --check &&
            CARGO_TARGET_DIR="$target/fuzz-check" \
                cargo check --manifest-path "$crate/Cargo.toml" --locked || return 1
    done
}

git_sources() {
    ! grep 'source = "git+' Cargo.lock |
        grep -v 'git+https://github.com/Smithay/smithay'
}

unsafe_code() {
    ! grep -rnE '(allow|expect|warn)\((unsafe_code|warnings)' crates --include='*.rs' |
        grep -v '^crates/transom/src/gl\.rs:'
}

site() {
    cd docs && bun install --frozen-lockfile && bun run build
}

jobs=()
step format cargo fmt --all -- --check & jobs+=($!)
step prose-and-comments tests/prose-and-comments.sh & jobs+=($!)
step git-sources git_sources & jobs+=($!)
step unsafe-code unsafe_code & jobs+=($!)
step tests tests_and_binary & jobs+=($!)
step lint lint & jobs+=($!)
step api-docs api_docs & jobs+=($!)
step other-crates other_crates & jobs+=($!)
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
