"""Writes THIRD_PARTY_NOTICES.md and THIRD_PARTY_LICENSES.md from the two lock files.

Run it from the top of the repository after any change to a Cargo.lock:

    python tools/make_notices.py

It asks cargo which crates a build uses and under which licence each is
published (`cargo metadata`, which builds nothing and, with `--locked
--offline`, fetches nothing). The node's workspace and the wallet window's
are asked apart, because they are built apart: nothing the window needs is
in the node.

It does this for each system in SYSTEMS. Cargo can name the crates of a
system only when their sources are in the local cargo registry. If they are
not, that system is left out, nothing is fetched, and the opening text of
THIRD_PARTY_NOTICES.md says so. To bring a system in, put its crates in the
registry (`cargo fetch --target <system>` on a machine that may go online),
then run this again.

The licence texts come from each crate's own source folder in the registry.
Crates whose text is byte for byte the same (line endings aside) share one
copy. The script needs no network and writes the same bytes every time.
"""
import json
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path

TOP = Path(__file__).resolve().parent.parent
OUT = TOP / "THIRD_PARTY_NOTICES.md"
OUT_LICENCES = TOP / "THIRD_PARTY_LICENSES.md"
# The first is required. The others are left out if cargo cannot name their crates offline.
SYSTEMS = [
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
]
SYSTEM_NAMES = {
    "x86_64-pc-windows-msvc": "Windows on a 64-bit Intel or AMD processor",
    "x86_64-unknown-linux-gnu": "Linux on a 64-bit Intel or AMD processor",
    "aarch64-unknown-linux-gnu": "Linux on a 64-bit ARM processor",
}
NODE_MANIFEST = TOP / "Cargo.toml"
WINDOW_MANIFEST = TOP / "wallet-window" / "src-tauri" / "Cargo.toml"

# A file in a crate's top folder is a licence file if its name starts like this.
LICENCE_FILE = re.compile(r"^(licen[cs]e|copying|copyright|notice|unlicense|unicode-license)", re.IGNORECASE)
# Licences whose standard text is well known, by SPDX name.
STANDARD = {
    "0BSD", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0", "CC0-1.0",
    "CDLA-Permissive-2.0", "ISC", "LLVM-exception", "MIT", "MIT-0", "MPL-2.0",
    "Unicode-3.0", "Unicode-DFS-2016", "Unlicense", "Zlib",
}


def ask(manifest, system):
    """cargo metadata for one manifest and one system: (packages, error text)."""
    asked = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--offline",
         "--filter-platform", system, "--manifest-path", str(manifest)],
        capture_output=True, text=True, encoding="utf-8",
    )
    if asked.returncode != 0:
        return None, asked.stderr
    return json.loads(asked.stdout)["packages"], ""


def crates(packages):
    """Every crate in the answer that is not this repository's own, as a dict
    keyed by (name, version) -> (licence, where it is published, source folder, licence_file)."""
    found = {}
    for package in packages:
        if package["source"] is None:  # one of this repository's own
            continue
        licence = package.get("license") or (
            "see the file " + package["license_file"] if package.get("license_file") else "NOT STATED"
        )
        folder = Path(package["manifest_path"]).parent
        found[(package["name"], package["version"])] = (
            licence, package.get("repository") or "", folder, package.get("license_file") or "",
        )
    return found


def listed(found):
    lines = []
    for name, version in sorted(found):
        licence, where, _, _ = found[(name, version)]
        line = f"- `{name}` {version}: {licence}"
        if where:
            line += f" ({where})"
        lines.append(line)
    return "\n".join(lines)


def counted(found):
    count = Counter(value[0] for value in found.values())
    return "\n".join(f"- {licence}: {number}" for licence, number in sorted(count.items()))


