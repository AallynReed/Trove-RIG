"""Runs trove-rig-cli, and reads and writes the scenes it trades."""

import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

import bpy
import numpy as np

MAGIC = b"TRIGSCN1"
NAME = "trove-rig-cli"


class Problem(Exception):
    pass


def program():
    chosen = bpy.context.preferences.addons[__package__].preferences.program
    if chosen:
        path = bpy.path.abspath(chosen)
        if not os.path.isfile(path):
            raise Problem(f"There is no {path}. Change it in the preferences of the add-on.")
        return path
    found = shutil.which(NAME)
    if not found and sys.platform == "win32":
        path = Path(os.environ.get("LOCALAPPDATA", ""), "Programs", "Trove-RIG", NAME + ".exe")
        found = str(path) if path.is_file() else None
    if not found:
        raise Problem(f"{NAME} was not found. Install Trove-RIG, or choose it in the preferences of the add-on.")
    return found


def run(*words):
    """Returns the warnings."""
    flags = subprocess.CREATE_NO_WINDOW if sys.platform == "win32" else 0
    try:
        done = subprocess.run([program(), *map(str, words)], capture_output=True, creationflags=flags)
    except OSError as error:
        raise Problem(f"{NAME} can't be started: {error}") from error
    said = done.stderr.decode("utf-8", "replace").strip()
    if done.returncode:
        raise Problem(said.removeprefix("error: ") or f"{NAME} failed")
    return [line.removeprefix("warning: ") for line in said.splitlines()]


class Scene:
    """A scene that was read: `root` is the JSON part."""

    def __init__(self, data):
        size = struct.unpack_from("<I", data, 8)[0] if data[:8] == MAGIC else -1
        if size < 0:
            raise Problem(f"{NAME} is of another version than the add-on")
        self.root = json.loads(data[12 : 12 + size])
        self.data = memoryview(data)[12 + size :]

    def numbers(self, place, kind, width=None):
        all = np.frombuffer(self.data, kind, place["count"] * 4 // np.dtype(kind).itemsize, place["at"])
        return all.reshape(-1, width) if width else all


class Numbers:
    """The numbers of a scene that is being written."""

    def __init__(self):
        self.parts = []
        self.size = 0

    def add(self, values, kind="<f4"):
        data = np.ascontiguousarray(values, kind).tobytes()
        at = self.size
        self.parts.append(data)
        self.size += len(data)
        return {"at": at, "count": len(data) // 4}

    def scene(self, root):
        said = json.dumps(root).encode()
        said += b" " * (-len(said) % 4)
        return b"".join([MAGIC, struct.pack("<I", len(said)), said, *self.parts])


def read(path, rate):
    with tempfile.TemporaryDirectory(prefix="trove-rig-") as folder:
        made = Path(folder, "scene")
        warnings = run("to-scene", path, "--output", made, "--rate", rate)
        return Scene(made.read_bytes()), warnings


def write(path, root, numbers):
    with tempfile.TemporaryDirectory(prefix="trove-rig-") as folder:
        made = Path(folder, "scene")
        made.write_bytes(numbers.scene(root))
        return run("from-scene", made, "--output", path)
