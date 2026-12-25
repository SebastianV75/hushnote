#!/usr/bin/env python3
"""Keep a virtual pointer and keyboard on a Wayland seat until this process ends.

Headless sway has neither device. Without a pointer, `swaymsg seat cursor` does
nothing; without a keyboard, a window never learns that it has the focus.
`scripts/verify.sh window` starts this helper and leaves it running. A line on its
standard input, `ctrl+r SECONDS`, holds those keys down that long and lets them go; the
window repeats them by itself, as with a real keyboard. It answers `done` on its output.
"""

import array
import os
import select
import signal
import socket
import struct
import sys
import time

WL_DISPLAY_ID = 1
_DISPLAY_SYNC = 0
_DISPLAY_GET_REGISTRY = 1
_DISPLAY_EV_ERROR = 0
_REGISTRY_BIND = 0
_REGISTRY_EV_GLOBAL = 0
_CALLBACK_EV_DONE = 0

# zwlr_virtual_pointer_manager_v1 / zwlr_virtual_pointer_v1
_VP_MANAGER_CREATE = 0
_VP_DESTROY = 8

# zwp_virtual_keyboard_manager_v1 / zwp_virtual_keyboard_v1
_VK_MANAGER_CREATE = 0
_VK_KEYMAP = 0
_VK_KEY = 1
_VK_MODIFIERS = 2
_VK_DESTROY = 3
_KEYMAP_XKB_V1 = 1

# linux/input-event-codes.h, and the bit of Control in the keymap below.
_KEY_LEFTCTRL = 29
_KEY_R = 19
_MOD_CONTROL = 4

KEYMAP = """xkb_keymap {
	xkb_keycodes  { include "evdev+aliases(qwerty)" };
	xkb_types     { include "complete" };
	xkb_compat    { include "complete" };
	xkb_symbols   { include "pc+us+inet(evdev)" };
	xkb_geometry  { include "pc(pc105)" };
};
"""


class WaylandError(RuntimeError):
    pass


def _string(value):
    data = value.encode() + b"\0"
    padded = data + b"\0" * (-len(data) % 4)
    return struct.pack("<I", len(data)) + padded


def _uint(*values):
    return struct.pack("<" + "I" * len(values), *values)


class Connection:
    def __init__(self, display):
        runtime = os.environ.get("XDG_RUNTIME_DIR", "")
        path = display if display.startswith("/") else os.path.join(runtime, display)
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(10)
        try:
            self.sock.connect(path)
        except OSError as exc:
            raise WaylandError(f"cannot connect to Wayland display {path}: {exc}") from exc
        self._next_id = 2
        self._buf = b""
        self.globals = {}
        self._registry = self._new_id()
        self.send(WL_DISPLAY_ID, _DISPLAY_GET_REGISTRY, _uint(self._registry))
        self.roundtrip()

    def _new_id(self):
        new = self._next_id
        self._next_id += 1
        return new

    def send(self, obj, opcode, payload=b"", fds=()):
        header = struct.pack("<II", obj, ((8 + len(payload)) << 16) | opcode)
        data = header + payload
        if fds:
            self.sock.sendmsg(
                [data],
                [(socket.SOL_SOCKET, socket.SCM_RIGHTS, array.array("i", fds))],
            )
        else:
            self.sock.sendall(data)

    def bind(self, interface, version):
        if interface not in self.globals:
            raise WaylandError(f"compositor does not offer {interface}")
        name, offered = self.globals[interface]
        new = self._new_id()
        payload = _uint(name) + _string(interface) + _uint(min(version, offered), new)
        self.send(self._registry, _REGISTRY_BIND, payload)
        return new

    def roundtrip(self):
        callback = self._new_id()
        self.send(WL_DISPLAY_ID, _DISPLAY_SYNC, _uint(callback))
        while True:
            obj, opcode, body = self._read_event()
            if obj == callback and opcode == _CALLBACK_EV_DONE:
                return
            self._dispatch(obj, opcode, body)

    def _read_event(self):
        while True:
            if len(self._buf) >= 8:
                obj, word = struct.unpack_from("<II", self._buf)
                size = word >> 16
                if size < 8:
                    raise WaylandError("short Wayland message")
                if len(self._buf) >= size:
                    body = self._buf[8:size]
                    self._buf = self._buf[size:]
                    return obj, word & 0xFFFF, body
            chunk = self.sock.recv(4096)
            if not chunk:
                raise WaylandError("Wayland connection closed")
            self._buf += chunk

    def _dispatch(self, obj, opcode, body):
        if obj == WL_DISPLAY_ID and opcode == _DISPLAY_EV_ERROR:
            _, code, length = struct.unpack_from("<III", body)
            message = body[12 : 12 + length - 1].decode(errors="replace")
            raise WaylandError(f"protocol error {code}: {message}")
        if obj == self._registry and opcode == _REGISTRY_EV_GLOBAL:
            name, length = struct.unpack_from("<II", body)
            interface = body[8 : 8 + length - 1].decode()
            offset = 8 + length + (-length % 4)
            (version,) = struct.unpack_from("<I", body, offset)
            self.globals[interface] = (name, version)

    def close(self):
        try:
            self.sock.close()
        except OSError:
            pass