def licence_files(folder, declared_file):
    """The licence files of one crate: [(file name, text)], by file name.
    Text is read as UTF-8 (bad bytes replaced) with line endings made LF."""
    names = set()
    if folder.is_dir():
        for entry in folder.iterdir():
            if entry.is_file() and LICENCE_FILE.match(entry.name):
                names.add(entry.name)
    if declared_file:
        declared = folder / declared_file
        if declared.is_file():
            names.add(declared_file)
    files = []
    for name in sorted(names):
        raw = (folder / name).read_bytes().decode("utf-8", errors="replace")
        files.append((name, raw.replace("\r\n", "\n").replace("\r", "\n")))
    return files


def standard_only(expression):
    """True if a licence expression names only standard licences."""
    words = [w for w in re.split(r"[\s()/]+", expression) if w and w not in ("AND", "OR", "WITH")]
    return bool(words) and all(w in STANDARD for w in words)


def fence_for(text):
    longest = max((len(run) for run in re.findall(r"~+", text)), default=0)
    return "~" * max(8, longest + 1)


def licences_file(everything):
    """THIRD_PARTY_LICENSES.md for a dict of crates. Returns (text, distinct texts, crates without a file)."""
    groups = {}  # text -> set of (name, version)
    without = []
    for (name, version), (licence, where, folder, declared) in sorted(everything.items()):
        files = licence_files(folder, declared)
        if not files:
            without.append((name, version, licence, where))
        for _, text in files:
            groups.setdefault(text, set()).add((name, version))
    ordered = sorted(groups.items(), key=lambda item: (sorted(item[1]), item[0]))

    parts = [
        "# Third-party licences\n",
        "These are the licence texts of the crates named in `THIRD_PARTY_NOTICES.md`, as each crate's authors "
        "ship them in its source. This file is written by `tools/make_notices.py`.\n",
        "Crates that ship the same text share one copy. Above each copy are the crates it belongs to. "
        "A crate that ships more than one licence file appears under each. "
        f"There are {len(ordered)} distinct texts. "
        f"{len(without)} crate{'s' if len(without) != 1 else ''} ship{'' if len(without) != 1 else 's'} "
        "no licence file; they are listed after the texts.\n",
    ]
    for number, (text, owners) in enumerate(ordered, 1):
        parts.append(f"## Text {number}\n")
        parts.append("Used by:\n")
        parts.append("\n".join(f"- `{name}` {version}" for name, version in sorted(owners)) + "\n")
        fence = fence_for(text)
        parts.append(f"{fence}\n{text.rstrip(chr(10))}\n{fence}\n")
    if without:
        parts.append("## Crates that ship no licence file\n")
        parts.append(
            "These crates carry no licence file in their source. Each is listed with the licence its authors "
            "declare and where it is published.\n"
        )
        for name, version, licence, where in without:
            parts.append(f"### `{name}` {version}\n")
            lines = [f"- Declared licence: {licence}"]
            if where:
                lines.append(f"- Repository: {where}")
            parts.append("\n".join(lines) + "\n")
            if standard_only(licence):
                parts.append("The standard text of each licence named above applies. No copyright line is given here, because the crate ships none.\n")
            else:
                parts.append("The crate ships no text, and the declared licence is not one of the standard ones. Its text must be taken from the repository above before a program is published.\n")
    return "\n".join(parts), len(ordered), without


# Ask for every system. The first must work; another that does not is left out.
used = []     # (system, node packages, window packages)
left_out = []
for index, system in enumerate(SYSTEMS):
    node_packages, node_error = ask(NODE_MANIFEST, system)
    window_packages, window_error = ask(WINDOW_MANIFEST, system)
    if node_packages is None or window_packages is None:
        if index == 0:
            sys.exit(f"cargo metadata failed for {system}:\n{node_error}{window_error}")
        left_out.append(system)
        continue
    used.append((system, crates(node_packages), crates(window_packages)))

node = {}
window = {}
for _, node_found, window_found in used:
    node.update(node_found)
    window.update(window_found)
only_window = {key: value for key, value in window.items() if key not in node}

