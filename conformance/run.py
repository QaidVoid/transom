#!/usr/bin/env python3
"""Builds the Wayland conformance suite and lets it test Transom.

The suite is a program of its own. A fixed revision of it is downloaded and
built below `target`, and nothing of it is part of Transom. It needs CMake, a
C++ compiler, GoogleTest and the headers of Boost.

Every test has to pass, except those in `expected.toml`, where each has its
reason. A test in that file that passes is a mistake as well.
"""

import argparse
import fnmatch
import hashlib
import io
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
TARGET = HERE.parent / "target" / "conformance"
REVISION = "1f6863933c60de45c299422d56a51d8cfd5d11e0"
SHA256 = "b2dded58e70324d1ebca7a72ed17a91fabf0207c06fbb91b70cd4dc9ffda6ed3"
SOURCE = f"https://codeload.github.com/canonical/wlcs/tar.gz/{REVISION}"
MESA = pathlib.Path("/usr/share/glvnd/egl_vendor.d/50_mesa.json")
PATIENCE = 400
TESTS_THAT_ACKNOWLEDGE = [
    "ext_image_copy_capture_v1.cpp",
    "wlr_layer_shell_v1.cpp",
    "xdg_decoration_v1.cpp",
    "xdg_popup.cpp",
    "xdg_surface_stable.cpp",
    "xdg_toplevel_stable.cpp",
]
RESULT = re.compile(r"^\[ *(RUN|OK|SKIP|FAILED)(?:PED)? *\] (\w[\w/]*\.[\w/]+)", re.MULTILINE)


def change(path, *changes):
    """Replaces text in a source file of the suite, which has to be there, and
    lets the file use `waiting.h`."""
    text = '#include "waiting.h"\n' + path.read_text()
    for before, after in changes:
        if before not in text:
            sys.exit(f"{path.name} has another content than expected")
        text = text.replace(before, after)
    path.write_text(text)


def let_clients_wait(source):
    """Lets the clients of the suite wait at three places.

    Many tests attach a picture to a surface that was never configured, which
    the protocol calls an error. Others expect that the pointer hits something
    that no output has shown yet. The one that is an input method never sends
    that it is one before a text field needs it.
    """
    shutil.copy(HERE / "waiting.h", source / "include")
    attach = "    void attach_buffer(ShmBuffer const& buffer)\n    {\n"
    destroy = "        wl_surface_destroy(surface_);\n"
    again = "    impl->server_roundtrip();\n"
    roundtrip = f"void wlcs::Client::roundtrip()\n{{\n{again}"
    change(
        source / "src/in_process_server.cpp",
        (attach, attach + "        waiting::before_picture(surface_, owner_);\n"),
        (destroy, f"        waiting::end(surface_);\n{destroy}"),
        (roundtrip, f"{roundtrip}    waiting::until_visible();\n{again}"),
        ("xdg_surface_ack_configure(", "waiting::acknowledge("),
    )
    listener = "[](void* data, auto, auto... args) { static_cast<XdgSurfaceStable*>(data)->configure(args...); }"
    getter = "    shell_surface = xdg_wm_base_get_xdg_surface(client.xdg_shell_stable(), surface);\n"
    change(
        source / "src/xdg_shell_stable.cpp",
        (getter, getter + "    waiting::begin(shell_surface, surface);\n"),
        (
            listener,
            "[](void* data, xdg_surface* role, uint32_t serial) { waiting::configured(role, serial);"
            " waiting::Handling const handling;"
            " static_cast<XdgSurfaceStable*>(data)->configure(serial); }",
        ),
        *(
            (
                f"static_cast<{it}*>(data)->configure(args...)",
                f"waiting::Handling const handling; static_cast<{it}*>(data)->configure(args...)",
            )
            for it in ("XdgToplevelStable", "XdgPopupStable")
        ),
    )
    acknowledge = "zwlr_layer_surface_v1_ack_configure(zwlr_layer_surface_v1, serial);\n"
    listen = "    zwlr_layer_surface_v1_add_listener(layer_surface, &listener, this);\n"
    change(
        source / "src/layer_shell_v1.cpp",
        (acknowledge, f"{acknowledge}waiting::configured(zwlr_layer_surface_v1, serial, true);\n"),
        (listen, f"{listen}    waiting::begin(layer_surface, surface);\n"),
    )
    for name in TESTS_THAT_ACKNOWLEDGE:
        change(source / "tests" / name, ("xdg_surface_ack_configure(", "waiting::acknowledge("))
    ready = "input_client.seat())}\n    {\n"
    change(
        source / "tests/zwp_text_input_v3_with_input_method_v2.cpp",
        (ready, f"{ready}        input_client.roundtrip();\n"),
    )
    change(
        source / "tests/wl_surface_input_region.cpp",
        *(
            (f"wl_surface_attach({it}, nullptr, 0, 0)", f"waiting::unmap({it})")
            for it in ("wl_surface", "parent_wl_surface", "sub_wl_surface", "upper_wl_surface")
        ),
    )