def _keymap_fd():
    data = KEYMAP.encode()
    fd = os.memfd_create("hushnote-keymap")
    os.write(fd, data)
    os.lseek(fd, 0, os.SEEK_SET)
    return fd, len(data)


def _press_ctrl_r(conn, keyboard, seconds):
    def key(code, down):
        now = int(time.monotonic() * 1000) & 0xFFFFFFFF
        conn.send(keyboard, _VK_KEY, _uint(now, code, int(down)))

    key(_KEY_LEFTCTRL, True)
    conn.send(keyboard, _VK_MODIFIERS, _uint(_MOD_CONTROL, 0, 0, 0))
    key(_KEY_R, True)
    conn.roundtrip()
    time.sleep(seconds)
    key(_KEY_R, False)
    key(_KEY_LEFTCTRL, False)
    conn.send(keyboard, _VK_MODIFIERS, _uint(0, 0, 0, 0))
    conn.roundtrip()


def hold():
    display = os.environ.get("WAYLAND_DISPLAY")
    if not display:
        raise WaylandError("WAYLAND_DISPLAY is not set")
    conn = Connection(display)
    if "wl_seat" not in conn.globals:
        raise WaylandError("compositor does not offer wl_seat")
    seat = conn.bind("wl_seat", 1)
    pointer_manager = conn.bind("zwlr_virtual_pointer_manager_v1", 1)
    keyboard_manager = conn.bind("zwp_virtual_keyboard_manager_v1", 1)

    pointer = conn._new_id()
    # seat may be null in the protocol; passing ours keeps the device on this seat.
    conn.send(pointer_manager, _VP_MANAGER_CREATE, _uint(seat, pointer))

    keyboard = conn._new_id()
    conn.send(keyboard_manager, _VK_MANAGER_CREATE, _uint(seat, keyboard))
    fd, size = _keymap_fd()
    try:
        conn.send(keyboard, _VK_KEYMAP, _uint(_KEYMAP_XKB_V1, size), fds=(fd,))
    finally:
        os.close(fd)
    conn.roundtrip()

    stop = False

    def _stop(_signum, _frame):
        nonlocal stop
        stop = True

    signal.signal(signal.SIGTERM, _stop)
    signal.signal(signal.SIGINT, _stop)
    sys.stdout.write("ready\n")
    sys.stdout.flush()
    orders = [sys.stdin]
    while not stop:
        ready, _, _ = select.select(orders, [], [], 0.2)
        if ready:
            line = sys.stdin.readline()
            if not line:
                orders = []  # nobody can ask for more keys
            elif line.startswith("ctrl+r "):
                _press_ctrl_r(conn, keyboard, float(line.split()[1]))
                sys.stdout.write("done\n")
                sys.stdout.flush()
            else:
                raise WaylandError(f"unknown order: {line.strip()}")
        # Drain events so the compositor does not fill the socket.
        conn.sock.settimeout(0)
        try:
            while True:
                chunk = conn.sock.recv(4096)
                if not chunk:
                    raise WaylandError("Wayland connection closed")
                conn._buf += chunk
        except (BlockingIOError, socket.timeout):
            pass
        conn.sock.settimeout(10)

    conn.send(pointer, _VP_DESTROY)
    conn.send(keyboard, _VK_DESTROY)
    conn.roundtrip()
    conn.close()


def main():
    try:
        hold()
    except WaylandError as exc:
        print(f"window-input: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