per_system = "\n".join(
    f"- `{system}` ({SYSTEM_NAMES[system]}): {len(n)} crates for the node, miner and text wallet, "
    f"{len(w)} for the wallet window"
    for system, n, w in used
)
covered = ", ".join(f"`{system}`" for system, _, _ in used)
if left_out:
    left_text = (
        "These systems are left out: "
        + ", ".join(f"`{system}` ({SYSTEM_NAMES[system]})" for system in left_out)
        + ". Cargo can name the crates of a system only when their sources are in the local cargo registry, "
        "and for these they are not yet. Nothing was fetched to fill the gap. A program for a system that is "
        "left out must not be published until its crates are listed here: fetch them on a machine that may go online "
        "(`cargo fetch --target <system>`), then run `tools/make_notices.py` again."
    )
else:
    left_text = "No system is left out."

everything = dict(node)
everything.update(only_window)
licences_text, distinct, without = licences_file(everything)

text = f"""# Third-party notices

The Rust writing of Covenant Standard (CVN) is published under the MIT licence (see `LICENSE`). It contains, or is built with, the work of others listed here. Each is used under its own licence.

This file is written by `tools/make_notices.py` from the two lock files. It names each crate that a build for these systems uses: {covered}. It gives the licence its authors publish each crate under. The texts of those licences are in `THIRD_PARTY_LICENSES.md`, written by the same script from the source of each crate, and they must travel with any program built from this repository. The count of crates for each system:

{per_system}

{left_text}

## Kept inside this repository

**RandomX engine** (`crates/cvn-randomx/`). Written in Rust from the Go implementation of RandomX at `git.gammaspectra.live/P2Pool/go-randomx`, version 4.7.0, as the Go program keeps it. BSD 3-clause licence; its text is in `crates/cvn-randomx/LICENSE`.

**The recovery word list** (`crates/cvn-core/src/recovery_wordlist.rs`). The 2,048 English words of Bitcoin's BIP39, in their published order, unchanged.

**The wallet window's built screens** (`wallet-window/dist`). Built from `wallet-window/src` with Svelte and Vite, and the Svelte runtime is compiled into them. Svelte is under the MIT licence. What the screens are built with is named in `wallet-window/package.json` and `wallet-window/package-lock.json`.

## Separate programs

**CVN edition of XMRig** (the optional fast miner). None of its code is in this repository. It is a separate program, a modified XMRig, published under the GNU General Public License version 3 at https://github.com/kalashnikovski/cvn-xmrig.

## Built with

**The Rust programming language and its standard library.** MIT or Apache 2.0 licence, at the user's choice: https://www.rust-lang.org/policies/licenses

### The node, the miner and the text wallet

{len(node)} crates over all the systems above, at the versions `Cargo.lock` names. By licence:

{counted(node)}

{listed(node)}

### The wallet in a window, in addition

The window is built from a lock file of its own, `wallet-window/src-tauri/Cargo.lock`. A build of it uses {len(window)} crates over all the systems above. {len(window) - len(only_window)} of them, at the same version, are also in the list above. The other {len(only_window)} are here; most come with Tauri, which draws the window. By licence:

{counted(only_window)}

{listed(only_window)}
"""
OUT.write_text(text, encoding="utf-8", newline="\n")
OUT_LICENCES.write_text(licences_text, encoding="utf-8", newline="\n")
print(f"{OUT.name}: {len(node)} crates for the node, {len(only_window)} more for the window")
for system, n, w in used:
    print(f"  {system}: node {len(n)}, window {len(w)}")
print(f"  left out: {', '.join(left_out) if left_out else 'none'}")
print(f"{OUT_LICENCES.name}: {distinct} distinct texts, {len(without)} crates without a licence file")
for name, version, licence, _ in without:
    print(f"  no file: {name} {version} ({licence})")
unstated = [key for key, value in everything.items() if value[0] == "NOT STATED"]
if unstated:
    print("no licence stated:", sorted(unstated))