def build_suite(jobs):
    """Downloads and builds the suite. Returns its program."""
    directory = TARGET / f"suite-{REVISION[:12]}"
    program = directory / "build" / "wlcs"
    if program.exists():
        return program
    shutil.rmtree(directory, ignore_errors=True)
    with urllib.request.urlopen(SOURCE, timeout=60) as answer:
        archive = answer.read()
    if hashlib.sha256(archive).hexdigest() != SHA256:
        sys.exit("the downloaded suite is not the expected one")
    with tarfile.open(fileobj=io.BytesIO(archive)) as files:
        files.extractall(directory, filter="data")
    source = directory / f"wlcs-{REVISION}"
    let_clients_wait(source)
    options = [f"-DWLCS_BUILD_{it}=OFF" for it in ("ASAN", "TSAN", "UBSAN")]
    options += ["-DWLCS_FATAL_COMPILE_WARNINGS=OFF", "-DCMAKE_BUILD_TYPE=Release"]
    build = program.parent
    run_quietly("cmake", "-S", source, "-B", build, *options)
    run_quietly("cmake", "--build", build, f"-j{jobs}")
    return program


def run_quietly(*command):
    done = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    if done.returncode:
        sys.exit(f"{done.stdout[-4000:]}\n{command[0]} failed")


def build_transom():
    """Builds Transom as the library that the suite loads."""
    manifest = HERE / "Cargo.toml"
    environment = {**os.environ, "CARGO_TARGET_DIR": str(TARGET)}
    command = ["cargo", "build", "--locked", "--manifest-path", str(manifest)]
    if subprocess.run(command, env=environment).returncode:
        sys.exit("Transom cannot be built")
    return TARGET / "debug" / "libtransom_conformance.so"


def run_tests(program, library, filter, parts):
    """Runs the tests in several processes. Returns what each test answered."""
    with tempfile.TemporaryDirectory(dir=TARGET) as home:
        environment = {
            "PATH": os.environ["PATH"],
            "LD_LIBRARY_PATH": os.environ.get("LD_LIBRARY_PATH", ""),
            "HOME": home,
            "XDG_RUNTIME_DIR": home,
            "GTEST_TOTAL_SHARDS": str(parts),
        }
        if MESA.exists():
            environment["__EGL_VENDOR_LIBRARY_FILENAMES"] = str(MESA)
        logs = [TARGET / f"part-{part}.log" for part in range(parts)]
        processes = []
        for part, log in enumerate(logs):
            with open(log, "w") as output:
                processes.append(
                    subprocess.Popen(
                        [program, library, f"--gtest_filter={filter}"],
                        env={**environment, "GTEST_SHARD_INDEX": str(part)},
                        stdin=subprocess.DEVNULL,
                        stdout=output,
                        stderr=output,
                    )
                )
        for process in processes:
            try:
                process.wait(PATIENCE)
            except subprocess.TimeoutExpired:
                process.kill()
    results = {}
    for log in logs:
        for result, name in RESULT.findall(log.read_text(errors="replace")):
            results[name] = result
    return results


def compare(results, expected, is_whole):
    """Prints every test that did something else than expected. Returns whether
    there is none."""
    wanted, unused = {}, []
    for result, group in (("FAILED", "failing"), ("SKIP", "skipped")):
        for entry in expected[group]:
            for pattern in entry["tests"]:
                names = fnmatch.filter(results, pattern)
                wanted.update(dict.fromkeys(names, result))
                if not names and is_whole:
                    unused.append(pattern)
    says = {"RUN": "ended the suite", "OK": "passes", "SKIP": "is skipped", "FAILED": "fails"}
    wrong = [name for name, result in results.items() if result != wanted.get(name, "OK")]
    for name in sorted(wrong):
        print(f"{name} {says[results[name]]}, but {says[wanted.get(name, 'OK')]} usually")
    for pattern in unused:
        print(f"there is no test for the expected {pattern}")
    return not wrong and not unused


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("filter", nargs="?", default="*", help="only tests with such names")
    parser.add_argument("--jobs", type=int, default=min(os.cpu_count() or 1, 12))
    options = parser.parse_args()
    TARGET.mkdir(parents=True, exist_ok=True)
    expected = tomllib.loads((HERE / "expected.toml").read_text())
    program, library = build_suite(options.jobs), build_transom()
    results = run_tests(program, library, options.filter, options.jobs)
    counts = [list(results.values()).count(it) for it in ("OK", "FAILED", "SKIP")]
    is_right = compare(results, expected, options.filter == "*")
    print("{} passed, {} failed and {} were skipped".format(*counts))
    if not is_right or not results:
        sys.exit("CONFORMANCE_FAILED")
    print("CONFORMANCE_OK")


if __name__ == "__main__":
    main()
