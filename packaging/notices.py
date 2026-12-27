"""Collects the licenses of everything that is compiled into the app."""

import json
import pathlib
import subprocess
import sys

target = sys.argv[1]
command = ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target]
data = json.loads(subprocess.run(command, check=True, capture_output=True).stdout)
packages = {package["id"]: package for package in data["packages"]}
nodes = {node["id"]: node for node in data["resolve"]["nodes"]}

found = set()
wanted = [own["id"] for own in packages.values() if own["name"] in ("trove-rig-editor", "trove-rig-cli")]
while wanted:
    own = wanted.pop()
    if own in found:
        continue
    found.add(own)
    for part in nodes[own]["deps"]:
        if any(kind["kind"] is None for kind in part["dep_kinds"]):
            wanted.append(part["pkg"])

texts = {}
for own in sorted((packages[own] for own in found), key=lambda own: (own["name"], own["version"])):
    if own["source"] is None:
        continue
    folder = pathlib.Path(own["manifest_path"]).parent
    names = ("license", "licence", "copying", "notice", "unlicense")
    files = sorted(file for file in folder.iterdir() if file.is_file() and file.name.lower().startswith(names))
    text = "\n\n".join(file.read_text("utf-8", "replace").strip() for file in files)
    title = f"{own['name']} {own['version']} ({own['license'] or 'see below'}) {own['repository'] or ''}".strip()
    texts.setdefault(text, []).append(title)

with open(sys.argv[2], "w", encoding="utf-8", newline="\n") as out:
    for text, titles in texts.items():
        out.write("\n".join(titles) + "\n\n")
        if text:
            out.write(text + "\n\n")
        out.write("-" * 80 + "\n\n")
