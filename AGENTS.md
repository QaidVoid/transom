# Transom agent rules

Transom is a Wayland compositor and window manager written in Rust. These rules apply to every change in this repository.

## Workspace

- Crates live in `crates/<name>/`. A new crate is justified only by a heavy dependency or a real boundary, not by tidiness.
  - `transom`: the compositor binary, with its backends, protocols, input and rendering.
  - `transom-core`: outputs, workspaces, windows, layouts, focus and actions. It is deterministic and has no display, rendering or time dependency.
  - `transom-config`: loading and checking the configuration, hooks and user layouts.
  - `transom-ipc`: message types and a small blocking client.
  - `transom-test`: the headless test harness.
- Every crate manifest inherits the workspace package fields and lints, and has a one-line `description`.
- The compositor must not link glib, pango, cairo, D-Bus or PipeWire, directly or through a dependency. The only exception is what the system's libinput brings in. A program that needs these libraries runs as its own process.

## Version control

- Use `jj` when the checkout has a `.jj` directory, and do not mix in `git` commands there. Use `git` in every other checkout.
- Never push and never open pull requests unless the user explicitly asks.
- Commit messages use `type: imperative message` or `type(scope): imperative message`. Keep the first line within 68 characters and the body short.
- Commit a change once it is a coherent unit and all gates pass. Split large work into several validated commits.
- Read the status and the diff before every commit, so it contains only what you intend.

## Dependencies

- Dependencies come from crates.io. The only exception is Smithay, pinned to one git revision in the root manifest.
- Bump the Smithay revision in a commit of its own, after reading its changelog, and never as part of other work.
- Declare every dependency once in `[workspace.dependencies]`, with the smallest feature set that works.
- Before adding one, check that it is needed, maintained, permissively licensed, free of build-time downloads, and adds no duplicate major version.

## Code

- Keep it simple. Do not add abstractions, traits, feature flags or settings for cases nothing uses yet. If a change seems to need that, stop and ask first.
- Optimize only with a measurement in hand.
- Avoid allocation in paths that run for every frame or input event. Reuse buffers.
- Nothing a client, a configuration or another process sends may cause a panic or a hang.
- Use `expect` only for internal invariants, and write the message as the invariant that was broken.
- `unsafe` is denied in the whole workspace. There are two exceptions. `crates/transom/src/gl.rs` creates the GL renderer and finds out whether the GPU was reset. `crates/transom/src/shared_memory.rs` writes pictures into memory that a client shares. Both explain in their doc comments why each call is sound. The test crate in `conformance/` is no part of the workspace and needs it for the bindings of the suite. Ask before using it anywhere else or for anything more.
- Never copy or translate code from projects under a copyleft license.

## Comments and documentation

- Every public item has a doc comment that says what it is for and how it behaves. Cover `# Errors` and `# Panics` where they apply.
- Never write inline comments. This holds for Rust, scripts, styles, templates and manifests. When code needs an explanation, rename or restructure it, or put the reason in the doc comment of the item.
- Never mention planning documents, task identifiers or other projects of the same kind in code, comments, docs, tests or commit messages. Describe the behavior itself. Protocols, standards and direct dependencies may be named.
- Do not use em-dashes in any prose, and do not substitute them with `--`, a spaced hyphen or a semicolon. Write complete sentences.

## Releases

- `release-plz` proposes a release in a pull request and publishes it when that is merged. Never publish by hand, and never change a version yourself.
- Nothing is published while Smithay comes from git. Once a release of it has what Transom uses, name that version in the root manifest and set `publish = true` there.
- The workflows in `.github/workflows/` pin every action to a commit, with its version behind it.

## Tests

- Test behavior, not implementation. A test must fail when something a user, a client or a caller can observe breaks. Do not test getters, derives, constructors or anything the compiler already guarantees.
- Do not add a test that repeats what another test already covers.
- Every bug fix comes with a regression test that fails without the fix. Name it after the behavior that was broken.
- Name each test after the behavior it checks, for example `closing_a_window_focuses_the_previous_one`.
- Unit tests live in a sibling `<module>_tests.rs` file, wired at the bottom of the module with `#[cfg(test)]` and `#[path]`. Tests of a whole feature go in `crates/<name>/tests/` and use the harness.
- Use property tests for invariants over many inputs, and keep the regression file when one fails.
- Everything parsed from another process has a fuzz target in `fuzz/`. Run one with `cargo +nightly fuzz run --target-dir target/fuzz <name>`.
- A random test that fails prints its seed. Keep the case as a named test of the behavior that was broken.
- After a change to how clients are handled, let hostile ones run for longer with `TRANSOM_ENDURANCE_SECONDS=600 cargo test -p transom-test --test endurance`.
- After a change to how displays, seats or terminals are used, run `tests/displays/run.py KERNEL`. It uses the displays of a virtual machine. The [contributing page](docs/contributing/index.md) says what it needs.
- After a change to a protocol, run `conformance/run.py`. It lets the public conformance suite test Transom. Each test that may fail is in `conformance/expected.toml` with its reason, and one that starts to pass has to leave that file.
- Tests never use the display, session bus or runtime directory of the machine they run on.

## Safety on a developer's machine

- Never start Transom on a real TTY, take over a seat or replace the running session. Leave checks on real displays to the user, with exact commands.
- Never open a nested window on the user's desktop without asking first.

## Documentation site

- The site lives in `docs/`. It is built with VitePress and `bun`. Never use `npm`.
- Document only what works today. Say so plainly when something is not built yet.
- Pin exact versions and commit `docs/bun.lock`.
- Give each page one topic, with short sections, and tables for what a reader looks up. `docs/reference.ts` makes the pages of the settings and actions from the doc comments in `prelude.stav`.

## Gates

`tests/gates.sh` runs every gate and prints `GATES_OK` when all pass. Logs go to `target/gates/`. Run it before every commit and read its output. Never silence a lint to pass a gate.
