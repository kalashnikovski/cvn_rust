"""Checks that THIRD_PARTY_LICENSES.md holds every licence text it should.

Run it from the top of the repository, after `python tools/make_notices.py`:

    python tools/check_notices.py

It looks for the texts by itself and not as `make_notices.py` does, so that a
text that script passes over is noticed here. It asks cargo which crates a
build uses (nothing is built or fetched), reads every licence file in each
crate's source, at any depth, and the licence files of the npm packages that
are compiled into the wallet window's screens, and says which of those texts
are not in THIRD_PARTY_LICENSES.md. It ends with 1 if any is missing.

Left out on purpose, as in `make_notices.py`: folders whose name begins with a
dot (a file named `license.yml` in `.github` is a check of licences, not a
licence), and the folder `vendor` of `libdbus-sys` while its feature
`vendored` is off (the system's own D-Bus library is used, and nothing of
that folder is built).

The npm packages are those found in the screens on 10 December 2026 by
building them with a source map (`npx vite build --sourcemap`): `svelte` and
`@tauri-apps/api`, and no other. Their texts are read from
`wallet-window/node_modules` if it is there.
"""
import json
import re
import subprocess
import sys
from pathlib import Path

TOP = Path(__file__).resolve().parent.parent
LICENCE_FILE = re.compile(r"^(licen[cs]e|copying|copyright|notice|unlicense|unicode-license)", re.IGNORECASE)
SYSTEMS = ["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"]
# One workspace holds the node and the wallet window, and one answer names
# the crates of both.
MANIFESTS = [TOP / "Cargo.toml"]
SCREEN_PACKAGES = ["svelte", "@tauri-apps/api"]


def plain(text):
    return text.replace("\r\n", "\n").replace("\r", "\n").rstrip("\n")


folders = {}
features = {}
for manifest in MANIFESTS:
    for system in SYSTEMS:
        asked = subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--locked", "--offline",
             "--filter-platform", system, "--manifest-path", str(manifest)],
            capture_output=True, text=True, encoding="utf-8",
        )
        if asked.returncode != 0:
            print(f"left out, cargo cannot name its crates offline: {system}")
            continue
        answer = json.loads(asked.stdout)
        names = {}
        for package in answer["packages"]:
            if package["source"] is not None:
                key = (package["name"], package["version"])
                names[package["id"]] = key
                folders[key] = Path(package["manifest_path"]).parent
        for node in answer["resolve"]["nodes"]:
            if node["id"] in names:
                features.setdefault(names[node["id"]], set()).update(node["features"])

held = plain((TOP / "THIRD_PARTY_LICENSES.md").read_text(encoding="utf-8"))
missing = []
looked_at = 0
for (name, version), folder in sorted(folders.items()):
    for file in sorted(folder.rglob("*")):
        inside = file.relative_to(folder).parts
        if not file.is_file() or not LICENCE_FILE.match(file.name):
            continue
        if any(part.startswith(".") for part in inside):
            continue
        if name == "libdbus-sys" and inside[0] == "vendor" and "vendored" not in features.get((name, version), ()):
            continue
        looked_at += 1
        if plain(file.read_bytes().decode("utf-8", errors="replace")) not in held:
            missing.append(f"{name} {version}: {'/'.join(inside)}")

modules = TOP / "wallet-window" / "node_modules"
for package in SCREEN_PACKAGES:
    folder = modules / package
    if not folder.is_dir():
        print(f"not looked at, wallet-window/node_modules is not there: {package}")
        continue
    for file in sorted(folder.iterdir()):
        if file.is_file() and LICENCE_FILE.match(file.name):
            looked_at += 1
            if plain(file.read_bytes().decode("utf-8", errors="replace")) not in held:
                missing.append(f"{package} (npm, in the window's screens): {file.name}")

print(f"{looked_at} licence files looked at, {len(missing)} not in THIRD_PARTY_LICENSES.md")
for one in missing:
    print("  missing:", one)
sys.exit(1 if missing else 0)
