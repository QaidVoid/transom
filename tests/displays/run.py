#!/usr/bin/env python3
"""Runs Transom on the displays of a virtual machine.

The machine has two graphics cards, a keyboard, terminals and a kernel of its
own, and it reads the files of this system without changing them. Nothing
touches the displays and the session of the machine that this runs on.
"""

import argparse
import atexit
import json
import os
import pathlib
import shlex
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time

HERE = pathlib.Path(__file__).resolve().parent
TARGET = HERE.parent.parent / "target"
PROGRAMS = ["qemu-system-x86_64", "vng", "strace", "openvt", "foot", "seatd", "udevd", "udevadm"]
PATIENCE = 25
HEADER = 20
IGNORED, USED = "card0", "card1"
KEYS = {" ": "spc", "\n": "ret"}


class Machine:
    """A running virtual machine and the keyboard that belongs to it."""

    def __init__(self, kernel, transom, shared):
        self.shared = shared
        path = shared / "control"
        devices = [
            "-vga none",
            "-device virtio-gpu-pci,id=ignored,addr=10",
            "-device virtio-gpu-pci,id=used,addr=11,max_outputs=2",
            "-device virtio-keyboard-pci",
            "-device qemu-xhci,id=usb",
            f"-qmp unix:{path},server,nowait",
        ]
        programs = [str(transom), str(shared), shutil.which("seatd")]
        guest = shlex.join(["bash", str(HERE / "guest.sh"), *programs])
        with open(shared / "machine.log", "w") as log:
            self.process = subprocess.Popen(
                ["vng", "--run", str(kernel), "--user", "root", "--cpus", "4"]
                + ["--append", "fbcon=map:1"]
                + ["--memory", "3G", "--disable-microvm", "--rwdir", str(shared)]
                + [f"--qemu-opts={' '.join(devices)}", "--exec", guest],
                stdin=subprocess.DEVNULL,
                stdout=log,
                stderr=log,
                start_new_session=True,
            )
        atexit.register(self.stop)
        self.wait_for("the machine", path.exists)
        control = socket.socket(socket.AF_UNIX)
        control.connect(str(path))
        self.control = control.makefile("rw")
        self.control.readline()
        self.ask("qmp_capabilities")

    def stop(self):
        """Ends the machine, by force when it does not end by itself."""
        if self.process.poll() is not None:
            return
        (self.shared / "done").touch()
        try:
            self.process.wait(5)
        except subprocess.TimeoutExpired:
            os.killpg(self.process.pid, signal.SIGKILL)
            self.process.wait()

    def ask(self, name, **arguments):
        self.control.write(json.dumps({"execute": name, "arguments": arguments}) + "\n")
        self.control.flush()
        for line in self.control:
            answer = json.loads(line)
            if "error" in answer:
                sys.exit(f"{name}: {answer['error']['desc']}")
            if "return" in answer:
                return
        sys.exit("the machine is gone")

    def wait_for(self, what, is_done):
        end = time.monotonic() + PATIENCE
        while not is_done():
            if self.process.poll() is not None:
                sys.exit(f"the machine ended before {what}")
            if time.monotonic() > end:
                sys.exit(f"waited too long for {what}")
            time.sleep(0.02)

    def wait_for_file(self, name):
        self.wait_for(name, (self.shared / name).exists)

    def press(self, *keys):
        for keys, is_down in ((keys, True), (keys[::-1], False)):
            events = [
                {"type": "key", "data": {"down": is_down, "key": {"type": "qcode", "data": key}}}
                for key in keys
            ]
            self.ask("input-send-event", events=events)
            time.sleep(0.02)

    def plug(self, driver):
        self.ask("device_add", driver=driver, id=driver, bus="usb.0")

    def click(self, button):
        for is_down in (True, False):
            event = {"type": "btn", "data": {"down": is_down, "button": button}}
            self.ask("input-send-event", events=[event])

    def point(self, x, y):
        """Moves a tablet. The end is 32767."""
        axes = {"x": x, "y": y}.items()
        events = [{"type": "abs", "data": {"axis": axis, "value": at}} for axis, at in axes]
        self.ask("input-send-event", events=events)

    def type_into(self, name, text):
        """Types a line until the program that writes this file has it."""
        for character in text + "\n":
            self.press(KEYS.get(character, character))
        path = self.shared / f"{name}.typed"
        self.wait_for(f"{text!r} in {path.name}", lambda: text in path.read_text())

    def picture(self, name, monitor=0):
        path = self.shared / f"{name}.ppm"
        self.ask("screendump", filename=str(path), device="used", head=monitor)
        return path.read_bytes()

    def wait_for_picture(self, name, is_right, monitor=0):
        """Waits until a monitor shows a picture that is right."""
        self.wait_for(name, lambda: is_right(self.picture(name, monitor)))


def size(picture):
    """The width and height of a picture."""
    return tuple(int(number) for number in picture.split(b"\n", 3)[1].split())


def is_off(picture):
    """Whether a monitor is off. All that is there then is a message of the
    virtual machine in small letters."""
    return len(picture) - picture.count(0) < len(picture) / 100


def check(what, is_right):
    print("ok   " if is_right else "FAIL ", what)
    return is_right


def scenario(machine, shared):
    results = []

    def expect(what, is_right):
        results.append(check(what, is_right))

    def typed(name):
        return (shared / f"{name}.typed").read_text().split()

    def shows_window():
        return len(set(machine.picture("start")[HEADER:])) > 2

    def shows_window_on_second():
        machine.press("meta_l", "t")
        return not is_off(machine.picture("second", 1))

    def scrolls_to(button, wanted):
        def is_right(picture):
            if size(picture) == wanted:
                return not is_off(picture)
            machine.click(button)
            time.sleep(0.2)
            return False

        machine.wait_for_picture("scrolled", is_right)

    def has_lights(state):
        return lambda: set((shared / "lights").read_text().split()) == {state}

    machine.wait_for_file("switch.ready")
    machine.wait_for("a window", shows_window)
    machine.type_into("switch", "before")
    time.sleep(0.5)
    before = machine.picture("before")
    machine.press("ctrl", "alt", "f2")
    time.sleep(1)
    away = machine.picture("away")
    machine.type_into("other", "elsewhere")
    machine.press("ctrl", "alt", "f1")
    time.sleep(1.5)
    expect("another terminal takes the display", away != before)
    expect("the same picture comes back", machine.picture("back") == before)
    machine.type_into("switch", "after")
    machine.wait_for_file("switch.code")
    expect("keys reach only the visible session", typed("switch") == ["before", "after"])
    expect("keys reach the other terminal", typed("other") == ["elsewhere"])
    expect("the time limit ends the session", (shared / "switch.code").read_text() == "0\n")

    machine.wait_for_file("change.ready")
    machine.wait_for_picture("full", lambda it: not is_off(it))
    full = size(machine.picture("full"))
    machine.press("meta_l", "r")
    machine.wait_for_picture("small", lambda it: size(it) == (800, 600) and not is_off(it))
    machine.press("meta_l", "b")
    machine.wait_for_picture("again", lambda it: size(it) == full and not is_off(it))
    expect("a monitor changes its mode and goes back", True)
    machine.press("meta_l", "m")
    machine.wait_for_picture("asleep", is_off)
    machine.press("a")
    machine.wait_for_picture("awake", lambda it: not is_off(it))
    expect("a monitor sleeps until a key goes down", True)
    machine.press("caps_lock")
    machine.wait_for("a light", has_lights("1"))
    machine.press("caps_lock")
    machine.wait_for("no light", has_lights("0"))
    expect("the keyboard shows Caps Lock", True)
    machine.plug("usb-mouse")
    scrolls_to("wheel-down", (640, 480))
    expect("a mouse that is plugged in gets its settings", True)
    (shared / "usual").touch()
    scrolls_to("wheel-down", full)
    expect("a setting that is gone does not stay with the mouse", True)
    (shared / "on").touch()
    machine.wait_for("the second monitor", shows_window_on_second)
    machine.press("meta_l", "f")
    machine.plug("usb-tablet")
    time.sleep(2)
    machine.point(16000, 16000)
    machine.click("left")
    machine.press("meta_l", "r")
    machine.wait_for_picture("mapped", lambda it: size(it) == (800, 600), 1)
    expect("a tablet moves the pointer on its monitor", size(machine.picture("other")) == full)
    (shared / "off").touch()
    machine.wait_for_picture("unplugged", is_off, 1)
    machine.wait_for_picture("alone", lambda it: not is_off(it))
    expect("a monitor can be plugged in and unplugged", True)
    expect("all of that happens in one session", not (shared / "change.code").exists())
    machine.press("meta_l", "q")

    machine.wait_for_file("change.code")
    machine.wait_for_file("after.ready")
    machine.type_into("after", "usable")
    expect("the terminal is usable after a crash", typed("after") == ["usable"])
    expect("a crash is no success", (shared / "crash.code").read_text() == "101\n")
    reports = [path.read_text() for path in shared.glob("*.panic")]
    expect("a crash leaves a report", any("this was asked for" in it for it in reports))

    traces = "".join((shared / f"{it}.trace").read_text() for it in ["seat", "switch", "change", "crash"])
    expect("the chosen graphics card is opened", f'"/dev/dri/{USED}"' in traces)
    expect("the ignored graphics card is never opened", f'"/dev/dri/{IGNORED}"' not in traces)
    return all(results)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kernel", type=pathlib.Path, help="a kernel image whose modules are installed")
    parser.add_argument("--transom", type=pathlib.Path, default=TARGET / "debug/transom")
    arguments = parser.parse_args()
    missing = [name for name in PROGRAMS if shutil.which(name) is None]
    if missing:
        sys.exit(f"these programs are missing: {', '.join(missing)}")
    shared = pathlib.Path(tempfile.mkdtemp(prefix="displays-", dir=TARGET))
    machine = Machine(arguments.kernel.resolve(), arguments.transom.resolve(), shared)
    is_right = scenario(machine, shared)
    machine.stop()
    if not is_right:
        sys.exit(f"what happened is in {shared}")
    shutil.rmtree(shared)
    print("DISPLAYS_OK")


main()
